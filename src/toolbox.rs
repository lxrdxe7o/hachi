//! Toolbox actor: fastfetch system info, storage, health (systemd + journal),
//! network diagnostics and package update checks. Everything is gathered from
//! plain-text CLI output so no extra dependencies are required.

use std::fs;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::process::Command;
use tokio::sync::{broadcast, mpsc};

use crate::cli_tools::ToolAvailability;

// =============================================================================
// Data types
// =============================================================================

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SysInfo {
    pub title: String,
    pub logo: Vec<String>,
    pub rows: Vec<(String, String)>,
    /// `"fastfetch"` or `"fallback"` (built from /proc and /sys).
    pub source: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiskUsage {
    pub source: String,
    pub fstype: String,
    pub size: u64,
    pub used: u64,
    pub avail: u64,
    pub pct: u8,
    pub targets: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FailedUnit {
    pub name: String,
    pub user_unit: bool,
    pub description: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct JournalEntry {
    pub time: String,
    pub ident: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HealthState {
    pub failed: Vec<FailedUnit>,
    pub journal: Vec<JournalEntry>,
    pub include_warnings: bool,
    pub journal_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NetIface {
    pub name: String,
    pub state: String,
    pub addrs: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ListenSocket {
    pub proto: String,
    pub addr: String,
    pub port: u16,
    pub process: Option<String>,
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PingResult {
    pub target: String,
    pub transmitted: u32,
    pub received: u32,
    pub loss_pct: f32,
    pub avg_ms: Option<f32>,
    pub min_ms: Option<f32>,
    pub max_ms: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NetDiagState {
    pub gateway: Option<String>,
    pub gateway_dev: Option<String>,
    pub ifaces: Vec<NetIface>,
    pub sockets: Vec<ListenSocket>,
    pub ping_lan: Option<PingResult>,
    pub ping_wan: Option<PingResult>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpdateSource {
    pub manager: String,
    pub count: usize,
    pub sample: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpdatesState {
    pub sources: Vec<UpdateSource>,
    pub checked_at: Option<Instant>,
}

#[derive(Debug, Clone, Default)]
pub struct ToolboxState {
    pub sysinfo: SysInfo,
    pub disks: Vec<DiskUsage>,
    pub health: HealthState,
    pub net: NetDiagState,
    pub updates: UpdatesState,
}

#[derive(Debug, Clone)]
pub enum ToolboxIntent {
    SetActive(bool),
    RefreshAll,
    RefreshSysInfo,
    RefreshDisks,
    SetJournalWarnings(bool),
    CheckUpdates,
    PingTest,
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum ToolboxUpdate {
    SysInfo(SysInfo),
    Disks(Vec<DiskUsage>),
    Health(HealthState),
    /// Ping fields are always `None` here; the app keeps its existing ping results.
    Net(NetDiagState),
    Ping {
        lan: Option<PingResult>,
        wan: Option<PingResult>,
    },
    Updates(UpdatesState),
    Toast {
        message: String,
        is_error: bool,
    },
}

// =============================================================================
// Pure parsers
// =============================================================================

/// Parse `fastfetch --pipe --separator '\t'` output into `(title, rows)`.
pub(crate) fn parse_fastfetch_pipe(out: &str) -> (String, Vec<(String, String)>) {
    let mut title = String::new();
    let mut rows = Vec::new();
    for line in out.lines() {
        if let Some((k, v)) = line.split_once('\t') {
            let (k, v) = (k.trim(), v.trim());
            if !k.is_empty() && !v.is_empty() {
                rows.push((k.to_string(), v.to_string()));
            }
        } else if title.is_empty() && line.contains('@') {
            title = line.trim().to_string();
        }
    }
    (title, rows)
}

/// Parse `fastfetch --logo-type small -s Break` output. Returns an empty vec for oversized logos.
pub(crate) fn parse_fastfetch_logo(out: &str) -> Vec<String> {
    let mut lines: Vec<String> = out.lines().map(|l| l.trim_end().to_string()).collect();
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    if lines.len() > 14 || lines.iter().any(|l| l.chars().count() > 32) {
        return Vec::new();
    }
    lines
}

/// Parse `df -B1 --output=source,fstype,size,used,avail,pcent,target`.
pub(crate) fn parse_df(out: &str) -> Vec<DiskUsage> {
    let mut disks: Vec<DiskUsage> = Vec::new();
    for line in out.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 7 {
            continue;
        }
        let (Ok(size), Ok(used), Ok(avail)) = (
            f[2].parse::<u64>(),
            f[3].parse::<u64>(),
            f[4].parse::<u64>(),
        ) else {
            continue; // header line
        };
        if size == 0 {
            continue;
        }
        let pct = f[5]
            .trim_end_matches('%')
            .parse::<u8>()
            .unwrap_or(0)
            .min(100);
        let target = f[6..].join(" ");
        if let Some(existing) = disks.iter_mut().find(|d| d.source == f[0]) {
            if !existing.targets.contains(&target) {
                existing.targets.push(target);
            }
        } else {
            disks.push(DiskUsage {
                source: f[0].to_string(),
                fstype: f[1].to_string(),
                size,
                used,
                avail,
                pct,
                targets: vec![target],
            });
        }
    }
    disks.sort_by(|a, b| {
        let a_root = a.targets.iter().any(|t| t == "/");
        let b_root = b.targets.iter().any(|t| t == "/");
        b_root
            .cmp(&a_root)
            .then_with(|| a.targets.first().cmp(&b.targets.first()))
    });
    disks
}

/// Parse `systemctl --failed --no-legend --plain`.
pub(crate) fn parse_failed_units(out: &str, user_unit: bool) -> Vec<FailedUnit> {
    out.lines()
        .filter_map(|line| {
            let line = line.trim().trim_start_matches('●').trim();
            if line.is_empty() {
                return None;
            }
            let f: Vec<&str> = line.split_whitespace().collect();
            Some(FailedUnit {
                name: f[0].to_string(),
                user_unit,
                description: f.get(4..).map(|d| d.join(" ")).unwrap_or_default(),
            })
        })
        .collect()
}

/// Parse `journalctl -o short-iso -q` lines.
pub(crate) fn parse_journal(out: &str) -> Vec<JournalEntry> {
    let mut entries = Vec::new();
    for line in out.lines() {
        if line.is_empty() || line.starts_with(char::is_whitespace) || line.starts_with("--") {
            continue;
        }
        let mut parts = line.splitn(3, ' ');
        let (Some(ts), Some(_host), Some(rest)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let time = ts.get(11..19).unwrap_or(ts).to_string();
        let (ident, message) = match rest.split_once(": ") {
            Some((left, msg)) => (
                left.split('[').next().unwrap_or(left).to_string(),
                msg.to_string(),
            ),
            None => (String::new(), rest.to_string()),
        };
        entries.push(JournalEntry {
            time,
            ident,
            message,
        });
    }
    entries
}

/// Parse `ss -tulnpH`.
pub(crate) fn parse_ss_listen(out: &str) -> Vec<ListenSocket> {
    let mut socks: Vec<ListenSocket> = Vec::new();
    for line in out.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 6 {
            continue;
        }
        let Some((addr_raw, port_raw)) = f[4].rsplit_once(':') else {
            continue;
        };
        let Ok(port) = port_raw.parse::<u16>() else {
            continue;
        };
        let addr = addr_raw
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split('%')
            .next()
            .unwrap_or("")
            .to_string();
        let proto = f[0].to_string();

        let tail = f[6..].join(" ");
        let process = tail
            .split_once("((\"")
            .and_then(|(_, r)| r.split('"').next().map(|s| s.to_string()));
        let pid = tail.split_once("pid=").and_then(|(_, r)| {
            r.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u32>()
                .ok()
        });

        if socks
            .iter()
            .any(|s| s.proto == proto && s.addr == addr && s.port == port)
        {
            continue;
        }
        socks.push(ListenSocket {
            proto,
            addr,
            port,
            process,
            pid,
        });
    }
    socks.sort_by(|a, b| {
        (a.proto != "tcp")
            .cmp(&(b.proto != "tcp"))
            .then_with(|| a.port.cmp(&b.port))
    });
    socks
}

/// Parse `ip -4 route show default` into `(gateway, device)`.
pub(crate) fn parse_ip_route_default(out: &str) -> (Option<String>, Option<String>) {
    let Some(line) = out.lines().find(|l| l.trim_start().starts_with("default")) else {
        return (None, None);
    };
    let toks: Vec<&str> = line.split_whitespace().collect();
    let after = |key: &str| {
        toks.iter()
            .position(|t| *t == key)
            .and_then(|i| toks.get(i + 1))
            .map(|s| s.to_string())
    };
    (after("via"), after("dev"))
}

/// Parse `ip -br addr`.
pub(crate) fn parse_ip_br_addr(out: &str) -> Vec<NetIface> {
    out.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 2 || f[0] == "lo" {
                return None;
            }
            Some(NetIface {
                name: f[0].to_string(),
                state: f[1].to_string(),
                addrs: f[2..].iter().map(|s| s.to_string()).collect(),
            })
        })
        .collect()
}

/// Parse `ping -q` summary output.
pub(crate) fn parse_ping(out: &str, target: &str) -> Option<PingResult> {
    let tx_line = out.lines().find(|l| l.contains("packets transmitted"))?;
    let nums: Vec<&str> = tx_line.split(',').map(str::trim).collect();
    let transmitted = nums
        .first()?
        .split_whitespace()
        .next()?
        .parse::<u32>()
        .ok()?;
    let received = nums
        .get(1)
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let loss_pct = tx_line
        .split("% packet loss")
        .next()
        .and_then(|s| s.rsplit([',', ' ']).next())
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(if received == 0 { 100.0 } else { 0.0 });

    let (mut min_ms, mut avg_ms, mut max_ms) = (None, None, None);
    if let Some(rtt) = out
        .lines()
        .find(|l| l.starts_with("rtt") || l.starts_with("round-trip"))
    {
        if let Some((_, vals)) = rtt.split_once('=') {
            let v: Vec<f32> = vals
                .trim()
                .trim_end_matches("ms")
                .trim()
                .split('/')
                .filter_map(|s| s.trim().parse::<f32>().ok())
                .collect();
            min_ms = v.first().copied();
            avg_ms = v.get(1).copied();
            max_ms = v.get(2).copied();
        }
    }
    Some(PingResult {
        target: target.to_string(),
        transmitted,
        received,
        loss_pct,
        avg_ms,
        min_ms,
        max_ms,
    })
}

/// Parse `dnf check-update -q` (package names only).
pub(crate) fn parse_dnf_check_update(out: &str) -> Vec<String> {
    let mut pkgs = Vec::new();
    for line in out.lines() {
        if line.trim_start().starts_with("Obsoleting") {
            break;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() == 3 && f[0].contains('.') {
            if let Some((name, _arch)) = f[0].rsplit_once('.') {
                pkgs.push(name.to_string());
            }
        }
    }
    pkgs
}

/// Parse Arch `checkupdates` output.
pub(crate) fn parse_checkupdates(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .collect()
}

/// Parse `apt list --upgradable`.
pub(crate) fn parse_apt_upgradable(out: &str) -> Vec<String> {
    out.lines()
        .filter(|l| l.contains("upgradable from"))
        .filter_map(|l| l.split('/').next().map(str::to_string))
        .collect()
}

/// Parse `flatpak remote-ls --updates --columns=application`.
pub(crate) fn parse_flatpak_updates(out: &str) -> Vec<String> {
    out.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != "Application ID")
        .map(str::to_string)
        .collect()
}

/// Minimal system summary used when fastfetch is missing or fails.
pub(crate) fn fallback_sysinfo() -> SysInfo {
    let read = |p: &str| fs::read_to_string(p).unwrap_or_default().trim().to_string();
    let mut rows: Vec<(String, String)> = Vec::new();

    let os = read("/etc/os-release")
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map(|v| v.trim_matches('"').to_string())
        .unwrap_or_default();
    let host = read("/sys/class/dmi/id/product_name");
    let kernel = read("/proc/sys/kernel/osrelease");
    let cpu = read("/proc/cpuinfo")
        .lines()
        .find_map(|l| l.strip_prefix("model name"))
        .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
        .unwrap_or_default();
    let uptime = read("/proc/uptime")
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .map(|s| crate::ui::animation::format_uptime(s as u64))
        .unwrap_or_default();

    for (k, v) in [
        ("OS", os),
        ("Host", host),
        ("Kernel", kernel),
        ("Uptime", uptime),
        ("CPU", cpu),
    ] {
        if !v.is_empty() {
            rows.push((k.to_string(), v));
        }
    }
    SysInfo {
        title: String::new(),
        logo: Vec::new(),
        rows,
        source: "fallback",
    }
}

// =============================================================================
// Subprocess runner
// =============================================================================

/// Run a command and return `(exit_code, stdout)` for ANY exit status.
async fn run_status(
    cmd: &str,
    args: &[&str],
    timeout_secs: u64,
    c_locale: bool,
) -> Result<(i32, String), String> {
    let mut command = Command::new(cmd);
    command.args(args).stdin(Stdio::null()).kill_on_drop(true);
    if c_locale {
        command.env("LC_ALL", "C");
    }
    match tokio::time::timeout(Duration::from_secs(timeout_secs), command.output()).await {
        Ok(Ok(out)) => Ok((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).to_string(),
        )),
        Ok(Err(e)) => Err(format!("{}: {}", cmd, e)),
        Err(_) => Err(format!("{} timed out after {}s", cmd, timeout_secs)),
    }
}

const FASTFETCH_MODULES: &str = "Title:OS:Host:Kernel:Uptime:Packages:Shell:DE:WM:Terminal:Display:CPU:GPU:Memory:Swap:Disk:LocalIp:Battery:PowerAdapter:Locale";
const DF_ARGS: [&str; 12] = [
    "-B1",
    "-x",
    "tmpfs",
    "-x",
    "devtmpfs",
    "-x",
    "squashfs",
    "-x",
    "overlay",
    "-x",
    "efivarfs",
    "--output=source,fstype,size,used,avail,pcent,target",
];

// =============================================================================
// Fetchers (free functions so they can run inside spawned tasks)
// =============================================================================

pub(crate) async fn fetch_sysinfo(avail: &ToolAvailability) -> SysInfo {
    if avail.fastfetch {
        let (rows_res, logo_res) = tokio::join!(
            run_status(
                "fastfetch",
                &[
                    "--config",
                    "none",
                    "--logo",
                    "none",
                    "--pipe",
                    "--separator",
                    "\t",
                    "-s",
                    FASTFETCH_MODULES,
                ],
                5,
                false,
            ),
            run_status(
                "fastfetch",
                &[
                    "--config",
                    "none",
                    "--pipe",
                    "--logo-type",
                    "small",
                    "-s",
                    "Break",
                ],
                5,
                false,
            ),
        );
        if let Ok((_, out)) = rows_res {
            let (title, rows) = parse_fastfetch_pipe(&out);
            if !rows.is_empty() {
                let logo = logo_res
                    .ok()
                    .map(|(_, o)| parse_fastfetch_logo(&o))
                    .unwrap_or_default();
                return SysInfo {
                    title,
                    logo,
                    rows,
                    source: "fastfetch",
                };
            }
        }
    }
    fallback_sysinfo()
}

pub(crate) async fn fetch_disks(avail: &ToolAvailability) -> Vec<DiskUsage> {
    if !avail.df {
        return Vec::new();
    }
    match run_status("df", &DF_ARGS, 4, true).await {
        Ok((_, out)) if !out.trim().is_empty() => parse_df(&out),
        _ => Vec::new(),
    }
}

pub(crate) async fn fetch_health(avail: &ToolAvailability, include_warnings: bool) -> HealthState {
    let prio = if include_warnings { "4" } else { "3" };
    let sys_fut = async {
        if avail.systemctl {
            run_status(
                "systemctl",
                &["--failed", "--no-legend", "--plain", "--no-pager"],
                4,
                true,
            )
            .await
            .ok()
        } else {
            None
        }
    };
    let user_fut = async {
        if avail.systemctl {
            run_status(
                "systemctl",
                &["--user", "--failed", "--no-legend", "--plain", "--no-pager"],
                4,
                true,
            )
            .await
            .ok()
        } else {
            None
        }
    };
    let journal_fut = async {
        if avail.journalctl {
            Some(
                run_status(
                    "journalctl",
                    &[
                        "-b",
                        "-p",
                        prio,
                        "-n",
                        "150",
                        "-r",
                        "--no-pager",
                        "-o",
                        "short-iso",
                        "-q",
                    ],
                    6,
                    true,
                )
                .await,
            )
        } else {
            None
        }
    };
    let (sys, user, journal) = tokio::join!(sys_fut, user_fut, journal_fut);

    let mut failed = Vec::new();
    if let Some((_, out)) = sys {
        failed.extend(parse_failed_units(&out, false));
    }
    if let Some((_, out)) = user {
        failed.extend(parse_failed_units(&out, true));
    }

    let (entries, journal_error) = match journal {
        None => (Vec::new(), Some("journalctl not installed".to_string())),
        Some(Err(e)) => (Vec::new(), Some(e)),
        Some(Ok((code, out))) => {
            let entries = parse_journal(&out);
            if entries.is_empty() && code != 0 {
                (
                    entries,
                    Some("journal unreadable (try adding user to systemd-journal)".to_string()),
                )
            } else {
                (entries, None)
            }
        }
    };

    HealthState {
        failed,
        journal: entries,
        include_warnings,
        journal_error,
    }
}

pub(crate) async fn fetch_net(avail: &ToolAvailability) -> NetDiagState {
    let route_fut = async {
        if avail.ip {
            run_status("ip", &["-4", "route", "show", "default"], 3, true)
                .await
                .ok()
        } else {
            None
        }
    };
    let addr_fut = async {
        if avail.ip {
            run_status("ip", &["-br", "addr"], 3, true).await.ok()
        } else {
            None
        }
    };
    let ss_fut = async {
        if avail.ss {
            run_status("ss", &["-tulnpH"], 3, true).await.ok()
        } else {
            None
        }
    };
    let (route, addr, ss) = tokio::join!(route_fut, addr_fut, ss_fut);

    let (gateway, gateway_dev) = route
        .map(|(_, o)| parse_ip_route_default(&o))
        .unwrap_or((None, None));
    NetDiagState {
        gateway,
        gateway_dev,
        ifaces: addr.map(|(_, o)| parse_ip_br_addr(&o)).unwrap_or_default(),
        sockets: ss.map(|(_, o)| parse_ss_listen(&o)).unwrap_or_default(),
        ping_lan: None,
        ping_wan: None,
    }
}

async fn run_ping(target: &str) -> Option<PingResult> {
    let (_, out) = run_status(
        "ping",
        &["-c", "4", "-i", "0.3", "-W", "2", "-q", target],
        10,
        true,
    )
    .await
    .ok()?;
    parse_ping(&out, target)
}

async fn run_ping_test(avail: ToolAvailability, tx: broadcast::Sender<ToolboxUpdate>) {
    if !avail.ping {
        let _ = tx.send(ToolboxUpdate::Toast {
            message: "ping is not installed".into(),
            is_error: true,
        });
        let _ = tx.send(ToolboxUpdate::Ping {
            lan: None,
            wan: None,
        });
        return;
    }
    let gateway = if avail.ip {
        run_status("ip", &["-4", "route", "show", "default"], 3, true)
            .await
            .ok()
            .and_then(|(_, o)| parse_ip_route_default(&o).0)
    } else {
        None
    };
    let lan_fut = async {
        match gateway.as_deref() {
            Some(gw) => run_ping(gw).await,
            None => None,
        }
    };
    let (lan, wan) = tokio::join!(lan_fut, run_ping("1.1.1.1"));

    let fmt = |p: &Option<PingResult>| match p {
        Some(r) => r
            .avg_ms
            .map(|ms| format!("{:.1} ms", ms))
            .unwrap_or_else(|| "timeout".into()),
        None => "n/a".into(),
    };
    let wan_dead = wan.as_ref().map(|r| r.loss_pct >= 100.0).unwrap_or(true);
    let loss = wan.as_ref().map(|r| r.loss_pct).unwrap_or(100.0);
    let message = format!("LAN {} · WAN {} ({:.0}% loss)", fmt(&lan), fmt(&wan), loss);
    let _ = tx.send(ToolboxUpdate::Ping { lan, wan });
    let _ = tx.send(ToolboxUpdate::Toast {
        message,
        is_error: wan_dead,
    });
}

fn sample_of(pkgs: &[String]) -> Vec<String> {
    pkgs.iter().take(8).cloned().collect()
}

fn last_line(out: &str) -> String {
    out.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("unknown error")
        .trim()
        .to_string()
}

async fn check_updates(avail: ToolAvailability, tx: broadcast::Sender<ToolboxUpdate>) {
    let dnf_fut = async {
        if !avail.dnf {
            return None;
        }
        let res = run_status("dnf", &["check-update", "-q"], 120, true).await;
        Some(match res {
            Ok((100, out)) => source_ok("dnf", parse_dnf_check_update(&out)),
            Ok((0, _)) => source_ok("dnf", Vec::new()),
            Ok((_, out)) => source_err("dnf", last_line(&out)),
            Err(e) => source_err("dnf", e),
        })
    };
    let checkupdates_fut = async {
        if !avail.checkupdates {
            return None;
        }
        let res = run_status("checkupdates", &[], 120, true).await;
        Some(match res {
            Ok((0, out)) => source_ok("pacman", parse_checkupdates(&out)),
            Ok((2, _)) => source_ok("pacman", Vec::new()),
            Ok((_, out)) => source_err("pacman", last_line(&out)),
            Err(e) => source_err("pacman", e),
        })
    };
    let apt_fut = async {
        if !avail.apt {
            return None;
        }
        let res = run_status("apt", &["list", "--upgradable"], 120, true).await;
        Some(match res {
            Ok((_, out)) => source_ok("apt", parse_apt_upgradable(&out)),
            Err(e) => source_err("apt", e),
        })
    };
    let flatpak_fut = async {
        if !avail.flatpak {
            return None;
        }
        let res = run_status(
            "flatpak",
            &["remote-ls", "--updates", "--columns=application"],
            120,
            true,
        )
        .await;
        Some(match res {
            Ok((0, out)) => source_ok("flatpak", parse_flatpak_updates(&out)),
            Ok((_, out)) => source_err("flatpak", last_line(&out)),
            Err(e) => source_err("flatpak", e),
        })
    };

    let (dnf, pacman, apt, flatpak) = tokio::join!(dnf_fut, checkupdates_fut, apt_fut, flatpak_fut);
    let sources: Vec<UpdateSource> = [dnf, pacman, apt, flatpak].into_iter().flatten().collect();

    if sources.is_empty() {
        let _ = tx.send(ToolboxUpdate::Toast {
            message: "No supported package manager found".into(),
            is_error: true,
        });
        return;
    }

    let total: usize = sources.iter().map(|s| s.count).sum();
    let errors = sources.iter().filter(|s| s.error.is_some()).count();
    let detail = sources
        .iter()
        .filter(|s| s.count > 0)
        .map(|s| format!("{} {}", s.manager, s.count))
        .collect::<Vec<_>>()
        .join(" · ");
    let message = if total > 0 {
        format!("{} updates available ({})", total, detail)
    } else if errors > 0 {
        format!("Update check finished with {} error(s)", errors)
    } else {
        "System is up to date".into()
    };
    let _ = tx.send(ToolboxUpdate::Updates(UpdatesState {
        sources,
        checked_at: Some(Instant::now()),
    }));
    let _ = tx.send(ToolboxUpdate::Toast {
        message,
        is_error: total == 0 && errors > 0,
    });
}

fn source_ok(manager: &str, pkgs: Vec<String>) -> UpdateSource {
    UpdateSource {
        manager: manager.into(),
        count: pkgs.len(),
        sample: sample_of(&pkgs),
        error: None,
    }
}

fn source_err(manager: &str, err: String) -> UpdateSource {
    UpdateSource {
        manager: manager.into(),
        count: 0,
        sample: Vec::new(),
        error: Some(err),
    }
}

// =============================================================================
// Handle & actor
// =============================================================================

pub struct ToolboxHandle {
    intent_tx: mpsc::Sender<ToolboxIntent>,
    update_rx: broadcast::Receiver<ToolboxUpdate>,
}

impl ToolboxHandle {
    pub fn spawn() -> Self {
        let (intent_tx, intent_rx) = mpsc::channel(32);
        let (update_tx, update_rx) = broadcast::channel(32);
        let actor = ToolboxActor {
            intent_rx,
            update_tx,
            active: false,
            avail: ToolAvailability::detect(),
            include_warnings: false,
            tick: 0,
            last_live_fetch: None,
        };
        tokio::spawn(async move {
            actor.run().await;
        });
        Self {
            intent_tx,
            update_rx,
        }
    }

    pub fn detached() -> Self {
        let (intent_tx, _intent_rx) = mpsc::channel(4);
        let (_update_tx, update_rx) = broadcast::channel(4);
        Self {
            intent_tx,
            update_rx,
        }
    }

    pub fn send(&self, intent: ToolboxIntent) {
        let _ = self.intent_tx.try_send(intent);
    }

    pub fn set_active(&self, active: bool) {
        self.send(ToolboxIntent::SetActive(active));
    }

    pub fn try_recv(&mut self) -> Option<ToolboxUpdate> {
        loop {
            match self.update_rx.try_recv() {
                Ok(u) => return Some(u),
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    }

    pub fn shutdown(&self) {
        self.send(ToolboxIntent::Shutdown);
    }
}

struct ToolboxActor {
    intent_rx: mpsc::Receiver<ToolboxIntent>,
    update_tx: broadcast::Sender<ToolboxUpdate>,
    active: bool,
    avail: ToolAvailability,
    include_warnings: bool,
    tick: u64,
    last_live_fetch: Option<Instant>,
}

impl ToolboxActor {
    async fn publish_sysinfo(&self) {
        let info = fetch_sysinfo(&self.avail).await;
        let _ = self.update_tx.send(ToolboxUpdate::SysInfo(info));
    }

    async fn publish_disks(&self) {
        let disks = fetch_disks(&self.avail).await;
        let _ = self.update_tx.send(ToolboxUpdate::Disks(disks));
    }

    async fn publish_health(&self) {
        let health = fetch_health(&self.avail, self.include_warnings).await;
        let _ = self.update_tx.send(ToolboxUpdate::Health(health));
    }

    async fn publish_net(&self) {
        let net = fetch_net(&self.avail).await;
        let _ = self.update_tx.send(ToolboxUpdate::Net(net));
    }

    async fn publish_live(&mut self) {
        tokio::join!(
            self.publish_disks(),
            self.publish_health(),
            self.publish_net()
        );
        self.last_live_fetch = Some(Instant::now());
    }

    async fn run(mut self) {
        tokio::join!(
            self.publish_sysinfo(),
            self.publish_disks(),
            self.publish_health(),
            self.publish_net(),
        );
        self.last_live_fetch = Some(Instant::now());

        let mut ticker = tokio::time::interval(Duration::from_secs(5));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await;

        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if self.active {
                        self.publish_net().await;
                        if self.tick.is_multiple_of(2) {
                            self.publish_disks().await;
                        }
                        if self.tick.is_multiple_of(3) {
                            self.publish_health().await;
                        }
                        self.last_live_fetch = Some(Instant::now());
                        self.tick = self.tick.wrapping_add(1);
                    }
                }
                maybe_intent = self.intent_rx.recv() => {
                    let Some(intent) = maybe_intent else { break };
                    match intent {
                        ToolboxIntent::SetActive(active) => {
                            let became_active = active && !self.active;
                            self.active = active;
                            if became_active
                                && self
                                    .last_live_fetch
                                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
                            {
                                self.publish_live().await;
                            }
                        }
                        ToolboxIntent::RefreshAll => {
                            self.publish_sysinfo().await;
                            self.publish_live().await;
                        }
                        ToolboxIntent::RefreshSysInfo => {
                            self.publish_sysinfo().await;
                            let _ = self.update_tx.send(ToolboxUpdate::Toast {
                                message: "System info refreshed".into(),
                                is_error: false,
                            });
                        }
                        ToolboxIntent::RefreshDisks => {
                            self.publish_disks().await;
                            let _ = self.update_tx.send(ToolboxUpdate::Toast {
                                message: "Storage mounts refreshed".into(),
                                is_error: false,
                            });
                        }
                        ToolboxIntent::SetJournalWarnings(b) => {
                            self.include_warnings = b;
                            self.publish_health().await;
                        }
                        ToolboxIntent::CheckUpdates => {
                            let avail = self.avail.clone();
                            let tx = self.update_tx.clone();
                            tokio::spawn(async move { check_updates(avail, tx).await });
                        }
                        ToolboxIntent::PingTest => {
                            let avail = self.avail.clone();
                            let tx = self.update_tx.clone();
                            tokio::spawn(async move { run_ping_test(avail, tx).await });
                        }
                        ToolboxIntent::Shutdown => break,
                    }
                }
            }
        }
    }
}
