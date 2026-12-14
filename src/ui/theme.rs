use std::env;
use std::fs;
use std::path::PathBuf;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

use crate::daemon::PowerProfile;
use crate::ui::animation::{lerp_rgb, pulse_color};

/// Ronin Cyberpunk base color constants
pub mod colors {
    use ratatui::style::Color;

    /// Void Black - Deep background
    pub const VOID_BLACK: Color = Color::Rgb(13, 13, 21);

    /// Neon Cyan - Active elements, highlights
    pub const NEON_CYAN: Color = Color::Rgb(60, 203, 225);

    /// Sakura Pink - Particles, secondary highlights
    pub const SAKURA_PINK: Color = Color::Rgb(255, 0, 85);

    /// Ronin Red - Critical, errors, warnings
    pub const RONIN_RED: Color = Color::Rgb(225, 60, 60);

    /// Ghost White - Primary text
    pub const GHOST_WHITE: Color = Color::Rgb(230, 230, 240);

    /// Steel Gray - Secondary text, borders
    pub const STEEL_GRAY: Color = Color::Rgb(100, 100, 120);

    /// Shadow Gray - Subtle backgrounds
    pub const SHADOW_GRAY: Color = Color::Rgb(25, 25, 35);

    /// Ember Orange - Performance mode accent
    pub const EMBER_ORANGE: Color = Color::Rgb(225, 130, 40);

    /// Zen Purple - Quiet mode accent
    pub const ZEN_PURPLE: Color = Color::Rgb(138, 43, 226);

    /// Balance Blue - Balanced mode accent
    pub const BALANCE_BLUE: Color = Color::Rgb(0, 150, 255);

    /// Honey Gold - Bee accent
    pub const HONEY_GOLD: Color = Color::Rgb(255, 200, 50);

    /// Cyber Mint - Success / OK accent
    pub const CYBER_MINT: Color = Color::Rgb(70, 230, 160);
}

/// Selectable visual theme presets
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePreset {
    #[default]
    Ronin,
    GoldenHachi,
    SakuraDusk,
    EmeraldMatrix,
    TokyoNight,
    CatppuccinMocha,
    Kanagawa,
    NativeAnsi,
}

impl ThemePreset {
    pub fn next(self) -> Self {
        match self {
            Self::Ronin => Self::GoldenHachi,
            Self::GoldenHachi => Self::SakuraDusk,
            Self::SakuraDusk => Self::EmeraldMatrix,
            Self::EmeraldMatrix => Self::TokyoNight,
            Self::TokyoNight => Self::CatppuccinMocha,
            Self::CatppuccinMocha => Self::Kanagawa,
            Self::Kanagawa => Self::NativeAnsi,
            Self::NativeAnsi => Self::Ronin,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Ronin => Self::NativeAnsi,
            Self::GoldenHachi => Self::Ronin,
            Self::SakuraDusk => Self::GoldenHachi,
            Self::EmeraldMatrix => Self::SakuraDusk,
            Self::TokyoNight => Self::EmeraldMatrix,
            Self::CatppuccinMocha => Self::TokyoNight,
            Self::Kanagawa => Self::CatppuccinMocha,
            Self::NativeAnsi => Self::Kanagawa,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Ronin => "Ronin",
            Self::GoldenHachi => "Golden Hachi",
            Self::SakuraDusk => "Sakura Dusk",
            Self::EmeraldMatrix => "Emerald Matrix",
            Self::TokyoNight => "Tokyo Night",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::Kanagawa => "Kanagawa",
            Self::NativeAnsi => "Native ANSI-16",
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            Self::Ronin => "ronin",
            Self::GoldenHachi => "golden_hachi",
            Self::SakuraDusk => "sakura_dusk",
            Self::EmeraldMatrix => "emerald_matrix",
            Self::TokyoNight => "tokyo_night",
            Self::CatppuccinMocha => "catppuccin_mocha",
            Self::Kanagawa => "kanagawa",
            Self::NativeAnsi => "native",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "ronin" => Some(Self::Ronin),
            "golden_hachi" | "goldenhachi" | "hachi" => Some(Self::GoldenHachi),
            "sakura_dusk" | "sakuradusk" | "sakura" => Some(Self::SakuraDusk),
            "emerald_matrix" | "emeraldmatrix" | "emerald" => Some(Self::EmeraldMatrix),
            "tokyo_night" | "tokyonight" | "tokyo" => Some(Self::TokyoNight),
            "catppuccin_mocha" | "catppuccin" | "mocha" => Some(Self::CatppuccinMocha),
            "kanagawa" => Some(Self::Kanagawa),
            "native" | "native_ansi" | "ansi" | "ansi16" | "terminal" => Some(Self::NativeAnsi),
            _ => None,
        }
    }

    pub fn all() -> [Self; 8] {
        [
            Self::Ronin,
            Self::GoldenHachi,
            Self::SakuraDusk,
            Self::EmeraldMatrix,
            Self::TokyoNight,
            Self::CatppuccinMocha,
            Self::Kanagawa,
            Self::NativeAnsi,
        ]
    }

    pub fn swatch_colors(self) -> [Color; 4] {
        let p = ThemePalette::from_preset(self);
        [p.primary, p.secondary, p.accent, p.success]
    }
}

/// UI layout spacing density
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiDensity {
    #[default]
    Spacious,
    Compact,
}

impl UiDensity {
    pub fn toggle(self) -> Self {
        match self {
            Self::Spacious => Self::Compact,
            Self::Compact => Self::Spacious,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Spacious => "Spacious",
            Self::Compact => "Compact",
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            Self::Spacious => "spacious",
            Self::Compact => "compact",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "spacious" => Some(Self::Spacious),
            "compact" => Some(Self::Compact),
            _ => None,
        }
    }
}

/// Complete semantic theme palette
#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub preset: ThemePreset,
    pub bg: Color,
    pub surface: Color,
    pub surface_elevated: Color,
    pub border: Color,
    pub border_focus: Color,
    pub border_edit: Color,
    pub primary: Color,
    pub secondary: Color,
    pub accent: Color,
    pub text: Color,
    pub text_dim: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub quiet: Color,
    pub balanced: Color,
    pub performance: Color,
    pub transparent: bool,
    pub no_color: bool,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self::from_preset(ThemePreset::Ronin)
    }
}

impl ThemePalette {
    pub fn from_preset(preset: ThemePreset) -> Self {
        match preset {
            ThemePreset::Ronin => Self {
                preset,
                bg: Color::Rgb(13, 13, 21),
                surface: Color::Rgb(22, 22, 34),
                surface_elevated: Color::Rgb(32, 33, 50),
                border: Color::Rgb(96, 102, 130),
                border_focus: colors::NEON_CYAN,
                border_edit: colors::SAKURA_PINK,
                primary: colors::NEON_CYAN,
                secondary: colors::SAKURA_PINK,
                accent: colors::HONEY_GOLD,
                text: colors::GHOST_WHITE,
                text_dim: Color::Rgb(146, 152, 178),
                success: colors::CYBER_MINT,
                warning: colors::EMBER_ORANGE,
                danger: colors::RONIN_RED,
                quiet: colors::ZEN_PURPLE,
                balanced: colors::BALANCE_BLUE,
                performance: colors::EMBER_ORANGE,
                transparent: false,
                no_color: false,
            },
            ThemePreset::GoldenHachi => Self {
                preset,
                bg: Color::Rgb(16, 14, 12),
                surface: Color::Rgb(28, 24, 18),
                surface_elevated: Color::Rgb(42, 36, 26),
                border: Color::Rgb(122, 108, 82),
                border_focus: Color::Rgb(255, 200, 50),
                border_edit: Color::Rgb(255, 120, 40),
                primary: Color::Rgb(255, 200, 50),
                secondary: Color::Rgb(100, 210, 245),
                accent: Color::Rgb(255, 145, 50),
                text: Color::Rgb(245, 240, 230),
                text_dim: Color::Rgb(164, 150, 126),
                success: Color::Rgb(120, 225, 140),
                warning: Color::Rgb(255, 165, 45),
                danger: Color::Rgb(235, 70, 70),
                quiet: Color::Rgb(130, 175, 255),
                balanced: Color::Rgb(255, 200, 60),
                performance: Color::Rgb(255, 95, 45),
                transparent: false,
                no_color: false,
            },
            ThemePreset::SakuraDusk => Self {
                preset,
                bg: Color::Rgb(18, 12, 24),
                surface: Color::Rgb(29, 20, 38),
                surface_elevated: Color::Rgb(44, 30, 56),
                border: Color::Rgb(126, 96, 148),
                border_focus: Color::Rgb(255, 115, 175),
                border_edit: Color::Rgb(130, 230, 255),
                primary: Color::Rgb(255, 115, 175),
                secondary: Color::Rgb(130, 230, 255),
                accent: Color::Rgb(255, 205, 120),
                text: Color::Rgb(245, 234, 248),
                text_dim: Color::Rgb(168, 144, 188),
                success: Color::Rgb(110, 235, 185),
                warning: Color::Rgb(255, 180, 90),
                danger: Color::Rgb(250, 80, 100),
                quiet: Color::Rgb(165, 125, 255),
                balanced: Color::Rgb(120, 205, 255),
                performance: Color::Rgb(255, 95, 140),
                transparent: false,
                no_color: false,
            },
            ThemePreset::EmeraldMatrix => Self {
                preset,
                bg: Color::Rgb(9, 16, 14),
                surface: Color::Rgb(16, 28, 24),
                surface_elevated: Color::Rgb(24, 42, 36),
                border: Color::Rgb(76, 130, 108),
                border_focus: Color::Rgb(55, 240, 165),
                border_edit: Color::Rgb(255, 210, 75),
                primary: Color::Rgb(55, 240, 165),
                secondary: Color::Rgb(65, 200, 245),
                accent: Color::Rgb(255, 210, 75),
                text: Color::Rgb(226, 248, 238),
                text_dim: Color::Rgb(132, 176, 156),
                success: Color::Rgb(75, 250, 155),
                warning: Color::Rgb(245, 190, 65),
                danger: Color::Rgb(245, 75, 85),
                quiet: Color::Rgb(75, 180, 235),
                balanced: Color::Rgb(55, 240, 165),
                performance: Color::Rgb(255, 145, 55),
                transparent: false,
                no_color: false,
            },
            ThemePreset::TokyoNight => Self {
                preset,
                bg: Color::Rgb(18, 20, 32),
                surface: Color::Rgb(27, 30, 46),
                surface_elevated: Color::Rgb(38, 42, 64),
                border: Color::Rgb(88, 96, 138),
                border_focus: Color::Rgb(122, 162, 247),
                border_edit: Color::Rgb(187, 154, 247),
                primary: Color::Rgb(122, 162, 247),
                secondary: Color::Rgb(187, 154, 247),
                accent: Color::Rgb(224, 175, 104),
                text: Color::Rgb(192, 202, 245),
                text_dim: Color::Rgb(140, 152, 198),
                success: Color::Rgb(158, 206, 106),
                warning: Color::Rgb(224, 175, 104),
                danger: Color::Rgb(247, 118, 142),
                quiet: Color::Rgb(187, 154, 247),
                balanced: Color::Rgb(122, 162, 247),
                performance: Color::Rgb(255, 158, 100),
                transparent: false,
                no_color: false,
            },
            ThemePreset::CatppuccinMocha => Self {
                preset,
                bg: Color::Rgb(20, 20, 32),
                surface: Color::Rgb(30, 30, 46),
                surface_elevated: Color::Rgb(46, 48, 68),
                border: Color::Rgb(108, 112, 138),
                border_focus: Color::Rgb(137, 180, 250),
                border_edit: Color::Rgb(245, 194, 231),
                primary: Color::Rgb(137, 180, 250),
                secondary: Color::Rgb(245, 194, 231),
                accent: Color::Rgb(249, 226, 175),
                text: Color::Rgb(205, 214, 244),
                text_dim: Color::Rgb(166, 173, 200),
                success: Color::Rgb(166, 227, 161),
                warning: Color::Rgb(250, 179, 135),
                danger: Color::Rgb(243, 139, 168),
                quiet: Color::Rgb(203, 166, 247),
                balanced: Color::Rgb(116, 199, 236),
                performance: Color::Rgb(250, 179, 135),
                transparent: false,
                no_color: false,
            },
            ThemePreset::Kanagawa => Self {
                preset,
                bg: Color::Rgb(22, 22, 29),
                surface: Color::Rgb(31, 31, 40),
                surface_elevated: Color::Rgb(46, 46, 62),
                border: Color::Rgb(106, 104, 126),
                border_focus: Color::Rgb(126, 156, 216),
                border_edit: Color::Rgb(210, 126, 153),
                primary: Color::Rgb(126, 156, 216),
                secondary: Color::Rgb(210, 126, 153),
                accent: Color::Rgb(230, 195, 132),
                text: Color::Rgb(220, 215, 186),
                text_dim: Color::Rgb(162, 158, 144),
                success: Color::Rgb(152, 187, 108),
                warning: Color::Rgb(255, 160, 102),
                danger: Color::Rgb(228, 104, 118),
                quiet: Color::Rgb(149, 127, 184),
                balanced: Color::Rgb(126, 156, 216),
                performance: Color::Rgb(255, 160, 102),
                transparent: false,
                no_color: false,
            },
            ThemePreset::NativeAnsi => Self {
                preset,
                bg: Color::Reset,
                surface: Color::Reset,
                surface_elevated: Color::Reset,
                border: Color::DarkGray,
                border_focus: Color::Cyan,
                border_edit: Color::Magenta,
                primary: Color::Cyan,
                secondary: Color::Magenta,
                accent: Color::Yellow,
                text: Color::Reset,
                text_dim: Color::DarkGray,
                success: Color::Green,
                warning: Color::Yellow,
                danger: Color::Red,
                quiet: Color::Blue,
                balanced: Color::Cyan,
                performance: Color::Red,
                transparent: true,
                no_color: false,
            },
        }
    }

    pub fn with_transparent(mut self, transparent: bool) -> Self {
        if self.no_color {
            self.transparent = true;
            return self;
        }
        if transparent || self.preset == ThemePreset::NativeAnsi {
            self.transparent = true;
            self.bg = Color::Reset;
            self.surface = Color::Reset;
            self.surface_elevated = Color::Reset;
        } else {
            self.transparent = false;
        }
        self
    }

    pub fn into_monochrome(mut self) -> Self {
        self.no_color = true;
        self.transparent = true;
        self.bg = Color::Reset;
        self.surface = Color::Reset;
        self.surface_elevated = Color::Reset;
        self.border = Color::Reset;
        self.border_focus = Color::Reset;
        self.border_edit = Color::Reset;
        self.primary = Color::Reset;
        self.secondary = Color::Reset;
        self.accent = Color::Reset;
        self.text = Color::Reset;
        self.text_dim = Color::Reset;
        self.success = Color::Reset;
        self.warning = Color::Reset;
        self.danger = Color::Reset;
        self.quiet = Color::Reset;
        self.balanced = Color::Reset;
        self.performance = Color::Reset;
        self
    }

    pub fn text_style(self) -> Style {
        Style::default().fg(self.text)
    }

    pub fn dim_style(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(self.text_dim)
        }
    }

    pub fn title_style(self) -> Style {
        Style::default()
            .fg(self.primary)
            .add_modifier(Modifier::BOLD)
    }

    pub fn highlight_style(self) -> Style {
        Style::default()
            .fg(self.primary)
            .add_modifier(Modifier::BOLD)
    }

    pub fn panel_bg(self, focused: bool, editing: bool) -> Color {
        if self.transparent || self.no_color {
            return Color::Reset;
        }
        if focused || editing {
            self.surface_elevated
        } else {
            self.surface
        }
    }

    pub fn border_subtle(self) -> Color {
        if self.no_color {
            return Color::Reset;
        }
        if !matches!(self.surface, Color::Rgb(..)) {
            return self.border;
        }
        lerp_rgb(self.surface, self.border, 0.58)
    }

    pub fn row_highlight_bg(self) -> Color {
        if self.no_color {
            return Color::Reset;
        }
        if !matches!(self.surface_elevated, Color::Rgb(..)) {
            return Color::DarkGray;
        }
        lerp_rgb(self.surface_elevated, self.primary, 0.17)
    }

    pub fn row_highlight_style(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default().bg(self.row_highlight_bg())
        }
    }

    pub fn divider_style(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(self.border_subtle())
        }
    }

    pub fn keycap_style(self) -> Style {
        if self.no_color {
            return Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD);
        }
        if self.transparent || !matches!(self.surface, Color::Rgb(..)) {
            return Style::default()
                .fg(self.primary)
                .add_modifier(Modifier::REVERSED | Modifier::BOLD);
        }
        Style::default()
            .fg(self.primary)
            .bg(lerp_rgb(self.surface, self.primary, 0.14))
            .add_modifier(Modifier::BOLD)
    }

    pub fn badge_style(self, color: Color) -> Style {
        if self.no_color {
            return Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD);
        }
        if self.transparent || !matches!(self.surface, Color::Rgb(..)) {
            return Style::default()
                .fg(color)
                .add_modifier(Modifier::REVERSED | Modifier::BOLD);
        }
        Style::default()
            .fg(color)
            .bg(lerp_rgb(self.surface, color, 0.16))
            .add_modifier(Modifier::BOLD)
    }

    pub fn inverted_pill_style(self, accent: Color) -> Style {
        if self.no_color {
            return Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD);
        }
        if matches!(self.bg, Color::Rgb(..)) {
            Style::default()
                .fg(self.bg)
                .bg(accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(accent)
                .add_modifier(Modifier::REVERSED | Modifier::BOLD)
        }
    }

    pub fn muted_badge_style(self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(self.text_dim).bg(self.surface)
        }
    }

    pub fn border_style(
        self,
        focused: bool,
        editing: bool,
        phase_secs: f32,
        reduced_motion: bool,
    ) -> Style {
        if self.no_color {
            return if editing || focused {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default().add_modifier(Modifier::DIM)
            };
        }
        if editing {
            let color = if reduced_motion || !matches!(self.border_edit, Color::Rgb(..)) {
                self.border_edit
            } else {
                pulse_color(self.border_edit, Color::Rgb(255, 235, 245), phase_secs, 1.1)
            };
            Style::default().fg(color).add_modifier(Modifier::BOLD)
        } else if focused {
            let color = if reduced_motion || !matches!(self.border_focus, Color::Rgb(..)) {
                self.border_focus
            } else {
                let hi = lerp_rgb(self.border_focus, Color::Rgb(255, 255, 255), 0.12);
                pulse_color(self.border_focus, hi, phase_secs, 0.35)
            };
            Style::default().fg(color).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(self.border_subtle())
        }
    }

    pub fn profile_color(self, profile: PowerProfile) -> Color {
        match profile {
            PowerProfile::Quiet => self.quiet,
            PowerProfile::Balanced => self.balanced,
            PowerProfile::Performance => self.performance,
        }
    }

    /// Smooth temperature color ramp from cool (<=40°C) -> warm (65°C) -> hot (80°C) -> critical (>=92°C)
    pub fn temp_color(self, celsius: f32) -> Color {
        if celsius <= 45.0 {
            self.primary
        } else if celsius <= 68.0 {
            let t = (celsius - 45.0) / 23.0;
            lerp_rgb(self.primary, self.accent, t)
        } else if celsius <= 82.0 {
            let t = (celsius - 68.0) / 14.0;
            lerp_rgb(self.accent, self.warning, t)
        } else {
            let t = ((celsius - 82.0) / 12.0).clamp(0.0, 1.0);
            lerp_rgb(self.warning, self.danger, t)
        }
    }

    pub fn signal_color(self, signal: u8) -> Color {
        if signal >= 70 {
            self.success
        } else if signal >= 45 {
            self.primary
        } else if signal >= 25 {
            self.warning
        } else {
            self.danger
        }
    }
}

/// Dim the underlying terminal buffer behind floating modals for crisp visual hierarchy.
pub fn dim_backdrop(buf: &mut Buffer, area: Rect, palette: &ThemePalette) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    if palette.transparent || palette.no_color || !matches!(palette.bg, Color::Rgb(..)) {
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.set_style(Style::default().add_modifier(Modifier::DIM));
                }
            }
        }
        return;
    }
    let dim_factor = 0.58;
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                let fg = match cell.fg {
                    Color::Reset => lerp_rgb(palette.text_dim, palette.bg, dim_factor),
                    c => lerp_rgb(c, palette.bg, dim_factor),
                };
                let bg = match cell.bg {
                    Color::Reset => palette.bg,
                    c => lerp_rgb(c, palette.bg, dim_factor),
                };
                cell.set_fg(fg).set_bg(bg);
            }
        }
    }
}

/// User-defined theme loaded from `$XDG_CONFIG_HOME/hachi/themes/*.toml`.
#[derive(Debug, Clone)]
pub struct CustomTheme {
    pub key: String,
    pub name: String,
    pub palette: ThemePalette,
}

pub fn themes_dir() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("hachi").join("themes"));
        }
    }
    env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| {
            PathBuf::from(h)
                .join(".config")
                .join("hachi")
                .join("themes")
        })
}

pub fn load_custom_themes() -> Vec<CustomTheme> {
    let Some(dir) = themes_dir() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("toml"))
                    .unwrap_or(false)
        })
        .collect();
    paths.sort();

    let mut themes = Vec::new();
    for path in paths {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let key = stem.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(theme) = parse_theme_toml(&key, &content) {
                themes.push(theme);
            }
        }
    }
    themes
}

/// Parse a user TOML theme file without requiring external parser crates.
pub fn parse_theme_toml(key: &str, content: &str) -> Result<CustomTheme, String> {
    let clean_key = key.trim().to_ascii_lowercase();
    if clean_key.is_empty() {
        return Err("Theme key cannot be empty".into());
    }

    let mut name = clean_key.clone();
    let mut palette = ThemePalette::from_preset(ThemePreset::Ronin);
    let mut seen_field = false;

    for raw_line in content.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() || (line.starts_with('[') && line.ends_with(']')) {
            continue;
        }
        let Some((raw_k, raw_v)) = line.split_once('=') else {
            continue;
        };
        let k = raw_k.trim().to_ascii_lowercase();
        let v = raw_v.trim().trim_matches('"').trim_matches('\'').trim();

        match k.as_str() {
            "name" if !v.is_empty() => name = v.to_string(),
            "base" | "preset" => {
                if let Some(p) = ThemePreset::from_key(v) {
                    palette = ThemePalette::from_preset(p);
                    seen_field = true;
                }
            }
            "transparent" => {
                if let Some(b) = parse_toml_bool(v) {
                    palette = palette.with_transparent(b);
                    seen_field = true;
                }
            }
            _ => {
                if let Some(col) = parse_toml_color(v) {
                    seen_field = true;
                    match k.as_str() {
                        "bg" | "background" => palette.bg = col,
                        "surface" => palette.surface = col,
                        "surface_elevated" | "elevated" => palette.surface_elevated = col,
                        "border" => palette.border = col,
                        "border_focus" => palette.border_focus = col,
                        "border_edit" => palette.border_edit = col,
                        "primary" => {
                            palette.primary = col;
                            if !content.contains("border_focus") {
                                palette.border_focus = col;
                            }
                        }
                        "secondary" => {
                            palette.secondary = col;
                            if !content.contains("border_edit") {
                                palette.border_edit = col;
                            }
                        }
                        "accent" => palette.accent = col,
                        "text" | "fg" | "foreground" => palette.text = col,
                        "text_dim" | "muted" | "dim" => palette.text_dim = col,
                        "success" => palette.success = col,
                        "warning" => palette.warning = col,
                        "danger" | "error" => palette.danger = col,
                        "quiet" => palette.quiet = col,
                        "balanced" => palette.balanced = col,
                        "performance" => palette.performance = col,
                        _ => {}
                    }
                }
            }
        }
    }

    if !seen_field && name == clean_key {
        return Err("No valid theme fields found".into());
    }
    if palette.bg == Color::Reset {
        palette.transparent = true;
    }

    Ok(CustomTheme {
        key: clean_key,
        name,
        palette,
    })
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn parse_toml_bool(val: &str) -> Option<bool> {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Some(true),
        "false" | "0" | "no" => Some(false),
        _ => None,
    }
}

fn parse_toml_color(val: &str) -> Option<Color> {
    let s = val.trim();
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 6 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            return Some(Color::Rgb(r, g, b));
        } else if hex.len() == 3 {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
            return Some(Color::Rgb(r * 17, g * 17, b * 17));
        }
        return None;
    }
    match s.to_ascii_lowercase().as_str() {
        "reset" | "default" | "none" => Some(Color::Reset),
        "black" => Some(Color::Black),
        "red" => Some(Color::Red),
        "green" => Some(Color::Green),
        "yellow" => Some(Color::Yellow),
        "blue" => Some(Color::Blue),
        "magenta" => Some(Color::Magenta),
        "cyan" => Some(Color::Cyan),
        "gray" | "grey" => Some(Color::Gray),
        "darkgray" | "darkgrey" | "dark_gray" => Some(Color::DarkGray),
        "lightred" | "light_red" => Some(Color::LightRed),
        "lightgreen" | "light_green" => Some(Color::LightGreen),
        "lightyellow" | "light_yellow" => Some(Color::LightYellow),
        "lightblue" | "light_blue" => Some(Color::LightBlue),
        "lightmagenta" | "light_magenta" => Some(Color::LightMagenta),
        "lightcyan" | "light_cyan" => Some(Color::LightCyan),
        "white" => Some(Color::White),
        _ => None,
    }
}

/// Pre-defined styles for UI consistency (kept for backwards compatibility)
pub mod styles {
    use super::colors::*;
    use ratatui::style::{Modifier, Style};

    pub fn text() -> Style {
        Style::default().fg(GHOST_WHITE)
    }

    pub fn text_dim() -> Style {
        Style::default().fg(STEEL_GRAY)
    }

    pub fn text_highlight() -> Style {
        Style::default().fg(NEON_CYAN).add_modifier(Modifier::BOLD)
    }

    pub fn text_error() -> Style {
        Style::default().fg(RONIN_RED).add_modifier(Modifier::BOLD)
    }

    pub fn text_warning() -> Style {
        Style::default().fg(EMBER_ORANGE)
    }

    pub fn border() -> Style {
        Style::default().fg(STEEL_GRAY)
    }

    pub fn border_focused() -> Style {
        Style::default().fg(NEON_CYAN).add_modifier(Modifier::BOLD)
    }

    pub fn border_active() -> Style {
        Style::default()
            .fg(SAKURA_PINK)
            .add_modifier(Modifier::BOLD)
    }

    pub fn background() -> Style {
        Style::default().bg(VOID_BLACK)
    }

    pub fn selected() -> Style {
        Style::default()
            .fg(VOID_BLACK)
            .bg(NEON_CYAN)
            .add_modifier(Modifier::BOLD)
    }

    pub fn gauge_filled() -> Style {
        Style::default().fg(SAKURA_PINK).bg(SHADOW_GRAY)
    }

    pub fn title() -> Style {
        Style::default().fg(NEON_CYAN).add_modifier(Modifier::BOLD)
    }

    pub fn subtitle() -> Style {
        Style::default()
            .fg(SAKURA_PINK)
            .add_modifier(Modifier::ITALIC)
    }

    pub fn graph_line() -> Style {
        Style::default().fg(NEON_CYAN).add_modifier(Modifier::BOLD)
    }

    pub fn graph_point() -> Style {
        Style::default().fg(NEON_CYAN).add_modifier(Modifier::BOLD)
    }

    pub fn graph_point_selected() -> Style {
        Style::default()
            .fg(SAKURA_PINK)
            .add_modifier(Modifier::BOLD)
    }

    pub fn graph_point_editing() -> Style {
        Style::default()
            .fg(RONIN_RED)
            .add_modifier(Modifier::BOLD | Modifier::SLOW_BLINK)
    }

    pub fn graph_grid() -> Style {
        Style::default().fg(SHADOW_GRAY)
    }
}

/// Style helpers for power profiles
pub mod profile_styles {
    use super::colors::*;
    use ratatui::style::{Modifier, Style};

    pub fn quiet() -> Style {
        Style::default().fg(ZEN_PURPLE).add_modifier(Modifier::BOLD)
    }

    pub fn balanced() -> Style {
        Style::default()
            .fg(BALANCE_BLUE)
            .add_modifier(Modifier::BOLD)
    }

    pub fn performance() -> Style {
        Style::default()
            .fg(EMBER_ORANGE)
            .add_modifier(Modifier::BOLD)
    }
}

/// ASCII art for the Bee logo (蜂 = hachi = bee)
pub const BEE_LOGO: &str = r#"      ╱◠◠◠◠╲
     ╱ ●  ● ╲
    ▕ ══════ ▏
    ▕ ▀▀▀▀▀▀ ▏
    ▕ ══════ ▏
     ╲ ▔▔▔▔ ╱
    ◢╱      ╲◣
   ◢╱        ╲◣"#;

/// Compact Bee for smaller displays
pub const BEE_COMPACT: &str = r#"
  ┏━━━━━━━━━┓
  ┃ ◉  蜂  ◉ ┃
  ┃  ═════  ┃
  ┗━━━━━━━━━┛
"#;

/// Hachi title banner
pub const HACHI_BANNER: &str = r#"
██╗  ██╗ █████╗  ██████╗██╗  ██╗██╗
██║  ██║██╔══██╗██╔════╝██║  ██║██║
███████║███████║██║     ███████║██║
██╔══██║██╔══██║██║     ██╔══██║██║
██║  ██║██║  ██║╚██████╗██║  ██║██║
╚═╝  ╚═╝╚═╝  ╚═╝ ╚═════╝╚═╝  ╚═╝╚═╝
"#;

/// Katana blade shape for battery indicator
pub const KATANA_BLADE: &str = "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━▶";
pub const KATANA_EMPTY: &str = "──────────────────────────────▷";

/// Get the appropriate style for a charge level
pub fn charge_level_style(level: u8) -> Style {
    match level {
        0..=20 => Style::default()
            .fg(colors::RONIN_RED)
            .add_modifier(Modifier::BOLD | Modifier::SLOW_BLINK),
        21..=40 => Style::default().fg(colors::EMBER_ORANGE),
        41..=60 => Style::default().fg(colors::BALANCE_BLUE),
        61..=80 => Style::default().fg(colors::NEON_CYAN),
        _ => Style::default().fg(colors::SAKURA_PINK),
    }
}

/// Get profile-specific color
pub fn profile_color(profile: &PowerProfile) -> Color {
    match profile {
        PowerProfile::Quiet => colors::ZEN_PURPLE,
        PowerProfile::Balanced => colors::BALANCE_BLUE,
        PowerProfile::Performance => colors::EMBER_ORANGE,
    }
}
