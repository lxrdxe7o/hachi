use std::env;
use std::fmt;
use std::io::{self, IsTerminal, Write};
use std::time::Duration;

use crate::cli_tools::{ToolAvailability, ToolsState};
use crate::daemon::{
    cli_set_charge_limit, cli_set_fan_enabled, cli_set_fan_preset, cli_set_power_profile,
    probe_hardware_once, FanPreset, HardwareState, PowerProfile,
};
use crate::demo::DemoSim;
use crate::diagnostics::{
    build_diagnostic_json, build_diagnostic_markdown, evaluate_diagnostics, format_osc8_link,
};
use crate::telemetry::{collect_snapshot_once, LiveSampler, TelemetryHistory, TelemetrySnapshot};
use crate::toolbox::{fetch_disks, fetch_health, fetch_net, fetch_sysinfo, ToolboxState};
use crate::ui::theme::{load_custom_themes, themes_dir, ThemePreset};
use crate::ui::widgets::ActiveTab;
use crate::ui::UiDensity;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchOverrides {
    pub demo: bool,
    pub tab: Option<ActiveTab>,
    pub theme: Option<String>,
    pub transparent: Option<bool>,
    pub no_fx: bool,
    pub reduced_motion: bool,
    pub density: Option<UiDensity>,
    pub no_color: bool,
    pub perf_hud: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusFormat {
    Plain,
    Json,
    Waybar,
    Tmux,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileCliArg {
    Set(PowerProfile),
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FanCliAction {
    Preset(FanPreset),
    Enabled(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    Bash,
    Zsh,
    Fish,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    RunTui(LaunchOverrides),
    Help,
    Version,
    Status {
        format: StatusFormat,
        demo: bool,
        no_color: bool,
    },
    Watch {
        format: StatusFormat,
        interval_ms: u64,
        count: Option<u32>,
        demo: bool,
        no_color: bool,
    },
    Profile(ProfileCliArg),
    Limit(u8),
    Fan(FanCliAction),
    Gpu(String),
    Export {
        json: bool,
        demo: bool,
        out_path: Option<String>,
    },
    Themes,
    Completions(ShellKind),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliParseError(pub String);

impl fmt::Display for CliParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for CliParseError {}

pub fn env_no_color() -> bool {
    env::var_os("NO_COLOR")
        .map(|v| !v.is_empty())
        .unwrap_or(false)
}

pub fn parse_env() -> Result<CliAction, CliParseError> {
    parse_args(env::args().skip(1), env_no_color())
}

pub fn parse_args<I, S>(args: I, env_no_color: bool) -> Result<CliAction, CliParseError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let tokens: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    if tokens.is_empty() {
        return Ok(CliAction::RunTui(LaunchOverrides {
            no_color: env_no_color,
            ..Default::default()
        }));
    }

    match tokens[0].as_str() {
        "-h" | "--help" | "help" => return Ok(CliAction::Help),
        "-V" | "--version" | "version" => return Ok(CliAction::Version),
        "status" => return parse_status(&tokens[1..], env_no_color),
        "watch" => return parse_watch(&tokens[1..], env_no_color),
        "profile" => return parse_profile(&tokens[1..]),
        "limit" => return parse_limit(&tokens[1..]),
        "fan" => return parse_fan(&tokens[1..]),
        "gpu" => return parse_gpu(&tokens[1..]),
        "export" => return parse_export(&tokens[1..]),
        "themes" => {
            if tokens.len() > 1 {
                return Err(CliParseError(format!(
                    "Unexpected argument '{}' for 'themes'",
                    tokens[1]
                )));
            }
            return Ok(CliAction::Themes);
        }
        "completions" => return parse_completions(&tokens[1..]),
        other if !other.starts_with('-') => {
            return Err(CliParseError(format!("Unknown subcommand '{}'", other)));
        }
        _ => {}
    }

    let mut ov = LaunchOverrides {
        no_color: env_no_color,
        ..Default::default()
    };
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if tok == "-h" || tok == "--help" {
            return Ok(CliAction::Help);
        }
        if tok == "-V" || tok == "--version" {
            return Ok(CliAction::Version);
        }
        if tok == "--demo" {
            ov.demo = true;
        } else if tok == "--transparent" {
            ov.transparent = Some(true);
        } else if tok == "--no-transparent" {
            ov.transparent = Some(false);
        } else if tok == "--no-fx" {
            ov.no_fx = true;
        } else if tok == "--reduced-motion" {
            ov.reduced_motion = true;
        } else if tok == "--compact" {
            ov.density = Some(UiDensity::Compact);
        } else if tok == "--spacious" {
            ov.density = Some(UiDensity::Spacious);
        } else if tok == "--no-color" {
            ov.no_color = true;
        } else if tok == "--perf" {
            ov.perf_hud = true;
        } else if let Some(val) = tok.strip_prefix("--tab=") {
            ov.tab = Some(parse_tab(val)?);
        } else if tok == "--tab" || tok == "-t" {
            i += 1;
            let val = tokens
                .get(i)
                .ok_or_else(|| CliParseError(format!("Missing value for {}", tok)))?;
            ov.tab = Some(parse_tab(val)?);
        } else if let Some(val) = tok.strip_prefix("--theme=") {
            if val.trim().is_empty() {
                return Err(CliParseError("Theme name cannot be empty".into()));
            }
            ov.theme = Some(val.trim().to_string());
        } else if tok == "--theme" {
            i += 1;
            let val = tokens
                .get(i)
                .ok_or_else(|| CliParseError("Missing value for --theme".into()))?;
            ov.theme = Some(val.trim().to_string());
        } else {
            return Err(CliParseError(format!("Unknown option '{}'", tok)));
        }
        i += 1;
    }

    Ok(CliAction::RunTui(ov))
}

fn parse_status(args: &[String], env_no_color: bool) -> Result<CliAction, CliParseError> {
    let mut format = StatusFormat::Plain;
    let mut demo = false;
    let mut no_color = env_no_color;
    let mut i = 0;

    while i < args.len() {
        let tok = args[i].as_str();
        match tok {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--json" => format = StatusFormat::Json,
            "--waybar" => format = StatusFormat::Waybar,
            "--tmux" => format = StatusFormat::Tmux,
            "--plain" => format = StatusFormat::Plain,
            "--demo" => demo = true,
            "--no-color" => no_color = true,
            _ if tok.starts_with("--format=") => {
                let val = tok.trim_start_matches("--format=");
                format = parse_status_format(val)?;
            }
            "--format" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| CliParseError("Missing value for --format".into()))?;
                format = parse_status_format(val)?;
            }
            _ => {
                return Err(CliParseError(format!(
                    "Unknown argument '{}' for 'status'",
                    tok
                )))
            }
        }
        i += 1;
    }

    Ok(CliAction::Status {
        format,
        demo,
        no_color,
    })
}

fn parse_export(args: &[String]) -> Result<CliAction, CliParseError> {
    let mut json = false;
    let mut demo = false;
    let mut out_path: Option<String> = None;
    let mut i = 0;

    while i < args.len() {
        let tok = args[i].as_str();
        match tok {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--json" => json = true,
            "--md" | "--markdown" => json = false,
            "--demo" => demo = true,
            _ if tok.starts_with("--out=") => {
                out_path = Some(tok.trim_start_matches("--out=").to_string());
            }
            "--out" | "-o" => {
                i += 1;
                let path = args
                    .get(i)
                    .ok_or_else(|| CliParseError(format!("Missing file path for {}", tok)))?;
                out_path = Some(path.clone());
            }
            _ => {
                return Err(CliParseError(format!(
                    "Unknown argument '{}' for 'export'",
                    tok
                )))
            }
        }
        i += 1;
    }

    Ok(CliAction::Export {
        json,
        demo,
        out_path,
    })
}

fn parse_watch(args: &[String], env_no_color: bool) -> Result<CliAction, CliParseError> {
    let mut format = StatusFormat::Json;
    let mut interval_ms: u64 = 1000;
    let mut count: Option<u32> = None;
    let mut demo = false;
    let mut no_color = env_no_color;
    let mut i = 0;

    while i < args.len() {
        let tok = args[i].as_str();
        match tok {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--json" => format = StatusFormat::Json,
            "--waybar" => format = StatusFormat::Waybar,
            "--tmux" => format = StatusFormat::Tmux,
            "--plain" => format = StatusFormat::Plain,
            "--demo" => demo = true,
            "--no-color" => no_color = true,
            _ if tok.starts_with("--interval=") => {
                let val = tok.trim_start_matches("--interval=");
                interval_ms = parse_interval_ms(val)?;
            }
            "--interval" | "-n" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| CliParseError(format!("Missing value for {}", tok)))?;
                interval_ms = parse_interval_ms(val)?;
            }
            _ if tok.starts_with("--count=") => {
                let val = tok.trim_start_matches("--count=");
                count = Some(parse_positive_count(val)?);
            }
            "--count" | "-c" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| CliParseError(format!("Missing value for {}", tok)))?;
                count = Some(parse_positive_count(val)?);
            }
            _ => {
                return Err(CliParseError(format!(
                    "Unknown argument '{}' for 'watch'",
                    tok
                )))
            }
        }
        i += 1;
    }

    Ok(CliAction::Watch {
        format,
        interval_ms,
        count,
        demo,
        no_color,
    })
}

fn parse_profile(args: &[String]) -> Result<CliAction, CliParseError> {
    if args.len() != 1 {
        return Err(CliParseError(
            "Usage: hachi profile <quiet|balanced|performance|next>".into(),
        ));
    }
    let val = args[0].trim().to_ascii_lowercase();
    let arg = match val.as_str() {
        "q" | "quiet" | "power-saver" | "powersaver" | "lowpower" => {
            ProfileCliArg::Set(PowerProfile::Quiet)
        }
        "b" | "bal" | "balanced" => ProfileCliArg::Set(PowerProfile::Balanced),
        "p" | "perf" | "performance" => ProfileCliArg::Set(PowerProfile::Performance),
        "next" | "cycle" => ProfileCliArg::Next,
        "-h" | "--help" => return Ok(CliAction::Help),
        _ => {
            return Err(CliParseError(format!(
                "Invalid profile '{}' (expected quiet, balanced, performance, or next)",
                args[0]
            )))
        }
    };
    Ok(CliAction::Profile(arg))
}

fn parse_limit(args: &[String]) -> Result<CliAction, CliParseError> {
    if args.len() != 1 {
        return Err(CliParseError("Usage: hachi limit <20..100>".into()));
    }
    if args[0] == "-h" || args[0] == "--help" {
        return Ok(CliAction::Help);
    }
    let val = args[0]
        .trim()
        .trim_end_matches('%')
        .parse::<u8>()
        .map_err(|_| {
            CliParseError(format!(
                "Invalid battery charge limit '{}' (expected integer 20..=100)",
                args[0]
            ))
        })?;
    if !(20..=100).contains(&val) {
        return Err(CliParseError(format!(
            "Battery charge limit {} is out of range (must be 20..=100)",
            val
        )));
    }
    Ok(CliAction::Limit(val))
}

fn parse_fan(args: &[String]) -> Result<CliAction, CliParseError> {
    if args.len() != 1 {
        return Err(CliParseError(
            "Usage: hachi fan <silent|balanced|aggressive|max|auto|custom>".into(),
        ));
    }
    if args[0] == "-h" || args[0] == "--help" {
        return Ok(CliAction::Help);
    }
    let act = match args[0].trim().to_ascii_lowercase().as_str() {
        "silent" | "quiet" => FanCliAction::Preset(FanPreset::Silent),
        "balanced" | "bal" => FanCliAction::Preset(FanPreset::Balanced),
        "aggressive" | "agg" => FanCliAction::Preset(FanPreset::Aggressive),
        "max" => FanCliAction::Preset(FanPreset::Max),
        "auto" | "off" | "disable" => FanCliAction::Enabled(false),
        "custom" | "on" | "enable" => FanCliAction::Enabled(true),
        _ => {
            let msg = format!(
                "Invalid fan target '{}' (expected silent|balanced|aggressive|max|auto|custom)",
                args[0]
            );
            return Err(CliParseError(msg));
        }
    };
    Ok(CliAction::Fan(act))
}

fn parse_gpu(args: &[String]) -> Result<CliAction, CliParseError> {
    if args.is_empty() {
        return Ok(CliAction::Gpu("status".into()));
    }
    if args.len() > 1 {
        return Err(CliParseError(
            "Usage: hachi gpu [status|integrated|hybrid|dedicated|vfio]".into(),
        ));
    }
    if args[0] == "-h" || args[0] == "--help" {
        return Ok(CliAction::Help);
    }
    let normalized = match args[0].trim().to_ascii_lowercase().as_str() {
        "status" => "status",
        "integrated" | "igpu" => "Integrated",
        "hybrid" => "Hybrid",
        "dedicated" | "dgpu" | "asusmuxdgpu" => "AsusMuxDgpu",
        "vfio" => "Vfio",
        _ => {
            return Err(CliParseError(format!(
                "Invalid GPU mode '{}' (expected status, integrated, hybrid, dedicated, or vfio)",
                args[0]
            )))
        }
    };
    Ok(CliAction::Gpu(normalized.to_string()))
}

fn parse_completions(args: &[String]) -> Result<CliAction, CliParseError> {
    if args.len() != 1 {
        return Err(CliParseError(
            "Usage: hachi completions <bash|zsh|fish>".into(),
        ));
    }
    if args[0] == "-h" || args[0] == "--help" {
        return Ok(CliAction::Help);
    }
    let shell = match args[0].trim().to_ascii_lowercase().as_str() {
        "bash" => ShellKind::Bash,
        "zsh" => ShellKind::Zsh,
        "fish" => ShellKind::Fish,
        _ => {
            return Err(CliParseError(format!(
                "Unsupported shell '{}' (expected bash, zsh, or fish)",
                args[0]
            )))
        }
    };
    Ok(CliAction::Completions(shell))
}

fn parse_tab(val: &str) -> Result<ActiveTab, CliParseError> {
    match val.trim().to_ascii_lowercase().as_str() {
        "1" | "overview" | "over" => Ok(ActiveTab::Overview),
        "2" | "hardware" | "hw" => Ok(ActiveTab::Hardware),
        "3" | "medianet" | "media" | "net" => Ok(ActiveTab::MediaNet),
        "4" | "system" | "sys" => Ok(ActiveTab::System),
        "5" | "processes" | "proc" | "procs" => Ok(ActiveTab::Processes),
        "6" | "toolbox" | "tools" | "diag" => Ok(ActiveTab::Toolbox),
        _ => Err(CliParseError(format!(
            "Unknown tab '{}' (expected 1-6 or overview/hardware/medianet/system/processes/toolbox)",
            val
        ))),
    }
}

fn parse_status_format(val: &str) -> Result<StatusFormat, CliParseError> {
    match val.trim().to_ascii_lowercase().as_str() {
        "plain" | "text" => Ok(StatusFormat::Plain),
        "json" => Ok(StatusFormat::Json),
        "waybar" => Ok(StatusFormat::Waybar),
        "tmux" => Ok(StatusFormat::Tmux),
        _ => Err(CliParseError(format!(
            "Unknown format '{}' (expected plain, json, waybar, or tmux)",
            val
        ))),
    }
}

fn parse_interval_ms(val: &str) -> Result<u64, CliParseError> {
    let secs = val
        .trim()
        .parse::<f64>()
        .map_err(|_| CliParseError(format!("Invalid interval '{}' (expected seconds)", val)))?;
    if !secs.is_finite() || secs <= 0.0 {
        return Err(CliParseError("Interval must be positive".into()));
    }
    Ok((secs * 1000.0).round().clamp(50.0, 60_000.0) as u64)
}

fn parse_positive_count(val: &str) -> Result<u32, CliParseError> {
    let n = val
        .trim()
        .parse::<u32>()
        .map_err(|_| CliParseError(format!("Invalid count '{}'", val)))?;
    if n == 0 {
        return Err(CliParseError("Count must be at least 1".into()));
    }
    Ok(n)
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

pub fn format_status_json(hw: &HardwareState, snap: &TelemetrySnapshot) -> String {
    let temp_json = snap
        .cpu_temp_c
        .map(|t| format!("{:.1}", t))
        .unwrap_or_else(|| "null".into());
    let nvme_json = snap
        .nvme_temp_c
        .map(|t| format!("{:.1}", t))
        .unwrap_or_else(|| "null".into());
    let is_demo = hw.backend == crate::daemon::HardwareBackend::Demo;
    format!(
        "{{\"version\":\"{}\",\"backend\":\"{}\",\"demo\":{},\"connected\":{},\"profile\":\"{}\",\"charge_limit\":{},\"battery_pct\":{},\"battery_status\":\"{}\",\"ac_online\":{},\"power_watts\":{:.1},\"cpu_pct\":{:.1},\"cpu_temp_c\":{},\"nvme_temp_c\":{},\"fan_rpm\":{},\"mem_used_mb\":{},\"mem_total_mb\":{},\"mem_pct\":{:.1},\"net_iface\":\"{}\",\"net_rx_kbs\":{:.1},\"net_tx_kbs\":{:.1},\"uptime_secs\":{},\"hostname\":\"{}\"}}",
        json_escape(env!("CARGO_PKG_VERSION")),
        json_escape(hw.backend.as_key()),
        is_demo,
        hw.connected,
        json_escape(hw.power_profile.as_str()),
        hw.charge_limit,
        snap.battery.capacity_pct,
        json_escape(&snap.battery.status),
        snap.battery.ac_online,
        snap.battery.power_watts,
        snap.cpu_usage_pct,
        temp_json,
        nvme_json,
        snap.primary_fan_rpm,
        snap.mem_used_mb,
        snap.mem_total_mb,
        snap.mem_pct,
        json_escape(&snap.net_iface),
        snap.net_rx_kbs,
        snap.net_tx_kbs,
        snap.uptime_secs,
        json_escape(&snap.hostname),
    )
}

pub fn format_status_waybar(hw: &HardwareState, snap: &TelemetrySnapshot) -> String {
    let temp_str = snap
        .cpu_temp_c
        .map(|t| format!("{:.0}°C", t))
        .unwrap_or_else(|| "--°C".into());
    let text = format!(
        "{} {} {}rpm",
        hw.power_profile.short_str(),
        temp_str,
        snap.primary_fan_rpm
    );
    let ram_gib = snap.mem_used_mb as f32 / 1024.0;
    let total_gib = snap.mem_total_mb as f32 / 1024.0;
    let tooltip = format!(
        "Hachi ({}) — {}\nProfile: {} | Limit: {}%\nCPU: {:.1}% ({}) | Fan: {} RPM\nRAM: {:.1}/{:.1} GiB ({:.0}%)\nBattery: {}% ({}, {:.1}W)\nNet: ↓{:.0} ↑{:.0} KB/s",
        hw.backend.badge_label(),
        if snap.product_name.is_empty() {
            &snap.hostname
        } else {
            &snap.product_name
        },
        hw.power_profile.as_str(),
        hw.charge_limit,
        snap.cpu_usage_pct,
        temp_str,
        snap.primary_fan_rpm,
        ram_gib,
        total_gib,
        snap.mem_pct,
        snap.battery.capacity_pct,
        if snap.battery.ac_online { "AC" } else { "BAT" },
        snap.battery.power_watts,
        snap.net_rx_kbs,
        snap.net_tx_kbs,
    );

    let mut classes = vec![hw.power_profile.as_str().to_ascii_lowercase()];
    if let Some(t) = snap.cpu_temp_c {
        if t >= 90.0 {
            classes.push("critical".into());
        } else if t >= 78.0 {
            classes.push("hot".into());
        }
    }
    if hw.backend == crate::daemon::HardwareBackend::Demo {
        classes.push("demo".into());
    }
    let percentage = snap.cpu_usage_pct.round().clamp(0.0, 100.0) as u8;

    format!(
        "{{\"text\":\"{}\",\"tooltip\":\"{}\",\"class\":\"{}\",\"percentage\":{}}}",
        json_escape(&text),
        json_escape(&tooltip),
        json_escape(&classes.join(" ")),
        percentage,
    )
}

pub fn format_status_tmux(hw: &HardwareState, snap: &TelemetrySnapshot, no_color: bool) -> String {
    let temp_str = snap
        .cpu_temp_c
        .map(|t| format!("{:.0}°C", t))
        .unwrap_or_else(|| "--°C".into());
    let bat_part = if snap.battery.present {
        format!(" {}%", snap.battery.capacity_pct)
    } else {
        String::new()
    };
    if no_color {
        format!(
            "{} {} {}rpm{}",
            hw.power_profile.short_str(),
            temp_str,
            snap.primary_fan_rpm,
            bat_part
        )
    } else {
        let prof_col = match hw.power_profile {
            PowerProfile::Quiet => "magenta",
            PowerProfile::Balanced => "cyan",
            PowerProfile::Performance => "red",
        };
        let temp_col = match snap.cpu_temp_c {
            Some(t) if t >= 85.0 => "red",
            Some(t) if t >= 70.0 => "yellow",
            _ => "green",
        };
        format!(
            "#[fg={}]{}#[default] #[fg={}]{}#[default] {}rpm{}",
            prof_col,
            hw.power_profile.short_str(),
            temp_col,
            temp_str,
            snap.primary_fan_rpm,
            bat_part
        )
    }
}

pub fn format_status_plain(
    hw: &HardwareState,
    snap: &TelemetrySnapshot,
    use_color: bool,
) -> String {
    let (c_bold, c_cyan, c_accent, c_dim, c_reset) = if use_color {
        ("\x1b[1m", "\x1b[36m", "\x1b[33m", "\x1b[2m", "\x1b[0m")
    } else {
        ("", "", "", "", "")
    };
    let temp = snap
        .cpu_temp_c
        .map(|t| format!("{:.1}°C", t))
        .unwrap_or_else(|| "--".into());
    let host = if snap.product_name.is_empty() {
        &snap.hostname
    } else {
        &snap.product_name
    };
    let bat = if snap.battery.present {
        format!(
            "{}% ({}, {:.1}W, limit {}%)",
            snap.battery.capacity_pct,
            if snap.battery.ac_online { "AC" } else { "BAT" },
            snap.battery.power_watts,
            hw.charge_limit
        )
    } else {
        format!("N/A (limit {}%)", hw.charge_limit)
    };
    format!(
        "{c_bold}{c_cyan}HACHI{c_reset} [{backend}] {host}\n  {c_dim}Profile:{c_reset} {c_accent}{prof}{c_reset}   {c_dim}CPU:{c_reset} {cpu:.1}% ({temp})   {c_dim}Fan:{c_reset} {rpm} RPM\n  {c_dim}Memory:{c_reset}  {mu:.1}/{mt:.1} GiB ({mp:.0}%)   {c_dim}Net:{c_reset} ↓{rx:.0} ↑{tx:.0} KB/s\n  {c_dim}Battery:{c_reset} {bat}",
        backend = hw.backend.badge_label(),
        prof = hw.power_profile,
        cpu = snap.cpu_usage_pct,
        rpm = snap.primary_fan_rpm,
        mu = snap.mem_used_mb as f32 / 1024.0,
        mt = snap.mem_total_mb as f32 / 1024.0,
        mp = snap.mem_pct,
        rx = snap.net_rx_kbs,
        tx = snap.net_tx_kbs,
    )
}

pub fn help_text() -> &'static str {
    concat!(
        "hachi ",
        env!("CARGO_PKG_VERSION"),
        " — Ronin Cyberpunk Control Center for ASUS & Linux\n\n",
        "USAGE:\n",
        "  hachi [OPTIONS]              Launch interactive 60 FPS TUI\n",
        "  hachi <COMMAND> [ARGS]       Run headless CLI / Waybar / script commands\n\n",
        "TUI OPTIONS:\n",
        "  --demo                       Run live interactive hardware sandbox\n",
        "  --tab <1-6|name>             Start on overview|hardware|medianet|system|processes|toolbox\n",
        "  --theme <name>               Use built-in (ronin, native, tokyo, ...) or custom theme\n",
        "  --transparent                Enable Color::Reset glass terminal canvas\n",
        "  --no-fx / --reduced-motion   Disable ambient particles / snap springs immediately\n",
        "  --compact / --spacious       Override layout density\n",
        "  --no-color                   Monochrome output (also honors NO_COLOR=1)\n",
        "  --perf                       Show live render FPS / frame-time / idle pacing HUD\n",
        "  -h, --help / -V, --version   Show help or version\n\n",
        "SUBCOMMANDS:\n",
        "  status [--json|--waybar|--tmux|--plain] [--demo] [--no-color]\n",
        "  watch  [--interval <secs>] [--count <n>] [--json|--waybar|--tmux] [--demo]\n",
        "  profile <quiet|balanced|performance|next>\n",
        "  limit <20..100>\n",
        "  fan <silent|balanced|aggressive|max|auto|custom>\n",
        "  gpu [status|integrated|hybrid|dedicated|vfio]\n",
        "  export [--md|--json] [--demo] [--out <file>]\n",
        "  themes\n",
        "  completions <bash|zsh|fish>\n",
    )
}

pub fn generate_completions(shell: ShellKind) -> &'static str {
    match shell {
        ShellKind::Bash => {
            r#"_hachi_completions() {
    local cur prev
    cur="${COMP_WORDS[COMP_CWORD]}"
    prev="${COMP_WORDS[COMP_CWORD-1]}"
    local cmds="status watch profile limit fan gpu export themes completions help"
    local opts="--demo --tab --theme --transparent --no-transparent --no-fx --reduced-motion --compact --spacious --no-color --perf --help --version"
    if [[ ${COMP_CWORD} -eq 1 ]]; then
        COMPREPLY=( $(compgen -W "${cmds} ${opts}" -- "${cur}") )
        return 0
    fi
    case "${COMP_WORDS[1]}" in
        status) COMPREPLY=( $(compgen -W "--json --waybar --tmux --plain --demo --no-color" -- "${cur}") ) ;;
        watch) COMPREPLY=( $(compgen -W "--json --waybar --tmux --plain --interval --count --demo --no-color" -- "${cur}") ) ;;
        profile) COMPREPLY=( $(compgen -W "quiet balanced performance next" -- "${cur}") ) ;;
        fan) COMPREPLY=( $(compgen -W "silent balanced aggressive max auto custom" -- "${cur}") ) ;;
        gpu) COMPREPLY=( $(compgen -W "status integrated hybrid dedicated vfio" -- "${cur}") ) ;;
        export) COMPREPLY=( $(compgen -W "--md --markdown --json --demo --out" -- "${cur}") ) ;;
        completions) COMPREPLY=( $(compgen -W "bash zsh fish" -- "${cur}") ) ;;
        *)
            case "${prev}" in
                --tab) COMPREPLY=( $(compgen -W "overview hardware medianet system processes toolbox" -- "${cur}") ) ;;
                --theme) COMPREPLY=( $(compgen -W "ronin golden_hachi sakura_dusk emerald_matrix tokyo_night catppuccin_mocha kanagawa native" -- "${cur}") ) ;;
                *) COMPREPLY=( $(compgen -W "${opts}" -- "${cur}") ) ;;
            esac
            ;;
    esac
}
complete -F _hachi_completions hachi
"#
        }
        ShellKind::Zsh => {
            r#"#compdef hachi
local -a subcommands
subcommands=(
  'status:Print one-shot system & hardware status'
  'watch:Stream telemetry continuously'
  'profile:Set or cycle power profile'
  'limit:Set battery charge limit (20-100)'
  'fan:Set fan preset or auto/custom mode'
  'gpu:Query or set supergfxctl GPU mode'
  'export:Export Markdown or JSON diagnostic snapshot'
  'themes:List built-in and custom TOML themes'
  'completions:Generate shell completions'
)
_arguments \
  '--demo[Run live interactive hardware sandbox]' \
  '--tab[Initial tab]:tab:(overview hardware medianet system processes toolbox)' \
  '--theme[Theme preset or custom TOML key]:theme:(ronin golden_hachi sakura_dusk emerald_matrix tokyo_night catppuccin_mocha kanagawa native)' \
  '--transparent[Use terminal transparent background]' \
  '--no-fx[Disable ambient particles]' \
  '--reduced-motion[Disable springs and transitions]' \
  '--compact[Compact layout density]' \
  '--spacious[Spacious layout density]' \
  '--no-color[Disable ANSI colors]' \
  '--perf[Show render timing HUD]' \
  '(-h --help)'{-h,--help}'[Show help]' \
  '(-V --version)'{-V,--version}'[Show version]' \
  '1: :->cmds' \
  '*::arg:->args'
case $state in
  cmds) _describe 'command' subcommands ;;
esac
"#
        }
        ShellKind::Fish => {
            r#"complete -c hachi -f
complete -c hachi -n "__fish_use_subcommand" -a "status" -d "Print one-shot telemetry"
complete -c hachi -n "__fish_use_subcommand" -a "watch" -d "Stream telemetry continuously"
complete -c hachi -n "__fish_use_subcommand" -a "profile" -d "Set or cycle power profile"
complete -c hachi -n "__fish_use_subcommand" -a "limit" -d "Set battery charge limit"
complete -c hachi -n "__fish_use_subcommand" -a "fan" -d "Apply fan preset or toggle"
complete -c hachi -n "__fish_use_subcommand" -a "gpu" -d "Query or switch GPU mode"
complete -c hachi -n "__fish_use_subcommand" -a "export" -d "Export diagnostic snapshot"
complete -c hachi -n "__fish_use_subcommand" -a "themes" -d "List available themes"
complete -c hachi -n "__fish_use_subcommand" -a "completions" -d "Print shell completions"
complete -c hachi -l demo -d "Run live interactive sandbox"
complete -c hachi -l transparent -d "Transparent background"
complete -c hachi -l no-fx -d "Disable ambient particles"
complete -c hachi -l reduced-motion -d "Disable smooth animations"
complete -c hachi -l no-color -d "Monochrome output"
complete -c hachi -l perf -d "Show render FPS HUD"
complete -c hachi -l tab -xa "overview hardware medianet system processes toolbox"
complete -c hachi -l theme -xa "ronin golden_hachi sakura_dusk emerald_matrix tokyo_night catppuccin_mocha kanagawa native"
complete -c hachi -n "__fish_seen_subcommand_from profile" -xa "quiet balanced performance next"
complete -c hachi -n "__fish_seen_subcommand_from fan" -xa "silent balanced aggressive max auto custom"
complete -c hachi -n "__fish_seen_subcommand_from gpu" -xa "status integrated hybrid dedicated vfio"
complete -c hachi -n "__fish_seen_subcommand_from completions" -xa "bash zsh fish"
"#
        }
    }
}

pub async fn execute_headless(action: CliAction) -> i32 {
    match action {
        CliAction::Help => {
            println!("{}", help_text());
            0
        }
        CliAction::Version => {
            println!("hachi {}", env!("CARGO_PKG_VERSION"));
            0
        }
        CliAction::Status {
            format,
            demo,
            no_color,
        } => {
            let (hw, snap) = if demo {
                DemoSim::snapshot_once()
            } else {
                tokio::join!(probe_hardware_once(), collect_snapshot_once())
            };
            let use_color = !no_color && io::stdout().is_terminal();
            let line = format_status_output(format, &hw, &snap, no_color, use_color);
            println!("{}", line);
            0
        }
        CliAction::Watch {
            format,
            interval_ms,
            count,
            demo,
            no_color,
        } => {
            let mut sim = demo.then(DemoSim::new);
            let mut sampler = if demo {
                None
            } else {
                Some(LiveSampler::new().await)
            };
            let (mut hw, mut snap) = if demo {
                DemoSim::snapshot_once()
            } else {
                (
                    probe_hardware_once().await,
                    sampler.as_mut().map(|s| s.sample()).unwrap_or_default(),
                )
            };
            let mut history = TelemetryHistory::new();
            let mut procs = Default::default();
            let mut iter: u32 = 0;
            let use_color = !no_color && io::stdout().is_terminal();

            loop {
                if iter > 0 {
                    if let Some(ref mut d) = sim {
                        let total_secs = (interval_ms as f32 / 1000.0).max(0.25);
                        let steps = ((total_secs / 0.1).ceil() as usize).clamp(1, 50);
                        let step_dt = total_secs / steps as f32;
                        for _ in 0..steps {
                            d.step(step_dt, &hw, &mut snap, &mut history, &mut procs);
                        }
                    } else if let Some(ref mut s) = sampler {
                        snap = s.sample();
                        if iter.is_multiple_of(5) {
                            hw = probe_hardware_once().await;
                        }
                    }
                }
                let out = format_status_output(format, &hw, &snap, no_color, use_color);
                if writeln!(io::stdout(), "{}", out).is_err() || io::stdout().flush().is_err() {
                    break;
                }
                iter += 1;
                if count.is_some_and(|max| iter >= max) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(interval_ms)).await;
            }
            0
        }
        CliAction::Profile(arg) => {
            let target = match arg {
                ProfileCliArg::Set(p) => p,
                ProfileCliArg::Next => probe_hardware_once().await.power_profile.cycle_next(),
            };
            match cli_set_power_profile(target).await {
                Ok(msg) => {
                    println!("{}", msg);
                    0
                }
                Err(e) => {
                    eprintln!("error: {}", e);
                    1
                }
            }
        }
        CliAction::Limit(limit) => match cli_set_charge_limit(limit).await {
            Ok(msg) => {
                println!("{}", msg);
                0
            }
            Err(e) => {
                eprintln!("error: {}", e);
                1
            }
        },
        CliAction::Fan(act) => {
            let res = match act {
                FanCliAction::Preset(p) => cli_set_fan_preset(p).await,
                FanCliAction::Enabled(en) => cli_set_fan_enabled(en).await,
            };
            match res {
                Ok(msg) => {
                    println!("{}", msg);
                    0
                }
                Err(e) => {
                    eprintln!("error: {}", e);
                    1
                }
            }
        }
        CliAction::Gpu(mode) => run_gpu_cli(&mode).await,
        CliAction::Export {
            json,
            demo,
            out_path,
        } => {
            let (hw, snap, tools, toolbox) = if demo {
                DemoSim::snapshot_full_demo()
            } else {
                let avail = ToolAvailability::detect();
                let (hw, snap, sysinfo, disks, health, net) = tokio::join!(
                    probe_hardware_once(),
                    collect_snapshot_once(),
                    fetch_sysinfo(&avail),
                    fetch_disks(&avail),
                    fetch_health(&avail, false),
                    fetch_net(&avail),
                );
                let tools = ToolsState {
                    available: avail,
                    ..Default::default()
                };
                let toolbox = ToolboxState {
                    sysinfo,
                    disks,
                    health,
                    net,
                    ..Default::default()
                };
                (hw, snap, tools, toolbox)
            };
            let alerts = evaluate_diagnostics(&hw, &snap, &tools, &toolbox);
            let payload = if json {
                build_diagnostic_json(&hw, &snap, &tools, &toolbox, &alerts)
            } else {
                build_diagnostic_markdown(&hw, &snap, &tools, &toolbox, &alerts)
            };
            if let Some(path) = out_path {
                match std::fs::write(&path, &payload) {
                    Ok(_) => {
                        let abs = std::fs::canonicalize(&path)
                            .unwrap_or_else(|_| std::path::PathBuf::from(&path));
                        if io::stdout().is_terminal() {
                            let url = format!("file://{}", abs.display());
                            println!(
                                "Exported diagnostic snapshot -> {}",
                                format_osc8_link(&url, &path)
                            );
                        } else {
                            println!("Exported diagnostic snapshot -> {}", abs.display());
                        }
                        0
                    }
                    Err(e) => {
                        eprintln!("Failed to write '{}': {}", path, e);
                        1
                    }
                }
            } else {
                println!("{}", payload);
                0
            }
        }
        CliAction::Themes => {
            println!("Built-in themes:");
            for preset in ThemePreset::all() {
                println!("  {:<18} {}", preset.as_key(), preset.name());
            }
            let custom = load_custom_themes();
            if let Some(dir) = themes_dir() {
                println!("\nCustom themes ({}):", dir.display());
                if custom.is_empty() {
                    println!("  (none — place *.toml files here)");
                } else {
                    for t in custom {
                        println!("  custom:{:<11} {}", t.key, t.name);
                    }
                }
            }
            0
        }
        CliAction::Completions(shell) => {
            print!("{}", generate_completions(shell));
            0
        }
        CliAction::RunTui(_) => 0,
    }
}

fn format_status_output(
    format: StatusFormat,
    hw: &HardwareState,
    snap: &TelemetrySnapshot,
    no_color: bool,
    use_color: bool,
) -> String {
    match format {
        StatusFormat::Plain => format_status_plain(hw, snap, use_color),
        StatusFormat::Json => format_status_json(hw, snap),
        StatusFormat::Waybar => format_status_waybar(hw, snap),
        StatusFormat::Tmux => format_status_tmux(hw, snap, no_color),
    }
}

async fn run_gpu_cli(mode: &str) -> i32 {
    if mode == "status" {
        match tokio::process::Command::new("supergfxctl")
            .arg("-g")
            .output()
            .await
        {
            Ok(out) if out.status.success() => {
                println!("{}", String::from_utf8_lossy(&out.stdout).trim());
                0
            }
            Ok(out) => {
                eprintln!("{}", String::from_utf8_lossy(&out.stderr).trim());
                1
            }
            Err(e) => {
                eprintln!("supergfxctl unavailable: {}", e);
                1
            }
        }
    } else {
        match tokio::process::Command::new("supergfxctl")
            .args(["-m", mode])
            .output()
            .await
        {
            Ok(out) if out.status.success() => {
                let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if msg.is_empty() {
                    println!("Requested GPU mode: {}", mode);
                } else {
                    println!("{}", msg);
                }
                0
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                eprintln!(
                    "{}",
                    if err.is_empty() {
                        String::from_utf8_lossy(&out.stdout).trim().to_string()
                    } else {
                        err
                    }
                );
                1
            }
            Err(e) => {
                eprintln!("supergfxctl unavailable: {}", e);
                1
            }
        }
    }
}
