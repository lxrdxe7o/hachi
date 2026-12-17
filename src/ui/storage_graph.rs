use std::cmp::Ordering;
use std::collections::VecDeque;

use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
};

use crate::telemetry::HistoryFrame;
use crate::toolbox::DiskUsage;
use crate::ui::animation::{
    format_bytes_compact, format_rate_compact, lerp_rgb, pulse_color, truncate_chars,
};
use crate::ui::icons::GlyphMode;
use crate::ui::mem_net_graph::map_rate_norm;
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

const DISK_RATE_STEPS: [f32; 21] = [
    16.0, 64.0, 256.0, 512.0, 1024.0, 4096.0, 8192.0, 16384.0, 32768.0, 65536.0, 131072.0,
    262144.0, 524288.0, 1048576.0, 2097152.0, 4194304.0, 6291456.0, 8388608.0, 12582912.0,
    16777216.0, 33554432.0,
];

const IOPS_CEILING_STEPS: [f32; 13] = [
    100.0,
    250.0,
    500.0,
    1_000.0,
    2_500.0,
    5_000.0,
    10_000.0,
    25_000.0,
    50_000.0,
    100_000.0,
    250_000.0,
    500_000.0,
    1_000_000.0,
];

/// Selectable visualizer modes for Tab 6 Panel 2 (`Storage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StorageScopeMode {
    #[default]
    IoMirror,
    IopsLatency,
    CapacityMap,
}

impl StorageScopeMode {
    pub fn next(self) -> Self {
        match self {
            Self::IoMirror => Self::IopsLatency,
            Self::IopsLatency => Self::CapacityMap,
            Self::CapacityMap => Self::IoMirror,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::IoMirror => Self::CapacityMap,
            Self::IopsLatency => Self::IoMirror,
            Self::CapacityMap => Self::IopsLatency,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::IoMirror => "R/W",
            Self::IopsLatency => "IOPS",
            Self::CapacityMap => "MAP",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::IoMirror => "Read/Write Scope",
            Self::IopsLatency => "IOPS & Busy%",
            Self::CapacityMap => "Capacity Map",
        }
    }
}

/// Sort order for the mounted filesystems list in Tab 6 Panel 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StorageSortMode {
    #[default]
    MountAsc,
    UsedPctDesc,
    SizeDesc,
    FreeDesc,
}

impl StorageSortMode {
    pub fn next(self) -> Self {
        match self {
            Self::MountAsc => Self::UsedPctDesc,
            Self::UsedPctDesc => Self::SizeDesc,
            Self::SizeDesc => Self::FreeDesc,
            Self::FreeDesc => Self::MountAsc,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::MountAsc => "Mnt",
            Self::UsedPctDesc => "Use↓",
            Self::SizeDesc => "Size↓",
            Self::FreeDesc => "Free↓",
        }
    }

    pub fn short_label_ascii(self) -> &'static str {
        match self {
            Self::MountAsc => "Mnt",
            Self::UsedPctDesc => "Use-",
            Self::SizeDesc => "Siz-",
            Self::FreeDesc => "Fre-",
        }
    }
}

/// Snap peak disk throughput (KB/s) up to an engineering NVMe ceiling with 12% headroom.
pub fn nice_disk_rate_ceiling(max_kbs: f32) -> f32 {
    if !max_kbs.is_finite() || max_kbs <= 0.0 {
        return DISK_RATE_STEPS[0];
    }
    let target = max_kbs * 1.12;
    DISK_RATE_STEPS
        .iter()
        .copied()
        .find(|&step| step >= target)
        .unwrap_or(target.max(*DISK_RATE_STEPS.last().unwrap_or(&8_388_608.0)))
}

/// Snap peak IOPS up to a clean ceiling step with 15% headroom.
pub fn nice_iops_ceiling(max_iops: f32) -> f32 {
    if !max_iops.is_finite() || max_iops <= 0.0 {
        return IOPS_CEILING_STEPS[0];
    }
    let target = max_iops * 1.15;
    IOPS_CEILING_STEPS
        .iter()
        .copied()
        .find(|&step| step >= target)
        .unwrap_or(target.max(*IOPS_CEILING_STEPS.last().unwrap_or(&500_000.0)))
}

/// Compact IOPS readout (`"0"`, `"420"`, `"2.4k"`, `"142k"`, `"1.2M"`).
pub fn format_iops_compact(iops: f32) -> String {
    if !iops.is_finite() || iops <= 0.5 {
        return "0".to_string();
    }
    if iops < 1_000.0 {
        format!("{:.0}", iops)
    } else if iops < 10_000.0 {
        format!("{:.1}k", iops / 1_000.0)
    } else if iops < 1_000_000.0 {
        format!("{:.0}k", iops / 1_000.0)
    } else {
        format!("{:.1}M", iops / 1_000_000.0)
    }
}

/// Deterministic sort order for `disks` according to `sort`.
pub fn sorted_disk_indices(disks: &[DiskUsage], sort: StorageSortMode) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..disks.len()).collect();
    indices.sort_by(|&a, &b| {
        let da = &disks[a];
        let db = &disks[b];
        let ord = match sort {
            StorageSortMode::MountAsc => {
                let ta = da.targets.first().map(String::as_str).unwrap_or("");
                let tb = db.targets.first().map(String::as_str).unwrap_or("");
                let a_root = da.targets.iter().any(|t| t == "/");
                let b_root = db.targets.iter().any(|t| t == "/");
                b_root.cmp(&a_root).then_with(|| ta.cmp(tb))
            }
            StorageSortMode::UsedPctDesc => db.pct.cmp(&da.pct).then_with(|| db.used.cmp(&da.used)),
            StorageSortMode::SizeDesc => db.size.cmp(&da.size),
            StorageSortMode::FreeDesc => db.avail.cmp(&da.avail),
        };
        if ord == Ordering::Equal {
            a.cmp(&b)
        } else {
            ord
        }
    });
    indices
}

/// Rendering parameters for the Tab 6 Panel 2 storage I/O visualizer deck.
pub struct StorageVizProps<'a> {
    pub read_history: &'a VecDeque<f32>,
    pub write_history: &'a VecDeque<f32>,
    pub iops_history: &'a VecDeque<f32>,
    pub busy_history: &'a VecDeque<f32>,
    pub disks: &'a [DiskUsage],
    pub selected_disk_vis_idx: usize,
    pub read_live: f32,
    pub write_live: f32,
    pub iops_live: f32,
    pub busy_live: f32,
    pub queue_depth: u32,
    pub avg_await_ms: f32,
    pub mode: StorageScopeMode,
    pub log_scale: bool,
    pub sort: StorageSortMode,
    pub sample_pulse_age: f32,
    pub scrub_frame: Option<HistoryFrame>,
    pub focused: bool,
    pub zoomed: bool,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub glyph_mode: GlyphMode,
    pub palette: &'a ThemePalette,
}

/// Rendering parameters for segmented NVMe sector-block capacity bars.
pub struct StorageBarProps<'a> {
    pub used_ratio: f32,
    pub selected: bool,
    pub active_io_intensity: f32,
    pub write_dominant: bool,
    pub bg_color: Color,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub glyph_mode: GlyphMode,
    pub palette: &'a ThemePalette,
}

/// Render the Tab 6 Storage visualizer (single-mode or zoomed dual cockpit).
pub fn render_storage_visualizer(area: Rect, buf: &mut Buffer, props: &StorageVizProps<'_>) {
    if area.width < 10 || area.height < 2 {
        return;
    }

    if props.zoomed && area.width >= 66 {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
            .spacing(1)
            .split(area);

        match props.mode {
            StorageScopeMode::IoMirror => {
                render_io_mirror_scope(cols[0], buf, props);
                render_iops_latency_scope(cols[1], buf, props);
            }
            StorageScopeMode::IopsLatency => {
                render_iops_latency_scope(cols[0], buf, props);
                render_io_mirror_scope(cols[1], buf, props);
            }
            StorageScopeMode::CapacityMap => {
                render_capacity_map(cols[0], buf, props);
                render_io_mirror_scope(cols[1], buf, props);
            }
        }
        return;
    }

    match props.mode {
        StorageScopeMode::IoMirror => render_io_mirror_scope(area, buf, props),
        StorageScopeMode::IopsLatency => render_iops_latency_scope(area, buf, props),
        StorageScopeMode::CapacityMap => render_capacity_map(area, buf, props),
    }
}

fn prepare_history_series(
    ring: &VecDeque<f32>,
    live_val: f32,
    has_scrub: bool,
    max_len: usize,
) -> Vec<f32> {
    let mut vals: Vec<f32> = ring
        .iter()
        .rev()
        .take(max_len)
        .copied()
        .map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 })
        .collect();
    vals.reverse();
    if !has_scrub {
        let cur = if live_val.is_finite() {
            live_val.max(0.0)
        } else {
            0.0
        };
        if let Some(last) = vals.last_mut() {
            *last = cur;
        } else {
            vals.push(cur);
        }
    }
    if vals.len() == 1 {
        vals.push(vals[0]);
    }
    vals
}

fn sample_idx_to_sub_col(n_pts: usize, sc: usize, sub_cols: usize, right_align: bool) -> f32 {
    if n_pts <= 1 || sub_cols <= 1 {
        return 0.0;
    }
    if right_align && n_pts < 20 {
        let frac = sc as f32 / (sub_cols - 1) as f32;
        frac * (n_pts - 1) as f32
    } else {
        (sc as f32 / (sub_cols - 1) as f32) * (n_pts - 1) as f32
    }
}

fn render_io_mirror_scope(area: Rect, buf: &mut Buffer, props: &StorageVizProps<'_>) {
    if area.width < 10 || area.height < 2 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let rgb = can_rgb_blend(props.palette, panel_bg);

    let read_raw = prepare_history_series(
        props.read_history,
        props.read_live,
        props.scrub_frame.is_some(),
        88,
    );
    let write_raw = prepare_history_series(
        props.write_history,
        props.write_live,
        props.scrub_frame.is_some(),
        88,
    );

    let max_r = read_raw.iter().copied().fold(0.0f32, f32::max);
    let max_w = write_raw.iter().copied().fold(0.0f32, f32::max);
    let ceil = nice_disk_rate_ceiling(max_r.max(max_w).max(props.read_live).max(props.write_live));

    let rows = area.height as usize;
    let upper_rows = if rows >= 3 { rows / 2 } else { 1 };
    let has_horizon = rows >= 3;
    let horizon_y = area.y + upper_rows as u16;
    let lower_rows = if has_horizon {
        rows.saturating_sub(upper_rows + 1)
    } else {
        rows.saturating_sub(upper_rows)
    };

    let norm_r: Vec<f32> = read_raw
        .iter()
        .map(|&v| map_rate_norm(v, ceil, props.log_scale))
        .collect();
    let norm_w: Vec<f32> = write_raw
        .iter()
        .map(|&v| map_rate_norm(v, ceil, props.log_scale))
        .collect();
    let ema_r = compute_ema_bounded(&norm_r, 0.28, 0.0, 1.0);

    let r_spline = MonotoneSpline::with_bounds(&norm_r, 0.0, 1.0);
    let ema_r_spline = MonotoneSpline::with_bounds(&ema_r, 0.0, 1.0);
    let w_spline = MonotoneSpline::with_bounds(&norm_w, 0.0, 1.0);

    let scrub_dx = props.scrub_frame.map(|sf| {
        let denom = HISTORY_WINDOW.max(1.0);
        let frac = 1.0 - (sf.secs_ago as f32 / denom).clamp(0.0, 1.0);
        ((frac * (area.width.saturating_sub(1)) as f32).round() as u16)
            .min(area.width.saturating_sub(1))
    });

    if ascii {
        render_io_mirror_ascii(
            area,
            buf,
            props,
            &r_spline,
            &w_spline,
            norm_r.len(),
            norm_w.len(),
            upper_rows,
            lower_rows,
            has_horizon,
            horizon_y,
            ceil,
            scrub_dx,
        );
        return;
    }

    let sub_cols = (area.width as usize) * 2;
    let upper_sub_h = upper_rows * 4;
    let lower_sub_h = lower_rows.max(1) * 4;
    let flow_speed = ((props.read_live + props.write_live) / 20_000.0).clamp(0.6, 5.5);
    let pulse_glow = if !props.reduced_motion && props.sample_pulse_age < 0.7 {
        1.0 - (props.sample_pulse_age / 0.7)
    } else {
        0.0
    };

    for cell_dx in 0..area.width as usize {
        let cell_x = area.x + cell_dx as u16;
        let is_scrub_col = scrub_dx == Some(cell_dx as u16);

        // Upper Read Channel
        let mut r_masks = vec![0u8; upper_rows];
        let mut ema_masks = vec![0u8; upper_rows];
        let mut r_val_col = 0.0f32;
        for (sub, braille_col) in BRAILLE_BITS.iter().enumerate() {
            let sc = cell_dx * 2 + sub;
            let tr = sample_idx_to_sub_col(norm_r.len(), sc, sub_cols, false);
            let vr = r_spline.eval(tr).clamp(0.0, 1.0);
            let er = ema_r_spline.eval(tr).clamp(0.0, 1.0);
            r_val_col = r_val_col.max(vr);

            let top_dot = ((vr * (upper_sub_h.saturating_sub(1)) as f32).round() as usize)
                .min(upper_sub_h.saturating_sub(1));
            for dot_y in 0..=top_dot {
                let py = upper_sub_h - 1 - dot_y;
                let cr = py / 4;
                let is_stroke = dot_y + 1 >= top_dot;
                let fill_ok = is_stroke || {
                    let norm_h = dot_y as f32 / top_dot.max(1) as f32;
                    norm_h > BAYER4[py % 4][sc % 4] * 0.72
                };
                if fill_ok && cr < upper_rows {
                    r_masks[cr] |= braille_col[py % 4];
                }
            }
            if upper_sub_h >= 4 {
                let e_dot = ((er * (upper_sub_h - 1) as f32).round() as usize).min(upper_sub_h - 1);
                let py = upper_sub_h - 1 - e_dot;
                let cr = py / 4;
                if cr < upper_rows {
                    ema_masks[cr] |= braille_col[py % 4];
                }
            }
        }

        for (cr, (&rm, &em)) in r_masks.iter().zip(ema_masks.iter()).enumerate() {
            let cy = area.y + cr as u16;
            let row_u = (upper_rows - 1 - cr) as f32 / upper_rows.saturating_sub(1).max(1) as f32;
            let mask = if is_scrub_col { rm | 0xFF } else { rm | em };
            let ch = if mask == 0 {
                ' '
            } else {
                char::from_u32(0x2800 + mask as u32).unwrap_or(' ')
            };
            let mut fg = if is_scrub_col {
                props.palette.accent
            } else if rm != 0 {
                let base = lerp_rgb(props.palette.primary, props.palette.success, row_u * 0.65);
                if rgb && cell_dx + 2 >= area.width as usize && pulse_glow > 0.05 {
                    lerp_rgb(base, Color::Rgb(255, 255, 255), pulse_glow * 0.45)
                } else {
                    base
                }
            } else if rgb {
                lerp_rgb(panel_bg, props.palette.accent, 0.52)
            } else {
                props.palette.text_dim
            };
            if is_scrub_col && rm == 0 && !rgb {
                fg = props.palette.accent;
            }
            if let Some(cell) = buf.cell_mut((cell_x, cy)) {
                let mut sym_buf = [0u8; 4];
                let mut st = Style::default().fg(fg);
                if rgb && rm != 0 {
                    st = st.bg(lerp_rgb(
                        panel_bg,
                        props.palette.primary,
                        (r_val_col * 0.14).min(0.16),
                    ));
                }
                cell.set_symbol(ch.encode_utf8(&mut sym_buf)).set_style(st);
            }
        }

        // Horizon Line with animated R/W packet beads
        if has_horizon {
            let active_flow = props.read_live + props.write_live > 15.0 && !props.reduced_motion;
            let bead_phase = ((props.phase_secs * flow_speed * 6.0).floor() as usize + cell_dx) % 8;
            let (sym, col) = if is_scrub_col {
                ("┼", props.palette.accent)
            } else if active_flow && bead_phase == 0 {
                let bead_col = if props.read_live >= props.write_live {
                    props.palette.primary
                } else {
                    props.palette.secondary
                };
                ("▸", bead_col)
            } else if cell_dx % 6 == 0 {
                ("┼", props.palette.border)
            } else {
                ("─", props.palette.border)
            };
            if let Some(cell) = buf.cell_mut((cell_x, horizon_y)) {
                cell.set_symbol(sym).set_style(Style::default().fg(col));
            }
        }

        // Lower Mirrored Write Channel
        if lower_rows > 0 {
            let lower_y0 = if has_horizon {
                horizon_y + 1
            } else {
                area.y + upper_rows as u16
            };
            let mut w_masks = vec![0u8; lower_rows];
            let mut w_val_col = 0.0f32;
            for (sub, braille_col) in BRAILLE_BITS.iter().enumerate() {
                let sc = cell_dx * 2 + sub;
                let tw = sample_idx_to_sub_col(norm_w.len(), sc, sub_cols, false);
                let vw = w_spline.eval(tw).clamp(0.0, 1.0);
                w_val_col = w_val_col.max(vw);
                let depth_dot = ((vw * (lower_sub_h.saturating_sub(1)) as f32).round() as usize)
                    .min(lower_sub_h.saturating_sub(1));
                for py in 0..=depth_dot {
                    let cr = py / 4;
                    let is_stroke = py + 1 >= depth_dot;
                    let fill_ok = is_stroke || {
                        let norm_d = py as f32 / depth_dot.max(1) as f32;
                        norm_d > BAYER4[py % 4][sc % 4] * 0.72
                    };
                    if fill_ok && cr < lower_rows {
                        w_masks[cr] |= braille_col[py % 4];
                    }
                }
            }

            for (cr, &wm) in w_masks.iter().enumerate() {
                let cy = lower_y0 + cr as u16;
                if cy >= area.bottom() {
                    break;
                }
                let depth_u = cr as f32 / lower_rows.saturating_sub(1).max(1) as f32;
                let mask = if is_scrub_col { wm | 0xFF } else { wm };
                let ch = if mask == 0 {
                    ' '
                } else {
                    char::from_u32(0x2800 + mask as u32).unwrap_or(' ')
                };
                let fg = if is_scrub_col {
                    props.palette.accent
                } else {
                    let base = lerp_rgb(
                        props.palette.secondary,
                        props.palette.warning,
                        depth_u * 0.55,
                    );
                    if rgb && cell_dx + 2 >= area.width as usize && pulse_glow > 0.05 {
                        lerp_rgb(base, Color::Rgb(255, 255, 255), pulse_glow * 0.35)
                    } else {
                        base
                    }
                };
                if let Some(cell) = buf.cell_mut((cell_x, cy)) {
                    let mut sym_buf = [0u8; 4];
                    let mut st = Style::default().fg(fg);
                    if rgb && wm != 0 {
                        st = st.bg(lerp_rgb(
                            panel_bg,
                            props.palette.secondary,
                            (w_val_col * 0.14).min(0.16),
                        ));
                    }
                    cell.set_symbol(ch.encode_utf8(&mut sym_buf)).set_style(st);
                }
            }
        }
    }

    // Live head markers on rightmost column when not scrubbing
    if props.scrub_frame.is_none() && area.width >= 6 {
        let hx = area.right() - 1;
        let r_norm = norm_r.last().copied().unwrap_or(0.0);
        let ry_off = ((1.0 - r_norm) * (upper_rows.saturating_sub(1)) as f32).round() as u16;
        let r_col = if props.reduced_motion {
            props.palette.primary
        } else {
            pulse_color(
                props.palette.primary,
                props.palette.accent,
                props.phase_secs,
                2.2,
            )
        };
        buf.set_string(hx, area.y + ry_off, "●", Style::default().fg(r_col));

        if lower_rows > 0 {
            let lower_y0 = if has_horizon {
                horizon_y + 1
            } else {
                area.y + upper_rows as u16
            };
            let w_norm = norm_w.last().copied().unwrap_or(0.0);
            let wy_off = (w_norm * (lower_rows.saturating_sub(1)) as f32).round() as u16;
            if lower_y0 + wy_off < area.bottom() {
                buf.set_string(
                    hx,
                    lower_y0 + wy_off,
                    "●",
                    Style::default().fg(props.palette.secondary),
                );
            }
        }
    }

    // Scale ceiling + scale indicator corner badges
    let scale_tag = if props.log_scale { "LOG" } else { "LIN" };
    let top_lbl = format!("▲{}", format_rate_compact(ceil));
    buf.set_string(area.x, area.y, &top_lbl, props.palette.dim_style());
    if lower_rows > 0 && area.bottom() > area.y + 1 {
        let bot_lbl = format!("▼{}", format_rate_compact(ceil));
        buf.set_string(
            area.x,
            area.bottom() - 1,
            &bot_lbl,
            props.palette.dim_style(),
        );
    }
    if area.width >= 26 {
        let right_tag = if let Some(sf) = props.scrub_frame {
            format!("-{}s", sf.secs_ago)
        } else {
            scale_tag.to_string()
        };
        let rx = area.right().saturating_sub(right_tag.len() as u16 + 1);
        buf.set_string(rx, area.y, right_tag, props.palette.dim_style());
    }
}

#[allow(clippy::too_many_arguments)]
fn render_io_mirror_ascii(
    area: Rect,
    buf: &mut Buffer,
    props: &StorageVizProps<'_>,
    r_spline: &MonotoneSpline,
    w_spline: &MonotoneSpline,
    r_len: usize,
    w_len: usize,
    upper_rows: usize,
    lower_rows: usize,
    has_horizon: bool,
    horizon_y: u16,
    ceil: f32,
    scrub_dx: Option<u16>,
) {
    for col in 0..area.width as usize {
        let x = area.x + col as u16;
        let is_scrub = scrub_dx == Some(col as u16);
        let tr = sample_idx_to_sub_col(r_len, col, area.width as usize, false);
        let tw = sample_idx_to_sub_col(w_len, col, area.width as usize, false);
        let hr = (r_spline.eval(tr) * upper_rows as f32).round() as usize;
        let hw = (w_spline.eval(tw) * lower_rows as f32).round() as usize;

        for r in 0..upper_rows {
            let from_bot = upper_rows - 1 - r;
            let y = area.y + r as u16;
            let (sym, col_fg) = if is_scrub {
                ("|", props.palette.accent)
            } else if from_bot < hr {
                ("#", props.palette.primary)
            } else {
                (" ", props.palette.text_dim)
            };
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(sym).set_style(Style::default().fg(col_fg));
            }
        }
        if has_horizon {
            if let Some(cell) = buf.cell_mut((x, horizon_y)) {
                cell.set_symbol(if is_scrub { "+" } else { "-" })
                    .set_style(props.palette.divider_style());
            }
        }
        if lower_rows > 0 {
            let y0 = if has_horizon {
                horizon_y + 1
            } else {
                area.y + upper_rows as u16
            };
            for r in 0..lower_rows {
                let y = y0 + r as u16;
                let (sym, col_fg) = if is_scrub {
                    ("|", props.palette.accent)
                } else if r < hw {
                    ("=", props.palette.secondary)
                } else {
                    (" ", props.palette.text_dim)
                };
                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.set_symbol(sym).set_style(Style::default().fg(col_fg));
                }
            }
        }
    }
    buf.set_string(
        area.x,
        area.y,
        format!("R<{}", format_rate_compact(ceil)),
        props.palette.dim_style(),
    );
}

fn render_iops_latency_scope(area: Rect, buf: &mut Buffer, props: &StorageVizProps<'_>) {
    if area.width < 10 || area.height < 2 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let rgb = can_rgb_blend(props.palette, panel_bg);

    let iops_raw = prepare_history_series(
        props.iops_history,
        props.iops_live,
        props.scrub_frame.is_some(),
        88,
    );
    let busy_raw = prepare_history_series(
        props.busy_history,
        props.busy_live,
        props.scrub_frame.is_some(),
        88,
    );

    let max_iops = iops_raw
        .iter()
        .copied()
        .fold(0.0f32, f32::max)
        .max(props.iops_live);
    let iops_ceil = nice_iops_ceiling(max_iops);

    let norm_iops: Vec<f32> = iops_raw
        .iter()
        .map(|&v| map_rate_norm(v, iops_ceil, props.log_scale))
        .collect();
    let norm_busy: Vec<f32> = busy_raw
        .iter()
        .map(|&v| (v / 100.0).clamp(0.0, 1.0))
        .collect();

    let iops_spline = MonotoneSpline::with_bounds(&norm_iops, 0.0, 1.0);
    let busy_spline = MonotoneSpline::with_bounds(&norm_busy, 0.0, 1.0);

    let mid_y = area.y + area.height / 2;
    for dx in 0..area.width {
        if let Some(cell) = buf.cell_mut((area.x + dx, mid_y)) {
            cell.set_symbol(if ascii { "-" } else { "┄" })
                .set_style(props.palette.divider_style());
        }
    }

    if ascii {
        for dx in 0..area.width as usize {
            let ti = sample_idx_to_sub_col(norm_iops.len(), dx, area.width as usize, false);
            let tb = sample_idx_to_sub_col(norm_busy.len(), dx, area.width as usize, false);
            let hi = (iops_spline.eval(ti) * area.height as f32).round() as usize;
            let row_busy = ((1.0 - busy_spline.eval(tb)) * (area.height.saturating_sub(1)) as f32)
                .round() as u16;
            for r in 0..area.height as usize {
                let from_bot = area.height as usize - 1 - r;
                if from_bot < hi {
                    if let Some(cell) = buf.cell_mut((area.x + dx as u16, area.y + r as u16)) {
                        cell.set_symbol("#")
                            .set_style(Style::default().fg(props.palette.primary));
                    }
                }
            }
            if let Some(cell) = buf.cell_mut((area.x + dx as u16, area.y + row_busy)) {
                cell.set_symbol("*")
                    .set_style(Style::default().fg(props.palette.accent));
            }
        }
        buf.set_string(
            area.x,
            area.y,
            format!("IOPS<{}", format_iops_compact(iops_ceil)),
            props.palette.dim_style(),
        );
        return;
    }

    let sub_cols = (area.width as usize) * 2;
    let sub_h = (area.height as usize) * 4;
    let rows = area.height as usize;

    for cell_dx in 0..area.width as usize {
        let cell_x = area.x + cell_dx as u16;
        let mut iops_masks = vec![0u8; rows];
        let mut busy_masks = vec![0u8; rows];
        let mut busy_col = 0.0f32;

        for (sub, braille_col) in BRAILLE_BITS.iter().enumerate() {
            let sc = cell_dx * 2 + sub;
            let ti = sample_idx_to_sub_col(norm_iops.len(), sc, sub_cols, false);
            let tb = sample_idx_to_sub_col(norm_busy.len(), sc, sub_cols, false);
            let vi = iops_spline.eval(ti).clamp(0.0, 1.0);
            let vb = busy_spline.eval(tb).clamp(0.0, 1.0);
            busy_col = busy_col.max(vb);

            let top_dot = ((vi * (sub_h.saturating_sub(1)) as f32).round() as usize).min(sub_h - 1);
            for dot_y in 0..=top_dot {
                let py = sub_h - 1 - dot_y;
                let cr = py / 4;
                let fill_ok = dot_y + 1 >= top_dot || {
                    let norm_h = dot_y as f32 / top_dot.max(1) as f32;
                    norm_h > BAYER4[py % 4][sc % 4] * 0.72
                };
                if fill_ok && cr < rows {
                    iops_masks[cr] |= braille_col[py % 4];
                }
            }

            let b_dot = ((vb * (sub_h.saturating_sub(1)) as f32).round() as usize).min(sub_h - 1);
            let bpy = sub_h - 1 - b_dot;
            let bcr = bpy / 4;
            if bcr < rows {
                busy_masks[bcr] |= braille_col[bpy % 4];
            }
        }

        let busy_col_fg = if busy_col >= 0.80 {
            props.palette.danger
        } else if busy_col >= 0.50 {
            props.palette.warning
        } else {
            props.palette.accent
        };

        for (cr, (&im, &bm)) in iops_masks.iter().zip(busy_masks.iter()).enumerate() {
            let cy = area.y + cr as u16;
            let mask = im | bm;
            if mask == 0 {
                continue;
            }
            let ch = char::from_u32(0x2800 + mask as u32).unwrap_or(' ');
            let mut sym_buf = [0u8; 4];
            let fg = if bm != 0 {
                busy_col_fg
            } else {
                props.palette.primary
            };
            let mut st = Style::default().fg(fg);
            if rgb && im != 0 {
                st = st.bg(lerp_rgb(panel_bg, props.palette.primary, 0.08));
            }
            if let Some(cell) = buf.cell_mut((cell_x, cy)) {
                cell.set_symbol(ch.encode_utf8(&mut sym_buf)).set_style(st);
            }
        }
    }

    let iops_badge = format!("IOPS {}", format_iops_compact(iops_ceil));
    buf.set_string(area.x, area.y, &iops_badge, props.palette.dim_style());
    let right_lbl = if area.width >= 26 {
        format!("QD:{} {:.1}ms", props.queue_depth, props.avg_await_ms)
    } else {
        "BUSY 100%".to_string()
    };
    let rx = area.right().saturating_sub(right_lbl.len() as u16 + 1);
    buf.set_string(rx, area.y, right_lbl, props.palette.dim_style());
}

fn render_capacity_map(area: Rect, buf: &mut Buffer, props: &StorageVizProps<'_>) {
    if area.width < 10 || area.height < 2 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let rgb = can_rgb_blend(props.palette, panel_bg);

    if props.disks.is_empty() {
        buf.set_string(
            area.x + 1,
            area.y,
            "No mounted filesystems",
            props.palette.dim_style(),
        );
        return;
    }

    let order = sorted_disk_indices(props.disks, props.sort);
    let total_size: u64 = props.disks.iter().map(|d| d.size).sum::<u64>().max(1);
    let total_used: u64 = props.disks.iter().map(|d| d.used).sum();
    let total_avail: u64 = props.disks.iter().map(|d| d.avail).sum();

    let mosaic_rows = if area.height >= 3 {
        area.height - 1
    } else {
        area.height
    };

    // Row 0..mosaic_rows: proportional stacked partition mosaic
    let total_cols = area.width as usize;
    let mut slices: Vec<(usize, u16, u16, Color, String, bool)> = Vec::new();
    let mut cur_x = area.x;
    let right_edge = area.right();

    for (vis_idx, &orig_idx) in order.iter().enumerate() {
        if cur_x >= right_edge {
            break;
        }
        let disk = &props.disks[orig_idx];
        let remaining = right_edge.saturating_sub(cur_x);
        let proportional =
            ((disk.size as f64 / total_size as f64) * total_cols as f64).round() as u16;
        let tile_w = if vis_idx + 1 == order.len() {
            remaining
        } else {
            proportional.clamp(2, remaining)
        };
        if tile_w == 0 {
            continue;
        }

        let is_sel = vis_idx == props.selected_disk_vis_idx;
        let base_col = if is_sel {
            props.palette.accent
        } else if disk.pct >= 88 {
            props.palette.danger
        } else if disk.pct >= 70 {
            props.palette.warning
        } else {
            match vis_idx % 3 {
                0 => props.palette.primary,
                1 => props.palette.secondary,
                _ => props.palette.success,
            }
        };
        let label = format!(
            "{} {}%",
            disk.targets.first().map(String::as_str).unwrap_or("-"),
            disk.pct
        );
        slices.push((vis_idx, cur_x, tile_w, base_col, label, is_sel));
        cur_x += tile_w;
    }

    for (vis_idx, tx, tw, base_col, label, is_sel) in &slices {
        let disk = &props.disks[order[*vis_idx]];
        let used_cols = (((disk.pct as f32 / 100.0) * *tw as f32).round() as u16).min(*tw);
        for r in 0..mosaic_rows {
            let y = area.y + r;
            for c in 0..*tw {
                let x = *tx + c;
                let is_sep = c + 1 == *tw && *tx + *tw < area.right();
                let is_used_cell = c < used_cols;
                let (sym, fg) = if is_sep {
                    (if ascii { "|" } else { "│" }, props.palette.border)
                } else if is_used_cell {
                    let s = if ascii {
                        if *is_sel {
                            "#"
                        } else {
                            "="
                        }
                    } else if *is_sel {
                        "▓"
                    } else {
                        "▒"
                    };
                    (s, *base_col)
                } else {
                    (
                        if ascii { "." } else { "░" },
                        if rgb {
                            lerp_rgb(panel_bg, *base_col, 0.32)
                        } else {
                            props.palette.text_dim
                        },
                    )
                };
                if let Some(cell) = buf.cell_mut((x, y)) {
                    let mut st = Style::default().fg(fg);
                    if rgb && is_used_cell && !is_sep {
                        st = st.bg(lerp_rgb(
                            panel_bg,
                            *base_col,
                            if *is_sel { 0.22 } else { 0.12 },
                        ));
                    }
                    cell.set_symbol(sym).set_style(st);
                }
            }
        }

        // Centered mount + pct badge inside tile when wide enough
        let label_y = area.y + mosaic_rows / 2;
        if *tw >= 6 {
            let max_lbl = (*tw).saturating_sub(2) as usize;
            let txt = truncate_chars(label, max_lbl);
            let lx = *tx + 1;
            let mut st = Style::default()
                .fg(if *is_sel {
                    props.palette.text
                } else {
                    *base_col
                })
                .add_modifier(Modifier::BOLD);
            if rgb {
                st = st.bg(panel_bg);
            }
            buf.set_string(lx, label_y, txt, st);
        }
    }

    if area.height >= 3 {
        let sum_y = area.bottom() - 1;
        let used_pct = ((total_used as f64 / total_size as f64) * 100.0).round() as u64;
        let summary = format!(
            "Pool {}/{} ({}%) · Free {} ({} mnt)",
            format_bytes_compact(total_used),
            format_bytes_compact(total_size),
            used_pct,
            format_bytes_compact(total_avail),
            props.disks.len()
        );
        buf.set_string(
            area.x,
            sum_y,
            truncate_chars(&summary, area.width as usize),
            props.palette.dim_style(),
        );
    }
}

/// Draw signature segmented NVMe sector-block capacity gauge with warning detent and live I/O glint.
pub fn draw_storage_capacity_bar(buf: &mut Buffer, area: Rect, props: &StorageBarProps<'_>) {
    if area.width < 4 || area.height == 0 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let rgb = can_rgb_blend(props.palette, props.bg_color);
    let ratio = props.used_ratio.clamp(0.0, 1.0);

    let cap_col = if ratio >= 0.88 {
        props.palette.danger
    } else if props.selected {
        props.palette.accent
    } else {
        props.palette.border
    };
    if let Some(cell) = buf.cell_mut((area.x, area.y)) {
        cell.set_symbol(if ascii { "[" } else { "▕" })
            .set_style(Style::default().fg(cap_col));
    }
    if let Some(cell) = buf.cell_mut((area.right() - 1, area.y)) {
        cell.set_symbol(if ascii { "]" } else { "▏" })
            .set_style(Style::default().fg(cap_col));
    }

    let inner_x = area.x + 1;
    let inner_w = area.width.saturating_sub(2) as usize;
    if inner_w == 0 {
        return;
    }

    let tip_col = if ratio <= 0.005 {
        0
    } else {
        ((ratio * (inner_w.saturating_sub(1)) as f32).round() as usize)
            .min(inner_w.saturating_sub(1))
    };
    let warn_col = (((0.80 * inner_w.saturating_sub(1) as f32).round()) as usize)
        .min(inner_w.saturating_sub(1));
    let io_pulse = props.active_io_intensity.clamp(0.0, 1.0);
    let io_col = if props.write_dominant {
        props.palette.secondary
    } else {
        props.palette.primary
    };

    for c in 0..inner_w {
        let x = inner_x + c as u16;
        let t = if inner_w > 1 {
            c as f32 / (inner_w - 1) as f32
        } else {
            0.0
        };
        let is_warn = c == warn_col && inner_w >= 8;
        let is_quarter = inner_w >= 8 && (c == inner_w / 4 || c == inner_w / 2);

        let sym: &str;
        let mut style: Style;

        if ratio > 0.005 && c == tip_col {
            sym = if ascii {
                if props.selected {
                    "#"
                } else {
                    "|"
                }
            } else if props.selected {
                "◈"
            } else {
                "◆"
            };
            let tip_fg = if ratio >= 0.88 {
                props.palette.danger
            } else if props.selected {
                props.palette.accent
            } else if rgb {
                lerp_rgb(props.palette.primary, Color::Rgb(255, 255, 255), 0.35)
            } else {
                props.palette.text
            };
            style = Style::default().fg(tip_fg).add_modifier(Modifier::BOLD);
        } else if ratio > 0.005 && c < tip_col {
            let mut fg = if t >= 0.85 {
                lerp_rgb(
                    props.palette.warning,
                    props.palette.danger,
                    (t - 0.85) / 0.15,
                )
            } else if t >= 0.65 {
                lerp_rgb(
                    props.palette.primary,
                    props.palette.warning,
                    (t - 0.65) / 0.20,
                )
            } else {
                lerp_rgb(props.palette.success, props.palette.primary, t / 0.65)
            };

            let mut wave_hit = false;
            if io_pulse > 0.05 && !props.reduced_motion && rgb {
                let sweep =
                    ((t * 6.0 - props.phase_secs * (2.5 + io_pulse * 4.0)).sin() + 1.0) * 0.5;
                if sweep > 0.78 {
                    let g = ((sweep - 0.78) / 0.22) * (0.28 + io_pulse * 0.38);
                    fg = lerp_rgb(fg, io_col, g.clamp(0.0, 0.72));
                    wave_hit = true;
                }
            }

            sym = if ascii {
                if t >= 0.85 {
                    "!"
                } else {
                    "="
                }
            } else if is_warn {
                "╋"
            } else if t >= 0.85 {
                "▓"
            } else if c % 4 == 3 {
                "▬"
            } else {
                "▰"
            };
            style = Style::default().fg(fg);
            if rgb && (wave_hit || props.selected) {
                style = style.bg(lerp_rgb(
                    props.bg_color,
                    fg,
                    if wave_hit { 0.16 } else { 0.10 },
                ));
            }
        } else {
            sym = if ascii {
                if is_warn {
                    "|"
                } else if is_quarter {
                    "+"
                } else {
                    "-"
                }
            } else if is_warn {
                "┆"
            } else if is_quarter {
                "·"
            } else if t >= 0.85 {
                "┈"
            } else {
                "┄"
            };
            style = Style::default().fg(if is_warn {
                props.palette.warning
            } else if t >= 0.85 && rgb {
                lerp_rgb(props.palette.border, props.palette.danger, 0.4)
            } else {
                props.palette.border
            });
        }

        if let Some(cell) = buf.cell_mut((x, area.y)) {
            cell.set_symbol(sym).set_style(style);
        }
    }
}
