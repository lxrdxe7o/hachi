use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

use crate::telemetry::HistoryFrame;
use crate::ui::animation::{format_rate_compact, lerp_rgb, pulse_color};
use crate::ui::icons::GlyphMode;
use crate::ui::telemetry_graph::{can_rgb_blend, compute_ema_bounded, MonotoneSpline};
use crate::ui::theme::ThemePalette;

const HISTORY_WINDOW: f32 = 90.0;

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

const RATE_CEILING_STEPS: [f32; 18] = [
    4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0, 512.0, 1024.0, 2048.0, 5120.0, 10240.0, 25600.0,
    51200.0, 102400.0, 256000.0, 512000.0, 1048576.0,
];

const POWER_CEILING_STEPS: [f32; 8] = [15.0, 25.0, 40.0, 65.0, 100.0, 140.0, 200.0, 300.0];

/// Selectable oscilloscope modes for System Tab Panel 2 (`Memory, Power Recorder & Net`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemNetGraphMode {
    #[default]
    NetMirror,
    PowerRam,
    TriSync,
}

impl MemNetGraphMode {
    pub fn next(self) -> Self {
        match self {
            Self::NetMirror => Self::PowerRam,
            Self::PowerRam => Self::TriSync,
            Self::TriSync => Self::NetMirror,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::NetMirror => Self::TriSync,
            Self::PowerRam => Self::NetMirror,
            Self::TriSync => Self::PowerRam,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::NetMirror => "NET",
            Self::PowerRam => "PWR+RAM",
            Self::TriSync => "TRI-SYN",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::NetMirror => "Net Mirror",
            Self::PowerRam => "Power & RAM",
            Self::TriSync => "Tri-Sync",
        }
    }
}

/// Rendering parameters for Panel 2's multi-mode animated Braille oscilloscope.
pub struct MemNetGraphProps<'a> {
    pub mem_history: &'a VecDeque<f32>,
    pub swap_history: &'a VecDeque<f32>,
    pub power_history: &'a VecDeque<f32>,
    pub net_rx_history: &'a VecDeque<f32>,
    pub net_tx_history: &'a VecDeque<f32>,
    pub mem_live: f32,
    pub swap_live: f32,
    pub power_live: f32,
    pub net_rx_live: f32,
    pub net_tx_live: f32,
    pub mode: MemNetGraphMode,
    pub log_scale: bool,
    pub sample_pulse_age: f32,
    pub scrub_frame: Option<HistoryFrame>,
    pub focused: bool,
    pub zoomed: bool,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub glyph_mode: GlyphMode,
    pub palette: &'a ThemePalette,
}

/// Snap a peak throughput (KB/s) up to a clean engineering ceiling with 12% headroom.
pub(crate) fn nice_rate_ceiling(max_kbs: f32) -> f32 {
    if !max_kbs.is_finite() || max_kbs <= 0.0 {
        return RATE_CEILING_STEPS[0];
    }
    let target = max_kbs * 1.12;
    RATE_CEILING_STEPS
        .iter()
        .copied()
        .find(|&step| step >= target)
        .unwrap_or_else(|| target.max(*RATE_CEILING_STEPS.last().unwrap_or(&1048576.0)))
}

/// Snap a peak wattage (W) up to a clean power ceiling with 15% headroom.
pub(crate) fn nice_power_ceiling(max_w: f32) -> f32 {
    if !max_w.is_finite() || max_w <= 0.0 {
        return POWER_CEILING_STEPS[0];
    }
    let target = max_w * 1.15;
    POWER_CEILING_STEPS
        .iter()
        .copied()
        .find(|&step| step >= target)
        .unwrap_or_else(|| target.max(*POWER_CEILING_STEPS.last().unwrap_or(&300.0)))
}

/// Map throughput `kbs` onto `[0.0, 1.0]` in either linear or smooth symlog scale.
pub(crate) fn map_rate_norm(kbs: f32, ceil_kbs: f32, log_scale: bool) -> f32 {
    let ceil = if ceil_kbs.is_finite() && ceil_kbs > 0.0 {
        ceil_kbs
    } else {
        RATE_CEILING_STEPS[0]
    };
    let val = if kbs.is_finite() && kbs > 0.0 {
        kbs.min(ceil)
    } else {
        0.0
    };
    if !log_scale {
        return (val / ceil).clamp(0.0, 1.0);
    }
    let knee = (ceil / 128.0).clamp(0.5, 16.0);
    let denom = (1.0 + ceil / knee).ln();
    if denom <= 1e-6 {
        0.0
    } else {
        ((1.0 + val / knee).ln() / denom).clamp(0.0, 1.0)
    }
}

/// Exact inverse of `map_rate_norm` for calibrated axis tick labels.
pub(crate) fn invert_rate_norm(norm: f32, ceil_kbs: f32, log_scale: bool) -> f32 {
    let ceil = if ceil_kbs.is_finite() && ceil_kbs > 0.0 {
        ceil_kbs
    } else {
        RATE_CEILING_STEPS[0]
    };
    let n = if norm.is_finite() {
        norm.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if !log_scale {
        return n * ceil;
    }
    let knee = (ceil / 128.0).clamp(0.5, 16.0);
    let denom = (1.0 + ceil / knee).ln();
    if denom <= 1e-6 {
        0.0
    } else {
        (knee * ((n * denom).exp() - 1.0)).clamp(0.0, ceil)
    }
}

/// Draw a 1-row multi-segment animated memory gauge:
/// App Used (1/8th sub-cell blocks + plasma shimmer) | Reclaimable Cache (`▒`) | Free track + peak watermark.
#[allow(clippy::too_many_arguments)]
pub fn draw_segmented_memory_bar(
    buf: &mut Buffer,
    area: Rect,
    used_ratio: f32,
    cache_ratio: f32,
    peak_ratio: f32,
    bg_color: Color,
    phase_secs: f32,
    reduced_motion: bool,
    ascii: bool,
    palette: &ThemePalette,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    const FRACS: [&str; 8] = [" ", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];

    let used = if used_ratio.is_finite() {
        used_ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cache = if cache_ratio.is_finite() {
        cache_ratio.clamp(0.0, (1.0 - used).max(0.0))
    } else {
        0.0
    };
    let peak = if peak_ratio.is_finite() {
        peak_ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let w = area.width as usize;
    let total_used_eighths = (used * w as f32 * 8.0).round() as usize;
    let used_full = total_used_eighths / 8;
    let used_rem = total_used_eighths % 8;
    let cache_start = if used_rem > 0 {
        used_full + 1
    } else {
        used_full
    };
    let cache_end = (((used + cache).clamp(0.0, 1.0) * w as f32).round() as usize).min(w);

    let can_blend = can_rgb_blend(palette, bg_color);
    let end_color = if used >= 0.85 {
        palette.danger
    } else if used >= 0.65 {
        palette.warning
    } else {
        palette.accent
    };
    let edge_col = if used_rem > 0 {
        Some(used_full)
    } else if used_full > 0 {
        Some(used_full - 1)
    } else {
        None
    };

    let q1 = w / 4;
    let q2 = w / 2;
    let q3 = (w * 3) / 4;

    for col in 0..w {
        let x = area.x + col as u16;
        let t = if w > 1 {
            col as f32 / (w - 1) as f32
        } else {
            0.0
        };
        let Some(cell) = buf.cell_mut((x, area.y)) else {
            continue;
        };

        if col < used_full || (col == used_full && used_rem > 0) {
            let sym = if ascii {
                "#"
            } else if col < used_full {
                "█"
            } else {
                FRACS[used_rem]
            };
            let fg = if palette.no_color {
                Color::Reset
            } else {
                let mut c = lerp_rgb(palette.primary, end_color, t);
                if !reduced_motion && can_blend {
                    let w1 = (t * 7.0 - phase_secs * 3.4).sin();
                    let w2 = (t * 13.0 + phase_secs * 1.9).cos();
                    let wave = 0.65 * w1 + 0.35 * w2;
                    if wave > 0.45 {
                        let glow = ((wave - 0.45) / 0.55).clamp(0.0, 1.0) * 0.42;
                        c = lerp_rgb(c, Color::Rgb(255, 255, 255), glow);
                    }
                    if edge_col == Some(col) {
                        let pulse = 0.25 + 0.25 * (phase_secs * 3.2).sin().abs();
                        c = lerp_rgb(c, Color::Rgb(255, 255, 255), pulse);
                    }
                }
                c
            };
            let mut st = Style::default().fg(fg).bg(bg_color);
            if palette.no_color {
                st = st.add_modifier(Modifier::BOLD);
            }
            cell.set_symbol(sym).set_style(st);
        } else if col >= cache_start && col < cache_end {
            let sym = if ascii { "=" } else { "▒" };
            let fg = if palette.no_color {
                Color::Reset
            } else if can_blend {
                let wave = if reduced_motion {
                    0.42
                } else {
                    0.36 + 0.16 * (t * 5.0 + phase_secs * 1.7).sin()
                };
                lerp_rgb(bg_color, palette.balanced, wave)
            } else {
                palette.balanced
            };
            cell.set_symbol(sym)
                .set_style(Style::default().fg(fg).bg(bg_color));
        } else {
            let is_notch = w >= 12 && (col == q1 || col == q2 || col == q3);
            let sym = if ascii {
                if is_notch {
                    "+"
                } else {
                    "-"
                }
            } else if is_notch {
                "┼"
            } else {
                "─"
            };
            let fg = if palette.no_color {
                Color::Reset
            } else {
                palette.text_dim
            };
            cell.set_symbol(sym).set_style(
                Style::default()
                    .fg(fg)
                    .bg(bg_color)
                    .add_modifier(Modifier::DIM),
            );
        }
    }

    if peak > used + 0.02 && w >= 4 {
        let px = ((peak * (w - 1) as f32).round() as usize).min(w - 1);
        let x = area.x + px as u16;
        if let Some(cell) = buf.cell_mut((x, area.y)) {
            let fg = if palette.no_color {
                Color::Reset
            } else if !reduced_motion && can_blend {
                pulse_color(palette.accent, Color::Rgb(255, 255, 255), phase_secs, 1.4)
            } else {
                palette.accent
            };
            cell.set_symbol(if ascii { "|" } else { "▕" })
                .set_style(Style::default().fg(fg).bg(bg_color));
        }
    }
}

/// Render Panel 2's multi-mode animated Braille oscilloscope.
pub fn render_mem_net_scope(area: Rect, buf: &mut Buffer, props: &MemNetGraphProps<'_>) {
    if area.width < 10 || area.height < 2 {
        return;
    }

    let panel_bg = props.palette.panel_bg(props.focused, false);
    buf.set_style(area, Style::default().bg(panel_bg));

    match props.mode {
        MemNetGraphMode::NetMirror => render_net_mirror_band(area, buf, props, true),
        MemNetGraphMode::PowerRam => render_power_ram_band(area, buf, props, true),
        MemNetGraphMode::TriSync => {
            if area.height >= 8 {
                let show_ruler = area.width >= 26;
                let ruler_h = if show_ruler { 1u16 } else { 0 };
                let usable_h = area.height.saturating_sub(ruler_h);
                let top_h = usable_h.div_ceil(2);
                let bot_h = usable_h.saturating_sub(top_h);
                let top_area = Rect::new(area.x, area.y, area.width, top_h);
                let bot_area = Rect::new(area.x, area.y + top_h, area.width, bot_h);

                render_net_mirror_band(top_area, buf, props, false);
                if bot_h >= 3 {
                    render_power_ram_band(bot_area, buf, props, false);
                }
                if show_ruler {
                    let frame = compute_frame_geometry(area, false);
                    let ruler_y = area.bottom() - 1;
                    render_shared_bottom_ruler(
                        frame.plot_area,
                        ruler_y,
                        buf,
                        frame.has_left_axis,
                        frame.has_right_axis,
                        frame.left_axis_x,
                        props,
                    );
                }
            } else {
                let net_idle = props.net_rx_live < 0.5
                    && props.net_tx_live < 0.5
                    && props
                        .net_rx_history
                        .iter()
                        .chain(props.net_tx_history.iter())
                        .all(|&v| v < 0.5);
                let has_pwr =
                    props.power_live > 0.1 || props.power_history.iter().any(|&v| v > 0.1);
                if net_idle && has_pwr {
                    render_power_ram_band(area, buf, props, true);
                } else {
                    render_net_mirror_band(area, buf, props, true);
                }
            }
        }
    }
}

struct FrameGeometry {
    plot_area: Rect,
    has_left_axis: bool,
    has_right_axis: bool,
    has_bottom_ruler: bool,
    left_axis_x: u16,
}

fn compute_frame_geometry(area: Rect, allow_bottom_ruler: bool) -> FrameGeometry {
    let mut has_left_axis = area.width >= 30;
    let mut has_right_axis = area.width >= 44;
    let mut has_bottom_ruler = allow_bottom_ruler && area.height >= 5;

    let mut left_w = if has_left_axis { 6u16 } else { 0 };
    let mut right_w = if has_right_axis { 5u16 } else { 0 };
    let mut bottom_h = if has_bottom_ruler { 1u16 } else { 0 };

    let mut plot_area = Rect::new(
        area.x + left_w,
        area.y,
        area.width.saturating_sub(left_w + right_w),
        area.height.saturating_sub(bottom_h),
    );
    if plot_area.width < 6 || plot_area.height < 2 {
        has_left_axis = false;
        has_right_axis = false;
        has_bottom_ruler = false;
        left_w = 0;
        right_w = 0;
        bottom_h = 0;
        plot_area = area;
    }
    let _ = (right_w, bottom_h);
    FrameGeometry {
        plot_area,
        has_left_axis,
        has_right_axis,
        has_bottom_ruler,
        left_axis_x: area.x + left_w.saturating_sub(1),
    }
}

// =============================================================================
// Mode 1: Mirrored Bidirectional RX↑ / TX↓ Cybernetic Braille Oscilloscope
// =============================================================================

#[derive(Clone, Copy, Default)]
struct NetCell {
    grid_bits: u8,
    horizon_bits: u8,
    standby_bits: u8,
    rx_fill_bits: u8,
    tx_fill_bits: u8,
    rx_ema_bits: u8,
    tx_ema_bits: u8,
    rx_bits: u8,
    tx_bits: u8,
    spark_bits: u8,
    rx_norm_max: f32,
    tx_norm_max: f32,
    rx_wave_acc: f32,
    rx_wave_cnt: u8,
    tx_wave_acc: f32,
    tx_wave_cnt: u8,
    spark_energy: f32,
    spark_is_tx: bool,
    bg_glow_rx: f32,
    bg_glow_tx: f32,
}

#[derive(Clone, Copy)]
struct PeakPoint {
    dx: usize,
    dy: usize,
    norm: f32,
    raw_val: f32,
}

fn render_net_mirror_band(
    area: Rect,
    buf: &mut Buffer,
    props: &MemNetGraphProps<'_>,
    allow_ruler: bool,
) {
    if area.width < 10 || area.height < 2 {
        return;
    }
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let can_blend = can_rgb_blend(props.palette, panel_bg);
    let frame = compute_frame_geometry(area, allow_ruler);
    let plot_area = frame.plot_area;

    let mut rx_raw = sanitize_nonneg_vec(props.net_rx_history);
    let mut tx_raw = sanitize_nonneg_vec(props.net_tx_history);
    let rx_live = sanitize_nonneg(props.net_rx_live);
    let tx_live = sanitize_nonneg(props.net_tx_live);

    if props.scrub_frame.is_none() {
        if let Some(last) = rx_raw.last_mut() {
            *last = rx_live;
        }
        if let Some(last) = tx_raw.last_mut() {
            *last = tx_live;
        }
    }

    let rx_peak_kbs = rx_raw
        .iter()
        .copied()
        .chain(std::iter::once(rx_live))
        .chain(props.scrub_frame.map(|f| sanitize_nonneg(f.net_rx)))
        .fold(0.0f32, f32::max);
    let tx_peak_kbs = tx_raw
        .iter()
        .copied()
        .chain(std::iter::once(tx_live))
        .chain(props.scrub_frame.map(|f| sanitize_nonneg(f.net_tx)))
        .fold(0.0f32, f32::max);

    let rx_ceil = nice_rate_ceiling(rx_peak_kbs);
    let tx_ceil = nice_rate_ceiling(tx_peak_kbs);

    let rx_norms: Vec<f32> = rx_raw
        .iter()
        .map(|&v| map_rate_norm(v, rx_ceil, props.log_scale))
        .collect();
    let tx_norms: Vec<f32> = tx_raw
        .iter()
        .map(|&v| map_rate_norm(v, tx_ceil, props.log_scale))
        .collect();
    let rx_live_norm = map_rate_norm(rx_live, rx_ceil, props.log_scale);
    let tx_live_norm = map_rate_norm(tx_live, tx_ceil, props.log_scale);

    let (rx_disp_norm, tx_disp_norm) = if let Some(sf) = props.scrub_frame {
        (
            map_rate_norm(sf.net_rx, rx_ceil, props.log_scale),
            map_rate_norm(sf.net_tx, tx_ceil, props.log_scale),
        )
    } else {
        (rx_live_norm, tx_live_norm)
    };

    let w = plot_area.width as usize;
    let h = plot_area.height as usize;
    let dot_w = w * 2;
    let dot_h = h * 4;
    if dot_w < 2 || dot_h < 4 {
        return;
    }
    let center_dy = dot_h / 2;
    let center_row = (center_dy / 4).min(h.saturating_sub(1));

    if frame.has_left_axis {
        render_net_left_axis(
            area,
            plot_area,
            frame.left_axis_x,
            buf,
            rx_ceil,
            tx_ceil,
            center_row,
            rx_disp_norm,
            tx_disp_norm,
            props.log_scale,
            ascii,
            props.palette,
        );
    }
    if frame.has_right_axis {
        render_net_right_axis(
            plot_area,
            buf,
            center_row,
            rx_disp_norm,
            tx_disp_norm,
            ascii,
            props.palette,
        );
    }
    if frame.has_bottom_ruler {
        let ruler_y = plot_area.bottom();
        render_shared_bottom_ruler(
            plot_area,
            ruler_y,
            buf,
            frame.has_left_axis,
            frame.has_right_axis,
            frame.left_axis_x,
            props,
        );
    }

    let rx_spline = MonotoneSpline::with_bounds(&rx_norms, 0.0, 1.0);
    let tx_spline = MonotoneSpline::with_bounds(&tx_norms, 0.0, 1.0);
    let rx_ema_pts = compute_ema_bounded(&rx_norms, 0.25, 0.0, 1.0);
    let tx_ema_pts = compute_ema_bounded(&tx_norms, 0.25, 0.0, 1.0);
    let rx_ema_spline = MonotoneSpline::with_bounds(&rx_ema_pts, 0.0, 1.0);
    let tx_ema_spline = MonotoneSpline::with_bounds(&tx_ema_pts, 0.0, 1.0);

    let max_tx = HISTORY_WINDOW - 1.0;
    let rx_start_tx = HISTORY_WINDOW - rx_norms.len() as f32;
    let tx_start_tx = HISTORY_WINDOW - tx_norms.len() as f32;

    let mut rx_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut rx_norm_arr: Vec<Option<f32>> = vec![None; dot_w];
    let mut tx_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut tx_norm_arr: Vec<Option<f32>> = vec![None; dot_w];
    let mut rx_ema_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut tx_ema_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut data_start_dx: Option<usize> = None;

    for dx in 0..dot_w {
        let tx_pos = if dot_w > 1 {
            (dx as f32 / (dot_w - 1) as f32) * max_tx
        } else {
            max_tx
        };

        if rx_norms.len() >= 2 && tx_pos >= rx_start_tx {
            if data_start_dx.is_none() {
                data_start_dx = Some(dx);
            }
            let n = rx_spline.eval(tx_pos - rx_start_tx);
            rx_norm_arr[dx] = Some(n);
            rx_dy[dx] = Some(rx_norm_to_dy(n, center_dy));
            let en = rx_ema_spline.eval(tx_pos - rx_start_tx);
            rx_ema_dy[dx] = Some(rx_norm_to_dy(en, center_dy));
        } else if rx_norms.len() == 1 && dx + 2 >= dot_w {
            if data_start_dx.is_none() {
                data_start_dx = Some(dx);
            }
            let n = rx_norms[0];
            rx_norm_arr[dx] = Some(n);
            rx_dy[dx] = Some(rx_norm_to_dy(n, center_dy));
            rx_ema_dy[dx] = rx_dy[dx];
        } else if rx_norms.is_empty() && props.scrub_frame.is_none() && dx + 2 >= dot_w {
            rx_norm_arr[dx] = Some(rx_live_norm);
            rx_dy[dx] = Some(rx_norm_to_dy(rx_live_norm, center_dy));
        }

        if tx_norms.len() >= 2 && tx_pos >= tx_start_tx {
            if data_start_dx.is_none() {
                data_start_dx = Some(dx);
            }
            let n = tx_spline.eval(tx_pos - tx_start_tx);
            tx_norm_arr[dx] = Some(n);
            tx_dy[dx] = Some(tx_norm_to_dy(n, center_dy, dot_h));
            let en = tx_ema_spline.eval(tx_pos - tx_start_tx);
            tx_ema_dy[dx] = Some(tx_norm_to_dy(en, center_dy, dot_h));
        } else if tx_norms.len() == 1 && dx + 2 >= dot_w {
            let n = tx_norms[0];
            tx_norm_arr[dx] = Some(n);
            tx_dy[dx] = Some(tx_norm_to_dy(n, center_dy, dot_h));
            tx_ema_dy[dx] = tx_dy[dx];
        } else if tx_norms.is_empty() && props.scrub_frame.is_none() && dx + 2 >= dot_w {
            tx_norm_arr[dx] = Some(tx_live_norm);
            tx_dy[dx] = Some(tx_norm_to_dy(tx_live_norm, center_dy, dot_h));
        }
    }

    let scrub_cx = props.scrub_frame.map(|sf| {
        let scrub_tx = (max_tx - sf.secs_ago as f32).clamp(0.0, max_tx);
        let s_dx = ((scrub_tx / max_tx) * dot_w.saturating_sub(1) as f32).round() as usize;
        (s_dx / 2).min(w.saturating_sub(1))
    });

    let mut grid = vec![NetCell::default(); w * h];
    let anim_phase = if props.reduced_motion {
        0.0
    } else {
        props.phase_secs
    };

    // Layer 0: Micro-grid, 0 B/s center horizon bus, & standby dual carrier
    let upper_mid_dy = center_dy / 2;
    let lower_mid_dy = center_dy + (dot_h.saturating_sub(1 + center_dy)) / 2;
    for gy in [upper_mid_dy, lower_mid_dy] {
        for dx in (0..dot_w).step_by(6) {
            set_net_bit(&mut grid, w, h, dx, gy, |c, b| c.grid_bits |= b);
        }
    }
    for guide_tx in [30.0f32, 60.0] {
        let gx = ((guide_tx / max_tx) * dot_w.saturating_sub(1) as f32).round() as usize;
        for dy in (0..dot_h).step_by(4) {
            set_net_bit(&mut grid, w, h, gx, dy, |c, b| c.grid_bits |= b);
        }
    }

    for dx in 0..dot_w {
        set_net_bit(&mut grid, w, h, dx, center_dy, |c, b| c.horizon_bits |= b);
    }

    let carrier_limit = match data_start_dx {
        Some(start_dx) => start_dx.saturating_sub(2),
        None => dot_w,
    };
    if carrier_limit >= 4 {
        for dx in (0..carrier_limit).step_by(2) {
            let amp = (center_dy as f32 * 0.18).max(1.2);
            let wave = (dx as f32 * 0.12 - anim_phase * 2.2).sin()
                * (dx as f32 * 0.05 + anim_phase * 0.7).cos();
            let up_dy = (center_dy as f32 - (amp * (0.4 + 0.6 * wave.abs())))
                .round()
                .clamp(0.0, center_dy as f32) as usize;
            let dn_dy = (center_dy as f32 + (amp * (0.4 + 0.6 * wave.abs())))
                .round()
                .clamp(center_dy as f32, dot_h.saturating_sub(1) as f32)
                as usize;
            set_net_bit(&mut grid, w, h, dx, up_dy, |c, b| c.standby_bits |= b);
            set_net_bit(&mut grid, w, h, dx, dn_dy, |c, b| c.standby_bits |= b);
        }
        if let Some(start_dx) = data_start_dx {
            if start_dx > 0 {
                for dy in (0..dot_h).step_by(3) {
                    set_net_bit(&mut grid, w, h, start_dx - 1, dy, |c, b| c.grid_bits |= b);
                }
            }
        }
    }

    // Layer 1: Mirrored Bayer 4x4 Liquid Plasma Fills (RX upward, TX downward)
    for (dx, maybe_top) in rx_dy.iter().enumerate() {
        let Some(top_dy) = *maybe_top else {
            continue;
        };
        if top_dy >= center_dy {
            continue;
        }
        let span = (center_dy - top_dy).max(1) as f32;
        for off in 0..=4usize {
            let dy = top_dy + off;
            if dy >= center_dy {
                break;
            }
            let glow = (1.0 - off as f32 / 5.0) * 0.12;
            let idx = (dy / 4) * w + (dx / 2);
            if idx < grid.len() {
                grid[idx].bg_glow_rx = grid[idx].bg_glow_rx.max(glow);
            }
        }
        let start_dy = (top_dy + 2).min(center_dy);
        for dy in start_dy..center_dy {
            let depth = (dy - top_dy) as f32 / span;
            let base_density = 0.64 * (1.0 - depth).powf(0.82) + 0.10;
            let w1 = (dx as f32 * 0.14 - dy as f32 * 0.22 - anim_phase * 3.0).sin();
            let w2 = (dx as f32 * 0.08 + dy as f32 * 0.18 - anim_phase * 1.7).cos();
            let wave = 0.5 * (w1 + w2);
            let density = (base_density + wave * 0.14).clamp(0.05, 0.88);
            if BAYER4[dy & 3][dx & 3] < density {
                let idx = (dy / 4) * w + (dx / 2);
                if idx < grid.len() {
                    grid[idx].rx_fill_bits |= BRAILLE_BITS[dx & 1][dy & 3];
                    grid[idx].rx_wave_acc += 0.5 + 0.5 * wave;
                    grid[idx].rx_wave_cnt = grid[idx].rx_wave_cnt.saturating_add(1);
                }
            }
        }
    }

    for (dx, maybe_bot) in tx_dy.iter().enumerate() {
        let Some(bot_dy) = *maybe_bot else {
            continue;
        };
        if bot_dy <= center_dy {
            continue;
        }
        let span = (bot_dy - center_dy).max(1) as f32;
        for off in 0..=4usize {
            let dy = bot_dy.saturating_sub(off);
            if dy <= center_dy {
                break;
            }
            let glow = (1.0 - off as f32 / 5.0) * 0.12;
            let idx = (dy / 4) * w + (dx / 2);
            if idx < grid.len() {
                grid[idx].bg_glow_tx = grid[idx].bg_glow_tx.max(glow);
            }
        }
        let end_dy = bot_dy.saturating_sub(1);
        for dy in (center_dy + 1)..end_dy {
            let depth = (bot_dy - dy) as f32 / span;
            let base_density = 0.62 * (1.0 - depth).powf(0.85) + 0.10;
            let w1 = (dx as f32 * 0.13 + dy as f32 * 0.24 - anim_phase * 2.5).sin();
            let w2 = (dx as f32 * 0.09 - dy as f32 * 0.17 + anim_phase * 1.5).cos();
            let wave = 0.5 * (w1 + w2);
            let density = (base_density + wave * 0.14).clamp(0.05, 0.86);
            if BAYER4[dy & 3][dx & 3] < density {
                let idx = (dy / 4) * w + (dx / 2);
                if idx < grid.len() {
                    grid[idx].tx_fill_bits |= BRAILLE_BITS[dx & 1][dy & 3];
                    grid[idx].tx_wave_acc += 0.5 + 0.5 * wave;
                    grid[idx].tx_wave_cnt = grid[idx].tx_wave_cnt.saturating_add(1);
                }
            }
        }
    }

    // Layer 2: Dual Dashed EMA-7 Ghost Trend Spines
    rasterize_net_ema(&mut grid, w, h, &rx_ema_dy, true);
    rasterize_net_ema(&mut grid, w, h, &tx_ema_dy, false);

    // Layer 3: Primary Gapless RX & TX Monotone Splines
    let mut prev_rx: Option<usize> = None;
    for (dx, maybe_dy) in rx_dy.iter().enumerate() {
        let Some(cy) = *maybe_dy else {
            prev_rx = None;
            continue;
        };
        let norm = rx_norm_arr[dx].unwrap_or(0.0);
        if let Some(py) = prev_rx {
            rasterize_net_gapless(&mut grid, w, h, dx, py, cy, norm, true);
        } else {
            set_net_curve_dot(&mut grid, w, h, dx, cy, norm, true);
        }
        prev_rx = Some(cy);
    }

    let mut prev_tx: Option<usize> = None;
    for (dx, maybe_dy) in tx_dy.iter().enumerate() {
        let Some(cy) = *maybe_dy else {
            prev_tx = None;
            continue;
        };
        let norm = tx_norm_arr[dx].unwrap_or(0.0);
        if let Some(py) = prev_tx {
            rasterize_net_gapless(&mut grid, w, h, dx, py, cy, norm, false);
        } else {
            set_net_curve_dot(&mut grid, w, h, dx, cy, norm, false);
        }
        prev_tx = Some(cy);
    }

    // Layer 4: Bidirectional Telemetry Sparks + Dual Sonar Ripples
    let global_rx_peak = find_global_peak(&rx_norm_arr, &rx_dy, rx_ceil, props.log_scale);
    let global_tx_peak = find_global_peak(&tx_norm_arr, &tx_dy, tx_ceil, props.log_scale);

    if !props.reduced_motion {
        for pk in find_local_peaks(&rx_norm_arr, &rx_dy, dot_w, rx_ceil, props.log_scale, 0.16) {
            for s in 0..3usize {
                let seed = pk.dx as f32 * 0.37 + s as f32 * 2.094;
                let speed = 0.6 + s as f32 * 0.2 + pk.norm * 0.4;
                let cycle = (props.phase_secs * speed + seed).rem_euclid(1.0);
                let rise = 1.2 + cycle * (4.5 + pk.norm * 5.0);
                let sway = (cycle * TAU + seed).sin() * 2.0;
                let sx = (pk.dx as f32 + sway).round();
                let sy = (pk.dy as f32 - rise).round();
                if sx >= 0.0 && sx < dot_w as f32 && sy >= 0.0 && sy < center_dy as f32 {
                    let energy = (1.0 - cycle).powf(1.4);
                    set_net_bit(&mut grid, w, h, sx as usize, sy as usize, |c, b| {
                        c.spark_bits |= b;
                        if energy > c.spark_energy {
                            c.spark_energy = energy;
                            c.spark_is_tx = false;
                        }
                    });
                }
            }
        }
        for pk in find_local_peaks(&tx_norm_arr, &tx_dy, dot_w, tx_ceil, props.log_scale, 0.16) {
            for s in 0..3usize {
                let seed = pk.dx as f32 * 0.41 + s as f32 * 2.094;
                let speed = 0.55 + s as f32 * 0.2 + pk.norm * 0.4;
                let cycle = (props.phase_secs * speed + seed).rem_euclid(1.0);
                let drop_dist = 1.2 + cycle * (4.5 + pk.norm * 5.0);
                let sway = (cycle * TAU + seed).cos() * 2.0;
                let sx = (pk.dx as f32 + sway).round();
                let sy = (pk.dy as f32 + drop_dist).round();
                if sx >= 0.0 && sx < dot_w as f32 && sy > center_dy as f32 && sy < dot_h as f32 {
                    let energy = (1.0 - cycle).powf(1.4);
                    set_net_bit(&mut grid, w, h, sx as usize, sy as usize, |c, b| {
                        c.spark_bits |= b;
                        if energy > c.spark_energy {
                            c.spark_energy = energy;
                            c.spark_is_tx = true;
                        }
                    });
                }
            }
        }

        if props.scrub_frame.is_none() {
            let pulse_t = if props.sample_pulse_age < 0.75 {
                Some(props.sample_pulse_age / 0.75)
            } else if props.sample_pulse_age >= 5.0 {
                let local = props.phase_secs.rem_euclid(1.8);
                (local < 0.75).then_some(local / 0.75)
            } else {
                None
            };
            if let Some(pt) = pulse_t {
                let radius = 1.5 + pt * 6.5;
                let energy = (1.0 - pt).powf(1.5) * 0.95;
                let cx_f = (dot_w - 1) as f32;
                for (tip_opt, is_tx) in [
                    (rx_dy.last().copied().flatten(), false),
                    (tx_dy.last().copied().flatten(), true),
                ] {
                    if let Some(tip_dy) = tip_opt {
                        let cy_f = tip_dy as f32;
                        for step in 0..=16 {
                            let theta = FRAC_PI_2 + (step as f32 / 16.0) * PI;
                            let px = (cx_f + radius * theta.cos()).round();
                            let py = (cy_f + radius * theta.sin()).round();
                            if px >= 0.0 && px < dot_w as f32 && py >= 0.0 && py < dot_h as f32 {
                                set_net_bit(&mut grid, w, h, px as usize, py as usize, |c, b| {
                                    c.spark_bits |= b;
                                    if energy > c.spark_energy {
                                        c.spark_energy = energy;
                                        c.spark_is_tx = is_tx;
                                    }
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    // Layer 5 & 6: Unified Shader Compositor + Vector Overlays
    let scan_u = if !props.reduced_motion && props.scrub_frame.is_none() {
        (props.phase_secs * 0.28).rem_euclid(1.28) - 0.14
    } else {
        -10.0
    };
    let scan_cx = if (0.0..=1.0).contains(&scan_u) && w > 1 {
        Some((scan_u * (w - 1) as f32).round() as usize)
    } else {
        None
    };

    let rx_speed = 0.32 + rx_live_norm * 0.42;
    let tx_speed = 0.28 + tx_live_norm * 0.38;
    let rx_comet1 = (props.phase_secs * rx_speed).rem_euclid(1.3) - 0.15;
    let rx_comet2 = (props.phase_secs * rx_speed + 0.65).rem_euclid(1.3) - 0.15;
    let tx_comet = (props.phase_secs * tx_speed + 0.35).rem_euclid(1.3) - 0.15;
    let bus_u = (props.phase_secs * (0.45 + (rx_live_norm + tx_live_norm) * 0.35)).rem_euclid(1.0);
    let bus_active = rx_live > 1.0 || tx_live > 1.0;

    let mut scan_rx_cy: Option<usize> = None;
    let mut scan_tx_cy: Option<usize> = None;

    for cy in 0..h {
        for cx in 0..w {
            let cell_data = grid[cy * w + cx];
            let u_x = if w > 1 {
                cx as f32 / (w - 1) as f32
            } else {
                1.0
            };

            if Some(cx) == scan_cx {
                if cell_data.rx_bits != 0 && scan_rx_cy.is_none() {
                    scan_rx_cy = Some(cy);
                }
                if cell_data.tx_bits != 0 && scan_tx_cy.is_none() {
                    scan_tx_cy = Some(cy);
                }
            }

            let scan_intensity = if !props.reduced_motion && props.scrub_frame.is_none() {
                let delta = scan_u - u_x;
                if (0.0..0.14).contains(&delta) {
                    if delta < 0.025 {
                        1.0
                    } else {
                        ((1.0 - (delta - 0.025) / 0.115).powf(2.0) * 0.7).max(0.0)
                    }
                } else {
                    0.0
                }
            } else {
                0.0
            };

            let mut bg = panel_bg;
            if can_blend {
                if cell_data.bg_glow_rx > 0.0 {
                    bg = lerp_rgb(bg, props.palette.primary, cell_data.bg_glow_rx.min(0.12));
                }
                if cell_data.bg_glow_tx > 0.0 {
                    bg = lerp_rgb(bg, props.palette.secondary, cell_data.bg_glow_tx.min(0.12));
                }
                if scan_intensity > 0.0 {
                    bg = lerp_rgb(bg, props.palette.primary, scan_intensity * 0.10);
                }
                if let Some(scx) = scrub_cx {
                    if scx.abs_diff(cx) <= 1 {
                        bg = lerp_rgb(bg, props.palette.accent, 0.12);
                    }
                }
            }

            let is_future_scrub = scrub_cx.is_some_and(|scx| cx > scx);
            let mut radar_dots = 0u8;
            if Some(cx) == scan_cx && cy % 2 == 0 {
                radar_dots = 0x04;
            }
            let combined_bits = if cell_data.rx_bits != 0 || cell_data.tx_bits != 0 {
                cell_data.rx_bits | cell_data.tx_bits | cell_data.spark_bits
            } else {
                cell_data.rx_fill_bits
                    | cell_data.tx_fill_bits
                    | cell_data.rx_ema_bits
                    | cell_data.tx_ema_bits
                    | cell_data.spark_bits
                    | cell_data.horizon_bits
                    | cell_data.grid_bits
                    | cell_data.standby_bits
                    | radar_dots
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

            let mut style = if cell_data.rx_bits != 0 && cell_data.tx_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let blend = lerp_rgb(props.palette.primary, props.palette.secondary, 0.5);
                    lerp_rgb(blend, Color::Rgb(255, 255, 255), 0.5)
                } else {
                    props.palette.accent
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.rx_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else {
                    let mut c = lerp_rgb(
                        props.palette.primary,
                        props.palette.accent,
                        cell_data.rx_norm_max * 0.55,
                    );
                    if !props.reduced_motion && can_blend {
                        let c1 = (1.0 - (u_x - rx_comet1).abs() / 0.065).max(0.0);
                        let c2 = ((1.0 - (u_x - rx_comet2).abs() / 0.055).max(0.0)) * 0.72;
                        let boost = (c1.max(c2) * 0.72 + scan_intensity * 0.45).clamp(0.0, 0.85);
                        if boost > 0.0 {
                            c = lerp_rgb(c, Color::Rgb(255, 255, 255), boost);
                        }
                    }
                    c
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.tx_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else {
                    let mut c = lerp_rgb(
                        props.palette.secondary,
                        props.palette.warning,
                        cell_data.tx_norm_max * 0.45,
                    );
                    if !props.reduced_motion && can_blend {
                        let c1 = (1.0 - (u_x - tx_comet).abs() / 0.075).max(0.0);
                        let boost = (c1 * 0.68 + scan_intensity * 0.42).clamp(0.0, 0.82);
                        if boost > 0.0 {
                            c = lerp_rgb(c, Color::Rgb(255, 235, 245), boost);
                        }
                    }
                    c
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.spark_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let base = if cell_data.spark_is_tx {
                        lerp_rgb(props.palette.secondary, props.palette.accent, 0.4)
                    } else {
                        lerp_rgb(props.palette.primary, props.palette.accent, 0.5)
                    };
                    lerp_rgb(
                        panel_bg,
                        base,
                        (0.35 + cell_data.spark_energy * 0.65).clamp(0.0, 1.0),
                    )
                } else if cell_data.spark_is_tx {
                    props.palette.secondary
                } else {
                    props.palette.primary
                };
                Style::default().fg(fg).bg(bg)
            } else if cell_data.rx_ema_bits != 0 || cell_data.tx_ema_bits != 0 {
                let base = if cell_data.rx_ema_bits != 0 {
                    props.palette.primary
                } else {
                    props.palette.secondary
                };
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, lerp_rgb(base, props.palette.accent, 0.35), 0.54)
                } else {
                    base
                };
                Style::default().fg(fg).bg(bg)
            } else if cell_data.rx_fill_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let wave_avg = if cell_data.rx_wave_cnt > 0 {
                        cell_data.rx_wave_acc / cell_data.rx_wave_cnt as f32
                    } else {
                        0.5
                    };
                    let base =
                        lerp_rgb(props.palette.primary, props.palette.accent, wave_avg * 0.35);
                    lerp_rgb(
                        panel_bg,
                        base,
                        (0.24 + wave_avg * 0.24 + scan_intensity * 0.20).clamp(0.16, 0.68),
                    )
                } else {
                    props.palette.primary
                };
                let mut st = Style::default().fg(fg).bg(bg);
                if !can_blend {
                    st = st.add_modifier(Modifier::DIM);
                }
                st
            } else if cell_data.tx_fill_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let wave_avg = if cell_data.tx_wave_cnt > 0 {
                        cell_data.tx_wave_acc / cell_data.tx_wave_cnt as f32
                    } else {
                        0.5
                    };
                    let base = lerp_rgb(
                        props.palette.secondary,
                        props.palette.warning,
                        wave_avg * 0.32,
                    );
                    lerp_rgb(
                        panel_bg,
                        base,
                        (0.22 + wave_avg * 0.22 + scan_intensity * 0.18).clamp(0.15, 0.64),
                    )
                } else {
                    props.palette.secondary
                };
                let mut st = Style::default().fg(fg).bg(bg);
                if !can_blend {
                    st = st.add_modifier(Modifier::DIM);
                }
                st
            } else if cell_data.horizon_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let pulse = if !props.reduced_motion && bus_active {
                        let dist = (u_x - bus_u).abs().min(1.0 - (u_x - bus_u).abs());
                        (1.0 - dist / 0.12).max(0.0) * 0.45
                    } else {
                        0.0
                    };
                    lerp_rgb(
                        panel_bg,
                        props.palette.border,
                        (0.45 + pulse + scan_intensity * 0.22).clamp(0.2, 0.95),
                    )
                } else {
                    props.palette.text_dim
                };
                Style::default().fg(fg).bg(bg)
            } else if cell_data.standby_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(
                        panel_bg,
                        props.palette.primary,
                        0.30 + scan_intensity * 0.24,
                    )
                } else {
                    props.palette.text_dim
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::DIM)
            } else if radar_dots != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, props.palette.primary, 0.30)
                } else {
                    props.palette.primary
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::DIM)
            } else {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, props.palette.border, 0.36 + scan_intensity * 0.22)
                } else {
                    props.palette.text_dim
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::DIM)
            };

            if is_future_scrub {
                if can_blend {
                    if let Some(fg) = style.fg {
                        style = style.fg(lerp_rgb(fg, panel_bg, 0.55));
                    }
                } else {
                    style = style.add_modifier(Modifier::DIM);
                }
            }
            buf_cell.set_char(ch).set_style(style);
        }
    }

    // Radar intersection flares
    if let Some(scx) = scan_cx {
        let sx = plot_area.x + scx as u16;
        for scy in [scan_rx_cy, scan_tx_cy].into_iter().flatten() {
            let sy = plot_area.y + scy as u16;
            if let Some(cell) = buf.cell_mut((sx, sy)) {
                let flare_fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    Color::Rgb(255, 255, 255)
                } else {
                    props.palette.accent
                };
                cell.set_fg(flare_fg);
            }
        }
    }

    // Auto Peak-Hold Callouts (RX above & TX below)
    if plot_area.width >= 24 && plot_area.height >= 4 {
        if let Some(pk) = global_rx_peak {
            if pk.raw_val >= 1.0 && pk.norm >= 0.14 {
                let arrow = if ascii { "^" } else { "▲" };
                let tag = format!("{}{}", arrow, format_rate_compact(pk.raw_val));
                draw_peak_callout(
                    buf,
                    plot_area,
                    pk.dx,
                    pk.dy,
                    &tag,
                    true,
                    scrub_cx,
                    props,
                    panel_bg,
                    can_blend,
                    ascii,
                    props.palette.primary,
                );
            }
        }
        if let Some(pk) = global_tx_peak {
            if pk.raw_val >= 1.0 && pk.norm >= 0.14 {
                let arrow = if ascii { "v" } else { "▼" };
                let tag = format!("{}{}", arrow, format_rate_compact(pk.raw_val));
                draw_peak_callout(
                    buf,
                    plot_area,
                    pk.dx,
                    pk.dy,
                    &tag,
                    false,
                    scrub_cx,
                    props,
                    panel_bg,
                    can_blend,
                    ascii,
                    props.palette.secondary,
                );
            }
        }
    }

    // Live Cathode Heads
    if props.scrub_frame.is_none() {
        let rx_row = rx_dy
            .last()
            .copied()
            .flatten()
            .map(|d| plot_area.y + (d / 4).min(h - 1) as u16);
        let tx_row = tx_dy
            .last()
            .copied()
            .flatten()
            .map(|d| plot_area.y + (d / 4).min(h - 1) as u16);
        draw_cathode_heads(
            buf,
            plot_area,
            rx_row,
            tx_row,
            props.palette.primary,
            props.palette.secondary,
            props,
            panel_bg,
            can_blend,
            ascii,
        );
    }

    // Time-Machine Laser Reticle & Floating HUD Pill
    if let (Some(sf), Some(scx)) = (props.scrub_frame, scrub_cx) {
        let lock_y_rx =
            plot_area.y + (rx_norm_to_dy(rx_disp_norm, center_dy) / 4).min(h - 1) as u16;
        let lock_y_tx =
            plot_area.y + (tx_norm_to_dy(tx_disp_norm, center_dy, dot_h) / 4).min(h - 1) as u16;
        let pill = if ascii {
            if plot_area.width >= 32 {
                format!(
                    " T-{}s | v{} | ^{} ",
                    sf.secs_ago,
                    format_rate_compact(sf.net_rx),
                    format_rate_compact(sf.net_tx)
                )
            } else {
                format!(
                    " T-{}s v{} ^{} ",
                    sf.secs_ago,
                    format_rate_compact(sf.net_rx),
                    format_rate_compact(sf.net_tx)
                )
            }
        } else if plot_area.width >= 32 {
            format!(
                " T-{}s │ ↓{} │ ↑{} ",
                sf.secs_ago,
                format_rate_compact(sf.net_rx),
                format_rate_compact(sf.net_tx)
            )
        } else {
            format!(
                " T-{}s ↓{} ↑{} ",
                sf.secs_ago,
                format_rate_compact(sf.net_rx),
                format_rate_compact(sf.net_tx)
            )
        };
        draw_scrub_reticle(
            buf,
            plot_area,
            scx,
            lock_y_rx,
            lock_y_tx,
            &pill,
            props.palette.primary,
            props.palette.secondary,
            props,
            can_blend,
            ascii,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_net_left_axis(
    area: Rect,
    plot_area: Rect,
    axis_x: u16,
    buf: &mut Buffer,
    rx_ceil: f32,
    tx_ceil: f32,
    center_row: usize,
    rx_disp_norm: f32,
    tx_disp_norm: f32,
    log_scale: bool,
    ascii: bool,
    palette: &ThemePalette,
) {
    for y in plot_area.y..plot_area.bottom() {
        buf.set_string(axis_x, y, "│", palette.divider_style());
    }
    let h = plot_area.height as usize;
    let label_w = axis_x.saturating_sub(area.x) as usize;

    let set_tick = |buf: &mut Buffer, row: usize, txt: &str, axis_sym: &str, st: Style| {
        let y = plot_area.y + row.min(h.saturating_sub(1)) as u16;
        if y < plot_area.bottom() {
            let formatted = format!("{txt:>label_w$}");
            buf.set_string(area.x, y, formatted, st);
            buf.set_string(axis_x, y, axis_sym, palette.divider_style());
        }
    };

    set_tick(
        buf,
        0,
        &format_rate_compact(rx_ceil),
        "┤",
        if palette.no_color {
            palette.dim_style()
        } else {
            Style::default().fg(palette.primary)
        },
    );
    if center_row >= 2 {
        let mid_rx = invert_rate_norm(0.5, rx_ceil, log_scale);
        set_tick(
            buf,
            center_row / 2,
            &format_rate_compact(mid_rx),
            "┤",
            palette.dim_style(),
        );
    }
    if center_row > 0 && center_row + 1 < h {
        set_tick(buf, center_row, "0", "┼", palette.dim_style());
    }
    if h.saturating_sub(1) >= center_row + 2 {
        let mid_tx = invert_rate_norm(0.5, tx_ceil, log_scale);
        set_tick(
            buf,
            (center_row + h - 1) / 2,
            &format_rate_compact(mid_tx),
            "┤",
            palette.dim_style(),
        );
    }
    if h >= 2 {
        set_tick(
            buf,
            h - 1,
            &format_rate_compact(tx_ceil),
            "┤",
            if palette.no_color {
                palette.dim_style()
            } else {
                Style::default().fg(palette.secondary)
            },
        );
    }

    let dot_h = h * 4;
    let center_dy = dot_h / 2;
    let rx_y = plot_area.y + (rx_norm_to_dy(rx_disp_norm, center_dy) / 4).min(h - 1) as u16;
    let tx_y = plot_area.y + (tx_norm_to_dy(tx_disp_norm, center_dy, dot_h) / 4).min(h - 1) as u16;
    let ptr = if ascii { ">" } else { "▶" };
    if rx_y == tx_y {
        let sym = if ascii { "*" } else { "◈" };
        let col = if palette.no_color {
            Color::Reset
        } else {
            palette.accent
        };
        buf.set_string(
            axis_x,
            rx_y,
            sym,
            Style::default().fg(col).add_modifier(Modifier::BOLD),
        );
    } else {
        buf.set_string(
            axis_x,
            rx_y,
            ptr,
            Style::default()
                .fg(if palette.no_color {
                    Color::Reset
                } else {
                    palette.primary
                })
                .add_modifier(Modifier::BOLD),
        );
        buf.set_string(
            axis_x,
            tx_y,
            ptr,
            Style::default()
                .fg(if palette.no_color {
                    Color::Reset
                } else {
                    palette.secondary
                })
                .add_modifier(Modifier::BOLD),
        );
    }
}

fn render_net_right_axis(
    plot_area: Rect,
    buf: &mut Buffer,
    center_row: usize,
    rx_disp_norm: f32,
    tx_disp_norm: f32,
    ascii: bool,
    palette: &ThemePalette,
) {
    let axis_x = plot_area.right();
    for y in plot_area.y..plot_area.bottom() {
        buf.set_string(axis_x, y, "│", palette.divider_style());
    }
    let h = plot_area.height as usize;
    let rx_lbl = if ascii { "vRX" } else { "↓RX" };
    let tx_lbl = if ascii { "^TX" } else { "↑TX" };

    buf.set_string(
        axis_x + 1,
        plot_area.y,
        rx_lbl,
        if palette.no_color {
            palette.dim_style()
        } else {
            Style::default().fg(palette.primary)
        },
    );
    let cy = plot_area.y + center_row as u16;
    if cy > plot_area.y && cy < plot_area.bottom().saturating_sub(1) {
        buf.set_string(axis_x, cy, "┼", palette.divider_style());
        buf.set_string(axis_x + 1, cy, "0B", palette.dim_style());
    }
    if h >= 2 {
        buf.set_string(
            axis_x + 1,
            plot_area.bottom() - 1,
            tx_lbl,
            if palette.no_color {
                palette.dim_style()
            } else {
                Style::default().fg(palette.secondary)
            },
        );
    }

    let dot_h = h * 4;
    let center_dy = dot_h / 2;
    let rx_y = plot_area.y + (rx_norm_to_dy(rx_disp_norm, center_dy) / 4).min(h - 1) as u16;
    let tx_y = plot_area.y + (tx_norm_to_dy(tx_disp_norm, center_dy, dot_h) / 4).min(h - 1) as u16;
    let ptr = if ascii { "<" } else { "◀" };
    if rx_y == tx_y {
        let sym = if ascii { "*" } else { "◈" };
        buf.set_string(
            axis_x,
            rx_y,
            sym,
            Style::default()
                .fg(if palette.no_color {
                    Color::Reset
                } else {
                    palette.accent
                })
                .add_modifier(Modifier::BOLD),
        );
    } else {
        buf.set_string(
            axis_x,
            rx_y,
            ptr,
            Style::default()
                .fg(if palette.no_color {
                    Color::Reset
                } else {
                    palette.primary
                })
                .add_modifier(Modifier::BOLD),
        );
        buf.set_string(
            axis_x,
            tx_y,
            ptr,
            Style::default()
                .fg(if palette.no_color {
                    Color::Reset
                } else {
                    palette.secondary
                })
                .add_modifier(Modifier::BOLD),
        );
    }
}

// =============================================================================
// Mode 2: Dual-Axis Power Flight Recorder & Memory Pressure Oscilloscope
// =============================================================================

#[derive(Clone, Copy, Default)]
struct PowerRamCell {
    grid_bits: u8,
    horizon_bits: u8,
    standby_bits: u8,
    ram_fill_bits: u8,
    pwr_aura_bits: u8,
    ema_bits: u8,
    swap_bits: u8,
    ram_bits: u8,
    pwr_bits: u8,
    spark_bits: u8,
    ram_val_max: f32,
    pwr_norm_max: f32,
    fill_wave_acc: f32,
    fill_wave_cnt: u8,
    spark_energy: f32,
    bg_glow_ram: f32,
    bg_glow_pwr: f32,
}

fn render_power_ram_band(
    area: Rect,
    buf: &mut Buffer,
    props: &MemNetGraphProps<'_>,
    allow_ruler: bool,
) {
    if area.width < 10 || area.height < 2 {
        return;
    }
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let can_blend = can_rgb_blend(props.palette, panel_bg);
    let frame = compute_frame_geometry(area, allow_ruler);
    let plot_area = frame.plot_area;

    let mut ram_pts: Vec<f32> = props
        .mem_history
        .iter()
        .copied()
        .map(sanitize_pct)
        .collect();
    let mut swap_pts: Vec<f32> = props
        .swap_history
        .iter()
        .copied()
        .map(sanitize_pct)
        .collect();
    let mut pwr_raw = sanitize_nonneg_vec(props.power_history);

    let ram_live = sanitize_pct(props.mem_live);
    let swap_live = sanitize_pct(props.swap_live);
    let pwr_live = sanitize_nonneg(props.power_live);

    if props.scrub_frame.is_none() {
        if let Some(last) = ram_pts.last_mut() {
            *last = ram_live;
        }
        if let Some(last) = swap_pts.last_mut() {
            *last = swap_live;
        }
        if let Some(last) = pwr_raw.last_mut() {
            *last = pwr_live;
        }
    }

    let pwr_peak = pwr_raw
        .iter()
        .copied()
        .chain(std::iter::once(pwr_live))
        .chain(props.scrub_frame.map(|f| sanitize_nonneg(f.power_w)))
        .fold(0.0f32, f32::max);
    let pwr_ceil = nice_power_ceiling(pwr_peak);
    let pwr_norms: Vec<f32> = pwr_raw
        .iter()
        .map(|&w| (w / pwr_ceil * 100.0).clamp(0.0, 100.0))
        .collect();
    let pwr_live_pct = (pwr_live / pwr_ceil * 100.0).clamp(0.0, 100.0);

    let (ram_disp, swap_disp, pwr_disp_w, pwr_disp_pct) = if let Some(sf) = props.scrub_frame {
        let pw = sanitize_nonneg(sf.power_w);
        (
            sanitize_pct(sf.mem),
            sanitize_pct(sf.swap),
            pw,
            (pw / pwr_ceil * 100.0).clamp(0.0, 100.0),
        )
    } else {
        (ram_live, swap_live, pwr_live, pwr_live_pct)
    };

    if frame.has_left_axis {
        render_ram_left_axis(
            area,
            plot_area,
            frame.left_axis_x,
            buf,
            ram_disp,
            swap_disp,
            ascii,
            props.palette,
        );
    }
    if frame.has_right_axis {
        render_power_right_axis(plot_area, buf, pwr_ceil, pwr_disp_pct, ascii, props.palette);
    }
    if frame.has_bottom_ruler {
        let ruler_y = plot_area.bottom();
        render_shared_bottom_ruler(
            plot_area,
            ruler_y,
            buf,
            frame.has_left_axis,
            frame.has_right_axis,
            frame.left_axis_x,
            props,
        );
    }

    let w = plot_area.width as usize;
    let h = plot_area.height as usize;
    let dot_w = w * 2;
    let dot_h = h * 4;
    if dot_w < 2 || dot_h < 4 {
        return;
    }

    let ram_spline = MonotoneSpline::new(&ram_pts);
    let swap_spline = MonotoneSpline::new(&swap_pts);
    let pwr_spline = MonotoneSpline::new(&pwr_norms);
    let ema_pts = compute_ema_bounded(&ram_pts, 0.25, 0.0, 100.0);
    let ema_spline = MonotoneSpline::new(&ema_pts);

    let max_tx = HISTORY_WINDOW - 1.0;
    let ram_start_tx = HISTORY_WINDOW - ram_pts.len() as f32;
    let swap_start_tx = HISTORY_WINDOW - swap_pts.len() as f32;
    let pwr_start_tx = HISTORY_WINDOW - pwr_norms.len() as f32;

    let mut ram_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut ram_val: Vec<Option<f32>> = vec![None; dot_w];
    let mut swap_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut pwr_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut pwr_pct: Vec<Option<f32>> = vec![None; dot_w];
    let mut ema_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut data_start_dx: Option<usize> = None;

    for dx in 0..dot_w {
        let tx = if dot_w > 1 {
            (dx as f32 / (dot_w - 1) as f32) * max_tx
        } else {
            max_tx
        };

        if ram_pts.len() >= 2 && tx >= ram_start_tx {
            if data_start_dx.is_none() {
                data_start_dx = Some(dx);
            }
            let val = ram_spline.eval(tx - ram_start_tx);
            ram_val[dx] = Some(val);
            ram_dy[dx] = Some(val_to_dy(val, dot_h));
            let eval_ema = ema_spline.eval(tx - ram_start_tx);
            ema_dy[dx] = Some(val_to_dy(eval_ema, dot_h));
        } else if ram_pts.len() == 1 && dx + 2 >= dot_w {
            if data_start_dx.is_none() {
                data_start_dx = Some(dx);
            }
            let val = ram_pts[0];
            ram_val[dx] = Some(val);
            ram_dy[dx] = Some(val_to_dy(val, dot_h));
            ema_dy[dx] = ram_dy[dx];
        } else if ram_pts.is_empty() && props.scrub_frame.is_none() && dx + 2 >= dot_w {
            ram_val[dx] = Some(ram_live);
            ram_dy[dx] = Some(val_to_dy(ram_live, dot_h));
        }

        if swap_pts.len() >= 2 && tx >= swap_start_tx {
            let val = swap_spline.eval(tx - swap_start_tx);
            swap_dy[dx] = Some(val_to_dy(val, dot_h));
        } else if swap_pts.len() == 1 && dx + 2 >= dot_w {
            swap_dy[dx] = Some(val_to_dy(swap_pts[0], dot_h));
        }

        if pwr_norms.len() >= 2 && tx >= pwr_start_tx {
            let val = pwr_spline.eval(tx - pwr_start_tx);
            pwr_pct[dx] = Some(val);
            pwr_dy[dx] = Some(val_to_dy(val, dot_h));
        } else if pwr_norms.len() == 1 && dx + 2 >= dot_w {
            let val = pwr_norms[0];
            pwr_pct[dx] = Some(val);
            pwr_dy[dx] = Some(val_to_dy(val, dot_h));
        }
    }

    let scrub_cx = props.scrub_frame.map(|sf| {
        let scrub_tx = (max_tx - sf.secs_ago as f32).clamp(0.0, max_tx);
        let s_dx = ((scrub_tx / max_tx) * dot_w.saturating_sub(1) as f32).round() as usize;
        (s_dx / 2).min(w.saturating_sub(1))
    });

    let mut grid = vec![PowerRamCell::default(); w * h];
    let anim_phase = if props.reduced_motion {
        0.0
    } else {
        props.phase_secs
    };

    // Layer 0: Micro-grid, 85% RAM pressure horizon, standby carrier
    for pct in [25.0f32, 50.0, 75.0] {
        let gy = val_to_dy(pct, dot_h);
        for dx in (0..dot_w).step_by(6) {
            set_pr_bit(&mut grid, w, h, dx, gy, |c, b| c.grid_bits |= b);
        }
    }
    for guide_tx in [30.0f32, 60.0] {
        let gx = ((guide_tx / max_tx) * dot_w.saturating_sub(1) as f32).round() as usize;
        for dy in (0..dot_h).step_by(4) {
            set_pr_bit(&mut grid, w, h, gx, dy, |c, b| c.grid_bits |= b);
        }
    }
    let horizon_dy = val_to_dy(85.0, dot_h);
    for dx in 0..dot_w {
        if dx % 6 < 2 {
            set_pr_bit(&mut grid, w, h, dx, horizon_dy, |c, b| c.horizon_bits |= b);
        }
    }

    let carrier_limit = match data_start_dx {
        Some(start_dx) => start_dx.saturating_sub(2),
        None => dot_w,
    };
    if carrier_limit >= 4 {
        for dx in (0..carrier_limit).step_by(2) {
            let carrier_val = 14.0
                + 5.0
                    * (dx as f32 * 0.10 - anim_phase * 2.0).sin()
                    * (dx as f32 * 0.04 + anim_phase * 0.7).cos();
            let cdy = val_to_dy(carrier_val, dot_h);
            set_pr_bit(&mut grid, w, h, dx, cdy, |c, b| c.standby_bits |= b);
        }
        if let Some(start_dx) = data_start_dx {
            if start_dx > 0 {
                for dy in (0..dot_h).step_by(3) {
                    set_pr_bit(&mut grid, w, h, start_dx - 1, dy, |c, b| c.grid_bits |= b);
                }
            }
        }
    }

    // Layer 1: Bayer 4x4 Liquid RAM Fill
    for (dx, maybe_top) in ram_dy.iter().enumerate() {
        let Some(top_dy) = *maybe_top else {
            continue;
        };
        let span = dot_h.saturating_sub(top_dy).max(1) as f32;
        for off in 0..=5usize {
            let dy = top_dy + off;
            if dy >= dot_h {
                break;
            }
            let glow = (1.0 - off as f32 / 6.0) * 0.11;
            let idx = (dy / 4) * w + (dx / 2);
            if idx < grid.len() {
                grid[idx].bg_glow_ram = grid[idx].bg_glow_ram.max(glow);
            }
        }
        let start_dy = (top_dy + 3).min(dot_h);
        for dy in start_dy..dot_h {
            let depth = (dy - top_dy) as f32 / span;
            let base_density = 0.58 * (1.0 - depth).powf(0.85) + 0.09;
            let w1 = (dx as f32 * 0.13 - dy as f32 * 0.21 - anim_phase * 2.5).sin();
            let w2 = (dx as f32 * 0.07 + dy as f32 * 0.16 - anim_phase * 1.4).cos();
            let wave = 0.5 * (w1 + w2);
            let density = (base_density + wave * 0.13).clamp(0.04, 0.84);
            if BAYER4[dy & 3][dx & 3] < density {
                let idx = (dy / 4) * w + (dx / 2);
                if idx < grid.len() {
                    grid[idx].ram_fill_bits |= BRAILLE_BITS[dx & 1][dy & 3];
                    grid[idx].fill_wave_acc += 0.5 + 0.5 * wave;
                    grid[idx].fill_wave_cnt = grid[idx].fill_wave_cnt.saturating_add(1);
                }
            }
        }
    }

    // Layer 2: Warm Power Aura Ribbon
    for (dx, maybe_top) in pwr_dy.iter().enumerate() {
        let Some(p_dy) = *maybe_top else {
            continue;
        };
        if pwr_pct[dx].unwrap_or(0.0) <= 0.5 {
            continue;
        }
        for off in 2..=7usize {
            let dy = p_dy + off;
            if dy >= dot_h {
                break;
            }
            let taper = 1.0 - (off - 2) as f32 / 6.0;
            let idx = (dy / 4) * w + (dx / 2);
            if idx < grid.len() {
                grid[idx].bg_glow_pwr = grid[idx].bg_glow_pwr.max(taper * 0.10);
            }
            let conv = (dx as f32 * 0.11 + dy as f32 * 0.26 + anim_phase * 2.2).sin();
            let density = (0.46 * taper + conv * 0.14).clamp(0.05, 0.72);
            if BAYER4[dy & 3][dx & 3] < density {
                set_pr_bit(&mut grid, w, h, dx, dy, |c, b| c.pwr_aura_bits |= b);
            }
        }
    }

    // Layer 3: Dashed RAM EMA-7 Spine & Swap% Trace
    let mut prev_ema: Option<usize> = None;
    for (dx, maybe_dy) in ema_dy.iter().enumerate() {
        let Some(cy) = *maybe_dy else {
            prev_ema = None;
            continue;
        };
        if dx % 4 < 2 {
            if let Some(py) = prev_ema {
                for y in py.min(cy)..=py.max(cy) {
                    set_pr_bit(&mut grid, w, h, dx, y, |c, b| c.ema_bits |= b);
                }
            } else {
                set_pr_bit(&mut grid, w, h, dx, cy, |c, b| c.ema_bits |= b);
            }
        }
        prev_ema = Some(cy);
    }

    let mut prev_swap: Option<usize> = None;
    for (dx, maybe_dy) in swap_dy.iter().enumerate() {
        let Some(cy) = *maybe_dy else {
            prev_swap = None;
            continue;
        };
        if dx % 6 < 3 {
            if let Some(py) = prev_swap {
                for y in py.min(cy)..=py.max(cy) {
                    set_pr_bit(&mut grid, w, h, dx, y, |c, b| c.swap_bits |= b);
                }
            } else {
                set_pr_bit(&mut grid, w, h, dx, cy, |c, b| c.swap_bits |= b);
            }
        }
        prev_swap = Some(cy);
    }

    // Layer 4: Primary Gapless RAM% and Power(W) Splines
    let mut prev_ram: Option<usize> = None;
    for (dx, maybe_dy) in ram_dy.iter().enumerate() {
        let Some(cy) = *maybe_dy else {
            prev_ram = None;
            continue;
        };
        let val = ram_val[dx].unwrap_or(0.0);
        if let Some(py) = prev_ram {
            rasterize_pr_gapless(&mut grid, w, h, dx, py, cy, val, true);
        } else {
            set_pr_curve_dot(&mut grid, w, h, dx, cy, val, true);
        }
        prev_ram = Some(cy);
    }

    let mut prev_pwr: Option<usize> = None;
    for (dx, maybe_dy) in pwr_dy.iter().enumerate() {
        let Some(cy) = *maybe_dy else {
            prev_pwr = None;
            continue;
        };
        let val = pwr_pct[dx].unwrap_or(0.0);
        if let Some(py) = prev_pwr {
            rasterize_pr_gapless(&mut grid, w, h, dx, py, cy, val, false);
        } else {
            set_pr_curve_dot(&mut grid, w, h, dx, cy, val, false);
        }
        prev_pwr = Some(cy);
    }

    // Sparks from active Power or RAM peaks + live sonar ring
    let peak_source = if pwr_peak > 0.1 {
        find_global_pct_peak(&pwr_pct, &pwr_dy)
            .map(|(dx, dy, pct)| (dx, dy, pct * pwr_ceil / 100.0, true))
    } else {
        find_global_pct_peak(&ram_val, &ram_dy).map(|(dx, dy, pct)| (dx, dy, pct, false))
    };

    if !props.reduced_motion {
        let spark_src = if pwr_peak > 0.1 { &pwr_pct } else { &ram_val };
        let spark_dy = if pwr_peak > 0.1 { &pwr_dy } else { &ram_dy };
        for (px, py, pval) in find_local_pct_peaks(spark_src, spark_dy, dot_w) {
            for s in 0..3usize {
                let seed = px as f32 * 0.37 + s as f32 * 2.094;
                let speed = 0.55 + s as f32 * 0.18 + (pval / 100.0) * 0.35;
                let cycle = (props.phase_secs * speed + seed).rem_euclid(1.0);
                let rise = 1.4 + cycle * (5.5 + (pval / 100.0) * 5.0);
                let sway = (cycle * TAU + seed).sin() * 2.1;
                let sx = (px as f32 + sway).round();
                let sy = (py as f32 - rise).round();
                if sx >= 0.0 && sx < dot_w as f32 && sy >= 0.0 && sy < dot_h as f32 {
                    let energy = (1.0 - cycle).powf(1.4);
                    set_pr_bit(&mut grid, w, h, sx as usize, sy as usize, |c, b| {
                        c.spark_bits |= b;
                        c.spark_energy = c.spark_energy.max(energy);
                    });
                }
            }
        }

        if props.scrub_frame.is_none() {
            let tip_dy = if pwr_peak > 0.1 {
                pwr_dy.last().copied().flatten()
            } else {
                ram_dy.last().copied().flatten()
            };
            if let Some(live_dy) = tip_dy {
                let pulse_t = if props.sample_pulse_age < 0.75 {
                    Some(props.sample_pulse_age / 0.75)
                } else if props.sample_pulse_age >= 5.0 {
                    let local = props.phase_secs.rem_euclid(1.7);
                    (local < 0.75).then_some(local / 0.75)
                } else {
                    None
                };
                if let Some(pt) = pulse_t {
                    let radius = 1.5 + pt * 7.0;
                    let cx_f = (dot_w - 1) as f32;
                    let cy_f = live_dy as f32;
                    let energy = (1.0 - pt).powf(1.5) * 0.95;
                    for step in 0..=18 {
                        let theta = FRAC_PI_2 + (step as f32 / 18.0) * PI;
                        let px = (cx_f + radius * theta.cos()).round();
                        let py = (cy_f + radius * theta.sin()).round();
                        if px >= 0.0 && px < dot_w as f32 && py >= 0.0 && py < dot_h as f32 {
                            set_pr_bit(&mut grid, w, h, px as usize, py as usize, |c, b| {
                                c.spark_bits |= b;
                                c.spark_energy = c.spark_energy.max(energy);
                            });
                        }
                    }
                }
            }
        }
    }

    // Layer 5 & 6: Shader Compositor & Overlays
    let scan_u = if !props.reduced_motion && props.scrub_frame.is_none() {
        (props.phase_secs * 0.28).rem_euclid(1.28) - 0.14
    } else {
        -10.0
    };
    let scan_cx = if (0.0..=1.0).contains(&scan_u) && w > 1 {
        Some((scan_u * (w - 1) as f32).round() as usize)
    } else {
        None
    };

    let ram_speed = 0.30 + (ram_live / 100.0) * 0.30;
    let ram_comet = (props.phase_secs * ram_speed).rem_euclid(1.3) - 0.15;
    let pwr_comet =
        (props.phase_secs * (0.34 + (pwr_live_pct / 100.0) * 0.32) + 0.45).rem_euclid(1.3) - 0.15;
    let alert_pulse = if props.reduced_motion {
        0.5
    } else {
        0.5 + 0.5 * (props.phase_secs * 3.2).sin()
    };

    let mut scan_ram_cy: Option<usize> = None;
    let mut scan_pwr_cy: Option<usize> = None;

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

            if Some(cx) == scan_cx {
                if cell_data.ram_bits != 0 && scan_ram_cy.is_none() {
                    scan_ram_cy = Some(cy);
                }
                if cell_data.pwr_bits != 0 && scan_pwr_cy.is_none() {
                    scan_pwr_cy = Some(cy);
                }
            }

            let scan_intensity = if !props.reduced_motion && props.scrub_frame.is_none() {
                let delta = scan_u - u_x;
                if (0.0..0.14).contains(&delta) {
                    if delta < 0.025 {
                        1.0
                    } else {
                        ((1.0 - (delta - 0.025) / 0.115).powf(2.0) * 0.7).max(0.0)
                    }
                } else {
                    0.0
                }
            } else {
                0.0
            };

            let mut bg = panel_bg;
            if can_blend {
                if cell_data.bg_glow_ram > 0.0 {
                    bg = lerp_rgb(bg, props.palette.primary, cell_data.bg_glow_ram.min(0.11));
                }
                if cell_data.bg_glow_pwr > 0.0 {
                    bg = lerp_rgb(bg, props.palette.accent, cell_data.bg_glow_pwr.min(0.11));
                }
                if scan_intensity > 0.0 {
                    bg = lerp_rgb(bg, props.palette.primary, scan_intensity * 0.10);
                }
                if ram_disp >= 80.0 && u_y >= 0.84 {
                    let heat_t = ((ram_disp - 80.0) / 18.0).clamp(0.0, 1.0);
                    bg = lerp_rgb(
                        bg,
                        props.palette.danger,
                        (0.05 + 0.08 * alert_pulse) * heat_t,
                    );
                }
                if let Some(scx) = scrub_cx {
                    if scx.abs_diff(cx) <= 1 {
                        bg = lerp_rgb(bg, props.palette.accent, 0.12);
                    }
                }
            }

            let is_future_scrub = scrub_cx.is_some_and(|scx| cx > scx);
            let mut radar_dots = 0u8;
            if Some(cx) == scan_cx && cy % 2 == 0 {
                radar_dots = 0x04;
            }
            let combined_bits = if cell_data.ram_bits != 0 || cell_data.pwr_bits != 0 {
                cell_data.ram_bits | cell_data.pwr_bits | cell_data.spark_bits
            } else {
                cell_data.ram_fill_bits
                    | cell_data.pwr_aura_bits
                    | cell_data.ema_bits
                    | cell_data.swap_bits
                    | cell_data.spark_bits
                    | cell_data.horizon_bits
                    | cell_data.grid_bits
                    | cell_data.standby_bits
                    | radar_dots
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

            let mut style = if cell_data.ram_bits != 0 && cell_data.pwr_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let blend = lerp_rgb(props.palette.primary, props.palette.accent, 0.5);
                    lerp_rgb(blend, Color::Rgb(255, 255, 255), 0.48)
                } else {
                    props.palette.accent
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.ram_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else {
                    let mut c = if cell_data.ram_val_max >= 85.0 {
                        lerp_rgb(
                            props.palette.warning,
                            props.palette.danger,
                            ((cell_data.ram_val_max - 85.0) / 15.0).clamp(0.0, 1.0),
                        )
                    } else {
                        lerp_rgb(
                            props.palette.primary,
                            props.palette.balanced,
                            (cell_data.ram_val_max / 85.0) * 0.4,
                        )
                    };
                    if !props.reduced_motion && can_blend {
                        let c1 = (1.0 - (u_x - ram_comet).abs() / 0.065).max(0.0);
                        let boost = (c1 * 0.65 + scan_intensity * 0.45).clamp(0.0, 0.82);
                        if boost > 0.0 {
                            c = lerp_rgb(c, Color::Rgb(255, 255, 255), boost);
                        }
                    }
                    c
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.pwr_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else {
                    let mut c = lerp_rgb(
                        props.palette.accent,
                        props.palette.warning,
                        (cell_data.pwr_norm_max / 100.0) * 0.75,
                    );
                    if !props.reduced_motion && can_blend {
                        let c1 = (1.0 - (u_x - pwr_comet).abs() / 0.075).max(0.0);
                        let boost = (c1 * 0.68 + scan_intensity * 0.45).clamp(0.0, 0.85);
                        if boost > 0.0 {
                            c = lerp_rgb(c, Color::Rgb(255, 245, 220), boost);
                        }
                    }
                    c
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.spark_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let core = lerp_rgb(props.palette.accent, props.palette.primary, 0.4);
                    lerp_rgb(
                        panel_bg,
                        core,
                        (0.35 + cell_data.spark_energy * 0.65).clamp(0.0, 1.0),
                    )
                } else {
                    props.palette.accent
                };
                Style::default().fg(fg).bg(bg)
            } else if cell_data.swap_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, props.palette.balanced, 0.72)
                } else {
                    props.palette.balanced
                };
                Style::default().fg(fg).bg(bg)
            } else if cell_data.ema_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, props.palette.primary, 0.50)
                } else {
                    props.palette.primary
                };
                Style::default().fg(fg).bg(bg)
            } else if cell_data.pwr_aura_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let base = lerp_rgb(props.palette.accent, props.palette.warning, 0.35);
                    lerp_rgb(panel_bg, base, 0.32 + scan_intensity * 0.20)
                } else {
                    props.palette.accent
                };
                let mut st = Style::default().fg(fg).bg(bg);
                if !can_blend {
                    st = st.add_modifier(Modifier::DIM);
                }
                st
            } else if cell_data.ram_fill_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let wave_avg = if cell_data.fill_wave_cnt > 0 {
                        cell_data.fill_wave_acc / cell_data.fill_wave_cnt as f32
                    } else {
                        0.5
                    };
                    let base = lerp_rgb(
                        props.palette.primary,
                        props.palette.balanced,
                        (u_y * 0.4 + wave_avg * 0.2).clamp(0.0, 0.6),
                    );
                    let intensity = (0.20 + u_y * 0.28 + wave_avg * 0.14 + scan_intensity * 0.20)
                        .clamp(0.15, 0.68);
                    lerp_rgb(panel_bg, base, intensity)
                } else {
                    props.palette.primary
                };
                let mut st = Style::default().fg(fg).bg(bg);
                if !can_blend {
                    st = st.add_modifier(Modifier::DIM);
                }
                st
            } else if cell_data.horizon_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let base_t = if ram_disp >= 80.0 {
                        0.55 + 0.22 * alert_pulse
                    } else {
                        0.32
                    };
                    lerp_rgb(panel_bg, props.palette.danger, base_t)
                } else {
                    props.palette.danger
                };
                let mut st = Style::default().fg(fg).bg(bg);
                if !can_blend && ram_disp < 80.0 {
                    st = st.add_modifier(Modifier::DIM);
                }
                st
            } else if cell_data.standby_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(
                        panel_bg,
                        props.palette.primary,
                        0.30 + scan_intensity * 0.22,
                    )
                } else {
                    props.palette.text_dim
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::DIM)
            } else if radar_dots != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, props.palette.primary, 0.30)
                } else {
                    props.palette.primary
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::DIM)
            } else {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, props.palette.border, 0.36 + scan_intensity * 0.22)
                } else {
                    props.palette.text_dim
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::DIM)
            };

            if is_future_scrub {
                if can_blend {
                    if let Some(fg) = style.fg {
                        style = style.fg(lerp_rgb(fg, panel_bg, 0.55));
                    }
                } else {
                    style = style.add_modifier(Modifier::DIM);
                }
            }
            buf_cell.set_char(ch).set_style(style);
        }
    }

    if let Some(scx) = scan_cx {
        let sx = plot_area.x + scx as u16;
        for scy in [scan_ram_cy, scan_pwr_cy].into_iter().flatten() {
            let sy = plot_area.y + scy as u16;
            if let Some(cell) = buf.cell_mut((sx, sy)) {
                let flare_fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    Color::Rgb(255, 255, 255)
                } else {
                    props.palette.accent
                };
                cell.set_fg(flare_fg);
            }
        }
    }

    // Subtle AC Guard quiet-state label when battery/RAPL power is 0W
    if pwr_peak <= 0.05 && plot_area.width >= 26 && plot_area.height >= 4 {
        let guard_tag = "AC GUARD · 0W BATT";
        let gw = guard_tag.chars().count() as u16;
        if gw + 4 <= plot_area.width {
            let gx = plot_area.right().saturating_sub(gw + 2);
            let gy = plot_area.y;
            let ram_top_row = ram_dy
                .last()
                .copied()
                .flatten()
                .map(|d| plot_area.y + (d / 4) as u16);
            if ram_top_row != Some(gy) {
                buf.set_string(gx, gy, guard_tag, props.palette.dim_style());
            }
        }
    }

    // Auto Peak-Hold Callout
    if plot_area.width >= 24 && plot_area.height >= 4 {
        if let Some((pk_dx, pk_dy, pk_val, is_pwr)) = peak_source {
            let show = if is_pwr {
                pk_val >= 1.0
            } else {
                pk_val >= 18.0
            };
            if show {
                let arrow = if ascii { "^" } else { "▲" };
                let tag = if is_pwr {
                    format!("{}{:.1}W", arrow, pk_val)
                } else {
                    format!("{}{:.0}%", arrow, pk_val)
                };
                let col = if is_pwr {
                    props.palette.accent
                } else {
                    props.palette.primary
                };
                draw_peak_callout(
                    buf, plot_area, pk_dx, pk_dy, &tag, true, scrub_cx, props, panel_bg, can_blend,
                    ascii, col,
                );
            }
        }
    }

    if props.scrub_frame.is_none() {
        let ram_row = ram_dy
            .last()
            .copied()
            .flatten()
            .map(|d| plot_area.y + (d / 4).min(h - 1) as u16);
        let pwr_row = if pwr_peak > 0.05 {
            pwr_dy
                .last()
                .copied()
                .flatten()
                .map(|d| plot_area.y + (d / 4).min(h - 1) as u16)
        } else {
            None
        };
        draw_cathode_heads(
            buf,
            plot_area,
            ram_row,
            pwr_row,
            props.palette.primary,
            props.palette.accent,
            props,
            panel_bg,
            can_blend,
            ascii,
        );
    }

    if let (Some(sf), Some(scx)) = (props.scrub_frame, scrub_cx) {
        let lock_y_ram = val_to_row(ram_disp, plot_area);
        let lock_y_pwr = val_to_row(pwr_disp_pct, plot_area);
        let pill = if ascii {
            if plot_area.width >= 30 {
                format!(
                    " T-{}s | {:.0}% | {:.1}W ",
                    sf.secs_ago, ram_disp, pwr_disp_w
                )
            } else {
                format!(" T-{}s {:.0}% {:.0}W ", sf.secs_ago, ram_disp, pwr_disp_w)
            }
        } else if plot_area.width >= 30 {
            format!(
                " T-{}s │ {:.0}% │ {:.1}W ",
                sf.secs_ago, ram_disp, pwr_disp_w
            )
        } else {
            format!(" T-{}s {:.0}% {:.0}W ", sf.secs_ago, ram_disp, pwr_disp_w)
        };
        draw_scrub_reticle(
            buf,
            plot_area,
            scx,
            lock_y_ram,
            lock_y_pwr,
            &pill,
            props.palette.primary,
            props.palette.accent,
            props,
            can_blend,
            ascii,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_ram_left_axis(
    area: Rect,
    plot_area: Rect,
    axis_x: u16,
    buf: &mut Buffer,
    ram_disp: f32,
    swap_disp: f32,
    ascii: bool,
    palette: &ThemePalette,
) {
    for y in plot_area.y..plot_area.bottom() {
        buf.set_string(axis_x, y, "│", palette.divider_style());
    }
    let ph = plot_area.height;
    let ticks: &[usize] = if ph >= 5 {
        &[0, 1, 2, 3, 4]
    } else if ph >= 3 {
        &[0, 2, 4]
    } else {
        &[0, 4]
    };
    let label_w = axis_x.saturating_sub(area.x) as usize;
    for &i in ticks {
        let pct = 100 - i * 25;
        let y = plot_area.y + (ph.saturating_sub(1) * i as u16 / 4);
        if y < plot_area.bottom() {
            let lbl = format!("{pct}%");
            buf.set_string(area.x, y, format!("{lbl:>label_w$}"), palette.dim_style());
            buf.set_string(axis_x, y, "┤", palette.divider_style());
        }
    }

    let ram_y = val_to_row(ram_disp, plot_area);
    let swap_y = val_to_row(swap_disp, plot_area);
    if swap_disp > 1.0 && swap_y != ram_y {
        buf.set_string(
            axis_x,
            swap_y,
            if ascii { ">" } else { "▸" },
            Style::default().fg(if palette.no_color {
                Color::Reset
            } else {
                palette.balanced
            }),
        );
    }
    buf.set_string(
        axis_x,
        ram_y,
        if ascii { ">" } else { "▶" },
        Style::default()
            .fg(if palette.no_color {
                Color::Reset
            } else {
                palette.primary
            })
            .add_modifier(Modifier::BOLD),
    );
}

fn render_power_right_axis(
    plot_area: Rect,
    buf: &mut Buffer,
    pwr_ceil: f32,
    pwr_disp_pct: f32,
    ascii: bool,
    palette: &ThemePalette,
) {
    let axis_x = plot_area.right();
    for y in plot_area.y..plot_area.bottom() {
        buf.set_string(axis_x, y, "│", palette.divider_style());
    }
    let ph = plot_area.height;
    let ticks: &[usize] = if ph >= 5 {
        &[0, 1, 2, 3, 4]
    } else if ph >= 3 {
        &[0, 2, 4]
    } else {
        &[0, 4]
    };
    for &i in ticks {
        let w_val = pwr_ceil * (1.0 - i as f32 / 4.0);
        let y = plot_area.y + (ph.saturating_sub(1) * i as u16 / 4);
        if y < plot_area.bottom() {
            buf.set_string(axis_x, y, "├", palette.divider_style());
            let label = format!("{:>3}W", w_val.round() as u32);
            let style = if palette.no_color {
                palette.dim_style()
            } else {
                Style::default().fg(lerp_rgb(palette.text_dim, palette.accent, 0.55))
            };
            buf.set_string(axis_x + 1, y, &label, style);
        }
    }

    let pwr_y = val_to_row(pwr_disp_pct, plot_area);
    buf.set_string(
        axis_x,
        pwr_y,
        if ascii { "<" } else { "◀" },
        Style::default()
            .fg(if palette.no_color {
                Color::Reset
            } else {
                palette.accent
            })
            .add_modifier(Modifier::BOLD),
    );
}

// =============================================================================
// Shared Overlays, Bottom Ruler & Raster Helpers
// =============================================================================

#[allow(clippy::too_many_arguments)]
fn render_shared_bottom_ruler(
    plot_area: Rect,
    ruler_y: u16,
    buf: &mut Buffer,
    has_left_axis: bool,
    has_right_axis: bool,
    left_axis_x: u16,
    props: &MemNetGraphProps<'_>,
) {
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    if has_left_axis {
        buf.set_string(left_axis_x, ruler_y, "└", props.palette.divider_style());
    }
    if has_right_axis {
        buf.set_string(
            plot_area.right(),
            ruler_y,
            "┘",
            props.palette.divider_style(),
        );
    }

    let scroll_shift = if !props.reduced_motion && props.scrub_frame.is_none() {
        (props.phase_secs * 2.0).floor() as usize
    } else {
        0
    };
    for cx in 0..plot_area.width as usize {
        let ch = if (cx + scroll_shift).is_multiple_of(6) {
            "┴"
        } else {
            "─"
        };
        buf.set_string(
            plot_area.x + cx as u16,
            ruler_y,
            ch,
            props.palette.divider_style(),
        );
    }

    let pw = plot_area.width;
    let badge = if let Some(sf) = props.scrub_frame {
        let arrow = if ascii { "<" } else { "◀" };
        format!(" {} T-{}s ", arrow, sf.secs_ago)
    } else {
        let dot = if ascii { "*" } else { "◉" };
        format!(" {} LIVE ", dot)
    };
    let badge_w = badge.chars().count() as u16;
    let badge_x = plot_area.right().saturating_sub(badge_w);

    if pw >= 26 {
        let labels: &[(f32, &str)] = if props.zoomed && pw >= 58 {
            &[
                (0.0, "-90s"),
                (1.0 / 6.0, "-75s"),
                (2.0 / 6.0, "-60s"),
                (3.0 / 6.0, "-45s"),
                (4.0 / 6.0, "-30s"),
                (5.0 / 6.0, "-15s"),
            ]
        } else {
            &[(0.0, "-90s"), (1.0 / 3.0, "-60s"), (2.0 / 3.0, "-30s")]
        };
        for &(frac, txt) in labels {
            let lx = plot_area.x + ((pw.saturating_sub(1) as f32) * frac).round() as u16;
            let lw = txt.chars().count() as u16;
            if lx + lw + 1 < badge_x {
                buf.set_string(lx, ruler_y, txt, props.palette.dim_style());
            }
        }
    }

    if pw >= badge_w + 2 {
        let badge_style = if props.scrub_frame.is_some() {
            props.palette.badge_style(props.palette.accent)
        } else if props.palette.no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            let fg = if props.reduced_motion {
                props.palette.success
            } else {
                pulse_color(
                    props.palette.success,
                    props.palette.primary,
                    props.phase_secs,
                    0.9,
                )
            };
            Style::default().fg(fg).add_modifier(Modifier::BOLD)
        };
        buf.set_string(badge_x, ruler_y, &badge, badge_style);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_peak_callout(
    buf: &mut Buffer,
    plot_area: Rect,
    pk_dx: usize,
    pk_dy: usize,
    tag: &str,
    prefer_above: bool,
    scrub_cx: Option<usize>,
    props: &MemNetGraphProps<'_>,
    panel_bg: Color,
    can_blend: bool,
    ascii: bool,
    color: Color,
) {
    let w = plot_area.width as usize;
    let h = plot_area.height as usize;
    let pk_cx = (pk_dx / 2).min(w.saturating_sub(1));
    let pk_cy = (pk_dy / 4).min(h.saturating_sub(1));
    let near_live = w.saturating_sub(pk_cx) <= 4 && props.scrub_frame.is_none();
    let near_scrub = scrub_cx.is_some_and(|scx| scx.abs_diff(pk_cx) <= 5);
    if near_live || near_scrub {
        return;
    }

    let px = plot_area.x + pk_cx as u16;
    let py = plot_area.y + pk_cy as u16;
    let marker = if ascii { "*" } else { "◈" };
    let marker_col = if props.palette.no_color {
        Color::Reset
    } else if props.reduced_motion || !can_blend {
        color
    } else {
        pulse_color(color, Color::Rgb(255, 255, 255), props.phase_secs, 1.3)
    };
    buf.set_string(
        px,
        py,
        marker,
        Style::default()
            .fg(marker_col)
            .bg(panel_bg)
            .add_modifier(Modifier::BOLD),
    );

    let tag_w = tag.chars().count() as u16;
    let tag_y = if prefer_above {
        if pk_cy > 0 {
            py - 1
        } else {
            py + 1
        }
    } else if pk_cy + 1 < h {
        py + 1
    } else {
        py.saturating_sub(1)
    };
    if tag_y >= plot_area.y && tag_y < plot_area.bottom() {
        let tag_x = if px + 2 + tag_w <= plot_area.right() {
            Some(px + 2)
        } else if px > plot_area.x + tag_w {
            Some(px - tag_w - 1)
        } else {
            None
        };
        if let Some(tx) = tag_x {
            buf.set_string(
                tx,
                tag_y,
                tag,
                Style::default()
                    .fg(if props.palette.no_color {
                        Color::Reset
                    } else {
                        color
                    })
                    .bg(panel_bg)
                    .add_modifier(Modifier::BOLD),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_cathode_heads(
    buf: &mut Buffer,
    plot_area: Rect,
    row_a: Option<u16>,
    row_b: Option<u16>,
    col_a: Color,
    col_b: Color,
    props: &MemNetGraphProps<'_>,
    panel_bg: Color,
    can_blend: bool,
    ascii: bool,
) {
    let head_x = plot_area.right() - 1;
    let head_col = |base: Color| -> Color {
        if props.palette.no_color {
            Color::Reset
        } else if props.reduced_motion || !can_blend {
            base
        } else {
            pulse_color(base, Color::Rgb(255, 255, 255), props.phase_secs, 1.5)
        }
    };

    match (row_a, row_b) {
        (Some(ra), Some(rb)) if ra == rb => {
            buf.set_string(
                head_x,
                ra,
                if ascii { "*" } else { "◈" },
                Style::default()
                    .fg(head_col(props.palette.accent))
                    .bg(panel_bg)
                    .add_modifier(Modifier::BOLD),
            );
        }
        (Some(ra), Some(rb)) => {
            buf.set_string(
                head_x,
                ra,
                if ascii { "o" } else { "◉" },
                Style::default()
                    .fg(head_col(col_a))
                    .bg(panel_bg)
                    .add_modifier(Modifier::BOLD),
            );
            buf.set_string(
                head_x,
                rb,
                if ascii { "+" } else { "◎" },
                Style::default()
                    .fg(head_col(col_b))
                    .bg(panel_bg)
                    .add_modifier(Modifier::BOLD),
            );
        }
        (Some(ra), None) => {
            buf.set_string(
                head_x,
                ra,
                if ascii { "o" } else { "◉" },
                Style::default()
                    .fg(head_col(col_a))
                    .bg(panel_bg)
                    .add_modifier(Modifier::BOLD),
            );
        }
        (None, Some(rb)) => {
            buf.set_string(
                head_x,
                rb,
                if ascii { "+" } else { "◎" },
                Style::default()
                    .fg(head_col(col_b))
                    .bg(panel_bg)
                    .add_modifier(Modifier::BOLD),
            );
        }
        (None, None) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_scrub_reticle(
    buf: &mut Buffer,
    plot_area: Rect,
    scx: usize,
    lock_y_a: u16,
    lock_y_b: u16,
    pill: &str,
    col_a: Color,
    col_b: Color,
    props: &MemNetGraphProps<'_>,
    can_blend: bool,
    ascii: bool,
) {
    let rx = plot_area.x + scx as u16;
    let line_sym = if ascii { "|" } else { "┃" };
    let reticle_fg = if props.palette.no_color {
        Color::Reset
    } else if props.reduced_motion || !can_blend {
        props.palette.accent
    } else {
        pulse_color(
            props.palette.accent,
            Color::Rgb(255, 255, 255),
            props.phase_secs,
            1.5,
        )
    };
    for y in plot_area.y..plot_area.bottom() {
        if let Some(cell) = buf.cell_mut((rx, y)) {
            cell.set_symbol(line_sym)
                .set_style(Style::default().fg(reticle_fg).add_modifier(Modifier::BOLD));
        }
    }
    let lock_sym = if ascii { "*" } else { "◈" };
    buf.set_string(
        rx,
        lock_y_a,
        lock_sym,
        Style::default()
            .fg(if props.palette.no_color {
                Color::Reset
            } else {
                col_a
            })
            .add_modifier(Modifier::BOLD),
    );
    buf.set_string(
        rx,
        lock_y_b,
        lock_sym,
        Style::default()
            .fg(if props.palette.no_color {
                Color::Reset
            } else {
                col_b
            })
            .add_modifier(Modifier::BOLD),
    );

    let pill_w = pill.chars().count() as u16;
    if pill_w + 2 <= plot_area.width {
        let pill_x = if scx >= pill_w as usize + 2 {
            rx.saturating_sub(pill_w + 1)
        } else {
            (rx + 2).min(plot_area.right().saturating_sub(pill_w))
        };
        let pill_y = if plot_area.height >= 4 {
            plot_area.y + 1
        } else {
            plot_area.y
        };
        if pill_x >= plot_area.x && pill_x + pill_w <= plot_area.right() {
            buf.set_string(
                pill_x,
                pill_y,
                pill,
                props.palette.badge_style(props.palette.accent),
            );
        }
    }
}

fn sanitize_nonneg(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        0.0
    }
}

fn sanitize_nonneg_vec(q: &VecDeque<f32>) -> Vec<f32> {
    q.iter().copied().map(sanitize_nonneg).collect()
}

fn sanitize_pct(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

fn rx_norm_to_dy(norm: f32, center_dy: usize) -> usize {
    let n = norm.clamp(0.0, 1.0);
    ((1.0 - n) * center_dy as f32)
        .round()
        .clamp(0.0, center_dy as f32) as usize
}

fn tx_norm_to_dy(norm: f32, center_dy: usize, dot_h: usize) -> usize {
    let n = norm.clamp(0.0, 1.0);
    let span = dot_h.saturating_sub(1 + center_dy) as f32;
    (center_dy as f32 + n * span)
        .round()
        .clamp(center_dy as f32, dot_h.saturating_sub(1) as f32) as usize
}

fn val_to_dy(val: f32, dot_h: usize) -> usize {
    let norm = val.clamp(0.0, 100.0) / 100.0;
    let dy = ((1.0 - norm) * dot_h.saturating_sub(1) as f32).round() as usize;
    dy.min(dot_h.saturating_sub(1))
}

fn val_to_row(val: f32, area: Rect) -> u16 {
    let norm = val.clamp(0.0, 100.0) / 100.0;
    let row = ((1.0 - norm) * area.height.saturating_sub(1) as f32).round() as u16;
    area.y + row.min(area.height.saturating_sub(1))
}

fn set_net_bit(
    grid: &mut [NetCell],
    w: usize,
    h: usize,
    dx: usize,
    dy: usize,
    f: impl FnOnce(&mut NetCell, u8),
) {
    let cx = dx / 2;
    let cy = dy / 4;
    if cx < w && cy < h {
        f(&mut grid[cy * w + cx], BRAILLE_BITS[dx & 1][dy & 3]);
    }
}

fn set_net_curve_dot(
    grid: &mut [NetCell],
    w: usize,
    h: usize,
    dx: usize,
    dy: usize,
    norm: f32,
    is_rx: bool,
) {
    set_net_bit(grid, w, h, dx, dy, |c, b| {
        if is_rx {
            c.rx_bits |= b;
            c.rx_norm_max = c.rx_norm_max.max(norm);
        } else {
            c.tx_bits |= b;
            c.tx_norm_max = c.tx_norm_max.max(norm);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn rasterize_net_gapless(
    grid: &mut [NetCell],
    w: usize,
    h: usize,
    dx: usize,
    py: usize,
    cy: usize,
    norm: f32,
    is_rx: bool,
) {
    let diff = py.abs_diff(cy);
    if diff <= 1 {
        set_net_curve_dot(grid, w, h, dx, cy, norm, is_rx);
        return;
    }
    let mid = (py + cy) / 2;
    let prev_x = dx.saturating_sub(1);
    for y in py.min(mid)..=py.max(mid) {
        set_net_curve_dot(grid, w, h, prev_x, y, norm, is_rx);
    }
    for y in mid.min(cy)..=mid.max(cy) {
        set_net_curve_dot(grid, w, h, dx, y, norm, is_rx);
    }
}

fn rasterize_net_ema(
    grid: &mut [NetCell],
    w: usize,
    h: usize,
    ema_dy: &[Option<usize>],
    is_rx: bool,
) {
    let mut prev: Option<usize> = None;
    for (dx, maybe_dy) in ema_dy.iter().enumerate() {
        let Some(cy) = *maybe_dy else {
            prev = None;
            continue;
        };
        if dx % 4 < 2 {
            let set = |c: &mut NetCell, b: u8| {
                if is_rx {
                    c.rx_ema_bits |= b;
                } else {
                    c.tx_ema_bits |= b;
                }
            };
            if let Some(py) = prev {
                for y in py.min(cy)..=py.max(cy) {
                    set_net_bit(grid, w, h, dx, y, set);
                }
            } else {
                set_net_bit(grid, w, h, dx, cy, set);
            }
        }
        prev = Some(cy);
    }
}

fn set_pr_bit(
    grid: &mut [PowerRamCell],
    w: usize,
    h: usize,
    dx: usize,
    dy: usize,
    f: impl FnOnce(&mut PowerRamCell, u8),
) {
    let cx = dx / 2;
    let cy = dy / 4;
    if cx < w && cy < h {
        f(&mut grid[cy * w + cx], BRAILLE_BITS[dx & 1][dy & 3]);
    }
}

fn set_pr_curve_dot(
    grid: &mut [PowerRamCell],
    w: usize,
    h: usize,
    dx: usize,
    dy: usize,
    val: f32,
    is_ram: bool,
) {
    set_pr_bit(grid, w, h, dx, dy, |c, b| {
        if is_ram {
            c.ram_bits |= b;
            c.ram_val_max = c.ram_val_max.max(val);
        } else {
            c.pwr_bits |= b;
            c.pwr_norm_max = c.pwr_norm_max.max(val);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn rasterize_pr_gapless(
    grid: &mut [PowerRamCell],
    w: usize,
    h: usize,
    dx: usize,
    py: usize,
    cy: usize,
    val: f32,
    is_ram: bool,
) {
    let diff = py.abs_diff(cy);
    if diff <= 1 {
        set_pr_curve_dot(grid, w, h, dx, cy, val, is_ram);
        return;
    }
    let mid = (py + cy) / 2;
    let prev_x = dx.saturating_sub(1);
    for y in py.min(mid)..=py.max(mid) {
        set_pr_curve_dot(grid, w, h, prev_x, y, val, is_ram);
    }
    for y in mid.min(cy)..=mid.max(cy) {
        set_pr_curve_dot(grid, w, h, dx, y, val, is_ram);
    }
}

fn find_global_peak(
    norms: &[Option<f32>],
    dys: &[Option<usize>],
    ceil: f32,
    log_scale: bool,
) -> Option<PeakPoint> {
    let mut best: Option<PeakPoint> = None;
    for dx in 0..norms.len() {
        if let (Some(norm), Some(dy)) = (norms[dx], dys[dx]) {
            if best.is_none_or(|b| norm > b.norm) {
                let raw_val = invert_rate_norm(norm, ceil, log_scale);
                best = Some(PeakPoint {
                    dx,
                    dy,
                    norm,
                    raw_val,
                });
            }
        }
    }
    best
}

fn find_local_peaks(
    norms: &[Option<f32>],
    dys: &[Option<usize>],
    dot_w: usize,
    ceil: f32,
    log_scale: bool,
    min_norm: f32,
) -> Vec<PeakPoint> {
    let mut candidates = Vec::new();
    for dx in 0..norms.len() {
        let (Some(norm), Some(dy)) = (norms[dx], dys[dx]) else {
            continue;
        };
        if norm < min_norm {
            continue;
        }
        let left = dx.saturating_sub(4);
        let right = (dx + 4).min(norms.len().saturating_sub(1));
        if (left..=right).all(|nx| norms[nx].is_none_or(|nv| norm >= nv - 0.005)) {
            candidates.push(PeakPoint {
                dx,
                dy,
                norm,
                raw_val: invert_rate_norm(norm, ceil, log_scale),
            });
        }
    }
    candidates.sort_by(|a, b| b.norm.total_cmp(&a.norm));
    let min_sep = (dot_w / 6).max(6);
    let mut chosen: Vec<PeakPoint> = Vec::with_capacity(3);
    for cand in candidates {
        if chosen.iter().all(|c| c.dx.abs_diff(cand.dx) >= min_sep) {
            chosen.push(cand);
            if chosen.len() >= 3 {
                break;
            }
        }
    }
    chosen
}

fn find_global_pct_peak(
    vals: &[Option<f32>],
    dys: &[Option<usize>],
) -> Option<(usize, usize, f32)> {
    let mut best: Option<(usize, usize, f32)> = None;
    for dx in 0..vals.len() {
        if let (Some(v), Some(dy)) = (vals[dx], dys[dx]) {
            if best.is_none_or(|b| v > b.2) {
                best = Some((dx, dy, v));
            }
        }
    }
    best
}

fn find_local_pct_peaks(
    vals: &[Option<f32>],
    dys: &[Option<usize>],
    dot_w: usize,
) -> Vec<(usize, usize, f32)> {
    let mut candidates = Vec::new();
    for dx in 0..vals.len() {
        let (Some(v), Some(dy)) = (vals[dx], dys[dx]) else {
            continue;
        };
        if v < 14.0 {
            continue;
        }
        let left = dx.saturating_sub(4);
        let right = (dx + 4).min(vals.len().saturating_sub(1));
        if (left..=right).all(|nx| vals[nx].is_none_or(|nv| v >= nv - 0.01)) {
            candidates.push((dx, dy, v));
        }
    }
    candidates.sort_by(|a, b| b.2.total_cmp(&a.2));
    let min_sep = (dot_w / 6).max(6);
    let mut chosen: Vec<(usize, usize, f32)> = Vec::with_capacity(3);
    for cand in candidates {
        if chosen.iter().all(|c| c.0.abs_diff(cand.0) >= min_sep) {
            chosen.push(cand);
            if chosen.len() >= 3 {
                break;
            }
        }
    }
    chosen
}
