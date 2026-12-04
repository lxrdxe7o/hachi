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
pub struct GpuState {
    pub current_mode: String,
    pub supported_modes: Vec<String>,
    pub vendor: String,
    pub power_status: String,
    pub pending_action: String,
    pub pending_mode: String,
    pub has_dgpu: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSink {
    pub id: u32,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioState {
    pub sink_volume: u8,
    pub sink_muted: bool,
    pub sink_name: String,
    pub source_volume: u8,
    pub source_muted: bool,
    pub sinks: Vec<AudioSink>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetwork {
    pub in_use: bool,
    pub ssid: String,
    pub signal: u8,
    pub security: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiState {
    pub radio_enabled: bool,
    pub active_ssid: Option<String>,
    pub active_device: Option<String>,
    pub networks: Vec<WifiNetwork>,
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
    AudioSinkToggleMute,
    AudioSourceVolumeDelta(i8),
    AudioSourceToggleMute,
    AudioSetDefaultSink(u32),
    WifiToggleRadio(bool),
    WifiRescan,
    WifiConnect(String),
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

/// Parse PipeWire sinks from `wpctl status` output.
pub(crate) fn parse_wpctl_sinks(output: &str) -> Vec<AudioSink> {
    let mut sinks = Vec::new();
    let mut in_audio = false;
    let mut in_sinks = false;

    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed == "Audio" {
            in_audio = true;
            in_sinks = false;
            continue;
        }
        if trimmed == "Video" || trimmed == "Settings" {
            in_audio = false;
            in_sinks = false;
            continue;
        }
        if !in_audio {
            continue;
        }

        if trimmed.contains("Sinks:") {
            in_sinks = true;
            continue;
        }
        if in_sinks
            && (trimmed.contains("Sources:")
                || trimmed.contains("Filters:")
                || trimmed.contains("Streams:")
                || trimmed.contains("Devices:"))
        {
            break;
        }
        if !in_sinks {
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
            sinks.push(AudioSink {
                id,
                name,
                is_default,
            });
        }
    }

    sinks
}

/// Parse `nmcli -t -f NAME,TYPE,DEVICE,STATE con show --active` for active Wi-Fi connection.
pub(crate) fn parse_nmcli_active(output: &str) -> (Option<String>, Option<String>) {
    for line in output.lines() {
        let parts: Vec<&str> = line.split(':').collect();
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

/// Parse `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY dev wifi list`.
pub(crate) fn parse_nmcli_wifi_list(output: &str) -> Vec<WifiNetwork> {
    let mut list: Vec<WifiNetwork> = Vec::new();
    for line in output.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() < 4 {
            continue;
        }
        let in_use = parts[0].trim() == "*";
        let ssid = parts[1].trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        let signal = parts[2].trim().parse::<u8>().unwrap_or(0).min(100);
        let security = parts[3..].join(":").trim().to_string();

        if let Some(existing) = list.iter_mut().find(|n| n.ssid == ssid) {
            existing.in_use |= in_use;
            if signal > existing.signal {
                existing.signal = signal;
            }
            if existing.security.is_empty() && !security.is_empty() {
                existing.security = security;
            }
        } else {
            list.push(WifiNetwork {
                in_use,
                ssid,
                signal,
                security,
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
                        ToolIntent::AudioSinkToggleMute => self.toggle_audio_mute("@DEFAULT_AUDIO_SINK@", "Speaker").await,
                        ToolIntent::AudioSourceVolumeDelta(delta) => self.adjust_audio_volume("@DEFAULT_AUDIO_SOURCE@", delta, "1.0").await,
                        ToolIntent::AudioSourceToggleMute => self.toggle_audio_mute("@DEFAULT_AUDIO_SOURCE@", "Mic").await,
                        ToolIntent::AudioSetDefaultSink(id) => self.set_default_sink(id).await,
                        ToolIntent::WifiToggleRadio(enable) => self.toggle_wifi_radio(enable).await,
                        ToolIntent::WifiRescan => self.rescan_wifi().await,
                        ToolIntent::WifiConnect(ssid) => self.connect_wifi(&ssid).await,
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
        if !self.avail.supergfxctl {
            return GpuState {
                current_mode: "Unavailable".into(),
                power_status: "supergfxctl not installed".into(),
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
            Err(_) => ("iGPU Only (No discrete GPU)".into(), false),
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
        }
    }

    async fn fetch_audio(&self) -> AudioState {
        if !self.avail.wpctl {
            return AudioState {
                sink_name: "wpctl unavailable".into(),
                ..Default::default()
            };
        }

        let (sink_res, src_res, status_res) = tokio::join!(
            run_tool("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"], 2),
            run_tool("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"], 2),
            run_tool("wpctl", &["status"], 2),
        );

        let (sink_volume, sink_muted) = sink_res
            .ok()
            .and_then(|s| parse_wpctl_volume(&s))
            .unwrap_or((0, false));
        let (source_volume, source_muted) = src_res
            .ok()
            .and_then(|s| parse_wpctl_volume(&s))
            .unwrap_or((0, true));
        let sinks = status_res
            .ok()
            .map(|s| parse_wpctl_sinks(&s))
            .unwrap_or_default();

        let sink_name = sinks
            .iter()
            .find(|s| s.is_default)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Default Sink".into());

        AudioState {
            sink_volume,
            sink_muted,
            sink_name,
            source_volume,
            source_muted,
            sinks,
        }
    }

    async fn fetch_wifi(&self) -> WifiState {
        if !self.avail.nmcli {
            return WifiState::default();
        }

        let (radio_res, active_res, list_res) = tokio::join!(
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
                    "IN-USE,SSID,SIGNAL,SECURITY",
                    "dev",
                    "wifi",
                    "list"
                ],
                4
            ),
        );

        let radio_enabled = radio_res
            .map(|s| s.trim().eq_ignore_ascii_case("enabled"))
            .unwrap_or(false);
        let (active_ssid, active_device) = active_res
            .map(|s| parse_nmcli_active(&s))
            .unwrap_or((None, None));
        let networks = list_res
            .map(|s| parse_nmcli_wifi_list(&s))
            .unwrap_or_default();

        WifiState {
            radio_enabled,
            active_ssid,
            active_device,
            networks,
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

    async fn set_default_sink(&self, id: u32) {
        if !self.avail.wpctl {
            return;
        }
        let id_str = id.to_string();
        match run_tool("wpctl", &["set-default", &id_str], 2).await {
            Ok(_) => {
                let audio = self.fetch_audio().await;
                let sink_name = audio.sink_name.clone();
                let _ = self.update_tx.send(ToolUpdate::AudioUpdated(audio));
                self.toast(format!("Default audio output: {}", sink_name), false);
            }
            Err(e) => self.toast(format!("Switch sink failed: {}", e), true),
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
