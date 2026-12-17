use std::f32::consts::TAU;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

use crate::ui::theme::ThemePalette;

/// Critically-damped spring interpolator for silky 60 FPS UI motion.
#[derive(Debug, Clone, Copy)]
pub struct SpringValue {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl SpringValue {
    pub fn new(initial: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness,
            damping,
        }
    }

    pub fn standard(initial: f32) -> Self {
        Self::new(initial, 190.0, 26.5)
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    pub fn snap(&mut self, val: f32) {
        self.value = val;
        self.target = val;
        self.velocity = 0.0;
    }

    pub fn update(&mut self, dt: f32) {
        let clamped_dt = dt.clamp(0.0, 0.05);
        if clamped_dt <= 0.0 {
            return;
        }
        // Sub-step to guarantee stability even at low FPS
        let steps = if clamped_dt > 0.017 { 3 } else { 1 };
        let sub_dt = clamped_dt / steps as f32;

        for _ in 0..steps {
            let disp = self.target - self.value;
            let accel = self.stiffness * disp - self.damping * self.velocity;
            self.velocity += accel * sub_dt;
            self.value += self.velocity * sub_dt;

            if disp.abs() < 0.01 && self.velocity.abs() < 0.05 {
                self.value = self.target;
                self.velocity = 0.0;
                break;
            }
        }
    }

    pub fn update_or_snap(&mut self, dt: f32, reduced_motion: bool) {
        if reduced_motion {
            self.snap(self.target);
        } else {
            self.update(dt);
        }
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn is_settled(&self) -> bool {
        (self.target - self.value).abs() < 0.02 && self.velocity.abs() < 0.05
    }
}

/// Smoothly interpolate two RGB colors. Falls back gracefully for non-RGB colors.
pub fn lerp_rgb(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    match (a, b) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let r = (r1 as f32 + (r2 as f32 - r1 as f32) * t).round() as u8;
            let g = (g1 as f32 + (g2 as f32 - g1 as f32) * t).round() as u8;
            let b_ch = (b1 as f32 + (b2 as f32 - b1 as f32) * t).round() as u8;
            Color::Rgb(r, g, b_ch)
        }
        _ => {
            if t < 0.5 {
                a
            } else {
                b
            }
        }
    }
}

/// Smooth sine-eased breathing color between `base` and `bright`.
pub fn pulse_color(base: Color, bright: Color, phase_secs: f32, freq_hz: f32) -> Color {
    let t = 0.5 + 0.5 * (phase_secs * freq_hz * TAU).sin();
    lerp_rgb(base, bright, t)
}

/// 8-step braille fan rotor glyph from continuous angle in radians.
pub fn rotor_glyph(angle_rad: f32) -> &'static str {
    const GLYPHS: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];
    let norm = angle_rad.rem_euclid(TAU) / TAU;
    let idx = ((norm * GLYPHS.len() as f32) as usize) % GLYPHS.len();
    GLYPHS[idx]
}

/// UTF-8 safe string truncation by character count (never slices mid-codepoint).
pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

/// Format seconds into concise human uptime (e.g., `2d 22h 19m`).
pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    if days > 0 {
        format!("{}d {}h {}m", days, hours, mins)
    } else if hours > 0 {
        format!("{}h {}m", hours, mins)
    } else {
        format!("{}m {}s", mins, secs % 60)
    }
}

/// Format KB/s throughput cleanly (`240 KB/s` or `1.4 MB/s`).
pub fn format_rate_kbs(kbs: f32) -> String {
    if kbs >= 1024.0 {
        format!("{:.1} MB/s", kbs / 1024.0)
    } else if kbs >= 10.0 {
        format!("{:.0} KB/s", kbs)
    } else {
        format!("{:.1} KB/s", kbs.max(0.0))
    }
}

/// Format KB/s throughput into <=5 chars for axis ticks & HUD pills (`0K`, `0.8K`, `1.8M`, `1.2G`).
pub fn format_rate_compact(kbs: f32) -> String {
    if !kbs.is_finite() || kbs <= 0.0 {
        return "0K".to_string();
    }
    if kbs < 10.0 {
        let s = format!("{:.1}K", kbs);
        if s == "0.0K" {
            return "0K".to_string();
        }
        s
    } else if kbs < 1024.0 {
        format!("{:.0}K", kbs)
    } else {
        let mb = kbs / 1024.0;
        if mb < 10.0 {
            format!("{:.1}M", mb)
        } else if mb < 1024.0 {
            format!("{:.0}M", mb)
        } else {
            let gb = mb / 1024.0;
            if gb < 10.0 {
                format!("{:.1}G", gb)
            } else {
                format!("{:.0}G", gb)
            }
        }
    }
}

/// Format total byte count into compact string (`0B`, `512B`, `42K`, `14.2M`, `1.8G`).
pub fn format_bytes_compact(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{}B", bytes);
    }
    let kb = bytes as f64 / 1024.0;
    if kb < 10.0 {
        return format!("{:.1}K", kb);
    }
    if kb < 1024.0 {
        return format!("{:.0}K", kb);
    }
    let mb = kb / 1024.0;
    if mb < 100.0 {
        return format!("{:.1}M", mb);
    }
    if mb < 1024.0 {
        return format!("{:.0}M", mb);
    }
    let gb = mb / 1024.0;
    if gb < 100.0 {
        return format!("{:.1}G", gb);
    }
    if gb < 1024.0 {
        return format!("{:.0}G", gb);
    }
    let tb = gb / 1024.0;
    if tb < 100.0 {
        format!("{:.1}T", tb)
    } else {
        format!("{:.0}T", tb)
    }
}

/// Draw a sub-character smooth horizontal gauge using 1/8th Unicode blocks (`▏▎▍▌▋▊▉█`).
#[allow(clippy::too_many_arguments)]
pub fn draw_smooth_bar(
    buf: &mut Buffer,
    area: Rect,
    ratio: f32,
    start_color: Color,
    end_color: Color,
    empty_color: Color,
    bg_color: Color,
    shimmer_phase: Option<f32>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    const FRACS: [&str; 8] = [" ", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];

    let clamped = ratio.clamp(0.0, 1.0);
    let total_eighths = (clamped * area.width as f32 * 8.0).round() as usize;
    let full_cells = total_eighths / 8;
    let rem_eighth = total_eighths % 8;

    for col in 0..area.width as usize {
        let x = area.x + col as u16;
        let t = if area.width > 1 {
            col as f32 / (area.width - 1) as f32
        } else {
            0.0
        };

        let mut fg = lerp_rgb(start_color, end_color, t);
        if let Some(phase) = shimmer_phase {
            let wave = (t * 6.0 - phase * 3.5).sin();
            if wave > 0.72 && matches!(start_color, Color::Rgb(..)) {
                let glow = ((wave - 0.72) / 0.28).clamp(0.0, 1.0) * 0.45;
                fg = lerp_rgb(fg, Color::Rgb(255, 255, 255), glow);
            }
        }

        if let Some(cell) = buf.cell_mut((x, area.y)) {
            if col < full_cells {
                cell.set_symbol("█")
                    .set_style(Style::default().fg(fg).bg(bg_color));
            } else if col == full_cells && rem_eighth > 0 {
                cell.set_symbol(FRACS[rem_eighth])
                    .set_style(Style::default().fg(fg).bg(bg_color));
            } else {
                cell.set_symbol("─").set_style(
                    Style::default()
                        .fg(empty_color)
                        .bg(bg_color)
                        .add_modifier(Modifier::DIM),
                );
            }
        }
    }
}

/// Draw a subtle 1px horizontal divider inside `area` at row `y`.
pub fn draw_divider(buf: &mut Buffer, area: Rect, y: u16, palette: &ThemePalette) {
    if area.width <= 2 || y < area.y || y >= area.bottom() {
        return;
    }
    let rule = "─".repeat((area.width - 2) as usize);
    buf.set_string(area.x + 1, y, rule, palette.divider_style());
}

/// Draw a proportional vertical scrollbar along the rightmost column of `area`.
pub fn draw_scrollbar(
    buf: &mut Buffer,
    area: Rect,
    total: usize,
    visible: usize,
    offset: usize,
    palette: &ThemePalette,
) {
    if total <= visible || area.height < 2 || area.width == 0 {
        return;
    }
    let track_h = area.height as usize;
    let thumb_h = ((visible * track_h) / total).clamp(1, track_h);
    let max_off = total.saturating_sub(visible);
    let max_pos = track_h.saturating_sub(thumb_h);
    let thumb_pos = if max_off == 0 || max_pos == 0 {
        0
    } else {
        ((offset.min(max_off) * max_pos) + (max_off / 2)) / max_off
    };
    let x = area.right() - 1;
    for row in 0..track_h {
        let y = area.y + row as u16;
        if let Some(cell) = buf.cell_mut((x, y)) {
            if row >= thumb_pos && row < thumb_pos + thumb_h {
                cell.set_symbol("┃")
                    .set_style(Style::default().fg(palette.primary));
            } else {
                cell.set_symbol("│")
                    .set_style(Style::default().fg(palette.border_subtle()));
            }
        }
    }
}
