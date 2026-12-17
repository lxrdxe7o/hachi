use std::collections::HashSet;
use std::env;
use std::path::PathBuf;
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::{broadcast, mpsc};

/// Availability map for external CLI tools discovered on PATH.
#[derive(Debug, Clone, Default)]
pub struct ToolAvailability {
    pub asusctl: bool,
    pub supergfxctl: bool,
    pub wpctl: bool,
    pub pactl: bool,
    pub nmcli: bool,
    pub bluetoothctl: bool,
    pub tuned_adm: bool,
    pub rfkill: bool,
    pub upower: bool,
    pub systemctl: bool,
    pub brightnessctl: bool,
    pub fastfetch: bool,
    pub journalctl: bool,
    pub ss: bool,
    pub df: bool,
    pub ip: bool,
    pub ping: bool,
    pub dnf: bool,
    pub checkupdates: bool,
    pub apt: bool,
    pub flatpak: bool,
    pub nvidia_smi: bool,
    pub lsof: bool,
}

impl ToolAvailability {
    pub fn detect() -> Self {
        Self {
            asusctl: has_cmd("asusctl"),
            supergfxctl: has_cmd("supergfxctl"),
            wpctl: has_cmd("wpctl"),
            pactl: has_cmd("pactl"),
            nmcli: has_cmd("nmcli"),
            bluetoothctl: has_cmd("bluetoothctl"),
            tuned_adm: has_cmd("tuned-adm"),
            rfkill: has_cmd("rfkill"),
            upower: has_cmd("upower"),
            systemctl: has_cmd("systemctl"),
            brightnessctl: has_cmd("brightnessctl"),
            fastfetch: has_cmd("fastfetch"),
            journalctl: has_cmd("journalctl"),
            ss: has_cmd("ss"),
            df: has_cmd("df"),
            ip: has_cmd("ip"),
            ping: has_cmd("ping"),
            dnf: has_cmd("dnf"),
            checkupdates: has_cmd("checkupdates"),
            apt: has_cmd("apt"),
            flatpak: has_cmd("flatpak"),
            nvidia_smi: has_cmd("nvidia-smi"),
            lsof: has_cmd("lsof"),
        }
    }

    /// Tools shown in the CLI matrix. Package managers appear only when installed.
    pub fn as_list(&self) -> Vec<(&'static str, bool)> {
        let mut list = vec![
            ("asusctl", self.asusctl),
            ("supergfxctl", self.supergfxctl),
            ("wpctl", self.wpctl),
            ("pactl", self.pactl),
            ("nmcli", self.nmcli),
            ("bluetoothctl", self.bluetoothctl),
            ("tuned-adm", self.tuned_adm),
            ("rfkill", self.rfkill),
            ("upower", self.upower),
            ("systemctl", self.systemctl),
            ("brightnessctl", self.brightnessctl),
            ("fastfetch", self.fastfetch),
            ("journalctl", self.journalctl),
            ("ss", self.ss),
            ("ip", self.ip),
            ("ping", self.ping),
            ("df", self.df),
            ("flatpak", self.flatpak),
        ];
        for (name, present) in [
            ("dnf", self.dnf),
            ("checkupdates", self.checkupdates),
            ("apt", self.apt),
        ] {
            if present {
                list.push((name, present));
            }
        }
        list
    }
}

pub(crate) fn has_cmd(name: &str) -> bool {
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&path_var).any(|dir| {
        let candidate: PathBuf = dir.join(name);
        candidate.is_file()
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DgpuProcess {
    pub pid: u32,
    pub name: String,
    pub vram_mb: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DgpuTelemetry {
    pub present: bool,
    pub name: String,
    pub temp_c: Option<f32>,
    pub util_pct: Option<u8>,
    pub power_w: Option<f32>,
    pub vram_used_mb: u64,
    pub vram_total_mb: u64,
    pub wake_culprits: Vec<DgpuProcess>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuState {
    pub current_mode: String,
    pub supported_modes: Vec<String>,
    pub vendor: String,
    pub power_status: String,
    pub pending_action: String,
    pub pending_mode: String,
    pub has_dgpu: bool,
    pub dgpu: DgpuTelemetry,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSink {
    pub id: u32,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSource {
    pub id: u32,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioStream {
    pub id: u32,
    pub app_name: String,
    pub volume: u8,
    pub muted: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioState {
    pub sink_volume: u8,
    pub sink_muted: bool,
    pub sink_name: String,
    pub source_volume: u8,
    pub source_muted: bool,
    pub source_name: String,
    pub sinks: Vec<AudioSink>,
    pub sources: Vec<AudioSource>,
    pub streams: Vec<AudioStream>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WifiBand {
    #[default]
    Unknown,
    Band24,
    Band5,
    Band6,
}

impl WifiBand {
    pub fn from_freq_or_chan(freq_mhz: Option<u32>, chan: Option<u16>) -> Self {
        if let Some(f) = freq_mhz {
            if (2400..=2500).contains(&f) {
                return Self::Band24;
            }
            if (5000..=5900).contains(&f) {
                return Self::Band5;
            }
            if (5925..=7125).contains(&f) {
                return Self::Band6;
            }
        }
        if let Some(c) = chan {
            if (1..=14).contains(&c) {
                return Self::Band24;
            }
            if (32..=177).contains(&c) {
                return Self::Band5;
            }
        }
        Self::Unknown
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Band24 => "2.4G",
            Self::Band5 => "5G",
            Self::Band6 => "6G",
            Self::Unknown => "--",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiNetwork {
    pub in_use: bool,
    pub ssid: String,
    pub signal: u8,
    pub security: String,
    pub channel: Option<u16>,
    pub freq_mhz: Option<u32>,
    pub rate_mbps: Option<u32>,
    pub bssid: String,
    pub saved: bool,
    pub ap_count: u8,
}

impl WifiNetwork {
    pub fn band(&self) -> WifiBand {
        WifiBand::from_freq_or_chan(self.freq_mhz, self.channel)
    }

    pub fn security_short(&self) -> &'static str {
        let s = self.security.trim();
        if s.is_empty() || s == "--" {
            "OPEN"
        } else if s.contains("802.1X") || s.contains("EAP") {
            "ENT"
        } else if s.contains("SAE") || s.contains("WPA3") {
            "WPA3"
        } else if s.contains("WPA2") {
            "WPA2"
        } else if s.contains("WPA") {
            "WPA"
        } else if s.contains("WEP") {
            "WEP"
        } else {
            "SEC"
        }
    }
}

/// Individual AP/BSSID sample used by RF channel spectrum & polar radar visualizers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiApSample {
    pub ssid: String,
    pub in_use: bool,
    pub signal: u8,
    pub channel: u16,
    pub freq_mhz: u32,
    pub rate_mbps: u32,
    pub bssid: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiState {
    pub radio_enabled: bool,
    pub active_ssid: Option<String>,
    pub active_device: Option<String>,
    pub ip4_address: Option<String>,
    pub gateway: Option<String>,
    pub saved_profiles: Vec<String>,
    pub networks: Vec<WifiNetwork>,
    pub aps: Vec<WifiApSample>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtDevice {
    pub mac: String,
    pub name: String,
    pub connected: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BluetoothState {
    pub controller_name: String,
    pub powered: bool,
    pub devices: Vec<BtDevice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RfkillDevice {
    pub name: String,
    pub kind: String,
    pub soft_blocked: bool,
    pub hard_blocked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TunedState {
    pub active_profile: String,
    pub available_profiles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceStatus {
    pub name: String,
    pub active: bool,
    pub state_text: String,
    pub user_unit: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpowerBatteryInfo {
    pub model: String,
    pub technology: String,
    pub state: String,
    pub time_to_empty: Option<String>,
    pub time_to_full: Option<String>,
}

/// Complete aggregated state from external CLI tools.
#[derive(Debug, Clone, Default)]
pub struct ToolsState {
    pub available: ToolAvailability,
    pub gpu: GpuState,
    pub audio: AudioState,
    pub wifi: WifiState,
    pub bluetooth: BluetoothState,
    pub rfkill: Vec<RfkillDevice>,
    pub tuned: TunedState,
    pub services: Vec<ServiceStatus>,
    pub upower_extra: Option<UpowerBatteryInfo>,
}

/// Asynchronous intents sent from UI to CLI Tools Actor.
#[derive(Debug, Clone)]
pub enum ToolIntent {
    RefreshAll,
    RefreshAudio,
    RefreshNetwork,
    RefreshBluetooth,
    RefreshGpu,
    RefreshTuned,
    RefreshServices,
    AudioSinkVolumeDelta(i8),
    AudioSinkSetVolume(u8),
    AudioSinkToggleMute,
    AudioSourceVolumeDelta(i8),
    AudioSourceSetVolume(u8),
    AudioSourceToggleMute,
    AudioSetDefaultSink(u32),
    AudioSetDefaultSource(u32),
    AudioStreamVolumeDelta { id: u32, delta: i8 },
    AudioStreamSetVolume { id: u32, volume: u8 },
    AudioStreamToggleMute(u32),
    WifiToggleRadio(bool),
    WifiRescan,
    WifiConnect(String),
    WifiConnectWithPassword { ssid: String, password: String },
    WifiDisconnect(String),
    WifiForget(String),
    BtTogglePower(bool),
    BtToggleConnect { mac: String, connect: bool },
    GpuSetMode(String),
    TunedSetProfile(String),
    Shutdown,
}

/// Non-blocking state updates sent back to UI.
#[derive(Debug, Clone)]
pub enum ToolUpdate {
    Availability(ToolAvailability),
    FullRefresh(Box<ToolsState>),
    AudioUpdated(AudioState),
    WifiUpdated(WifiState),
    BluetoothUpdated(BluetoothState),
    RfkillUpdated(Vec<RfkillDevice>),
    GpuUpdated(GpuState),
    TunedUpdated(TunedState),
    ServicesUpdated(Vec<ServiceStatus>),
    UpowerUpdated(Option<UpowerBatteryInfo>),
    Toast { message: String, is_error: bool },
}

// =============================================================================
// Pure, Testable CLI Output Parsers
// =============================================================================

/// Parse `wpctl get-volume` output (e.g. `"Volume: 0.88"` or `"Volume: 1.00 [MUTED]"`).
pub(crate) fn parse_wpctl_volume(output: &str) -> Option<(u8, bool)> {
    let line = output.lines().find(|l| l.contains("Volume:"))?;
    let muted = line.contains("[MUTED]");
    let after = line.split("Volume:").nth(1)?.trim();
    let num_str = after.split_whitespace().next()?;
    let val = num_str.parse::<f32>().ok()?;
    let pct = (val * 100.0).round().clamp(0.0, 150.0) as u8;
    Some((pct, muted))
}

fn parse_wpctl_section(output: &str, section_header: &str) -> Vec<(u32, String, bool)> {
    let mut items = Vec::new();
    let mut in_audio = false;
    let mut in_section = false;

    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed == "Audio" {
            in_audio = true;
            in_section = false;
            continue;
        }
        if trimmed == "Video" || trimmed == "Settings" {
            in_audio = false;
            in_section = false;
            continue;
        }
        if !in_audio {
            continue;
        }

        if trimmed.contains(section_header) {
            in_section = true;
            continue;
        }
        if in_section
            && (trimmed.contains("Sinks:")
                || trimmed.contains("Sources:")
                || trimmed.contains("Filters:")
                || trimmed.contains("Streams:")
                || trimmed.contains("Devices:"))
        {
            break;
        }
        if !in_section {
            continue;
        }

        // Strip box-drawing prefix characters ('│', '├', '└', '─')
        let clean = trimmed.trim_start_matches(['│', '├', '└', '─', ' ']).trim();
        if clean.is_empty() {
            continue;
        }
        let is_default = clean.starts_with('*');
        let rest = clean.trim_start_matches('*').trim();
        let Some((id_str, desc_part)) = rest.split_once('.') else {
            continue;
        };
        let Ok(id) = id_str.trim().parse::<u32>() else {
            continue;
        };
        let name = desc_part
            .split('[')
            .next()
            .unwrap_or(desc_part)
            .trim()
            .to_string();
        if !name.is_empty() {
            items.push((id, name, is_default));
        }
    }

    items
}

/// Parse PipeWire sinks from `wpctl status` output.
pub(crate) fn parse_wpctl_sinks(output: &str) -> Vec<AudioSink> {
    parse_wpctl_section(output, "Sinks:")
        .into_iter()
        .map(|(id, name, is_default)| AudioSink {
            id,
            name,
            is_default,
        })
        .collect()
}

/// Parse PipeWire sources (microphones/inputs) from `wpctl status` output.
pub(crate) fn parse_wpctl_sources(output: &str) -> Vec<AudioSource> {
    parse_wpctl_section(output, "Sources:")
        .into_iter()
        .map(|(id, name, is_default)| AudioSource {
            id,
            name,
            is_default,
        })
        .collect()
}

/// Parse `pactl list sink-inputs` output into per-application audio streams.
pub(crate) fn parse_pactl_sink_inputs(output: &str) -> Vec<AudioStream> {
    let mut streams = Vec::new();
    let mut cur_id: Option<u32> = None;
    let mut cur_muted = false;
    let mut cur_vol: u8 = 100;
    let mut app_name: Option<String> = None;
    let mut media_name: Option<String> = None;

    let flush = |streams: &mut Vec<AudioStream>,
                 id: Option<u32>,
                 app_name: &mut Option<String>,
                 media_name: &mut Option<String>,
                 vol: u8,
                 muted: bool| {
        if let Some(id) = id {
            let label = app_name
                .take()
                .or_else(|| media_name.take())
                .unwrap_or_else(|| format!("Stream #{}", id));
            streams.push(AudioStream {
                id,
                app_name: label,
                volume: vol,
                muted,
            });
        }
        *app_name = None;
        *media_name = None;
    };

    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Sink Input #") {
            flush(
                &mut streams,
                cur_id,
                &mut app_name,
                &mut media_name,
                cur_vol,
                cur_muted,
            );
            cur_id = rest.trim().parse::<u32>().ok();
            cur_muted = false;
            cur_vol = 100;
            continue;
        }
        if cur_id.is_none() {
            continue;
        }
        if let Some(m) = trimmed.strip_prefix("Mute:") {
            cur_muted = m.trim().eq_ignore_ascii_case("yes");
        } else if trimmed.starts_with("Volume:") {
            for part in trimmed.split('/') {
                let p = part.trim();
                if let Some(pct_str) = p.strip_suffix('%') {
                    if let Ok(pct) = pct_str.trim().parse::<u16>() {
                        cur_vol = pct.min(150) as u8;
                        break;
                    }
                }
            }
        } else if let Some(val) = trimmed.strip_prefix("application.name = ") {
            let cleaned = val.trim().trim_matches('"').trim();
            if !cleaned.is_empty() {
                app_name = Some(cleaned.to_string());
            }
        } else if let Some(val) = trimmed.strip_prefix("media.name = ") {
            let cleaned = val.trim().trim_matches('"').trim();
            if !cleaned.is_empty() {
                media_name = Some(cleaned.to_string());
            }
        }
    }

    flush(
        &mut streams,
        cur_id,
        &mut app_name,
        &mut media_name,
        cur_vol,
        cur_muted,
    );
    streams
}

/// Split a `nmcli -t` terse line on unescaped `:` while unescaping `\:` and `\\`.
pub(crate) fn split_nmcli_terse_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.peek().copied() {
                Some(':') => {
                    cur.push(':');
                    chars.next();
                }
                Some('\\') => {
                    cur.push('\\');
                    chars.next();
                }
                Some(other) => {
                    cur.push(other);
                    chars.next();
                }
                None => cur.push('\\'),
            }
        } else if c == ':' {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

pub(crate) fn derive_freq_from_channel(ch: u16) -> Option<u32> {
    if (1..=13).contains(&ch) {
        Some(2407 + 5 * ch as u32)
    } else if ch == 14 {
        Some(2484)
    } else if (32..=177).contains(&ch) {
        Some(5000 + 5 * ch as u32)
    } else {
        None
    }
}

/// Parse `nmcli -t -f NAME,TYPE,DEVICE,STATE con show --active` for active Wi-Fi connection.
pub(crate) fn parse_nmcli_active(output: &str) -> (Option<String>, Option<String>) {
    for line in output.lines() {
        let parts = split_nmcli_terse_fields(line);
        if parts.len() >= 4 {
            let name = parts[0].trim();
            let kind = parts[1].trim();
            let device = parts[2].trim();
            let state = parts[3].trim();
            if (kind.contains("wireless") || kind == "wifi") && state == "activated" {
                return (
                    (!name.is_empty()).then(|| name.to_string()),
                    (!device.is_empty()).then(|| device.to_string()),
                );
            }
        }
    }
    (None, None)
}

/// Parse `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY[,CHAN,FREQ,RATE,BSSID] dev wifi list`.
pub(crate) fn parse_nmcli_wifi_list(output: &str) -> Vec<WifiNetwork> {
    let mut list: Vec<WifiNetwork> = Vec::new();
    for line in output.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let parts = split_nmcli_terse_fields(line);
        if parts.len() < 4 {
            continue;
        }
        let in_use = parts[0].trim() == "*";
        let ssid = parts[1].trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        let signal = parts[2].trim().parse::<u8>().unwrap_or(0).min(100);
        let security = parts[3].trim().to_string();
        let channel = parts
            .get(4)
            .and_then(|s| s.trim().parse::<u16>().ok())
            .filter(|&c| c > 0);
        let freq_mhz = parts
            .get(5)
            .and_then(|s| s.split_whitespace().next())
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&f| f > 0)
            .or_else(|| channel.and_then(derive_freq_from_channel));
        let rate_mbps = parts
            .get(6)
            .and_then(|s| s.split_whitespace().next())
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&r| r > 0);
        let bssid = parts
            .get(7)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        if let Some(existing) = list.iter_mut().find(|n| n.ssid == ssid) {
            existing.ap_count = existing.ap_count.saturating_add(1);
            let prefer_new = (in_use && !existing.in_use)
                || (in_use == existing.in_use && signal > existing.signal);
            existing.in_use |= in_use;
            if signal > existing.signal {
                existing.signal = signal;
            }
            if existing.security.is_empty() && !security.is_empty() {
                existing.security = security;
            }
            if prefer_new {
                if channel.is_some() {
                    existing.channel = channel;
                }
                if freq_mhz.is_some() {
                    existing.freq_mhz = freq_mhz;
                }
                if rate_mbps.is_some() {
                    existing.rate_mbps = rate_mbps;
                }
                if !bssid.is_empty() {
                    existing.bssid = bssid;
                }
            } else {
                if existing.channel.is_none() {
                    existing.channel = channel;
                }
                if existing.freq_mhz.is_none() {
                    existing.freq_mhz = freq_mhz;
                }
                if existing.rate_mbps.is_none() {
                    existing.rate_mbps = rate_mbps;
                }
                if existing.bssid.is_empty() && !bssid.is_empty() {
                    existing.bssid = bssid;
                }
            }
        } else {
            list.push(WifiNetwork {
                in_use,
                ssid,
                signal,
                security,
                channel,
                freq_mhz,
                rate_mbps,
                bssid,
                saved: false,
                ap_count: 1,
            });
        }
    }

    list.sort_by(|a, b| {
        b.in_use
            .cmp(&a.in_use)
            .then_with(|| b.signal.cmp(&a.signal))
    });
    list
}

/// Parse every visible AP/BSSID row (including hidden SSIDs) for RF spectrum density.
pub(crate) fn parse_nmcli_wifi_aps(output: &str) -> Vec<WifiApSample> {
    let mut aps = Vec::new();
    for line in output.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let parts = split_nmcli_terse_fields(line);
        if parts.len() < 5 {
            continue;
        }
        let in_use = parts[0].trim() == "*";
        let raw_ssid = parts[1].trim();
        let ssid = if raw_ssid.is_empty() {
            "<hidden>".to_string()
        } else {
            raw_ssid.to_string()
        };
        let signal = parts[2].trim().parse::<u8>().unwrap_or(0).min(100);
        let channel = parts[4].trim().parse::<u16>().unwrap_or(0);
        let freq_mhz = parts
            .get(5)
            .and_then(|s| s.split_whitespace().next())
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&f| f > 0)
            .or_else(|| derive_freq_from_channel(channel))
            .unwrap_or(0);
        if freq_mhz == 0 {
            continue;
        }
        let rate_mbps = parts
            .get(6)
            .and_then(|s| s.split_whitespace().next())
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let bssid = parts
            .get(7)
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        aps.push(WifiApSample {
            ssid,
            in_use,
            signal,
            channel,
            freq_mhz,
            rate_mbps,
            bssid,
        });
    }
    aps
}

/// Parse `nmcli -t -f NAME,TYPE con show` for saved Wi-Fi connection profiles.
pub(crate) fn parse_nmcli_saved_wifi(output: &str) -> Vec<String> {
    let mut saved = Vec::new();
    for line in output.lines() {
        let parts = split_nmcli_terse_fields(line);
        if parts.len() >= 2 {
            let name = parts[0].trim();
            let kind = parts[1].trim();
            if !name.is_empty()
                && (kind.contains("wireless") || kind == "wifi")
                && !saved.iter().any(|s| s == name)
            {
                saved.push(name.to_string());
            }
        }
    }
    saved
}

/// Parse `nmcli -t -f IP4.ADDRESS,IP4.GATEWAY dev show <dev>` into `(ip4_address, gateway)`.
pub(crate) fn parse_nmcli_dev_ip(output: &str) -> (Option<String>, Option<String>) {
    let mut ip4 = None;
    let mut gw = None;
    for line in output.lines() {
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let k = key.trim();
        let v = val.trim();
        if v.is_empty() || v == "--" {
            continue;
        }
        if k.starts_with("IP4.ADDRESS") && ip4.is_none() {
            ip4 = Some(v.to_string());
        } else if k.starts_with("IP4.GATEWAY") && gw.is_none() {
            gw = Some(v.to_string());
        }
    }
    (ip4, gw)
}

/// Parse `bluetoothctl show` into `(controller_name, powered)`.
pub(crate) fn parse_bluetoothctl_show(output: &str) -> (String, bool) {
    let mut name = String::new();
    let mut powered = false;

    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("Alias:") {
            if name.is_empty() {
                name = val.trim().to_string();
            }
        } else if let Some(val) = trimmed.strip_prefix("Name:") {
            name = val.trim().to_string();
        } else if let Some(val) = trimmed.strip_prefix("Powered:") {
            powered = val.trim().eq_ignore_ascii_case("yes");
        }
    }

    if name.is_empty() {
        name = "Bluetooth".into();
    }
    (name, powered)
}

/// Parse `bluetoothctl devices` + `bluetoothctl devices Connected` outputs.
pub(crate) fn parse_bluetoothctl_devices(
    all_output: &str,
    connected_output: &str,
) -> Vec<BtDevice> {
    let connected_macs: HashSet<String> = connected_output
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            if parts.next()? == "Device" {
                Some(parts.next()?.to_string())
            } else {
                None
            }
        })
        .collect();

    let mut devices = Vec::new();
    for line in all_output.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("Device ") else {
            continue;
        };
        let Some((mac, name)) = rest.split_once(' ') else {
            continue;
        };
        let mac = mac.trim().to_string();
        let name = name.trim().to_string();
        if !mac.is_empty() {
            let connected = connected_macs.contains(&mac);
            devices.push(BtDevice {
                mac,
                name,
                connected,
            });
        }
    }

    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.cmp(&b.name))
    });
    devices
}

/// Parse `supergfxctl -s` supported modes list (e.g. `"[Integrated, Hybrid]"`).
pub(crate) fn parse_supergfx_modes(output: &str) -> Vec<String> {
    output
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Parse `nvidia-smi --query-gpu=name,temperature.gpu,utilization.gpu,power.draw,memory.used,memory.total --format=csv,noheader,nounits`.
pub(crate) fn parse_nvidia_smi_query(output: &str) -> Option<DgpuTelemetry> {
    let line = output.lines().find(|l| !l.trim().is_empty())?;
    let parts: Vec<&str> = line.split(',').map(str::trim).collect();
    if parts.len() < 6 {
        return None;
    }
    let name = parts[0].to_string();
    if name.is_empty() {
        return None;
    }
    let parse_f = |s: &str| -> Option<f32> { s.parse::<f32>().ok() };
    let parse_u64 = |s: &str| -> u64 {
        s.parse::<f64>()
            .ok()
            .map(|v| v.round().max(0.0) as u64)
            .unwrap_or(0)
    };
    Some(DgpuTelemetry {
        present: true,
        name,
        temp_c: parse_f(parts[1]),
        util_pct: parse_f(parts[2]).map(|u| u.round().clamp(0.0, 100.0) as u8),
        power_w: parse_f(parts[3]),
        vram_used_mb: parse_u64(parts[4]),
        vram_total_mb: parse_u64(parts[5]),
        wake_culprits: Vec::new(),
    })
}

/// Parse `nvidia-smi --query-compute-apps=pid,process_name,used_memory --format=csv,noheader,nounits`.
pub(crate) fn parse_nvidia_smi_apps(output: &str) -> Vec<DgpuProcess> {
    let mut out = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.contains("No running processes") {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
        if parts.len() < 3 {
            continue;
        }
        let Ok(pid) = parts[0].parse::<u32>() else {
            continue;
        };
        let raw_name = parts[1];
        let name = raw_name.rsplit('/').next().unwrap_or(raw_name).to_string();
        let vram_mb = parts[2]
            .parse::<f64>()
            .ok()
            .map(|v| v.round().max(0.0) as u64)
            .unwrap_or(0);
        out.push(DgpuProcess {
            pid,
            name,
            vram_mb,
            reason: "CUDA / compute context".into(),
        });
    }
    out
}

/// Parse `lsof` output referencing `/dev/nvidia*` or `/dev/dri/renderD129` into deduplicated processes.
pub(crate) fn parse_lsof_gpu_users(output: &str) -> Vec<DgpuProcess> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("COMMAND ") {
            continue;
        }
        let cols: Vec<&str> = trimmed.split_whitespace().collect();
        if cols.len() < 2 {
            continue;
        }
        let Ok(pid) = cols[1].parse::<u32>() else {
            continue;
        };
        if !seen.insert(pid) {
            continue;
        }
        let dev = cols.last().copied().unwrap_or("/dev/dri");
        out.push(DgpuProcess {
            pid,
            name: cols[0].to_string(),
            vram_mb: 0,
            reason: format!("open fd ({})", dev),
        });
    }
    out
}

/// Parse `tuned-adm list` and `tuned-adm active`.
pub(crate) fn parse_tuned_list(list_output: &str, active_output: &str) -> TunedState {
    let active_profile = active_output
        .lines()
        .find_map(|line| {
            line.split_once(':')
                .map(|(_, right)| right.trim().to_string())
        })
        .unwrap_or_else(|| "unknown".into());

    let mut available_profiles = Vec::new();
    for line in list_output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("- ") {
            if let Some(name) = rest.split_whitespace().next() {
                available_profiles.push(name.trim().to_string());
            }
        }
    }

    TunedState {
        active_profile,
        available_profiles,
    }
}

/// Parse `rfkill list` output.
pub(crate) fn parse_rfkill_list(output: &str) -> Vec<RfkillDevice> {
    let mut devices = Vec::new();
    let mut current: Option<RfkillDevice> = None;

    for line in output.lines() {
        if !line.starts_with('\t') && !line.starts_with(' ') && line.contains(':') {
            if let Some(dev) = current.take() {
                devices.push(dev);
            }
            // Format: "0: hci0: Bluetooth"
            let parts: Vec<&str> = line.splitn(3, ':').collect();
            if parts.len() == 3 {
                current = Some(RfkillDevice {
                    name: parts[1].trim().to_string(),
                    kind: parts[2].trim().to_string(),
                    soft_blocked: false,
                    hard_blocked: false,
                });
            }
        } else if let Some(ref mut dev) = current {
            let trimmed = line.trim();
            if let Some(v) = trimmed.strip_prefix("Soft blocked:") {
                dev.soft_blocked = v.trim().eq_ignore_ascii_case("yes");
            } else if let Some(v) = trimmed.strip_prefix("Hard blocked:") {
                dev.hard_blocked = v.trim().eq_ignore_ascii_case("yes");
            }
        }
    }
    if let Some(dev) = current {
        devices.push(dev);
    }

    devices
}

/// Parse `upower -i <battery>` output for extra model/technology/time info.
pub(crate) fn parse_upower_info(output: &str) -> Option<UpowerBatteryInfo> {
    let mut info = UpowerBatteryInfo::default();
    let mut found = false;

    for line in output.lines() {
        let trimmed = line.trim();
        let Some((k, v)) = trimmed.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim().to_string();
        match key {
            "model" => {
                info.model = val;
                found = true;
            }
            "technology" => {
                info.technology = val;
                found = true;
            }
            "state" => {
                info.state = val;
                found = true;
            }
            "time to empty" => info.time_to_empty = Some(val),
            "time to full" => info.time_to_full = Some(val),
            _ => {}
        }
    }

    found.then_some(info)
}

// =============================================================================
// Subprocess Runner & Async Actor
// =============================================================================

async fn run_tool(cmd: &str, args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let fut = Command::new(cmd).args(args).output();
    match tokio::time::timeout(Duration::from_secs(timeout_secs), fut).await {
        Ok(Ok(out)) => {
            let stdout = String::from_utf8_lossy(&out.stdout).to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
            if out.status.success() {
                Ok(stdout)
            } else {
                let err_msg = if stderr.trim().is_empty() {
                    stdout.trim().to_string()
                } else {
                    stderr.trim().to_string()
                };
                Err(if err_msg.is_empty() {
                    format!("{} exited with {}", cmd, out.status)
                } else {
                    err_msg
                })
            }
        }
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(format!("{} timed out after {}s", cmd, timeout_secs)),
    }
}

async fn check_unit(unit: &'static str, user_unit: bool) -> ServiceStatus {
    let res = if user_unit {
        run_tool("systemctl", &["--user", "is-active", unit], 2).await
    } else {
        run_tool("systemctl", &["is-active", unit], 2).await
    };
    let state_text = match res {
        Ok(s) => s.trim().to_string(),
        Err(s) => s.lines().next().unwrap_or("inactive").trim().to_string(),
    };
    ServiceStatus {
        name: unit.to_string(),
        active: state_text == "active",
        state_text,
        user_unit,
    }
}

pub struct CliToolsHandle {
    intent_tx: mpsc::Sender<ToolIntent>,
    update_rx: broadcast::Receiver<ToolUpdate>,
}

impl CliToolsHandle {
    pub fn spawn() -> Self {
        let (intent_tx, intent_rx) = mpsc::channel(32);
        let (update_tx, update_rx) = broadcast::channel(64);
        let actor = CliToolsActor::new(intent_rx, update_tx);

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

    pub fn send(&self, intent: ToolIntent) {
        let _ = self.intent_tx.try_send(intent);
    }

    pub fn try_recv(&mut self) -> Option<ToolUpdate> {
        loop {
            match self.update_rx.try_recv() {
                Ok(u) => return Some(u),
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    }

    pub fn shutdown(&self) {
        let _ = self.intent_tx.try_send(ToolIntent::Shutdown);
    }
}

struct CliToolsActor {
    intent_rx: mpsc::Receiver<ToolIntent>,
    update_tx: broadcast::Sender<ToolUpdate>,
    avail: ToolAvailability,
}

impl CliToolsActor {
    fn new(
        intent_rx: mpsc::Receiver<ToolIntent>,
        update_tx: broadcast::Sender<ToolUpdate>,
    ) -> Self {
        Self {
            intent_rx,
            update_tx,
            avail: ToolAvailability::detect(),
        }
    }

    async fn run(mut self) {
        self.refresh_all().await;

        let mut fast_tick = tokio::time::interval(Duration::from_secs(5));
        fast_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Consume immediate first tick
        fast_tick.tick().await;

        loop {
            tokio::select! {
                Some(intent) = self.intent_rx.recv() => {
                    match intent {
                        ToolIntent::RefreshAll => self.refresh_all().await,
                        ToolIntent::RefreshAudio => {
                            let audio = self.fetch_audio().await;
                            let _ = self.update_tx.send(ToolUpdate::AudioUpdated(audio));
                        }
                        ToolIntent::RefreshNetwork => {
                            let wifi = self.fetch_wifi().await;
                            let _ = self.update_tx.send(ToolUpdate::WifiUpdated(wifi));
                        }
                        ToolIntent::RefreshBluetooth => {
                            let bt = self.fetch_bluetooth().await;
                            let _ = self.update_tx.send(ToolUpdate::BluetoothUpdated(bt));
                        }
                        ToolIntent::RefreshGpu => {
                            let gpu = self.fetch_gpu().await;
                            let _ = self.update_tx.send(ToolUpdate::GpuUpdated(gpu));
                        }
                        ToolIntent::RefreshTuned => {
                            let tuned = self.fetch_tuned().await;
                            let _ = self.update_tx.send(ToolUpdate::TunedUpdated(tuned));
                        }
                        ToolIntent::RefreshServices => {
                            let services = self.fetch_services().await;
                            let _ = self.update_tx.send(ToolUpdate::ServicesUpdated(services));
                        }
                        ToolIntent::AudioSinkVolumeDelta(delta) => self.adjust_audio_volume("@DEFAULT_AUDIO_SINK@", delta, "1.5").await,
                        ToolIntent::AudioSinkSetVolume(vol) => self.set_audio_volume("@DEFAULT_AUDIO_SINK@", vol, 150, "1.5").await,
                        ToolIntent::AudioSinkToggleMute => self.toggle_audio_mute("@DEFAULT_AUDIO_SINK@", "Speaker").await,
                        ToolIntent::AudioSourceVolumeDelta(delta) => self.adjust_audio_volume("@DEFAULT_AUDIO_SOURCE@", delta, "1.0").await,
                        ToolIntent::AudioSourceSetVolume(vol) => self.set_audio_volume("@DEFAULT_AUDIO_SOURCE@", vol, 100, "1.0").await,
                        ToolIntent::AudioSourceToggleMute => self.toggle_audio_mute("@DEFAULT_AUDIO_SOURCE@", "Mic").await,
                        ToolIntent::AudioSetDefaultSink(id) => self.set_default_audio_device(id, false).await,
                        ToolIntent::AudioSetDefaultSource(id) => self.set_default_audio_device(id, true).await,
                        ToolIntent::AudioStreamVolumeDelta { id, delta } => {
                            self.adjust_stream_volume(id, delta).await
                        }
                        ToolIntent::AudioStreamSetVolume { id, volume } => {
                            self.set_stream_volume(id, volume).await
                        }
                        ToolIntent::AudioStreamToggleMute(id) => self.toggle_stream_mute(id).await,
                        ToolIntent::WifiToggleRadio(enable) => self.toggle_wifi_radio(enable).await,
                        ToolIntent::WifiRescan => self.rescan_wifi().await,
                        ToolIntent::WifiConnect(ssid) => self.connect_wifi(&ssid).await,
                        ToolIntent::WifiConnectWithPassword { ssid, password } => {
                            self.connect_wifi_with_password(&ssid, &password).await
                        }
                        ToolIntent::WifiDisconnect(ssid) => self.disconnect_wifi(&ssid).await,
                        ToolIntent::WifiForget(ssid) => self.forget_wifi(&ssid).await,
                        ToolIntent::BtTogglePower(enable) => self.toggle_bt_power(enable).await,
                        ToolIntent::BtToggleConnect { mac, connect } => self.toggle_bt_connect(&mac, connect).await,
                        ToolIntent::GpuSetMode(mode) => self.set_gpu_mode(&mode).await,
                        ToolIntent::TunedSetProfile(profile) => self.set_tuned_profile(&profile).await,
                        ToolIntent::Shutdown => break,
                    }
                }
                _ = fast_tick.tick() => {
                    let audio = self.fetch_audio().await;
                    let _ = self.update_tx.send(ToolUpdate::AudioUpdated(audio));
                    let services = self.fetch_services().await;
                    let _ = self.update_tx.send(ToolUpdate::ServicesUpdated(services));
                }
                else => break,
            }
        }
    }

    async fn refresh_all(&self) {
        let _ = self
            .update_tx
            .send(ToolUpdate::Availability(self.avail.clone()));

        let _ = tokio::join!(
            async {
                let v = self.fetch_gpu().await;
                let _ = self.update_tx.send(ToolUpdate::GpuUpdated(v));
            },
            async {
                let v = self.fetch_audio().await;
                let _ = self.update_tx.send(ToolUpdate::AudioUpdated(v));
            },
            async {
                let v = self.fetch_wifi().await;
                let _ = self.update_tx.send(ToolUpdate::WifiUpdated(v));
            },
            async {
                let v = self.fetch_bluetooth().await;
                let _ = self.update_tx.send(ToolUpdate::BluetoothUpdated(v));
            },
            async {
                let v = self.fetch_rfkill().await;
                let _ = self.update_tx.send(ToolUpdate::RfkillUpdated(v));
            },
            async {
                let v = self.fetch_tuned().await;
                let _ = self.update_tx.send(ToolUpdate::TunedUpdated(v));
            },
            async {
                let v = self.fetch_services().await;
                let _ = self.update_tx.send(ToolUpdate::ServicesUpdated(v));
            },
            async {
                let v = self.fetch_upower_battery().await;
                let _ = self.update_tx.send(ToolUpdate::UpowerUpdated(v));
            },
        );
    }

    async fn fetch_gpu(&self) -> GpuState {
        let dgpu = self.fetch_dgpu_telemetry().await;
        if !self.avail.supergfxctl {
            return GpuState {
                current_mode: if dgpu.present {
                    "Active".into()
                } else {
                    "Unavailable".into()
                },
                power_status: if dgpu.present {
                    "active".into()
                } else {
                    "supergfxctl not installed".into()
                },
                has_dgpu: dgpu.present,
                dgpu,
                ..Default::default()
            };
        }

        let (mode_res, sup_res, vendor_res, status_res, pend_act, pend_mode) = tokio::join!(
            run_tool("supergfxctl", &["-g"], 2),
            run_tool("supergfxctl", &["-s"], 2),
            run_tool("supergfxctl", &["-V"], 2),
            run_tool("supergfxctl", &["-S"], 2),
            run_tool("supergfxctl", &["-p"], 2),
            run_tool("supergfxctl", &["-P"], 2),
        );

        let current_mode = mode_res
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "Unknown".into());
        let supported_modes = sup_res
            .map(|s| parse_supergfx_modes(&s))
            .unwrap_or_default();
        let vendor = vendor_res
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "Integrated".into());
        let (power_status, has_dgpu) = match status_res {
            Ok(s) => (s.trim().to_string(), true),
            Err(_) => ("iGPU Only (No discrete GPU)".into(), dgpu.present),
        };
        let pending_action = pend_act
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "None".into());
        let pending_mode = pend_mode
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "Unknown".into());

        GpuState {
            current_mode,
            supported_modes,
            vendor,
            power_status,
            pending_action,
            pending_mode,
            has_dgpu,
            dgpu,
        }
    }

    async fn fetch_dgpu_telemetry(&self) -> DgpuTelemetry {
        let mut dgpu = if self.avail.nvidia_smi {
            let (q_res, apps_res) = tokio::join!(
                run_tool(
                    "nvidia-smi",
                    &[
                        "--query-gpu=name,temperature.gpu,utilization.gpu,power.draw,memory.used,memory.total",
                        "--format=csv,noheader,nounits"
                    ],
                    2
                ),
                run_tool(
                    "nvidia-smi",
                    &[
                        "--query-compute-apps=pid,process_name,used_memory",
                        "--format=csv,noheader,nounits"
                    ],
                    2
                )
            );
            let mut parsed = q_res
                .ok()
                .and_then(|s| parse_nvidia_smi_query(&s))
                .unwrap_or_default();
            if let Ok(apps) = apps_res {
                parsed.wake_culprits = parse_nvidia_smi_apps(&apps);
            }
            parsed
        } else {
            DgpuTelemetry::default()
        };

        if !dgpu.present {
            dgpu = read_sysfs_dgpu();
        }

        if self.avail.lsof {
            if let Ok(out) = run_tool(
                "lsof",
                &["/dev/nvidia0", "/dev/nvidiactl", "/dev/dri/renderD129"],
                2,
            )
            .await
            {
                let mut seen: HashSet<u32> = dgpu.wake_culprits.iter().map(|c| c.pid).collect();
                for user in parse_lsof_gpu_users(&out) {
                    if seen.insert(user.pid) {
                        dgpu.wake_culprits.push(user);
                    }
                }
            }
        }
        dgpu
    }

    async fn fetch_audio(&self) -> AudioState {
        if !self.avail.wpctl {
            return AudioState {
                sink_name: "wpctl unavailable".into(),
                ..Default::default()
            };
        }

        let (sink_res, src_res, status_res, streams_res) = tokio::join!(
            run_tool("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"], 2),
            run_tool("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"], 2),
            run_tool("wpctl", &["status"], 2),
            async {
                if self.avail.pactl {
                    run_tool("pactl", &["list", "sink-inputs"], 2).await
                } else {
                    Err("pactl missing".into())
                }
            },
        );

        let (sink_volume, sink_muted) = sink_res
            .ok()
            .and_then(|s| parse_wpctl_volume(&s))
            .unwrap_or((0, false));
        let (source_volume, source_muted) = src_res
            .ok()
            .and_then(|s| parse_wpctl_volume(&s))
            .unwrap_or((0, true));
        let status_str = status_res.ok().unwrap_or_default();
        let sinks = parse_wpctl_sinks(&status_str);
        let sources = parse_wpctl_sources(&status_str);
        let streams = streams_res
            .ok()
            .map(|s| parse_pactl_sink_inputs(&s))
            .unwrap_or_default();

        let sink_name = sinks
            .iter()
            .find(|s| s.is_default)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Default Sink".into());
        let source_name = sources
            .iter()
            .find(|s| s.is_default)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Default Mic".into());

        AudioState {
            sink_volume,
            sink_muted,
            sink_name,
            source_volume,
            source_muted,
            source_name,
            sinks,
            sources,
            streams,
        }
    }

    async fn fetch_wifi(&self) -> WifiState {
        if !self.avail.nmcli {
            return WifiState::default();
        }

        let (radio_res, active_res, list_res, saved_res) = tokio::join!(
            run_tool("nmcli", &["radio", "wifi"], 3),
            run_tool(
                "nmcli",
                &[
                    "-t",
                    "-f",
                    "NAME,TYPE,DEVICE,STATE",
                    "con",
                    "show",
                    "--active"
                ],
                3
            ),
            run_tool(
                "nmcli",
                &[
                    "-t",
                    "-f",
                    "IN-USE,SSID,SIGNAL,SECURITY,CHAN,FREQ,RATE,BSSID",
                    "dev",
                    "wifi",
                    "list"
                ],
                4
            ),
            run_tool("nmcli", &["-t", "-f", "NAME,TYPE", "con", "show"], 3),
        );

        let radio_enabled = radio_res
            .map(|s| s.trim().eq_ignore_ascii_case("enabled"))
            .unwrap_or(false);
        let (active_ssid, active_device) = active_res
            .map(|s| parse_nmcli_active(&s))
            .unwrap_or((None, None));
        let (ip4_address, gateway) = if let Some(ref dev) = active_device {
            run_tool(
                "nmcli",
                &["-t", "-f", "IP4.ADDRESS,IP4.GATEWAY", "dev", "show", dev],
                3,
            )
            .await
            .map(|s| parse_nmcli_dev_ip(&s))
            .unwrap_or((None, None))
        } else {
            (None, None)
        };
        let saved_profiles = saved_res
            .map(|s| parse_nmcli_saved_wifi(&s))
            .unwrap_or_default();
        let list_raw = list_res.unwrap_or_default();
        let mut networks = parse_nmcli_wifi_list(&list_raw);
        for net in &mut networks {
            net.saved = saved_profiles.iter().any(|p| p == &net.ssid);
        }
        let aps = parse_nmcli_wifi_aps(&list_raw);

        WifiState {
            radio_enabled,
            active_ssid,
            active_device,
            ip4_address,
            gateway,
            saved_profiles,
            networks,
            aps,
        }
    }

    async fn fetch_bluetooth(&self) -> BluetoothState {
        if !self.avail.bluetoothctl {
            return BluetoothState::default();
        }

        let (show_res, all_res, conn_res) = tokio::join!(
            run_tool("bluetoothctl", &["show"], 3),
            run_tool("bluetoothctl", &["devices"], 3),
            run_tool("bluetoothctl", &["devices", "Connected"], 3),
        );

        let (controller_name, powered) = show_res
            .map(|s| parse_bluetoothctl_show(&s))
            .unwrap_or_else(|_| ("Bluetooth".into(), false));
        let all_str = all_res.unwrap_or_default();
        let conn_str = conn_res.unwrap_or_default();
        let devices = parse_bluetoothctl_devices(&all_str, &conn_str);

        BluetoothState {
            controller_name,
            powered,
            devices,
        }
    }

    async fn fetch_rfkill(&self) -> Vec<RfkillDevice> {
        if !self.avail.rfkill {
            return Vec::new();
        }
        run_tool("rfkill", &["list"], 2)
            .await
            .map(|s| parse_rfkill_list(&s))
            .unwrap_or_default()
    }

    async fn fetch_tuned(&self) -> TunedState {
        if !self.avail.tuned_adm {
            return TunedState::default();
        }
        let (active_res, list_res) = tokio::join!(
            run_tool("tuned-adm", &["active"], 2),
            run_tool("tuned-adm", &["list"], 2),
        );
        let active_str = active_res.unwrap_or_default();
        let list_str = list_res.unwrap_or_default();
        parse_tuned_list(&list_str, &active_str)
    }

    async fn fetch_services(&self) -> Vec<ServiceStatus> {
        if !self.avail.systemctl {
            return Vec::new();
        }
        let (u0, u1, u2, u3, u4, u5) = tokio::join!(
            check_unit("asusd", false),
            check_unit("supergfxd", false),
            check_unit("tuned", false),
            check_unit("NetworkManager", false),
            check_unit("bluetooth", false),
            check_unit("pipewire", true),
        );
        vec![u0, u1, u2, u3, u4, u5]
    }

    async fn fetch_upower_battery(&self) -> Option<UpowerBatteryInfo> {
        if !self.avail.upower {
            return None;
        }
        let devices = run_tool("upower", &["-e"], 2).await.ok()?;
        let bat_path = devices.lines().find(|l| l.contains("BAT"))?.trim();
        let info_out = run_tool("upower", &["-i", bat_path], 2).await.ok()?;
        parse_upower_info(&info_out)
    }

    // -------------------------------------------------------------------------
    // Mutating Actions
    // -------------------------------------------------------------------------

    async fn adjust_audio_volume(&self, target: &str, delta: i8, max_limit: &str) {
        if !self.avail.wpctl {
            self.toast("wpctl not found", true);
            return;
        }
        let arg = if delta >= 0 {
            format!("{}%+", delta)
        } else {
            format!("{}%-", delta.unsigned_abs())
        };
        match run_tool("wpctl", &["set-volume", "-l", max_limit, target, &arg], 2).await {
            Ok(_) => {
                let audio = self.fetch_audio().await;
                let _ = self.update_tx.send(ToolUpdate::AudioUpdated(audio));
            }
            Err(e) => self.toast(format!("Audio error: {}", e), true),
        }
    }

    async fn set_audio_volume(&self, target: &str, volume: u8, max_pct: u8, max_limit: &str) {
        if !self.avail.wpctl {
            self.toast("wpctl not found", true);
            return;
        }
        let arg = format!("{}%", volume.min(max_pct));
        match run_tool("wpctl", &["set-volume", "-l", max_limit, target, &arg], 2).await {
            Ok(_) => {
                let audio = self.fetch_audio().await;
                let _ = self.update_tx.send(ToolUpdate::AudioUpdated(audio));
            }
            Err(e) => self.toast(format!("Audio error: {}", e), true),
        }
    }

    async fn toggle_audio_mute(&self, target: &str, label: &str) {
        if !self.avail.wpctl {
            self.toast("wpctl not found", true);
            return;
        }
        match run_tool("wpctl", &["set-mute", target, "toggle"], 2).await {
            Ok(_) => {
                let audio = self.fetch_audio().await;
                let muted = if target.contains("SINK") {
                    audio.sink_muted
                } else {
                    audio.source_muted
                };
                let _ = self.update_tx.send(ToolUpdate::AudioUpdated(audio));
                self.toast(
                    format!("{} {}", label, if muted { "muted" } else { "unmuted" }),
                    false,
                );
            }
            Err(e) => self.toast(format!("Mute toggle failed: {}", e), true),
        }
    }

    async fn set_default_audio_device(&self, id: u32, is_source: bool) {
        if !self.avail.wpctl {
            return;
        }
        let id_str = id.to_string();
        match run_tool("wpctl", &["set-default", &id_str], 2).await {
            Ok(_) => {
                let audio = self.fetch_audio().await;
                let dev_name = if is_source {
                    audio.source_name.clone()
                } else {
                    audio.sink_name.clone()
                };
                let _ = self.update_tx.send(ToolUpdate::AudioUpdated(audio));
                self.toast(
                    format!(
                        "Default audio {}: {}",
                        if is_source { "input" } else { "output" },
                        dev_name
                    ),
                    false,
                );
            }
            Err(e) => self.toast(format!("Switch audio device failed: {}", e), true),
        }
    }

    async fn adjust_stream_volume(&self, id: u32, delta: i8) {
        if !self.avail.pactl {
            return;
        }
        let id_str = id.to_string();
        let arg = if delta >= 0 {
            format!("+{}%", delta)
        } else {
            format!("{}%", delta)
        };
        if let Err(e) = run_tool("pactl", &["set-sink-input-volume", &id_str, &arg], 2).await {
            self.toast(format!("Stream volume failed: {}", e), true);
            return;
        }
        let audio = self.fetch_audio().await;
        let _ = self.update_tx.send(ToolUpdate::AudioUpdated(audio));
    }

    async fn set_stream_volume(&self, id: u32, volume: u8) {
        if !self.avail.pactl {
            return;
        }
        let id_str = id.to_string();
        let arg = format!("{}%", volume.min(150));
        if let Err(e) = run_tool("pactl", &["set-sink-input-volume", &id_str, &arg], 2).await {
            self.toast(format!("Stream volume failed: {}", e), true);
            return;
        }
        let audio = self.fetch_audio().await;
        let _ = self.update_tx.send(ToolUpdate::AudioUpdated(audio));
    }

    async fn toggle_stream_mute(&self, id: u32) {
        if !self.avail.pactl {
            return;
        }
        let id_str = id.to_string();
        match run_tool("pactl", &["set-sink-input-mute", &id_str, "toggle"], 2).await {
            Ok(_) => {
                let audio = self.fetch_audio().await;
                let _ = self.update_tx.send(ToolUpdate::AudioUpdated(audio));
            }
            Err(e) => self.toast(format!("Stream mute failed: {}", e), true),
        }
    }

    async fn toggle_wifi_radio(&self, enable: bool) {
        if !self.avail.nmcli {
            return;
        }
        let state_str = if enable { "on" } else { "off" };
        match run_tool("nmcli", &["radio", "wifi", state_str], 4).await {
            Ok(_) => {
                let wifi = self.fetch_wifi().await;
                let _ = self.update_tx.send(ToolUpdate::WifiUpdated(wifi));
                self.toast(format!("Wi-Fi turned {}", state_str), false);
            }
            Err(e) => self.toast(format!("Wi-Fi toggle failed: {}", e), true),
        }
    }

    async fn rescan_wifi(&self) {
        if !self.avail.nmcli {
            return;
        }
        self.toast("Scanning Wi-Fi networks...", false);
        match run_tool("nmcli", &["dev", "wifi", "rescan"], 8).await {
            Ok(_) => {
                let wifi = self.fetch_wifi().await;
                let count = wifi.networks.len();
                let _ = self.update_tx.send(ToolUpdate::WifiUpdated(wifi));
                self.toast(format!("Wi-Fi scan complete ({} networks)", count), false);
            }
            Err(e) => self.toast(format!("Wi-Fi scan error: {}", e), true),
        }
    }

    async fn connect_wifi(&self, ssid: &str) {
        if !self.avail.nmcli {
            return;
        }
        self.toast(format!("Connecting to {}...", ssid), false);
        match run_tool("nmcli", &["dev", "wifi", "connect", ssid], 10).await {
            Ok(_) => {
                let wifi = self.fetch_wifi().await;
                let _ = self.update_tx.send(ToolUpdate::WifiUpdated(wifi));
                self.toast(format!("Connected to {}", ssid), false);
            }
            Err(e) => self.toast(format!("Wi-Fi connect failed: {}", e), true),
        }
    }

    async fn connect_wifi_with_password(&self, ssid: &str, password: &str) {
        if !self.avail.nmcli {
            return;
        }
        self.toast(format!("Connecting to {}...", ssid), false);
        match run_tool(
            "nmcli",
            &["dev", "wifi", "connect", ssid, "password", password],
            12,
        )
        .await
        {
            Ok(_) => {
                let wifi = self.fetch_wifi().await;
                let _ = self.update_tx.send(ToolUpdate::WifiUpdated(wifi));
                self.toast(format!("Connected to {}", ssid), false);
            }
            Err(e) => self.toast(format!("Wi-Fi auth failed ({}): {}", ssid, e), true),
        }
    }

    async fn disconnect_wifi(&self, ssid: &str) {
        if !self.avail.nmcli {
            return;
        }
        let res = if !ssid.is_empty() {
            run_tool("nmcli", &["con", "down", "id", ssid], 6).await
        } else {
            Err("No active Wi-Fi connection".into())
        };
        match res {
            Ok(_) => {
                let wifi = self.fetch_wifi().await;
                let _ = self.update_tx.send(ToolUpdate::WifiUpdated(wifi));
                self.toast(format!("Disconnected {}", ssid), false);
            }
            Err(e) => {
                let cur = self.fetch_wifi().await;
                if let Some(ref dev) = cur.active_device {
                    if run_tool("nmcli", &["dev", "disconnect", dev], 6)
                        .await
                        .is_ok()
                    {
                        let wifi = self.fetch_wifi().await;
                        let _ = self.update_tx.send(ToolUpdate::WifiUpdated(wifi));
                        self.toast(format!("Disconnected {}", dev), false);
                        return;
                    }
                }
                self.toast(format!("Disconnect failed: {}", e), true);
            }
        }
    }

    async fn forget_wifi(&self, ssid: &str) {
        if !self.avail.nmcli {
            return;
        }
        match run_tool("nmcli", &["con", "delete", "id", ssid], 6).await {
            Ok(_) => {
                let wifi = self.fetch_wifi().await;
                let _ = self.update_tx.send(ToolUpdate::WifiUpdated(wifi));
                self.toast(format!("Forgot saved Wi-Fi profile: {}", ssid), false);
            }
            Err(e) => self.toast(format!("Forget failed: {}", e), true),
        }
    }

    async fn toggle_bt_power(&self, enable: bool) {
        if !self.avail.bluetoothctl {
            return;
        }
        let arg = if enable { "on" } else { "off" };
        match run_tool("bluetoothctl", &["power", arg], 4).await {
            Ok(_) => {
                let bt = self.fetch_bluetooth().await;
                let _ = self.update_tx.send(ToolUpdate::BluetoothUpdated(bt));
                self.toast(format!("Bluetooth powered {}", arg), false);
            }
            Err(e) => self.toast(format!("Bluetooth error: {}", e), true),
        }
    }

    async fn toggle_bt_connect(&self, mac: &str, connect: bool) {
        if !self.avail.bluetoothctl {
            return;
        }
        let verb = if connect { "connect" } else { "disconnect" };
        self.toast(format!("Bluetooth {}ing {}...", verb, mac), false);
        match run_tool("bluetoothctl", &[verb, mac], 8).await {
            Ok(_) => {
                let bt = self.fetch_bluetooth().await;
                let _ = self.update_tx.send(ToolUpdate::BluetoothUpdated(bt));
                self.toast(format!("Bluetooth {}ed {}", verb, mac), false);
            }
            Err(e) => self.toast(format!("BT {} failed: {}", verb, e), true),
        }
    }

    async fn set_gpu_mode(&self, mode: &str) {
        if !self.avail.supergfxctl {
            return;
        }
        match run_tool("supergfxctl", &["-m", mode], 4).await {
            Ok(out) => {
                let gpu = self.fetch_gpu().await;
                let _ = self.update_tx.send(ToolUpdate::GpuUpdated(gpu));
                let msg = out.trim();
                self.toast(
                    if msg.is_empty() {
                        format!("GPU mode set to {}", mode)
                    } else {
                        msg.to_string()
                    },
                    false,
                );
            }
            Err(e) => self.toast(format!("GPU mode switch failed: {}", e), true),
        }
    }

    async fn set_tuned_profile(&self, profile: &str) {
        if !self.avail.tuned_adm {
            return;
        }
        match run_tool("tuned-adm", &["profile", profile], 4).await {
            Ok(_) => {
                let tuned = self.fetch_tuned().await;
                let _ = self.update_tx.send(ToolUpdate::TunedUpdated(tuned));
                self.toast(format!("Tuned profile: {}", profile), false);
            }
            Err(e) => self.toast(format!("tuned-adm failed: {}", e), true),
        }
    }

    fn toast(&self, message: impl Into<String>, is_error: bool) {
        let _ = self.update_tx.send(ToolUpdate::Toast {
            message: message.into(),
            is_error,
        });
    }
}

fn read_sysfs_dgpu() -> DgpuTelemetry {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return DgpuTelemetry::default();
    };
    for entry in entries.flatten() {
        let fname = entry.file_name().to_string_lossy().into_owned();
        if !fname.starts_with("card") || fname.contains('-') {
            continue;
        }
        let dev = entry.path().join("device");
        let is_boot = std::fs::read_to_string(dev.join("boot_vga"))
            .ok()
            .is_some_and(|s| s.trim() == "1");
        if is_boot {
            continue;
        }
        let busy = std::fs::read_to_string(dev.join("gpu_busy_percent"))
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok());
        let vram_used = std::fs::read_to_string(dev.join("mem_info_vram_used"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|b| b / (1024 * 1024))
            .unwrap_or(0);
        let vram_total = std::fs::read_to_string(dev.join("mem_info_vram_total"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|b| b / (1024 * 1024))
            .unwrap_or(0);
        if busy.is_some() || vram_total > 0 {
            return DgpuTelemetry {
                present: true,
                name: format!("dGPU ({})", fname),
                temp_c: None,
                util_pct: busy,
                power_w: None,
                vram_used_mb: vram_used,
                vram_total_mb: vram_total,
                wake_culprits: Vec::new(),
            };
        }
    }
    DgpuTelemetry::default()
}
