use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::fonts::FontTarget;
use crate::ui::effects::AmbientMode;
use crate::ui::header_art::HeaderLogoStyle;
use crate::ui::icons::GlyphMode;
use crate::ui::theme::{ThemePreset, UiDensity};

/// Persistent user appearance preferences saved under `$XDG_CONFIG_HOME/hachi/config.conf`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HachiConfig {
    pub theme: ThemePreset,
    pub custom_theme: Option<String>,
    pub transparent: bool,
    pub ambient: AmbientMode,
    pub glyph_mode: GlyphMode,
    pub header_style: HeaderLogoStyle,
    pub density: UiDensity,
    pub reduced_motion: bool,
    pub font_target: FontTarget,
}

pub fn config_path() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("hachi").join("config.conf"));
        }
    }
    env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| {
            PathBuf::from(h)
                .join(".config")
                .join("hachi")
                .join("config.conf")
        })
}

pub fn load_config() -> HachiConfig {
    let Some(path) = config_path() else {
        return HachiConfig::default();
    };
    match fs::read_to_string(&path) {
        Ok(content) => parse_config(&content),
        Err(_) => HachiConfig::default(),
    }
}

pub fn save_config(cfg: &HachiConfig) {
    let Some(path) = config_path() else {
        return;
    };
    let serialized = serialize_config(cfg);
    let target: PathBuf = if path.exists() {
        fs::canonicalize(&path).unwrap_or_else(|_| path.clone())
    } else {
        path
    };
    if let Some(parent) = target.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = write_preserving_target(&target, &serialized);
}

fn write_preserving_target(target: &Path, content: &str) -> std::io::Result<()> {
    let tmp = target.with_extension("conf.tmp");
    if fs::write(&tmp, content).is_ok() && fs::rename(&tmp, target).is_ok() {
        return Ok(());
    }
    let _ = fs::remove_file(&tmp);
    fs::write(target, content)
}

pub fn parse_config(content: &str) -> HachiConfig {
    let mut cfg = HachiConfig::default();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        let val = raw_val.trim().trim_matches('"').trim_matches('\'').trim();

        match key.as_str() {
            "theme" => {
                if let Some(custom_key) = val
                    .strip_prefix("custom:")
                    .or_else(|| val.strip_prefix("CUSTOM:"))
                {
                    let trimmed = custom_key.trim().to_ascii_lowercase();
                    if !trimmed.is_empty() {
                        cfg.custom_theme = Some(trimmed);
                    }
                } else if let Some(theme) = ThemePreset::from_key(val) {
                    cfg.theme = theme;
                    cfg.custom_theme = None;
                }
            }
            "transparent" => {
                if let Some(flag) = parse_bool(val) {
                    cfg.transparent = flag;
                }
            }
            "ambient" => {
                if let Some(amb) = parse_ambient_key(val) {
                    cfg.ambient = amb;
                }
            }
            "glyph_mode" => {
                if let Some(mode) = GlyphMode::from_key(val) {
                    cfg.glyph_mode = mode;
                }
            }
            "header_style" => {
                if let Some(style) = HeaderLogoStyle::from_key(val) {
                    cfg.header_style = style;
                }
            }
            "density" => {
                if let Some(density) = UiDensity::from_key(val) {
                    cfg.density = density;
                }
            }
            "reduced_motion" => {
                if let Some(flag) = parse_bool(val) {
                    cfg.reduced_motion = flag;
                }
            }
            "font_target" => {
                if let Some(target) = FontTarget::from_key(val) {
                    cfg.font_target = target;
                }
            }
            _ => {}
        }
    }

    cfg
}

pub fn serialize_config(cfg: &HachiConfig) -> String {
    let theme_val = if let Some(ref custom) = cfg.custom_theme {
        format!("custom:{}", custom)
    } else {
        cfg.theme.as_key().to_string()
    };
    format!(
        "# HACHI configuration\ntheme = {}\ntransparent = {}\nambient = {}\nglyph_mode = {}\nheader_style = {}\ndensity = {}\nreduced_motion = {}\nfont_target = {}\n",
        theme_val,
        cfg.transparent,
        ambient_key(cfg.ambient),
        cfg.glyph_mode.as_key(),
        cfg.header_style.as_key(),
        cfg.density.as_key(),
        cfg.reduced_motion,
        cfg.font_target.as_key(),
    )
}

fn ambient_key(mode: AmbientMode) -> &'static str {
    match mode {
        AmbientMode::Sakura => "sakura",
        AmbientMode::CyberRain => "cyber_rain",
        AmbientMode::Embers => "embers",
        AmbientMode::Off => "off",
    }
}

fn parse_ambient_key(val: &str) -> Option<AmbientMode> {
    match val.trim().to_ascii_lowercase().as_str() {
        "sakura" => Some(AmbientMode::Sakura),
        "cyber_rain" | "cyberrain" | "rain" => Some(AmbientMode::CyberRain),
        "embers" => Some(AmbientMode::Embers),
        "off" | "none" => Some(AmbientMode::Off),
        _ => None,
    }
}

fn parse_bool(val: &str) -> Option<bool> {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}
