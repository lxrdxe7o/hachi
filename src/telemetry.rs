use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, watch};

/// Individual temperature reading from hwmon.
#[derive(Debug, Clone, PartialEq)]
pub struct TempSensor {
    pub label: String,
    pub source: String,
    pub celsius: f32,
}

/// Individual fan RPM reading from hwmon.
#[derive(Debug, Clone, PartialEq)]
pub struct FanSensor {
    pub label: String,
    pub rpm: u32,
}

/// Live battery and AC power telemetry from sysfs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BatteryTelemetry {
    pub present: bool,
    pub capacity_pct: u8,
    pub status: String,
    pub ac_online: bool,
    pub power_watts: f32,
    pub voltage_v: f32,
    pub energy_wh: f32,
    pub energy_full_wh: f32,
    pub energy_design_wh: f32,
    pub health_pct: f32,
    pub cycle_count: Option<u32>,
    pub charge_limit_sysfs: Option<u8>,
}

/// Live hardware & OS telemetry snapshot.
#[derive(Debug, Clone, Default)]
pub struct TelemetrySnapshot {
    pub cpu_usage_pct: f32,
    pub per_core_pct: Vec<f32>,
    pub cpu_freq_mhz: u32,
    pub cpu_max_freq_mhz: u32,
    pub cpu_governor: String,
    pub cpu_epp: String,
    pub available_governors: Vec<String>,
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
    pub mem_pct: f32,
    pub swap_used_mb: u64,
    pub swap_total_mb: u64,
    pub temps: Vec<TempSensor>,
    pub cpu_temp_c: Option<f32>,
    pub nvme_temp_c: Option<f32>,
    pub wifi_temp_c: Option<f32>,
    pub fans: Vec<FanSensor>,
    pub primary_fan_rpm: u32,
    pub battery: BatteryTelemetry,
    pub backlight_pct: Option<u8>,
    pub kbd_backlight_level: Option<u8>,
    pub kbd_backlight_max: u8,
    pub net_iface: String,
    pub net_rx_kbs: f32,
    pub net_tx_kbs: f32,
    pub load_avg: (f32, f32, f32),
    pub uptime_secs: u64,
    pub kernel: String,
    pub hostname: String,
    pub product_name: String,
    pub board_name: String,
    pub gpu_name: String,
}

const HISTORY_CAPACITY: usize = 90;

/// Single point-in-time snapshot extracted from `TelemetryHistory` for Time-Machine scrubbing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HistoryFrame {
    pub secs_ago: usize,
    pub cpu: f32,
    pub mem: f32,
    pub temp: f32,
    pub fan_rpm: f32,
    pub power_w: f32,
    pub net_rx: f32,
    pub net_tx: f32,
}

/// Rolling ring-buffer history for sparklines and live telemetry plots.
#[derive(Debug, Clone)]
pub struct TelemetryHistory {
    pub cpu: VecDeque<f32>,
    pub mem: VecDeque<f32>,
    pub temp: VecDeque<f32>,
    pub fan_rpm: VecDeque<f32>,
    pub power_w: VecDeque<f32>,
    pub net_rx: VecDeque<f32>,
    pub net_tx: VecDeque<f32>,
    pub sample_seq: u64,
}

impl Default for TelemetryHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryHistory {
    pub fn new() -> Self {
        Self {
            cpu: VecDeque::with_capacity(HISTORY_CAPACITY),
            mem: VecDeque::with_capacity(HISTORY_CAPACITY),
            temp: VecDeque::with_capacity(HISTORY_CAPACITY),
            fan_rpm: VecDeque::with_capacity(HISTORY_CAPACITY),
            power_w: VecDeque::with_capacity(HISTORY_CAPACITY),
            net_rx: VecDeque::with_capacity(HISTORY_CAPACITY),
            net_tx: VecDeque::with_capacity(HISTORY_CAPACITY),
            sample_seq: 0,
        }
    }

    pub fn push_snapshot(&mut self, snap: &TelemetrySnapshot) {
        self.sample_seq = self.sample_seq.wrapping_add(1);
        push_ring(&mut self.cpu, snap.cpu_usage_pct);
        push_ring(&mut self.mem, snap.mem_pct);
        if let Some(t) = snap.cpu_temp_c {
            push_ring(&mut self.temp, t);
        } else if let Some(first) = snap.temps.first() {
            push_ring(&mut self.temp, first.celsius);
        }
        push_ring(&mut self.fan_rpm, snap.primary_fan_rpm as f32);
        push_ring(&mut self.power_w, snap.battery.power_watts);
        push_ring(&mut self.net_rx, snap.net_rx_kbs);
        push_ring(&mut self.net_tx, snap.net_tx_kbs);
    }

    pub fn as_u64_sparkline(buf: &VecDeque<f32>, scale: f32) -> Vec<u64> {
        buf.iter()
            .map(|&v| (v * scale).max(0.0).round() as u64)
            .collect()
    }

    /// Sample telemetry from `steps_back` samples ago (`0` = latest recorded sample).
    pub fn sample_from_end(&self, steps_back: usize) -> Option<HistoryFrame> {
        let len = self.cpu.len();
        if len == 0 {
            return None;
        }
        let clamped = steps_back.min(len.saturating_sub(1));
        let idx = len.saturating_sub(1 + clamped);
        let at = |q: &VecDeque<f32>| -> f32 {
            if q.is_empty() {
                0.0
            } else {
                let offset = len.saturating_sub(q.len());
                q.get(idx.saturating_sub(offset)).copied().unwrap_or(0.0)
            }
        };
        Some(HistoryFrame {
            secs_ago: clamped,
            cpu: at(&self.cpu),
            mem: at(&self.mem),
            temp: at(&self.temp),
            fan_rpm: at(&self.fan_rpm),
            power_w: at(&self.power_w),
            net_rx: at(&self.net_rx),
            net_tx: at(&self.net_tx),
        })
    }

    /// Mean active wattage (> 0.1W) over the recorded window.
    pub fn avg_power_watts(&self) -> Option<f32> {
        let mut sum = 0.0f32;
        let mut cnt = 0usize;
        for &w in &self.power_w {
            if w > 0.1 {
                sum += w;
                cnt += 1;
            }
        }
        (cnt > 0).then(|| sum / cnt as f32)
    }
}

fn push_ring(ring: &mut VecDeque<f32>, value: f32) {
    if ring.len() >= HISTORY_CAPACITY {
        ring.pop_front();
    }
    ring.push_back(value);
}

/// Raw CPU time counters parsed from `/proc/stat`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CpuSample {
    pub total: u64,
    pub idle: u64,
}

impl CpuSample {
    pub fn usage_since(&self, prev: &Self) -> f32 {
        let total_delta = self.total.saturating_sub(prev.total);
        let idle_delta = self.idle.saturating_sub(prev.idle);
        if total_delta == 0 {
            return 0.0;
        }
        let active = total_delta.saturating_sub(idle_delta) as f32;
        ((active / total_delta as f32) * 100.0).clamp(0.0, 100.0)
    }
}

/// Parsed CPU samples from `/proc/stat`: `(aggregate, per_core)`.
pub(crate) fn parse_proc_stat(contents: &str) -> (CpuSample, Vec<CpuSample>) {
    let mut aggregate = CpuSample::default();
    let mut cores = Vec::new();

    for line in contents.lines() {
        let mut parts = line.split_whitespace();
        let Some(label) = parts.next() else {
            continue;
        };
        if !label.starts_with("cpu") {
            continue;
        }

        let nums: Vec<u64> = parts.filter_map(|p| p.parse::<u64>().ok()).collect();
        if nums.len() < 4 {
            continue;
        }
        let idle = nums[3].saturating_add(*nums.get(4).unwrap_or(&0));
        let total: u64 = nums.iter().take(8).sum();
        let sample = CpuSample { total, idle };

        if label == "cpu" {
            aggregate = sample;
        } else {
            cores.push(sample);
        }
    }

    (aggregate, cores)
}

/// Parsed memory & swap stats in MiB: `(mem_used_mb, mem_total_mb, mem_pct, swap_used_mb, swap_total_mb)`.
pub(crate) fn parse_proc_meminfo(contents: &str) -> (u64, u64, f32, u64, u64) {
    let mut mem_total_kb = 0u64;
    let mut mem_avail_kb = None;
    let mut mem_free_kb = 0u64;
    let mut swap_total_kb = 0u64;
    let mut swap_free_kb = 0u64;

    for line in contents.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        let Some(val_str) = parts.next() else {
            continue;
        };
        let Ok(val) = val_str.parse::<u64>() else {
            continue;
        };
        match key {
            "MemTotal:" => mem_total_kb = val,
            "MemAvailable:" => mem_avail_kb = Some(val),
            "MemFree:" => mem_free_kb = val,
            "SwapTotal:" => swap_total_kb = val,
            "SwapFree:" => swap_free_kb = val,
            _ => {}
        }
    }

    let avail_kb = mem_avail_kb.unwrap_or(mem_free_kb).min(mem_total_kb);
    let mem_used_kb = mem_total_kb.saturating_sub(avail_kb);
    let mem_total_mb = mem_total_kb / 1024;
    let mem_used_mb = mem_used_kb / 1024;
    let mem_pct = if mem_total_kb > 0 {
        (mem_used_kb as f32 / mem_total_kb as f32) * 100.0
    } else {
        0.0
    };

    let swap_total_mb = swap_total_kb / 1024;
    let swap_used_mb = swap_total_kb.saturating_sub(swap_free_kb) / 1024;

    (
        mem_used_mb,
        mem_total_mb,
        mem_pct,
        swap_used_mb,
        swap_total_mb,
    )
}

/// Network byte counters parsed from `/proc/net/dev`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NetCounters {
    pub iface: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// Parse primary non-loopback interface RX/TX bytes from `/proc/net/dev`.
pub(crate) fn parse_proc_net_dev(contents: &str) -> Option<NetCounters> {
    let mut candidates = Vec::new();
    for line in contents.lines().skip(2) {
        let Some((iface_part, stats_part)) = line.split_once(':') else {
            continue;
        };
        let iface = iface_part.trim();
        if iface.is_empty() || iface == "lo" {
            continue;
        }
        let nums: Vec<u64> = stats_part
            .split_whitespace()
            .filter_map(|p| p.parse::<u64>().ok())
            .collect();
        if nums.len() >= 9 {
            candidates.push(NetCounters {
                iface: iface.to_string(),
                rx_bytes: nums[0],
                tx_bytes: nums[8],
            });
        }
    }

    // Prefer active traffic interface (e.g. wlo1/eth0/enp*) over idle virtual bridges
    candidates.into_iter().max_by_key(|c| {
        let is_physical =
            c.iface.starts_with("wl") || c.iface.starts_with("en") || c.iface.starts_with("eth");
        (is_physical as u64, c.rx_bytes.saturating_add(c.tx_bytes))
    })
}

enum TelemetryIntent {
    Refresh,
    Shutdown,
}

/// Non-blocking handle to the background Linux sysfs/proc telemetry poller.
pub struct TelemetryHandle {
    intent_tx: mpsc::Sender<TelemetryIntent>,
    rx: watch::Receiver<TelemetrySnapshot>,
    has_unread: bool,
}

impl TelemetryHandle {
    pub fn spawn() -> Self {
        let initial = TelemetrySnapshot::default();
        let (tx, rx) = watch::channel(initial);
        let (intent_tx, intent_rx) = mpsc::channel(8);

        tokio::spawn(async move {
            run_telemetry_actor(intent_rx, tx).await;
        });

        Self {
            intent_tx,
            rx,
            has_unread: false,
        }
    }

    /// Create a passive handle for deterministic tests without spawning background tasks.
    pub fn detached() -> Self {
        let (_tx, rx) = watch::channel(TelemetrySnapshot::default());
        let (intent_tx, _intent_rx) = mpsc::channel(1);
        Self {
            intent_tx,
            rx,
            has_unread: false,
        }
    }

    pub fn refresh(&self) {
        let _ = self.intent_tx.try_send(TelemetryIntent::Refresh);
    }

    pub fn try_recv(&mut self) -> Option<TelemetrySnapshot> {
        if self.rx.has_changed().unwrap_or(false) || self.has_unread {
            self.has_unread = false;
            return Some(self.rx.borrow_and_update().clone());
        }
        None
    }

    pub fn shutdown(&self) {
        let _ = self.intent_tx.try_send(TelemetryIntent::Shutdown);
    }
}

struct StaticSystemInfo {
    kernel: String,
    hostname: String,
    product_name: String,
    board_name: String,
    gpu_name: String,
}

impl StaticSystemInfo {
    async fn detect() -> Self {
        let kernel = read_trimmed("/proc/sys/kernel/osrelease").unwrap_or_else(|| "Linux".into());
        let hostname = read_trimmed("/etc/hostname")
            .or_else(|| read_trimmed("/proc/sys/kernel/hostname"))
            .unwrap_or_else(|| "localhost".into());
        let product_name =
            read_trimmed("/sys/devices/virtual/dmi/id/product_name").unwrap_or_default();
        let board_name = read_trimmed("/sys/devices/virtual/dmi/id/board_name").unwrap_or_default();
        let gpu_name = detect_gpu_name().await;

        Self {
            kernel,
            hostname,
            product_name,
            board_name,
            gpu_name,
        }
    }
}

async fn detect_gpu_name() -> String {
    let fut = tokio::process::Command::new("lspci").output();
    if let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(2), fut).await {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                if line.contains("VGA compatible controller:")
                    || line.contains("3D controller:")
                    || line.contains("Display controller:")
                {
                    if let Some((_, rest)) = line.split_once(": ") {
                        let cleaned = rest
                            .split(" (rev")
                            .next()
                            .unwrap_or(rest)
                            .trim()
                            .to_string();
                        if !cleaned.is_empty() {
                            return cleaned;
                        }
                    }
                }
            }
        }
    }
    "Integrated Graphics".into()
}

struct PollerState {
    prev_cpu_agg: Option<CpuSample>,
    prev_cpu_cores: Vec<CpuSample>,
    prev_net: Option<NetCounters>,
    prev_time: Option<Instant>,
    static_info: StaticSystemInfo,
}

/// Reusable live sampler for CLI `status` and `watch` commands.
pub struct LiveSampler {
    poller: PollerState,
}

impl LiveSampler {
    pub async fn new() -> Self {
        let static_info = StaticSystemInfo::detect().await;
        let mut poller = PollerState {
            prev_cpu_agg: None,
            prev_cpu_cores: Vec::new(),
            prev_net: None,
            prev_time: None,
            static_info,
        };
        let _ = collect_snapshot(&mut poller);
        Self { poller }
    }

    pub fn sample(&mut self) -> TelemetrySnapshot {
        collect_snapshot(&mut self.poller)
    }
}

/// Collect a single live hardware/OS telemetry snapshot with real CPU & network deltas.
pub async fn collect_snapshot_once() -> TelemetrySnapshot {
    let mut sampler = LiveSampler::new().await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    sampler.sample()
}

async fn run_telemetry_actor(
    mut intent_rx: mpsc::Receiver<TelemetryIntent>,
    tx: watch::Sender<TelemetrySnapshot>,
) {
    let static_info = StaticSystemInfo::detect().await;
    let mut poller = PollerState {
        prev_cpu_agg: None,
        prev_cpu_cores: Vec::new(),
        prev_net: None,
        prev_time: None,
        static_info,
    };

    // Prime initial sample so first interval yields real deltas fast.
    let first = collect_snapshot(&mut poller);
    let _ = tx.send(first);

    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                let snap = collect_snapshot(&mut poller);
                if tx.send(snap).is_err() {
                    break;
                }
            }
            Some(intent) = intent_rx.recv() => {
                match intent {
                    TelemetryIntent::Refresh => {
                        let snap = collect_snapshot(&mut poller);
                        let _ = tx.send(snap);
                    }
                    TelemetryIntent::Shutdown => break,
                }
            }
            else => break,
        }
    }
}

fn collect_snapshot(poller: &mut PollerState) -> TelemetrySnapshot {
    let now = Instant::now();
    let elapsed_secs = poller
        .prev_time
        .map(|t| now.duration_since(t).as_secs_f32().max(0.1))
        .unwrap_or(1.0);
    poller.prev_time = Some(now);

    let mut snap = TelemetrySnapshot {
        kernel: poller.static_info.kernel.clone(),
        hostname: poller.static_info.hostname.clone(),
        product_name: poller.static_info.product_name.clone(),
        board_name: poller.static_info.board_name.clone(),
        gpu_name: poller.static_info.gpu_name.clone(),
        ..Default::default()
    };

    // CPU usage & per-core usage
    if let Ok(stat_str) = fs::read_to_string("/proc/stat") {
        let (agg, cores) = parse_proc_stat(&stat_str);
        if let Some(prev_agg) = &poller.prev_cpu_agg {
            snap.cpu_usage_pct = agg.usage_since(prev_agg);
        }
        snap.per_core_pct = cores
            .iter()
            .enumerate()
            .map(|(idx, cur)| {
                poller
                    .prev_cpu_cores
                    .get(idx)
                    .map(|prev| cur.usage_since(prev))
                    .unwrap_or(0.0)
            })
            .collect();
        poller.prev_cpu_agg = Some(agg);
        poller.prev_cpu_cores = cores;
    }

    // CPU frequency & governor
    snap.cpu_freq_mhz = read_average_cpu_freq_mhz();
    snap.cpu_max_freq_mhz = read_trimmed("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq")
        .and_then(|s| s.parse::<u64>().ok())
        .map(|khz| (khz / 1000) as u32)
        .unwrap_or(0);
    snap.cpu_governor = read_trimmed("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor")
        .unwrap_or_else(|| "unknown".into());
    snap.cpu_epp =
        read_trimmed("/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference")
            .unwrap_or_else(|| "default".into());
    if let Some(govs) =
        read_trimmed("/sys/devices/system/cpu/cpu0/cpufreq/scaling_available_governors")
    {
        snap.available_governors = govs.split_whitespace().map(|s| s.to_string()).collect();
    }

    // Memory
    if let Ok(mem_str) = fs::read_to_string("/proc/meminfo") {
        let (used, total, pct, swap_used, swap_total) = parse_proc_meminfo(&mem_str);
        snap.mem_used_mb = used;
        snap.mem_total_mb = total;
        snap.mem_pct = pct;
        snap.swap_used_mb = swap_used;
        snap.swap_total_mb = swap_total;
    }

    // Load average & uptime
    if let Some(load_str) = read_trimmed("/proc/loadavg") {
        let mut parts = load_str.split_whitespace();
        let l1 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let l5 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let l15 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
        snap.load_avg = (l1, l5, l15);
    }
    if let Some(up_str) = read_trimmed("/proc/uptime") {
        if let Some(secs_str) = up_str.split_whitespace().next() {
            snap.uptime_secs = secs_str.parse::<f64>().unwrap_or(0.0) as u64;
        }
    }

    // Network throughput
    if let Ok(net_str) = fs::read_to_string("/proc/net/dev") {
        if let Some(cur) = parse_proc_net_dev(&net_str) {
            snap.net_iface = cur.iface.clone();
            if let Some(prev) = &poller.prev_net {
                if prev.iface == cur.iface {
                    let drx = cur.rx_bytes.saturating_sub(prev.rx_bytes) as f32;
                    let dtx = cur.tx_bytes.saturating_sub(prev.tx_bytes) as f32;
                    snap.net_rx_kbs = (drx / 1024.0) / elapsed_secs;
                    snap.net_tx_kbs = (dtx / 1024.0) / elapsed_secs;
                }
            }
            poller.prev_net = Some(cur);
        }
    }

    // Hwmon sensors (temps & fans)
    read_hwmon_sensors(&mut snap);

    // Battery & AC
    snap.battery = read_battery_telemetry();

    // Backlight & keyboard backlight
    snap.backlight_pct = read_backlight_pct();
    let (kbd_lvl, kbd_max) = read_kbd_backlight();
    snap.kbd_backlight_level = kbd_lvl;
    snap.kbd_backlight_max = kbd_max;

    snap
}

fn read_average_cpu_freq_mhz() -> u32 {
    let mut sum_khz = 0u64;
    let mut count = 0u64;
    if let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !name_str.starts_with("cpu") || !name_str[3..].chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let path = entry.path().join("cpufreq/scaling_cur_freq");
            if let Some(val) = fs::read_to_string(path)
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
            {
                sum_khz += val;
                count += 1;
            }
        }
    }
    if count > 0 {
        ((sum_khz / count) / 1000) as u32
    } else {
        0
    }
}

fn read_hwmon_sensors(snap: &mut TelemetrySnapshot) {
    let Ok(entries) = fs::read_dir("/sys/class/hwmon") else {
        return;
    };

    let mut hwmons: Vec<_> = entries.flatten().collect();
    hwmons.sort_by_key(|e| e.file_name());

    for entry in hwmons {
        let dir = entry.path();
        let source = read_trimmed_path(&dir.join("name")).unwrap_or_else(|| "hwmon".into());

        let Ok(files) = fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<String> = files
            .flatten()
            .map(|f| f.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();

        for fname in &names {
            if fname.starts_with("temp") && fname.ends_with("_input") {
                let prefix = fname.trim_end_matches("_input");
                if let Some(milli) =
                    read_trimmed_path(&dir.join(fname)).and_then(|s| s.parse::<i64>().ok())
                {
                    let celsius = milli as f32 / 1000.0;
                    if !(-20.0..=150.0).contains(&celsius) {
                        continue;
                    }
                    let label = read_trimmed_path(&dir.join(format!("{prefix}_label")))
                        .unwrap_or_else(|| format!("{source} {prefix}"));

                    let is_cpu_pkg = source == "coretemp" && label.contains("Package");
                    let is_cpu_fallback =
                        (source == "coretemp" || source == "k10temp" || source == "acpitz")
                            && snap.cpu_temp_c.is_none();
                    if is_cpu_pkg || is_cpu_fallback {
                        snap.cpu_temp_c = Some(celsius);
                    } else if source == "nvme" && snap.nvme_temp_c.is_none() {
                        snap.nvme_temp_c = Some(celsius);
                    } else if source.starts_with("iwlwifi") && snap.wifi_temp_c.is_none() {
                        snap.wifi_temp_c = Some(celsius);
                    }

                    snap.temps.push(TempSensor {
                        label,
                        source: source.clone(),
                        celsius,
                    });
                }
            } else if fname.starts_with("fan") && fname.ends_with("_input") {
                let prefix = fname.trim_end_matches("_input");
                if let Some(rpm) =
                    read_trimmed_path(&dir.join(fname)).and_then(|s| s.parse::<u32>().ok())
                {
                    let label = read_trimmed_path(&dir.join(format!("{prefix}_label")))
                        .unwrap_or_else(|| format!("{source} {prefix}"));
                    if snap.primary_fan_rpm == 0 || source == "asus" {
                        snap.primary_fan_rpm = rpm;
                    }
                    snap.fans.push(FanSensor { label, rpm });
                }
            }
        }
    }
}

fn read_battery_telemetry() -> BatteryTelemetry {
    let mut info = BatteryTelemetry::default();
    let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
        return info;
    };

    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in &paths {
        let kind = read_trimmed_path(&path.join("type")).unwrap_or_default();
        if kind == "Mains" {
            if read_trimmed_path(&path.join("online")).as_deref() == Some("1") {
                info.ac_online = true;
            }
        } else if kind == "Battery" && !info.present {
            info.present = true;
            info.capacity_pct = read_trimmed_path(&path.join("capacity"))
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(0)
                .min(100);
            info.status =
                read_trimmed_path(&path.join("status")).unwrap_or_else(|| "Unknown".into());

            let power_uw = read_trimmed_path(&path.join("power_now"))
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(0.0);
            let current_ua = read_trimmed_path(&path.join("current_now"))
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(0.0);
            let voltage_uv = read_trimmed_path(&path.join("voltage_now"))
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(0.0);

            info.voltage_v = voltage_uv / 1_000_000.0;
            info.power_watts = if power_uw > 0.0 {
                power_uw / 1_000_000.0
            } else {
                (current_ua * voltage_uv) / 1_000_000_000_000.0
            };

            let energy_uwh = read_trimmed_path(&path.join("energy_now"))
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(0.0);
            let energy_full_uwh = read_trimmed_path(&path.join("energy_full"))
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(0.0);
            let energy_design_uwh = read_trimmed_path(&path.join("energy_full_design"))
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(0.0);

            info.energy_wh = energy_uwh / 1_000_000.0;
            info.energy_full_wh = energy_full_uwh / 1_000_000.0;
            info.energy_design_wh = energy_design_uwh / 1_000_000.0;
            info.health_pct = if info.energy_design_wh > 0.0 {
                ((info.energy_full_wh / info.energy_design_wh) * 100.0).clamp(0.0, 100.0)
            } else {
                100.0
            };
            info.cycle_count =
                read_trimmed_path(&path.join("cycle_count")).and_then(|s| s.parse::<u32>().ok());
            info.charge_limit_sysfs = read_trimmed_path(&path.join("charge_control_end_threshold"))
                .and_then(|s| s.parse::<u8>().ok());
        }
    }

    info
}

fn read_backlight_pct() -> Option<u8> {
    let entries = fs::read_dir("/sys/class/backlight").ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        let cur = read_trimmed_path(&dir.join("brightness"))?
            .parse::<f32>()
            .ok()?;
        let max = read_trimmed_path(&dir.join("max_brightness"))?
            .parse::<f32>()
            .ok()?;
        if max > 0.0 {
            return Some(((cur / max) * 100.0).round().clamp(0.0, 100.0) as u8);
        }
    }
    None
}

fn read_kbd_backlight() -> (Option<u8>, u8) {
    let Ok(entries) = fs::read_dir("/sys/class/leds") else {
        return (None, 3);
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains("kbd_backlight") {
            let dir = entry.path();
            let cur = read_trimmed_path(&dir.join("brightness")).and_then(|s| s.parse::<u8>().ok());
            let max = read_trimmed_path(&dir.join("max_brightness"))
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(3)
                .max(1);
            return (cur, max);
        }
    }
    (None, 3)
}

fn read_trimmed(path: &str) -> Option<String> {
    read_trimmed_path(Path::new(path))
}

fn read_trimmed_path(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}
