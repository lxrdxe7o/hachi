use std::f32::consts::{PI, TAU};

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

use crate::cli_tools::{derive_freq_from_channel, WifiBand, WifiState};
use crate::telemetry::{HistoryFrame, TelemetryHistory};
use crate::ui::animation::{lerp_rgb, pulse_color, truncate_chars};
use crate::ui::icons::GlyphMode;
use crate::ui::mem_net_graph::{render_mem_net_scope, MemNetGraphMode, MemNetGraphProps};
use crate::ui::telemetry_graph::can_rgb_blend;
use crate::ui::theme::ThemePalette;

const BRAILLE_BITS: [[u8; 4]; 2] = [
    [0x01, 0x02, 0x04, 0x40], // dx = 0, dy = 0..4
    [0x08, 0x10, 0x20, 0x80], // dx = 1, dy = 0..4
];

const BAYER4: [[f32; 4]; 4] = [
    [0.0 / 16.0, 8.0 / 16.0, 2.0 / 16.0, 10.0 / 16.0],
    [12.0 / 16.0, 4.0 / 16.0, 14.0 / 16.0, 6.0 / 16.0],
    [3.0 / 16.0, 11.0 / 16.0, 1.0 / 16.0, 9.0 / 16.0],
    [15.0 / 16.0, 7.0 / 16.0, 13.0 / 16.0, 5.0 / 16.0],
];

/// Selectable visualizer modes for Tab 3 Panel 2 (`Wi-Fi & Network`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WifiScopeMode {
    #[default]
    RfSpectrum,
    NetScope,
    SignalRadar,
}

impl WifiScopeMode {
    pub fn next(self) -> Self {
        match self {
            Self::RfSpectrum => Self::NetScope,
            Self::NetScope => Self::SignalRadar,
            Self::SignalRadar => Self::RfSpectrum,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::RfSpectrum => Self::SignalRadar,
            Self::NetScope => Self::RfSpectrum,
            Self::SignalRadar => Self::NetScope,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::RfSpectrum => "RF-SPEC",
            Self::NetScope => "NET",
            Self::SignalRadar => "RADAR",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::RfSpectrum => "RF Spectrum",
            Self::NetScope => "Net Scope",
            Self::SignalRadar => "Polar Radar",
        }
    }
}

/// Selectable RF spectrum band view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WifiRfBandView {
    #[default]
    All,
    Band24,
    Band56,
}

impl WifiRfBandView {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Band24,
            Self::Band24 => Self::Band56,
            Self::Band56 => Self::All,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::All => Self::Band56,
            Self::Band24 => Self::All,
            Self::Band56 => Self::Band24,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Band24 => "2.4G",
            Self::Band56 => "5/6G",
        }
    }
}

/// AP list band/saved filter mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WifiFilterMode {
    #[default]
    All,
    Band56,
    Band24,
    Saved,
}

impl WifiFilterMode {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Band56,
            Self::Band56 => Self::Band24,
            Self::Band24 => Self::Saved,
            Self::Saved => Self::All,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Band56 => "5/6G",
            Self::Band24 => "2.4G",
            Self::Saved => "Saved",
        }
    }
}

/// AP list sort order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WifiSortMode {
    #[default]
    SignalDesc,
    ChannelAsc,
    RateDesc,
    NameAsc,
}

impl WifiSortMode {
    pub fn next(self) -> Self {
        match self {
            Self::SignalDesc => Self::ChannelAsc,
            Self::ChannelAsc => Self::RateDesc,
            Self::RateDesc => Self::NameAsc,
            Self::NameAsc => Self::SignalDesc,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::SignalDesc => "Sig↓",
            Self::ChannelAsc => "Ch↑",
            Self::RateDesc => "Rate↓",
            Self::NameAsc => "A-Z",
        }
    }

    pub fn short_label_ascii(self) -> &'static str {
        match self {
            Self::SignalDesc => "Sig",
            Self::ChannelAsc => "Ch",
            Self::RateDesc => "Rate",
            Self::NameAsc => "A-Z",
        }
    }
}

/// Return filtered and sorted indices into `wifi.networks`.
pub fn filtered_wifi_indices(
    wifi: &WifiState,
    filter: WifiFilterMode,
    sort: WifiSortMode,
) -> Vec<usize> {
    let mut indices: Vec<usize> = wifi
        .networks
        .iter()
        .enumerate()
        .filter(|(_, net)| match filter {
            WifiFilterMode::All => true,
            WifiFilterMode::Band56 => matches!(net.band(), WifiBand::Band5 | WifiBand::Band6),
            WifiFilterMode::Band24 => net.band() == WifiBand::Band24,
            WifiFilterMode::Saved => net.saved || net.in_use,
        })
        .map(|(i, _)| i)
        .collect();

    indices.sort_by(|&ia, &ib| {
        let a = &wifi.networks[ia];
        let b = &wifi.networks[ib];
        match sort {
            WifiSortMode::SignalDesc => b
                .in_use
                .cmp(&a.in_use)
                .then_with(|| b.signal.cmp(&a.signal))
                .then_with(|| a.ssid.cmp(&b.ssid)),
            WifiSortMode::ChannelAsc => a
                .channel
                .unwrap_or(u16::MAX)
                .cmp(&b.channel.unwrap_or(u16::MAX))
                .then_with(|| b.signal.cmp(&a.signal))
                .then_with(|| a.ssid.cmp(&b.ssid)),
            WifiSortMode::RateDesc => b
                .rate_mbps
                .unwrap_or(0)
                .cmp(&a.rate_mbps.unwrap_or(0))
                .then_with(|| b.signal.cmp(&a.signal))
                .then_with(|| a.ssid.cmp(&b.ssid)),
            WifiSortMode::NameAsc => a
                .ssid
                .to_ascii_lowercase()
                .cmp(&b.ssid.to_ascii_lowercase())
                .then_with(|| b.signal.cmp(&a.signal)),
        }
    });
    indices
}

/// Convert Wi-Fi quality `[0, 100]` to approximate RSSI `[-100, -40]` dBm.
pub fn signal_to_dbm(signal: u8) -> i32 {
    -100 + ((signal.min(100) as i32) * 60 + 50) / 100
}

/// Raised-cosine OFDM channel power dome in `[0.0, peak_norm]`.
pub(crate) fn rf_channel_envelope(
    freq_mhz: f32,
    center_mhz: f32,
    half_bw_mhz: f32,
    peak_norm: f32,
) -> f32 {
    if !freq_mhz.is_finite()
        || !center_mhz.is_finite()
        || !half_bw_mhz.is_finite()
        || !peak_norm.is_finite()
        || half_bw_mhz <= 0.0
        || peak_norm <= 0.0
    {
        return 0.0;
    }
    let d = (freq_mhz - center_mhz).abs() / half_bw_mhz;
    if d >= 1.0 {
        return 0.0;
    }
    (0.5 * (1.0 + (d * PI).cos())).powf(0.55) * peak_norm
}

/// Deterministic FNV-1a azimuth angle in `[0, TAU)` for polar radar placement.
pub(crate) fn ap_azimuth_rad(key: &str) -> f32 {
    let mut hash: u32 = 2_166_136_261;
    for b in key.as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(16_777_619);
    }
    (hash as f32 / u32::MAX as f32) * TAU
}

/// Rendering parameters for Panel 2's Wi-Fi RF Spectrum, Net Oscilloscope & Polar Radar.
pub struct WifiVisualizerProps<'a> {
    pub wifi: &'a WifiState,
    pub selected_ssid: Option<&'a str>,
    pub selected_channel: Option<u16>,
    pub selected_freq_mhz: Option<u32>,
    pub history: &'a TelemetryHistory,
    pub net_rx_live: f32,
    pub net_tx_live: f32,
    pub sample_pulse_age: f32,
    pub scan_age: f32,
    pub scrub_frame: Option<HistoryFrame>,
    pub mode: WifiScopeMode,
    pub rf_band: WifiRfBandView,
    pub log_scale: bool,
    pub focused: bool,
    pub zoomed: bool,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub glyph_mode: GlyphMode,
    pub palette: &'a ThemePalette,
}

#[derive(Clone)]
struct RfAp {
    ssid: String,
    in_use: bool,
    selected: bool,
    signal: u8,
    channel: u16,
    freq_mhz: f32,
    key: String,
}

fn collect_rf_aps(props: &WifiVisualizerProps<'_>) -> Vec<RfAp> {
    let mut out = Vec::new();
    let is_sel = |ssid: &str, ch: u16, freq: u32| -> bool {
        let Some(sel) = props.selected_ssid else {
            return false;
        };
        if ssid != sel {
            return false;
        }
        if let Some(sf) = props.selected_freq_mhz {
            if sf == freq {
                return true;
            }
        }
        if let Some(sc) = props.selected_channel {
            return sc == ch;
        }
        true
    };

    if !props.wifi.aps.is_empty() {
        for ap in &props.wifi.aps {
            if ap.freq_mhz == 0 {
                continue;
            }
            out.push(RfAp {
                ssid: ap.ssid.clone(),
                in_use: ap.in_use,
                selected: is_sel(&ap.ssid, ap.channel, ap.freq_mhz),
                signal: ap.signal.min(100),
                channel: ap.channel,
                freq_mhz: ap.freq_mhz as f32,
                key: if ap.bssid.is_empty() {
                    format!("{}-{}", ap.ssid, ap.freq_mhz)
                } else {
                    ap.bssid.clone()
                },
            });
        }
    } else {
        for net in &props.wifi.networks {
            let ch = net.channel.unwrap_or(6);
            let freq = net
                .freq_mhz
                .or_else(|| net.channel.and_then(derive_freq_from_channel))
                .unwrap_or(2437);
            out.push(RfAp {
                ssid: net.ssid.clone(),
                in_use: net.in_use,
                selected: is_sel(&net.ssid, ch, freq),
                signal: net.signal.min(100),
                channel: ch,
                freq_mhz: freq as f32,
                key: if net.bssid.is_empty() {
                    format!("{}-{}", net.ssid, freq)
                } else {
                    net.bssid.clone()
                },
            });
        }
    }
    out
}

/// Render the active Wi-Fi visualizer (and zoomed dual cockpit when wide enough).
pub fn render_wifi_visualizer(area: Rect, buf: &mut Buffer, props: &WifiVisualizerProps<'_>) {
    if area.width < 10 || area.height < 2 {
        return;
    }

    let panel_bg = props.palette.panel_bg(props.focused, false);
    buf.set_style(area, Style::default().bg(panel_bg));

    if props.zoomed && area.width >= 88 && area.height >= 7 {
        let left_w = (area.width * 52) / 100;
        let div_x = area.x + left_w;
        let right_w = area.width.saturating_sub(left_w + 1);
        let left_area = Rect::new(area.x, area.y, left_w, area.height);
        let right_area = Rect::new(div_x + 1, area.y, right_w, area.height);

        match props.mode {
            WifiScopeMode::SignalRadar => render_wifi_radar_scope(left_area, buf, props),
            WifiScopeMode::RfSpectrum | WifiScopeMode::NetScope => {
                render_rf_spectrum_scope(left_area, buf, props)
            }
        }
        for y in area.y..area.bottom() {
            buf.set_string(div_x, y, "│", props.palette.divider_style());
        }
        render_mem_net_scope(
            right_area,
            buf,
            &MemNetGraphProps {
                mem_history: &props.history.mem,
                swap_history: &props.history.swap,
                power_history: &props.history.power_w,
                net_rx_history: &props.history.net_rx,
                net_tx_history: &props.history.net_tx,
                mem_live: 0.0,
                swap_live: 0.0,
                power_live: 0.0,
                net_rx_live: props.net_rx_live,
                net_tx_live: props.net_tx_live,
                mode: MemNetGraphMode::NetMirror,
                log_scale: props.log_scale,
                sample_pulse_age: props.sample_pulse_age,
                scrub_frame: props.scrub_frame,
                focused: props.focused,
                zoomed: true,
                phase_secs: props.phase_secs,
                reduced_motion: props.reduced_motion,
                glyph_mode: props.glyph_mode,
                palette: props.palette,
            },
        );
        return;
    }

    match props.mode {
        WifiScopeMode::RfSpectrum => render_rf_spectrum_scope(area, buf, props),
        WifiScopeMode::NetScope => render_mem_net_scope(
            area,
            buf,
            &MemNetGraphProps {
                mem_history: &props.history.mem,
                swap_history: &props.history.swap,
                power_history: &props.history.power_w,
                net_rx_history: &props.history.net_rx,
                net_tx_history: &props.history.net_tx,
                mem_live: 0.0,
                swap_live: 0.0,
                power_live: 0.0,
                net_rx_live: props.net_rx_live,
                net_tx_live: props.net_tx_live,
                mode: MemNetGraphMode::NetMirror,
                log_scale: props.log_scale,
                sample_pulse_age: props.sample_pulse_age,
                scrub_frame: props.scrub_frame,
                focused: props.focused,
                zoomed: props.zoomed,
                phase_secs: props.phase_secs,
                reduced_motion: props.reduced_motion,
                glyph_mode: props.glyph_mode,
                palette: props.palette,
            },
        ),
        WifiScopeMode::SignalRadar => render_wifi_radar_scope(area, buf, props),
    }
}

// =============================================================================
// Mode A: RF Channel Spectrum Analyzer (2.4 GHz / 5 GHz / 6 GHz)
// =============================================================================

#[derive(Clone, Copy, Default)]
struct RfCell {
    grid_bits: u8,
    fill_bits: u8,
    env_bits: u8,
    active_bits: u8,
    sel_bits: u8,
    spark_bits: u8,
    env_val_max: f32,
    overlap_max: u8,
    wave_acc: f32,
    wave_cnt: u8,
    spark_energy: f32,
    bg_glow: f32,
}

fn render_rf_spectrum_scope(area: Rect, buf: &mut Buffer, props: &WifiVisualizerProps<'_>) {
    if area.width < 10 || area.height < 2 {
        return;
    }

    let panel_bg = props.palette.panel_bg(props.focused, false);
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let can_blend = can_rgb_blend(props.palette, panel_bg);

    let mut show_left_axis = area.width >= 26;
    let mut show_bottom_ruler = area.height >= 4;
    let mut left_w = if show_left_axis { 5u16 } else { 0 };
    let mut bottom_h = if show_bottom_ruler { 1u16 } else { 0 };

    let mut plot_area = Rect::new(
        area.x + left_w,
        area.y,
        area.width.saturating_sub(left_w),
        area.height.saturating_sub(bottom_h),
    );
    if plot_area.width < 8 || plot_area.height < 2 {
        show_left_axis = false;
        show_bottom_ruler = false;
        left_w = 0;
        bottom_h = 0;
        plot_area = area;
    }
    let _ = bottom_h;

    if show_left_axis {
        render_rf_left_axis(area, plot_area, buf, props.palette);
    }

    let aps = collect_rf_aps(props);
    let has_6g = aps.iter().any(|ap| ap.freq_mhz >= 5925.0);
    let max_56 = if has_6g { 6500.0 } else { 5860.0 };

    let w = plot_area.width as usize;
    let h = plot_area.height as usize;
    let dot_w = w * 2;
    let dot_h = h * 4;
    if dot_w < 4 || dot_h < 4 {
        return;
    }

    let split_dx = if props.rf_band == WifiRfBandView::All {
        (dot_w * 48) / 100
    } else {
        dot_w
    };

    if show_bottom_ruler {
        render_rf_bottom_ruler(area, plot_area, buf, left_w > 0, has_6g, props, ascii);
    }

    let anim_phase = if props.reduced_motion {
        0.0
    } else {
        props.phase_secs
    };
    let active_scan = props.scan_age < 4.0 && !props.reduced_motion;

    let mut grid = vec![RfCell::default(); w * h];

    // Layer 0: Micro-grid, band divider, & thermal floor
    for pct in [25.0f32, 50.0, 75.0] {
        let gy = pct_to_dy(pct, dot_h);
        for dx in (0..dot_w).step_by(6) {
            set_rf_bit(&mut grid, w, h, dx, gy, |c, b| c.grid_bits |= b);
        }
    }
    if props.rf_band == WifiRfBandView::All && split_dx > 2 && split_dx + 2 < dot_w {
        for dy in (0..dot_h).step_by(2) {
            set_rf_bit(&mut grid, w, h, split_dx, dy, |c, b| c.grid_bits |= b);
        }
    }

    let mut env_norm = vec![0.0f32; dot_w];
    let mut env_dy = vec![dot_h.saturating_sub(1); dot_w];
    let mut active_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut sel_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut overlap_arr = vec![0u8; dot_w];

    let map_dx_to_band = |dx: usize| -> Option<(f32, f32, bool)> {
        match props.rf_band {
            WifiRfBandView::Band24 => {
                let u = if dot_w > 1 {
                    dx as f32 / (dot_w - 1) as f32
                } else {
                    0.5
                };
                Some((2400.0 + u * 95.0, 11.0, false))
            }
            WifiRfBandView::Band56 => {
                let u = if dot_w > 1 {
                    dx as f32 / (dot_w - 1) as f32
                } else {
                    0.5
                };
                Some((5160.0 + u * (max_56 - 5160.0), 22.0, true))
            }
            WifiRfBandView::All => {
                if dx == split_dx {
                    None
                } else if dx < split_dx {
                    let span = split_dx.saturating_sub(1).max(1) as f32;
                    let u = dx as f32 / span;
                    Some((2400.0 + u * 95.0, 11.0, false))
                } else {
                    let right_len = dot_w.saturating_sub(split_dx + 2).max(1) as f32;
                    let u = (dx - split_dx - 1) as f32 / right_len;
                    Some((5160.0 + u * (max_56 - 5160.0), 22.0, true))
                }
            }
        }
    };

    if !props.wifi.radio_enabled {
        // Radio disabled: quiet animated noise floor
        for dx in 0..dot_w {
            let ripple = 0.03 + 0.015 * (dx as f32 * 0.25 + anim_phase * 2.0).sin().abs();
            let dy = pct_to_dy(ripple * 100.0, dot_h);
            set_rf_bit(&mut grid, w, h, dx, dy, |c, b| {
                c.env_bits |= b;
                c.env_val_max = ripple * 100.0;
            });
        }
    } else {
        for dx in 0..dot_w {
            let Some((freq, half_bw, is_high_band)) = map_dx_to_band(dx) else {
                continue;
            };
            let floor = 0.03 + 0.015 * (dx as f32 * 0.35 + anim_phase * 4.2).sin().abs();
            let mut max_n = floor;
            let mut act_n = 0.0f32;
            let mut s_n = 0.0f32;
            let mut ov = 0u8;

            for ap in &aps {
                let ap_high = ap.freq_mhz >= 5000.0;
                if ap_high != is_high_band {
                    continue;
                }
                let peak = (ap.signal as f32 / 100.0).clamp(0.05, 1.0);
                let val = rf_channel_envelope(freq, ap.freq_mhz, half_bw, peak);
                if val >= 0.14 {
                    ov = ov.saturating_add(1);
                }
                if val > max_n {
                    max_n = val;
                }
                if ap.in_use && val > act_n {
                    act_n = val;
                }
                if ap.selected && val > s_n {
                    s_n = val;
                }
            }

            let max_pct = (max_n * 100.0).clamp(0.0, 100.0);
            env_norm[dx] = max_n;
            overlap_arr[dx] = ov;
            env_dy[dx] = pct_to_dy(max_pct, dot_h);
            if act_n > 0.05 {
                active_dy[dx] = Some(pct_to_dy((act_n * 100.0).clamp(0.0, 100.0), dot_h));
            }
            if s_n > 0.05 {
                sel_dy[dx] = Some(pct_to_dy((s_n * 100.0).clamp(0.0, 100.0), dot_h));
            }
        }

        // Layer 1: Bayer 4x4 Animated Liquid RF Plasma Fill
        for dx in 0..dot_w {
            if props.rf_band == WifiRfBandView::All && dx == split_dx {
                continue;
            }
            let top_dy = env_dy[dx];
            let ov = overlap_arr[dx];
            let val_pct = env_norm[dx] * 100.0;
            let span = dot_h.saturating_sub(top_dy).max(1) as f32;

            for off in 0..=4usize {
                let dy = top_dy + off;
                if dy >= dot_h {
                    break;
                }
                let glow = (1.0 - off as f32 / 5.0) * 0.12;
                let idx = (dy / 4) * w + (dx / 2);
                if idx < grid.len() {
                    grid[idx].bg_glow = grid[idx].bg_glow.max(glow);
                }
            }

            let start_dy = (top_dy + 2).min(dot_h);
            for dy in start_dy..dot_h {
                let depth = (dy - top_dy) as f32 / span;
                let base_density = 0.62 * (1.0 - depth).powf(0.82) + 0.10;
                let w1 = (dx as f32 * 0.15 - dy as f32 * 0.24 - anim_phase * 3.1).sin();
                let w2 = (dx as f32 * 0.09 + dy as f32 * 0.17 - anim_phase * 1.6).cos();
                let wave = 0.5 * (w1 + w2);
                let density = (base_density + wave * 0.14).clamp(0.05, 0.88);
                if BAYER4[dy & 3][dx & 3] < density {
                    let idx = (dy / 4) * w + (dx / 2);
                    if idx < grid.len() {
                        grid[idx].fill_bits |= BRAILLE_BITS[dx & 1][dy & 3];
                        grid[idx].overlap_max = grid[idx].overlap_max.max(ov);
                        grid[idx].env_val_max = grid[idx].env_val_max.max(val_pct);
                        grid[idx].wave_acc += 0.5 + 0.5 * wave;
                        grid[idx].wave_cnt = grid[idx].wave_cnt.saturating_add(1);
                    }
                }
            }
        }

        // Layer 2: Gapless Spectral Dome Curves
        let mut prev_env: Option<usize> = None;
        let mut prev_act: Option<usize> = None;
        let mut prev_sel: Option<usize> = None;
        for dx in 0..dot_w {
            if props.rf_band == WifiRfBandView::All && dx == split_dx {
                prev_env = None;
                prev_act = None;
                prev_sel = None;
                continue;
            }
            let val_pct = env_norm[dx] * 100.0;
            let ov = overlap_arr[dx];
            let cy = env_dy[dx];
            if let Some(py) = prev_env {
                rasterize_rf_gapless(&mut grid, w, h, dx, py, cy, val_pct, ov, 0);
            } else {
                set_rf_curve_dot(&mut grid, w, h, dx, cy, val_pct, ov, 0);
            }
            prev_env = Some(cy);

            if let Some(acy) = active_dy[dx] {
                if let Some(py) = prev_act {
                    rasterize_rf_gapless(&mut grid, w, h, dx, py, acy, val_pct, ov, 1);
                } else {
                    set_rf_curve_dot(&mut grid, w, h, dx, acy, val_pct, ov, 1);
                }
                prev_act = Some(acy);
            } else {
                prev_act = None;
            }

            if let Some(scy) = sel_dy[dx] {
                if let Some(py) = prev_sel {
                    rasterize_rf_gapless(&mut grid, w, h, dx, py, scy, val_pct, ov, 2);
                } else {
                    set_rf_curve_dot(&mut grid, w, h, dx, scy, val_pct, ov, 2);
                }
                prev_sel = Some(scy);
            } else {
                prev_sel = None;
            }
        }

        // Layer 3: Rising RF Shimmer Sparks from AP Peak Domes
        if !props.reduced_motion {
            for (idx, ap) in aps.iter().take(6).enumerate() {
                if ap.signal < 20 {
                    continue;
                }
                let Some(pk_dx) = freq_to_dx(ap.freq_mhz, props.rf_band, split_dx, dot_w, max_56)
                else {
                    continue;
                };
                let pk_dy = pct_to_dy(ap.signal as f32, dot_h);
                for s in 0..2usize {
                    let seed = idx as f32 * 1.37 + s as f32 * 2.4;
                    let speed = 0.55 + s as f32 * 0.25 + (ap.signal as f32 / 100.0) * 0.35;
                    let cycle = (props.phase_secs * speed + seed).rem_euclid(1.0);
                    let rise = 1.2 + cycle * 4.8;
                    let sway = (cycle * TAU + seed).sin() * 1.6;
                    let sx = (pk_dx as f32 + sway).round();
                    let sy = (pk_dy as f32 - rise).round();
                    if sx >= 0.0 && sx < dot_w as f32 && sy >= 0.0 && sy < dot_h as f32 {
                        let energy = (1.0 - cycle).powf(1.4);
                        set_rf_bit(&mut grid, w, h, sx as usize, sy as usize, |c, b| {
                            c.spark_bits |= b;
                            c.spark_energy = c.spark_energy.max(energy);
                        });
                    }
                }
            }
        }
    }

    // Layer 4: Phosphor RF Sweeping Analyzer Beam
    let sweep_speed = if active_scan { 0.85 } else { 0.30 };
    let scan_u = if !props.reduced_motion {
        (props.phase_secs * sweep_speed).rem_euclid(1.24) - 0.12
    } else {
        -10.0
    };
    let scan_cx = if (0.0..=1.0).contains(&scan_u) && w > 1 {
        Some((scan_u * (w - 1) as f32).round() as usize)
    } else {
        None
    };

    let mut scan_peak_cy: Option<usize> = None;

    for cy in 0..h {
        let u_y = if h > 1 {
            1.0 - (cy as f32 / (h - 1) as f32)
        } else {
            0.5
        };
        for cx in 0..w {
            let cell_data = grid[cy * w + cx];
            let u_x = if w > 1 {
                cx as f32 / (w - 1) as f32
            } else {
                1.0
            };

            if Some(cx) == scan_cx && cell_data.env_bits != 0 && scan_peak_cy.is_none() {
                scan_peak_cy = Some(cy);
            }

            let scan_width = if active_scan { 0.20 } else { 0.13 };
            let scan_intensity = if !props.reduced_motion {
                let delta = scan_u - u_x;
                if delta >= 0.0 && delta < scan_width {
                    if delta < 0.03 {
                        1.0
                    } else {
                        ((1.0 - (delta - 0.03) / (scan_width - 0.03)).powf(1.8) * 0.75).max(0.0)
                    }
                } else {
                    0.0
                }
            } else {
                0.0
            };

            let mut bg = panel_bg;
            if can_blend {
                if cell_data.bg_glow > 0.0 {
                    let c = if cell_data.active_bits != 0 {
                        props.palette.success
                    } else if cell_data.overlap_max >= 2 {
                        props.palette.warning
                    } else {
                        props.palette.primary
                    };
                    bg = lerp_rgb(bg, c, cell_data.bg_glow.min(0.12));
                }
                if scan_intensity > 0.0 {
                    let beam_col = if active_scan {
                        props.palette.accent
                    } else {
                        props.palette.primary
                    };
                    bg = lerp_rgb(
                        bg,
                        beam_col,
                        scan_intensity * if active_scan { 0.18 } else { 0.10 },
                    );
                }
            }

            let mut radar_dots = 0u8;
            if Some(cx) == scan_cx && cy % 2 == 0 {
                radar_dots = 0x04;
            }
            let has_curve =
                cell_data.env_bits != 0 || cell_data.active_bits != 0 || cell_data.sel_bits != 0;
            let combined_bits = if has_curve {
                cell_data.env_bits
                    | cell_data.active_bits
                    | cell_data.sel_bits
                    | cell_data.spark_bits
            } else {
                cell_data.fill_bits | cell_data.spark_bits | cell_data.grid_bits | radar_dots
            };

            let x_pos = plot_area.x + cx as u16;
            let y_pos = plot_area.y + cy as u16;
            let Some(buf_cell) = buf.cell_mut((x_pos, y_pos)) else {
                continue;
            };
            if combined_bits == 0 {
                if can_blend && bg != panel_bg {
                    buf_cell.set_bg(bg);
                }
                continue;
            }
            let Some(ch) = char::from_u32(0x2800 + combined_bits as u32) else {
                continue;
            };

            let style = if cell_data.sel_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend && !props.reduced_motion {
                    pulse_color(
                        props.palette.accent,
                        props.palette.secondary,
                        props.phase_secs,
                        1.4,
                    )
                } else {
                    props.palette.accent
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.active_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend && !props.reduced_motion {
                    pulse_color(
                        props.palette.success,
                        props.palette.primary,
                        props.phase_secs,
                        1.0,
                    )
                } else {
                    props.palette.success
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.env_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else {
                    let mut c = if cell_data.overlap_max >= 2 {
                        lerp_rgb(props.palette.warning, props.palette.danger, 0.35)
                    } else {
                        props
                            .palette
                            .signal_color(cell_data.env_val_max.round() as u8)
                    };
                    if scan_intensity > 0.0 && can_blend {
                        c = lerp_rgb(c, Color::Rgb(255, 255, 255), scan_intensity * 0.72);
                    }
                    c
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.spark_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(
                        panel_bg,
                        props.palette.accent,
                        (0.35 + cell_data.spark_energy * 0.65).clamp(0.0, 1.0),
                    )
                } else {
                    props.palette.accent
                };
                Style::default().fg(fg).bg(bg)
            } else if cell_data.fill_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let wave_avg = if cell_data.wave_cnt > 0 {
                        cell_data.wave_acc / cell_data.wave_cnt as f32
                    } else {
                        0.5
                    };
                    let tint = if cell_data.overlap_max >= 2 {
                        props.palette.warning
                    } else {
                        props
                            .palette
                            .signal_color(cell_data.env_val_max.round() as u8)
                    };
                    let intensity = (0.20 + u_y * 0.25 + wave_avg * 0.16 + scan_intensity * 0.24)
                        .clamp(0.15, 0.72);
                    lerp_rgb(panel_bg, tint, intensity)
                } else {
                    props.palette.primary
                };
                let mut st = Style::default().fg(fg).bg(bg);
                if !can_blend {
                    st = st.add_modifier(Modifier::DIM);
                }
                st
            } else if radar_dots != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, props.palette.primary, 0.35)
                } else {
                    props.palette.primary
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::DIM)
            } else {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, props.palette.border, 0.35 + scan_intensity * 0.22)
                } else {
                    props.palette.text_dim
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::DIM)
            };

            buf_cell.set_char(ch).set_style(style);
        }
    }

    if let Some(scx) = scan_cx {
        if let Some(scy) = scan_peak_cy {
            let sx = plot_area.x + scx as u16;
            let sy = plot_area.y + scy as u16;
            if let Some(cell) = buf.cell_mut((sx, sy)) {
                let flare = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    Color::Rgb(255, 255, 255)
                } else {
                    props.palette.accent
                };
                cell.set_fg(flare);
            }
        }
    }

    if !props.wifi.radio_enabled {
        let off_tag = " RADIO OFF · -95dBm ";
        let tw = off_tag.chars().count() as u16;
        if tw + 2 <= plot_area.width {
            let tx = plot_area.x + (plot_area.width.saturating_sub(tw)) / 2;
            let ty = plot_area.y + plot_area.height / 2;
            buf.set_string(
                tx,
                ty,
                off_tag,
                props.palette.badge_style(props.palette.danger),
            );
        }
        return;
    }

    // Layer 5: Active AP Beacon Marker & Selected AP Lock-On Reticle
    if let Some(active_ap) = aps.iter().find(|a| a.in_use) {
        if let Some(dx) = freq_to_dx(active_ap.freq_mhz, props.rf_band, split_dx, dot_w, max_56) {
            let dy = pct_to_dy(active_ap.signal as f32, dot_h);
            let px = plot_area.x + ((dx / 2).min(w - 1)) as u16;
            let py = plot_area.y + ((dy / 4).min(h - 1)) as u16;
            let sym = if ascii { "*" } else { "◉" };
            let col = if props.palette.no_color {
                Color::Reset
            } else if !props.reduced_motion && can_blend {
                pulse_color(
                    props.palette.success,
                    Color::Rgb(255, 255, 255),
                    props.phase_secs,
                    1.2,
                )
            } else {
                props.palette.success
            };
            buf.set_string(
                px,
                py,
                sym,
                Style::default()
                    .fg(col)
                    .bg(panel_bg)
                    .add_modifier(Modifier::BOLD),
            );
        }
    }

    if let Some(sel_ap) = aps.iter().find(|a| a.selected) {
        if let Some(dx) = freq_to_dx(sel_ap.freq_mhz, props.rf_band, split_dx, dot_w, max_56) {
            let cx = (dx / 2).min(w - 1);
            let dy = pct_to_dy(sel_ap.signal as f32, dot_h);
            let cy = (dy / 4).min(h - 1);
            let px = plot_area.x + cx as u16;
            let py = plot_area.y + cy as u16;

            let lock_col = if props.palette.no_color {
                Color::Reset
            } else {
                props.palette.accent
            };
            let line_sym = if ascii { "|" } else { "│" };
            for y in (py + 1)..plot_area.bottom() {
                if let Some(cell) = buf.cell_mut((px, y)) {
                    cell.set_symbol(line_sym)
                        .set_style(Style::default().fg(lock_col).bg(panel_bg));
                }
            }
            buf.set_string(
                px,
                py,
                if ascii { "+" } else { "◈" },
                Style::default()
                    .fg(lock_col)
                    .bg(panel_bg)
                    .add_modifier(Modifier::BOLD),
            );

            if plot_area.width >= 24 && plot_area.height >= 3 {
                let tag = format!(" Ch{} · {}% ", sel_ap.channel, sel_ap.signal);
                let tag_w = tag.chars().count() as u16;
                if tag_w + 2 <= plot_area.width {
                    let tag_x = if px + 2 + tag_w <= plot_area.right() {
                        px + 2
                    } else {
                        px.saturating_sub(tag_w + 1).max(plot_area.x)
                    };
                    let tag_y = if py > plot_area.y { py - 1 } else { py };
                    buf.set_string(
                        tag_x,
                        tag_y,
                        &tag,
                        props.palette.badge_style(props.palette.accent),
                    );
                }
            }
        }
    }
}

fn freq_to_dx(
    freq_mhz: f32,
    rf_band: WifiRfBandView,
    split_dx: usize,
    dot_w: usize,
    max_56: f32,
) -> Option<usize> {
    let is_high = freq_mhz >= 5000.0;
    match rf_band {
        WifiRfBandView::Band24 => {
            if is_high {
                return None;
            }
            let u = ((freq_mhz - 2400.0) / 95.0).clamp(0.0, 1.0);
            Some((u * dot_w.saturating_sub(1) as f32).round() as usize)
        }
        WifiRfBandView::Band56 => {
            if !is_high {
                return None;
            }
            let u = ((freq_mhz - 5160.0) / (max_56 - 5160.0)).clamp(0.0, 1.0);
            Some((u * dot_w.saturating_sub(1) as f32).round() as usize)
        }
        WifiRfBandView::All => {
            if !is_high {
                let u = ((freq_mhz - 2400.0) / 95.0).clamp(0.0, 1.0);
                Some((u * split_dx.saturating_sub(1) as f32).round() as usize)
            } else {
                let right_start = split_dx + 1;
                let right_span = dot_w.saturating_sub(right_start + 1).max(1) as f32;
                let u = ((freq_mhz - 5160.0) / (max_56 - 5160.0)).clamp(0.0, 1.0);
                Some((right_start + (u * right_span).round() as usize).min(dot_w.saturating_sub(1)))
            }
        }
    }
}

fn render_rf_left_axis(area: Rect, plot_area: Rect, buf: &mut Buffer, palette: &ThemePalette) {
    let axis_x = area.x + 4;
    for y in plot_area.y..plot_area.bottom() {
        buf.set_string(axis_x, y, "│", palette.divider_style());
    }
    let ph = plot_area.height;
    let labels: &[(usize, &str)] = if ph >= 5 {
        &[(0, "-40"), (2, "-70"), (4, "-100")]
    } else {
        &[(0, "-40"), (4, "-100")]
    };
    for &(step, txt) in labels {
        let y = plot_area.y + (ph.saturating_sub(1) * step as u16 / 4);
        if y < plot_area.bottom() {
            buf.set_string(area.x, y, format!("{txt:>4}"), palette.dim_style());
            buf.set_string(axis_x, y, "┤", palette.divider_style());
        }
    }
}

fn render_rf_bottom_ruler(
    area: Rect,
    plot_area: Rect,
    buf: &mut Buffer,
    has_left_axis: bool,
    has_6g: bool,
    props: &WifiVisualizerProps<'_>,
    ascii: bool,
) {
    let ruler_y = plot_area.bottom();
    if ruler_y >= area.bottom() {
        return;
    }
    if has_left_axis {
        buf.set_string(area.x + 4, ruler_y, "└", props.palette.divider_style());
    }
    for cx in 0..plot_area.width as usize {
        let ch = if cx.is_multiple_of(6) { "┴" } else { "─" };
        buf.set_string(
            plot_area.x + cx as u16,
            ruler_y,
            ch,
            props.palette.divider_style(),
        );
    }

    let badge = if props.scan_age < 4.0 {
        let dot = if ascii { "*" } else { "◌" };
        format!(" {dot} SCAN ")
    } else {
        let dot = if ascii { "*" } else { "◉" };
        match props.rf_band {
            WifiRfBandView::All => {
                if has_6g {
                    format!(" {dot} RF 2.4/5/6 ")
                } else {
                    format!(" {dot} RF 2.4/5G ")
                }
            }
            WifiRfBandView::Band24 => format!(" {dot} 2.4GHz "),
            WifiRfBandView::Band56 => format!(" {dot} 5/6GHz "),
        }
    };
    let badge_w = badge.chars().count() as u16;
    let badge_x = plot_area.right().saturating_sub(badge_w);

    let pw = plot_area.width;
    if pw >= 22 {
        let max_56 = if has_6g { 6500.0 } else { 5860.0 };
        let labels: Vec<(f32, &str)> = match props.rf_band {
            WifiRfBandView::Band24 => vec![
                ((2412.0 - 2400.0) / 95.0, "Ch1"),
                ((2437.0 - 2400.0) / 95.0, "Ch6"),
                ((2462.0 - 2400.0) / 95.0, "Ch11"),
            ],
            WifiRfBandView::Band56 => {
                let mut v = vec![
                    ((5180.0 - 5160.0) / (max_56 - 5160.0), "36"),
                    ((5320.0 - 5160.0) / (max_56 - 5160.0), "64"),
                    ((5500.0 - 5160.0) / (max_56 - 5160.0), "100"),
                    ((5745.0 - 5160.0) / (max_56 - 5160.0), "149"),
                ];
                if has_6g {
                    v.push(((6135.0 - 5160.0) / (max_56 - 5160.0), "6G"));
                }
                v
            }
            WifiRfBandView::All => {
                let mut v = vec![
                    (0.48 * ((2412.0 - 2400.0) / 95.0), "Ch1"),
                    (0.48 * ((2437.0 - 2400.0) / 95.0), "6"),
                    (0.48 * ((2462.0 - 2400.0) / 95.0), "11"),
                    (0.50 + 0.50 * ((5180.0 - 5160.0) / (max_56 - 5160.0)), "36"),
                    (0.50 + 0.50 * ((5500.0 - 5160.0) / (max_56 - 5160.0)), "100"),
                    (0.50 + 0.50 * ((5745.0 - 5160.0) / (max_56 - 5160.0)), "149"),
                ];
                if has_6g {
                    v.push((0.50 + 0.50 * ((6135.0 - 5160.0) / (max_56 - 5160.0)), "6G"));
                }
                v
            }
        };
        let mut last_end = plot_area.x;
        for (frac, txt) in labels {
            let lx = plot_area.x + ((pw.saturating_sub(1) as f32) * frac).round() as u16;
            let lw = txt.chars().count() as u16;
            if lx >= last_end && lx + lw + 1 < badge_x {
                buf.set_string(lx, ruler_y, txt, props.palette.dim_style());
                last_end = lx + lw + 1;
            }
        }
    }

    if pw >= badge_w + 2 {
        let badge_col = if props.palette.no_color {
            Color::Reset
        } else if props.scan_age < 4.0 {
            pulse_color(
                props.palette.accent,
                props.palette.primary,
                props.phase_secs,
                2.5,
            )
        } else if props.reduced_motion {
            props.palette.primary
        } else {
            pulse_color(
                props.palette.primary,
                props.palette.success,
                props.phase_secs,
                0.8,
            )
        };
        buf.set_string(
            badge_x,
            ruler_y,
            &badge,
            Style::default().fg(badge_col).add_modifier(Modifier::BOLD),
        );
    }
}

// =============================================================================
// Mode B: Rotating Polar RF Proximity Radar
// =============================================================================

#[derive(Clone, Copy, Default)]
struct RadarCell {
    ring_bits: u8,
    wake_bits: u8,
    sweep_bits: u8,
    blip_bits: u8,
    wake_strength: f32,
    blip_flare: f32,
    blip_color_kind: u8, // 0 = normal, 1 = active, 2 = selected
    bg_bloom: f32,
}

fn render_wifi_radar_scope(area: Rect, buf: &mut Buffer, props: &WifiVisualizerProps<'_>) {
    if area.width < 10 || area.height < 3 {
        return;
    }
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let can_blend = can_rgb_blend(props.palette, panel_bg);

    let show_legend = area.width >= 44 && area.height >= 4;
    let legend_w = if show_legend { 17u16 } else { 0 };
    let radar_area = Rect::new(
        area.x,
        area.y,
        area.width.saturating_sub(legend_w),
        area.height,
    );
    let w = radar_area.width as usize;
    let h = radar_area.height as usize;
    let dot_w = w * 2;
    let dot_h = h * 4;
    if dot_w < 6 || dot_h < 6 {
        return;
    }

    let cx_f = (dot_w as f32) * 0.5;
    let cy_f = (dot_h as f32) * 0.5;
    let radius = ((dot_w.min(dot_h) as f32) * 0.45).max(3.0);

    let anim_phase = if props.reduced_motion {
        0.0
    } else {
        props.phase_secs
    };
    let active_scan = props.scan_age < 4.0 && !props.reduced_motion;
    let sweep_speed = if active_scan { 4.2 } else { 1.65 };
    let sweep_rad = (anim_phase * sweep_speed).rem_euclid(TAU);

    let mut grid = vec![RadarCell::default(); w * h];

    // Crosshairs & concentric range rings
    let ring_radii = [radius, radius * 0.66, radius * 0.33];
    for &r in &ring_radii {
        let steps = ((TAU * r) as usize).clamp(24, 180);
        for s in (0..steps).step_by(2) {
            let theta = (s as f32 / steps as f32) * TAU;
            let dx = (cx_f + r * theta.cos()).round() as isize;
            let dy = (cy_f + r * theta.sin()).round() as isize;
            if dx >= 0 && dx < dot_w as isize && dy >= 0 && dy < dot_h as isize {
                set_radar_bit(&mut grid, w, h, dx as usize, dy as usize, |c, b| {
                    c.ring_bits |= b
                });
            }
        }
    }
    let icx = cx_f.round() as usize;
    let icy = cy_f.round() as usize;
    let irad = radius.round() as usize;
    for d in 0..=irad {
        if d.is_multiple_of(2) {
            for (dx, dy) in [
                (icx + d, icy),
                (icx.saturating_sub(d), icy),
                (icx, icy + d),
                (icx, icy.saturating_sub(d)),
            ] {
                if dx < dot_w && dy < dot_h {
                    set_radar_bit(&mut grid, w, h, dx, dy, |c, b| c.ring_bits |= b);
                }
            }
        }
    }

    // Sweep arm & phosphor wake (enabled when radio is ON and !reduced_motion)
    if props.wifi.radio_enabled && !props.reduced_motion {
        for dy in 0..dot_h {
            let ry = dy as f32 - cy_f;
            for dx in 0..dot_w {
                let rx = dx as f32 - cx_f;
                let dist = (rx * rx + ry * ry).sqrt();
                if dist > radius || dist < 0.5 {
                    continue;
                }
                let theta = ry.atan2(rx).rem_euclid(TAU);
                let delta = (sweep_rad - theta).rem_euclid(TAU);
                if delta < 0.08 {
                    let idx = (dy / 4) * w + (dx / 2);
                    if idx < grid.len() {
                        grid[idx].sweep_bits |= BRAILLE_BITS[dx & 1][dy & 3];
                        grid[idx].bg_bloom = grid[idx].bg_bloom.max(0.14);
                    }
                } else if delta < 1.15 {
                    let intensity = (1.0 - delta / 1.15).powf(2.2);
                    let idx = (dy / 4) * w + (dx / 2);
                    if idx < grid.len() {
                        grid[idx].bg_bloom = grid[idx].bg_bloom.max(intensity * 0.11);
                        if BAYER4[dy & 3][dx & 3] < intensity * 0.65 {
                            grid[idx].wake_bits |= BRAILLE_BITS[dx & 1][dy & 3];
                            grid[idx].wake_strength = grid[idx].wake_strength.max(intensity);
                        }
                    }
                }
            }
        }
    }

    // Plot AP blips
    let aps = collect_rf_aps(props);
    let mut blip_overlays: Vec<(usize, usize, u8, bool, bool)> = Vec::new();
    if props.wifi.radio_enabled {
        for ap in aps.iter().take(20) {
            let theta = ap_azimuth_rad(&ap.key);
            let r_norm = 0.15 + (1.0 - (ap.signal as f32 / 100.0)) * 0.78;
            let r_dots = r_norm * radius;
            let bx = (cx_f + r_dots * theta.cos()).round() as isize;
            let by = (cy_f + r_dots * theta.sin()).round() as isize;
            let delta = (sweep_rad - theta).rem_euclid(TAU);
            let flare = if props.reduced_motion {
                0.5
            } else {
                (1.0 - (delta / 1.4).min(1.0)).powf(2.0)
            };
            let kind = if ap.selected {
                2
            } else if ap.in_use {
                1
            } else {
                0
            };
            let span = if kind > 0 { 1isize } else { 0 };
            for oy in -span..=span {
                for ox in -span..=span {
                    let px = bx + ox;
                    let py = by + oy;
                    if px >= 0 && px < dot_w as isize && py >= 0 && py < dot_h as isize {
                        set_radar_bit(&mut grid, w, h, px as usize, py as usize, |c, b| {
                            c.blip_bits |= b;
                            c.blip_flare = c.blip_flare.max(flare);
                            c.blip_color_kind = c.blip_color_kind.max(kind);
                        });
                    }
                }
            }
            if bx >= 0 && bx < dot_w as isize && by >= 0 && by < dot_h as isize && kind > 0 {
                blip_overlays.push((
                    (bx as usize / 2).min(w - 1),
                    (by as usize / 4).min(h - 1),
                    ap.signal,
                    ap.in_use,
                    ap.selected,
                ));
            }
        }
    }

    for cy in 0..h {
        for cx in 0..w {
            let cell_data = grid[cy * w + cx];
            let mut bg = panel_bg;
            if can_blend && cell_data.bg_bloom > 0.0 {
                let bloom_col = if active_scan {
                    props.palette.accent
                } else {
                    props.palette.primary
                };
                bg = lerp_rgb(bg, bloom_col, cell_data.bg_bloom.min(0.14));
            }

            let combined = cell_data.blip_bits
                | cell_data.sweep_bits
                | cell_data.wake_bits
                | cell_data.ring_bits;
            let x_pos = radar_area.x + cx as u16;
            let y_pos = radar_area.y + cy as u16;
            let Some(buf_cell) = buf.cell_mut((x_pos, y_pos)) else {
                continue;
            };
            if combined == 0 {
                if can_blend && bg != panel_bg {
                    buf_cell.set_bg(bg);
                }
                continue;
            }
            let Some(ch) = char::from_u32(0x2800 + combined as u32) else {
                continue;
            };

            let style = if cell_data.blip_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else {
                    let base = match cell_data.blip_color_kind {
                        2 => props.palette.accent,
                        1 => props.palette.success,
                        _ => props.palette.primary,
                    };
                    if can_blend && cell_data.blip_flare > 0.1 {
                        lerp_rgb(base, Color::Rgb(255, 255, 255), cell_data.blip_flare * 0.78)
                    } else {
                        base
                    }
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.sweep_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if active_scan {
                    props.palette.accent
                } else {
                    props.palette.primary
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.wake_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(
                        panel_bg,
                        props.palette.primary,
                        0.22 + cell_data.wake_strength * 0.50,
                    )
                } else {
                    props.palette.primary
                };
                Style::default().fg(fg).bg(bg)
            } else {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, props.palette.border, 0.42)
                } else {
                    props.palette.text_dim
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::DIM)
            };
            buf_cell.set_char(ch).set_style(style);
        }
    }

    // Center hub + active/selected crisp overlays
    let hub_x = radar_area.x + (icx / 2).min(w - 1) as u16;
    let hub_y = radar_area.y + (icy / 4).min(h - 1) as u16;
    buf.set_string(
        hub_x,
        hub_y,
        if ascii { "+" } else { "⊕" },
        Style::default()
            .fg(if props.palette.no_color {
                Color::Reset
            } else {
                props.palette.primary
            })
            .bg(panel_bg),
    );

    for (bcx, bcy, _sig, in_use, selected) in blip_overlays {
        let bx = radar_area.x + bcx as u16;
        let by = radar_area.y + bcy as u16;
        let (sym, col) = if selected {
            (if ascii { "*" } else { "◈" }, props.palette.accent)
        } else if in_use {
            (if ascii { "o" } else { "◉" }, props.palette.success)
        } else {
            continue;
        };
        buf.set_string(
            bx,
            by,
            sym,
            Style::default()
                .fg(if props.palette.no_color {
                    Color::Reset
                } else {
                    col
                })
                .bg(panel_bg)
                .add_modifier(Modifier::BOLD),
        );
    }

    if show_legend {
        let lx = radar_area.right();
        let target_ap = aps
            .iter()
            .find(|a| a.selected)
            .or_else(|| aps.iter().find(|a| a.in_use));
        let hdr = if active_scan {
            if ascii {
                "* SCANNING"
            } else {
                "◌ SCANNING"
            }
        } else {
            if ascii {
                "* RF RADAR"
            } else {
                "◉ RF RADAR"
            }
        };
        buf.set_string(
            lx,
            area.y,
            hdr,
            Style::default()
                .fg(if props.palette.no_color {
                    Color::Reset
                } else if active_scan {
                    props.palette.accent
                } else {
                    props.palette.primary
                })
                .add_modifier(Modifier::BOLD),
        );
        if let Some(ap) = target_ap {
            if area.height >= 3 {
                buf.set_string(
                    lx,
                    area.y + 1,
                    truncate_chars(&ap.ssid, legend_w as usize),
                    props.palette.text_style().add_modifier(Modifier::BOLD),
                );
                buf.set_string(
                    lx,
                    area.y + 2,
                    format!("Ch{} {}dBm", ap.channel, signal_to_dbm(ap.signal)),
                    Style::default().fg(if props.palette.no_color {
                        Color::Reset
                    } else {
                        props.palette.accent
                    }),
                );
            }
            if area.height >= 4 {
                buf.set_string(
                    lx,
                    area.y + 3,
                    format!("{} APs vis", aps.len()),
                    props.palette.dim_style(),
                );
            }
        } else if area.height >= 2 {
            buf.set_string(
                lx,
                area.y + 1,
                if props.wifi.radio_enabled {
                    format!("{} APs vis", aps.len())
                } else {
                    "Radio OFF".into()
                },
                props.palette.dim_style(),
            );
        }
    }
}

fn pct_to_dy(pct: f32, dot_h: usize) -> usize {
    let norm = pct.clamp(0.0, 100.0) / 100.0;
    let dy = ((1.0 - norm) * dot_h.saturating_sub(1) as f32).round() as usize;
    dy.min(dot_h.saturating_sub(1))
}

fn set_rf_bit(
    grid: &mut [RfCell],
    w: usize,
    h: usize,
    dx: usize,
    dy: usize,
    f: impl FnOnce(&mut RfCell, u8),
) {
    let cx = dx / 2;
    let cy = dy / 4;
    if cx < w && cy < h {
        f(&mut grid[cy * w + cx], BRAILLE_BITS[dx & 1][dy & 3]);
    }
}

#[allow(clippy::too_many_arguments)]
fn set_rf_curve_dot(
    grid: &mut [RfCell],
    w: usize,
    h: usize,
    dx: usize,
    dy: usize,
    val_pct: f32,
    overlap: u8,
    kind: u8,
) {
    set_rf_bit(grid, w, h, dx, dy, |c, b| {
        match kind {
            1 => c.active_bits |= b,
            2 => c.sel_bits |= b,
            _ => c.env_bits |= b,
        }
        c.env_val_max = c.env_val_max.max(val_pct);
        c.overlap_max = c.overlap_max.max(overlap);
    });
}

#[allow(clippy::too_many_arguments)]
fn rasterize_rf_gapless(
    grid: &mut [RfCell],
    w: usize,
    h: usize,
    dx: usize,
    py: usize,
    cy: usize,
    val_pct: f32,
    overlap: u8,
    kind: u8,
) {
    let diff = py.abs_diff(cy);
    if diff <= 1 {
        set_rf_curve_dot(grid, w, h, dx, cy, val_pct, overlap, kind);
        return;
    }
    let mid = (py + cy) / 2;
    let prev_x = dx.saturating_sub(1);
    for y in py.min(mid)..=py.max(mid) {
        set_rf_curve_dot(grid, w, h, prev_x, y, val_pct, overlap, kind);
    }
    for y in mid.min(cy)..=mid.max(cy) {
        set_rf_curve_dot(grid, w, h, dx, y, val_pct, overlap, kind);
    }
}

fn set_radar_bit(
    grid: &mut [RadarCell],
    w: usize,
    h: usize,
    dx: usize,
    dy: usize,
    f: impl FnOnce(&mut RadarCell, u8),
) {
    let cx = dx / 2;
    let cy = dy / 4;
    if cx < w && cy < h {
        f(&mut grid[cy * w + cx], BRAILLE_BITS[dx & 1][dy & 3]);
    }
}
