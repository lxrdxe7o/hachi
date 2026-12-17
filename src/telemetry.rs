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

/// Detailed Linux `/proc/meminfo` & `/proc/pressure/memory` breakdown in MiB.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MemoryDetail {
    pub used_mb: u64,
    pub total_mb: u64,
    pub available_mb: u64,
    pub free_mb: u64,
    pub buffers_mb: u64,
    pub cached_mb: u64,
    pub sreclaimable_mb: u64,
    pub shmem_mb: u64,
    pub dirty_mb: u64,
    pub active_mb: u64,
    pub swap_used_mb: u64,
    pub swap_total_mb: u64,
    pub swap_cached_mb: u64,
    pub psi_some_avg10: Option<f32>,
    pub psi_full_avg10: Option<f32>,
}

impl MemoryDetail {
    /// Reclaimable page-cache & slab footprint non-overlapping with `used_mb` and `free_mb`.
    /// Satisfies `used_mb + cache_reclaimable_mb + free_mb <= total_mb`.
    pub fn cache_reclaimable_mb(&self) -> u64 {
        self.available_mb.saturating_sub(self.free_mb)
    }

    /// Reclaimable page-cache & slab percentage of total physical RAM `[0, 100]`.
    pub fn cache_reclaimable_pct(&self) -> f32 {
        if self.total_mb == 0 {
            0.0
        } else {
            ((self.cache_reclaimable_mb() as f32 / self.total_mb as f32) * 100.0).clamp(0.0, 100.0)
        }
    }
}

/// Active power telemetry source for the Power Flight Recorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PowerSource {
    #[default]
    AcBypass,
    BatteryDischarge,
    BatteryCharge,
    CpuRapl,
}

/// Real-time Linux block I/O & controller telemetry from `/proc/diskstats` and `/sys/block`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiskIoTelemetry {
    pub device: String,
    pub devices: Vec<String>,
    pub model: String,
    pub media_type: String,
    pub scheduler: String,
    pub read_kbs: f32,
    pub write_kbs: f32,
    pub read_iops: f32,
    pub write_iops: f32,
    pub busy_pct: f32,
    pub queue_depth: u32,
    pub avg_await_ms: f32,
    pub read_bytes_total: u64,
    pub write_bytes_total: u64,
    pub psi_some_avg10: Option<f32>,
    pub psi_full_avg10: Option<f32>,
}

/// Raw per-device counters parsed from `/proc/diskstats`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DiskIoCounters {
    pub dev: String,
    pub read_ios: u64,
    pub sectors_read: u64,
    pub read_ms: u64,
    pub write_ios: u64,
    pub sectors_written: u64,
    pub write_ms: u64,
    pub io_in_progress: u32,
    pub io_ms: u64,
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
    pub mem_detail: MemoryDetail,
    pub swap_used_mb: u64,
    pub swap_total_mb: u64,
    pub swap_pct: f32,
    pub temps: Vec<TempSensor>,
    pub cpu_temp_c: Option<f32>,
    pub nvme_temp_c: Option<f32>,
    pub wifi_temp_c: Option<f32>,
    pub fans: Vec<FanSensor>,
    pub primary_fan_rpm: u32,
    pub battery: BatteryTelemetry,
    pub cpu_pkg_power_watts: Option<f32>,
    pub power_source: PowerSource,
    pub backlight_pct: Option<u8>,
    pub kbd_backlight_level: Option<u8>,
    pub kbd_backlight_max: u8,
    pub net_iface: String,
    pub net_ifaces: Vec<String>,
    pub net_rx_kbs: f32,
    pub net_tx_kbs: f32,
    pub net_rx_bytes_total: u64,
    pub net_tx_bytes_total: u64,
    pub net_rx_pps: f32,
    pub net_tx_pps: f32,
    pub net_rx_errors: u64,
    pub net_tx_errors: u64,
    pub net_link_speed_mbps: Option<u32>,
    pub disk_io: DiskIoTelemetry,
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
    pub swap: f32,
    pub temp: f32,
    pub fan_rpm: f32,
    pub power_w: f32,
    pub net_rx: f32,
    pub net_tx: f32,
    pub disk_read: f32,
    pub disk_write: f32,
    pub disk_busy: f32,
    pub disk_iops: f32,
}

/// Rolling ring-buffer history for sparklines and live telemetry plots.
#[derive(Debug, Clone)]
pub struct TelemetryHistory {
    pub cpu: VecDeque<f32>,
    pub mem: VecDeque<f32>,
    pub swap: VecDeque<f32>,
    pub temp: VecDeque<f32>,
    pub fan_rpm: VecDeque<f32>,
    pub power_w: VecDeque<f32>,
    pub net_rx: VecDeque<f32>,
    pub net_tx: VecDeque<f32>,
    pub disk_read: VecDeque<f32>,
    pub disk_write: VecDeque<f32>,
    pub disk_busy: VecDeque<f32>,
    pub disk_iops: VecDeque<f32>,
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
            swap: VecDeque::with_capacity(HISTORY_CAPACITY),
            temp: VecDeque::with_capacity(HISTORY_CAPACITY),
            fan_rpm: VecDeque::with_capacity(HISTORY_CAPACITY),
            power_w: VecDeque::with_capacity(HISTORY_CAPACITY),
            net_rx: VecDeque::with_capacity(HISTORY_CAPACITY),
            net_tx: VecDeque::with_capacity(HISTORY_CAPACITY),
            disk_read: VecDeque::with_capacity(HISTORY_CAPACITY),
            disk_write: VecDeque::with_capacity(HISTORY_CAPACITY),
            disk_busy: VecDeque::with_capacity(HISTORY_CAPACITY),
            disk_iops: VecDeque::with_capacity(HISTORY_CAPACITY),
            sample_seq: 0,
        }
    }

    pub fn push_snapshot(&mut self, snap: &TelemetrySnapshot) {
        self.sample_seq = self.sample_seq.wrapping_add(1);
        push_ring(&mut self.cpu, snap.cpu_usage_pct);
        push_ring(&mut self.mem, snap.mem_pct);
        push_ring(&mut self.swap, snap.swap_pct);
        if let Some(t) = snap.cpu_temp_c {
            push_ring(&mut self.temp, t);
        } else if let Some(first) = snap.temps.first() {
            push_ring(&mut self.temp, first.celsius);
        }
        push_ring(&mut self.fan_rpm, snap.primary_fan_rpm as f32);
        let eff_power = if snap.battery.power_watts > 0.05 {
            snap.battery.power_watts
        } else {
            snap.cpu_pkg_power_watts.unwrap_or(0.0)
        };
        push_ring(&mut self.power_w, eff_power);
        push_ring(&mut self.net_rx, snap.net_rx_kbs);
        push_ring(&mut self.net_tx, snap.net_tx_kbs);
        push_ring(&mut self.disk_read, snap.disk_io.read_kbs);
        push_ring(&mut self.disk_write, snap.disk_io.write_kbs);
        push_ring(&mut self.disk_busy, snap.disk_io.busy_pct);
        push_ring(
            &mut self.disk_iops,
            snap.disk_io.read_iops + snap.disk_io.write_iops,
        );
    }

    pub fn clear_net(&mut self) {
        self.net_rx.clear();
        self.net_tx.clear();
    }

    pub fn clear_disk(&mut self) {
        self.disk_read.clear();
        self.disk_write.clear();
        self.disk_busy.clear();
        self.disk_iops.clear();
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
            swap: at(&self.swap),
            temp: at(&self.temp),
            fan_rpm: at(&self.fan_rpm),
            power_w: at(&self.power_w),
            net_rx: at(&self.net_rx),
            net_tx: at(&self.net_tx),
            disk_read: at(&self.disk_read),
            disk_write: at(&self.disk_write),
            disk_busy: at(&self.disk_busy),
            disk_iops: at(&self.disk_iops),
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

    /// Peak positive wattage over the recorded window.
    pub fn peak_power_watts(&self) -> f32 {
        self.power_w
            .iter()
            .copied()
            .filter(|w| w.is_finite() && *w > 0.0)
            .fold(0.0f32, f32::max)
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

/// Parsed detailed memory & swap breakdown in MiB from `/proc/meminfo`.
pub(crate) fn parse_proc_meminfo_detailed(contents: &str) -> MemoryDetail {
    let mut mem_total_kb = 0u64;
    let mut mem_avail_kb = None;
    let mut mem_free_kb = 0u64;
    let mut buffers_kb = 0u64;
    let mut cached_kb = 0u64;
    let mut sreclaimable_kb = 0u64;
    let mut shmem_kb = 0u64;
    let mut dirty_kb = 0u64;
    let mut active_kb = 0u64;
    let mut swap_total_kb = 0u64;
    let mut swap_free_kb = 0u64;
    let mut swap_cached_kb = 0u64;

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
            "Buffers:" => buffers_kb = val,
            "Cached:" => cached_kb = val,
            "SReclaimable:" => sreclaimable_kb = val,
            "Shmem:" => shmem_kb = val,
            "Dirty:" => dirty_kb = val,
            "Active:" => active_kb = val,
            "SwapTotal:" => swap_total_kb = val,
            "SwapFree:" => swap_free_kb = val,
            "SwapCached:" => swap_cached_kb = val,
            _ => {}
        }
    }

    let avail_kb = mem_avail_kb.unwrap_or(mem_free_kb).min(mem_total_kb);
    let mem_used_kb = mem_total_kb.saturating_sub(avail_kb);
    let total_mb = mem_total_kb / 1024;
    let available_mb = avail_kb / 1024;
    let free_mb = mem_free_kb.min(mem_total_kb) / 1024;

    MemoryDetail {
        used_mb: mem_used_kb / 1024,
        total_mb,
        available_mb,
        free_mb,
        buffers_mb: buffers_kb / 1024,
        cached_mb: cached_kb / 1024,
        sreclaimable_mb: sreclaimable_kb / 1024,
        shmem_mb: shmem_kb / 1024,
        dirty_mb: dirty_kb / 1024,
        active_mb: active_kb / 1024,
        swap_used_mb: swap_total_kb.saturating_sub(swap_free_kb) / 1024,
        swap_total_mb: swap_total_kb / 1024,
        swap_cached_mb: swap_cached_kb / 1024,
        psi_some_avg10: None,
        psi_full_avg10: None,
    }
}

/// Parsed memory & swap stats in MiB: `(mem_used_mb, mem_total_mb, mem_pct, swap_used_mb, swap_total_mb)`.
pub(crate) fn parse_proc_meminfo(contents: &str) -> (u64, u64, f32, u64, u64) {
    let detail = parse_proc_meminfo_detailed(contents);
    let mem_pct = if detail.total_mb > 0 {
        ((detail.used_mb as f32 / detail.total_mb as f32) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    (
        detail.used_mb,
        detail.total_mb,
        mem_pct,
        detail.swap_used_mb,
        detail.swap_total_mb,
    )
}

/// Parse `/proc/pressure/memory` lines extracting `(some_avg10, full_avg10)`.
pub(crate) fn parse_proc_pressure(contents: &str) -> (Option<f32>, Option<f32>) {
    let mut some_avg10 = None;
    let mut full_avg10 = None;
    for line in contents.lines() {
        let trimmed = line.trim();
        let target = if trimmed.starts_with("some ") {
            &mut some_avg10
        } else if trimmed.starts_with("full ") {
            &mut full_avg10
        } else {
            continue;
        };
        for tok in trimmed.split_whitespace() {
            if let Some(val_str) = tok.strip_prefix("avg10=") {
                if let Ok(v) = val_str.parse::<f32>() {
                    if v.is_finite() && v >= 0.0 {
                        *target = Some(v);
                    }
                }
            }
        }
    }
    (some_avg10, full_avg10)
}

/// Network byte counters parsed from `/proc/net/dev`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NetCounters {
    pub iface: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// Extended per-interface network counters parsed from `/proc/net/dev`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NetIfaceCounters {
    pub iface: String,
    pub rx_bytes: u64,
    pub rx_packets: u64,
    pub rx_errs: u64,
    pub rx_drop: u64,
    pub tx_bytes: u64,
    pub tx_packets: u64,
    pub tx_errs: u64,
    pub tx_drop: u64,
}

/// Parse all non-loopback interfaces from `/proc/net/dev`, sorted by physical priority then traffic.
pub(crate) fn parse_all_proc_net_dev(contents: &str) -> Vec<NetIfaceCounters> {
    let mut out = Vec::new();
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
            out.push(NetIfaceCounters {
                iface: iface.to_string(),
                rx_bytes: nums[0],
                rx_packets: nums[1],
                rx_errs: nums[2],
                rx_drop: nums[3],
                tx_bytes: nums[8],
                tx_packets: *nums.get(9).unwrap_or(&0),
                tx_errs: *nums.get(10).unwrap_or(&0),
                tx_drop: *nums.get(11).unwrap_or(&0),
            });
        }
    }

    out.sort_by(|a, b| {
        let is_physical = |iface: &str| {
            iface.starts_with("wl") || iface.starts_with("en") || iface.starts_with("eth")
        };
        let a_phys = is_physical(&a.iface);
        let b_phys = is_physical(&b.iface);
        let a_tot = a.rx_bytes.saturating_add(a.tx_bytes);
        let b_tot = b.rx_bytes.saturating_add(b.tx_bytes);
        b_phys
            .cmp(&a_phys)
            .then_with(|| b_tot.cmp(&a_tot))
            .then_with(|| a.iface.cmp(&b.iface))
    });
    out
}

/// Parse primary non-loopback interface RX/TX bytes from `/proc/net/dev`.
pub(crate) fn parse_proc_net_dev(contents: &str) -> Option<NetCounters> {
    parse_all_proc_net_dev(contents)
        .into_iter()
        .next()
        .map(|c| NetCounters {
            iface: c.iface,
            rx_bytes: c.rx_bytes,
            tx_bytes: c.tx_bytes,
        })
}

/// Returns true for whole physical block devices (`nvme0n1`, `sda`, `vda`, `mmcblk0`),
/// excluding partitions (`nvme0n1p1`, `sda1`, `mmcblk0p2`) and virtual devices (`loop0`, `zram0`, `dm-0`).
pub(crate) fn is_whole_physical_disk(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    if let Some(rest) = name.strip_prefix("nvme") {
        if let Some((ctrl, ns)) = rest.split_once('n') {
            return !ctrl.is_empty()
                && ctrl.chars().all(|c| c.is_ascii_digit())
                && !ns.is_empty()
                && ns.chars().all(|c| c.is_ascii_digit());
        }
        return false;
    }
    if let Some(rest) = name.strip_prefix("mmcblk") {
        return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit());
    }
    for prefix in ["sd", "vd", "hd", "xvd"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase());
        }
    }
    false
}

/// Map a mount source like `"/dev/nvme0n1p3"` or `"/dev/sda2"` to its whole physical disk name.
pub(crate) fn mount_source_to_block_dev(source: &str) -> Option<String> {
    let dev = source.strip_prefix("/dev/").unwrap_or(source).trim();
    if dev.is_empty() || dev.contains('/') {
        return None;
    }
    if is_whole_physical_disk(dev) {
        return Some(dev.to_string());
    }
    if dev.starts_with("nvme") || dev.starts_with("mmcblk") {
        if let Some(pos) = dev.rfind('p') {
            let suffix = &dev[pos + 1..];
            let base = &dev[..pos];
            if !suffix.is_empty()
                && suffix.chars().all(|c| c.is_ascii_digit())
                && is_whole_physical_disk(base)
            {
                return Some(base.to_string());
            }
        }
        return None;
    }
    let trimmed = dev.trim_end_matches(|c: char| c.is_ascii_digit());
    is_whole_physical_disk(trimmed).then(|| trimmed.to_string())
}

/// Extract the active `[scheduler]` token from `/sys/block/<dev>/queue/scheduler`.
pub(crate) fn parse_active_scheduler(raw: &str) -> String {
    for tok in raw.split_whitespace() {
        if let Some(inner) = tok.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            return inner.to_string();
        }
    }
    raw.split_whitespace().next().unwrap_or("").to_string()
}

/// Parse whole physical disks from Linux `/proc/diskstats`.
pub(crate) fn parse_proc_diskstats(contents: &str) -> Vec<DiskIoCounters> {
    let mut out = Vec::new();
    for line in contents.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 14 {
            continue;
        }
        let dev = f[2];
        if !is_whole_physical_disk(dev) {
            continue;
        }
        let Ok(read_ios) = f[3].parse::<u64>() else {
            continue;
        };
        let Ok(sectors_read) = f[5].parse::<u64>() else {
            continue;
        };
        let Ok(read_ms) = f[6].parse::<u64>() else {
            continue;
        };
        let Ok(write_ios) = f[7].parse::<u64>() else {
            continue;
        };
        let Ok(sectors_written) = f[9].parse::<u64>() else {
            continue;
        };
        let Ok(write_ms) = f[10].parse::<u64>() else {
            continue;
        };
        let io_in_progress = f[11].parse::<u32>().unwrap_or(0);
        let io_ms = f[12].parse::<u64>().unwrap_or(0);
        out.push(DiskIoCounters {
            dev: dev.to_string(),
            read_ios,
            sectors_read,
            read_ms,
            write_ios,
            sectors_written,
            write_ms,
            io_in_progress,
            io_ms,
        });
    }
    out.sort_by(|a, b| {
        let a_tot = a.sectors_read.saturating_add(a.sectors_written);
        let b_tot = b.sectors_read.saturating_add(b.sectors_written);
        b_tot.cmp(&a_tot).then_with(|| a.dev.cmp(&b.dev))
    });
    out
}

enum TelemetryIntent {
    Refresh,
    SelectNetIface(Option<String>),
    SelectDiskDevice(Option<String>),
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

    pub fn select_net_iface(&self, iface: Option<String>) {
        let _ = self
            .intent_tx
            .try_send(TelemetryIntent::SelectNetIface(iface));
    }

    pub fn select_disk_device(&self, dev: Option<String>) {
        let _ = self
            .intent_tx
            .try_send(TelemetryIntent::SelectDiskDevice(dev));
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
    prev_net_full: Option<NetIfaceCounters>,
    pinned_net_iface: Option<String>,
    prev_disk_counters: Vec<DiskIoCounters>,
    pinned_disk_dev: Option<String>,
    prev_rapl: Option<(u64, u64)>,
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
            prev_net_full: None,
            pinned_net_iface: None,
            prev_disk_counters: Vec::new(),
            pinned_disk_dev: None,
            prev_rapl: None,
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
        prev_net_full: None,
        pinned_net_iface: None,
        prev_disk_counters: Vec::new(),
        pinned_disk_dev: None,
        prev_rapl: None,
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
                    TelemetryIntent::SelectNetIface(choice) => {
                        poller.pinned_net_iface = choice;
                        poller.prev_net_full = None;
                        let snap = collect_snapshot(&mut poller);
                        let _ = tx.send(snap);
                    }
                    TelemetryIntent::SelectDiskDevice(choice) => {
                        poller.pinned_disk_dev = choice;
                        poller.prev_disk_counters.clear();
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

    // Memory & Swap & PSI pressure
    if let Ok(mem_str) = fs::read_to_string("/proc/meminfo") {
        let mut detail = parse_proc_meminfo_detailed(&mem_str);
        if let Ok(psi_str) = fs::read_to_string("/proc/pressure/memory") {
            let (some_avg10, full_avg10) = parse_proc_pressure(&psi_str);
            detail.psi_some_avg10 = some_avg10;
            detail.psi_full_avg10 = full_avg10;
        }
        snap.mem_used_mb = detail.used_mb;
        snap.mem_total_mb = detail.total_mb;
        snap.mem_pct = if detail.total_mb > 0 {
            ((detail.used_mb as f32 / detail.total_mb as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        snap.swap_used_mb = detail.swap_used_mb;
        snap.swap_total_mb = detail.swap_total_mb;
        snap.swap_pct = if detail.swap_total_mb > 0 {
            ((detail.swap_used_mb as f32 / detail.swap_total_mb as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        snap.mem_detail = detail;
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

    // Network throughput, PPS, errors & link speed
    if let Ok(net_str) = fs::read_to_string("/proc/net/dev") {
        let all_ifaces = parse_all_proc_net_dev(&net_str);
        snap.net_ifaces = all_ifaces.iter().map(|c| c.iface.clone()).collect();
        let chosen = poller
            .pinned_net_iface
            .as_deref()
            .and_then(|pin| all_ifaces.iter().find(|c| c.iface == pin))
            .or_else(|| all_ifaces.first())
            .cloned();
        if let Some(cur) = chosen {
            snap.net_iface = cur.iface.clone();
            snap.net_rx_bytes_total = cur.rx_bytes;
            snap.net_tx_bytes_total = cur.tx_bytes;
            snap.net_rx_errors = cur.rx_errs.saturating_add(cur.rx_drop);
            snap.net_tx_errors = cur.tx_errs.saturating_add(cur.tx_drop);
            snap.net_link_speed_mbps = read_net_link_speed_mbps(&cur.iface);
            if let Some(prev) = &poller.prev_net_full {
                if prev.iface == cur.iface {
                    let drx = cur.rx_bytes.saturating_sub(prev.rx_bytes) as f32;
                    let dtx = cur.tx_bytes.saturating_sub(prev.tx_bytes) as f32;
                    let drx_p = cur.rx_packets.saturating_sub(prev.rx_packets) as f32;
                    let dtx_p = cur.tx_packets.saturating_sub(prev.tx_packets) as f32;
                    snap.net_rx_kbs = (drx / 1024.0) / elapsed_secs;
                    snap.net_tx_kbs = (dtx / 1024.0) / elapsed_secs;
                    snap.net_rx_pps = drx_p / elapsed_secs;
                    snap.net_tx_pps = dtx_p / elapsed_secs;
                }
            }
            poller.prev_net_full = Some(cur);
        }
    }

    // Block I/O throughput, IOPS, queue depth, latency & sysfs drive metadata
    collect_disk_io(poller, &mut snap, elapsed_secs);

    // Hwmon sensors (temps & fans)
    read_hwmon_sensors(&mut snap);

    // Battery, AC & optional readable RAPL fallback
    snap.battery = read_battery_telemetry();
    if let Some((cur_uj, max_uj)) = read_rapl_energy_uj() {
        if let Some((prev_uj, prev_max)) = poller.prev_rapl {
            let range = if max_uj > 0 { max_uj } else { prev_max };
            let delta_uj = if cur_uj >= prev_uj {
                cur_uj - prev_uj
            } else if range > prev_uj {
                (range - prev_uj).saturating_add(cur_uj)
            } else {
                0
            };
            if delta_uj > 0 {
                let watts = (delta_uj as f32 / 1_000_000.0) / elapsed_secs;
                if watts.is_finite() && watts <= 300.0 {
                    snap.cpu_pkg_power_watts = Some(watts);
                }
            }
        }
        poller.prev_rapl = Some((cur_uj, max_uj));
    }

    snap.power_source =
        if snap.battery.present && !snap.battery.ac_online && snap.battery.power_watts > 0.05 {
            PowerSource::BatteryDischarge
        } else if snap.battery.present
            && snap.battery.ac_online
            && snap.battery.status.eq_ignore_ascii_case("Charging")
            && snap.battery.power_watts > 0.05
        {
            PowerSource::BatteryCharge
        } else if snap.cpu_pkg_power_watts.is_some() {
            PowerSource::CpuRapl
        } else {
            PowerSource::AcBypass
        };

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

            if energy_full_uwh > 0.0 {
                info.energy_wh = energy_uwh / 1_000_000.0;
                info.energy_full_wh = energy_full_uwh / 1_000_000.0;
                info.energy_design_wh = energy_design_uwh / 1_000_000.0;
            } else if voltage_uv > 0.0 {
                let charge_uah = read_trimmed_path(&path.join("charge_now"))
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or(0.0);
                let charge_full_uah = read_trimmed_path(&path.join("charge_full"))
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or(0.0);
                let charge_design_uah = read_trimmed_path(&path.join("charge_full_design"))
                    .and_then(|s| s.parse::<f32>().ok())
                    .unwrap_or(0.0);
                info.energy_wh = (charge_uah * voltage_uv) / 1_000_000_000_000.0;
                info.energy_full_wh = (charge_full_uah * voltage_uv) / 1_000_000_000_000.0;
                info.energy_design_wh = (charge_design_uah * voltage_uv) / 1_000_000_000_000.0;
            }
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

fn collect_disk_io(poller: &mut PollerState, snap: &mut TelemetrySnapshot, elapsed_secs: f32) {
    let Ok(diskstats_raw) = fs::read_to_string("/proc/diskstats") else {
        return;
    };
    let all_disks = parse_proc_diskstats(&diskstats_raw);
    if all_disks.is_empty() {
        return;
    }

    snap.disk_io.devices = all_disks.iter().map(|d| d.dev.clone()).collect();
    let pinned = poller
        .pinned_disk_dev
        .as_deref()
        .filter(|p| all_disks.iter().any(|d| d.dev == *p));
    snap.disk_io.device = pinned.unwrap_or("ALL").to_string();

    let selected: Vec<&DiskIoCounters> = if let Some(dev_name) = pinned {
        all_disks.iter().filter(|d| d.dev == dev_name).collect()
    } else {
        all_disks.iter().collect()
    };

    let mut total_read_bytes = 0u64;
    let mut total_write_bytes = 0u64;
    let mut d_sectors_read = 0u64;
    let mut d_sectors_written = 0u64;
    let mut d_read_ios = 0u64;
    let mut d_write_ios = 0u64;
    let mut d_wait_ms = 0u64;
    let mut max_busy_pct = 0.0f32;
    let mut queue_depth = 0u32;

    for cur in &selected {
        total_read_bytes = total_read_bytes.saturating_add(cur.sectors_read.saturating_mul(512));
        total_write_bytes =
            total_write_bytes.saturating_add(cur.sectors_written.saturating_mul(512));
        queue_depth = queue_depth.saturating_add(cur.io_in_progress);

        if let Some(prev) = poller.prev_disk_counters.iter().find(|p| p.dev == cur.dev) {
            d_sectors_read =
                d_sectors_read.saturating_add(cur.sectors_read.saturating_sub(prev.sectors_read));
            d_sectors_written = d_sectors_written
                .saturating_add(cur.sectors_written.saturating_sub(prev.sectors_written));
            let r_ios = cur.read_ios.saturating_sub(prev.read_ios);
            let w_ios = cur.write_ios.saturating_sub(prev.write_ios);
            d_read_ios = d_read_ios.saturating_add(r_ios);
            d_write_ios = d_write_ios.saturating_add(w_ios);
            let r_ms = cur.read_ms.saturating_sub(prev.read_ms);
            let w_ms = cur.write_ms.saturating_sub(prev.write_ms);
            d_wait_ms = d_wait_ms.saturating_add(r_ms).saturating_add(w_ms);
            let io_ms = cur.io_ms.saturating_sub(prev.io_ms) as f32;
            let busy = ((io_ms / (elapsed_secs * 1000.0)) * 100.0).clamp(0.0, 100.0);
            if busy > max_busy_pct {
                max_busy_pct = busy;
            }
        }
    }

    snap.disk_io.read_bytes_total = total_read_bytes;
    snap.disk_io.write_bytes_total = total_write_bytes;
    snap.disk_io.read_kbs = (d_sectors_read as f32 * 512.0 / 1024.0) / elapsed_secs;
    snap.disk_io.write_kbs = (d_sectors_written as f32 * 512.0 / 1024.0) / elapsed_secs;
    snap.disk_io.read_iops = d_read_ios as f32 / elapsed_secs;
    snap.disk_io.write_iops = d_write_ios as f32 / elapsed_secs;
    snap.disk_io.busy_pct = max_busy_pct;
    snap.disk_io.queue_depth = queue_depth;
    let total_ios = d_read_ios.saturating_add(d_write_ios);
    snap.disk_io.avg_await_ms = if total_ios > 0 {
        d_wait_ms as f32 / total_ios as f32
    } else {
        0.0
    };

    if let Some(meta_dev) = pinned.or_else(|| snap.disk_io.devices.first().map(String::as_str)) {
        let blk = Path::new("/sys/block").join(meta_dev);
        snap.disk_io.model = read_trimmed_path(&blk.join("device/model")).unwrap_or_default();
        let rot = read_trimmed_path(&blk.join("queue/rotational"));
        snap.disk_io.media_type = if meta_dev.starts_with("nvme") {
            "NVMe".into()
        } else if rot.as_deref() == Some("0") {
            "SSD".into()
        } else if rot.as_deref() == Some("1") {
            "HDD".into()
        } else {
            "BLK".into()
        };
        if let Some(sched) = read_trimmed_path(&blk.join("queue/scheduler")) {
            snap.disk_io.scheduler = parse_active_scheduler(&sched);
        }
    }

    if let Ok(psi_io) = fs::read_to_string("/proc/pressure/io") {
        let (some_io, full_io) = parse_proc_pressure(&psi_io);
        snap.disk_io.psi_some_avg10 = some_io;
        snap.disk_io.psi_full_avg10 = full_io;
    }

    poller.prev_disk_counters = all_disks;
}

fn read_net_link_speed_mbps(iface: &str) -> Option<u32> {
    if iface.is_empty() {
        return None;
    }
    let path = Path::new("/sys/class/net").join(iface).join("speed");
    let raw = read_trimmed_path(&path)?.parse::<i32>().ok()?;
    (raw > 0).then_some(raw as u32)
}

fn read_rapl_energy_uj() -> Option<(u64, u64)> {
    let energy = read_trimmed("/sys/class/powercap/intel-rapl:0/energy_uj")?
        .parse::<u64>()
        .ok()?;
    let max_range = read_trimmed("/sys/class/powercap/intel-rapl:0/max_energy_range_uj")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    Some((energy, max_range))
}

fn read_trimmed(path: &str) -> Option<String> {
    read_trimmed_path(Path::new(path))
}

fn read_trimmed_path(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}
