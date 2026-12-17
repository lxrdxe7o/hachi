use std::f32::consts::TAU;

use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
};

use crate::audio_fft::{SpectrumState, SPECTRUM_BANDS, WAVEFORM_SAMPLES};
use crate::ui::animation::{lerp_rgb, pulse_color};
use crate::ui::icons::GlyphMode;
use crate::ui::telemetry_graph::{can_rgb_blend, MonotoneSpline};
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

/// Selectable visualizer modes for Tab 3 Panel 1 (`PipeWire Audio & Media`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioVizMode {
    #[default]
    HarmonicSpectrum,
    Oscilloscope,
    Waterfall,
}

impl AudioVizMode {
    pub fn next(self) -> Self {
        match self {
            Self::HarmonicSpectrum => Self::Oscilloscope,
            Self::Oscilloscope => Self::Waterfall,
            Self::Waterfall => Self::HarmonicSpectrum,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::HarmonicSpectrum => Self::Waterfall,
            Self::Oscilloscope => Self::HarmonicSpectrum,
            Self::Waterfall => Self::Oscilloscope,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::HarmonicSpectrum => "SPEC",
            Self::Oscilloscope => "SCOPE",
            Self::Waterfall => "FALL",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::HarmonicSpectrum => "Harmonic Spectrum",
            Self::Oscilloscope => "Oscilloscope",
            Self::Waterfall => "Waterfall",
        }
    }

    pub fn sub_label(self, alt: bool) -> &'static str {
        match self {
            Self::HarmonicSpectrum => {
                if alt {
                    "LED-EQ"
                } else {
                    "MIRROR"
                }
            }
            Self::Oscilloscope => {
                if alt {
                    "PHASE"
                } else {
                    "TIME"
                }
            }
            Self::Waterfall => {
                if alt {
                    "RIDGE"
                } else {
                    "HEAT"
                }
            }
        }
    }
}

/// Parameters for rendering the Panel 1 audio visualizer deck.
pub struct AudioVizProps<'a> {
    pub spectrum: &'a SpectrumState,
    pub mode: AudioVizMode,
    pub alt_style: bool,
    pub muted: bool,
    pub focused: bool,
    pub zoomed: bool,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub glyph_mode: GlyphMode,
    pub palette: &'a ThemePalette,
}

/// Parameters for calibrated studio fader tracks (Output 0..150% / Mic 0..100%).
pub struct StudioFaderProps<'a> {
    pub value: f32,
    pub max_val: f32,
    pub unity_pct: Option<f32>,
    pub muted: bool,
    pub focused: bool,
    pub dragging: bool,
    pub vu_level: f32,
    pub beat_pulse: f32,
    pub start_color: Color,
    pub mid_color: Color,
    pub end_color: Color,
    pub bg_color: Color,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub glyph_mode: GlyphMode,
    pub palette: &'a ThemePalette,
}

/// Parameters for symmetrical Braille MPRIS playback waveform scrub bar.
pub struct MediaTimelineProps<'a> {
    pub seed: u64,
    pub progress: f32,
    pub playing: bool,
    pub vu_level: f32,
    pub beat_pulse: f32,
    pub dragging: bool,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub glyph_mode: GlyphMode,
    pub palette: &'a ThemePalette,
}

/// Parameters for compact inline per-app stream micro-faders.
pub struct StreamMeterProps<'a> {
    pub value: f32,
    pub max_val: f32,
    pub muted: bool,
    pub selected: bool,
    pub dragging: bool,
    pub activity_pulse: f32,
    pub bg_color: Color,
    pub glyph_mode: GlyphMode,
    pub palette: &'a ThemePalette,
}

/// Convert PipeWire percentage (`0..=150`) to perceptual cubic dB (`None` at 0%).
pub fn volume_pct_to_db(pct: u8) -> Option<f32> {
    if pct == 0 {
        None
    } else {
        Some(60.0 * (pct as f32 / 100.0).log10())
    }
}

/// Format dB concisely (`"-∞dB"`, `"0.0dB"`, `"-6.2dB"`, `"+4.8dB"`).
pub fn format_db_compact(db: Option<f32>) -> String {
    match db {
        None => "-∞dB".to_string(),
        Some(v) if v.abs() < 0.05 => "0.0dB".to_string(),
        Some(v) => format!("{:+.1}dB", v),
    }
}

/// Map a pointer X coordinate inside a studio/micro fader `Rect` into `0..=max_vol`.
pub fn map_pos_to_audio_volume(rect: Rect, x: u16, max_vol: u8) -> u8 {
    if rect.width == 0 || max_vol == 0 {
        return 0;
    }
    let (inner_x, inner_w) = if rect.width >= 4 {
        (rect.x + 1, rect.width - 2)
    } else {
        (rect.x, rect.width)
    };
    let rel = x.saturating_sub(inner_x).min(inner_w.saturating_sub(1));
    let span = inner_w.saturating_sub(1).max(1) as f32;
    ((rel as f32 / span) * max_vol as f32)
        .round()
        .clamp(0.0, max_vol as f32) as u8
}

/// Map a pointer X coordinate across the MPRIS timeline bar to target track seconds.
pub fn map_pos_to_mpris_secs(rect: Rect, x: u16, length_secs: u64) -> u64 {
    if rect.width == 0 || length_secs == 0 {
        return 0;
    }
    let rel = x.saturating_sub(rect.x).min(rect.width.saturating_sub(1));
    let span = rect.width.saturating_sub(1).max(1) as f32;
    ((rel as f32 / span) * length_secs as f32)
        .round()
        .clamp(0.0, length_secs as f32) as u64
}

/// Compute a deterministic acoustic waveform silhouette amplitude (`0.18..=1.0`) for a track.
pub fn track_waveform_envelope(seed: u64, col: usize, total_cols: usize) -> f32 {
    let denom = total_cols.saturating_sub(1).max(1) as f32;
    let u = (col as f32 / denom).clamp(0.0, 1.0);

    // Deterministic per-track parameters extracted from 64-bit hash seed.
    let s1 = ((seed & 0xFFFF) as f32 / 65535.0) * TAU;
    let s2 = (((seed >> 16) & 0xFFFF) as f32 / 65535.0) * TAU;
    let s3 = (((seed >> 32) & 0xFFFF) as f32 / 65535.0) * TAU;
    let phrase_freq = 2.0 + ((seed >> 48) & 0x7) as f32 * 0.45;

    let macro_arch = (u * std::f32::consts::PI).sin().powf(0.45) * 0.35 + 0.65;
    let chorus = 0.5 + 0.5 * (u * phrase_freq * TAU + s1).sin();
    let beat = 0.5 + 0.5 * (u * 13.0 * TAU + s2).cos();
    let detail = 0.5 + 0.5 * ((col as f32) * 1.37 + s3).sin();

    let env = macro_arch * (0.28 + 0.38 * chorus + 0.22 * beat + 0.12 * detail);
    env.clamp(0.18, 1.0)
}

/// Infer a single-width device glyph matching speaker/headphone/HDMI/USB/mic hardware.
pub fn infer_audio_device_glyph(name: &str, is_input: bool, ascii: bool) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if is_input {
        if lower.contains("usb") || lower.contains("shure") || lower.contains("pod") {
            return if ascii { "[U]" } else { "◈" };
        }
        return if ascii { "[M]" } else { "◎" };
    }
    if lower.contains("sony")
        || lower.contains("wh-")
        || lower.contains("wf-")
        || lower.contains("headphone")
        || lower.contains("headset")
        || lower.contains("buds")
        || lower.contains("airpods")
        || lower.contains("bluetooth")
        || lower.contains("ldac")
    {
        if ascii {
            "[H]"
        } else {
            "☊"
        }
    } else if lower.contains("hdmi") || lower.contains("displayport") || lower.contains("dp ") {
        if ascii {
            "[D]"
        } else {
            "▣"
        }
    } else if lower.contains("usb") || lower.contains("dac") || lower.contains("focusrite") {
        if ascii {
            "[U]"
        } else {
            "◈"
        }
    } else if ascii {
        "[S]"
    } else {
        "♫"
    }
}

/// Render the Panel 1 visualizer deck (normal single-mode or zoomed dual mastering cockpit).
pub fn render_audio_visualizer(area: Rect, buf: &mut Buffer, props: &AudioVizProps<'_>) {
    if area.width < 8 || area.height < 2 {
        return;
    }

    if props.zoomed && area.width >= 64 {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(61),
                Constraint::Percentage(35),
                Constraint::Length(5),
            ])
            .spacing(1)
            .split(area);

        render_single_mode(cols[0], buf, props.mode, props.alt_style, props);

        let (companion_mode, companion_alt) = match props.mode {
            AudioVizMode::HarmonicSpectrum => (AudioVizMode::Oscilloscope, true),
            AudioVizMode::Oscilloscope => (AudioVizMode::HarmonicSpectrum, false),
            AudioVizMode::Waterfall => (AudioVizMode::Oscilloscope, false),
        };
        render_single_mode(cols[1], buf, companion_mode, companion_alt, props);
        render_vertical_master_rack(cols[2], buf, props);
        return;
    }

    render_single_mode(area, buf, props.mode, props.alt_style, props);
}

fn render_single_mode(
    area: Rect,
    buf: &mut Buffer,
    mode: AudioVizMode,
    alt_style: bool,
    props: &AudioVizProps<'_>,
) {
    match mode {
        AudioVizMode::HarmonicSpectrum => {
            if alt_style {
                render_led_eq_mode(area, buf, props);
            } else {
                render_mirrored_spline_mode(area, buf, props);
            }
        }
        AudioVizMode::Oscilloscope => {
            if alt_style {
                render_phase_goniometer(area, buf, props);
            } else {
                render_waveform_scope(area, buf, props);
            }
        }
        AudioVizMode::Waterfall => {
            if alt_style {
                render_ridge_cascade(area, buf, props);
            } else {
                render_waterfall_heatmap(area, buf, props);
            }
        }
    }
}

fn active_spectrum_sample(
    props: &AudioVizProps<'_>,
    out_bands: &mut [f32; SPECTRUM_BANDS],
) -> bool {
    if props.muted {
        out_bands.fill(0.0);
        return false;
    }
    let has_sig = props.spectrum.active_signal;
    if has_sig {
        *out_bands = props.spectrum.bands;
        return true;
    }
    // Gentle standby carrier harmonic ripple when unmuted & idle so canvas feels alive.
    for (i, slot) in out_bands.iter_mut().enumerate() {
        let u = i as f32 / SPECTRUM_BANDS as f32;
        if props.reduced_motion {
            *slot = 0.04;
        } else {
            let ripple = 0.5 + 0.5 * (u * TAU * 2.0 - props.phase_secs * 2.1).sin();
            *slot = 0.03 + 0.04 * ripple;
        }
    }
    false
}

fn render_mirrored_spline_mode(area: Rect, buf: &mut Buffer, props: &AudioVizProps<'_>) {
    if area.width < 8 || area.height < 2 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let rgb = can_rgb_blend(props.palette, panel_bg);

    let mut sampled_bands = [0.0f32; SPECTRUM_BANDS];
    let has_sig = active_spectrum_sample(props, &mut sampled_bands);

    let rows = area.height as usize;
    let upper_rows = if rows >= 4 {
        (rows * 7 + 5) / 10
    } else if rows == 3 {
        2
    } else {
        rows
    };
    let horizon_y = area.y + (upper_rows as u16).saturating_sub(1);
    let reflect_rows = rows.saturating_sub(upper_rows);

    if ascii || props.muted {
        render_mirrored_ascii_fallback(area, buf, props, &sampled_bands, upper_rows, reflect_rows);
        return;
    }

    let sub_cols = (area.width as usize) * 2;
    let upper_sub_h = upper_rows * 4;
    let reflect_sub_h = reflect_rows * 4;

    let band_vec: Vec<f32> = sampled_bands.to_vec();
    let peak_vec: Vec<f32> = props.spectrum.peaks.to_vec();
    let val_spline = MonotoneSpline::with_bounds(&band_vec, 0.0, 1.0);
    let peak_spline = MonotoneSpline::with_bounds(&peak_vec, 0.0, 1.0);

    let pulse_lift = if props.reduced_motion {
        0.0
    } else {
        props.spectrum.beat_pulse * 0.16
    };

    for cell_dx in 0..area.width as usize {
        let cell_x = area.x + cell_dx as u16;
        let u_cell = cell_dx as f32 / area.width.saturating_sub(1).max(1) as f32;
        let base_col = acoustic_band_color(props.palette, u_cell);

        let mut upper_masks = vec![0u8; upper_rows];
        let mut max_col_val = 0.0f32;
        let mut max_col_peak = 0.0f32;

        for (sub, braille_col) in BRAILLE_BITS.iter().enumerate() {
            let sc = cell_dx * 2 + sub;
            let t = (sc as f32 / sub_cols.saturating_sub(1).max(1) as f32)
                * (SPECTRUM_BANDS - 1) as f32;
            let val = val_spline.eval(t).clamp(0.0, 1.0);
            let peak = peak_spline.eval(t).clamp(val, 1.0);
            max_col_val = max_col_val.max(val);
            max_col_peak = max_col_peak.max(peak);

            let top_dot = ((val * (upper_sub_h.saturating_sub(1)) as f32).round() as usize)
                .min(upper_sub_h.saturating_sub(1));

            for dot_y in 0..=top_dot {
                let py = upper_sub_h - 1 - dot_y;
                let cr = py / 4;
                let dy = py % 4;
                let fill_threshold = if dot_y == top_dot || dot_y + 1 == top_dot {
                    1.0
                } else {
                    let norm_h = dot_y as f32 / top_dot.max(1) as f32;
                    let dither = BAYER4[py % 4][sc % 4];
                    if norm_h > dither * 0.65 {
                        1.0
                    } else {
                        0.0
                    }
                };
                if fill_threshold > 0.5 && cr < upper_rows {
                    upper_masks[cr] |= braille_col[dy];
                }
            }

            if has_sig && peak > 0.08 && upper_sub_h >= 4 {
                let p_dot =
                    ((peak * (upper_sub_h - 1) as f32).round() as usize).min(upper_sub_h - 1);
                let py = upper_sub_h - 1 - p_dot;
                let cr = py / 4;
                let dy = py % 4;
                if cr < upper_rows {
                    upper_masks[cr] |= braille_col[dy];
                }
            }
        }

        // Render upper spline & peak cells
        let peak_row_from_bottom = ((max_col_peak * upper_rows.saturating_sub(1) as f32).round()
            as usize)
            .min(upper_rows.saturating_sub(1));

        for (cr, &mask) in upper_masks.iter().enumerate() {
            let cy = area.y + cr as u16;
            let row_from_bottom = upper_rows - 1 - cr;
            let row_u = row_from_bottom as f32 / upper_rows.saturating_sub(1).max(1) as f32;

            let ch = if mask == 0 {
                if cy == horizon_y {
                    '─'
                } else {
                    ' '
                }
            } else {
                char::from_u32(0x2800 + mask as u32).unwrap_or(' ')
            };

            let mut fg = if !has_sig {
                lerp_rgb(props.palette.text_dim, props.palette.primary, 0.32)
            } else if row_u >= 0.86 {
                lerp_rgb(
                    props.palette.warning,
                    props.palette.danger,
                    (row_u - 0.86) / 0.14,
                )
            } else {
                lerp_rgb(base_col, props.palette.accent, row_u * 0.55 + pulse_lift)
            };

            if has_sig && row_from_bottom == peak_row_from_bottom && max_col_peak > 0.12 {
                fg = if rgb {
                    lerp_rgb(fg, Color::Rgb(255, 255, 255), 0.35)
                } else {
                    props.palette.accent
                };
            }

            let bg = if rgb && has_sig && mask != 0 {
                lerp_rgb(panel_bg, base_col, (0.06 + max_col_val * 0.10).min(0.18))
            } else {
                panel_bg
            };

            if let Some(cell) = buf.cell_mut((cell_x, cy)) {
                let mut sym_buf = [0u8; 4];
                let sym = ch.encode_utf8(&mut sym_buf);
                let mut st = Style::default().fg(if mask == 0 && cy == horizon_y {
                    props.palette.border
                } else {
                    fg
                });
                if rgb {
                    st = st.bg(bg);
                }
                cell.set_symbol(sym).set_style(st);
            }
        }

        // Mirrored dim sub-reflection below horizon
        if reflect_rows > 0 {
            let mut refl_masks = vec![0u8; reflect_rows];
            for (sub, braille_col) in BRAILLE_BITS.iter().enumerate() {
                let sc = cell_dx * 2 + sub;
                let t = (sc as f32 / sub_cols.saturating_sub(1).max(1) as f32)
                    * (SPECTRUM_BANDS - 1) as f32;
                let val = (val_spline.eval(t) * 0.72).clamp(0.0, 1.0);
                let depth_dots = ((val * (reflect_sub_h.saturating_sub(1)) as f32).round()
                    as usize)
                    .min(reflect_sub_h.saturating_sub(1));
                for py in 0..=depth_dots {
                    let cr = py / 4;
                    let dy = py % 4;
                    let decay = 1.0 - (py as f32 / reflect_sub_h.max(1) as f32);
                    if cr < reflect_rows && decay > BAYER4[py % 4][sc % 4] * 0.85 {
                        refl_masks[cr] |= braille_col[dy];
                    }
                }
            }

            for (cr, &mask) in refl_masks.iter().enumerate() {
                let cy = area.y + (upper_rows + cr) as u16;
                let ch = if mask == 0 {
                    ' '
                } else {
                    char::from_u32(0x2800 + mask as u32).unwrap_or(' ')
                };
                let dim_fg = if rgb {
                    lerp_rgb(panel_bg, base_col, if has_sig { 0.42 } else { 0.22 })
                } else {
                    props.palette.text_dim
                };
                if let Some(cell) = buf.cell_mut((cell_x, cy)) {
                    let mut sym_buf = [0u8; 4];
                    cell.set_symbol(ch.encode_utf8(&mut sym_buf))
                        .set_style(Style::default().fg(dim_fg));
                }
            }
        }
    }

    // Horizon frequency ticks along the divider boundary when wide enough
    if area.width >= 26 && reflect_rows > 0 && horizon_y + 1 < area.bottom() {
        let freq_labels = [(0.08, "60"), (0.34, "250"), (0.62, "1k"), (0.88, "4k")];
        for (frac, lbl) in freq_labels {
            let lx = area.x + (area.width as f32 * frac).round() as u16;
            if lx + lbl.len() as u16 <= area.right() {
                buf.set_string(lx, area.bottom() - 1, lbl, props.palette.dim_style());
            }
        }
    }
}

fn render_mirrored_ascii_fallback(
    area: Rect,
    buf: &mut Buffer,
    props: &AudioVizProps<'_>,
    bands: &[f32; SPECTRUM_BANDS],
    upper_rows: usize,
    reflect_rows: usize,
) {
    let mid_y = area.y + (upper_rows as u16).saturating_sub(1);
    for col in 0..area.width as usize {
        let x = area.x + col as u16;
        if props.muted {
            if let Some(cell) = buf.cell_mut((x, mid_y)) {
                cell.set_symbol("-").set_style(props.palette.dim_style());
            }
            continue;
        }
        let b_idx = (col * SPECTRUM_BANDS) / area.width.max(1) as usize;
        let val = bands[b_idx.min(SPECTRUM_BANDS - 1)];
        let h_up = (val * upper_rows as f32).round() as usize;
        let u = col as f32 / area.width.saturating_sub(1).max(1) as f32;
        let col_fg = acoustic_band_color(props.palette, u);

        for r in 0..upper_rows {
            let from_bottom = upper_rows - 1 - r;
            let y = area.y + r as u16;
            let sym = if from_bottom < h_up {
                if props.glyph_mode == GlyphMode::Ascii {
                    "#"
                } else {
                    "▮"
                }
            } else if r + 1 == upper_rows {
                "-"
            } else {
                " "
            };
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(sym)
                    .set_style(Style::default().fg(if from_bottom < h_up {
                        col_fg
                    } else {
                        props.palette.border
                    }));
            }
        }
        for r in 0..reflect_rows {
            let y = area.y + (upper_rows + r) as u16;
            let h_dn = (val * 0.6 * reflect_rows as f32).round() as usize;
            let sym = if r < h_dn { "." } else { " " };
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(sym).set_style(props.palette.dim_style());
            }
        }
    }
    if props.muted && area.width >= 10 {
        let lbl = " MUTED ";
        let lx = area.x + (area.width.saturating_sub(lbl.len() as u16)) / 2;
        buf.set_string(
            lx,
            mid_y,
            lbl,
            Style::default()
                .fg(props.palette.danger)
                .add_modifier(Modifier::BOLD),
        );
    }
}

fn render_led_eq_mode(area: Rect, buf: &mut Buffer, props: &AudioVizProps<'_>) {
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let rgb = can_rgb_blend(props.palette, panel_bg);
    let mut sampled_bands = [0.0f32; SPECTRUM_BANDS];
    let has_sig = active_spectrum_sample(props, &mut sampled_bands);

    let cols = ((area.width.saturating_sub(1)) / 2).clamp(4, SPECTRUM_BANDS as u16) as usize;
    let rows = area.height as usize;
    let start_x = area.x + (area.width.saturating_sub(cols as u16 * 2)) / 2;

    for i in 0..cols {
        let band_idx = (i * SPECTRUM_BANDS) / cols.max(1);
        let u = i as f32 / cols.saturating_sub(1).max(1) as f32;
        let level = sampled_bands[band_idx].clamp(0.0, 1.0);
        let peak = if has_sig {
            props.spectrum.peaks[band_idx].clamp(level, 1.0)
        } else {
            0.0
        };
        let active_leds = (level * rows as f32 * 2.0).round() as usize;
        let peak_row =
            ((peak * (rows.saturating_sub(1)) as f32).round() as usize).min(rows.saturating_sub(1));
        let x = start_x + (i as u16) * 2;
        let base_col = acoustic_band_color(props.palette, u);

        for r in 0..rows {
            let from_bottom = rows - 1 - r;
            let row_u = from_bottom as f32 / rows.saturating_sub(1).max(1) as f32;
            let y = area.y + r as u16;
            let step_lo = from_bottom * 2;

            let led_col = if props.muted {
                props.palette.text_dim
            } else if row_u >= 0.85 {
                props.palette.danger
            } else if row_u >= 0.65 {
                lerp_rgb(
                    props.palette.accent,
                    props.palette.warning,
                    (row_u - 0.65) / 0.20,
                )
            } else {
                lerp_rgb(base_col, props.palette.accent, row_u * 0.45)
            };

            let (sym, fg) = if props.muted {
                (
                    if r + 1 == rows { "-" } else { " " },
                    props.palette.text_dim,
                )
            } else if active_leds >= step_lo + 2 {
                (if ascii { "=" } else { "▰" }, led_col)
            } else if active_leds == step_lo + 1 {
                (if ascii { "-" } else { "▪" }, led_col)
            } else if has_sig && peak > 0.08 && from_bottom == peak_row {
                (
                    if ascii { "^" } else { "▔" },
                    if rgb {
                        lerp_rgb(led_col, Color::Rgb(255, 255, 255), 0.45)
                    } else {
                        props.palette.accent
                    },
                )
            } else {
                (
                    if ascii { "." } else { "·" },
                    if rgb {
                        lerp_rgb(props.palette.surface, props.palette.border, 0.55)
                    } else {
                        props.palette.border
                    },
                )
            };

            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(sym).set_style(Style::default().fg(fg));
            }
        }
    }
}

fn render_waveform_scope(area: Rect, buf: &mut Buffer, props: &AudioVizProps<'_>) {
    if area.width < 8 || area.height < 2 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let rgb = can_rgb_blend(props.palette, panel_bg);

    let mid_row_y = area.y + area.height / 2;
    for dx in 0..area.width {
        let sym = if dx % 4 == 0 { "┼" } else { "─" };
        if let Some(cell) = buf.cell_mut((area.x + dx, mid_row_y)) {
            cell.set_symbol(if ascii { "-" } else { sym })
                .set_style(props.palette.divider_style());
        }
    }

    if props.muted {
        let tag = " [MUTED ZERO RAIL] ";
        let lx = area.x + area.width.saturating_sub(tag.len() as u16) / 2;
        buf.set_string(
            lx,
            mid_row_y,
            tag,
            Style::default()
                .fg(props.palette.danger)
                .add_modifier(Modifier::BOLD),
        );
        return;
    }

    let mut wf_samples = Vec::with_capacity(WAVEFORM_SAMPLES);
    let active_audio = props.spectrum.active_signal;
    for i in 0..WAVEFORM_SAMPLES {
        if active_audio {
            wf_samples.push(props.spectrum.waveform[i].clamp(-1.0, 1.0));
        } else if props.reduced_motion {
            wf_samples.push(0.0);
        } else {
            let u = i as f32 / WAVEFORM_SAMPLES as f32;
            wf_samples.push(0.14 * (u * TAU * 2.0 + props.phase_secs * 2.2).sin());
        }
    }

    if ascii {
        for dx in 0..area.width as usize {
            let idx = (dx * WAVEFORM_SAMPLES) / area.width.max(1) as usize;
            let val = wf_samples[idx.min(WAVEFORM_SAMPLES - 1)];
            let py = (((1.0 - (val * 0.5 + 0.5)) * (area.height.saturating_sub(1)) as f32).round()
                as u16)
                .min(area.height.saturating_sub(1));
            if let Some(cell) = buf.cell_mut((area.x + dx as u16, area.y + py)) {
                cell.set_symbol("*")
                    .set_style(Style::default().fg(props.palette.primary));
            }
        }
        return;
    }

    let spline = MonotoneSpline::with_bounds(&wf_samples, -1.0, 1.0);
    let sub_cols = (area.width as usize) * 2;
    let sub_h = (area.height as usize) * 4;
    let center_py = (sub_h.saturating_sub(1)) as f32 * 0.5;

    let mut primary_masks = vec![vec![0u8; area.height as usize]; area.width as usize];
    let mut ghost_masks = vec![vec![0u8; area.height as usize]; area.width as usize];

    let mut prev_py: Option<usize> = None;
    for sc in 0..sub_cols {
        let u = sc as f32 / sub_cols.saturating_sub(1).max(1) as f32;
        let t = u * (WAVEFORM_SAMPLES - 1) as f32;
        let val = spline.eval(t);
        let py =
            ((center_py - val * center_py * 0.92).round() as usize).min(sub_h.saturating_sub(1));

        let ghost_t = (t - 2.6).max(0.0);
        let ghost_val = spline.eval(ghost_t) * 0.85;
        let ghost_py = ((center_py - ghost_val * center_py * 0.92).round() as usize)
            .min(sub_h.saturating_sub(1));

        let cell_dx = sc / 2;
        let sub = sc % 2;

        // Vertical connect between adjacent sub-columns to keep steep slopes solid.
        let p0 = prev_py.unwrap_or(py).min(py);
        let p1 = prev_py.unwrap_or(py).max(py);
        for ydot in p0..=p1 {
            let cr = ydot / 4;
            let dy = ydot % 4;
            if cr < area.height as usize {
                primary_masks[cell_dx][cr] |= BRAILLE_BITS[sub][dy];
            }
        }
        prev_py = Some(py);

        let g_cr = ghost_py / 4;
        let g_dy = ghost_py % 4;
        if g_cr < area.height as usize {
            ghost_masks[cell_dx][g_cr] |= BRAILLE_BITS[sub][g_dy];
        }
    }

    for dx in 0..area.width as usize {
        let u = dx as f32 / area.width.saturating_sub(1).max(1) as f32;
        let trace_col = lerp_rgb(props.palette.primary, props.palette.secondary, u);
        let ghost_col = if rgb {
            lerp_rgb(panel_bg, props.palette.accent, 0.42)
        } else {
            props.palette.text_dim
        };

        for cr in 0..area.height as usize {
            let pm = primary_masks[dx][cr];
            let gm = ghost_masks[dx][cr];
            let mask = pm | gm;
            if mask == 0 {
                continue;
            }
            let ch = char::from_u32(0x2800 + mask as u32).unwrap_or(' ');
            let mut sym_buf = [0u8; 4];
            let fg = if pm != 0 {
                if active_audio {
                    trace_col
                } else {
                    props.palette.text_dim
                }
            } else {
                ghost_col
            };
            if let Some(cell) = buf.cell_mut((area.x + dx as u16, area.y + cr as u16)) {
                cell.set_symbol(ch.encode_utf8(&mut sym_buf))
                    .set_style(Style::default().fg(fg));
            }
        }
    }

    if area.width >= 20 {
        let badge = format!(
            "RMS {:>4.0} PK {:>4.0}dB",
            props.spectrum.rms_db, props.spectrum.peak_db
        );
        buf.set_string(area.x, area.y, badge, props.palette.dim_style());
    }
}

fn render_phase_goniometer(area: Rect, buf: &mut Buffer, props: &AudioVizProps<'_>) {
    if area.width < 8 || area.height < 2 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let rgb = can_rgb_blend(props.palette, panel_bg);

    let cx = (area.width as usize) as f32 * 0.5;
    let cy = (area.height as usize) as f32 * 0.5;

    // Crosshair axes
    let mid_x = area.x + (area.width / 2).min(area.width.saturating_sub(1));
    let mid_y = area.y + (area.height / 2).min(area.height.saturating_sub(1));
    for r in 0..area.height {
        if let Some(cell) = buf.cell_mut((mid_x, area.y + r)) {
            cell.set_symbol(if ascii { "|" } else { "│" })
                .set_style(props.palette.divider_style());
        }
    }
    for c in 0..area.width {
        if let Some(cell) = buf.cell_mut((area.x + c, mid_y)) {
            cell.set_symbol(if ascii { "-" } else { "─" })
                .set_style(props.palette.divider_style());
        }
    }
    if props.muted {
        if let Some(cell) = buf.cell_mut((mid_x, mid_y)) {
            cell.set_symbol("×").set_style(
                Style::default()
                    .fg(props.palette.danger)
                    .add_modifier(Modifier::BOLD),
            );
        }
        return;
    }

    if ascii {
        for i in 0..WAVEFORM_SAMPLES {
            let l = props.spectrum.waveform[i];
            let r = props.spectrum.waveform[(i + 6) % WAVEFORM_SAMPLES];
            let px = (cx + (l - r) * 0.45 * cx)
                .round()
                .clamp(0.0, area.width.saturating_sub(1) as f32) as u16;
            let py = (cy - (l + r) * 0.45 * cy)
                .round()
                .clamp(0.0, area.height.saturating_sub(1) as f32) as u16;
            if let Some(cell) = buf.cell_mut((area.x + px, area.y + py)) {
                cell.set_symbol("+")
                    .set_style(Style::default().fg(props.palette.secondary));
            }
        }
        return;
    }

    let sub_w = (area.width as usize) * 2;
    let sub_h = (area.height as usize) * 4;
    let scx = sub_w as f32 * 0.5;
    let scy = sub_h as f32 * 0.5;
    let radius = scx.min(scy * 1.1) * 0.86;

    let mut masks = vec![vec![0u8; area.height as usize]; area.width as usize];
    let mut ring_masks = vec![vec![0u8; area.height as usize]; area.width as usize];

    // Faint reference circle
    for deg in 0..36 {
        let ang = (deg as f32 / 36.0) * TAU;
        let px = (scx + ang.cos() * radius).round() as usize;
        let py = (scy + ang.sin() * (scy * 0.85)).round() as usize;
        let cdx = px / 2;
        let cr = py / 4;
        if cdx < area.width as usize && cr < area.height as usize {
            ring_masks[cdx][cr] |= BRAILLE_BITS[px % 2][py % 4];
        }
    }

    let has_sig = props.spectrum.active_signal;
    for i in 0..WAVEFORM_SAMPLES {
        let (x_norm, y_norm) = if has_sig {
            let l = props.spectrum.waveform[i];
            let r = props.spectrum.waveform[(i + 5) % WAVEFORM_SAMPLES];
            ((l - r) * 0.68, (l + r) * 0.68)
        } else if props.reduced_motion {
            let a = (i as f32 / WAVEFORM_SAMPLES as f32) * TAU;
            (0.28 * a.cos(), 0.28 * a.sin())
        } else {
            let a = (i as f32 / WAVEFORM_SAMPLES as f32) * TAU;
            (
                0.35 * (a + props.phase_secs * 1.6).cos(),
                0.35 * (a * 2.0 - props.phase_secs * 1.1).sin(),
            )
        };
        let px = (scx + x_norm * scx * 0.85)
            .round()
            .clamp(0.0, sub_w.saturating_sub(1) as f32) as usize;
        let py = (scy - y_norm * scy * 0.85)
            .round()
            .clamp(0.0, sub_h.saturating_sub(1) as f32) as usize;
        let cdx = px / 2;
        let cr = py / 4;
        if cdx < area.width as usize && cr < area.height as usize {
            masks[cdx][cr] |= BRAILLE_BITS[px % 2][py % 4];
        }
    }

    for dx in 0..area.width as usize {
        for cr in 0..area.height as usize {
            let rm = ring_masks[dx][cr];
            let pm = masks[dx][cr];
            let mask = rm | pm;
            if mask == 0 {
                continue;
            }
            let ch = char::from_u32(0x2800 + mask as u32).unwrap_or(' ');
            let mut sym_buf = [0u8; 4];
            let u = dx as f32 / area.width.saturating_sub(1).max(1) as f32;
            let fg = if pm != 0 {
                lerp_rgb(props.palette.primary, props.palette.secondary, u)
            } else if rgb {
                lerp_rgb(panel_bg, props.palette.border, 0.75)
            } else {
                props.palette.text_dim
            };
            if let Some(cell) = buf.cell_mut((area.x + dx as u16, area.y + cr as u16)) {
                cell.set_symbol(ch.encode_utf8(&mut sym_buf))
                    .set_style(Style::default().fg(fg));
            }
        }
    }

    let center_col = if has_sig && !props.reduced_motion {
        pulse_color(
            props.palette.primary,
            props.palette.accent,
            props.phase_secs,
            2.2,
        )
    } else {
        props.palette.accent
    };
    if let Some(cell) = buf.cell_mut((mid_x, mid_y)) {
        cell.set_symbol(if ascii { "*" } else { "◈" })
            .set_style(Style::default().fg(center_col).add_modifier(Modifier::BOLD));
    }
    if area.width >= 16 {
        buf.set_string(area.x, area.y, "PHASE", props.palette.dim_style());
    }
}

fn render_waterfall_heatmap(area: Rect, buf: &mut Buffer, props: &AudioVizProps<'_>) {
    if area.width < 8 || area.height < 2 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let wf = &props.spectrum.waterfall;
    let hist_len = wf.len();

    let rows = area.height as usize;
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let rgb = can_rgb_blend(props.palette, panel_bg);

    let sample_intensity = |row_idx_from_bottom: usize, col: usize| -> f32 {
        if props.muted {
            return 0.0;
        }
        if hist_len == 0 {
            let b_idx = (col * SPECTRUM_BANDS) / area.width.max(1) as usize;
            let live = props.spectrum.bands[b_idx.min(SPECTRUM_BANDS - 1)];
            return if row_idx_from_bottom == 0 { live } else { 0.0 };
        }
        if row_idx_from_bottom >= hist_len {
            return 0.0;
        }
        let frame = &wf[hist_len - 1 - row_idx_from_bottom];
        let f_band =
            (col as f32 / area.width.saturating_sub(1).max(1) as f32) * (SPECTRUM_BANDS - 1) as f32;
        let b0 = f_band.floor() as usize;
        let b1 = (b0 + 1).min(SPECTRUM_BANDS - 1);
        let frac = f_band - b0 as f32;
        let v0 = frame[b0] as f32 / 255.0;
        let v1 = frame[b1] as f32 / 255.0;
        (v0 + (v1 - v0) * frac).clamp(0.0, 1.0)
    };

    if rgb && !ascii {
        let total_px_rows = rows * 2;
        for r in 0..rows {
            let top_px_from_bottom = total_px_rows - 1 - (r * 2);
            let bot_px_from_bottom = top_px_from_bottom.saturating_sub(1);
            let y = area.y + r as u16;
            for c in 0..area.width as usize {
                let top_v = sample_intensity(top_px_from_bottom, c);
                let bot_v = sample_intensity(bot_px_from_bottom, c);
                let fg = heatmap_color(props.palette, panel_bg, top_v);
                let bg = heatmap_color(props.palette, panel_bg, bot_v);
                if let Some(cell) = buf.cell_mut((area.x + c as u16, y)) {
                    cell.set_symbol("▀")
                        .set_style(Style::default().fg(fg).bg(bg));
                }
            }
        }
    } else {
        const SHADE_UNI: [&str; 5] = [" ", "░", "▒", "▓", "█"];
        const SHADE_ASC: [&str; 5] = [" ", ".", ":", "=", "#"];
        for r in 0..rows {
            let from_bottom = rows - 1 - r;
            let y = area.y + r as u16;
            for c in 0..area.width as usize {
                let v = sample_intensity(from_bottom, c);
                let idx = (v * 4.0).round().clamp(0.0, 4.0) as usize;
                let sym = if ascii {
                    SHADE_ASC[idx]
                } else {
                    SHADE_UNI[idx]
                };
                if let Some(cell) = buf.cell_mut((area.x + c as u16, y)) {
                    cell.set_symbol(sym)
                        .set_style(Style::default().fg(if idx > 2 {
                            props.palette.accent
                        } else if idx > 0 {
                            props.palette.primary
                        } else {
                            props.palette.text_dim
                        }));
                }
            }
        }
    }
}

fn render_ridge_cascade(area: Rect, buf: &mut Buffer, props: &AudioVizProps<'_>) {
    if area.width < 8 || area.height < 2 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let wf = &props.spectrum.waterfall;
    let layers = (area.height as usize + 1).clamp(3, 8);
    let panel_bg = props.palette.panel_bg(props.focused, false);
    let rgb = can_rgb_blend(props.palette, panel_bg);

    if ascii {
        render_waterfall_heatmap(area, buf, props);
        return;
    }

    let sub_cols = (area.width as usize) * 2;
    let sub_h = (area.height as usize) * 4;
    let mut masks = vec![vec![0u8; area.height as usize]; area.width as usize];
    let mut layer_color_idx = vec![vec![0usize; area.height as usize]; area.width as usize];

    for layer in 0..layers {
        let hist_back = layer * 2;
        let frame_vals: [f32; SPECTRUM_BANDS] = if props.muted {
            [0.0; SPECTRUM_BANDS]
        } else if !wf.is_empty() {
            let idx = wf.len().saturating_sub(1 + hist_back);
            let mut out = [0.0f32; SPECTRUM_BANDS];
            for (dst, &b) in out.iter_mut().zip(wf[idx].iter()) {
                *dst = b as f32 / 255.0;
            }
            out
        } else {
            props.spectrum.bands
        };

        let baseline = ((layer as f32 + 0.5) / layers as f32) * (sub_h.saturating_sub(2)) as f32;
        let max_lift = (sub_h as f32 * 0.42).max(2.0);
        let shift_dx = layer * 2;

        for sc in 0..sub_cols {
            let adj_sc = (sc + shift_dx).min(sub_cols - 1);
            let f_band = (adj_sc as f32 / sub_cols.saturating_sub(1).max(1) as f32)
                * (SPECTRUM_BANDS - 1) as f32;
            let b0 = f_band.floor() as usize;
            let b1 = (b0 + 1).min(SPECTRUM_BANDS - 1);
            let frac = f_band - b0 as f32;
            let val = frame_vals[b0] + (frame_vals[b1] - frame_vals[b0]) * frac;

            let py = (baseline - val * max_lift)
                .round()
                .clamp(0.0, sub_h.saturating_sub(1) as f32) as usize;
            let cdx = sc / 2;
            let cr = py / 4;
            if cdx < area.width as usize && cr < area.height as usize {
                masks[cdx][cr] |= BRAILLE_BITS[sc % 2][py % 4];
                layer_color_idx[cdx][cr] = layer;
            }
        }
    }

    for dx in 0..area.width as usize {
        let u = dx as f32 / area.width.saturating_sub(1).max(1) as f32;
        let base = lerp_rgb(props.palette.primary, props.palette.secondary, u);
        for cr in 0..area.height as usize {
            let mask = masks[dx][cr];
            if mask == 0 {
                continue;
            }
            let layer = layer_color_idx[dx][cr];
            let depth = layer as f32 / layers.saturating_sub(1).max(1) as f32;
            let fg = if rgb {
                lerp_rgb(panel_bg, base, 0.35 + 0.65 * depth)
            } else if depth > 0.6 {
                props.palette.primary
            } else {
                props.palette.text_dim
            };
            let ch = char::from_u32(0x2800 + mask as u32).unwrap_or(' ');
            let mut sym_buf = [0u8; 4];
            if let Some(cell) = buf.cell_mut((area.x + dx as u16, area.y + cr as u16)) {
                cell.set_symbol(ch.encode_utf8(&mut sym_buf))
                    .set_style(Style::default().fg(fg));
            }
        }
    }
}

fn render_vertical_master_rack(area: Rect, buf: &mut Buffer, props: &AudioVizProps<'_>) {
    if area.width < 4 || area.height < 2 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let vals = [
        ("B", props.spectrum.bass_energy, props.palette.primary),
        ("M", props.spectrum.mid_energy, props.palette.secondary),
        ("H", props.spectrum.high_energy, props.palette.accent),
        ("V", props.spectrum.vu_level, props.palette.success),
    ];
    let meter_h = area.height.saturating_sub(1) as usize;
    for (i, (lbl, raw_val, col)) in vals.iter().enumerate() {
        let x = area.x + i as u16;
        if x >= area.right() {
            break;
        }
        let v = if props.muted { 0.0 } else { *raw_val };
        let filled = (v * meter_h as f32).round() as usize;
        for r in 0..meter_h {
            let from_bottom = meter_h - 1 - r;
            let y = area.y + r as u16;
            let sym = if from_bottom < filled {
                if ascii {
                    "|"
                } else {
                    "▮"
                }
            } else if ascii {
                "."
            } else {
                "·"
            };
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(sym)
                    .set_style(Style::default().fg(if from_bottom < filled {
                        *col
                    } else {
                        props.palette.border
                    }));
            }
        }
        buf.set_string(x, area.y + area.height - 1, *lbl, props.palette.dim_style());
    }
}

/// Draw calibrated studio hardware fader track with endcaps, unity detent, live VU glow, and overdrive zone.
pub fn draw_studio_fader_bar(buf: &mut Buffer, area: Rect, props: &StudioFaderProps<'_>) {
    if area.width < 4 || area.height == 0 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let rgb = can_rgb_blend(props.palette, props.bg_color);

    let active_cap = props.focused || props.dragging;
    let cap_style = Style::default().fg(if props.muted {
        props.palette.danger
    } else if active_cap {
        props.palette.accent
    } else {
        props.palette.border
    });

    if let Some(cell) = buf.cell_mut((area.x, area.y)) {
        cell.set_symbol(if ascii { "[" } else { "▕" })
            .set_style(cap_style);
    }
    if let Some(cell) = buf.cell_mut((area.right() - 1, area.y)) {
        cell.set_symbol(if ascii { "]" } else { "▏" })
            .set_style(cap_style);
    }

    let inner_x = area.x + 1;
    let inner_w = area.width.saturating_sub(2) as usize;
    if inner_w == 0 {
        return;
    }

    let ratio = (props.value / props.max_val.max(1.0)).clamp(0.0, 1.0);
    let thumb_col = if props.value <= 0.5 {
        0
    } else {
        ((ratio * (inner_w.saturating_sub(1)) as f32).round() as usize)
            .min(inner_w.saturating_sub(1))
    };

    let unity_col = props.unity_pct.and_then(|upct| {
        if upct > 0.0 && upct <= props.max_val {
            Some(
                (((upct / props.max_val) * inner_w.saturating_sub(1) as f32).round() as usize)
                    .min(inner_w.saturating_sub(1)),
            )
        } else {
            None
        }
    });

    let vu_col = if props.muted || props.vu_level <= 0.02 {
        0
    } else {
        ((props.vu_level.clamp(0.0, 1.0) * ratio * inner_w as f32).round() as usize).min(inner_w)
    };

    let boost_lift = if props.reduced_motion {
        0.0
    } else {
        props.beat_pulse * 0.18
    };

    for c in 0..inner_w {
        let x = inner_x + c as u16;
        let t = if inner_w > 1 {
            c as f32 / (inner_w - 1) as f32
        } else {
            0.0
        };
        let is_overdrive = unity_col.is_some_and(|uc| c > uc);
        let is_detent = unity_col == Some(c);
        let is_quarter = (inner_w >= 8)
            && (c == inner_w / 4
                || c == (inner_w * 3) / 4
                || (unity_col.is_none() && c == inner_w / 2));

        let sym: &str;
        let mut style: Style;

        if props.muted {
            if c == thumb_col && props.value > 0.5 {
                sym = "×";
                style = Style::default()
                    .fg(props.palette.danger)
                    .add_modifier(Modifier::BOLD);
            } else {
                sym = if ascii {
                    "-"
                } else if is_quarter {
                    "·"
                } else {
                    "╌"
                };
                style = props.palette.dim_style();
            }
        } else if c == thumb_col {
            sym = if ascii {
                if active_cap {
                    "#"
                } else {
                    "|"
                }
            } else if active_cap {
                "◈"
            } else {
                "◆"
            };
            let thumb_fg = if is_overdrive {
                props.palette.danger
            } else if props.dragging || props.focused {
                props.palette.accent
            } else if rgb {
                lerp_rgb(props.end_color, Color::Rgb(255, 255, 255), 0.35)
            } else {
                props.palette.text
            };
            style = Style::default().fg(thumb_fg).add_modifier(Modifier::BOLD);
        } else if c < thumb_col && props.value > 0.5 {
            let mut fg = if is_overdrive {
                let ot = unity_col
                    .map(|uc| (c - uc) as f32 / (inner_w.saturating_sub(uc + 1)).max(1) as f32)
                    .unwrap_or(1.0);
                lerp_rgb(props.palette.warning, props.palette.danger, ot)
            } else if t < 0.5 {
                lerp_rgb(props.start_color, props.mid_color, t * 2.0)
            } else {
                lerp_rgb(props.mid_color, props.end_color, (t - 0.5) * 2.0)
            };

            let in_vu = c < vu_col;
            if in_vu && rgb {
                fg = lerp_rgb(fg, Color::Rgb(255, 255, 255), (0.14 + boost_lift).min(0.45));
            } else if !props.reduced_motion && rgb {
                let wave = (t * 7.0 - props.phase_secs * 3.2).sin();
                if wave > 0.80 {
                    fg = lerp_rgb(fg, Color::Rgb(255, 255, 255), 0.25);
                }
            }

            sym = if ascii {
                if is_overdrive {
                    "!"
                } else if in_vu {
                    "#"
                } else {
                    "="
                }
            } else if is_detent {
                "╋"
            } else if is_overdrive {
                "▓"
            } else if in_vu {
                "▰"
            } else {
                "▬"
            };
            style = Style::default().fg(fg);
            if rgb && in_vu {
                let bg = lerp_rgb(props.bg_color, fg, 0.14);
                style = style.bg(bg);
            }
        } else {
            sym = if ascii {
                if is_detent {
                    "|"
                } else if is_quarter {
                    "+"
                } else {
                    "-"
                }
            } else if is_detent {
                "┆"
            } else if is_quarter {
                "·"
            } else if is_overdrive {
                "┈"
            } else {
                "┄"
            };
            style = Style::default().fg(if is_detent {
                props.palette.warning
            } else if is_overdrive {
                if rgb {
                    lerp_rgb(props.palette.border, props.palette.danger, 0.45)
                } else {
                    props.palette.text_dim
                }
            } else {
                props.palette.border
            });
        }

        if let Some(cell) = buf.cell_mut((x, area.y)) {
            cell.set_symbol(sym).set_style(style);
        }
    }
}

/// Draw a symmetrical 1-row Braille acoustic waveform scrub bar for MPRIS tracks.
pub fn draw_media_timeline_bar(buf: &mut Buffer, area: Rect, props: &MediaTimelineProps<'_>) {
    if area.width < 3 || area.height == 0 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let rgb = can_rgb_blend(props.palette, props.palette.surface);

    let progress = props.progress.clamp(0.0, 1.0);
    let play_col = ((progress * (area.width.saturating_sub(1)) as f32).round() as usize)
        .min(area.width.saturating_sub(1) as usize);
    let total_subs = area.width as usize * 2;
    let shimmer = if props.playing && !props.reduced_motion {
        props.vu_level * 0.25 + props.beat_pulse * 0.2
    } else {
        0.0
    };

    for c in 0..area.width as usize {
        let x = area.x + c as u16;
        let t = c as f32 / area.width.saturating_sub(1).max(1) as f32;

        if c == play_col {
            let sym = if ascii {
                if props.playing {
                    ">"
                } else {
                    "|"
                }
            } else if props.dragging {
                "◈"
            } else if props.playing {
                "┃"
            } else {
                "║"
            };
            let fg = if props.dragging || props.playing {
                props.palette.accent
            } else {
                props.palette.warning
            };
            if let Some(cell) = buf.cell_mut((x, area.y)) {
                cell.set_symbol(sym)
                    .set_style(Style::default().fg(fg).add_modifier(Modifier::BOLD));
            }
            continue;
        }

        let played = c < play_col;
        if ascii {
            let sym = if played { "=" } else { "-" };
            if let Some(cell) = buf.cell_mut((x, area.y)) {
                cell.set_symbol(sym).set_style(if played {
                    Style::default().fg(props.palette.primary)
                } else {
                    props.palette.dim_style()
                });
            }
            continue;
        }

        let mut mask = 0u8;
        for (sub, braille_col) in BRAILLE_BITS.iter().enumerate() {
            let sc = c * 2 + sub;
            let base_env = track_waveform_envelope(props.seed, sc, total_subs);
            let proximity = 1.0 - ((c as i32 - play_col as i32).abs() as f32 / 6.0).clamp(0.0, 1.0);
            let env = if played {
                (base_env + proximity * shimmer).clamp(0.2, 1.0)
            } else {
                base_env
            };

            let half_dots = if env >= 0.72 { 2 } else { 1 };
            // Centered symmetric dots: inner (dy=1,2), outer (dy=0,3)
            mask |= braille_col[1] | braille_col[2];
            if half_dots >= 2 {
                mask |= braille_col[0] | braille_col[3];
            }
        }

        let ch = char::from_u32(0x2800 + mask as u32).unwrap_or('⣿');
        let mut sym_buf = [0u8; 4];
        let fg = if played {
            let base = if t < 0.6 {
                lerp_rgb(props.palette.secondary, props.palette.primary, t / 0.6)
            } else {
                lerp_rgb(props.palette.primary, props.palette.accent, (t - 0.6) / 0.4)
            };
            if rgb && play_col.saturating_sub(c) <= 2 {
                lerp_rgb(base, Color::Rgb(255, 255, 255), 0.25)
            } else {
                base
            }
        } else if rgb {
            lerp_rgb(props.palette.surface, props.palette.text_dim, 0.52)
        } else {
            props.palette.text_dim
        };

        if let Some(cell) = buf.cell_mut((x, area.y)) {
            cell.set_symbol(ch.encode_utf8(&mut sym_buf))
                .set_style(Style::default().fg(fg));
        }
    }
}

/// Draw compact inline stream micro-fader (`▕▰▰◆┄▏`).
pub fn draw_stream_meter_bar(buf: &mut Buffer, area: Rect, props: &StreamMeterProps<'_>) {
    if area.width < 4 || area.height == 0 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let rgb = can_rgb_blend(props.palette, props.bg_color);

    let cap_fg = if props.muted {
        props.palette.danger
    } else if props.dragging || props.selected {
        props.palette.accent
    } else {
        props.palette.border
    };
    if let Some(cell) = buf.cell_mut((area.x, area.y)) {
        cell.set_symbol(if ascii { "[" } else { "▕" })
            .set_style(Style::default().fg(cap_fg));
    }
    if let Some(cell) = buf.cell_mut((area.right() - 1, area.y)) {
        cell.set_symbol(if ascii { "]" } else { "▏" })
            .set_style(Style::default().fg(cap_fg));
    }

    let inner_x = area.x + 1;
    let inner_w = area.width.saturating_sub(2) as usize;
    let ratio = (props.value / props.max_val.max(1.0)).clamp(0.0, 1.0);
    let thumb_col = if props.value <= 0.5 {
        0
    } else {
        ((ratio * inner_w.saturating_sub(1) as f32).round() as usize).min(inner_w.saturating_sub(1))
    };
    let unity_col =
        (((100.0 / props.max_val.max(100.0)) * inner_w.saturating_sub(1) as f32).round() as usize)
            .min(inner_w.saturating_sub(1));

    for c in 0..inner_w {
        let x = inner_x + c as u16;
        let is_over = c > unity_col;
        let (sym, fg) = if props.muted {
            (if ascii { "-" } else { "╌" }, props.palette.text_dim)
        } else if c == thumb_col {
            (
                if ascii {
                    "|"
                } else if props.dragging {
                    "◈"
                } else {
                    "◆"
                },
                if is_over {
                    props.palette.danger
                } else {
                    props.palette.accent
                },
            )
        } else if c < thumb_col {
            let t = c as f32 / inner_w.saturating_sub(1).max(1) as f32;
            let base = if is_over {
                props.palette.warning
            } else {
                lerp_rgb(props.palette.secondary, props.palette.primary, t)
            };
            let lifted = if rgb && props.activity_pulse > 0.1 {
                lerp_rgb(base, Color::Rgb(255, 255, 255), props.activity_pulse * 0.2)
            } else {
                base
            };
            (
                if ascii {
                    "="
                } else if is_over {
                    "▓"
                } else {
                    "▰"
                },
                lifted,
            )
        } else if c == unity_col && props.max_val > 105.0 {
            (if ascii { ":" } else { "┆" }, props.palette.warning)
        } else {
            (if ascii { "." } else { "┄" }, props.palette.border)
        };

        if let Some(cell) = buf.cell_mut((x, area.y)) {
            let mut st = Style::default().fg(fg);
            if props.selected && !props.dragging && rgb {
                st = st.bg(props.bg_color);
            }
            cell.set_symbol(sym).set_style(st);
        }
    }
}

fn acoustic_band_color(palette: &ThemePalette, u: f32) -> Color {
    let u = u.clamp(0.0, 1.0);
    if u < 0.48 {
        lerp_rgb(palette.primary, palette.secondary, u / 0.48)
    } else {
        lerp_rgb(palette.secondary, palette.accent, (u - 0.48) / 0.52)
    }
}

fn heatmap_color(palette: &ThemePalette, bg: Color, intensity: f32) -> Color {
    let v = intensity.clamp(0.0, 1.0);
    if v < 0.04 {
        bg
    } else if v < 0.30 {
        lerp_rgb(bg, palette.primary, (v - 0.04) / 0.26)
    } else if v < 0.62 {
        lerp_rgb(palette.primary, palette.secondary, (v - 0.30) / 0.32)
    } else if v < 0.86 {
        lerp_rgb(palette.secondary, palette.accent, (v - 0.62) / 0.24)
    } else {
        lerp_rgb(palette.accent, Color::Rgb(255, 250, 240), (v - 0.86) / 0.14)
    }
}
