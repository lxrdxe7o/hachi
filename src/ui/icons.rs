//! Unified icon & glyph pack system supporting Nerd Font, Unicode, and ASCII modes.

/// Selectable glyph rendering tier inside the TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GlyphMode {
    #[default]
    Nerd,
    Unicode,
    Ascii,
}

impl GlyphMode {
    pub fn next(self) -> Self {
        match self {
            Self::Nerd => Self::Unicode,
            Self::Unicode => Self::Ascii,
            Self::Ascii => Self::Nerd,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Nerd => Self::Ascii,
            Self::Unicode => Self::Nerd,
            Self::Ascii => Self::Unicode,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Nerd => "Nerd",
            Self::Unicode => "Unicode",
            Self::Ascii => "ASCII",
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            Self::Nerd => "nerd",
            Self::Unicode => "unicode",
            Self::Ascii => "ascii",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "nerd" => Some(Self::Nerd),
            "unicode" => Some(Self::Unicode),
            "ascii" => Some(Self::Ascii),
            _ => None,
        }
    }

    pub fn all() -> [Self; 3] {
        [Self::Nerd, Self::Unicode, Self::Ascii]
    }
}

/// Resolved icon pack across tabs, panels, controls, and status pills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IconSet {
    pub mode: GlyphMode,

    // Tabs
    pub tab_overview: &'static str,
    pub tab_hardware: &'static str,
    pub tab_media_net: &'static str,
    pub tab_system: &'static str,
    pub tab_processes: &'static str,
    pub tab_toolbox: &'static str,

    // Panels & Features
    pub power: &'static str,
    pub battery: &'static str,
    pub fan: &'static str,
    pub display: &'static str,
    pub keyboard: &'static str,
    pub gpu: &'static str,
    pub cpu: &'static str,
    pub sensor: &'static str,
    pub audio: &'static str,
    pub mic: &'static str,
    pub wifi: &'static str,
    pub bluetooth: &'static str,
    pub bluetooth_conn: &'static str,
    pub lock: &'static str,
    pub daemon: &'static str,
    pub cli: &'static str,
    pub process: &'static str,
    pub inspector: &'static str,
    pub signal: &'static str,
    pub toolbox: &'static str,
    pub storage: &'static str,
    pub health: &'static str,
    pub network: &'static str,
    pub font: &'static str,
    pub theme: &'static str,
    pub fx: &'static str,
    pub help: &'static str,
    pub palette: &'static str,
    pub refresh: &'static str,
    pub update: &'static str,
    pub ping: &'static str,
    pub density: &'static str,
    pub logo: &'static str,

    // Power Profiles
    pub profile_quiet: &'static str,
    pub profile_balanced: &'static str,
    pub profile_performance: &'static str,

    // Indicators
    pub active_dot: &'static str,
    pub inactive_dot: &'static str,
    pub cursor: &'static str,
    pub check: &'static str,
    pub cross: &'static str,
    pub warn: &'static str,
    pub download: &'static str,
    pub bolt: &'static str,
    pub bee: &'static str,
}

impl IconSet {
    pub fn for_mode(mode: GlyphMode) -> Self {
        match mode {
            GlyphMode::Nerd => Self::nerd(),
            GlyphMode::Unicode => Self::unicode(),
            GlyphMode::Ascii => Self::ascii(),
        }
    }

    pub fn nerd() -> Self {
        Self {
            mode: GlyphMode::Nerd,
            tab_overview: "󰓅",
            tab_hardware: "󰍛",
            tab_media_net: "󰕾",
            tab_system: "󰨇",
            tab_processes: "󰒓",
            tab_toolbox: "󰦬",
            power: "󰓅",
            battery: "󰁹",
            fan: "󰈐",
            display: "󰃠",
            keyboard: "󰌌",
            gpu: "󰢮",
            cpu: "󰍛",
            sensor: "󰔏",
            audio: "󰕾",
            mic: "󰍬",
            wifi: "󰖩",
            bluetooth: "󰂯",
            bluetooth_conn: "󰂱",
            lock: "󰌾",
            daemon: "󰒍",
            cli: "󰘮",
            process: "󰒓",
            inspector: "󰍉",
            signal: "󰐥",
            toolbox: "󰦬",
            storage: "󰋊",
            health: "󰗶",
            network: "󰌗",
            font: "󰛖",
            theme: "󰏘",
            fx: "✿",
            help: "󰋖",
            palette: "󰘳",
            refresh: "󰑐",
            update: "󰚰",
            ping: "󰓅",
            density: "󰙨",
            logo: "󰀂",
            profile_quiet: "󰤃",
            profile_balanced: "󰛲",
            profile_performance: "󰓅",
            active_dot: "●",
            inactive_dot: "○",
            cursor: "▶",
            check: "✓",
            cross: "✗",
            warn: "▲",
            download: "󰇚",
            bolt: "⚡",
            bee: "蜂",
        }
    }

    pub fn unicode() -> Self {
        Self {
            mode: GlyphMode::Unicode,
            tab_overview: "◈",
            tab_hardware: "❖",
            tab_media_net: "♪",
            tab_system: "⌘",
            tab_processes: "⚙",
            tab_toolbox: "⊞",
            power: "◈",
            battery: "⚡",
            fan: "❋",
            display: "☀",
            keyboard: "⌨",
            gpu: "◆",
            cpu: "▣",
            sensor: "♨",
            audio: "♪",
            mic: "◉",
            wifi: "≈",
            bluetooth: "ᛒ",
            bluetooth_conn: "ᛒ",
            lock: "⚿",
            daemon: "⊞",
            cli: "≡",
            process: "⚙",
            inspector: "⌕",
            signal: "⚡",
            toolbox: "⊞",
            storage: "▤",
            health: "♥",
            network: "⇄",
            font: "Aa",
            theme: "◐",
            fx: "✿",
            help: "?",
            palette: "⌘",
            refresh: "↻",
            update: "↑",
            ping: "◎",
            density: "☰",
            logo: "◈",
            profile_quiet: "☾",
            profile_balanced: "◈",
            profile_performance: "⚡",
            active_dot: "●",
            inactive_dot: "○",
            cursor: "▶",
            check: "✓",
            cross: "✗",
            warn: "▲",
            download: "↓",
            bolt: "⚡",
            bee: "蜂",
        }
    }

    pub fn ascii() -> Self {
        Self {
            mode: GlyphMode::Ascii,
            tab_overview: "*",
            tab_hardware: "#",
            tab_media_net: "~",
            tab_system: "$",
            tab_processes: "%",
            tab_toolbox: "+",
            power: "*",
            battery: "BAT",
            fan: "FAN",
            display: "DSP",
            keyboard: "KBD",
            gpu: "GPU",
            cpu: "CPU",
            sensor: "TMP",
            audio: "AUD",
            mic: "MIC",
            wifi: "NET",
            bluetooth: "BT",
            bluetooth_conn: "BT+",
            lock: "L",
            daemon: "SVC",
            cli: "CLI",
            process: "PRC",
            inspector: "?",
            signal: "SIG",
            toolbox: "+",
            storage: "DSK",
            health: "SYS",
            network: "LAN",
            font: "Aa",
            theme: "THM",
            fx: "FX",
            help: "?",
            palette: ":",
            refresh: "R",
            update: "^",
            ping: "o",
            density: "=",
            logo: "#",
            profile_quiet: "Q",
            profile_balanced: "B",
            profile_performance: "P",
            active_dot: "*",
            inactive_dot: "o",
            cursor: ">",
            check: "+",
            cross: "x",
            warn: "!",
            download: "v",
            bolt: "!",
            bee: "BEE",
        }
    }
}
