use std::f32::consts::TAU;
use std::time::Duration;

use ratatui::{
    buffer::Buffer,
    layout::{Margin, Rect},
    style::{Color, Modifier, Style},
};
use tachyonfx::{
    fx, CellFilter, Duration as FxDuration, Effect, EffectTimer, Interpolation, Shader,
};

use crate::ui::animation::lerp_rgb;
use crate::ui::theme::{colors, ThemePalette};

/// Available background ambient particle effects
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AmbientMode {
    #[default]
    Sakura,
    CyberRain,
    Embers,
    Off,
}

impl AmbientMode {
    pub fn next(self) -> Self {
        match self {
            Self::Sakura => Self::CyberRain,
            Self::CyberRain => Self::Embers,
            Self::Embers => Self::Off,
            Self::Off => Self::Sakura,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Sakura => "Sakura",
            Self::CyberRain => "CyberRain",
            Self::Embers => "Embers",
            Self::Off => "Off",
        }
    }

    pub fn all() -> [Self; 4] {
        [Self::Sakura, Self::CyberRain, Self::Embers, Self::Off]
    }
}

/// Effect manager tracking and executing active TachyonFX shaders
pub struct EffectManager {
    effects: Vec<(String, Effect, Rect)>,
}

impl EffectManager {
    pub fn new() -> Self {
        Self {
            effects: Vec::new(),
        }
    }

    /// Add or replace a named effect for a target area
    pub fn add(&mut self, name: impl Into<String>, effect: Effect, area: Rect) {
        let name = name.into();
        self.effects.retain(|(n, _, _)| n != &name);
        if area.width > 0 && area.height > 0 {
            self.effects.push((name, effect, area));
        }
    }

    /// Remove an effect by name
    pub fn remove(&mut self, name: &str) {
        self.effects.retain(|(n, _, _)| n != name);
    }

    /// Clear all active effects
    pub fn clear(&mut self) {
        self.effects.clear();
    }

    /// Process active effects safely within `area` bounds
    pub fn process(
        &mut self,
        duration: Duration,
        buf: &mut Buffer,
        area: Rect,
        reduced_motion: bool,
    ) {
        if reduced_motion {
            self.effects.clear();
            return;
        }
        if area.width == 0 || area.height == 0 {
            return;
        }

        let ms = (duration.as_millis() as u32).clamp(1, 50);
        let fx_duration = FxDuration::from_millis(ms);

        self.effects.retain_mut(|(_, effect, effect_area)| {
            let clipped = area.intersection(*effect_area);
            if clipped.width > 0 && clipped.height > 0 {
                effect.process(fx_duration, buf, clipped);
                !effect.done()
            } else {
                false
            }
        });
    }

    pub fn has_active_effects(&self) -> bool {
        !self.effects.is_empty()
    }

    /// Staggered startup sweep + coalesce cascade
    pub fn trigger_boot_cascade(&mut self, header_area: Rect, content_area: Rect, bg: Color) {
        let header_fx = if matches!(bg, Color::Rgb(..)) {
            fx::sweep_in(
                fx::Direction::LeftToRight,
                10,
                3,
                bg,
                EffectTimer::from_ms(220, Interpolation::ExpoOut),
            )
        } else {
            fx::coalesce(EffectTimer::from_ms(180, Interpolation::ExpoOut))
        };
        self.add("boot_header", header_fx, header_area);

        let content_fx = fx::delay(
            40,
            fx::coalesce(EffectTimer::from_ms(200, Interpolation::CubicOut)),
        );
        self.add("boot_content", content_fx, content_area);
    }

    /// Snappy, non-obscuring foreground settle when switching tabs
    pub fn trigger_tab_transition(&mut self, area: Rect, going_right: bool, bg: Color) {
        let _ = going_right;
        let transition = if matches!(bg, Color::Rgb(..)) {
            let tint = lerp_rgb(bg, Color::Rgb(210, 224, 240), 0.55);
            fx::fade_from_fg(tint, EffectTimer::from_ms(75, Interpolation::ExpoOut))
        } else {
            fx::coalesce(EffectTimer::from_ms(80, Interpolation::ExpoOut))
        };
        self.add("tab_transition", transition, area);
    }

    /// Power surge animation when switching power profiles
    pub fn trigger_profile_surge(&mut self, area: Rect, profile_color: Color) {
        let surge = fx::parallel(&[
            fx::sequence(&[
                fx::fade_to_fg(
                    profile_color,
                    EffectTimer::from_ms(140, Interpolation::QuadOut),
                ),
                fx::fade_from_fg(
                    profile_color,
                    EffectTimer::from_ms(320, Interpolation::ExpoOut),
                ),
            ]),
            fx::sweep_in(
                fx::Direction::LeftToRight,
                6,
                1,
                profile_color,
                EffectTimer::from_ms(280, Interpolation::CubicOut),
            ),
        ]);
        self.add("profile_surge", surge, area);
    }

    /// Subtle border glint when changing panel focus
    pub fn trigger_focus_glint(&mut self, area: Rect, accent: Color) {
        let glint = fx::fade_from_fg(accent, EffectTimer::from_ms(110, Interpolation::QuadOut))
            .with_cell_selection(CellFilter::Outer(Margin::new(1, 1)));
        self.add("focus_glint", glint, area);
    }

    /// Smooth coalesce reveal for modal popups
    pub fn trigger_modal_open(&mut self, area: Rect) {
        let fx = fx::coalesce(EffectTimer::from_ms(110, Interpolation::QuadOut));
        self.add("modal_open", fx, area);
    }

    /// Crisp feedback pulse for actions like one-shot charge or presets
    pub fn trigger_action_pulse(&mut self, area: Rect, accent: Color) {
        let fx = fx::fade_from_fg(accent, EffectTimer::from_ms(150, Interpolation::CubicOut));
        self.add("action_pulse", fx, area);
    }

    /// Backwards-compatible helper
    pub fn trigger_profile_glitch(&mut self, area: Rect, profile_color: Color) {
        self.trigger_profile_surge(area, profile_color);
    }
}

impl Default for EffectManager {
    fn default() -> Self {
        Self::new()
    }
}

// =============================================================================
// Multi-Mode Ambient Particle Shader (Sakura / CyberRain / Embers / Off)
// =============================================================================

const SAKURA_NEAR: [char; 4] = ['❀', '❁', '✿', '✾'];
const SAKURA_FAR: [char; 3] = ['·', '⋅', '✿'];
const RAIN_GLYPHS: [char; 20] = [
    'ｱ', 'ｲ', 'ｳ', 'ｴ', 'ｵ', 'ｶ', 'ｷ', 'ｸ', 'ｹ', 'ｺ', 'ｻ', 'ｼ', 'ｽ', 'ｾ', 'ｿ', 'ﾀ', 'ﾁ', 'ﾂ', '0',
    '1',
];
const EMBER_GLYPHS: [char; 4] = ['·', '•', '✧', '✦'];

struct Particle {
    x: f32,
    y: f32,
    speed: f32,
    drift: f32,
    phase: f32,
    freq: f32,
    layer: u8,
    char_idx: usize,
    alpha: f32,
}

struct RainStream {
    x: u16,
    y: f32,
    speed: f32,
    trail_len: u16,
    seed: usize,
}

/// Multi-mode ambient background animation engine
pub struct AmbientEngine {
    mode: AmbientMode,
    particles: Vec<Particle>,
    rain_streams: Vec<RainStream>,
    width: u16,
    height: u16,
    time_secs: f32,
    gust_impulse: f32,
    thermal_heat: f32,
}

pub type SakuraShader = AmbientEngine;

impl AmbientEngine {
    pub fn new(width: u16, height: u16, density: usize) -> Self {
        use rand::Rng;
        let mut rng = rand::thread_rng();

        let w = width.max(1);
        let h = height.max(1);
        let count = density.clamp(12, 120);

        let particles = (0..count)
            .map(|i| {
                let layer = (i % 3) as u8;
                let speed = match layer {
                    0 => rng.gen_range(1.2..2.2),
                    1 => rng.gen_range(2.2..3.6),
                    _ => rng.gen_range(3.5..5.2),
                };
                Particle {
                    x: rng.gen_range(0.0..w as f32),
                    y: rng.gen_range(0.0..h as f32),
                    speed,
                    drift: rng.gen_range(-0.6..0.9),
                    phase: rng.gen_range(0.0..TAU),
                    freq: rng.gen_range(1.2..2.8),
                    layer,
                    char_idx: rng.gen_range(0..SAKURA_NEAR.len()),
                    alpha: rng.gen_range(0.45..1.0),
                }
            })
            .collect();

        let stream_count = (w as usize / 4).clamp(6, 40);
        let rain_streams = (0..stream_count)
            .map(|_| RainStream {
                x: rng.gen_range(0..w),
                y: rng.gen_range(-(h as f32)..h as f32),
                speed: rng.gen_range(8.0..18.0),
                trail_len: rng.gen_range(4..8),
                seed: rng.gen_range(0..RAIN_GLYPHS.len()),
            })
            .collect();

        Self {
            mode: AmbientMode::Sakura,
            particles,
            rain_streams,
            width: w,
            height: h,
            time_secs: 0.0,
            gust_impulse: 0.0,
            thermal_heat: 0.25,
        }
    }

    pub fn mode(&self) -> AmbientMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: AmbientMode) {
        self.mode = mode;
    }

    pub fn trigger_gust(&mut self, impulse: f32) {
        self.gust_impulse = (self.gust_impulse + impulse).clamp(0.0, 4.0);
    }

    pub fn set_thermal_heat(&mut self, heat: f32) {
        self.thermal_heat = heat.clamp(0.0, 1.0);
    }

    pub fn update(&mut self, delta: Duration) {
        if self.mode == AmbientMode::Off {
            return;
        }
        use rand::Rng;
        let mut rng = rand::thread_rng();
        let dt = delta.as_secs_f32().clamp(0.0, 0.05);
        self.time_secs += dt;
        self.gust_impulse = (self.gust_impulse - dt * 1.6).max(0.0);

        let w = self.width.max(1) as f32;
        let h = self.height.max(1) as f32;
        let global_wind = (self.time_secs * 0.65).sin() * 1.4 + self.gust_impulse * 4.5;

        match self.mode {
            AmbientMode::Sakura => {
                for p in &mut self.particles {
                    let layer_scale = match p.layer {
                        0 => 0.65,
                        1 => 1.0,
                        _ => 1.35,
                    };
                    let sway = (self.time_secs * p.freq + p.phase).sin() * 1.8;
                    p.y += p.speed * layer_scale * dt;
                    p.x += (p.drift + global_wind + sway) * layer_scale * dt;

                    if p.y >= h {
                        p.y = -0.5;
                        p.x = rng.gen_range(0.0..w);
                        p.alpha = rng.gen_range(0.45..1.0);
                    }
                    p.x = p.x.rem_euclid(w);
                }
            }
            AmbientMode::Embers => {
                let speed_boost = 1.0 + self.thermal_heat * 1.3 + self.gust_impulse * 0.6;
                for p in &mut self.particles {
                    let turbulence = (self.time_secs * p.freq * 1.4 + p.phase).cos() * 2.2;
                    p.y -= p.speed * speed_boost * dt;
                    p.x += (turbulence + global_wind * 0.3) * dt;

                    if p.y < 0.0 {
                        p.y = h - 0.5;
                        p.x = rng.gen_range(0.0..w);
                        p.alpha = rng.gen_range(0.45..1.0);
                    }
                    p.x = p.x.rem_euclid(w);
                }
            }
            AmbientMode::CyberRain => {
                for s in &mut self.rain_streams {
                    s.y += s.speed * (1.0 + self.gust_impulse * 0.35) * dt;
                    if s.y - s.trail_len as f32 > h {
                        s.y = rng.gen_range(-8.0..0.0);
                        s.x = rng.gen_range(0..self.width.max(1));
                        s.speed = rng.gen_range(8.0..18.0);
                    }
                }
            }
            AmbientMode::Off => {}
        }
    }

    pub fn render_with_palette(&self, buf: &mut Buffer, area: Rect, palette: &ThemePalette) {
        if self.mode == AmbientMode::Off || palette.no_color || area.width == 0 || area.height == 0
        {
            return;
        }

        let is_rgb = matches!(palette.primary, Color::Rgb(..))
            && matches!(palette.secondary, Color::Rgb(..));
        let bg_anchor = if matches!(palette.bg, Color::Rgb(..)) {
            palette.bg
        } else {
            Color::Rgb(22, 24, 34)
        };

        match self.mode {
            AmbientMode::Sakura => {
                for p in &self.particles {
                    let x = area.x + (p.x as u16).min(area.width.saturating_sub(1));
                    let y = area.y + (p.y as u16).min(area.height.saturating_sub(1));
                    if !area.contains((x, y).into()) {
                        continue;
                    }
                    let ch = if p.layer == 0 {
                        SAKURA_FAR
                            [(p.char_idx + (self.time_secs * 0.5) as usize) % SAKURA_FAR.len()]
                    } else {
                        SAKURA_NEAR
                            [(p.char_idx + (self.time_secs * 0.8) as usize) % SAKURA_NEAR.len()]
                    };
                    let (color, dim) = if is_rgb {
                        let dim_color = lerp_rgb(bg_anchor, palette.secondary, 0.35);
                        let bright_color =
                            lerp_rgb(palette.secondary, Color::Rgb(255, 220, 235), 0.3);
                        let depth_t = match p.layer {
                            0 => 0.18 * p.alpha,
                            1 => 0.45 * p.alpha,
                            _ => 0.72 * p.alpha,
                        };
                        (lerp_rgb(dim_color, bright_color, depth_t), false)
                    } else {
                        (palette.secondary, p.layer == 0)
                    };
                    set_empty_bg_cell(buf, x, y, ch, color, dim, palette.bg);
                }
            }
            AmbientMode::Embers => {
                let cool_spark = palette.primary;
                let hot_spark = lerp_rgb(palette.warning, palette.secondary, self.thermal_heat);
                for p in &self.particles {
                    let x = area.x + (p.x as u16).min(area.width.saturating_sub(1));
                    let y = area.y + (p.y as u16).min(area.height.saturating_sub(1));
                    if !area.contains((x, y).into()) {
                        continue;
                    }
                    let idx = (p.layer as usize + p.char_idx) % EMBER_GLYPHS.len();
                    let ch = EMBER_GLYPHS[idx];
                    let (color, dim) = if is_rgb {
                        let base = lerp_rgb(
                            cool_spark,
                            hot_spark,
                            (p.layer as f32 / 2.0) * 0.7 + self.thermal_heat * 0.3,
                        );
                        (lerp_rgb(bg_anchor, base, 0.25 + 0.45 * p.alpha), false)
                    } else {
                        (
                            if p.layer == 2 {
                                palette.warning
                            } else {
                                palette.accent
                            },
                            p.layer == 0,
                        )
                    };
                    set_empty_bg_cell(buf, x, y, ch, color, dim, palette.bg);
                }
            }
            AmbientMode::CyberRain => {
                let tick = (self.time_secs * 10.0) as usize;
                for s in &self.rain_streams {
                    let x = area.x + (s.x % area.width.max(1));
                    let head_y = s.y.floor() as i32;
                    for offset in 0..=s.trail_len as i32 {
                        let py = area.y as i32 + head_y - offset;
                        if py < area.top() as i32 || py >= area.bottom() as i32 {
                            continue;
                        }
                        let ch_idx = (s.seed + tick + offset as usize * 3) % RAIN_GLYPHS.len();
                        let ch = RAIN_GLYPHS[ch_idx];
                        let (color, dim) = if is_rgb {
                            let c = if offset == 0 {
                                lerp_rgb(palette.primary, Color::Rgb(235, 250, 255), 0.45)
                            } else {
                                let fade = 1.0 - (offset as f32 / (s.trail_len as f32 + 1.0));
                                lerp_rgb(bg_anchor, palette.primary, fade * 0.48)
                            };
                            (c, false)
                        } else {
                            (palette.primary, offset > 1)
                        };
                        set_empty_bg_cell(buf, x, py as u16, ch, color, dim, palette.bg);
                    }
                }
            }
            AmbientMode::Off => {}
        }
    }

    pub fn render(&self, buf: &mut Buffer, area: Rect) {
        let default_palette = ThemePalette::default();
        self.render_with_palette(buf, area, &default_palette);
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        self.width = width.max(1);
        self.height = height.max(1);
        for s in &mut self.rain_streams {
            s.x %= self.width;
        }
    }
}

fn set_empty_bg_cell(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    ch: char,
    fg: Color,
    dim: bool,
    expected_bg: Color,
) {
    if let Some(cell) = buf.cell_mut((x, y)) {
        if cell.symbol() == " "
            && (cell.bg == Color::Reset || cell.bg == expected_bg || cell.bg == colors::VOID_BLACK)
        {
            let mut style = Style::default().fg(fg);
            if dim {
                style = style.add_modifier(Modifier::DIM);
            }
            cell.set_char(ch).set_style(style);
        }
    }
}
