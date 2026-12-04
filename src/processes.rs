use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, Instant};

use tokio::process::Command;
use tokio::sync::{broadcast, mpsc};

/// Sort columns for the Processes table
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProcessSortBy {
    #[default]
    Cpu,
    Memory,
    Pid,
    Program,
    Command,
    Threads,
    User,
}

impl ProcessSortBy {
    pub fn all() -> [Self; 7] {
        [
            Self::Cpu,
            Self::Memory,
            Self::Pid,
            Self::Program,
            Self::Command,
            Self::Threads,
            Self::User,
        ]
    }

    pub fn next(self) -> Self {
        match self {
            Self::Cpu => Self::Memory,
            Self::Memory => Self::Pid,
            Self::Pid => Self::Program,
            Self::Program => Self::Command,
            Self::Command => Self::Threads,
            Self::Threads => Self::User,
            Self::User => Self::Cpu,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Cpu => Self::User,
            Self::Memory => Self::Cpu,
            Self::Pid => Self::Memory,
            Self::Program => Self::Pid,
            Self::Command => Self::Program,
            Self::Threads => Self::Command,
            Self::User => Self::Threads,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU%",
            Self::Memory => "Mem",
            Self::Pid => "PID",
            Self::Program => "Program",
            Self::Command => "Command",
            Self::Threads => "Thr",
            Self::User => "User",
        }
    }

    pub fn default_descending(self) -> bool {
        matches!(self, Self::Cpu | Self::Memory | Self::Threads)
    }
}

/// Interactive view options matching btop's process table controls
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessViewOptions {
    pub sort_by: ProcessSortBy,
    pub reverse: bool,
    pub tree_mode: bool,
    pub tree_aggregate: bool,
    pub per_core_cpu: bool,
    pub mem_as_percent: bool,
    pub user_only: bool,
    pub filter: String,
    pub collapsed_pids: HashSet<u32>,
}

impl Default for ProcessViewOptions {
    fn default() -> Self {
        Self {
            sort_by: ProcessSortBy::Cpu,
            reverse: false,
            tree_mode: false,
            tree_aggregate: true,
            per_core_cpu: false,
            mem_as_percent: false,
            user_only: false,
            filter: String::new(),
            collapsed_pids: HashSet::new(),
        }
    }
}

/// POSIX signal specification for the btop signal picker
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignalSpec {
    pub num: u8,
    pub name: &'static str,
    pub severity: &'static str,
    pub desc: &'static str,
}

pub const COMMON_SIGNALS: &[SignalSpec] = &[
    SignalSpec {
        num: 15,
        name: "SIGTERM",
        severity: "GRACEFUL",
        desc: "Request clean shutdown",
    },
    SignalSpec {
        num: 9,
        name: "SIGKILL",
        severity: "FORCE",
        desc: "Immediate termination (uncatchable)",
    },
    SignalSpec {
        num: 2,
        name: "SIGINT",
        severity: "INT",
        desc: "Interrupt (Ctrl+C equivalent)",
    },
    SignalSpec {
        num: 1,
        name: "SIGHUP",
        severity: "RELOAD",
        desc: "Hangup / reload daemon config",
    },
    SignalSpec {
        num: 19,
        name: "SIGSTOP",
        severity: "PAUSE",
        desc: "Freeze process execution",
    },
    SignalSpec {
        num: 18,
        name: "SIGCONT",
        severity: "RESUME",
        desc: "Resume stopped process",
    },
    SignalSpec {
        num: 10,
        name: "SIGUSR1",
        severity: "USER",
        desc: "User-defined signal 1",
    },
    SignalSpec {
        num: 12,
        name: "SIGUSR2",
        severity: "USER",
        desc: "User-defined signal 2",
    },
    SignalSpec {
        num: 3,
        name: "SIGQUIT",
        severity: "DUMP",
        desc: "Quit and generate core dump",
    },
    SignalSpec {
        num: 6,
        name: "SIGABRT",
        severity: "ABORT",
        desc: "Abort execution immediately",
    },
];

/// I/O scheduling class for `ionice`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IoNiceClass {
    #[default]
    BestEffort,
    Idle,
    Realtime,
}

impl IoNiceClass {
    pub fn as_flag(self) -> &'static str {
        match self {
            Self::Realtime => "1",
            Self::BestEffort => "2",
            Self::Idle => "3",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::BestEffort => "Best-Effort",
            Self::Idle => "Idle",
            Self::Realtime => "Realtime",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::BestEffort => Self::Idle,
            Self::Idle => Self::Realtime,
            Self::Realtime => Self::BestEffort,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::BestEffort => Self::Realtime,
            Self::Idle => Self::BestEffort,
            Self::Realtime => Self::Idle,
        }
    }
}

/// Per-process metrics gathered from `/proc/<pid>`
#[derive(Debug, Clone, Default)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub cmdline: String,
    pub user: String,
    pub uid: u32,
    pub state: char,
    pub threads: u32,
    pub nice: i32,
    pub priority: i32,
    pub cpu_pct_total: f32,
    pub cpu_time_secs: f64,
    pub mem_rss_bytes: u64,
    pub mem_vsize_bytes: u64,
    pub mem_swap_bytes: u64,
    pub mem_pct: f32,
    pub io_read_bps: Option<f32>,
    pub io_write_bps: Option<f32>,
    pub io_read_total: Option<u64>,
    pub io_write_total: Option<u64>,
}

/// Deep inspector payload collected only for the single inspected PID
#[derive(Debug, Clone, Default)]
pub struct ProcessDetail {
    pub pid: u32,
    pub parent_name: String,
    pub exe_path: String,
    pub cwd: String,
    pub fd_count: Option<usize>,
    pub oom_score: Option<i32>,
    pub rss_anon_bytes: u64,
    pub rss_file_bytes: u64,
    pub rss_shmem_bytes: u64,
    pub voluntary_ctxt_switches: u64,
    pub nonvoluntary_ctxt_switches: u64,
    pub cpu_history: VecDeque<f32>,
    pub mem_mb_history: VecDeque<f32>,
}

/// Aggregate process summary for the Processes tab ribbon
#[derive(Debug, Clone, Default)]
pub struct ProcessSummary {
    pub total: usize,
    pub running: usize,
    pub sleeping: usize,
    pub idle: usize,
    pub stopped: usize,
    pub zombie: usize,
    pub total_threads: u64,
    pub num_cores: usize,
    pub mem_total_bytes: u64,
    pub current_user: String,
}

/// Complete snapshot emitted by `ProcessActor`
#[derive(Debug, Clone, Default)]
pub struct ProcessSnapshot {
    pub processes: Vec<ProcessInfo>,
    pub summary: ProcessSummary,
    pub detail: Option<ProcessDetail>,
}

/// Resolved row ready for table rendering (flat or hierarchical tree)
#[derive(Debug, Clone)]
pub struct VisibleProcessRow {
    pub info: ProcessInfo,
    pub display_cpu: f32,
    pub display_mem_bytes: u64,
    pub display_mem_pct: f32,
    pub tree_prefix: String,
    pub has_children: bool,
    pub is_collapsed: bool,
    pub depth: usize,
}

// =============================================================================
// Pure Filtering, Sorting, & Tree Construction (btop semantics)
// =============================================================================

/// Build filtered, sorted, flat-or-tree rows from a `ProcessSnapshot`.
pub(crate) fn build_visible_rows(
    snapshot: &ProcessSnapshot,
    opts: &ProcessViewOptions,
) -> Vec<VisibleProcessRow> {
    let cores = snapshot.summary.num_cores.max(1) as f32;
    let total_mem = snapshot.summary.mem_total_bytes.max(1) as f32;

    let mut include_terms = Vec::new();
    let mut exclude_terms = Vec::new();
    for raw in opts.filter.split_whitespace() {
        let lower = raw.to_ascii_lowercase();
        if let Some(neg) = lower.strip_prefix('!') {
            if !neg.is_empty() {
                exclude_terms.push(neg.to_string());
            }
        } else {
            include_terms.push(lower);
        }
    }

    let matches_proc = |p: &ProcessInfo| -> bool {
        if opts.user_only
            && !snapshot.summary.current_user.is_empty()
            && p.user != snapshot.summary.current_user
        {
            return false;
        }
        if include_terms.is_empty() && exclude_terms.is_empty() {
            return true;
        }
        let pid_str = p.pid.to_string();
        let name_l = p.name.to_ascii_lowercase();
        let cmd_l = p.cmdline.to_ascii_lowercase();
        let user_l = p.user.to_ascii_lowercase();

        let matches_term = |t: &str| {
            pid_str.contains(t) || name_l.contains(t) || cmd_l.contains(t) || user_l.contains(t)
        };

        for ex in &exclude_terms {
            if matches_term(ex) {
                return false;
            }
        }
        for inc in &include_terms {
            if !matches_term(inc) {
                return false;
            }
        }
        true
    };

    let filtered: Vec<&ProcessInfo> = snapshot
        .processes
        .iter()
        .filter(|p| matches_proc(p))
        .collect();

    if !opts.tree_mode {
        let mut sorted = filtered;
        sorted.sort_by(|a, b| compare_procs(a, b, opts.sort_by, opts.reverse));
        return sorted
            .into_iter()
            .map(|p| VisibleProcessRow {
                display_cpu: if opts.per_core_cpu {
                    p.cpu_pct_total * cores
                } else {
                    p.cpu_pct_total
                },
                display_mem_bytes: p.mem_rss_bytes,
                display_mem_pct: p.mem_pct,
                tree_prefix: String::new(),
                has_children: false,
                is_collapsed: false,
                depth: 0,
                info: p.clone(),
            })
            .collect();
    }

    // Tree mode construction
    let by_pid: HashMap<u32, &ProcessInfo> = filtered.iter().map(|p| (p.pid, *p)).collect();
    let mut children_map: HashMap<u32, Vec<&ProcessInfo>> = HashMap::new();
    let mut roots: Vec<&ProcessInfo> = Vec::new();

    for &p in &filtered {
        if p.ppid != 0 && p.ppid != p.pid && by_pid.contains_key(&p.ppid) {
            children_map.entry(p.ppid).or_default().push(p);
        } else {
            roots.push(p);
        }
    }

    // Compute subtree rollups if tree_aggregate is enabled
    let mut agg_cpu: HashMap<u32, f32> = HashMap::new();
    let mut agg_mem: HashMap<u32, u64> = HashMap::new();
    if opts.tree_aggregate {
        let mut memo_visiting = HashSet::new();
        for &p in &filtered {
            compute_subtree_totals(
                p.pid,
                &by_pid,
                &children_map,
                &mut agg_cpu,
                &mut agg_mem,
                &mut memo_visiting,
            );
        }
    }

    // Sort roots and every sibling list cleanly
    let cmp_tree = |a: &&ProcessInfo, b: &&ProcessInfo| -> Ordering {
        if opts.tree_aggregate {
            match opts.sort_by {
                ProcessSortBy::Cpu => {
                    let ca = agg_cpu.get(&a.pid).copied().unwrap_or(a.cpu_pct_total);
                    let cb = agg_cpu.get(&b.pid).copied().unwrap_or(b.cpu_pct_total);
                    let ord = ca.partial_cmp(&cb).unwrap_or(Ordering::Equal).reverse();
                    let ord = if opts.reverse { ord.reverse() } else { ord };
                    ord.then_with(|| a.pid.cmp(&b.pid))
                }
                ProcessSortBy::Memory => {
                    let ma = agg_mem.get(&a.pid).copied().unwrap_or(a.mem_rss_bytes);
                    let mb = agg_mem.get(&b.pid).copied().unwrap_or(b.mem_rss_bytes);
                    let ord = ma.cmp(&mb).reverse();
                    let ord = if opts.reverse { ord.reverse() } else { ord };
                    ord.then_with(|| a.pid.cmp(&b.pid))
                }
                _ => compare_procs(a, b, opts.sort_by, opts.reverse),
            }
        } else {
            compare_procs(a, b, opts.sort_by, opts.reverse)
        }
    };

    roots.sort_by(cmp_tree);
    for list in children_map.values_mut() {
        list.sort_by(cmp_tree);
    }

    let mut rows = Vec::with_capacity(filtered.len());
    let mut visited = HashSet::new();
    let root_count = roots.len();
    for (idx, root) in roots.into_iter().enumerate() {
        let _ = (idx, root_count);
        emit_tree_node(
            root,
            "",
            0,
            true,
            true,
            &children_map,
            &agg_cpu,
            &agg_mem,
            opts,
            cores,
            total_mem,
            &mut visited,
            &mut rows,
        );
    }

    rows
}

fn compute_subtree_totals(
    pid: u32,
    by_pid: &HashMap<u32, &ProcessInfo>,
    children_map: &HashMap<u32, Vec<&ProcessInfo>>,
    agg_cpu: &mut HashMap<u32, f32>,
    agg_mem: &mut HashMap<u32, u64>,
    visiting: &mut HashSet<u32>,
) -> (f32, u64) {
    if let (Some(&c), Some(&m)) = (agg_cpu.get(&pid), agg_mem.get(&pid)) {
        return (c, m);
    }
    if !visiting.insert(pid) {
        return (0.0, 0);
    }
    let Some(proc_info) = by_pid.get(&pid) else {
        visiting.remove(&pid);
        return (0.0, 0);
    };
    let mut cpu_sum = proc_info.cpu_pct_total;
    let mut mem_sum = proc_info.mem_rss_bytes;
    if let Some(children) = children_map.get(&pid) {
        for ch in children {
            let (cc, cm) =
                compute_subtree_totals(ch.pid, by_pid, children_map, agg_cpu, agg_mem, visiting);
            cpu_sum += cc;
            mem_sum = mem_sum.saturating_add(cm);
        }
    }
    visiting.remove(&pid);
    agg_cpu.insert(pid, cpu_sum);
    agg_mem.insert(pid, mem_sum);
    (cpu_sum, mem_sum)
}

#[allow(clippy::too_many_arguments)]
fn emit_tree_node(
    proc_info: &ProcessInfo,
    ancestor_prefix: &str,
    depth: usize,
    is_root: bool,
    is_last: bool,
    children_map: &HashMap<u32, Vec<&ProcessInfo>>,
    agg_cpu: &HashMap<u32, f32>,
    agg_mem: &HashMap<u32, u64>,
    opts: &ProcessViewOptions,
    cores: f32,
    total_mem: f32,
    visited: &mut HashSet<u32>,
    out: &mut Vec<VisibleProcessRow>,
) {
    if !visited.insert(proc_info.pid) {
        return;
    }

    let children = children_map.get(&proc_info.pid);
    let has_children = children.map(|c| !c.is_empty()).unwrap_or(false);
    let is_collapsed = has_children && opts.collapsed_pids.contains(&proc_info.pid);

    let tree_prefix = if is_root {
        String::new()
    } else if is_last {
        format!("{}└─ ", ancestor_prefix)
    } else {
        format!("{}├─ ", ancestor_prefix)
    };

    let raw_cpu = if opts.tree_aggregate {
        agg_cpu
            .get(&proc_info.pid)
            .copied()
            .unwrap_or(proc_info.cpu_pct_total)
    } else {
        proc_info.cpu_pct_total
    };
    let raw_mem = if opts.tree_aggregate {
        agg_mem
            .get(&proc_info.pid)
            .copied()
            .unwrap_or(proc_info.mem_rss_bytes)
    } else {
        proc_info.mem_rss_bytes
    };

    let display_cpu = if opts.per_core_cpu {
        raw_cpu * cores
    } else {
        raw_cpu
    };
    let display_mem_pct = ((raw_mem as f32 / total_mem) * 100.0).clamp(0.0, 100.0);

    out.push(VisibleProcessRow {
        info: proc_info.clone(),
        display_cpu,
        display_mem_bytes: raw_mem,
        display_mem_pct,
        tree_prefix,
        has_children,
        is_collapsed,
        depth,
    });

    if !is_collapsed {
        if let Some(kids) = children {
            let child_ancestor_prefix = if is_root {
                String::new()
            } else if is_last {
                format!("{}   ", ancestor_prefix)
            } else {
                format!("{}│  ", ancestor_prefix)
            };
            let count = kids.len();
            for (idx, &kid) in kids.iter().enumerate() {
                emit_tree_node(
                    kid,
                    &child_ancestor_prefix,
                    depth + 1,
                    false,
                    idx + 1 == count,
                    children_map,
                    agg_cpu,
                    agg_mem,
                    opts,
                    cores,
                    total_mem,
                    visited,
                    out,
                );
            }
        }
    }
}

fn compare_procs(
    a: &ProcessInfo,
    b: &ProcessInfo,
    sort_by: ProcessSortBy,
    reverse: bool,
) -> Ordering {
    let base = match sort_by {
        ProcessSortBy::Cpu => b
            .cpu_pct_total
            .partial_cmp(&a.cpu_pct_total)
            .unwrap_or(Ordering::Equal),
        ProcessSortBy::Memory => b.mem_rss_bytes.cmp(&a.mem_rss_bytes),
        ProcessSortBy::Pid => a.pid.cmp(&b.pid),
        ProcessSortBy::Program => a
            .name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase()),
        ProcessSortBy::Command => a
            .cmdline
            .to_ascii_lowercase()
            .cmp(&b.cmdline.to_ascii_lowercase()),
        ProcessSortBy::Threads => b.threads.cmp(&a.threads),
        ProcessSortBy::User => a
            .user
            .to_ascii_lowercase()
            .cmp(&b.user.to_ascii_lowercase()),
    };

    let directed = if reverse { base.reverse() } else { base };
    directed.then_with(|| a.pid.cmp(&b.pid))
}

// =============================================================================
// Pure, Testable `/proc` Parsers & Formatting Helpers
// =============================================================================

/// Parsed fields from `/proc/<pid>/stat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedPidStat {
    pub pid: u32,
    pub comm: String,
    pub state: char,
    pub ppid: u32,
    pub utime: u64,
    pub stime: u64,
    pub priority: i32,
    pub nice: i32,
    pub threads: u32,
    pub starttime: u64,
    pub vsize_bytes: u64,
    pub rss_pages: u64,
}

/// Parse `/proc/<pid>/stat`, safely handling comm names containing spaces or nested `(...)`.
pub(crate) fn parse_pid_stat(content: &str) -> Option<ParsedPidStat> {
    let lparen = content.find('(')?;
    let rparen = content.rfind(')')?;
    if rparen <= lparen {
        return None;
    }
    let pid = content[..lparen].trim().parse::<u32>().ok()?;
    let comm = content[lparen + 1..rparen].to_string();
    let rest = content.get(rparen + 1..)?.trim();
    let fields: Vec<&str> = rest.split_whitespace().collect();
    if fields.len() < 22 {
        return None;
    }

    let state = fields[0].chars().next().unwrap_or('?');
    let ppid = fields[1].parse::<u32>().ok()?;
    let utime = fields[11].parse::<u64>().ok()?;
    let stime = fields[12].parse::<u64>().ok()?;
    let priority = fields[15].parse::<i32>().unwrap_or(20);
    let nice = fields[16].parse::<i32>().unwrap_or(0);
    let threads = fields[17].parse::<u32>().unwrap_or(1);
    let starttime = fields[19].parse::<u64>().unwrap_or(0);
    let vsize_bytes = fields[20].parse::<u64>().unwrap_or(0);
    let rss_pages = fields[21].parse::<u64>().unwrap_or(0);

    Some(ParsedPidStat {
        pid,
        comm,
        state,
        ppid,
        utime,
        stime,
        priority,
        nice,
        threads,
        starttime,
        vsize_bytes,
        rss_pages,
    })
}

/// Parsed fields from `/proc/<pid>/status`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ParsedPidStatus {
    pub uid: u32,
    pub vm_rss_bytes: Option<u64>,
    pub vm_swap_bytes: u64,
    pub rss_anon_bytes: u64,
    pub rss_file_bytes: u64,
    pub rss_shmem_bytes: u64,
    pub voluntary_ctxt_switches: u64,
    pub nonvoluntary_ctxt_switches: u64,
}

pub(crate) fn parse_pid_status(content: &str) -> ParsedPidStatus {
    let mut out = ParsedPidStatus::default();
    for line in content.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "Uid" => {
                if let Some(first) = val.split_whitespace().next() {
                    out.uid = first.parse::<u32>().unwrap_or(0);
                }
            }
            "VmRSS" => out.vm_rss_bytes = parse_kb_field(val),
            "VmSwap" => out.vm_swap_bytes = parse_kb_field(val).unwrap_or(0),
            "RssAnon" => out.rss_anon_bytes = parse_kb_field(val).unwrap_or(0),
            "RssFile" => out.rss_file_bytes = parse_kb_field(val).unwrap_or(0),
            "RssShmem" => out.rss_shmem_bytes = parse_kb_field(val).unwrap_or(0),
            "voluntary_ctxt_switches" => {
                out.voluntary_ctxt_switches = val.parse::<u64>().unwrap_or(0);
            }
            "nonvoluntary_ctxt_switches" => {
                out.nonvoluntary_ctxt_switches = val.parse::<u64>().unwrap_or(0);
            }
            _ => {}
        }
    }
    out
}

fn parse_kb_field(val: &str) -> Option<u64> {
    val.split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()
        .map(|kb| kb.saturating_mul(1024))
}

/// Parse `/proc/<pid>/io` into `(read_bytes, write_bytes)`.
pub(crate) fn parse_pid_io(content: &str) -> (u64, u64) {
    let mut read_bytes = 0u64;
    let mut write_bytes = 0u64;
    for line in content.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        match k.trim() {
            "read_bytes" => read_bytes = v.trim().parse::<u64>().unwrap_or(0),
            "write_bytes" => write_bytes = v.trim().parse::<u64>().unwrap_or(0),
            _ => {}
        }
    }
    (read_bytes, write_bytes)
}

/// Parse `/etc/passwd` into `uid -> username`.
pub(crate) fn parse_etc_passwd(content: &str) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    for line in content.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split(':');
        let Some(name) = parts.next() else {
            continue;
        };
        let _pw = parts.next();
        let Some(uid_str) = parts.next() else {
            continue;
        };
        if let Ok(uid) = uid_str.parse::<u32>() {
            map.insert(uid, name.to_string());
        }
    }
    map
}

/// Format raw bytes compactly (e.g., `12.4M`, `1.8G`, `512K`).
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.1}G", b / GIB)
    } else if b >= MIB {
        if b >= 100.0 * MIB {
            format!("{:.0}M", b / MIB)
        } else {
            format!("{:.1}M", b / MIB)
        }
    } else if b >= KIB {
        format!("{:.0}K", b / KIB)
    } else {
        format!("{}B", bytes)
    }
}

/// Format accumulated CPU time cleanly (`MM:SS` or `HHh MMm`).
pub fn format_cpu_time(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let rem_s = total % 60;
    if hours > 0 {
        format!("{}h{:02}m", hours, mins)
    } else {
        format!("{:02}:{:02}", mins, rem_s)
    }
}

// =============================================================================
// Async `/proc` Scanner & Process Control Actor
// =============================================================================

#[derive(Debug, Clone)]
pub enum ProcessIntent {
    SetActive(bool),
    SetInspectedPid(Option<u32>),
    RefreshNow,
    SendSignal {
        pid: u32,
        signal: u8,
    },
    SetNice {
        pid: u32,
        nice: i32,
    },
    SetIonice {
        pid: u32,
        class: IoNiceClass,
        level: u8,
    },
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum ProcessUpdate {
    Snapshot(Box<ProcessSnapshot>),
    ActionResult { message: String, is_error: bool },
}

pub struct ProcessHandle {
    intent_tx: mpsc::Sender<ProcessIntent>,
    update_rx: broadcast::Receiver<ProcessUpdate>,
}

impl ProcessHandle {
    pub fn spawn() -> Self {
        let (intent_tx, intent_rx) = mpsc::channel(32);
        let (update_tx, update_rx) = broadcast::channel(32);
        let actor = ProcessActor::new(intent_rx, update_tx);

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

    pub fn set_active(&self, active: bool) {
        let _ = self.intent_tx.try_send(ProcessIntent::SetActive(active));
    }

    pub fn set_inspected_pid(&self, pid: Option<u32>) {
        let _ = self.intent_tx.try_send(ProcessIntent::SetInspectedPid(pid));
    }

    pub fn refresh_now(&self) {
        let _ = self.intent_tx.try_send(ProcessIntent::RefreshNow);
    }

    pub fn send_signal(&self, pid: u32, signal: u8) {
        let _ = self
            .intent_tx
            .try_send(ProcessIntent::SendSignal { pid, signal });
    }

    pub fn set_nice(&self, pid: u32, nice: i32) {
        let _ = self
            .intent_tx
            .try_send(ProcessIntent::SetNice { pid, nice });
    }

    pub fn set_ionice(&self, pid: u32, class: IoNiceClass, level: u8) {
        let _ = self
            .intent_tx
            .try_send(ProcessIntent::SetIonice { pid, class, level });
    }

    pub fn try_recv(&mut self) -> Option<ProcessUpdate> {
        loop {
            match self.update_rx.try_recv() {
                Ok(u) => return Some(u),
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    }

    pub fn shutdown(&self) {
        let _ = self.intent_tx.try_send(ProcessIntent::Shutdown);
    }
}

struct ProcessActor {
    intent_rx: mpsc::Receiver<ProcessIntent>,
    update_tx: broadcast::Sender<ProcessUpdate>,
    active: bool,
    inspected_pid: Option<u32>,
    prev_total_jiffies: Option<u64>,
    prev_proc_ticks: HashMap<u32, u64>,
    prev_io: HashMap<u32, (u64, u64)>,
    prev_scan_time: Option<Instant>,
    last_scan: Option<Instant>,
    inspected_cpu_hist: VecDeque<f32>,
    inspected_mem_hist: VecDeque<f32>,
    last_inspected_pid: Option<u32>,
    uid_map: HashMap<u32, String>,
    current_user: String,
    mem_total_bytes: u64,
    num_cores: usize,
}

impl ProcessActor {
    fn new(
        intent_rx: mpsc::Receiver<ProcessIntent>,
        update_tx: broadcast::Sender<ProcessUpdate>,
    ) -> Self {
        let uid_map = fs::read_to_string("/etc/passwd")
            .map(|s| parse_etc_passwd(&s))
            .unwrap_or_default();
        let current_uid = fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(1000);
        let current_user = uid_map
            .get(&current_uid)
            .cloned()
            .unwrap_or_else(|| current_uid.to_string());
        let mem_total_bytes = read_total_mem_bytes();
        let num_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);

        Self {
            intent_rx,
            update_tx,
            active: false,
            inspected_pid: None,
            prev_total_jiffies: None,
            prev_proc_ticks: HashMap::new(),
            prev_io: HashMap::new(),
            prev_scan_time: None,
            last_scan: None,
            inspected_cpu_hist: VecDeque::with_capacity(60),
            inspected_mem_hist: VecDeque::with_capacity(60),
            last_inspected_pid: None,
            uid_map,
            current_user,
            mem_total_bytes,
            num_cores,
        }
    }

    async fn run(mut self) {
        // Pre-warm baseline /proc snapshot so Processes tab opens instantaneously,
        // then follow up 300ms later so real CPU% deltas are populated.
        self.scan_and_publish();

        let warmup = tokio::time::sleep(Duration::from_millis(300));
        tokio::pin!(warmup);
        let mut warmup_pending = true;

        let mut ticker = tokio::time::interval(Duration::from_secs(1));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await;

        loop {
            tokio::select! {
                _ = &mut warmup, if warmup_pending => {
                    warmup_pending = false;
                    if !self.active {
                        self.scan_and_publish();
                    }
                }
                _ = ticker.tick() => {
                    if self.active {
                        self.scan_and_publish();
                    }
                }
                Some(intent) = self.intent_rx.recv() => {
                    match intent {
                        ProcessIntent::SetActive(active) => {
                            let became_active = active && !self.active;
                            self.active = active;
                            if became_active
                                && self
                                    .last_scan
                                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(800))
                            {
                                self.scan_and_publish();
                            }
                        }
                        ProcessIntent::SetInspectedPid(pid) => {
                            if pid != self.last_inspected_pid {
                                self.inspected_cpu_hist.clear();
                                self.inspected_mem_hist.clear();
                                self.last_inspected_pid = pid;
                            }
                            self.inspected_pid = pid;
                            if self.active {
                                self.scan_and_publish();
                            }
                        }
                        ProcessIntent::RefreshNow => {
                            self.scan_and_publish();
                        }
                        ProcessIntent::SendSignal { pid, signal } => {
                            self.exec_signal(pid, signal).await;
                        }
                        ProcessIntent::SetNice { pid, nice } => {
                            self.exec_renice(pid, nice).await;
                        }
                        ProcessIntent::SetIonice { pid, class, level } => {
                            self.exec_ionice(pid, class, level).await;
                        }
                        ProcessIntent::Shutdown => break,
                    }
                }
                else => break,
            }
        }
    }

    fn scan_and_publish(&mut self) {
        let now = Instant::now();
        let elapsed_secs = self
            .prev_scan_time
            .map(|t| now.duration_since(t).as_secs_f32().max(0.1))
            .unwrap_or(1.0);
        self.prev_scan_time = Some(now);

        let cur_total_jiffies = read_total_cpu_jiffies();
        let total_jiffy_delta = match (cur_total_jiffies, self.prev_total_jiffies) {
            (Some(cur), Some(prev)) => cur.saturating_sub(prev),
            _ => 0,
        };
        if let Some(cur) = cur_total_jiffies {
            self.prev_total_jiffies = Some(cur);
        }

        let mut next_proc_ticks = HashMap::new();
        let mut next_io = HashMap::new();
        let mut processes = Vec::with_capacity(320);

        let mut summary = ProcessSummary {
            num_cores: self.num_cores,
            mem_total_bytes: self.mem_total_bytes,
            current_user: self.current_user.clone(),
            ..Default::default()
        };

        let Ok(entries) = fs::read_dir("/proc") else {
            return;
        };

        for entry in entries.flatten() {
            let fname = entry.file_name();
            let fname_str = fname.to_string_lossy();
            let Ok(pid) = fname_str.parse::<u32>() else {
                continue;
            };
            let proc_dir = entry.path();

            let Ok(stat_str) = fs::read_to_string(proc_dir.join("stat")) else {
                continue;
            };
            let Some(st) = parse_pid_stat(&stat_str) else {
                continue;
            };

            let status_parsed = fs::read_to_string(proc_dir.join("status"))
                .map(|s| parse_pid_status(&s))
                .unwrap_or_default();

            let cmdline = read_cmdline(&proc_dir.join("cmdline"), &st.comm);

            let user = self
                .uid_map
                .get(&status_parsed.uid)
                .cloned()
                .unwrap_or_else(|| status_parsed.uid.to_string());

            let total_ticks = st.utime.saturating_add(st.stime);
            next_proc_ticks.insert(pid, total_ticks);
            let cpu_pct_total = if total_jiffy_delta > 0 {
                if let Some(&prev_t) = self.prev_proc_ticks.get(&pid) {
                    let proc_delta = total_ticks.saturating_sub(prev_t) as f32;
                    ((proc_delta / total_jiffy_delta as f32) * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                }
            } else {
                0.0
            };

            let rss_bytes = status_parsed
                .vm_rss_bytes
                .unwrap_or_else(|| st.rss_pages.saturating_mul(4096));
            let mem_pct = if self.mem_total_bytes > 0 {
                ((rss_bytes as f32 / self.mem_total_bytes as f32) * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };

            let (io_read_bps, io_write_bps, io_read_total, io_write_total) =
                if let Ok(io_str) = fs::read_to_string(proc_dir.join("io")) {
                    let (r, w) = parse_pid_io(&io_str);
                    next_io.insert(pid, (r, w));
                    if let Some(&(pr, pw)) = self.prev_io.get(&pid) {
                        (
                            Some(r.saturating_sub(pr) as f32 / elapsed_secs),
                            Some(w.saturating_sub(pw) as f32 / elapsed_secs),
                            Some(r),
                            Some(w),
                        )
                    } else {
                        (Some(0.0), Some(0.0), Some(r), Some(w))
                    }
                } else {
                    (None, None, None, None)
                };

            summary.total += 1;
            summary.total_threads += st.threads as u64;
            match st.state {
                'R' => summary.running += 1,
                'S' | 'D' => summary.sleeping += 1,
                'I' => summary.idle += 1,
                'T' | 't' => summary.stopped += 1,
                'Z' => summary.zombie += 1,
                _ => {}
            }

            processes.push(ProcessInfo {
                pid,
                ppid: st.ppid,
                name: st.comm,
                cmdline,
                user,
                uid: status_parsed.uid,
                state: st.state,
                threads: st.threads,
                nice: st.nice,
                priority: st.priority,
                cpu_pct_total,
                cpu_time_secs: total_ticks as f64 / 100.0,
                mem_rss_bytes: rss_bytes,
                mem_vsize_bytes: st.vsize_bytes,
                mem_swap_bytes: status_parsed.vm_swap_bytes,
                mem_pct,
                io_read_bps,
                io_write_bps,
                io_read_total,
                io_write_total,
            });
        }

        self.prev_proc_ticks = next_proc_ticks;
        self.prev_io = next_io;

        let detail = self.inspected_pid.and_then(|pid| {
            let p_info = processes.iter().find(|p| p.pid == pid)?;
            let parent_name = processes
                .iter()
                .find(|p| p.pid == p_info.ppid)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| "-".into());
            let proc_dir = Path::new("/proc").join(pid.to_string());
            let status_parsed = fs::read_to_string(proc_dir.join("status"))
                .map(|s| parse_pid_status(&s))
                .unwrap_or_default();
            let exe_path = fs::read_link(proc_dir.join("exe"))
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "N/A".into());
            let cwd = fs::read_link(proc_dir.join("cwd"))
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "N/A".into());
            let fd_count = fs::read_dir(proc_dir.join("fd")).ok().map(|d| d.count());
            let oom_score = fs::read_to_string(proc_dir.join("oom_score"))
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok());

            if self.inspected_cpu_hist.len() >= 60 {
                self.inspected_cpu_hist.pop_front();
            }
            self.inspected_cpu_hist
                .push_back(p_info.cpu_pct_total * self.num_cores as f32);

            if self.inspected_mem_hist.len() >= 60 {
                self.inspected_mem_hist.pop_front();
            }
            self.inspected_mem_hist
                .push_back(p_info.mem_rss_bytes as f32 / (1024.0 * 1024.0));

            Some(ProcessDetail {
                pid,
                parent_name,
                exe_path,
                cwd,
                fd_count,
                oom_score,
                rss_anon_bytes: status_parsed.rss_anon_bytes,
                rss_file_bytes: status_parsed.rss_file_bytes,
                rss_shmem_bytes: status_parsed.rss_shmem_bytes,
                voluntary_ctxt_switches: status_parsed.voluntary_ctxt_switches,
                nonvoluntary_ctxt_switches: status_parsed.nonvoluntary_ctxt_switches,
                cpu_history: self.inspected_cpu_hist.clone(),
                mem_mb_history: self.inspected_mem_hist.clone(),
            })
        });

        let snapshot = ProcessSnapshot {
            processes,
            summary,
            detail,
        };
        let _ = self
            .update_tx
            .send(ProcessUpdate::Snapshot(Box::new(snapshot)));
        self.last_scan = Some(now);
    }

    async fn exec_signal(&mut self, pid: u32, signal: u8) {
        let sig_arg = format!("-{}", signal);
        let pid_arg = pid.to_string();
        let res = run_proc_cmd("kill", &[&sig_arg, &pid_arg]).await;
        let sig_name = COMMON_SIGNALS
            .iter()
            .find(|s| s.num == signal)
            .map(|s| s.name)
            .unwrap_or("SIGNAL");
        match res {
            Ok(_) => {
                let _ = self.update_tx.send(ProcessUpdate::ActionResult {
                    message: format!("Sent {} ({}) to PID {}", sig_name, signal, pid),
                    is_error: false,
                });
                self.scan_and_publish();
            }
            Err(e) => {
                let _ = self.update_tx.send(ProcessUpdate::ActionResult {
                    message: format!("Signal {} to PID {} failed: {}", sig_name, pid, e),
                    is_error: true,
                });
            }
        }
    }

    async fn exec_renice(&mut self, pid: u32, nice: i32) {
        let clamped = nice.clamp(-20, 19);
        let nice_arg = clamped.to_string();
        let pid_arg = pid.to_string();
        match run_proc_cmd("renice", &["-n", &nice_arg, "-p", &pid_arg]).await {
            Ok(_) => {
                let _ = self.update_tx.send(ProcessUpdate::ActionResult {
                    message: format!("Set nice={} on PID {}", clamped, pid),
                    is_error: false,
                });
                self.scan_and_publish();
            }
            Err(e) => {
                let _ = self.update_tx.send(ProcessUpdate::ActionResult {
                    message: format!("renice PID {} failed: {}", pid, e),
                    is_error: true,
                });
            }
        }
    }

    async fn exec_ionice(&mut self, pid: u32, class: IoNiceClass, level: u8) {
        let pid_arg = pid.to_string();
        let level_arg = level.min(7).to_string();
        let res = if class == IoNiceClass::Idle {
            run_proc_cmd("ionice", &["-c", class.as_flag(), "-p", &pid_arg]).await
        } else {
            run_proc_cmd(
                "ionice",
                &["-c", class.as_flag(), "-n", &level_arg, "-p", &pid_arg],
            )
            .await
        };
        match res {
            Ok(_) => {
                let _ = self.update_tx.send(ProcessUpdate::ActionResult {
                    message: format!("Set I/O class {} on PID {}", class.label(), pid),
                    is_error: false,
                });
                self.scan_and_publish();
            }
            Err(e) => {
                let _ = self.update_tx.send(ProcessUpdate::ActionResult {
                    message: format!("ionice PID {} failed: {}", pid, e),
                    is_error: true,
                });
            }
        }
    }
}

async fn run_proc_cmd(cmd: &str, args: &[&str]) -> Result<String, String> {
    let fut = Command::new(cmd).args(args).output();
    match tokio::time::timeout(Duration::from_secs(3), fut).await {
        Ok(Ok(out)) => {
            if out.status.success() {
                Ok(String::from_utf8_lossy(&out.stdout).to_string())
            } else {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                Err(if stderr.is_empty() { stdout } else { stderr })
            }
        }
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(format!("{} timed out", cmd)),
    }
}

fn read_cmdline(path: &Path, fallback: &str) -> String {
    let Ok(raw) = fs::read(path) else {
        return format!("[{}]", fallback);
    };
    if raw.is_empty() {
        return format!("[{}]", fallback);
    }
    let text: String = raw
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        format!("[{}]", fallback)
    } else {
        text
    }
}

fn read_total_cpu_jiffies() -> Option<u64> {
    let stat_str = fs::read_to_string("/proc/stat").ok()?;
    let first = stat_str.lines().next()?;
    let mut parts = first.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let total: u64 = parts.take(8).filter_map(|p| p.parse::<u64>().ok()).sum();
    Some(total)
}

fn read_total_mem_bytes() -> u64 {
    let Ok(meminfo) = fs::read_to_string("/proc/meminfo") else {
        return 0;
    };
    for line in meminfo.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            if let Some(kb) = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<u64>().ok())
            {
                return kb.saturating_mul(1024);
            }
        }
    }
    0
}
