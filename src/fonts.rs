//! Nerd Font catalog, Fontconfig discovery, terminal config switching, live reload, and async installer.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::{broadcast, mpsc};

use crate::cli_tools::has_cmd;

/// Static metadata for a curated Nerd Font in the `ryanoasis/nerd-fonts` release catalog.
#[derive(Debug, Clone, Copy)]
pub struct NerdFontSpec {
    pub id: &'static str,
    pub display_name: &'static str,
    pub archive_name: &'static str,
    pub preferred_families: &'static [&'static str],
    pub style_tag: &'static str,
    pub description: &'static str,
    pub has_ligatures: bool,
}

/// 24 verified Nerd Fonts matching `ryanoasis/nerd-fonts` `.tar.xz` release archives.
pub const NERD_FONT_CATALOG: &[NerdFontSpec] = &[
    NerdFontSpec {
        id: "jetbrains_mono",
        display_name: "JetBrainsMono Nerd Font",
        archive_name: "JetBrainsMono",
        preferred_families: &[
            "JetBrainsMono Nerd Font",
            "JetBrainsMono Nerd Font Mono",
            "JetBrainsMono NF",
            "JetBrainsMono NFM",
            "JetBrainsMonoNL Nerd Font",
        ],
        style_tag: "Ligatures",
        description: "Crisp tall x-height developer standard with rich weights",
        has_ligatures: true,
    },
    NerdFontSpec {
        id: "fira_code",
        display_name: "FiraCode Nerd Font",
        archive_name: "FiraCode",
        preferred_families: &[
            "FiraCode Nerd Font",
            "FiraCode Nerd Font Mono",
            "FiraCode NF",
            "FiraCode NFM",
        ],
        style_tag: "Ligatures",
        description: "Classic programming ligatures and geometric clarity",
        has_ligatures: true,
    },
    NerdFontSpec {
        id: "cascadia_code",
        display_name: "CaskaydiaCove Nerd Font",
        archive_name: "CascadiaCode",
        preferred_families: &[
            "CaskaydiaCove Nerd Font",
            "CaskaydiaCove Nerd Font Mono",
            "CaskaydiaCove NF",
            "CaskaydiaCove NFM",
        ],
        style_tag: "Ligatures",
        description: "Microsoft terminal font with smooth cursive italics",
        has_ligatures: true,
    },
    NerdFontSpec {
        id: "meslo",
        display_name: "MesloLGS Nerd Font",
        archive_name: "Meslo",
        preferred_families: &[
            "MesloLGS Nerd Font",
            "MesloLGS NF",
            "MesloLGS Nerd Font Mono",
            "MesloLGM Nerd Font",
            "MesloLGL Nerd Font",
            "MesloLGM NF",
        ],
        style_tag: "Powerline",
        description: "Balanced Menlo derivative tuned for statuslines & icons",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "hack",
        display_name: "Hack Nerd Font",
        archive_name: "Hack",
        preferred_families: &[
            "Hack Nerd Font",
            "Hack Nerd Font Mono",
            "Hack NF",
            "Hack NFM",
        ],
        style_tag: "Classic",
        description: "Utilitarian low-fatigue source & terminal typeface",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "iosevka_term",
        display_name: "IosevkaTerm Nerd Font",
        archive_name: "IosevkaTerm",
        preferred_families: &[
            "IosevkaTerm Nerd Font",
            "IosevkaTerm Nerd Font Mono",
            "IosevkaTerm NF",
            "Iosevka Nerd Font",
        ],
        style_tag: "Condensed",
        description: "Slender high-density proportions for wide tables",
        has_ligatures: true,
    },
    NerdFontSpec {
        id: "geist_mono",
        display_name: "GeistMono Nerd Font",
        archive_name: "GeistMono",
        preferred_families: &[
            "GeistMono Nerd Font",
            "GeistMono Nerd Font Mono",
            "GeistMono NF",
            "GeistMono NFM",
        ],
        style_tag: "Modern",
        description: "Minimalist Swiss neo-grotesque developer monospace",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "monaspace",
        display_name: "MonaspiceNe Nerd Font",
        archive_name: "Monaspace",
        preferred_families: &[
            "MonaspiceNe Nerd Font",
            "MonaspiceAr Nerd Font",
            "MonaspiceKr Nerd Font",
            "MonaspiceRn Nerd Font",
            "MonaspiceXe Nerd Font",
            "MonaspiceNe NF",
        ],
        style_tag: "Texture",
        description: "GitHub Monaspace Neon with expressive code texture",
        has_ligatures: true,
    },
    NerdFontSpec {
        id: "victor_mono",
        display_name: "VictorMono Nerd Font",
        archive_name: "VictorMono",
        preferred_families: &[
            "VictorMono Nerd Font",
            "VictorMono Nerd Font Mono",
            "VictorMono NF",
            "VictorMono NFM",
        ],
        style_tag: "Cursive",
        description: "Slender forms paired with crisp cursive italics",
        has_ligatures: true,
    },
    NerdFontSpec {
        id: "ibm_plex_mono",
        display_name: "BlexMono Nerd Font",
        archive_name: "IBMPlexMono",
        preferred_families: &[
            "BlexMono Nerd Font",
            "BlexMono Nerd Font Mono",
            "BlexMono NF",
            "BlexMono NFM",
        ],
        style_tag: "Industrial",
        description: "Engineered IBM Plex precision geometry",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "commit_mono",
        display_name: "CommitMono Nerd Font",
        archive_name: "CommitMono",
        preferred_families: &[
            "CommitMono Nerd Font",
            "CommitMono Nerd Font Mono",
            "CommitMono NF",
            "CommitMono NFM",
        ],
        style_tag: "Neutral",
        description: "Anonymous, neutral coding face with smart kerning",
        has_ligatures: true,
    },
    NerdFontSpec {
        id: "zed_mono",
        display_name: "ZedMono Nerd Font",
        archive_name: "ZedMono",
        preferred_families: &[
            "ZedMono Nerd Font",
            "ZedMono Nerd Font Mono",
            "ZedMono NF",
            "ZedMono NFM",
        ],
        style_tag: "Editorial",
        description: "Custom Zed editor monospace with open counters",
        has_ligatures: true,
    },
    NerdFontSpec {
        id: "proto_0x",
        display_name: "0xProto Nerd Font",
        archive_name: "0xProto",
        preferred_families: &[
            "0xProto Nerd Font",
            "0xProto Nerd Font Mono",
            "0xProto NF",
            "0xProto NFM",
        ],
        style_tag: "Distinct",
        description: "Hyper-distinct glyph silhouettes for rapid scanning",
        has_ligatures: true,
    },
    NerdFontSpec {
        id: "source_code_pro",
        display_name: "SauceCodePro Nerd Font",
        archive_name: "SourceCodePro",
        preferred_families: &[
            "SauceCodePro Nerd Font",
            "SauceCodePro Nerd Font Mono",
            "SauceCodePro NF",
            "SauceCodePro NFM",
        ],
        style_tag: "Humanist",
        description: "Clean humanist Adobe Source Code Pro family",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "ubuntu_mono",
        display_name: "UbuntuMono Nerd Font",
        archive_name: "UbuntuMono",
        preferred_families: &[
            "UbuntuMono Nerd Font",
            "UbuntuMono Nerd Font Mono",
            "UbuntuMono NF",
            "UbuntuMono NFM",
        ],
        style_tag: "Warm",
        description: "Rounded, high-legibility Ubuntu terminal classic",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "space_mono",
        display_name: "SpaceMono Nerd Font",
        archive_name: "SpaceMono",
        preferred_families: &[
            "SpaceMono Nerd Font",
            "SpaceMono Nerd Font Mono",
            "SpaceMono NF",
            "SpaceMono NFM",
        ],
        style_tag: "Retro-Sci",
        description: "Geometric retro-futuristic Colophon design",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "mononoki",
        display_name: "Mononoki Nerd Font",
        archive_name: "Mononoki",
        preferred_families: &[
            "Mononoki Nerd Font",
            "Mononoki Nerd Font Mono",
            "Mononoki NF",
            "Mononoki NFM",
        ],
        style_tag: "Friendly",
        description: "Crisp readable programming font with open shapes",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "martian_mono",
        display_name: "MartianMono Nerd Font",
        archive_name: "MartianMono",
        preferred_families: &[
            "MartianMono Nerd Font",
            "MartianMono Nerd Font Mono",
            "MartianMono NF",
            "MartianMono NFM",
        ],
        style_tag: "Brutalist",
        description: "Chunky grotesque high-contrast telemetry face",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "intel_one_mono",
        display_name: "IntoneMono Nerd Font",
        archive_name: "IntelOneMono",
        preferred_families: &[
            "IntoneMono Nerd Font",
            "IntoneMono Nerd Font Mono",
            "IntoneMono NF",
            "IntoneMono NFM",
        ],
        style_tag: "Accessible",
        description: "Expressive high-legibility Intel developer mono",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "adwaita_mono",
        display_name: "AdwaitaMono Nerd Font",
        archive_name: "AdwaitaMono",
        preferred_families: &[
            "AdwaitaMono Nerd Font",
            "AdwaitaMono Nerd Font Mono",
            "AdwaitaMono NF",
            "AdwaitaMono NFM",
        ],
        style_tag: "GNOME",
        description: "GNOME workstation monospace patched with Nerd glyphs",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "departure_mono",
        display_name: "DepartureMono Nerd Font",
        archive_name: "DepartureMono",
        preferred_families: &[
            "DepartureMono Nerd Font",
            "DepartureMono Nerd Font Mono",
            "DepartureMono NF",
            "DepartureMono NFM",
        ],
        style_tag: "Cyberpunk",
        description: "Crisp pixel-inspired retro terminal aesthetics",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "roboto_mono",
        display_name: "RobotoMono Nerd Font",
        archive_name: "RobotoMono",
        preferred_families: &[
            "RobotoMono Nerd Font",
            "RobotoMono Nerd Font Mono",
            "RobotoMono NF",
            "RobotoMono NFM",
        ],
        style_tag: "Clean",
        description: "Balanced mechanical geometry for dashboards",
        has_ligatures: false,
    },
    NerdFontSpec {
        id: "lilex",
        display_name: "Lilex Nerd Font",
        archive_name: "Lilex",
        preferred_families: &[
            "Lilex Nerd Font",
            "Lilex Nerd Font Mono",
            "Lilex NF",
            "Lilex NFM",
        ],
        style_tag: "Ligatures",
        description: "Refined geometric programming ligatures",
        has_ligatures: true,
    },
    NerdFontSpec {
        id: "terminus",
        display_name: "Terminess Nerd Font",
        archive_name: "Terminus",
        preferred_families: &[
            "Terminess Nerd Font",
            "Terminess Nerd Font Mono",
            "Terminess NF",
            "Terminess NFM",
        ],
        style_tag: "Bitmap-Like",
        description: "Sharp retro bitmap-style crisp pixel clarity",
        has_ligatures: false,
    },
];

/// Terminal / system configuration target for font updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FontTarget {
    #[default]
    Auto,
    AllDetected,
    Ghostty,
    Kitty,
    Alacritty,
    WezTerm,
    Foot,
    GnomeSystem,
}

impl FontTarget {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::AllDetected => "All Detected",
            Self::Ghostty => "Ghostty",
            Self::Kitty => "Kitty",
            Self::Alacritty => "Alacritty",
            Self::WezTerm => "WezTerm",
            Self::Foot => "Foot",
            Self::GnomeSystem => "GNOME / Ptyxis",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::AllDetected => "All",
            Self::Ghostty => "Ghostty",
            Self::Kitty => "Kitty",
            Self::Alacritty => "Alacritty",
            Self::WezTerm => "WezTerm",
            Self::Foot => "Foot",
            Self::GnomeSystem => "GNOME",
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::AllDetected => "all_detected",
            Self::Ghostty => "ghostty",
            Self::Kitty => "kitty",
            Self::Alacritty => "alacritty",
            Self::WezTerm => "wezterm",
            Self::Foot => "foot",
            Self::GnomeSystem => "gnome_system",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "all_detected" | "all" => Some(Self::AllDetected),
            "ghostty" => Some(Self::Ghostty),
            "kitty" => Some(Self::Kitty),
            "alacritty" => Some(Self::Alacritty),
            "wezterm" => Some(Self::WezTerm),
            "foot" => Some(Self::Foot),
            "gnome_system" | "gnome" | "ptyxis" => Some(Self::GnomeSystem),
            _ => None,
        }
    }

    pub fn cycle_available(self, detected: &DetectedTerminals, forward: bool) -> Self {
        let mut opts = detected.available_targets();
        if opts.is_empty() {
            opts.push(Self::Auto);
        }
        let pos = opts.iter().position(|t| *t == self).unwrap_or(0);
        let next = if forward {
            (pos + 1) % opts.len()
        } else {
            (pos + opts.len() - 1) % opts.len()
        };
        opts[next]
    }
}

/// Detected terminal config paths and runtime environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetectedTerminals {
    pub active_terminal: Option<FontTarget>,
    pub ghostty: Option<PathBuf>,
    pub kitty: Option<PathBuf>,
    pub alacritty: Option<PathBuf>,
    pub wezterm: Option<PathBuf>,
    pub foot: Option<PathBuf>,
    pub gnome_gsettings: bool,
}

impl DetectedTerminals {
    pub fn detect() -> Self {
        let config_root = xdg_config_home();
        let ghostty_path = config_root.as_ref().map(|d| d.join("ghostty/config"));
        let kitty_path = config_root.as_ref().map(|d| d.join("kitty/kitty.conf"));
        let alacritty_path = config_root
            .as_ref()
            .map(|d| d.join("alacritty/alacritty.toml"));
        let wezterm_path = config_root.as_ref().map(|d| d.join("wezterm/wezterm.lua"));
        let foot_path = config_root.as_ref().map(|d| d.join("foot/foot.ini"));

        let ghostty = ghostty_path.filter(|p| p.exists() || has_cmd("ghostty"));
        let kitty = kitty_path.filter(|p| p.exists() || has_cmd("kitty"));
        let alacritty = alacritty_path.filter(|p| p.exists() || has_cmd("alacritty"));
        let wezterm = wezterm_path.filter(|p| p.exists() || has_cmd("wezterm"));
        let foot = foot_path.filter(|p| p.exists() || has_cmd("foot"));
        let gnome_gsettings = has_cmd("gsettings");

        let active_terminal = detect_active_terminal_from_env();

        Self {
            active_terminal,
            ghostty,
            kitty,
            alacritty,
            wezterm,
            foot,
            gnome_gsettings,
        }
    }

    pub fn available_targets(&self) -> Vec<FontTarget> {
        let mut out = vec![FontTarget::Auto];
        let mut concrete = Vec::new();
        if self.ghostty.is_some() {
            concrete.push(FontTarget::Ghostty);
        }
        if self.kitty.is_some() {
            concrete.push(FontTarget::Kitty);
        }
        if self.alacritty.is_some() {
            concrete.push(FontTarget::Alacritty);
        }
        if self.wezterm.is_some() {
            concrete.push(FontTarget::WezTerm);
        }
        if self.foot.is_some() {
            concrete.push(FontTarget::Foot);
        }
        if self.gnome_gsettings {
            concrete.push(FontTarget::GnomeSystem);
        }
        if concrete.len() > 1 {
            out.push(FontTarget::AllDetected);
        }
        out.extend(concrete);
        out
    }

    pub fn resolve_auto_target(&self) -> FontTarget {
        if let Some(active) = self.active_terminal {
            if self.has_target(active) {
                return active;
            }
        }
        if self.ghostty.as_ref().is_some_and(|p| p.exists()) {
            return FontTarget::Ghostty;
        }
        if self.kitty.as_ref().is_some_and(|p| p.exists()) {
            return FontTarget::Kitty;
        }
        if self.alacritty.as_ref().is_some_and(|p| p.exists()) {
            return FontTarget::Alacritty;
        }
        if self.wezterm.as_ref().is_some_and(|p| p.exists()) {
            return FontTarget::WezTerm;
        }
        if self.foot.as_ref().is_some_and(|p| p.exists()) {
            return FontTarget::Foot;
        }
        if self.ghostty.is_some() {
            return FontTarget::Ghostty;
        }
        if self.kitty.is_some() {
            return FontTarget::Kitty;
        }
        if self.gnome_gsettings {
            return FontTarget::GnomeSystem;
        }
        FontTarget::Ghostty
    }

    fn has_target(&self, target: FontTarget) -> bool {
        match target {
            FontTarget::Ghostty => self.ghostty.is_some(),
            FontTarget::Kitty => self.kitty.is_some(),
            FontTarget::Alacritty => self.alacritty.is_some(),
            FontTarget::WezTerm => self.wezterm.is_some(),
            FontTarget::Foot => self.foot.is_some(),
            FontTarget::GnomeSystem => self.gnome_gsettings,
            FontTarget::Auto | FontTarget::AllDetected => true,
        }
    }

    pub fn summary_badges(&self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.ghostty.is_some() {
            names.push("Ghostty");
        }
        if self.kitty.is_some() {
            names.push("Kitty");
        }
        if self.alacritty.is_some() {
            names.push("Alacritty");
        }
        if self.wezterm.is_some() {
            names.push("WezTerm");
        }
        if self.foot.is_some() {
            names.push("Foot");
        }
        if self.gnome_gsettings {
            names.push("GNOME");
        }
        names
    }
}

fn detect_active_terminal_from_env() -> Option<FontTarget> {
    let term = env::var("TERM").unwrap_or_default();
    let term_prog = env::var("TERM_PROGRAM").unwrap_or_default();
    if env::var_os("GHOSTTY_RESOURCES_DIR").is_some()
        || term_prog.eq_ignore_ascii_case("ghostty")
        || term == "xterm-ghostty"
    {
        return Some(FontTarget::Ghostty);
    }
    if env::var_os("KITTY_WINDOW_ID").is_some()
        || env::var_os("KITTY_PID").is_some()
        || term == "xterm-kitty"
    {
        return Some(FontTarget::Kitty);
    }
    if env::var_os("ALACRITTY_SOCKET").is_some()
        || env::var_os("ALACRITTY_WINDOW_ID").is_some()
        || term == "alacritty"
    {
        return Some(FontTarget::Alacritty);
    }
    if env::var_os("WEZTERM_PANE").is_some() || term_prog.eq_ignore_ascii_case("WezTerm") {
        return Some(FontTarget::WezTerm);
    }
    if term == "foot" || term == "foot-extra" {
        return Some(FontTarget::Foot);
    }
    None
}

/// A selectable font entry displayed in the Nerd Font Studio catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontItem {
    pub id: String,
    pub display_name: String,
    pub family_name: String,
    pub archive_name: Option<String>,
    pub style_tag: String,
    pub description: String,
    pub installed: bool,
    pub is_nerd_font: bool,
    pub has_ligatures: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum InstallJobState {
    #[default]
    Idle,
    Running {
        id: String,
        display_name: String,
        stage: String,
    },
}

/// Live font manager state synchronized between background actor and UI.
#[derive(Debug, Clone)]
pub struct FontsState {
    pub entries: Vec<FontItem>,
    pub detected: DetectedTerminals,
    pub active_family: String,
    pub active_size: f32,
    pub target: FontTarget,
    pub install_job: InstallJobState,
    pub has_fc_list: bool,
    pub has_curl: bool,
    pub has_tar: bool,
}

impl Default for FontsState {
    fn default() -> Self {
        Self {
            entries: build_font_entries(&[], &[]),
            detected: DetectedTerminals::default(),
            active_family: "JetBrainsMono Nerd Font".into(),
            active_size: 12.0,
            target: FontTarget::Auto,
            install_job: InstallJobState::Idle,
            has_fc_list: false,
            has_curl: false,
            has_tar: false,
        }
    }
}

/// Asynchronous commands dispatched to the Fonts background actor.
#[derive(Debug, Clone)]
pub enum FontIntent {
    Refresh,
    ApplyFont {
        family: String,
        size: f32,
        target: FontTarget,
    },
    AdjustSize {
        size: f32,
        target: FontTarget,
    },
    InstallFont {
        id: String,
        apply_after: bool,
        size: f32,
        target: FontTarget,
    },
    Shutdown,
}

/// Non-blocking updates emitted by the Fonts actor to the UI loop.
#[derive(Debug, Clone)]
pub enum FontUpdate {
    StateRefreshed(Box<FontsState>),
    Applied {
        family: String,
        size: f32,
        summary: String,
    },
    InstallProgress {
        id: String,
        display_name: String,
        stage: String,
    },
    InstallFinished {
        id: String,
        family: Option<String>,
        success: bool,
        message: String,
    },
    Toast {
        message: String,
        is_error: bool,
    },
}

/// Handle to the non-blocking Fonts Tokio actor.
pub struct FontsHandle {
    tx: mpsc::UnboundedSender<FontIntent>,
    rx: mpsc::UnboundedReceiver<FontUpdate>,
    shutdown_tx: broadcast::Sender<()>,
}

impl FontsHandle {
    pub fn spawn() -> Self {
        let (intent_tx, intent_rx) = mpsc::unbounded_channel();
        let (update_tx, update_rx) = mpsc::unbounded_channel();
        let (shutdown_tx, shutdown_rx) = broadcast::channel(1);

        tokio::spawn(fonts_actor(intent_rx, update_tx, shutdown_rx));

        Self {
            tx: intent_tx,
            rx: update_rx,
            shutdown_tx,
        }
    }

    pub fn detached() -> Self {
        let (tx, _rx_unused) = mpsc::unbounded_channel();
        let (_tx_unused, rx) = mpsc::unbounded_channel();
        let (shutdown_tx, _) = broadcast::channel(1);
        Self {
            tx,
            rx,
            shutdown_tx,
        }
    }

    pub fn send(&self, intent: FontIntent) {
        let _ = self.tx.send(intent);
    }

    pub fn try_recv(&mut self) -> Option<FontUpdate> {
        self.rx.try_recv().ok()
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(FontIntent::Shutdown);
        let _ = self.shutdown_tx.send(());
    }
}

// =============================================================================
// Pure Parsers, Catalog Matching & Terminal Config Editors
// =============================================================================

pub fn sanitize_font_family(family: &str) -> String {
    family
        .chars()
        .filter(|c| !c.is_control() && *c != '\r' && *c != '\n')
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn format_pt_size(size: f32) -> String {
    let clamped = (size * 2.0).round() / 2.0;
    let clamped = clamped.clamp(7.0, 28.0);
    if (clamped.fract()).abs() < 0.05 {
        format!("{:.0}", clamped)
    } else {
        format!("{:.1}", clamped)
    }
}

/// Parse `fc-list : family` lines (handling comma-separated aliases) into deduplicated family names.
pub fn parse_fc_list_families(output: &str) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for line in output.lines() {
        for alias in line.split(',') {
            let clean = alias.trim();
            if clean.is_empty() {
                continue;
            }
            let key = clean.to_ascii_lowercase();
            if seen.insert(key) {
                out.push(clean.to_string());
            }
        }
    }
    out
}

/// Combine curated Nerd Font catalog with installed Fontconfig discovery.
pub fn build_font_entries(all_families: &[String], mono_families: &[String]) -> Vec<FontItem> {
    let mut matched_family_keys: HashSet<String> = HashSet::new();
    let mut items = Vec::with_capacity(NERD_FONT_CATALOG.len() + 8);

    for spec in NERD_FONT_CATALOG {
        let resolved = spec.preferred_families.iter().find_map(|pref| {
            all_families
                .iter()
                .find(|fam| fam.eq_ignore_ascii_case(pref))
                .cloned()
        });

        let installed = resolved.is_some();
        let family_name = resolved.unwrap_or_else(|| spec.display_name.to_string());
        if installed {
            matched_family_keys.insert(family_name.to_ascii_lowercase());
            for pref in spec.preferred_families {
                matched_family_keys.insert(pref.to_ascii_lowercase());
            }
        }

        items.push(FontItem {
            id: spec.id.to_string(),
            display_name: spec.display_name.to_string(),
            family_name,
            archive_name: Some(spec.archive_name.to_string()),
            style_tag: spec.style_tag.to_string(),
            description: spec.description.to_string(),
            installed,
            is_nerd_font: true,
            has_ligatures: spec.has_ligatures,
        });
    }

    // Add extra installed Nerd Fonts & system monospace fonts not already matched
    let mut extra_seen: HashSet<String> = HashSet::new();
    for fam in all_families.iter().chain(mono_families.iter()) {
        let lower = fam.to_ascii_lowercase();
        if matched_family_keys.contains(&lower) || !extra_seen.insert(lower.clone()) {
            continue;
        }
        if is_excluded_extra_family(&lower) {
            continue;
        }
        let is_nerd = is_nerd_family_name(fam);
        let is_mono = mono_families.iter().any(|m| m.eq_ignore_ascii_case(fam)) || is_nerd;
        if !is_mono {
            continue;
        }
        items.push(FontItem {
            id: format!("local_{}", lower.replace(' ', "_")),
            display_name: fam.clone(),
            family_name: fam.clone(),
            archive_name: None,
            style_tag: if is_nerd {
                "Local NF".into()
            } else {
                "System Mono".into()
            },
            description: if is_nerd {
                "Installed Nerd Font detected via Fontconfig".into()
            } else {
                "Installed system monospace font".into()
            },
            installed: true,
            is_nerd_font: is_nerd,
            has_ligatures: false,
        });
    }

    // Sort: Installed Nerd Fonts -> Downloadable Curated Nerd Fonts -> Installed System Mono
    items.sort_by(|a, b| {
        let tier = |f: &FontItem| -> u8 {
            match (f.installed, f.is_nerd_font) {
                (true, true) => 0,
                (false, true) => 1,
                (true, false) => 2,
                (false, false) => 3,
            }
        };
        tier(a)
            .cmp(&tier(b))
            .then_with(|| a.display_name.cmp(&b.display_name))
    });

    items
}

fn is_nerd_family_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("nerd font") || lower.ends_with(" nf") || lower.ends_with(" nfm")
}

fn is_excluded_extra_family(lower: &str) -> bool {
    const WEIGHT_SUFFIXES: &[&str] = &[
        " thin",
        " extralight",
        " extra light",
        " light",
        " medium",
        " semibold",
        " semi bold",
        " bold",
        " extrabold",
        " extra bold",
        " black",
        " heavy",
        " italic",
        " oblique",
    ];
    lower.contains("emoji")
        || lower.contains("symbols nerd font")
        || lower.ends_with(" nfm")
        || lower.ends_with(" nfp")
        || lower.ends_with("nl nf")
        || lower.ends_with("nl nerd font")
        || lower.contains("nerd font mono")
        || lower.contains("nerd font propo")
        || WEIGHT_SUFFIXES.iter().any(|suf| lower.ends_with(suf))
}

/// Parse Ghostty `font-family` and `font-size` settings (last uncommented occurrence wins).
pub fn parse_ghostty_font(content: &str) -> (Option<String>, Option<f32>) {
    let mut family = None;
    let mut size = None;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'').trim();
            if key == "font-family" {
                if !val.is_empty() {
                    family = Some(val.to_string());
                }
            } else if key == "font-size" {
                if let Ok(parsed) = val.parse::<f32>() {
                    size = Some(parsed);
                }
            }
        }
    }
    (family, size)
}

/// Update `font-family` and optional `font-size` in a Ghostty config, preserving comments & unrelated lines.
pub fn update_ghostty_config(content: &str, family: &str, size: Option<f32>) -> String {
    let clean_family = sanitize_font_family(family);
    let formatted_family = if clean_family.contains('#') || clean_family.contains('=') {
        format!("\"{}\"", clean_family.replace('"', ""))
    } else {
        clean_family
    };

    let mut lines: Vec<String> = Vec::new();
    let mut saw_family = false;
    let mut saw_size = false;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some((k, _)) = trimmed.split_once('=') {
                let key = k.trim();
                if key == "font-family" {
                    if !saw_family {
                        lines.push(format!("font-family = {}", formatted_family));
                        saw_family = true;
                    }
                    continue;
                }
                if key == "font-size" {
                    if let Some(sz) = size {
                        if !saw_size {
                            lines.push(format!("font-size = {}", format_pt_size(sz)));
                            saw_size = true;
                        }
                        continue;
                    }
                }
            }
        }
        lines.push(raw_line.to_string());
    }

    if !saw_family {
        lines.push(format!("font-family = {}", formatted_family));
    }
    if let Some(sz) = size {
        if !saw_size {
            lines.push(format!("font-size = {}", format_pt_size(sz)));
        }
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Parse Kitty `font_family` and `font_size` directives.
pub fn parse_kitty_font(content: &str) -> (Option<String>, Option<f32>) {
    let mut family = None;
    let mut size = None;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let key = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();
        if key == "font_family" && !rest.is_empty() {
            family = Some(rest.trim_matches('"').trim_matches('\'').to_string());
        } else if key == "font_size" {
            if let Ok(parsed) = rest.parse::<f32>() {
                size = Some(parsed);
            }
        }
    }
    (family, size)
}

/// Update `font_family` and optional `font_size` in `kitty.conf`, preserving comments & layout.
pub fn update_kitty_config(content: &str, family: &str, size: Option<f32>) -> String {
    let clean_family = sanitize_font_family(family);
    let mut lines: Vec<String> = Vec::new();
    let mut saw_family = false;
    let mut saw_size = false;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            let key = trimmed.split_whitespace().next().unwrap_or("");
            if key == "font_family" {
                if !saw_family {
                    lines.push(format!("font_family             {}", clean_family));
                    saw_family = true;
                }
                continue;
            }
            if key == "font_size" {
                if let Some(sz) = size {
                    if !saw_size {
                        lines.push(format!(
                            "font_size               {:.1}",
                            sz.clamp(7.0, 28.0)
                        ));
                        saw_size = true;
                    }
                    continue;
                }
            }
        }
        lines.push(raw_line.to_string());
    }

    if !saw_family {
        lines.push(format!("font_family             {}", clean_family));
    }
    if let Some(sz) = size {
        if !saw_size {
            lines.push(format!(
                "font_size               {:.1}",
                sz.clamp(7.0, 28.0)
            ));
        }
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Parse Alacritty `alacritty.toml` `[font]` / `[font.normal]` settings.
pub fn parse_alacritty_font(content: &str) -> (Option<String>, Option<f32>) {
    let mut family = None;
    let mut size = None;
    let mut section = String::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line.trim_matches(['[', ']']).trim().to_string();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'').trim();
            if section == "font.normal" && key == "family" && !val.is_empty() {
                family = Some(val.to_string());
            } else if section == "font" && key == "size" {
                if let Ok(parsed) = val.parse::<f32>() {
                    size = Some(parsed);
                }
            }
        }
    }
    (family, size)
}

/// Update `alacritty.toml` font family & size while preserving other sections.
pub fn update_alacritty_toml(content: &str, family: &str, size: Option<f32>) -> String {
    let clean_family = sanitize_font_family(family).replace('"', "");
    let mut lines: Vec<String> = Vec::new();
    let mut section = String::new();
    let mut saw_normal_family = false;
    let mut saw_font_size = false;
    let mut has_font_section = false;
    let mut has_normal_section = false;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            // Insert missing keys right before leaving [font] or [font.normal]
            if section == "font" && size.is_some() && !saw_font_size {
                if let Some(sz) = size {
                    lines.push(format!("size = {}", format_pt_size(sz)));
                    saw_font_size = true;
                }
            } else if section == "font.normal" && !saw_normal_family {
                lines.push(format!("family = \"{}\"", clean_family));
                saw_normal_family = true;
            }
            section = trimmed.trim_matches(['[', ']']).trim().to_string();
            if section == "font" {
                has_font_section = true;
            } else if section == "font.normal" {
                has_normal_section = true;
            }
            lines.push(raw_line.to_string());
            continue;
        }

        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            if let Some((k, _)) = trimmed.split_once('=') {
                let key = k.trim();
                if section == "font.normal" && key == "family" {
                    if !saw_normal_family {
                        lines.push(format!("family = \"{}\"", clean_family));
                        saw_normal_family = true;
                    }
                    continue;
                }
                if section == "font" && key == "size" {
                    if let Some(sz) = size {
                        if !saw_font_size {
                            lines.push(format!("size = {}", format_pt_size(sz)));
                            saw_font_size = true;
                        }
                        continue;
                    }
                }
            }
        }
        lines.push(raw_line.to_string());
    }

    if section == "font" && size.is_some() && !saw_font_size {
        if let Some(sz) = size {
            lines.push(format!("size = {}", format_pt_size(sz)));
            saw_font_size = true;
        }
    } else if section == "font.normal" && !saw_normal_family {
        lines.push(format!("family = \"{}\"", clean_family));
        saw_normal_family = true;
    }

    if !has_font_section && size.is_some() && !saw_font_size {
        if !lines.is_empty() && !lines.last().is_some_and(|l| l.is_empty()) {
            lines.push(String::new());
        }
        lines.push("[font]".into());
        if let Some(sz) = size {
            lines.push(format!("size = {}", format_pt_size(sz)));
        }
    }
    if !has_normal_section && !saw_normal_family {
        if !lines.is_empty() && !lines.last().is_some_and(|l| l.is_empty()) {
            lines.push(String::new());
        }
        lines.push("[font.normal]".into());
        lines.push(format!("family = \"{}\"", clean_family));
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Parse Foot `[main] font=Family:size=12` setting.
pub fn parse_foot_font(content: &str) -> (Option<String>, Option<f32>) {
    let mut section = String::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line.trim_matches(['[', ']']).trim().to_string();
            continue;
        }
        if (section.is_empty() || section == "main") && line.starts_with("font") {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == "font" {
                    let primary = v.split(',').next().unwrap_or(v).trim();
                    let mut fam = primary;
                    let mut sz = None;
                    if let Some((f_part, attrs)) = primary.split_once(':') {
                        fam = f_part.trim();
                        for attr in attrs.split(':') {
                            if let Some(s_val) = attr.trim().strip_prefix("size=") {
                                sz = s_val.trim().parse::<f32>().ok();
                            }
                        }
                    }
                    if !fam.is_empty() {
                        return (Some(fam.to_string()), sz);
                    }
                }
            }
        }
    }
    (None, None)
}

/// Update `foot.ini` `[main]` `font=<family>:size=<pt>`.
pub fn update_foot_ini(content: &str, family: &str, size: Option<f32>) -> String {
    let clean_family = sanitize_font_family(family);
    let (_, existing_size) = parse_foot_font(content);
    let final_size = size.or(existing_size).unwrap_or(11.0);
    let font_line = format!("font={}:size={}", clean_family, format_pt_size(final_size));

    let mut lines: Vec<String> = Vec::new();
    let mut section = String::new();
    let mut has_main = false;
    let mut saw_font = false;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if section == "main" && !saw_font {
                lines.push(font_line.clone());
                saw_font = true;
            }
            section = trimmed.trim_matches(['[', ']']).trim().to_string();
            if section == "main" {
                has_main = true;
            }
            lines.push(raw_line.to_string());
            continue;
        }
        if !trimmed.is_empty() && !trimmed.starts_with('#') && !trimmed.starts_with(';') {
            if let Some((k, _)) = trimmed.split_once('=') {
                if (section.is_empty() || section == "main") && k.trim() == "font" {
                    if !saw_font {
                        lines.push(font_line.clone());
                        saw_font = true;
                    }
                    continue;
                }
            }
        }
        lines.push(raw_line.to_string());
    }

    if !saw_font {
        if !has_main {
            if !lines.is_empty() && !lines.last().is_some_and(|l| l.is_empty()) {
                lines.push(String::new());
            }
            lines.push("[main]".into());
        }
        lines.push(font_line);
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Update `wezterm.font("...")` and optional `font_size = ...` inside `wezterm.lua` if safely located.
pub fn update_wezterm_lua(content: &str, family: &str, size: Option<f32>) -> Option<String> {
    let clean_family = sanitize_font_family(family).replace('"', "");
    let mut out = content.to_string();
    let mut modified = false;

    if let Some(pos) = out.find("wezterm.font(") {
        let after = &out[pos + "wezterm.font(".len()..];
        let trimmed_offset = after.len() - after.trim_start().len();
        let quote_start = pos + "wezterm.font(".len() + trimmed_offset;
        if let Some(quote) = out.as_bytes().get(quote_start).copied() {
            if quote == b'"' || quote == b'\'' {
                let q_ch = quote as char;
                if let Some(end_rel) = out[quote_start + 1..].find(q_ch) {
                    out.replace_range(quote_start + 1..quote_start + 1 + end_rel, &clean_family);
                    modified = true;
                }
            }
        }
    }

    if let Some(sz) = size {
        let mut new_lines = Vec::new();
        let mut replaced_size = false;
        for line in out.lines() {
            let trimmed = line.trim();
            if !replaced_size && trimmed.starts_with("font_size") {
                if let Some((lhs, rhs)) = line.split_once('=') {
                    let trailing = if rhs.trim_end().ends_with(',') {
                        ","
                    } else {
                        ""
                    };
                    new_lines.push(format!("{}= {}{}", lhs, format_pt_size(sz), trailing));
                    replaced_size = true;
                    modified = true;
                    continue;
                }
            }
            new_lines.push(line.to_string());
        }
        if replaced_size {
            out = new_lines.join("\n");
            out.push('\n');
        }
    }

    if modified {
        Some(out)
    } else {
        None
    }
}

/// Parse `gsettings get` output like `'Adwaita Mono 11'` into `(family, size)`.
pub fn parse_gsettings_font(output: &str) -> (Option<String>, Option<f32>) {
    let trimmed = output.trim().trim_matches('\'').trim_matches('"').trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    if let Some((fam, sz_str)) = trimmed.rsplit_once(' ') {
        if let Ok(sz) = sz_str.trim().parse::<f32>() {
            return (Some(fam.trim().to_string()), Some(sz));
        }
    }
    (Some(trimmed.to_string()), None)
}

/// Write a config file resolving symlinks first so dotfile symlinks are never broken.
pub fn write_config_preserving_symlink(path: &Path, content: &str) -> io::Result<()> {
    let target = resolve_symlink_target(path);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = target.with_extension("hachi.tmp");
    if fs::write(&tmp, content).is_ok() && fs::rename(&tmp, &target).is_ok() {
        return Ok(());
    }
    let _ = fs::remove_file(&tmp);
    fs::write(&target, content)
}

fn resolve_symlink_target(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            if let Ok(link_dest) = fs::read_link(path) {
                if link_dest.is_absolute() {
                    return link_dest;
                }
                if let Some(parent) = path.parent() {
                    return parent.join(link_dest);
                }
            }
        }
    }
    path.to_path_buf()
}

// =============================================================================
// Path & Subprocess Helpers + Async Actor
// =============================================================================

fn xdg_config_home() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        let t = xdg.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t));
        }
    }
    env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| PathBuf::from(h).join(".config"))
}

fn user_fonts_dir() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_DATA_HOME") {
        let t = xdg.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t).join("fonts"));
        }
    }
    env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| PathBuf::from(h).join(".local/share/fonts"))
}

async fn run_cmd_timeout(program: &str, args: &[&str], timeout_secs: u64) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .ok()?
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        None
    }
}

async fn scan_fontconfig() -> (bool, Vec<String>, Vec<String>) {
    let has_fc_list = has_cmd("fc-list");
    if !has_fc_list {
        return (false, Vec::new(), Vec::new());
    }
    let (all_out, mono_out) = tokio::join!(
        run_cmd_timeout("fc-list", &[":", "family"], 5),
        run_cmd_timeout("fc-list", &[":spacing=100", "family"], 5)
    );
    let all = all_out
        .as_deref()
        .map(parse_fc_list_families)
        .unwrap_or_default();
    let mono = mono_out
        .as_deref()
        .map(parse_fc_list_families)
        .unwrap_or_default();
    (true, all, mono)
}

async fn read_active_font_from_target(
    detected: &DetectedTerminals,
    target: FontTarget,
) -> (Option<String>, Option<f32>) {
    let effective = if target == FontTarget::Auto || target == FontTarget::AllDetected {
        detected.resolve_auto_target()
    } else {
        target
    };
    match effective {
        FontTarget::Ghostty => {
            if let Some(ref p) = detected.ghostty {
                if let Ok(txt) = fs::read_to_string(p) {
                    return parse_ghostty_font(&txt);
                }
            }
        }
        FontTarget::Kitty => {
            if let Some(ref p) = detected.kitty {
                if let Ok(txt) = fs::read_to_string(p) {
                    return parse_kitty_font(&txt);
                }
            }
        }
        FontTarget::Alacritty => {
            if let Some(ref p) = detected.alacritty {
                if let Ok(txt) = fs::read_to_string(p) {
                    return parse_alacritty_font(&txt);
                }
            }
        }
        FontTarget::Foot => {
            if let Some(ref p) = detected.foot {
                if let Ok(txt) = fs::read_to_string(p) {
                    return parse_foot_font(&txt);
                }
            }
        }
        FontTarget::GnomeSystem if detected.gnome_gsettings => {
            if let Some(out) = run_cmd_timeout(
                "gsettings",
                &["get", "org.gnome.desktop.interface", "monospace-font-name"],
                3,
            )
            .await
            {
                return parse_gsettings_font(&out);
            }
        }
        _ => {}
    }
    (None, None)
}

async fn gather_fonts_state(
    target: FontTarget,
    fallback_family: &str,
    fallback_size: f32,
) -> FontsState {
    let detected = DetectedTerminals::detect();
    let (has_fc_list, all_fams, mono_fams) = scan_fontconfig().await;
    let entries = build_font_entries(&all_fams, &mono_fams);
    let (cfg_fam, cfg_size) = read_active_font_from_target(&detected, target).await;

    let active_family = cfg_fam.unwrap_or_else(|| {
        entries
            .iter()
            .find(|e| e.installed && e.is_nerd_font)
            .map(|e| e.family_name.clone())
            .unwrap_or_else(|| fallback_family.to_string())
    });
    let active_size = cfg_size.unwrap_or(fallback_size).clamp(7.0, 28.0);

    FontsState {
        entries,
        detected,
        active_family,
        active_size,
        target,
        install_job: InstallJobState::Idle,
        has_fc_list,
        has_curl: has_cmd("curl"),
        has_tar: has_cmd("tar"),
    }
}

async fn apply_font_to_single_target(
    detected: &DetectedTerminals,
    target: FontTarget,
    family: &str,
    size: Option<f32>,
) -> Result<&'static str, String> {
    match target {
        FontTarget::Ghostty => {
            let path = detected
                .ghostty
                .clone()
                .ok_or_else(|| "Ghostty config path not detected".to_string())?;
            let existing = fs::read_to_string(&path).unwrap_or_default();
            let updated = update_ghostty_config(&existing, family, size);
            write_config_preserving_symlink(&path, &updated)
                .map_err(|e| format!("Ghostty write failed: {e}"))?;
            // Live-reload Ghostty via SIGUSR2
            let _ = run_cmd_timeout("pkill", &["-USR2", "-x", "ghostty"], 2).await;
            Ok("Ghostty")
        }
        FontTarget::Kitty => {
            let path = detected
                .kitty
                .clone()
                .ok_or_else(|| "Kitty config path not detected".to_string())?;
            let existing = fs::read_to_string(&path).unwrap_or_default();
            let updated = update_kitty_config(&existing, family, size);
            write_config_preserving_symlink(&path, &updated)
                .map_err(|e| format!("Kitty write failed: {e}"))?;
            // Live-reload Kitty via SIGUSR1
            if let Ok(pid) = env::var("KITTY_PID") {
                if pid.trim().chars().all(|c| c.is_ascii_digit()) && !pid.trim().is_empty() {
                    let _ = run_cmd_timeout("kill", &["-USR1", pid.trim()], 2).await;
                }
            }
            let _ = run_cmd_timeout("pkill", &["-USR1", "-x", "kitty"], 2).await;
            Ok("Kitty")
        }
        FontTarget::Alacritty => {
            let path = detected
                .alacritty
                .clone()
                .ok_or_else(|| "Alacritty config path not detected".to_string())?;
            let existing = fs::read_to_string(&path).unwrap_or_default();
            let updated = update_alacritty_toml(&existing, family, size);
            write_config_preserving_symlink(&path, &updated)
                .map_err(|e| format!("Alacritty write failed: {e}"))?;
            Ok("Alacritty")
        }
        FontTarget::WezTerm => {
            let path = detected
                .wezterm
                .clone()
                .ok_or_else(|| "WezTerm config path not detected".to_string())?;
            let existing = fs::read_to_string(&path).unwrap_or_default();
            if existing.trim().is_empty() {
                let sz = size.unwrap_or(12.0);
                let fresh = format!(
                    "local wezterm = require 'wezterm'\nreturn {{\n  font = wezterm.font(\"{}\"),\n  font_size = {},\n}}\n",
                    sanitize_font_family(family).replace('"', ""),
                    format_pt_size(sz)
                );
                write_config_preserving_symlink(&path, &fresh)
                    .map_err(|e| format!("WezTerm write failed: {e}"))?;
                Ok("WezTerm")
            } else if let Some(updated) = update_wezterm_lua(&existing, family, size) {
                write_config_preserving_symlink(&path, &updated)
                    .map_err(|e| format!("WezTerm write failed: {e}"))?;
                Ok("WezTerm")
            } else {
                Err("WezTerm config lacks wezterm.font(\"...\") literal".into())
            }
        }
        FontTarget::Foot => {
            let path = detected
                .foot
                .clone()
                .ok_or_else(|| "Foot config path not detected".to_string())?;
            let existing = fs::read_to_string(&path).unwrap_or_default();
            let updated = update_foot_ini(&existing, family, size);
            write_config_preserving_symlink(&path, &updated)
                .map_err(|e| format!("Foot write failed: {e}"))?;
            Ok("Foot")
        }
        FontTarget::GnomeSystem => {
            if !detected.gnome_gsettings {
                return Err("gsettings not installed".into());
            }
            let clean = sanitize_font_family(family);
            let sz_str = size
                .map(|s| format!("{:.0}", s.round().clamp(7.0, 28.0)))
                .unwrap_or_else(|| "11".into());
            let font_val = format!("{} {}", clean, sz_str);
            run_cmd_timeout(
                "gsettings",
                &[
                    "set",
                    "org.gnome.desktop.interface",
                    "monospace-font-name",
                    &font_val,
                ],
                3,
            )
            .await
            .ok_or_else(|| "gsettings monospace-font-name failed".to_string())?;

            if let Some(use_sys) = run_cmd_timeout(
                "gsettings",
                &["get", "org.gnome.Ptyxis", "use-system-font"],
                2,
            )
            .await
            {
                if use_sys.trim() == "false" {
                    let _ = run_cmd_timeout(
                        "gsettings",
                        &["set", "org.gnome.Ptyxis", "font-name", &font_val],
                        3,
                    )
                    .await;
                }
            }
            Ok("GNOME")
        }
        FontTarget::Auto | FontTarget::AllDetected => Err("Invalid single target".into()),
    }
}

async fn apply_font_targets(
    detected: &DetectedTerminals,
    target: FontTarget,
    family: &str,
    size: Option<f32>,
) -> Result<String, String> {
    let targets: Vec<FontTarget> = match target {
        FontTarget::Auto => vec![detected.resolve_auto_target()],
        FontTarget::AllDetected => {
            let mut list = Vec::new();
            if detected.ghostty.is_some() {
                list.push(FontTarget::Ghostty);
            }
            if detected.kitty.is_some() {
                list.push(FontTarget::Kitty);
            }
            if detected.alacritty.is_some() {
                list.push(FontTarget::Alacritty);
            }
            if detected.wezterm.is_some() {
                list.push(FontTarget::WezTerm);
            }
            if detected.foot.is_some() {
                list.push(FontTarget::Foot);
            }
            if detected.gnome_gsettings {
                list.push(FontTarget::GnomeSystem);
            }
            list
        }
        other => vec![other],
    };

    if targets.is_empty() {
        return Err("No supported terminal configs detected".into());
    }

    let mut applied_names = Vec::new();
    let mut errors = Vec::new();
    for t in targets {
        match apply_font_to_single_target(detected, t, family, size).await {
            Ok(name) => applied_names.push(name),
            Err(err) => errors.push(err),
        }
    }

    if applied_names.is_empty() {
        Err(errors.join("; "))
    } else {
        Ok(applied_names.join(" + "))
    }
}

async fn install_nerd_font_task(
    spec: &'static NerdFontSpec,
    update_tx: &mpsc::UnboundedSender<FontUpdate>,
) -> Result<String, String> {
    if !has_cmd("curl") {
        return Err("curl is required to download Nerd Fonts".into());
    }
    if !has_cmd("tar") {
        return Err("tar is required to extract Nerd Font archives".into());
    }
    let fonts_root = user_fonts_dir()
        .ok_or_else(|| "Unable to determine ~/.local/share/fonts directory".to_string())?;
    let dest_dir = fonts_root.join("NerdFonts").join(spec.archive_name);
    fs::create_dir_all(&dest_dir).map_err(|e| format!("Failed creating font dir: {e}"))?;

    let stage_root = env::temp_dir().join(format!(
        "hachi-nf-{}-{}",
        spec.archive_name,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&stage_root);
    fs::create_dir_all(&stage_root).map_err(|e| format!("Failed creating temp dir: {e}"))?;
    let archive_path = stage_root.join(format!("{}.tar.xz", spec.archive_name));
    let extract_dir = stage_root.join("extracted");
    fs::create_dir_all(&extract_dir).map_err(|e| format!("Failed creating extract dir: {e}"))?;

    let url = format!(
        "https://github.com/ryanoasis/nerd-fonts/releases/latest/download/{}.tar.xz",
        spec.archive_name
    );

    let _ = update_tx.send(FontUpdate::InstallProgress {
        id: spec.id.into(),
        display_name: spec.display_name.into(),
        stage: "Downloading .tar.xz…".into(),
    });

    let dl_ok = run_cmd_timeout(
        "curl",
        &[
            "-fsSL",
            "--max-time",
            "90",
            "-o",
            archive_path.to_str().unwrap_or(""),
            &url,
        ],
        95,
    )
    .await
    .is_some();

    if !dl_ok {
        let _ = fs::remove_dir_all(&stage_root);
        return Err(format!(
            "Failed downloading {} from GitHub releases",
            spec.archive_name
        ));
    }

    let _ = update_tx.send(FontUpdate::InstallProgress {
        id: spec.id.into(),
        display_name: spec.display_name.into(),
        stage: "Extracting fonts…".into(),
    });

    let tar_ok = run_cmd_timeout(
        "tar",
        &[
            "-xJf",
            archive_path.to_str().unwrap_or(""),
            "-C",
            extract_dir.to_str().unwrap_or(""),
        ],
        50,
    )
    .await
    .is_some();

    if !tar_ok {
        let _ = fs::remove_dir_all(&stage_root);
        return Err(format!("Failed extracting {}.tar.xz", spec.archive_name));
    }

    let mut installed_count = 0usize;
    copy_font_files_recursive(&extract_dir, &dest_dir, &mut installed_count);
    let _ = fs::remove_dir_all(&stage_root);

    if installed_count == 0 {
        return Err("Archive contained no .ttf or .otf font files".into());
    }

    let _ = update_tx.send(FontUpdate::InstallProgress {
        id: spec.id.into(),
        display_name: spec.display_name.into(),
        stage: "Updating Fontconfig cache…".into(),
    });

    if has_cmd("fc-cache") {
        let _ = run_cmd_timeout("fc-cache", &["-f", fonts_root.to_str().unwrap_or("")], 35).await;
    }

    Ok(format!(
        "Installed {} ({} font files)",
        spec.display_name, installed_count
    ))
}

fn copy_font_files_recursive(src_dir: &Path, dest_dir: &Path, count: &mut usize) {
    let Ok(entries) = fs::read_dir(src_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            copy_font_files_recursive(&path, dest_dir, count);
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if ext.eq_ignore_ascii_case("ttf") || ext.eq_ignore_ascii_case("otf") {
                if let Some(fname) = path.file_name() {
                    let target = dest_dir.join(fname);
                    if fs::copy(&path, &target).is_ok() {
                        *count += 1;
                    }
                }
            }
        }
    }
}

async fn fonts_actor(
    mut intent_rx: mpsc::UnboundedReceiver<FontIntent>,
    update_tx: mpsc::UnboundedSender<FontUpdate>,
    mut shutdown_rx: broadcast::Receiver<()>,
) {
    let mut state = gather_fonts_state(FontTarget::Auto, "JetBrainsMono Nerd Font", 12.0).await;
    let _ = update_tx.send(FontUpdate::StateRefreshed(Box::new(state.clone())));

    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => break,
            maybe_intent = intent_rx.recv() => {
                match maybe_intent {
                    Some(FontIntent::Shutdown) | None => break,
                    Some(FontIntent::Refresh) => {
                        state = gather_fonts_state(state.target, &state.active_family, state.active_size).await;
                        let _ = update_tx.send(FontUpdate::StateRefreshed(Box::new(state.clone())));
                    }
                    Some(FontIntent::ApplyFont { family, size, target }) => {
                        state.target = target;
                        let clean = sanitize_font_family(&family);
                        let clamped_size = size.clamp(7.0, 28.0);
                        match apply_font_targets(&state.detected, target, &clean, Some(clamped_size)).await {
                            Ok(summary) => {
                                state.active_family = clean.clone();
                                state.active_size = clamped_size;
                                let _ = update_tx.send(FontUpdate::Applied {
                                    family: clean,
                                    size: clamped_size,
                                    summary,
                                });
                            }
                            Err(err) => {
                                let _ = update_tx.send(FontUpdate::Toast {
                                    message: err,
                                    is_error: true,
                                });
                            }
                        }
                    }
                    Some(FontIntent::AdjustSize { size, target }) => {
                        state.target = target;
                        let clamped_size = size.clamp(7.0, 28.0);
                        let fam = state.active_family.clone();
                        match apply_font_targets(&state.detected, target, &fam, Some(clamped_size)).await {
                            Ok(summary) => {
                                state.active_size = clamped_size;
                                let _ = update_tx.send(FontUpdate::Applied {
                                    family: fam,
                                    size: clamped_size,
                                    summary,
                                });
                            }
                            Err(err) => {
                                let _ = update_tx.send(FontUpdate::Toast {
                                    message: err,
                                    is_error: true,
                                });
                            }
                        }
                    }
                    Some(FontIntent::InstallFont { id, apply_after, size, target }) => {
                        state.target = target;
                        let Some(spec) = NERD_FONT_CATALOG.iter().find(|s| s.id == id) else {
                            let _ = update_tx.send(FontUpdate::InstallFinished {
                                id,
                                family: None,
                                success: false,
                                message: "Unknown Nerd Font catalog entry".into(),
                            });
                            continue;
                        };
                        match install_nerd_font_task(spec, &update_tx).await {
                            Ok(msg) => {
                                state = gather_fonts_state(target, &state.active_family, size).await;
                                let resolved_fam = state
                                    .entries
                                    .iter()
                                    .find(|e| e.id == spec.id)
                                    .map(|e| e.family_name.clone())
                                    .unwrap_or_else(|| spec.display_name.to_string());
                                let _ = update_tx.send(FontUpdate::StateRefreshed(Box::new(state.clone())));
                                if apply_after {
                                    let clamped = size.clamp(7.0, 28.0);
                                    if let Ok(summary) = apply_font_targets(&state.detected, target, &resolved_fam, Some(clamped)).await {
                                        state.active_family = resolved_fam.clone();
                                        state.active_size = clamped;
                                        let _ = update_tx.send(FontUpdate::Applied {
                                            family: resolved_fam.clone(),
                                            size: clamped,
                                            summary,
                                        });
                                    }
                                }
                                let _ = update_tx.send(FontUpdate::InstallFinished {
                                    id: spec.id.into(),
                                    family: Some(resolved_fam),
                                    success: true,
                                    message: msg,
                                });
                            }
                            Err(err) => {
                                let _ = update_tx.send(FontUpdate::InstallFinished {
                                    id: spec.id.into(),
                                    family: None,
                                    success: false,
                                    message: err,
                                });
                            }
                        }
                    }
                }
            }
        }
    }
}
