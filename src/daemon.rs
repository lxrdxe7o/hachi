use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{broadcast, mpsc};
use zbus::{proxy, Connection};

use crate::error::HachiError;

/// Power profile modes for ASUS laptops
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PowerProfile {
    Quiet,
    #[default]
    Balanced,
    Performance,
}

impl PowerProfile {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Quiet => "Quiet",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
        }
    }

    pub fn short_str(&self) -> &'static str {
        match self {
            Self::Quiet => "Quiet",
            Self::Balanced => "Bal",
            Self::Performance => "Perf",
        }
    }

    pub fn from_u8(val: u8) -> Self {
        Self::from_u32(val as u32)
    }

    pub fn from_u32(val: u32) -> Self {
        // asusd 6.x: 0=Balanced, 1=Performance, 2=Quiet, 3=LowPower (older: 3=Quiet)
        match val {
            0 => Self::Balanced,
            1 => Self::Performance,
            2 | 3 => Self::Quiet,
            _ => Self::Balanced,
        }
    }

    pub fn to_u8(self) -> u8 {
        self.to_u32() as u8
    }

    pub fn to_u32(self) -> u32 {
        match self {
            Self::Balanced => 0,
            Self::Performance => 1,
            Self::Quiet => 3,
        }
    }

    pub fn cycle_next(self) -> Self {
        match self {
            Self::Quiet => Self::Balanced,
            Self::Balanced => Self::Performance,
            Self::Performance => Self::Quiet,
        }
    }
}

impl fmt::Display for PowerProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// Fan curve preset modes for quick tuning
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FanPreset {
    Silent,
    Balanced,
    Aggressive,
    Max,
}

impl FanPreset {
    pub fn next(self) -> Self {
        match self {
            Self::Silent => Self::Balanced,
            Self::Balanced => Self::Aggressive,
            Self::Aggressive => Self::Max,
            Self::Max => Self::Silent,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Silent => "Silent",
            Self::Balanced => "Balanced",
            Self::Aggressive => "Aggressive",
            Self::Max => "Max",
        }
    }

    pub fn points(self) -> Vec<FanPoint> {
        match self {
            Self::Silent => vec![
                FanPoint { temp: 30, speed: 0 },
                FanPoint { temp: 40, speed: 0 },
                FanPoint { temp: 50, speed: 5 },
                FanPoint {
                    temp: 60,
                    speed: 12,
                },
                FanPoint {
                    temp: 70,
                    speed: 25,
                },
                FanPoint {
                    temp: 80,
                    speed: 42,
                },
                FanPoint {
                    temp: 90,
                    speed: 60,
                },
                FanPoint {
                    temp: 100,
                    speed: 85,
                },
            ],
            Self::Balanced => FanCurve::default_curve().cpu_curve,
            Self::Aggressive => vec![
                FanPoint {
                    temp: 30,
                    speed: 10,
                },
                FanPoint {
                    temp: 40,
                    speed: 18,
                },
                FanPoint {
                    temp: 50,
                    speed: 28,
                },
                FanPoint {
                    temp: 60,
                    speed: 42,
                },
                FanPoint {
                    temp: 70,
                    speed: 60,
                },
                FanPoint {
                    temp: 80,
                    speed: 78,
                },
                FanPoint {
                    temp: 90,
                    speed: 92,
                },
                FanPoint {
                    temp: 100,
                    speed: 100,
                },
            ],
            Self::Max => vec![
                FanPoint {
                    temp: 30,
                    speed: 25,
                },
                FanPoint {
                    temp: 40,
                    speed: 40,
                },
                FanPoint {
                    temp: 50,
                    speed: 55,
                },
                FanPoint {
                    temp: 60,
                    speed: 70,
                },
                FanPoint {
                    temp: 70,
                    speed: 85,
                },
                FanPoint {
                    temp: 80,
                    speed: 95,
                },
                FanPoint {
                    temp: 90,
                    speed: 100,
                },
                FanPoint {
                    temp: 100,
                    speed: 100,
                },
            ],
        }
    }
}

/// Fan curve point (temperature in °C, fan speed in %)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FanPoint {
    pub temp: u8,
    pub speed: u8,
}

/// Fan curve data
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FanCurve {
    pub cpu_curve: Vec<FanPoint>,
    pub gpu_curve: Vec<FanPoint>,
    pub enabled: bool,
}

impl FanCurve {
    pub fn default_curve() -> Self {
        Self {
            cpu_curve: vec![
                FanPoint { temp: 30, speed: 0 },
                FanPoint { temp: 40, speed: 5 },
                FanPoint {
                    temp: 50,
                    speed: 10,
                },
                FanPoint {
                    temp: 60,
                    speed: 20,
                },
                FanPoint {
                    temp: 70,
                    speed: 35,
                },
                FanPoint {
                    temp: 80,
                    speed: 55,
                },
                FanPoint {
                    temp: 90,
                    speed: 65,
                },
                FanPoint {
                    temp: 100,
                    speed: 100,
                },
            ],
            gpu_curve: vec![
                FanPoint { temp: 30, speed: 0 },
                FanPoint { temp: 40, speed: 5 },
                FanPoint {
                    temp: 50,
                    speed: 10,
                },
                FanPoint {
                    temp: 60,
                    speed: 20,
                },
                FanPoint {
                    temp: 70,
                    speed: 35,
                },
                FanPoint {
                    temp: 80,
                    speed: 55,
                },
                FanPoint {
                    temp: 90,
                    speed: 65,
                },
                FanPoint {
                    temp: 100,
                    speed: 100,
                },
            ],
            enabled: false,
        }
    }
}

/// Active hardware control backend
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HardwareBackend {
    AsusDbus,
    GenericLinux,
    Demo,
    #[default]
    Offline,
}

impl HardwareBackend {
    pub fn badge_label(self) -> &'static str {
        match self {
            Self::AsusDbus => "asusd",
            Self::GenericLinux => "linux",
            Self::Demo => "DEMO",
            Self::Offline => "offline",
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            Self::AsusDbus => "asusd",
            Self::GenericLinux => "linux",
            Self::Demo => "demo",
            Self::Offline => "offline",
        }
    }
}

/// Keyboard / chassis Aura RGB effect mode (`asusd` 6.x `asusctl aura effect`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuraMode {
    #[default]
    Static,
    Breathe,
    RainbowCycle,
    RainbowWave,
    Pulse,
    Stars,
    Rain,
}

impl AuraMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Static => "Static",
            Self::Breathe => "Breathe",
            Self::RainbowCycle => "Rainbow",
            Self::RainbowWave => "Wave",
            Self::Pulse => "Pulse",
            Self::Stars => "Stars",
            Self::Rain => "Rain",
        }
    }

    pub fn cli_name(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Breathe => "breathe",
            Self::RainbowCycle => "rainbow-cycle",
            Self::RainbowWave => "rainbow-wave",
            Self::Pulse => "pulse",
            Self::Stars => "stars",
            Self::Rain => "rain",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Static => Self::Breathe,
            Self::Breathe => Self::RainbowCycle,
            Self::RainbowCycle => Self::RainbowWave,
            Self::RainbowWave => Self::Pulse,
            Self::Pulse => Self::Stars,
            Self::Stars => Self::Rain,
            Self::Rain => Self::Static,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Static => Self::Rain,
            Self::Breathe => Self::Static,
            Self::RainbowCycle => Self::Breathe,
            Self::RainbowWave => Self::RainbowCycle,
            Self::Pulse => Self::RainbowWave,
            Self::Stars => Self::Pulse,
            Self::Rain => Self::Stars,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuraSpeed {
    Low,
    #[default]
    Med,
    High,
}

impl AuraSpeed {
    pub fn as_cli(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Med => "med",
            Self::High => "high",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Low => Self::Med,
            Self::Med => Self::High,
            Self::High => Self::Low,
        }
    }
}

/// Automatic RGB color linkage mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuraLinkMode {
    #[default]
    Manual,
    ThemeSync,
    ThermalAura,
}

impl AuraLinkMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual",
            Self::ThemeSync => "Theme-Sync",
            Self::ThermalAura => "Thermal",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Manual => Self::ThemeSync,
            Self::ThemeSync => Self::ThermalAura,
            Self::ThermalAura => Self::Manual,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuraState {
    pub mode: AuraMode,
    pub color1: (u8, u8, u8),
    pub color2: (u8, u8, u8),
    pub speed: AuraSpeed,
    pub link_mode: AuraLinkMode,
    pub supported: bool,
}

impl Default for AuraState {
    fn default() -> Self {
        Self {
            mode: AuraMode::Static,
            color1: (212, 168, 83),
            color2: (196, 85, 85),
            speed: AuraSpeed::Med,
            link_mode: AuraLinkMode::Manual,
            supported: false,
        }
    }
}

/// ASUS Armoury firmware attributes + Slash LED bar state (`asusctl armoury` / `asusctl slash`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArmouryState {
    pub supported: bool,
    pub ppt_pl1_spl: Option<u32>,
    pub ppt_pl1_range: (u32, u32),
    pub ppt_pl2_sppt: Option<u32>,
    pub ppt_pl2_range: (u32, u32),
    pub panel_overdrive: Option<bool>,
    pub mini_led_mode: Option<bool>,
    pub slash_supported: bool,
    pub slash_enabled: bool,
    pub slash_mode: String,
    pub slash_brightness: u8,
}

/// Current hardware state snapshot
#[derive(Debug, Clone, Default)]
pub struct HardwareState {
    pub power_profile: PowerProfile,
    pub ac_profile: PowerProfile,
    pub battery_profile: PowerProfile,
    pub change_profile_on_ac: bool,
    pub change_profile_on_battery: bool,
    pub linked_epp: bool,
    pub charge_limit: u8,
    pub fan_curve: FanCurve,
    pub fan_curves_supported: bool,
    pub asusd_version: String,
    pub supported_properties: Vec<String>,
    pub profile_choices: Vec<u32>,
    pub display_brightness: Option<u8>,
    pub kbd_brightness: u8,
    pub kbd_max_brightness: u8,
    pub aura: AuraState,
    pub armoury: ArmouryState,
    pub connected: bool,
    pub backend: HardwareBackend,
}

/// Intents sent from UI to Hardware Actor
#[derive(Debug, Clone)]
pub enum HardwareIntent {
    /// Request current state refresh
    RefreshState,
    /// Set power profile
    SetPowerProfile(PowerProfile),
    /// Set AC auto-switch profile
    SetAcProfile(PowerProfile),
    /// Set battery auto-switch profile
    SetBatteryProfile(PowerProfile),
    /// Set battery charge limit (20-100)
    SetChargeLimit(u8),
    /// Trigger a one-shot 100% battery charge via asusd
    TriggerOneShotCharge,
    /// Set custom fan curve
    SetFanCurve(FanCurve),
    /// Enable/disable custom fan curves
    SetFanCurveEnabled(bool),
    /// Reset active fan curves to default via asusctl
    ResetFanCurveDefault,
    /// Set primary display brightness (0-100)
    SetDisplayBrightness(u8),
    /// Set keyboard backlight brightness (0..=kbd_max_brightness)
    SetKbdBrightness(u8),
    /// Apply an Aura RGB effect via `asusctl aura effect`
    SetAuraEffect {
        mode: AuraMode,
        color1: (u8, u8, u8),
        color2: (u8, u8, u8),
        speed: AuraSpeed,
    },
    /// Set an Armoury firmware attribute via `asusctl armoury set`
    SetArmouryAttr { attr: String, value: String },
    /// Configure Slash LED bar via `asusctl slash`
    SetSlash {
        enabled: bool,
        mode: String,
        brightness: u8,
    },
    /// Shutdown the actor
    Shutdown,
}

/// Updates broadcast from Hardware Actor to UI
#[derive(Debug, Clone)]
pub enum HardwareUpdate {
    /// Full state refresh
    StateRefresh(HardwareState),
    /// Power profile changed
    PowerProfileChanged(PowerProfile),
    /// AC profile changed
    AcProfileChanged(PowerProfile),
    /// Battery profile changed
    BatteryProfileChanged(PowerProfile),
    /// Charge limit changed
    ChargeLimitChanged(u8),
    /// Fan curve changed
    FanCurveChanged(FanCurve),
    /// Display brightness changed
    DisplayBrightnessChanged(u8),
    /// Keyboard brightness changed
    KbdBrightnessChanged(u8),
    /// Connection status changed
    ConnectionStatus(bool),
    /// Informational status message
    Info(String),
    /// Error occurred
    Error(Arc<HachiError>),
}

// =============================================================================
// D-Bus Proxy Definitions for asusd & UPower
// =============================================================================

#[proxy(
    interface = "xyz.ljones.Platform",
    default_service = "xyz.ljones.Asusd",
    default_path = "/xyz/ljones"
)]
trait AsusPlatform {
    #[zbus(property)]
    fn platform_profile(&self) -> zbus::Result<u32>;

    #[zbus(property)]
    fn set_platform_profile(&self, profile: u32) -> zbus::Result<()>;

    #[zbus(property)]
    fn platform_profile_choices(&self) -> zbus::Result<Vec<u32>>;

    #[zbus(property)]
    fn platform_profile_on_ac(&self) -> zbus::Result<u32>;

    #[zbus(property)]
    fn set_platform_profile_on_ac(&self, profile: u32) -> zbus::Result<()>;

    #[zbus(property)]
    fn platform_profile_on_battery(&self) -> zbus::Result<u32>;

    #[zbus(property)]
    fn set_platform_profile_on_battery(&self, profile: u32) -> zbus::Result<()>;

    #[zbus(property)]
    fn change_platform_profile_on_ac(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn change_platform_profile_on_battery(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn platform_profile_linked_epp(&self) -> zbus::Result<bool>;

    #[zbus(property)]
    fn charge_control_end_threshold(&self) -> zbus::Result<u8>;

    #[zbus(property)]
    fn set_charge_control_end_threshold(&self, limit: u8) -> zbus::Result<()>;

    #[zbus(property)]
    fn version(&self) -> zbus::Result<String>;

    fn next_platform_profile(&self) -> zbus::Result<()>;

    fn one_shot_full_charge(&self) -> zbus::Result<()>;

    fn supported_properties(&self) -> zbus::Result<Vec<String>>;
}

#[proxy(
    interface = "xyz.ljones.Backlight",
    default_service = "xyz.ljones.Asusd",
    default_path = "/xyz/ljones"
)]
trait AsusBacklight {
    #[zbus(property)]
    fn primary_brightness(&self) -> zbus::Result<i32>;

    #[zbus(property)]
    fn set_primary_brightness(&self, brightness: i32) -> zbus::Result<()>;
}

#[proxy(
    interface = "org.freedesktop.UPower.KbdBacklight",
    default_service = "org.freedesktop.UPower",
    default_path = "/org/freedesktop/UPower/KbdBacklight"
)]
trait UPowerKbdBacklight {
    fn get_brightness(&self) -> zbus::Result<i32>;
    fn get_max_brightness(&self) -> zbus::Result<i32>;
    fn set_brightness(&self, value: i32) -> zbus::Result<()>;
}

// =============================================================================
// Fan Curve CLI Formatting & Parsing Helpers (Pure & Testable)
// =============================================================================

/// Format a slice of `FanPoint` values into `asusctl fan-curve --data` format (`30c:0%,40c:5%,...`).
pub(crate) fn format_fan_curve_data(points: &[FanPoint]) -> String {
    points
        .iter()
        .map(|p| format!("{}c:{}%", p.temp, p.speed))
        .collect::<Vec<_>>()
        .join(",")
}

/// Parse `asusctl fan-curve --mod-profile <Profile>` output into `(enabled, cpu_points, gpu_points)`.
pub(crate) fn parse_asusctl_fan_curve(
    output: &str,
) -> Option<(bool, Vec<FanPoint>, Vec<FanPoint>)> {
    if output.contains("UnknownInterface") || output.contains("Error:") {
        return None;
    }

    let mut enabled = false;
    let mut cpu_points = Vec::new();
    let mut gpu_points = Vec::new();
    let mut current_target = "cpu";

    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("enabled: true") || lower.contains("enabled:true") {
            enabled = true;
        }
        if lower.contains("fan: gpu") || lower.starts_with("gpu") {
            current_target = "gpu";
        } else if lower.contains("fan: cpu") || lower.starts_with("cpu") {
            current_target = "cpu";
        }

        let parsed = extract_fan_points_from_text(line);
        if !parsed.is_empty() {
            if current_target == "gpu" {
                gpu_points = parsed;
            } else {
                cpu_points = parsed;
            }
        }
    }

    if cpu_points.is_empty() && gpu_points.is_empty() {
        return None;
    }
    if gpu_points.is_empty() {
        gpu_points = cpu_points.clone();
    }
    if cpu_points.is_empty() {
        cpu_points = gpu_points.clone();
    }

    Some((enabled, cpu_points, gpu_points))
}

fn extract_fan_points_from_text(line: &str) -> Vec<FanPoint> {
    let mut points = Vec::new();
    for token in line.split([',', ' ', '(', ')']) {
        let tok = token.trim();
        let Some((temp_part, speed_part)) = tok.split_once(':') else {
            continue;
        };
        let temp_str = temp_part.trim_end_matches(['c', 'C', '°']);
        let Ok(temp) = temp_str.parse::<u8>() else {
            continue;
        };
        let speed = if let Some(pct_str) = speed_part.strip_suffix('%') {
            pct_str.parse::<u8>().ok()
        } else {
            speed_part
                .parse::<u16>()
                .ok()
                .map(|raw| ((raw as f32 / 255.0) * 100.0).round().clamp(0.0, 100.0) as u8)
        };
        if let Some(speed) = speed {
            points.push(FanPoint {
                temp,
                speed: speed.min(100),
            });
        }
    }
    points
}

/// Format an `(R, G, B)` tuple as lowercase 6-char hex for `asusctl aura effect`.
pub fn format_rgb_hex(rgb: (u8, u8, u8)) -> String {
    format!("{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
}

/// Map CPU temperature (°C) smoothly from cool cyan -> emerald -> amber -> crimson.
pub fn thermal_rgb_for_temp(temp_c: f32) -> (u8, u8, u8) {
    let lerp = |a: (u8, u8, u8), b: (u8, u8, u8), t: f32| -> (u8, u8, u8) {
        let t = t.clamp(0.0, 1.0);
        (
            (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t).round() as u8,
            (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t).round() as u8,
            (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t).round() as u8,
        )
    };
    let cyan = (70, 195, 235);
    let green = (95, 215, 130);
    let amber = (235, 175, 65);
    let crimson = (235, 65, 70);
    if temp_c <= 45.0 {
        cyan
    } else if temp_c <= 62.0 {
        lerp(cyan, green, (temp_c - 45.0) / 17.0)
    } else if temp_c <= 76.0 {
        lerp(green, amber, (temp_c - 62.0) / 14.0)
    } else if temp_c < 88.0 {
        lerp(amber, crimson, (temp_c - 76.0) / 12.0)
    } else {
        crimson
    }
}

/// Build the CLI arguments passed to `asusctl` for applying an Aura effect.
pub(crate) fn aura_cli_args(
    mode: AuraMode,
    color1: (u8, u8, u8),
    color2: (u8, u8, u8),
    speed: AuraSpeed,
) -> Vec<String> {
    let hex1 = format_rgb_hex(color1);
    let hex2 = format_rgb_hex(color2);
    let mut args = vec!["aura".into(), "effect".into(), mode.cli_name().into()];
    match mode {
        AuraMode::Static | AuraMode::Pulse => {
            args.extend(["-c".into(), hex1]);
        }
        AuraMode::Breathe | AuraMode::Stars => {
            args.extend([
                "--colour".into(),
                hex1,
                "--colour2".into(),
                hex2,
                "--speed".into(),
                speed.as_cli().into(),
            ]);
        }
        AuraMode::RainbowCycle | AuraMode::RainbowWave | AuraMode::Rain => {
            args.extend(["--speed".into(), speed.as_cli().into()]);
        }
    }
    args
}

/// Parse `asusctl armoury list` output into an `ArmouryState`.
pub(crate) fn parse_asusctl_armoury_list(output: &str) -> ArmouryState {
    let mut st = ArmouryState {
        ppt_pl1_range: (15, 80),
        ppt_pl2_range: (25, 115),
        slash_mode: "Flux".into(),
        slash_brightness: 128,
        ..Default::default()
    };
    let mut cur_attr: Option<String> = None;

    for raw_line in output.lines() {
        let indent = raw_line.len() - raw_line.trim_start().len();
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();

        if indent == 0 {
            let header = lower.trim_end_matches(':');
            for key in [
                "ppt_pl1_spl",
                "ppt_pl2_sppt",
                "panel_overdrive",
                "mini_led_mode",
            ] {
                if header.starts_with(key) {
                    cur_attr = Some(key.to_string());
                    st.supported = true;
                    break;
                }
            }
            if let Some((_, rhs)) = trimmed.split_once(':') {
                apply_armoury_kv(&mut st, cur_attr.as_deref(), "current", rhs);
            }
            continue;
        }

        if let Some((k, v)) = trimmed.split_once(':') {
            apply_armoury_kv(
                &mut st,
                cur_attr.as_deref(),
                &k.trim().to_ascii_lowercase(),
                v,
            );
        }
    }

    st
}

fn parse_first_u32(s: &str) -> Option<u32> {
    let digits: String = s
        .trim()
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse::<u32>().ok()
}

fn parse_boolish(s: &str) -> Option<bool> {
    let low = s.trim().to_ascii_lowercase();
    if low == "1" || low == "true" || low == "on" || low == "enabled" {
        Some(true)
    } else if low == "0" || low == "false" || low == "off" || low == "disabled" {
        Some(false)
    } else {
        None
    }
}

fn apply_armoury_kv(st: &mut ArmouryState, attr: Option<&str>, key: &str, val: &str) {
    let Some(attr) = attr else {
        return;
    };
    let v = val.trim();
    match attr {
        "ppt_pl1_spl" => {
            if key.contains("current") || key == attr {
                if let Some(n) = parse_first_u32(v) {
                    st.ppt_pl1_spl = Some(n);
                }
            } else if key.contains("min") {
                if let Some(n) = parse_first_u32(v) {
                    st.ppt_pl1_range.0 = n;
                }
            } else if key.contains("max") {
                if let Some(n) = parse_first_u32(v) {
                    st.ppt_pl1_range.1 = n.max(st.ppt_pl1_range.0 + 5);
                }
            } else if key.contains("possible") {
                if let Some((a, b)) = v.split_once("..=").or_else(|| v.split_once("..")) {
                    if let (Some(lo), Some(hi)) = (parse_first_u32(a), parse_first_u32(b)) {
                        st.ppt_pl1_range = (lo, hi.max(lo + 5));
                    }
                }
            }
        }
        "ppt_pl2_sppt" => {
            if key.contains("current") || key == attr {
                if let Some(n) = parse_first_u32(v) {
                    st.ppt_pl2_sppt = Some(n);
                }
            } else if key.contains("min") {
                if let Some(n) = parse_first_u32(v) {
                    st.ppt_pl2_range.0 = n;
                }
            } else if key.contains("max") {
                if let Some(n) = parse_first_u32(v) {
                    st.ppt_pl2_range.1 = n.max(st.ppt_pl2_range.0 + 5);
                }
            } else if key.contains("possible") {
                if let Some((a, b)) = v.split_once("..=").or_else(|| v.split_once("..")) {
                    if let (Some(lo), Some(hi)) = (parse_first_u32(a), parse_first_u32(b)) {
                        st.ppt_pl2_range = (lo, hi.max(lo + 5));
                    }
                }
            }
        }
        "panel_overdrive" => {
            if (key.contains("current") || key == attr) && parse_boolish(v).is_some() {
                st.panel_overdrive = parse_boolish(v);
            }
        }
        "mini_led_mode" => {
            if (key.contains("current") || key == attr) && parse_boolish(v).is_some() {
                st.mini_led_mode = parse_boolish(v);
            }
        }
        _ => {}
    }
}

async fn run_cli(cmd: &str, args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let fut = tokio::process::Command::new(cmd).args(args).output();
    match tokio::time::timeout(Duration::from_secs(timeout_secs), fut).await {
        Ok(Ok(out)) => {
            let stdout = String::from_utf8_lossy(&out.stdout).to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
            if out.status.success() {
                Ok(stdout)
            } else {
                let msg = if stderr.trim().is_empty() {
                    stdout
                } else {
                    stderr
                };
                Err(msg.trim().to_string())
            }
        }
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(format!("{} timed out", cmd)),
    }
}

/// Parse `powerprofilesctl get` output into a `PowerProfile`.
pub(crate) fn parse_powerprofilesctl_get(output: &str) -> Option<PowerProfile> {
    match output.trim().to_ascii_lowercase().as_str() {
        "power-saver" | "quiet" => Some(PowerProfile::Quiet),
        "balanced" => Some(PowerProfile::Balanced),
        "performance" => Some(PowerProfile::Performance),
        _ => None,
    }
}

fn power_profile_ppd_arg(profile: PowerProfile) -> &'static str {
    match profile {
        PowerProfile::Quiet => "power-saver",
        PowerProfile::Balanced => "balanced",
        PowerProfile::Performance => "performance",
    }
}

async fn probe_generic_power_profile() -> Option<PowerProfile> {
    let out = run_cli("powerprofilesctl", &["get"], 1).await.ok()?;
    parse_powerprofilesctl_get(&out)
}

async fn set_generic_power_profile(profile: PowerProfile) -> Result<(), String> {
    let arg = power_profile_ppd_arg(profile);
    run_cli("powerprofilesctl", &["set", arg], 2)
        .await
        .map(|_| ())
}

fn read_sysfs_charge_limit() -> Option<u8> {
    let entries = std::fs::read_dir("/sys/class/power_supply").ok()?;
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let kind = std::fs::read_to_string(path.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(path.join("charge_control_end_threshold")) {
            if let Ok(val) = raw.trim().parse::<u8>() {
                return Some(val.clamp(20, 100));
            }
        }
    }
    None
}

fn write_sysfs_charge_limit(limit: u8) -> Result<(), String> {
    let clamped = limit.clamp(20, 100);
    let entries = std::fs::read_dir("/sys/class/power_supply")
        .map_err(|e| format!("Failed to inspect /sys/class/power_supply: {}", e))?;
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let kind = std::fs::read_to_string(path.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" {
            continue;
        }
        let threshold_path = path.join("charge_control_end_threshold");
        if threshold_path.exists() {
            return std::fs::write(&threshold_path, format!("{}\n", clamped)).map_err(|e| {
                format!(
                    "Failed writing {} (try sudo or udev rule): {}",
                    threshold_path.display(),
                    e
                )
            });
        }
    }
    Err("No battery charge_control_end_threshold found in sysfs".into())
}

fn read_sysfs_backlight_pct() -> Option<u8> {
    let entries = std::fs::read_dir("/sys/class/backlight").ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        let cur = std::fs::read_to_string(dir.join("brightness"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())?;
        let max = std::fs::read_to_string(dir.join("max_brightness"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())?;
        if max > 0.0 {
            return Some(((cur / max) * 100.0).round().clamp(0.0, 100.0) as u8);
        }
    }
    None
}

fn read_sysfs_kbd_backlight() -> Option<(u8, u8)> {
    let entries = std::fs::read_dir("/sys/class/leds").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains("kbd_backlight") {
            let dir = entry.path();
            let cur = std::fs::read_to_string(dir.join("brightness"))
                .ok()
                .and_then(|s| s.trim().parse::<u8>().ok())?;
            let max = std::fs::read_to_string(dir.join("max_brightness"))
                .ok()
                .and_then(|s| s.trim().parse::<u8>().ok())
                .unwrap_or(3)
                .max(1);
            return Some((cur.min(max), max));
        }
    }
    None
}

async fn collect_hardware_state(conn: Option<&Connection>) -> (HardwareState, Vec<u32>, bool) {
    let mut state = HardwareState {
        connected: false,
        backend: HardwareBackend::Offline,
        charge_limit: 80,
        kbd_max_brightness: 3,
        fan_curve: FanCurve::default_curve(),
        ..Default::default()
    };
    let mut profile_choices = Vec::new();
    let mut asusd_ok = false;

    if let Some(conn) = conn {
        if let Ok(proxy) = AsusPlatformProxy::new(conn).await {
            if let Ok(profile) = proxy.platform_profile().await {
                asusd_ok = true;
                state.power_profile = PowerProfile::from_u32(profile);
            }
            if asusd_ok {
                if let Ok(choices) = proxy.platform_profile_choices().await {
                    state.profile_choices = choices.clone();
                    profile_choices = choices;
                }
                if let Ok(ac_p) = proxy.platform_profile_on_ac().await {
                    state.ac_profile = PowerProfile::from_u32(ac_p);
                }
                if let Ok(bat_p) = proxy.platform_profile_on_battery().await {
                    state.battery_profile = PowerProfile::from_u32(bat_p);
                }
                if let Ok(v) = proxy.change_platform_profile_on_ac().await {
                    state.change_profile_on_ac = v;
                }
                if let Ok(v) = proxy.change_platform_profile_on_battery().await {
                    state.change_profile_on_battery = v;
                }
                if let Ok(v) = proxy.platform_profile_linked_epp().await {
                    state.linked_epp = v;
                }
                if let Ok(limit) = proxy.charge_control_end_threshold().await {
                    state.charge_limit = limit;
                }
                if let Ok(ver) = proxy.version().await {
                    state.asusd_version = ver;
                }
                if let Ok(props) = proxy.supported_properties().await {
                    state.supported_properties = props;
                }
            }
        }

        if asusd_ok {
            if let Ok(bl_proxy) = AsusBacklightProxy::new(conn).await {
                if let Ok(val) = bl_proxy.primary_brightness().await {
                    state.display_brightness = Some(val.clamp(0, 100) as u8);
                }
            }
        }

        if let Ok(kbd_proxy) = UPowerKbdBacklightProxy::new(conn).await {
            if let Ok(max) = kbd_proxy.get_max_brightness().await {
                state.kbd_max_brightness = max.clamp(1, 10) as u8;
            }
            if let Ok(cur) = kbd_proxy.get_brightness().await {
                state.kbd_brightness = cur.clamp(0, state.kbd_max_brightness as i32) as u8;
            }
        }
    }

    if asusd_ok {
        state.backend = HardwareBackend::AsusDbus;
        state.connected = true;
        state.aura.supported = true;

        // Probe fan curves via asusctl (non-fatal if unsupported on board)
        if let Ok(output) = run_cli(
            "asusctl",
            &["fan-curve", "--mod-profile", state.power_profile.as_str()],
            2,
        )
        .await
        {
            if let Some((enabled, cpu, gpu)) = parse_asusctl_fan_curve(&output) {
                state.fan_curves_supported = true;
                state.fan_curve = FanCurve {
                    cpu_curve: cpu,
                    gpu_curve: gpu,
                    enabled,
                };
            }
        }

        // Probe asusctl armoury & slash capabilities (non-fatal)
        if let Ok(arm_out) = run_cli("asusctl", &["armoury", "list"], 2).await {
            state.armoury = parse_asusctl_armoury_list(&arm_out);
        }
        if let Ok(slash_out) = run_cli("asusctl", &["slash", "--list"], 2).await {
            if !slash_out.contains("UnknownInterface") && !slash_out.trim().is_empty() {
                state.armoury.slash_supported = true;
                if let Some(first_mode) = slash_out
                    .lines()
                    .map(|l| l.trim())
                    .find(|l| !l.is_empty() && !l.ends_with(':'))
                {
                    state.armoury.slash_mode = first_mode.to_string();
                }
            }
        }
    } else {
        let mut generic_ok = false;
        if let Some(ppd) = probe_generic_power_profile().await {
            state.power_profile = ppd;
            generic_ok = true;
        }
        if let Some(limit) = read_sysfs_charge_limit() {
            state.charge_limit = limit;
            generic_ok = true;
        }
        if state.display_brightness.is_none() {
            if let Some(pct) = read_sysfs_backlight_pct() {
                state.display_brightness = Some(pct);
                generic_ok = true;
            }
        }
        if let Some((cur, max)) = read_sysfs_kbd_backlight() {
            state.kbd_brightness = cur;
            state.kbd_max_brightness = max;
            generic_ok = true;
        }
        if generic_ok {
            state.backend = HardwareBackend::GenericLinux;
            state.connected = true;
        }
    }

    let fan_supported = state.fan_curves_supported;
    (state, profile_choices, fan_supported)
}

/// Probe hardware state once with tight timeouts for one-shot CLI subcommands.
pub async fn probe_hardware_once() -> HardwareState {
    let conn = tokio::time::timeout(Duration::from_millis(500), Connection::system())
        .await
        .ok()
        .and_then(|r| r.ok());
    let fut = collect_hardware_state(conn.as_ref());
    match tokio::time::timeout(Duration::from_millis(750), fut).await {
        Ok((state, _, _)) => state,
        Err(_) => HardwareState::default(),
    }
}

/// Set power profile directly from the CLI (`asusd` D-Bus -> `asusctl` -> `powerprofilesctl`).
pub async fn cli_set_power_profile(profile: PowerProfile) -> Result<String, String> {
    if let Ok(Ok(conn)) =
        tokio::time::timeout(Duration::from_millis(500), Connection::system()).await
    {
        if let Ok(proxy) = AsusPlatformProxy::new(&conn).await {
            let choices = proxy.platform_profile_choices().await.unwrap_or_default();
            let raw = if profile == PowerProfile::Quiet && choices.contains(&2) {
                2
            } else {
                profile.to_u32()
            };
            if proxy.set_platform_profile(raw).await.is_ok() {
                return Ok(format!("Power profile set to {} (asusd)", profile));
            }
        }
    }
    if run_cli("asusctl", &["profile", "set", profile.as_str()], 2)
        .await
        .is_ok()
    {
        return Ok(format!("Power profile set to {} (asusctl)", profile));
    }
    set_generic_power_profile(profile)
        .await
        .map(|()| format!("Power profile set to {} (powerprofilesctl)", profile))
}

/// Set battery charge limit directly from the CLI (`asusd` D-Bus -> `asusctl` -> sysfs).
pub async fn cli_set_charge_limit(limit: u8) -> Result<String, String> {
    let clamped = limit.clamp(20, 100);
    if let Ok(Ok(conn)) =
        tokio::time::timeout(Duration::from_millis(500), Connection::system()).await
    {
        if let Ok(proxy) = AsusPlatformProxy::new(&conn).await {
            if proxy
                .set_charge_control_end_threshold(clamped)
                .await
                .is_ok()
            {
                return Ok(format!("Battery charge limit set to {}% (asusd)", clamped));
            }
        }
    }
    let limit_str = clamped.to_string();
    if run_cli("asusctl", &["battery", "limit", &limit_str], 2)
        .await
        .is_ok()
    {
        return Ok(format!(
            "Battery charge limit set to {}% (asusctl)",
            clamped
        ));
    }
    write_sysfs_charge_limit(clamped)
        .map(|()| format!("Battery charge limit set to {}% (sysfs)", clamped))
}

/// Apply a fan curve preset to CPU & GPU fans via `asusctl`.
pub async fn cli_set_fan_preset(preset: FanPreset) -> Result<String, String> {
    let hw = probe_hardware_once().await;
    let prof = hw.power_profile.as_str();
    let data = format_fan_curve_data(&preset.points());
    run_cli(
        "asusctl",
        &[
            "fan-curve",
            "--mod-profile",
            prof,
            "--fan",
            "cpu",
            "--data",
            &data,
        ],
        3,
    )
    .await?;
    let _ = run_cli(
        "asusctl",
        &[
            "fan-curve",
            "--mod-profile",
            prof,
            "--fan",
            "gpu",
            "--data",
            &data,
        ],
        3,
    )
    .await;
    let _ = run_cli(
        "asusctl",
        &[
            "fan-curve",
            "--mod-profile",
            prof,
            "--enable-fan-curves",
            "true",
        ],
        3,
    )
    .await;
    Ok(format!(
        "Applied {} fan preset for {} profile",
        preset.label(),
        prof
    ))
}

/// Enable or disable custom fan curves via `asusctl`.
pub async fn cli_set_fan_enabled(enabled: bool) -> Result<String, String> {
    let hw = probe_hardware_once().await;
    let prof = hw.power_profile.as_str();
    let flag = if enabled { "true" } else { "false" };
    run_cli(
        "asusctl",
        &[
            "fan-curve",
            "--mod-profile",
            prof,
            "--enable-fan-curves",
            flag,
        ],
        3,
    )
    .await?;
    Ok(format!(
        "Custom fan curves {} for {} profile",
        if enabled { "enabled" } else { "disabled" },
        prof
    ))
}

// =============================================================================
// Hardware Actor Implementation
// =============================================================================

pub struct HardwareActor {
    intent_rx: mpsc::Receiver<HardwareIntent>,
    update_tx: broadcast::Sender<HardwareUpdate>,
    connection: Option<Connection>,
    profile_choices: Vec<u32>,
    active_profile: PowerProfile,
    fan_curves_supported: bool,
}

impl HardwareActor {
    pub fn new(
        intent_rx: mpsc::Receiver<HardwareIntent>,
        update_tx: broadcast::Sender<HardwareUpdate>,
    ) -> Self {
        Self {
            intent_rx,
            update_tx,
            connection: None,
            profile_choices: Vec::new(),
            active_profile: PowerProfile::Balanced,
            fan_curves_supported: false,
        }
    }

    pub async fn run(mut self) {
        use futures::StreamExt;

        self.connect().await;
        self.refresh_state().await;

        let mut property_stream = if let Some(conn) = &self.connection {
            match AsusPlatformProxy::new(conn).await {
                Ok(proxy) => Some(proxy.receive_platform_profile_changed().await),
                Err(_) => None,
            }
        } else {
            None
        };

        loop {
            tokio::select! {
                Some(intent) = self.intent_rx.recv() => {
                    match intent {
                        HardwareIntent::RefreshState => self.refresh_state().await,
                        HardwareIntent::SetPowerProfile(p) => self.set_power_profile(p).await,
                        HardwareIntent::SetAcProfile(p) => self.set_ac_profile(p).await,
                        HardwareIntent::SetBatteryProfile(p) => self.set_battery_profile(p).await,
                        HardwareIntent::SetChargeLimit(l) => self.set_charge_limit(l).await,
                        HardwareIntent::TriggerOneShotCharge => self.trigger_one_shot_charge().await,
                        HardwareIntent::SetFanCurve(c) => self.set_fan_curve(c).await,
                        HardwareIntent::SetFanCurveEnabled(e) => self.set_fan_curve_enabled(e).await,
                        HardwareIntent::ResetFanCurveDefault => self.reset_fan_curve_default().await,
                        HardwareIntent::SetDisplayBrightness(b) => self.set_display_brightness(b).await,
                        HardwareIntent::SetKbdBrightness(b) => self.set_kbd_brightness(b).await,
                        HardwareIntent::SetAuraEffect {
                            mode,
                            color1,
                            color2,
                            speed,
                        } => self.set_aura_effect(mode, color1, color2, speed).await,
                        HardwareIntent::SetArmouryAttr { attr, value } => {
                            self.set_armoury_attr(&attr, &value).await
                        }
                        HardwareIntent::SetSlash {
                            enabled,
                            mode,
                            brightness,
                        } => self.set_slash(enabled, &mode, brightness).await,
                        HardwareIntent::Shutdown => break,
                    }
                }

                Some(change) = async {
                    match &mut property_stream {
                        Some(stream) => stream.next().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if let Ok(profile) = change.get().await {
                        let new_profile = PowerProfile::from_u32(profile);
                        self.active_profile = new_profile;
                        let _ = self.update_tx.send(HardwareUpdate::PowerProfileChanged(new_profile));
                    }
                }

                else => break,
            }
        }
    }

    async fn connect(&mut self) {
        match Connection::system().await {
            Ok(conn) => {
                self.connection = Some(conn);
            }
            Err(_) => {
                self.connection = None;
            }
        }
    }

    fn resolve_raw_profile(&self, profile: PowerProfile) -> u32 {
        if profile == PowerProfile::Quiet && self.profile_choices.contains(&2) {
            2
        } else {
            profile.to_u32()
        }
    }

    async fn refresh_state(&mut self) {
        let (state, choices, fan_supported) =
            collect_hardware_state(self.connection.as_ref()).await;
        self.profile_choices = choices;
        self.active_profile = state.power_profile;
        self.fan_curves_supported = fan_supported;
        let _ = self.update_tx.send(HardwareUpdate::StateRefresh(state));
    }

    async fn set_power_profile(&mut self, profile: PowerProfile) {
        let raw = self.resolve_raw_profile(profile);
        let mut ok = false;

        if let Some(conn) = &self.connection {
            if let Ok(proxy) = AsusPlatformProxy::new(conn).await {
                if proxy.set_platform_profile(raw).await.is_ok() {
                    ok = true;
                }
            }
        }

        if !ok
            && run_cli("asusctl", &["profile", "set", profile.as_str()], 3)
                .await
                .is_ok()
        {
            ok = true;
        }

        if !ok {
            if let Err(e) = set_generic_power_profile(profile).await {
                let _ = self
                    .update_tx
                    .send(HardwareUpdate::Error(Arc::new(HachiError::DbusCall(e))));
                return;
            }
        }

        self.active_profile = profile;
        let _ = self
            .update_tx
            .send(HardwareUpdate::PowerProfileChanged(profile));
    }

    async fn set_ac_profile(&mut self, profile: PowerProfile) {
        let raw = self.resolve_raw_profile(profile);
        if let Some(conn) = &self.connection {
            if let Ok(proxy) = AsusPlatformProxy::new(conn).await {
                if proxy.set_platform_profile_on_ac(raw).await.is_ok() {
                    let _ = self
                        .update_tx
                        .send(HardwareUpdate::AcProfileChanged(profile));
                    return;
                }
            }
        }
        if let Err(e) = run_cli("asusctl", &["profile", "set", "-a", profile.as_str()], 3).await {
            let _ = self
                .update_tx
                .send(HardwareUpdate::Error(Arc::new(HachiError::CliTool(e))));
        } else {
            let _ = self
                .update_tx
                .send(HardwareUpdate::AcProfileChanged(profile));
        }
    }

    async fn set_battery_profile(&mut self, profile: PowerProfile) {
        let raw = self.resolve_raw_profile(profile);
        if let Some(conn) = &self.connection {
            if let Ok(proxy) = AsusPlatformProxy::new(conn).await {
                if proxy.set_platform_profile_on_battery(raw).await.is_ok() {
                    let _ = self
                        .update_tx
                        .send(HardwareUpdate::BatteryProfileChanged(profile));
                    return;
                }
            }
        }
        if let Err(e) = run_cli("asusctl", &["profile", "set", "-b", profile.as_str()], 3).await {
            let _ = self
                .update_tx
                .send(HardwareUpdate::Error(Arc::new(HachiError::CliTool(e))));
        } else {
            let _ = self
                .update_tx
                .send(HardwareUpdate::BatteryProfileChanged(profile));
        }
    }

    async fn set_charge_limit(&mut self, limit: u8) {
        let limit = limit.clamp(20, 100);
        if let Some(conn) = &self.connection {
            if let Ok(proxy) = AsusPlatformProxy::new(conn).await {
                if proxy.set_charge_control_end_threshold(limit).await.is_ok() {
                    let _ = self
                        .update_tx
                        .send(HardwareUpdate::ChargeLimitChanged(limit));
                    return;
                }
            }
        }
        let limit_str = limit.to_string();
        if run_cli("asusctl", &["battery", "limit", &limit_str], 3)
            .await
            .is_ok()
        {
            let _ = self
                .update_tx
                .send(HardwareUpdate::ChargeLimitChanged(limit));
            return;
        }
        match write_sysfs_charge_limit(limit) {
            Ok(()) => {
                let _ = self
                    .update_tx
                    .send(HardwareUpdate::ChargeLimitChanged(limit));
            }
            Err(e) => {
                let _ = self
                    .update_tx
                    .send(HardwareUpdate::Error(Arc::new(HachiError::DbusCall(e))));
            }
        }
    }

    async fn trigger_one_shot_charge(&mut self) {
        if let Some(conn) = &self.connection {
            if let Ok(proxy) = AsusPlatformProxy::new(conn).await {
                if proxy.one_shot_full_charge().await.is_ok() {
                    let _ = self.update_tx.send(HardwareUpdate::Info(
                        "One-shot 100% charge enabled for this cycle".into(),
                    ));
                    return;
                }
            }
        }
        match run_cli("asusctl", &["battery", "oneshot", "100"], 3).await {
            Ok(_) => {
                let _ = self.update_tx.send(HardwareUpdate::Info(
                    "One-shot 100% charge enabled for this cycle".into(),
                ));
            }
            Err(e) => {
                let _ = self
                    .update_tx
                    .send(HardwareUpdate::Error(Arc::new(HachiError::CliTool(e))));
            }
        }
    }

    async fn set_fan_curve(&mut self, curve: FanCurve) {
        if !self.fan_curves_supported {
            let _ = self.update_tx.send(HardwareUpdate::FanCurveChanged(curve));
            let _ = self.update_tx.send(HardwareUpdate::Info(
                "Preview updated (FanCurves interface unsupported on this board)".into(),
            ));
            return;
        }

        let cpu_data = format_fan_curve_data(&curve.cpu_curve);
        let gpu_data = format_fan_curve_data(&curve.gpu_curve);
        let prof = self.active_profile.as_str();

        let cpu_res = run_cli(
            "asusctl",
            &[
                "fan-curve",
                "--mod-profile",
                prof,
                "--fan",
                "cpu",
                "--data",
                &cpu_data,
            ],
            3,
        )
        .await;

        let gpu_res = run_cli(
            "asusctl",
            &[
                "fan-curve",
                "--mod-profile",
                prof,
                "--fan",
                "gpu",
                "--data",
                &gpu_data,
            ],
            3,
        )
        .await;

        if let Err(e) = cpu_res.and(gpu_res) {
            let _ = self.update_tx.send(HardwareUpdate::Error(Arc::new(
                HachiError::InvalidFanCurve(e),
            )));
        } else {
            let _ = self.update_tx.send(HardwareUpdate::FanCurveChanged(curve));
        }
    }

    async fn set_fan_curve_enabled(&mut self, enabled: bool) {
        if !self.fan_curves_supported {
            let _ = self.update_tx.send(HardwareUpdate::Info(
                "FanCurves D-Bus interface unsupported on this laptop model".into(),
            ));
            return;
        }

        let flag = if enabled { "true" } else { "false" };
        match run_cli(
            "asusctl",
            &[
                "fan-curve",
                "--mod-profile",
                self.active_profile.as_str(),
                "--enable-fan-curves",
                flag,
            ],
            3,
        )
        .await
        {
            Ok(_) => {
                let _ = self.update_tx.send(HardwareUpdate::Info(format!(
                    "Custom fan curves {}",
                    if enabled { "enabled" } else { "disabled" }
                )));
            }
            Err(e) => {
                let _ = self.update_tx.send(HardwareUpdate::Error(Arc::new(
                    HachiError::InvalidFanCurve(e),
                )));
            }
        }
    }

    async fn reset_fan_curve_default(&mut self) {
        if self.fan_curves_supported {
            let _ = run_cli("asusctl", &["fan-curve", "--default"], 3).await;
        }
        let default_curve = FanCurve::default_curve();
        let _ = self
            .update_tx
            .send(HardwareUpdate::FanCurveChanged(default_curve));
        let _ = self.update_tx.send(HardwareUpdate::Info(
            "Fan curve reset to Balanced default".into(),
        ));
    }

    async fn set_display_brightness(&mut self, brightness: u8) {
        let clamped = brightness.clamp(5, 100);
        if let Some(conn) = &self.connection {
            if let Ok(bl) = AsusBacklightProxy::new(conn).await {
                if bl.set_primary_brightness(clamped as i32).await.is_ok() {
                    let _ = self
                        .update_tx
                        .send(HardwareUpdate::DisplayBrightnessChanged(clamped));
                    return;
                }
            }
        }
        let pct_arg = format!("{}%", clamped);
        match run_cli("brightnessctl", &["set", &pct_arg], 2).await {
            Ok(_) => {
                let _ = self
                    .update_tx
                    .send(HardwareUpdate::DisplayBrightnessChanged(clamped));
            }
            Err(e) => {
                let _ = self
                    .update_tx
                    .send(HardwareUpdate::Error(Arc::new(HachiError::CliTool(
                        format!("Brightness control failed: {}", e),
                    ))));
            }
        }
    }

    async fn set_kbd_brightness(&mut self, level: u8) {
        if let Some(conn) = &self.connection {
            if let Ok(kbd) = UPowerKbdBacklightProxy::new(conn).await {
                let max = kbd.get_max_brightness().await.unwrap_or(3).clamp(1, 10) as u8;
                let clamped = level.min(max);
                if kbd.set_brightness(clamped as i32).await.is_ok() {
                    let _ = self
                        .update_tx
                        .send(HardwareUpdate::KbdBrightnessChanged(clamped));
                    return;
                }
            }
        }

        let preset = match level {
            0 => "off",
            1 => "low",
            2 => "med",
            _ => "high",
        };
        match run_cli("asusctl", &["leds", "set", preset], 2).await {
            Ok(_) => {
                let _ = self
                    .update_tx
                    .send(HardwareUpdate::KbdBrightnessChanged(level.min(3)));
            }
            Err(e) => {
                let _ = self
                    .update_tx
                    .send(HardwareUpdate::Error(Arc::new(HachiError::CliTool(e))));
            }
        }
    }

    async fn set_aura_effect(
        &self,
        mode: AuraMode,
        color1: (u8, u8, u8),
        color2: (u8, u8, u8),
        speed: AuraSpeed,
    ) {
        let args_owned = aura_cli_args(mode, color1, color2, speed);
        let arg_refs: Vec<&str> = args_owned.iter().map(String::as_str).collect();
        match run_cli("asusctl", &arg_refs, 3).await {
            Ok(_) => {
                let _ = self.update_tx.send(HardwareUpdate::Info(format!(
                    "Aura -> {} (#{})",
                    mode.label(),
                    format_rgb_hex(color1)
                )));
            }
            Err(e) => {
                let _ = self
                    .update_tx
                    .send(HardwareUpdate::Error(Arc::new(HachiError::CliTool(e))));
            }
        }
    }

    async fn set_armoury_attr(&self, attr: &str, value: &str) {
        match run_cli("asusctl", &["armoury", "set", attr, value], 3).await {
            Ok(_) => {
                let _ = self.update_tx.send(HardwareUpdate::Info(format!(
                    "Armoury {} -> {}",
                    attr, value
                )));
            }
            Err(e) => {
                let _ = self
                    .update_tx
                    .send(HardwareUpdate::Error(Arc::new(HachiError::CliTool(e))));
            }
        }
    }

    async fn set_slash(&self, enabled: bool, mode: &str, brightness: u8) {
        let en_flag = if enabled { "--enable" } else { "--disable" };
        let bright_s = brightness.to_string();
        let args = if enabled && !mode.is_empty() {
            vec![
                "slash",
                en_flag,
                "--mode",
                mode,
                "--brightness",
                bright_s.as_str(),
            ]
        } else {
            vec!["slash", en_flag, "--brightness", bright_s.as_str()]
        };
        match run_cli("asusctl", &args, 3).await {
            Ok(_) => {
                let _ = self.update_tx.send(HardwareUpdate::Info(format!(
                    "Slash LED {} ({})",
                    if enabled { "ON" } else { "OFF" },
                    mode
                )));
            }
            Err(e) => {
                let _ = self
                    .update_tx
                    .send(HardwareUpdate::Error(Arc::new(HachiError::CliTool(e))));
            }
        }
    }
}

// =============================================================================
// Actor Handle (for UI thread to communicate with actor)
// =============================================================================

pub struct DaemonHandle {
    intent_tx: mpsc::Sender<HardwareIntent>,
    update_rx: broadcast::Receiver<HardwareUpdate>,
}

impl DaemonHandle {
    /// Spawn the hardware actor and return a handle
    pub fn spawn() -> Self {
        let (intent_tx, intent_rx) = mpsc::channel(32);
        let (update_tx, update_rx) = broadcast::channel(64);

        let actor = HardwareActor::new(intent_rx, update_tx);

        tokio::spawn(async move {
            actor.run().await;
        });

        Self {
            intent_tx,
            update_rx,
        }
    }

    /// Create a detached handle for unit/render tests without spawning tokio tasks
    pub fn detached() -> Self {
        let (intent_tx, _intent_rx) = mpsc::channel(4);
        let (_update_tx, update_rx) = broadcast::channel(4);
        Self {
            intent_tx,
            update_rx,
        }
    }

    /// Send an intent to the hardware actor (non-blocking)
    pub fn send(&self, intent: HardwareIntent) {
        let _ = self.intent_tx.try_send(intent);
    }

    pub fn refresh(&self) {
        self.send(HardwareIntent::RefreshState);
    }

    pub fn set_power_profile(&self, profile: PowerProfile) {
        self.send(HardwareIntent::SetPowerProfile(profile));
    }

    pub fn set_ac_profile(&self, profile: PowerProfile) {
        self.send(HardwareIntent::SetAcProfile(profile));
    }

    pub fn set_battery_profile(&self, profile: PowerProfile) {
        self.send(HardwareIntent::SetBatteryProfile(profile));
    }

    pub fn set_charge_limit(&self, limit: u8) {
        self.send(HardwareIntent::SetChargeLimit(limit));
    }

    pub fn trigger_one_shot_charge(&self) {
        self.send(HardwareIntent::TriggerOneShotCharge);
    }

    pub fn set_fan_curve(&self, curve: FanCurve) {
        self.send(HardwareIntent::SetFanCurve(curve));
    }

    pub fn set_fan_curve_enabled(&self, enabled: bool) {
        self.send(HardwareIntent::SetFanCurveEnabled(enabled));
    }

    pub fn reset_fan_curve_default(&self) {
        self.send(HardwareIntent::ResetFanCurveDefault);
    }

    pub fn set_display_brightness(&self, brightness: u8) {
        self.send(HardwareIntent::SetDisplayBrightness(brightness));
    }

    pub fn set_kbd_brightness(&self, level: u8) {
        self.send(HardwareIntent::SetKbdBrightness(level));
    }

    pub fn set_aura_effect(
        &self,
        mode: AuraMode,
        color1: (u8, u8, u8),
        color2: (u8, u8, u8),
        speed: AuraSpeed,
    ) {
        self.send(HardwareIntent::SetAuraEffect {
            mode,
            color1,
            color2,
            speed,
        });
    }

    pub fn set_armoury_attr(&self, attr: impl Into<String>, value: impl Into<String>) {
        self.send(HardwareIntent::SetArmouryAttr {
            attr: attr.into(),
            value: value.into(),
        });
    }

    pub fn set_slash(&self, enabled: bool, mode: impl Into<String>, brightness: u8) {
        self.send(HardwareIntent::SetSlash {
            enabled,
            mode: mode.into(),
            brightness,
        });
    }

    pub fn try_recv(&mut self) -> Option<HardwareUpdate> {
        self.update_rx.try_recv().ok()
    }

    pub fn shutdown(&self) {
        let _ = self.intent_tx.try_send(HardwareIntent::Shutdown);
    }
}
