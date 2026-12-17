use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, TAU};

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

use crate::telemetry::HistoryFrame;
use crate::ui::animation::{lerp_rgb, pulse_color};
use crate::ui::icons::GlyphMode;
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

/// Rendering parameters for the dual-channel Braille telemetry oscilloscope.
pub struct TelemetryGraphProps<'a> {
    pub cpu_history: &'a VecDeque<f32>,
    pub temp_history: &'a VecDeque<f32>,
    pub cpu_live: f32,
    pub temp_live: f32,
    pub sample_pulse_age: f32,
    pub scrub_frame: Option<HistoryFrame>,
    pub focused: bool,
    pub zoomed: bool,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub glyph_mode: GlyphMode,
    pub palette: &'a ThemePalette,
}

/// Fritsch-Carlson monotone cubic Hermite spline interpolator on `[0, n-1]`.
/// Guarantees C1 smoothness without overshoot or ringing on steep spikes.
#[derive(Debug, Clone)]
pub(crate) struct MonotoneSpline {
    y: Vec<f32>,
    m: Vec<f32>,
    min_val: f32,
    max_val: f32,
}

impl MonotoneSpline {
    pub(crate) fn new(samples: &[f32]) -> Self {
        Self::with_bounds(samples, 0.0, 100.0)
    }

    pub(crate) fn with_bounds(samples: &[f32], min_val: f32, max_val: f32) -> Self {
        let (lo, hi) = if min_val <= max_val {
            (min_val, max_val)
        } else {
            (max_val, min_val)
        };
        let y: Vec<f32> = samples
            .iter()
            .map(|&v| if v.is_finite() { v.clamp(lo, hi) } else { lo })
            .collect();
        let n = y.len();
        if n == 0 {
            return Self {
                y: Vec::new(),
                m: Vec::new(),
                min_val: lo,
                max_val: hi,
            };
        }
        if n == 1 {
            return Self {
                y,
                m: vec![0.0],
                min_val: lo,
                max_val: hi,
            };
        }

        let mut d = Vec::with_capacity(n - 1);
        for i in 0..(n - 1) {
            d.push(y[i + 1] - y[i]);
        }

        let mut m = vec![0.0; n];
        m[0] = d[0];
        m[n - 1] = d[n - 2];
        for i in 1..(n - 1) {
            if d[i - 1] * d[i] > 0.0 {
                m[i] = 0.5 * (d[i - 1] + d[i]);
            } else {
                m[i] = 0.0;
            }
        }

        for i in 0..(n - 1) {
            if d[i].abs() < 1e-6 {
                m[i] = 0.0;
                m[i + 1] = 0.0;
            } else {
                let alpha = (m[i] / d[i]).max(0.0);
                let beta = (m[i + 1] / d[i]).max(0.0);
                let norm2 = alpha * alpha + beta * beta;
                if norm2 > 9.0 {
                    let tau = 3.0 / norm2.sqrt();
                    m[i] = tau * alpha * d[i];
                    m[i + 1] = tau * beta * d[i];
                }
            }
        }

        Self {
            y,
            m,
            min_val: lo,
            max_val: hi,
        }
    }

    pub(crate) fn eval(&self, t: f32) -> f32 {
        let n = self.y.len();
        if n == 0 {
            return self.min_val;
        }
        if n == 1 {
            return self.y[0];
        }
        let max_t = (n - 1) as f32;
        let clamped_t = t.clamp(0.0, max_t);
        let i = (clamped_t.floor() as usize).min(n - 2);
        let u = (clamped_t - i as f32).clamp(0.0, 1.0);
        let u2 = u * u;
        let u3 = u2 * u;

        let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
        let h10 = u3 - 2.0 * u2 + u;
        let h01 = -2.0 * u3 + 3.0 * u2;
        let h11 = u3 - u2;

        let val = h00 * self.y[i] + h10 * self.m[i] + h01 * self.y[i + 1] + h11 * self.m[i + 1];
        val.clamp(self.min_val, self.max_val)
    }
}

/// Compute exponential moving average over clamped `[0, 100]` samples.
pub(crate) fn compute_ema(samples: &[f32], alpha: f32) -> Vec<f32> {
    compute_ema_bounded(samples, alpha, 0.0, 100.0)
}

/// Compute exponential moving average over clamped `[min_val, max_val]` samples.
pub(crate) fn compute_ema_bounded(
    samples: &[f32],
    alpha: f32,
    min_val: f32,
    max_val: f32,
) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    let (lo, hi) = if min_val <= max_val {
        (min_val, max_val)
    } else {
        (max_val, min_val)
    };
    let a = alpha.clamp(0.01, 1.0);
    let mut out = Vec::with_capacity(samples.len());
    let first = if samples[0].is_finite() {
        samples[0].clamp(lo, hi)
    } else {
        lo
    };
    let mut acc = first;
    out.push(acc);
    for &s in &samples[1..] {
        let v = if s.is_finite() { s.clamp(lo, hi) } else { acc };
        acc = a * v + (1.0 - a) * acc;
        out.push(acc);
    }
    out
}

#[derive(Clone, Copy, Default)]
struct ScopeCell {
    grid_bits: u8,
    horizon_bits: u8,
    standby_bits: u8,
    cpu_fill_bits: u8,
    temp_aura_bits: u8,
    ema_bits: u8,
    cpu_bits: u8,
    temp_bits: u8,
    spark_bits: u8,
    cpu_val_max: f32,
    temp_val_max: f32,
    fill_wave_acc: f32,
    fill_wave_cnt: u8,
    spark_energy: f32,
    bg_glow_cpu: f32,
    bg_glow_temp: f32,
}

#[derive(Clone, Copy)]
struct PeakCandidate {
    dx: usize,
    dy: usize,
    val: f32,
}

/// Render the multi-layered cybernetic dual-channel Braille telemetry oscilloscope.
pub fn render_telemetry_scope(area: Rect, buf: &mut Buffer, props: &TelemetryGraphProps<'_>) {
    if area.width < 10 || area.height < 3 {
        return;
    }

    let panel_bg = props.palette.panel_bg(props.focused, false);
    buf.set_style(area, Style::default().bg(panel_bg));

    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let can_blend = can_rgb_blend(props.palette, panel_bg);

    // 1) Responsive Instrumentation Framing
    let mut show_left_axis = area.width >= 28;
    let mut show_right_axis = area.width >= 44;
    let mut show_bottom_ruler = area.height >= 6;

    let mut left_w = if show_left_axis { 5u16 } else { 0 };
    let mut right_w = if show_right_axis { 5u16 } else { 0 };
    let mut bottom_h = if show_bottom_ruler { 1u16 } else { 0 };

    let mut plot_area = Rect::new(
        area.x + left_w,
        area.y,
        area.width.saturating_sub(left_w + right_w),
        area.height.saturating_sub(bottom_h),
    );
    if plot_area.width < 6 || plot_area.height < 2 {
        show_left_axis = false;
        show_right_axis = false;
        show_bottom_ruler = false;
        left_w = 0;
        right_w = 0;
        bottom_h = 0;
        plot_area = area;
    }

    let mut cpu_pts: Vec<f32> = props
        .cpu_history
        .iter()
        .copied()
        .map(|v| {
            if v.is_finite() {
                v.clamp(0.0, 100.0)
            } else {
                0.0
            }
        })
        .collect();
    let mut temp_pts: Vec<f32> = props
        .temp_history
        .iter()
        .copied()
        .map(|v| {
            if v.is_finite() {
                v.clamp(0.0, 100.0)
            } else {
                0.0
            }
        })
        .collect();

    let cpu_live = if props.cpu_live.is_finite() {
        props.cpu_live.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let temp_live = if props.temp_live.is_finite() {
        props.temp_live.clamp(0.0, 100.0)
    } else {
        0.0
    };

    if props.scrub_frame.is_none() {
        if let Some(last) = cpu_pts.last_mut() {
            *last = cpu_live;
        }
        if let Some(last) = temp_pts.last_mut() {
            *last = temp_live;
        }
    }

    let (cpu_display, temp_display) = if let Some(frame) = props.scrub_frame {
        (frame.cpu.clamp(0.0, 100.0), frame.temp.clamp(0.0, 100.0))
    } else {
        (cpu_live, temp_live)
    };

    if show_left_axis {
        render_left_axis(area, plot_area, buf, cpu_display, ascii, props.palette);
    }
    if show_right_axis {
        render_right_axis(plot_area, buf, temp_display, ascii, props.palette);
    }
    if show_bottom_ruler {
        render_bottom_ruler(area, plot_area, buf, left_w > 0, right_w > 0, props, ascii);
    }

    let _ = bottom_h;
    let w = plot_area.width as usize;
    let h = plot_area.height as usize;
    let dot_w = w * 2;
    let dot_h = h * 4;
    if dot_w < 2 || dot_h < 4 {
        return;
    }

    // 2) Monotone Cubic Splines & EMA-7
    let cpu_spline = MonotoneSpline::new(&cpu_pts);
    let temp_spline = MonotoneSpline::new(&temp_pts);
    let ema_pts = compute_ema(&cpu_pts, 0.25);
    let ema_spline = MonotoneSpline::new(&ema_pts);

    let cpu_start_tx = HISTORY_WINDOW - cpu_pts.len() as f32;
    let temp_start_tx = HISTORY_WINDOW - temp_pts.len() as f32;
    let max_tx = HISTORY_WINDOW - 1.0;

    let mut cpu_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut cpu_val: Vec<Option<f32>> = vec![None; dot_w];
    let mut temp_dy: Vec<Option<usize>> = vec![None; dot_w];
    let mut temp_val: Vec<Option<f32>> = vec![None; dot_w];
    let mut ema_dy: Vec<Option<usize>> = vec![None; dot_w];

    let mut data_start_dx: Option<usize> = None;

    for dx in 0..dot_w {
        let tx = if dot_w > 1 {
            (dx as f32 / (dot_w - 1) as f32) * max_tx
        } else {
            max_tx
        };

        if cpu_pts.len() >= 2 && tx >= cpu_start_tx {
            if data_start_dx.is_none() {
                data_start_dx = Some(dx);
            }
            let val = cpu_spline.eval(tx - cpu_start_tx);
            cpu_val[dx] = Some(val);
            cpu_dy[dx] = Some(val_to_dy(val, dot_h));

            let e_val = ema_spline.eval(tx - cpu_start_tx);
            ema_dy[dx] = Some(val_to_dy(e_val, dot_h));
        } else if cpu_pts.len() == 1 && dx + 2 >= dot_w {
            if data_start_dx.is_none() {
                data_start_dx = Some(dx);
            }
            let val = cpu_pts[0];
            cpu_val[dx] = Some(val);
            cpu_dy[dx] = Some(val_to_dy(val, dot_h));
            ema_dy[dx] = cpu_dy[dx];
        } else if cpu_pts.is_empty() && props.scrub_frame.is_none() && dx + 2 >= dot_w {
            cpu_val[dx] = Some(cpu_live);
            cpu_dy[dx] = Some(val_to_dy(cpu_live, dot_h));
        }

        if temp_pts.len() >= 2 && tx >= temp_start_tx {
            let val = temp_spline.eval(tx - temp_start_tx);
            temp_val[dx] = Some(val);
            temp_dy[dx] = Some(val_to_dy(val, dot_h));
        } else if temp_pts.len() == 1 && dx + 2 >= dot_w {
            let val = temp_pts[0];
            temp_val[dx] = Some(val);
            temp_dy[dx] = Some(val_to_dy(val, dot_h));
        }
    }

    let scrub_cx = props.scrub_frame.map(|frame| {
        let scrub_tx = (max_tx - frame.secs_ago as f32).clamp(0.0, max_tx);
        let s_dx = ((scrub_tx / max_tx) * (dot_w.saturating_sub(1)) as f32).round() as usize;
        (s_dx / 2).min(w.saturating_sub(1))
    });

    // 3) Multi-Layer Per-Cell Braille Compositor
    let mut grid = vec![ScopeCell::default(); w * h];
    let anim_phase = if props.reduced_motion {
        0.0
    } else {
        props.phase_secs
    };

    // Layer 0: Oscilloscope micro-grid, 80°C thermal danger horizon, & standby carrier wave
    for pct in [25.0f32, 50.0, 75.0] {
        let gy = val_to_dy(pct, dot_h);
        for dx in (0..dot_w).step_by(6) {
            set_cell_bit(&mut grid, w, h, dx, gy, |c, b| c.grid_bits |= b);
        }
    }
    for guide_tx in [30.0f32, 60.0] {
        let gx = ((guide_tx / max_tx) * (dot_w.saturating_sub(1)) as f32).round() as usize;
        for dy in (0..dot_h).step_by(4) {
            set_cell_bit(&mut grid, w, h, gx, dy, |c, b| c.grid_bits |= b);
        }
    }

    // Dashed 80°C thermal threshold horizon
    let horizon_dy = val_to_dy(80.0, dot_h);
    for dx in 0..dot_w {
        if dx % 6 < 2 {
            set_cell_bit(&mut grid, w, h, dx, horizon_dy, |c, b| c.horizon_bits |= b);
        }
    }

    // Standby carrier wave in unrecorded left portion
    let carrier_limit = match data_start_dx {
        Some(start_dx) => start_dx.saturating_sub(2),
        None => dot_w,
    };
    if carrier_limit >= 4 {
        for dx in (0..carrier_limit).step_by(2) {
            let carrier_val = 11.0
                + 4.0
                    * (dx as f32 * 0.11 - anim_phase * 2.1).sin()
                    * (dx as f32 * 0.04 + anim_phase * 0.65).cos();
            let cdy = val_to_dy(carrier_val, dot_h);
            set_cell_bit(&mut grid, w, h, dx, cdy, |c, b| c.standby_bits |= b);
        }
        if let Some(start_dx) = data_start_dx {
            if start_dx > 0 {
                for dy in (0..dot_h).step_by(3) {
                    set_cell_bit(&mut grid, w, h, start_dx - 1, dy, |c, b| c.grid_bits |= b);
                }
            }
        }
    }

    // Layer 1: Bayer 4x4 Ordered-Dithered Liquid Plasma CPU Fill
    for (dx, maybe_top) in cpu_dy.iter().enumerate() {
        let Some(top_dy) = *maybe_top else {
            continue;
        };
        let span = (dot_h.saturating_sub(top_dy)).max(1) as f32;
        for off in 0..=6usize {
            let dy = top_dy + off;
            if dy >= dot_h {
                break;
            }
            let glow = (1.0 - off as f32 / 7.0) * 0.12;
            let idx = (dy / 4) * w + (dx / 2);
            if idx < grid.len() {
                grid[idx].bg_glow_cpu = grid[idx].bg_glow_cpu.max(glow);
            }
        }
        let start_dy = (top_dy + 3).min(dot_h);
        for dy in start_dy..dot_h {
            let depth = (dy - top_dy) as f32 / span;
            let base_density = 0.66 * (1.0 - depth).powf(0.85) + 0.10;
            let w1 = (dx as f32 * 0.14 - dy as f32 * 0.22 - anim_phase * 2.8).sin();
            let w2 = (dx as f32 * 0.08 + dy as f32 * 0.16 - anim_phase * 1.6).cos();
            let wave = 0.5 * (w1 + w2);
            let density = (base_density + wave * 0.14).clamp(0.04, 0.88);
            if BAYER4[dy & 3][dx & 3] < density {
                let idx = (dy / 4) * w + (dx / 2);
                if idx < grid.len() {
                    grid[idx].cpu_fill_bits |= BRAILLE_BITS[dx & 1][dy & 3];
                    grid[idx].fill_wave_acc += 0.5 + 0.5 * wave;
                    grid[idx].fill_wave_cnt = grid[idx].fill_wave_cnt.saturating_add(1);
                }
            }
        }
    }

    // Layer 2: Glowing Thermal Aura Ribbon (Temp°C)
    for (dx, maybe_top) in temp_dy.iter().enumerate() {
        let Some(t_dy) = *maybe_top else {
            continue;
        };
        for off in 2..=8usize {
            let dy = t_dy + off;
            if dy >= dot_h {
                break;
            }
            let taper = 1.0 - (off - 2) as f32 / 7.0;
            let idx = (dy / 4) * w + (dx / 2);
            if idx < grid.len() {
                grid[idx].bg_glow_temp = grid[idx].bg_glow_temp.max(taper * 0.10);
            }
            let conv = (dx as f32 * 0.10 + dy as f32 * 0.28 + anim_phase * 2.1).sin();
            let density = (0.48 * taper + conv * 0.14).clamp(0.05, 0.75);
            if BAYER4[dy & 3][dx & 3] < density {
                set_cell_bit(&mut grid, w, h, dx, dy, |c, b| c.temp_aura_bits |= b);
            }
        }
    }

    // Layer 3: CPU EMA-7 Ghost Trend Spine
    let mut prev_ema_dy: Option<usize> = None;
    for (dx, maybe_dy) in ema_dy.iter().enumerate() {
        let Some(cy) = *maybe_dy else {
            prev_ema_dy = None;
            continue;
        };
        if dx % 4 < 2 {
            if let Some(py) = prev_ema_dy {
                let lo = py.min(cy);
                let hi = py.max(cy);
                for y in lo..=hi {
                    set_cell_bit(&mut grid, w, h, dx, y, |c, b| c.ema_bits |= b);
                }
            } else {
                set_cell_bit(&mut grid, w, h, dx, cy, |c, b| c.ema_bits |= b);
            }
        }
        prev_ema_dy = Some(cy);
    }

    // Layer 4: Primary CPU% and Temp°C Monotone Splines (Gapless)
    let mut prev_cpu: Option<usize> = None;
    for (dx, maybe_dy) in cpu_dy.iter().enumerate() {
        let Some(cy) = *maybe_dy else {
            prev_cpu = None;
            continue;
        };
        let val = cpu_val[dx].unwrap_or(0.0);
        if let Some(py) = prev_cpu {
            rasterize_gapless_segment(
                &mut grid,
                w,
                h,
                dx,
                py,
                cy,
                val,
                true,
                plot_area.height >= 6,
            );
        } else {
            set_curve_dot(&mut grid, w, h, dx, cy, val, true);
        }
        prev_cpu = Some(cy);
    }

    let mut prev_temp: Option<usize> = None;
    for (dx, maybe_dy) in temp_dy.iter().enumerate() {
        let Some(cy) = *maybe_dy else {
            prev_temp = None;
            continue;
        };
        let val = temp_val[dx].unwrap_or(0.0);
        if let Some(py) = prev_temp {
            rasterize_gapless_segment(&mut grid, w, h, dx, py, cy, val, false, false);
        } else {
            set_curve_dot(&mut grid, w, h, dx, cy, val, false);
        }
        prev_temp = Some(cy);
    }

    // Collect global peak & local peaks for rising telemetry sparks and peak callout
    let global_peak = find_global_cpu_peak(&cpu_val, &cpu_dy);
    if !props.reduced_motion {
        let spark_peaks = find_local_cpu_peaks(&cpu_val, &cpu_dy, dot_w);
        for pk in spark_peaks {
            for s in 0..3usize {
                let seed = pk.dx as f32 * 0.37 + s as f32 * 2.094;
                let speed = 0.55 + s as f32 * 0.18 + (pk.val / 100.0) * 0.35;
                let cycle = (props.phase_secs * speed + seed).rem_euclid(1.0);
                let rise = 1.5 + cycle * (6.0 + (pk.val / 100.0) * 6.0);
                let sway = (cycle * TAU + seed).sin() * 2.2;
                let sx = (pk.dx as f32 + sway).round();
                let sy = (pk.dy as f32 - rise).round();
                if sx >= 0.0 && sx < dot_w as f32 && sy >= 0.0 && sy < dot_h as f32 {
                    let energy = (1.0 - cycle).powf(1.4);
                    set_cell_bit(&mut grid, w, h, sx as usize, sy as usize, |c, b| {
                        c.spark_bits |= b;
                        c.spark_energy = c.spark_energy.max(energy);
                    });
                }
            }
        }

        // Heartbeat Sonar Ring around live CPU tip
        if props.scrub_frame.is_none() {
            if let Some(live_dy) = cpu_dy.last().copied().flatten() {
                let pulse_t = if props.sample_pulse_age < 0.75 {
                    Some(props.sample_pulse_age / 0.75)
                } else if props.sample_pulse_age >= 5.0 {
                    let local = props.phase_secs.rem_euclid(1.6);
                    (local < 0.75).then_some(local / 0.75)
                } else {
                    None
                };
                if let Some(pt) = pulse_t {
                    let radius = 1.5 + pt * 7.5;
                    let cx_f = (dot_w - 1) as f32;
                    let cy_f = live_dy as f32;
                    let energy = (1.0 - pt).powf(1.5);
                    for step in 0..=20 {
                        let theta = FRAC_PI_2 + (step as f32 / 20.0) * std::f32::consts::PI;
                        let px = (cx_f + radius * theta.cos()).round();
                        let py = (cy_f + radius * theta.sin()).round();
                        if px >= 0.0 && px < dot_w as f32 && py >= 0.0 && py < dot_h as f32 {
                            set_cell_bit(&mut grid, w, h, px as usize, py as usize, |c, b| {
                                c.spark_bits |= b;
                                c.spark_energy = c.spark_energy.max(energy * 0.95);
                            });
                        }
                    }
                }
            }
        }
    }

    // 4) Unified Final Compositor & Animated Shader Pass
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

    let cpu_speed = 0.34 + (cpu_live / 100.0) * 0.28;
    let comet1 = (props.phase_secs * cpu_speed).rem_euclid(1.3) - 0.15;
    let comet2 = (props.phase_secs * cpu_speed + 0.65).rem_euclid(1.3) - 0.15;
    let temp_comet_u = (props.phase_secs * 0.23 + 0.3).rem_euclid(1.3) - 0.15;

    let alert_pulse = if props.reduced_motion {
        0.5
    } else {
        0.5 + 0.5 * (props.phase_secs * 3.2).sin()
    };

    let mut scan_cpu_cy: Option<usize> = None;
    let mut scan_temp_cy: Option<usize> = None;

    for cy in 0..h {
        let u_y = if h > 1 {
            1.0 - (cy as f32 / (h - 1) as f32)
        } else {
            0.5
        };
        for cx in 0..w {
            let idx = cy * w + cx;
            let cell_data = grid[idx];
            let u_x = if w > 1 {
                cx as f32 / (w - 1) as f32
            } else {
                1.0
            };

            if Some(cx) == scan_cx {
                if cell_data.cpu_bits != 0 && scan_cpu_cy.is_none() {
                    scan_cpu_cy = Some(cy);
                }
                if cell_data.temp_bits != 0 && scan_temp_cy.is_none() {
                    scan_temp_cy = Some(cy);
                }
            }

            // Asymmetric phosphor radar scan beam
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

            // Compute subtle RGB background bloom (strictly guarded for transparent/ANSI/no_color)
            let mut bg = panel_bg;
            if can_blend {
                if cell_data.bg_glow_cpu > 0.0 {
                    let c = height_cpu_color(props.palette, u_y * 100.0);
                    bg = lerp_rgb(bg, c, cell_data.bg_glow_cpu.min(0.14));
                }
                if cell_data.bg_glow_temp > 0.0 {
                    let c = props.palette.temp_color(temp_display.max(u_y * 100.0));
                    bg = lerp_rgb(bg, c, cell_data.bg_glow_temp.min(0.12));
                }
                if scan_intensity > 0.0 {
                    bg = lerp_rgb(bg, props.palette.primary, scan_intensity * 0.11);
                }
                if temp_display >= 72.0 && u_y >= 0.80 {
                    let heat_t = ((temp_display - 72.0) / 22.0).clamp(0.0, 1.0);
                    bg = lerp_rgb(
                        bg,
                        props.palette.danger,
                        (0.06 + 0.08 * alert_pulse) * heat_t,
                    );
                }
                if let Some(scx) = scrub_cx {
                    if scx.abs_diff(cx) <= 1 {
                        bg = lerp_rgb(bg, props.palette.accent, 0.12);
                    }
                }
            }

            let is_future_scrub = scrub_cx.is_some_and(|scx| cx > scx);

            // Merge Braille dots cleanly: primary curves stay crisp without grid/fill clutter
            let mut radar_dots = 0u8;
            if Some(cx) == scan_cx && cy % 2 == 0 {
                radar_dots = 0x04;
            }
            let combined_bits = if cell_data.cpu_bits != 0 || cell_data.temp_bits != 0 {
                cell_data.cpu_bits | cell_data.temp_bits | cell_data.spark_bits
            } else {
                cell_data.cpu_fill_bits
                    | cell_data.temp_aura_bits
                    | cell_data.ema_bits
                    | cell_data.spark_bits
                    | cell_data.grid_bits
                    | cell_data.horizon_bits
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

            let mut style = if cell_data.cpu_bits != 0 && cell_data.temp_bits != 0 {
                // Dual-channel intersection flare
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let blend = lerp_rgb(props.palette.primary, props.palette.secondary, 0.5);
                    lerp_rgb(blend, Color::Rgb(255, 255, 255), 0.52)
                } else {
                    props.palette.accent
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.cpu_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else {
                    let mut c = height_cpu_color(props.palette, cell_data.cpu_val_max);
                    if !props.reduced_motion && can_blend {
                        let c1 = (1.0 - (u_x - comet1).abs() / 0.065).max(0.0);
                        let c2 = ((1.0 - (u_x - comet2).abs() / 0.055).max(0.0)) * 0.75;
                        let comet = c1.max(c2);
                        let boost = (comet * 0.72 + scan_intensity * 0.50).clamp(0.0, 0.85);
                        if boost > 0.0 {
                            c = lerp_rgb(c, Color::Rgb(255, 255, 255), boost);
                        }
                    }
                    c
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.temp_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let mut c = lerp_rgb(
                        props.palette.secondary,
                        props.palette.temp_color(cell_data.temp_val_max),
                        0.45,
                    );
                    if !props.reduced_motion {
                        let pulse = (1.0 - (u_x - temp_comet_u).abs() / 0.08).max(0.0);
                        let boost = (pulse * 0.55 + scan_intensity * 0.40).clamp(0.0, 0.78);
                        if boost > 0.0 {
                            c = lerp_rgb(c, Color::Rgb(255, 235, 220), boost);
                        }
                    }
                    c
                } else {
                    props.palette.secondary
                };
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else if cell_data.spark_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let core = lerp_rgb(props.palette.primary, props.palette.accent, 0.55);
                    lerp_rgb(
                        panel_bg,
                        core,
                        (0.35 + cell_data.spark_energy * 0.65).clamp(0.0, 1.0),
                    )
                } else {
                    props.palette.accent
                };
                Style::default().fg(fg).bg(bg)
            } else if cell_data.ema_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, props.palette.accent, 0.58)
                } else {
                    props.palette.accent
                };
                Style::default().fg(fg).bg(bg)
            } else if cell_data.temp_aura_bits != 0 {
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    let base = lerp_rgb(props.palette.secondary, props.palette.accent, 0.25);
                    lerp_rgb(panel_bg, base, 0.34 + scan_intensity * 0.20)
                } else {
                    props.palette.secondary
                };
                let mut st = Style::default().fg(fg).bg(bg);
                if !can_blend {
                    st = st.add_modifier(Modifier::DIM);
                }
                st
            } else if cell_data.cpu_fill_bits != 0 {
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
                        props.palette.accent,
                        (u_y * 0.45 + wave_avg * 0.15).clamp(0.0, 0.65),
                    );
                    let intensity = (0.22 + u_y * 0.32 + wave_avg * 0.12 + scan_intensity * 0.22)
                        .clamp(0.16, 0.72);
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
                    let base_t = if temp_display >= 75.0 {
                        0.55 + 0.20 * alert_pulse
                    } else {
                        0.32
                    };
                    lerp_rgb(panel_bg, props.palette.danger, base_t)
                } else {
                    props.palette.danger
                };
                let mut st = Style::default().fg(fg).bg(bg);
                if !can_blend && temp_display < 75.0 {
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
                        0.30 + scan_intensity * 0.25,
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
                // Micro-grid
                let fg = if props.palette.no_color {
                    Color::Reset
                } else if can_blend {
                    lerp_rgb(panel_bg, props.palette.border, 0.38 + scan_intensity * 0.22)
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

    // 5) Crisp Vector Overlays (strictly clipped to plot_area)
    // Radar scanline intersection flare
    if let Some(scx) = scan_cx {
        let sx = plot_area.x + scx as u16;
        for scy in [scan_cpu_cy, scan_temp_cy].into_iter().flatten() {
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

    // Auto Peak-Hold Callout
    if plot_area.width >= 26 && plot_area.height >= 5 {
        if let Some(pk) = global_peak {
            if pk.val >= 15.0 {
                let pk_cx = (pk.dx / 2).min(w.saturating_sub(1));
                let pk_cy = (pk.dy / 4).min(h.saturating_sub(1));
                let near_live = w.saturating_sub(pk_cx) <= 4 && props.scrub_frame.is_none();
                let near_scrub = scrub_cx.is_some_and(|scx| scx.abs_diff(pk_cx) <= 5);
                if !near_live && !near_scrub {
                    let px = plot_area.x + pk_cx as u16;
                    let py = plot_area.y + pk_cy as u16;
                    let marker = if ascii { "*" } else { "◈" };
                    let marker_col = if props.palette.no_color {
                        Color::Reset
                    } else if props.reduced_motion || !can_blend {
                        props.palette.accent
                    } else {
                        pulse_color(
                            props.palette.accent,
                            Color::Rgb(255, 255, 255),
                            props.phase_secs,
                            1.3,
                        )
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

                    let arrow = if ascii { "^" } else { "▲" };
                    let tag = format!("{}{:.0}%", arrow, pk.val);
                    let tag_w = tag.chars().count() as u16;
                    let tag_y = if pk_cy > 0 { py - 1 } else { py + 1 };
                    if tag_y < plot_area.bottom() {
                        let tag_x = if px + 2 + tag_w <= plot_area.right() {
                            Some(px + 2)
                        } else if px > plot_area.x + tag_w {
                            Some(px - tag_w - 1)
                        } else {
                            None
                        };
                        if let Some(tx) = tag_x {
                            let tag_col = if props.palette.no_color {
                                Color::Reset
                            } else {
                                props.palette.accent
                            };
                            buf.set_string(
                                tx,
                                tag_y,
                                &tag,
                                Style::default()
                                    .fg(tag_col)
                                    .bg(panel_bg)
                                    .add_modifier(Modifier::BOLD),
                            );
                        }
                    }
                }
            }
        }
    }

    // Live Cathode Head Markers
    if props.scrub_frame.is_none() {
        let head_x = plot_area.right() - 1;
        let cpu_head_dy = cpu_dy.last().copied().flatten();
        let temp_head_dy = temp_dy.last().copied().flatten();
        let cpu_head_row = cpu_head_dy.map(|d| plot_area.y + (d / 4).min(h - 1) as u16);
        let temp_head_row = temp_head_dy.map(|d| plot_area.y + (d / 4).min(h - 1) as u16);

        if let (Some(cr), Some(tr)) = (cpu_head_row, temp_head_row) {
            if cr == tr {
                let sym = if ascii { "*" } else { "◈" };
                let fg = head_pulse_color(props.palette.accent, props, can_blend);
                buf.set_string(
                    head_x,
                    cr,
                    sym,
                    Style::default()
                        .fg(fg)
                        .bg(panel_bg)
                        .add_modifier(Modifier::BOLD),
                );
            } else {
                let cpu_sym = if ascii { "o" } else { "◉" };
                let temp_sym = if ascii { "+" } else { "◎" };
                let cpu_fg = head_pulse_color(props.palette.primary, props, can_blend);
                let temp_fg =
                    head_pulse_color(props.palette.temp_color(temp_live), props, can_blend);
                buf.set_string(
                    head_x,
                    cr,
                    cpu_sym,
                    Style::default()
                        .fg(cpu_fg)
                        .bg(panel_bg)
                        .add_modifier(Modifier::BOLD),
                );
                buf.set_string(
                    head_x,
                    tr,
                    temp_sym,
                    Style::default()
                        .fg(temp_fg)
                        .bg(panel_bg)
                        .add_modifier(Modifier::BOLD),
                );
            }
        } else if let Some(cr) = cpu_head_row {
            let cpu_sym = if ascii { "o" } else { "◉" };
            let cpu_fg = head_pulse_color(props.palette.primary, props, can_blend);
            buf.set_string(
                head_x,
                cr,
                cpu_sym,
                Style::default()
                    .fg(cpu_fg)
                    .bg(panel_bg)
                    .add_modifier(Modifier::BOLD),
            );
        }
    }

    // Time-Machine Laser Reticle & Floating HUD Pill
    if let (Some(frame), Some(scx)) = (props.scrub_frame, scrub_cx) {
        let rx = plot_area.x + scx as u16;
        let line_sym = if ascii { "|" } else { "┃" };
        let reticle_fg = head_pulse_color(props.palette.accent, props, can_blend);
        for y in plot_area.y..plot_area.bottom() {
            if let Some(cell) = buf.cell_mut((rx, y)) {
                cell.set_symbol(line_sym)
                    .set_fg(reticle_fg)
                    .set_style(Style::default().fg(reticle_fg).add_modifier(Modifier::BOLD));
            }
        }

        let lock_sym = if ascii { "*" } else { "◈" };
        let lock_y_cpu = val_to_row(frame.cpu, plot_area);
        let lock_y_temp = val_to_row(frame.temp, plot_area);
        buf.set_string(
            rx,
            lock_y_cpu,
            lock_sym,
            Style::default()
                .fg(if props.palette.no_color {
                    Color::Reset
                } else {
                    props.palette.primary
                })
                .add_modifier(Modifier::BOLD),
        );
        buf.set_string(
            rx,
            lock_y_temp,
            lock_sym,
            Style::default()
                .fg(if props.palette.no_color {
                    Color::Reset
                } else {
                    props.palette.secondary
                })
                .add_modifier(Modifier::BOLD),
        );

        let pill = if plot_area.width >= 30 {
            format!(
                " T-{}s │ {:.0}% │ {:.0}°C ",
                frame.secs_ago, frame.cpu, frame.temp
            )
        } else {
            format!(
                " T-{}s {:.0}% {:.0}° ",
                frame.secs_ago, frame.cpu, frame.temp
            )
        };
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
                    &pill,
                    props.palette.badge_style(props.palette.accent),
                );
            }
        }
    }
}

fn render_left_axis(
    area: Rect,
    plot_area: Rect,
    buf: &mut Buffer,
    cpu_display: f32,
    ascii: bool,
    palette: &ThemePalette,
) {
    let axis_x = area.x + 4;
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
        let pct = 100 - i * 25;
        let y = plot_area.y + (ph.saturating_sub(1) * i as u16 / 4);
        if y < plot_area.bottom() {
            buf.set_string(area.x, y, format!("{:>3}%", pct), palette.dim_style());
            buf.set_string(axis_x, y, "┤", palette.divider_style());
        }
    }

    let live_y = val_to_row(cpu_display, plot_area);
    let tick = if ascii { ">" } else { "▶" };
    let col = if palette.no_color {
        Color::Reset
    } else {
        palette.primary
    };
    buf.set_string(
        axis_x,
        live_y,
        tick,
        Style::default().fg(col).add_modifier(Modifier::BOLD),
    );
}

fn render_right_axis(
    plot_area: Rect,
    buf: &mut Buffer,
    temp_display: f32,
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
        let deg = 100 - i * 25;
        let y = plot_area.y + (ph.saturating_sub(1) * i as u16 / 4);
        if y < plot_area.bottom() {
            buf.set_string(axis_x, y, "├", palette.divider_style());
            let label = format!("{:>3}°", deg);
            let style = if palette.no_color {
                palette.dim_style()
            } else {
                Style::default().fg(lerp_rgb(
                    palette.text_dim,
                    palette.temp_color(deg as f32),
                    0.55,
                ))
            };
            buf.set_string(axis_x + 1, y, &label, style);
        }
    }

    let live_y = val_to_row(temp_display, plot_area);
    let tick = if ascii { "<" } else { "◀" };
    let col = if palette.no_color {
        Color::Reset
    } else {
        palette.temp_color(temp_display)
    };
    buf.set_string(
        axis_x,
        live_y,
        tick,
        Style::default().fg(col).add_modifier(Modifier::BOLD),
    );
}

fn render_bottom_ruler(
    area: Rect,
    plot_area: Rect,
    buf: &mut Buffer,
    has_left_axis: bool,
    has_right_axis: bool,
    props: &TelemetryGraphProps<'_>,
    ascii: bool,
) {
    let ruler_y = plot_area.bottom();
    if ruler_y >= area.bottom() {
        return;
    }

    if has_left_axis {
        buf.set_string(area.x + 4, ruler_y, "└", props.palette.divider_style());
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
    let badge = if let Some(frame) = props.scrub_frame {
        let arrow = if ascii { "<" } else { "◀" };
        format!(" {} T-{}s ", arrow, frame.secs_ago)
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

pub(crate) fn can_rgb_blend(palette: &ThemePalette, panel_bg: Color) -> bool {
    !palette.no_color
        && !palette.transparent
        && matches!(panel_bg, Color::Rgb(..))
        && matches!(palette.primary, Color::Rgb(..))
}

fn head_pulse_color(base: Color, props: &TelemetryGraphProps<'_>, can_blend: bool) -> Color {
    if props.palette.no_color {
        return Color::Reset;
    }
    if props.reduced_motion || !can_blend {
        return base;
    }
    pulse_color(base, Color::Rgb(255, 255, 255), props.phase_secs, 1.5)
}

fn height_cpu_color(palette: &ThemePalette, val: f32) -> Color {
    let v = val.clamp(0.0, 100.0);
    if v <= 55.0 {
        lerp_rgb(palette.primary, palette.accent, (v / 55.0) * 0.45)
    } else if v <= 82.0 {
        let t = (v - 55.0) / 27.0;
        lerp_rgb(
            lerp_rgb(palette.primary, palette.accent, 0.45),
            palette.accent,
            t,
        )
    } else {
        let t = ((v - 82.0) / 18.0).clamp(0.0, 1.0);
        lerp_rgb(palette.accent, palette.danger, t)
    }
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

fn set_cell_bit(
    grid: &mut [ScopeCell],
    w: usize,
    h: usize,
    dx: usize,
    dy: usize,
    f: impl FnOnce(&mut ScopeCell, u8),
) {
    let cx = dx / 2;
    let cy = dy / 4;
    if cx < w && cy < h {
        f(&mut grid[cy * w + cx], BRAILLE_BITS[dx & 1][dy & 3]);
    }
}

fn set_curve_dot(
    grid: &mut [ScopeCell],
    w: usize,
    h: usize,
    dx: usize,
    dy: usize,
    val: f32,
    is_cpu: bool,
) {
    set_cell_bit(grid, w, h, dx, dy, |c, b| {
        if is_cpu {
            c.cpu_bits |= b;
            c.cpu_val_max = c.cpu_val_max.max(val);
        } else {
            c.temp_bits |= b;
            c.temp_val_max = c.temp_val_max.max(val);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn rasterize_gapless_segment(
    grid: &mut [ScopeCell],
    w: usize,
    h: usize,
    dx: usize,
    py: usize,
    cy: usize,
    val: f32,
    is_cpu: bool,
    reinforce_shallow: bool,
) {
    let dot_h = h * 4;
    let diff = py.abs_diff(cy);
    if diff <= 1 {
        set_curve_dot(grid, w, h, dx, cy, val, is_cpu);
        if reinforce_shallow && cy + 1 < dot_h {
            set_curve_dot(grid, w, h, dx, cy + 1, val, is_cpu);
        }
        return;
    }
    let mid = (py + cy) / 2;
    let prev_x = dx.saturating_sub(1);
    let (a_lo, a_hi) = (py.min(mid), py.max(mid));
    for y in a_lo..=a_hi {
        set_curve_dot(grid, w, h, prev_x, y, val, is_cpu);
    }
    let (b_lo, b_hi) = (mid.min(cy), mid.max(cy));
    for y in b_lo..=b_hi {
        set_curve_dot(grid, w, h, dx, y, val, is_cpu);
    }
}

fn find_global_cpu_peak(
    cpu_val: &[Option<f32>],
    cpu_dy: &[Option<usize>],
) -> Option<PeakCandidate> {
    let mut best: Option<PeakCandidate> = None;
    for dx in 0..cpu_val.len() {
        if let (Some(val), Some(dy)) = (cpu_val[dx], cpu_dy[dx]) {
            if best.is_none_or(|b| val > b.val) {
                best = Some(PeakCandidate { dx, dy, val });
            }
        }
    }
    best
}

fn find_local_cpu_peaks(
    cpu_val: &[Option<f32>],
    cpu_dy: &[Option<usize>],
    dot_w: usize,
) -> Vec<PeakCandidate> {
    let mut candidates = Vec::new();
    for dx in 0..cpu_val.len() {
        let (Some(val), Some(dy)) = (cpu_val[dx], cpu_dy[dx]) else {
            continue;
        };
        if val < 14.0 {
            continue;
        }
        let left = dx.saturating_sub(4);
        let right = (dx + 4).min(cpu_val.len().saturating_sub(1));
        let is_local_max = (left..=right).all(|nx| cpu_val[nx].is_none_or(|nv| val >= nv - 0.01));
        if is_local_max {
            candidates.push(PeakCandidate { dx, dy, val });
        }
    }

    candidates.sort_by(|a, b| b.val.total_cmp(&a.val));
    let min_sep = (dot_w / 6).max(6);
    let mut chosen: Vec<PeakCandidate> = Vec::with_capacity(3);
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
