use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph, Sparkline, Widget},
};

use crate::cli_tools::ToolsState;
use crate::daemon::{FanCurve, FanPoint, FanPreset, HardwareBackend, HardwareState, PowerProfile};
use crate::diagnostics::{AlertSeverity, DiagnosticAlert};
use crate::fonts::format_pt_size;
use crate::telemetry::{TelemetryHistory, TelemetrySnapshot};
use crate::ui::animation::{
    draw_divider, draw_smooth_bar, lerp_rgb, pulse_color, rotor_glyph, truncate_chars,
};
use crate::ui::effects::AmbientMode;
use crate::ui::header_art::{
    bee_badge_for_mode, render_animated_header_logo, render_katana_header_logo, HeaderLogoStyle,
};
use crate::ui::icons::IconSet;
use crate::ui::theme::{dim_backdrop, ThemePalette, UiDensity};

/// Number of primary navigation tabs
pub const TAB_COUNT: usize = 6;

/// Primary navigation tabs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveTab {
    #[default]
    Overview,
    Hardware,
    MediaNet,
    System,
    Processes,
    Toolbox,
}

impl ActiveTab {
    pub fn all() -> [Self; TAB_COUNT] {
        [
            Self::Overview,
            Self::Hardware,
            Self::MediaNet,
            Self::System,
            Self::Processes,
            Self::Toolbox,
        ]
    }

    pub fn index(self) -> usize {
        match self {
            Self::Overview => 0,
            Self::Hardware => 1,
            Self::MediaNet => 2,
            Self::System => 3,
            Self::Processes => 4,
            Self::Toolbox => 5,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            0 => Self::Overview,
            1 => Self::Hardware,
            2 => Self::MediaNet,
            3 => Self::System,
            4 => Self::Processes,
            5 => Self::Toolbox,
            _ => Self::Overview,
        }
    }

    pub fn next(self) -> Self {
        Self::from_index((self.index() + 1) % TAB_COUNT)
    }

    pub fn prev(self) -> Self {
        Self::from_index((self.index() + TAB_COUNT - 1) % TAB_COUNT)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Hardware => "Hardware",
            Self::MediaNet => "Media & Net",
            Self::System => "System",
            Self::Processes => "Processes",
            Self::Toolbox => "Toolbox",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Overview => "Over",
            Self::Hardware => "Hw",
            Self::MediaNet => "Net",
            Self::System => "Sys",
            Self::Processes => "Proc",
            Self::Toolbox => "Tool",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Overview => "󰓅",
            Self::Hardware => "󰍛",
            Self::MediaNet => "󰕾",
            Self::System => "󰨇",
            Self::Processes => "󰒓",
            Self::Toolbox => "󰦬",
        }
    }

    pub fn icon_for(self, icons: &IconSet) -> &'static str {
        match self {
            Self::Overview => icons.tab_overview,
            Self::Hardware => icons.tab_hardware,
            Self::MediaNet => icons.tab_media_net,
            Self::System => icons.tab_system,
            Self::Processes => icons.tab_processes,
            Self::Toolbox => icons.tab_toolbox,
        }
    }
}

/// Shared keycap hint bar builder for consistent panel footers.
pub fn hint_spans<'a>(items: &[(&'a str, &'a str)], palette: &ThemePalette) -> Line<'a> {
    let mut spans = Vec::with_capacity(items.len() * 3 + 2);
    spans.push(Span::raw(" "));
    for (idx, (key, desc)) in items.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(*key, palette.keycap_style()));
        spans.push(Span::styled(format!(" {}", desc), palette.dim_style()));
    }
    spans.push(Span::raw(" "));
    Line::from(spans)
}

/// Which fan curve is selected for display/editing
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FanCurveTarget {
    #[default]
    Cpu,
    Gpu,
}

impl FanCurveTarget {
    pub fn toggle(self) -> Self {
        match self {
            Self::Cpu => Self::Gpu,
            Self::Gpu => Self::Cpu,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
        }
    }
}

/// Clickable layout areas populated during render for mouse interaction
#[derive(Debug, Clone, Default)]
pub struct LayoutHitboxes {
    pub tab_rects: [Rect; TAB_COUNT],
    pub panel_rects: Vec<Rect>,
    pub header_area: Rect,
    pub content_area: Rect,
    pub font_chip_rect: Rect,
    pub cmd_chip_rect: Rect,
    pub fan_graph_rect: Rect,
    pub battery_blade_rect: Rect,
    pub overview_mode_chip_rect: Rect,
    pub hw_sensor_mode_chip_rect: Rect,
    pub sys_mem_mode_chip_rect: Rect,
    pub sys_mem_scale_chip_rect: Rect,
    pub sys_net_iface_chip_rect: Rect,
    pub audio_mode_chip_rect: Rect,
    pub audio_sub_chip_rect: Rect,
    pub audio_mpris_prev_rect: Rect,
    pub audio_mpris_play_rect: Rect,
    pub audio_mpris_next_rect: Rect,
    pub audio_mpris_player_rect: Rect,
    pub audio_mpris_bar_rect: Rect,
    pub audio_sink_mute_rect: Rect,
    pub audio_sink_bar_rect: Rect,
    pub audio_source_mute_rect: Rect,
    pub audio_source_bar_rect: Rect,
    pub audio_dev_toggle_rect: Rect,
    pub audio_stream_rects: Vec<(Rect, Rect, usize)>,
    pub audio_device_rects: Vec<(Rect, usize)>,
    pub wifi_mode_chip_rect: Rect,
    pub wifi_sub_chip_rect: Rect,
    pub wifi_filter_chip_rect: Rect,
    pub wifi_sort_chip_rect: Rect,
    pub wifi_scan_chip_rect: Rect,
    pub wifi_radio_rect: Rect,
    pub wifi_row_rects: Vec<(Rect, usize)>,
    pub storage_mode_chip_rect: Rect,
    pub storage_sub_chip_rect: Rect,
    pub storage_dev_chip_rect: Rect,
    pub storage_sort_chip_rect: Rect,
    pub storage_refresh_chip_rect: Rect,
    pub storage_row_rects: Vec<(Rect, usize)>,
    pub diag_fix_rect: Rect,
    pub diag_dismiss_rect: Rect,
}

/// Toast notification state
#[derive(Debug, Clone)]
pub struct ToastView<'a> {
    pub message: &'a str,
    pub is_error: bool,
    pub remaining_ratio: f32,
}

// =============================================================================
// Command Palette Registry & Fuzzy Filter
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandEntry {
    pub id: &'static str,
    pub category: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

pub const COMMANDS: &[CommandEntry] = &[
    CommandEntry {
        id: "profile_quiet",
        category: "POWER",
        label: "Set Power Profile: Quiet",
        hint: "Silent / LowPower",
    },
    CommandEntry {
        id: "profile_balanced",
        category: "POWER",
        label: "Set Power Profile: Balanced",
        hint: "Adaptive efficiency",
    },
    CommandEntry {
        id: "profile_performance",
        category: "POWER",
        label: "Set Power Profile: Performance",
        hint: "Maximum TDP & fans",
    },
    CommandEntry {
        id: "bat_oneshot",
        category: "BATTERY",
        label: "One-Shot 100% Charge",
        hint: "Charge to 100% once",
    },
    CommandEntry {
        id: "bat_limit_80",
        category: "BATTERY",
        label: "Battery Charge Limit: 80%",
        hint: "Longevity mode",
    },
    CommandEntry {
        id: "bat_limit_60",
        category: "BATTERY",
        label: "Battery Charge Limit: 60%",
        hint: "AC desk mode",
    },
    CommandEntry {
        id: "bat_limit_100",
        category: "BATTERY",
        label: "Battery Charge Limit: 100%",
        hint: "Full travel charge",
    },
    CommandEntry {
        id: "bright_up",
        category: "LIGHT",
        label: "Display Brightness +10%",
        hint: "Increase backlight",
    },
    CommandEntry {
        id: "bright_down",
        category: "LIGHT",
        label: "Display Brightness -10%",
        hint: "Decrease backlight",
    },
    CommandEntry {
        id: "kbd_cycle",
        category: "LIGHT",
        label: "Cycle Keyboard Backlight",
        hint: "Off / Low / Med / High",
    },
    CommandEntry {
        id: "audio_mute",
        category: "AUDIO",
        label: "Toggle Speaker Mute",
        hint: "PipeWire sink mute",
    },
    CommandEntry {
        id: "mic_mute",
        category: "AUDIO",
        label: "Toggle Microphone Mute",
        hint: "PipeWire source mute",
    },
    CommandEntry {
        id: "wifi_rescan",
        category: "NET",
        label: "Rescan Wi-Fi Networks",
        hint: "nmcli dev wifi rescan",
    },
    CommandEntry {
        id: "wifi_toggle",
        category: "NET",
        label: "Toggle Wi-Fi Radio",
        hint: "Enable / disable Wi-Fi",
    },
    CommandEntry {
        id: "bt_toggle",
        category: "BT",
        label: "Toggle Bluetooth Power",
        hint: "Power adapter on / off",
    },
    CommandEntry {
        id: "fx_cycle",
        category: "VFX",
        label: "Cycle Ambient FX Mode",
        hint: "Sakura / Rain / Embers / Off",
    },
    CommandEntry {
        id: "font_studio",
        category: "FONT",
        label: "Open Nerd Font Studio",
        hint: "Switch terminal Nerd Font & size",
    },
    CommandEntry {
        id: "font_size_up",
        category: "FONT",
        label: "Terminal Font Size +0.5pt",
        hint: "Increase active terminal font size",
    },
    CommandEntry {
        id: "font_size_down",
        category: "FONT",
        label: "Terminal Font Size -0.5pt",
        hint: "Decrease active terminal font size",
    },
    CommandEntry {
        id: "glyph_cycle",
        category: "UI",
        label: "Cycle Glyph Pack (Nerd / Unicode / ASCII)",
        hint: "Switch TUI icon mode",
    },
    CommandEntry {
        id: "header_style_cycle",
        category: "UI",
        label: "Cycle Header Logo Style",
        hint: "Cyber / Katana / Minimal",
    },
    CommandEntry {
        id: "density_toggle",
        category: "UI",
        label: "Toggle Compact / Spacious Density",
        hint: "Adjust header & grid spacing",
    },
    CommandEntry {
        id: "theme_cycle",
        category: "THEME",
        label: "Cycle Color Theme",
        hint: "Ronin / Hachi / Tokyo / Catppuccin / ...",
    },
    CommandEntry {
        id: "theme_ronin",
        category: "THEME",
        label: "Set Theme: Ronin",
        hint: "Void black, cyan & sakura",
    },
    CommandEntry {
        id: "theme_golden_hachi",
        category: "THEME",
        label: "Set Theme: Golden Hachi",
        hint: "Amber gold & warm obsidian",
    },
    CommandEntry {
        id: "theme_sakura_dusk",
        category: "THEME",
        label: "Set Theme: Sakura Dusk",
        hint: "Twilight plum & rose pink",
    },
    CommandEntry {
        id: "theme_emerald_matrix",
        category: "THEME",
        label: "Set Theme: Emerald Matrix",
        hint: "Deep jade & phosphor mint",
    },
    CommandEntry {
        id: "theme_tokyo_night",
        category: "THEME",
        label: "Set Theme: Tokyo Night",
        hint: "Indigo twilight & electric blue",
    },
    CommandEntry {
        id: "theme_catppuccin",
        category: "THEME",
        label: "Set Theme: Catppuccin Mocha",
        hint: "Mocha slate, sapphire & mauve",
    },
    CommandEntry {
        id: "theme_kanagawa",
        category: "THEME",
        label: "Set Theme: Kanagawa",
        hint: "Sumi ink, wave blue & lotus",
    },
    CommandEntry {
        id: "theme_native",
        category: "THEME",
        label: "Set Theme: Native ANSI-16",
        hint: "Inherits terminal / pywal / matugen",
    },
    CommandEntry {
        id: "transparent_toggle",
        category: "THEME",
        label: "Toggle Transparent Background",
        hint: "Color::Reset glass canvas (T)",
    },
    CommandEntry {
        id: "themes_reload",
        category: "THEME",
        label: "Reload Custom TOML Themes",
        hint: "Scan ~/.config/hachi/themes/*.toml",
    },
    CommandEntry {
        id: "perf_hud_toggle",
        category: "UI",
        label: "Toggle Render Perf HUD",
        hint: "Show FPS / frame time / idle mode",
    },
    CommandEntry {
        id: "demo_stress",
        category: "DEMO",
        label: "Demo: Trigger Thermal Stress Spike",
        hint: "Simulate 12s high-load ramp (X)",
    },
    CommandEntry {
        id: "motion_toggle",
        category: "VFX",
        label: "Toggle Reduced Motion",
        hint: "Snap vs smooth springs",
    },
    CommandEntry {
        id: "refresh_all",
        category: "SYS",
        label: "Refresh All Hardware & CLI",
        hint: "Re-poll all backends",
    },
    CommandEntry {
        id: "tab_processes",
        category: "PROC",
        label: "Open Processes Monitor (btop)",
        hint: "Switch to Tab 5",
    },
    CommandEntry {
        id: "proc_tree",
        category: "PROC",
        label: "Processes: Toggle Tree Mode",
        hint: "Hierarchical process view",
    },
    CommandEntry {
        id: "proc_pause",
        category: "PROC",
        label: "Processes: Pause / Resume Sampling",
        hint: "Freeze live PID table",
    },
    CommandEntry {
        id: "proc_filter",
        category: "PROC",
        label: "Processes: Filter Processes",
        hint: "Search PID/Name/Cmd/!Neg",
    },
    CommandEntry {
        id: "tab_toolbox",
        category: "TOOLS",
        label: "Open Toolbox (fastfetch & diagnostics)",
        hint: "Switch to Tab 6",
    },
    CommandEntry {
        id: "fastfetch_refresh",
        category: "TOOLS",
        label: "Re-run fastfetch",
        hint: "System info snapshot",
    },
    CommandEntry {
        id: "updates_check",
        category: "TOOLS",
        label: "Check for Package Updates",
        hint: "dnf / pacman / apt / flatpak",
    },
    CommandEntry {
        id: "net_ping",
        category: "NET",
        label: "Network Ping Test (LAN + WAN)",
        hint: "ping gateway & 1.1.1.1",
    },
    CommandEntry {
        id: "journal_toggle",
        category: "TOOLS",
        label: "Health: Toggle Journal Warnings",
        hint: "errors <-> warnings+errors",
    },
    CommandEntry {
        id: "zoom_toggle",
        category: "UI",
        label: "Toggle Panel Focus Zoom",
        hint: "Maximize focused panel (z)",
    },
    CommandEntry {
        id: "zen_toggle",
        category: "UI",
        label: "Toggle Zen Mini-HUD Mode",
        hint: "Collapse header to 1-line bar (Z)",
    },
    CommandEntry {
        id: "open_chassis",
        category: "HW",
        label: "Open Cybernetic Chassis Blueprint",
        hint: "Switch to Tab 2 Sensor/Chassis",
    },
    CommandEntry {
        id: "toggle_chassis_view",
        category: "HW",
        label: "Toggle Live Chassis Blueprint",
        hint: "Swap Fan Curve / Chassis HUD (v)",
    },
    CommandEntry {
        id: "aura_link_cycle",
        category: "LIGHT",
        label: "Cycle Aura RGB Link Mode",
        hint: "Manual <-> Theme-Sync <-> Thermal",
    },
    CommandEntry {
        id: "diag_cool_down",
        category: "DIAG",
        label: "Ronin Fix: Cool Down System",
        hint: "Set Balanced + enable Fan Curve",
    },
    CommandEntry {
        id: "diag_open_dgpu",
        category: "GPU",
        label: "Ronin Fix: Inspect dGPU Wake Culprits",
        hint: "Jump to Tab 2 GPU panel",
    },
    CommandEntry {
        id: "diag_guard_80",
        category: "BATTERY",
        label: "Ronin Fix: Set 80% Charge Guard",
        hint: "Extend lithium cell lifespan",
    },
    CommandEntry {
        id: "diag_open_health",
        category: "TOOLS",
        label: "Ronin Fix: Inspect Failed Systemd Units",
        hint: "Jump to Tab 6 Health panel",
    },
    CommandEntry {
        id: "diag_open_storage",
        category: "TOOLS",
        label: "Ronin Fix: Inspect Full Filesystems",
        hint: "Jump to Tab 6 Storage panel",
    },
    CommandEntry {
        id: "diag_reset",
        category: "DIAG",
        label: "Re-evaluate & Show Diagnostics Banner",
        hint: "Restore dismissed Ronin banner",
    },
    CommandEntry {
        id: "export_md",
        category: "SYS",
        label: "Export Markdown Diagnostic Report",
        hint: "Save ~/.local/state/hachi/hachi-diag-*.md",
    },
    CommandEntry {
        id: "export_json",
        category: "SYS",
        label: "Export JSON Diagnostic Snapshot",
        hint: "Save ~/.local/state/hachi/hachi-diag-*.json",
    },
    CommandEntry {
        id: "copy_status",
        category: "SYS",
        label: "Copy System Summary to Clipboard (OSC 52)",
        hint: "Terminal clipboard transfer",
    },
    CommandEntry {
        id: "which_key_open",
        category: "UI",
        label: "Open Leader Which-Key Drawer",
        hint: "Press Space anytime",
    },
    CommandEntry {
        id: "mem_net_mode_cycle",
        category: "SYS",
        label: "Cycle Memory/Power/Net Scope Mode",
        hint: "Net Mirror / Power+RAM / Tri-Sync (v)",
    },
    CommandEntry {
        id: "mem_net_scale_toggle",
        category: "NET",
        label: "Toggle Network Scope Log / Linear Scale",
        hint: "Symlog vs Linear auto-scaling (g)",
    },
    CommandEntry {
        id: "net_iface_cycle",
        category: "NET",
        label: "Cycle Monitored Network Interface",
        hint: "Auto / wlo1 / enp* (i)",
    },
    CommandEntry {
        id: "wifi_mode_cycle",
        category: "NET",
        label: "Cycle Wi-Fi Scope (RF Spectrum / Net / Radar)",
        hint: "Tab 3 Panel 2 visualizer (v)",
    },
    CommandEntry {
        id: "wifi_disconnect",
        category: "NET",
        label: "Disconnect Active Wi-Fi Connection",
        hint: "nmcli con down (x)",
    },
    CommandEntry {
        id: "audio_viz_mode_cycle",
        category: "MEDIA",
        label: "Cycle Audio Scope (Spectrum / Oscilloscope / Waterfall)",
        hint: "Tab 3 Panel 1 visualizer (v)",
    },
    CommandEntry {
        id: "audio_viz_style_toggle",
        category: "MEDIA",
        label: "Toggle Audio Visualizer Sub-Style",
        hint: "Mirror/LED, Time/Phase, Heat/Ridge (b)",
    },
    CommandEntry {
        id: "audio_devices_toggle",
        category: "MEDIA",
        label: "Switch Audio Device Matrix (Output / Input)",
        hint: "Toggle Output Sinks <-> Input Mics (i)",
    },
    CommandEntry {
        id: "audio_unity_gain",
        category: "MEDIA",
        label: "Reset Selected Audio Fader to 100% (0.0 dB)",
        hint: "Snap Output, Mic, or Stream to unity gain (0)",
    },
    CommandEntry {
        id: "storage_mode_cycle",
        category: "DISK",
        label: "Cycle Storage Scope (Read/Write / IOPS / Map)",
        hint: "Tab 6 Panel 2 visualizer (v)",
    },
    CommandEntry {
        id: "storage_scale_toggle",
        category: "DISK",
        label: "Toggle Storage Scope Log / Linear Scale",
        hint: "Symlog vs Linear auto-scaling (b)",
    },
    CommandEntry {
        id: "storage_dev_cycle",
        category: "DISK",
        label: "Cycle Monitored Block Device (ALL / nvme*)",
        hint: "Switch physical drive telemetry (i)",
    },
    CommandEntry {
        id: "storage_refresh",
        category: "DISK",
        label: "Refresh Storage Filesystems (df)",
        hint: "Re-poll mounted partitions & usage (R)",
    },
];

/// Case-insensitive fuzzy/subsequence + substring filter for Command Palette
pub(crate) fn filter_commands(query: &str) -> Vec<&'static CommandEntry> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return COMMANDS.iter().collect();
    }

    let mut scored: Vec<(i32, &'static CommandEntry)> = COMMANDS
        .iter()
        .filter_map(|cmd| {
            let hay = format!("{} {} {}", cmd.category, cmd.label, cmd.hint).to_ascii_lowercase();
            if hay.contains(&q) {
                let bonus = if cmd.label.to_ascii_lowercase().starts_with(&q) {
                    100
                } else {
                    50
                };
                Some((bonus, cmd))
            } else if is_subsequence(&q, &hay) {
                Some((10, cmd))
            } else {
                None
            }
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().map(|(_, c)| c).collect()
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut n_chars = needle.chars();
    let Some(mut cur) = n_chars.next() else {
        return true;
    };
    for hc in haystack.chars() {
        if hc == cur {
            if let Some(next_c) = n_chars.next() {
                cur = next_c;
            } else {
                return true;
            }
        }
    }
    false
}

// =============================================================================
// Shared Panel Container Helper
// =============================================================================

#[allow(clippy::too_many_arguments)]
pub fn render_panel_block(
    buf: &mut Buffer,
    area: Rect,
    title: &str,
    bottom_right: Option<Line<'_>>,
    focused: bool,
    editing: bool,
    phase_secs: f32,
    reduced_motion: bool,
    palette: &ThemePalette,
) -> Rect {
    if area.width < 2 || area.height < 2 {
        return Rect::ZERO;
    }

    let bg_color = palette.panel_bg(focused, editing);

    buf.set_style(area, Style::default().bg(bg_color));

    let border_style = palette.border_style(focused, editing, phase_secs, reduced_motion);
    let border_type = if editing {
        BorderType::Double
    } else {
        BorderType::Rounded
    };

    let (title_prefix, title_style) = if editing {
        (
            "✎ ",
            Style::default()
                .fg(palette.secondary)
                .add_modifier(Modifier::BOLD),
        )
    } else if focused {
        (
            "▸ ",
            Style::default()
                .fg(palette.primary)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        (
            "",
            Style::default()
                .fg(palette.text_dim)
                .add_modifier(Modifier::BOLD),
        )
    };

    let mut block = Block::default()
        .title(Span::styled(
            format!(" {}{} ", title_prefix, title),
            title_style,
        ))
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .style(Style::default().bg(bg_color));

    if let Some(br) = bottom_right {
        block = block.title_bottom(br.right_aligned());
    }

    let inner = block.inner(area);
    block.render(area, buf);
    inner
}

// =============================================================================
// Persistent Header + Interactive 6-Tab Bar + Live Mini HUD
// =============================================================================

pub struct HeaderBar<'a> {
    pub active_tab: ActiveTab,
    pub hardware: &'a HardwareState,
    pub telemetry: &'a TelemetrySnapshot,
    pub tools: &'a ToolsState,
    pub phase_secs: f32,
    pub rotor_angle: f32,
    pub reduced_motion: bool,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
    pub logo_style: HeaderLogoStyle,
    pub density: UiDensity,
    pub active_font: &'a str,
    pub active_font_size: f32,
    pub zen_mode: bool,
}

impl HeaderBar<'_> {
    pub fn render_with_hitboxes(self, area: Rect, buf: &mut Buffer, hitboxes: &mut LayoutHitboxes) {
        if area.width < 20 || area.height == 0 {
            return;
        }

        buf.set_style(area, Style::default().bg(self.palette.bg));

        if self.zen_mode || area.height < 2 {
            self.render_tabs(area, buf, hitboxes);
            return;
        }

        let top_height = area.height.saturating_sub(1);
        let top_area = Rect::new(area.x, area.y, area.width, top_height);
        let tab_area = Rect::new(area.x, area.y + top_height, area.width, 1);

        let use_cyber = self.density == UiDensity::Spacious
            && self.logo_style == HeaderLogoStyle::Cyber
            && top_height >= 6
            && area.width >= 82;
        let use_katana = !use_cyber
            && self.density == UiDensity::Spacious
            && self.logo_style != HeaderLogoStyle::Minimal
            && top_height >= 4
            && area.width >= 74;

        if use_cyber {
            let content_h = 5u16.min(top_height);
            let logo_x = top_area.x + 3;
            let logo_w = 36u16.min(top_area.width.saturating_sub(3));
            let logo_area = Rect::new(logo_x, top_area.y, logo_w, content_h);
            render_animated_header_logo(
                buf,
                logo_area,
                self.phase_secs,
                self.palette,
                self.reduced_motion,
            );

            let sep_x = logo_x + 38;
            if top_area.right() > sep_x + 2 {
                for row in 0..content_h {
                    buf.set_string(sep_x, top_area.y + row, "│", self.palette.divider_style());
                }
            }

            let hud_x = sep_x + 2;
            if top_area.right() > hud_x + 18 {
                let hud_w = top_area.right().saturating_sub(hud_x + 2);
                self.render_hud_pills(Rect::new(hud_x, top_area.y, hud_w, 4.min(content_h)), buf);
            }

            if top_height >= 6 {
                let rule = "─".repeat(top_area.width as usize);
                buf.set_string(
                    top_area.x,
                    top_area.y + 5,
                    rule,
                    self.palette.divider_style(),
                );
            }
        } else if use_katana {
            let content_h = 3u16.min(top_height);
            let logo_x = top_area.x + 2;
            let logo_w = 34u16.min(top_area.width.saturating_sub(2));
            render_katana_header_logo(
                buf,
                Rect::new(logo_x, top_area.y, logo_w, content_h),
                self.phase_secs,
                self.palette,
                self.reduced_motion,
                self.icons.mode,
            );

            let sep_x = logo_x + 36;
            if top_area.right() > sep_x + 2 {
                for row in 0..content_h {
                    buf.set_string(sep_x, top_area.y + row, "│", self.palette.divider_style());
                }
            }

            let hud_x = sep_x + 2;
            if top_area.right() > hud_x + 18 {
                let hud_w = top_area.right().saturating_sub(hud_x + 2);
                self.render_hud_pills(Rect::new(hud_x, top_area.y, hud_w, content_h), buf);
            }

            if top_height >= 4 {
                let rule = "─".repeat(top_area.width as usize);
                buf.set_string(
                    top_area.x,
                    top_area.y + 3,
                    rule,
                    self.palette.divider_style(),
                );
            }
        } else {
            let (left_wing, right_wing) =
                bee_badge_for_mode(self.phase_secs, self.reduced_motion, self.icons.mode);
            let prof_color = self.palette.profile_color(self.hardware.power_profile);
            let logo = Line::from(vec![
                Span::styled(
                    format!("{left_wing}{}{right_wing} ", self.icons.bee),
                    Style::default()
                        .fg(self.palette.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    "HACHI",
                    Style::default()
                        .fg(self.palette.primary)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw("  "),
                Span::styled(
                    format!(" {} ", self.hardware.power_profile.as_str().to_uppercase()),
                    self.palette.badge_style(prof_color),
                ),
            ]);
            let logo_y = top_area.y;
            buf.set_line(
                top_area.x + 2,
                logo_y,
                &logo,
                top_area.width.saturating_sub(4),
            );
            if top_area.width >= 50 {
                let temp_txt = self
                    .telemetry
                    .cpu_temp_c
                    .map(|t| format!("{:.0}°C", t))
                    .unwrap_or_else(|| "--°C".into());
                let bat_pct = if self.telemetry.battery.present {
                    self.telemetry.battery.capacity_pct
                } else {
                    self.hardware.charge_limit
                };
                let right_hud = Line::from(vec![
                    Span::styled("CPU ", self.palette.dim_style()),
                    Span::styled(
                        format!("{:.0}% ", self.telemetry.cpu_usage_pct),
                        self.palette.text_style().add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        temp_txt,
                        Style::default()
                            .fg(self
                                .palette
                                .temp_color(self.telemetry.cpu_temp_c.unwrap_or(50.0)))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(" │ ", self.palette.divider_style()),
                    Span::styled("FAN ", self.palette.dim_style()),
                    Span::styled(
                        format!("{} ", self.telemetry.primary_fan_rpm),
                        Style::default().fg(self.palette.primary),
                    ),
                    Span::styled("│ ", self.palette.divider_style()),
                    Span::styled("BAT ", self.palette.dim_style()),
                    Span::styled(
                        format!("{}% ", bat_pct),
                        Style::default().fg(self.palette.success),
                    ),
                ]);
                let rw = right_hud.width() as u16;
                if top_area.width > rw + 28 {
                    let rx = top_area.right().saturating_sub(rw + 1);
                    buf.set_line(rx, logo_y, &right_hud, rw);
                }
            }
            if top_height >= 2 {
                let rule = "─".repeat(top_area.width as usize);
                buf.set_string(
                    top_area.x,
                    top_area.y + 1,
                    rule,
                    self.palette.divider_style(),
                );
            }
        }

        // Bottom row: 6 interactive tab buttons + clickable Font & Palette chips
        self.render_tabs(tab_area, buf, hitboxes);
    }

    fn render_hud_pills(&self, area: Rect, buf: &mut Buffer) {
        let (lw, rw) = bee_badge_for_mode(self.phase_secs, self.reduced_motion, self.icons.mode);
        let model = if self.telemetry.product_name.is_empty() {
            match self.hardware.backend {
                HardwareBackend::GenericLinux | HardwareBackend::Offline => "Linux Control Center",
                HardwareBackend::AsusDbus | HardwareBackend::Demo => "ASUS Control Center",
            }
        } else {
            &self.telemetry.product_name
        };
        let prof_color = self.palette.profile_color(self.hardware.power_profile);

        // Row 0: Machine identity & active profile pill
        if area.height >= 1 {
            let max_model = (area.width as usize).saturating_sub(28);
            let mut row0_spans = vec![
                Span::styled(
                    format!("{lw}{}{rw} ", self.icons.bee),
                    Style::default()
                        .fg(self.palette.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    truncate_chars(model, max_model),
                    self.palette.text_style().add_modifier(Modifier::BOLD),
                ),
                Span::raw("  "),
                Span::styled(
                    format!(" {} ", self.hardware.power_profile.as_str().to_uppercase()),
                    self.palette.badge_style(prof_color),
                ),
            ];
            if self.hardware.backend == HardwareBackend::Demo {
                row0_spans.push(Span::raw(" "));
                row0_spans.push(Span::styled(
                    " DEMO ",
                    self.palette.badge_style(self.palette.accent),
                ));
            }
            let line0 = Line::from(row0_spans);
            buf.set_line(area.x, area.y, &line0, area.width);
        }

        // Row 1: Live CPU Temp, Load, and Spinning Fan Rotor
        if area.height >= 2 {
            let temp_c = self.telemetry.cpu_temp_c.unwrap_or(0.0);
            let temp_color = self.palette.temp_color(temp_c);
            let rotor = if self.reduced_motion {
                self.icons.active_dot
            } else {
                rotor_glyph(self.rotor_angle)
            };
            let rpm_color = if self.telemetry.primary_fan_rpm > 0 {
                self.palette.primary
            } else {
                self.palette.text_dim
            };

            let line1 = Line::from(vec![
                Span::styled("CPU ", self.palette.dim_style()),
                Span::styled(
                    format!("{:>3.0}%", self.telemetry.cpu_usage_pct),
                    self.palette.text_style().add_modifier(Modifier::BOLD),
                ),
                Span::styled(" · ", self.palette.dim_style()),
                Span::styled(
                    if temp_c > 0.0 {
                        format!("{:>3.0}°C", temp_c)
                    } else {
                        " --°C".into()
                    },
                    Style::default().fg(temp_color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" │ ", self.palette.divider_style()),
                Span::styled("FAN ", self.palette.dim_style()),
                Span::styled(
                    format!("{} {} RPM", rotor, self.telemetry.primary_fan_rpm),
                    Style::default().fg(rpm_color).add_modifier(Modifier::BOLD),
                ),
            ]);
            buf.set_line(area.x, area.y + 1, &line1, area.width);
        }

        // Row 2: Battery, Audio Vol, Wi-Fi SSID
        if area.height >= 3 {
            let bat = &self.telemetry.battery;
            let bat_pct = if bat.present {
                bat.capacity_pct
            } else {
                self.hardware.charge_limit
            };
            let ac_badge = if bat.ac_online {
                format!("{}AC", self.icons.bolt)
            } else {
                "BAT".into()
            };
            let vol_str = if !self.tools.available.wpctl {
                "N/A".into()
            } else if self.tools.audio.sink_muted {
                "MUTE".into()
            } else {
                format!("{}%", self.tools.audio.sink_volume)
            };
            let ssid = self.tools.wifi.active_ssid.as_deref().unwrap_or(
                if self.tools.wifi.radio_enabled {
                    "Disconnected"
                } else {
                    "Off"
                },
            );

            let line2 = Line::from(vec![
                Span::styled("PWR ", self.palette.dim_style()),
                Span::styled(
                    format!("{:>3}% ", bat_pct),
                    Style::default()
                        .fg(self.palette.success)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{:<3}", ac_badge),
                    Style::default().fg(self.palette.accent),
                ),
                Span::styled(" │ ", self.palette.divider_style()),
                Span::styled("VOL ", self.palette.dim_style()),
                Span::styled(format!("{:<4}", vol_str), self.palette.text_style()),
                Span::styled(" │ ", self.palette.divider_style()),
                Span::styled("NET ", self.palette.dim_style()),
                Span::styled(
                    truncate_chars(ssid, 16),
                    Style::default().fg(self.palette.primary),
                ),
            ]);
            buf.set_line(area.x, area.y + 2, &line2, area.width);
        }

        // Row 3: Memory + Tuned + Active Font
        if area.height >= 4 {
            let mem_txt = if self.telemetry.mem_total_mb > 0 {
                format!(
                    "{:.1}/{:.1} GiB",
                    self.telemetry.mem_used_mb as f32 / 1024.0,
                    self.telemetry.mem_total_mb as f32 / 1024.0
                )
            } else {
                "--".into()
            };
            let tuned_txt = if self.tools.tuned.active_profile.is_empty() {
                "-"
            } else {
                &self.tools.tuned.active_profile
            };
            let line3 = Line::from(vec![
                Span::styled("RAM ", self.palette.dim_style()),
                Span::styled(format!("{:<11}", mem_txt), self.palette.text_style()),
                Span::styled(" │ ", self.palette.divider_style()),
                Span::styled("TUNED ", self.palette.dim_style()),
                Span::styled(
                    truncate_chars(tuned_txt, 18),
                    Style::default().fg(self.palette.secondary),
                ),
            ]);
            buf.set_line(area.x, area.y + 3, &line3, area.width);
        }
    }

    fn render_tabs(&self, area: Rect, buf: &mut Buffer, hitboxes: &mut LayoutHitboxes) {
        buf.set_style(area, Style::default().bg(self.palette.surface));

        let compact_tabs = area.width < 116;
        let mut x = area.x + if compact_tabs { 1 } else { 2 };

        for (idx, tab) in ActiveTab::all().iter().enumerate() {
            if idx > 0 {
                if x < area.right() {
                    buf.set_string(x, area.y, "│", self.palette.divider_style());
                    x += 1;
                } else {
                    hitboxes.tab_rects[idx] = Rect::ZERO;
                    continue;
                }
            }

            let is_active = *tab == self.active_tab;
            let num_txt = format!(" {}", idx + 1);
            let label_txt = if compact_tabs {
                format!(" {} ", tab.short_label())
            } else {
                format!(" {} {} ", tab.icon_for(self.icons), tab.label())
            };
            let w = (num_txt.chars().count() + label_txt.chars().count()) as u16;
            if x >= area.right() {
                hitboxes.tab_rects[idx] = Rect::ZERO;
                continue;
            }
            let avail_w = w.min(area.right().saturating_sub(x));
            let rect = Rect::new(x, area.y, avail_w, 1);
            hitboxes.tab_rects[idx] = rect;

            if is_active {
                let bg = self.palette.primary;
                let full_text = format!("{}{}", num_txt, label_txt);
                buf.set_string(
                    x,
                    area.y,
                    truncate_chars(&full_text, avail_w as usize),
                    self.palette.inverted_pill_style(bg),
                );
            } else {
                let line = Line::from(vec![
                    Span::styled(
                        num_txt,
                        Style::default()
                            .fg(self.palette.accent)
                            .bg(self.palette.surface),
                    ),
                    Span::styled(
                        label_txt,
                        Style::default()
                            .fg(self.palette.text_dim)
                            .bg(self.palette.surface),
                    ),
                ]);
                buf.set_line(x, area.y, &line, avail_w);
            }
            x += avail_w;
        }

        // Right-aligned clickable chips: [f] Font + [:] Cmd
        hitboxes.font_chip_rect = Rect::ZERO;
        hitboxes.cmd_chip_rect = Rect::ZERO;

        let cmd_w = 6u16;
        let font_chip_label = format!(" {} ", truncate_chars(self.active_font, 12));
        let font_chip_w = (1 + font_chip_label.chars().count()) as u16;

        let mut right_edge = area.right().saturating_sub(1);
        if right_edge > x + cmd_w + 2 {
            let cx = right_edge.saturating_sub(cmd_w);
            let c_line = Line::from(vec![
                Span::styled(":", self.palette.keycap_style()),
                Span::styled(
                    " Cmd ",
                    Style::default()
                        .fg(self.palette.text_dim)
                        .bg(self.palette.surface),
                ),
            ]);
            buf.set_line(cx, area.y, &c_line, cmd_w);
            hitboxes.cmd_chip_rect = Rect::new(cx, area.y, cmd_w, 1);
            right_edge = cx.saturating_sub(1);
        }

        if right_edge > x + font_chip_w + 2 {
            let fx = right_edge.saturating_sub(font_chip_w);
            let f_line = Line::from(vec![
                Span::styled("f", self.palette.keycap_style()),
                Span::styled(
                    font_chip_label,
                    Style::default()
                        .fg(self.palette.text)
                        .bg(self.palette.surface),
                ),
            ]);
            buf.set_line(fx, area.y, &f_line, font_chip_w);
            hitboxes.font_chip_rect = Rect::new(fx, area.y, font_chip_w, 1);
            right_edge = fx.saturating_sub(1);
        }

        if self.zen_mode && right_edge > x + 22 {
            let temp_txt = self
                .telemetry
                .cpu_temp_c
                .map(|t| format!("{:.0}°", t))
                .unwrap_or_else(|| "--°".into());
            let bat_pct = if self.telemetry.battery.present {
                self.telemetry.battery.capacity_pct
            } else {
                self.hardware.charge_limit
            };
            let zen_hud = Line::from(vec![
                Span::styled(
                    format!(" {} ", self.hardware.power_profile.as_str().to_uppercase()),
                    self.palette
                        .badge_style(self.palette.profile_color(self.hardware.power_profile)),
                ),
                Span::styled(
                    format!(" CPU {:.0}% {} ", self.telemetry.cpu_usage_pct, temp_txt),
                    Style::default()
                        .fg(self
                            .palette
                            .temp_color(self.telemetry.cpu_temp_c.unwrap_or(50.0)))
                        .bg(self.palette.surface),
                ),
                Span::styled(
                    format!("· {}RPM · {}% ", self.telemetry.primary_fan_rpm, bat_pct),
                    Style::default()
                        .fg(self.palette.text_dim)
                        .bg(self.palette.surface),
                ),
            ]);
            let zw = zen_hud.width() as u16;
            if right_edge > x + zw + 2 {
                let zx = right_edge.saturating_sub(zw);
                buf.set_line(zx, area.y, &zen_hud, zw);
            }
        }
    }
}

// =============================================================================
// Overview Tab Widgets (PowerProfileSelector, BatteryKatana, FanCurveGraph)
// =============================================================================

/// Power profile selector widget with AC/Battery auto-profile indicators
pub struct PowerProfileSelector<'a> {
    current: PowerProfile,
    ac_profile: PowerProfile,
    battery_profile: PowerProfile,
    selected: usize,
    focused: bool,
    tuned_name: &'a str,
    phase_secs: f32,
    reduced_motion: bool,
    palette: &'a ThemePalette,
    icons: IconSet,
}

impl<'a> PowerProfileSelector<'a> {
    pub fn new(current: PowerProfile, palette: &'a ThemePalette) -> Self {
        Self {
            current,
            ac_profile: current,
            battery_profile: PowerProfile::Quiet,
            selected: current.to_u8() as usize,
            focused: false,
            tuned_name: "",
            phase_secs: 0.0,
            reduced_motion: false,
            palette,
            icons: IconSet::nerd(),
        }
    }

    pub fn icons(mut self, icons: IconSet) -> Self {
        self.icons = icons;
        self
    }

    pub fn selected(mut self, selected: usize) -> Self {
        self.selected = selected;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn auto_profiles(mut self, ac: PowerProfile, bat: PowerProfile) -> Self {
        self.ac_profile = ac;
        self.battery_profile = bat;
        self
    }

    pub fn tuned_name(mut self, name: &'a str) -> Self {
        self.tuned_name = name;
        self
    }

    pub fn phase(mut self, phase_secs: f32, reduced_motion: bool) -> Self {
        self.phase_secs = phase_secs;
        self.reduced_motion = reduced_motion;
        self
    }
}

impl Widget for PowerProfileSelector<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let bottom_hint = self
            .focused
            .then(|| hint_spans(&[("Enter", "Set"), ("a/b", "AC/Bat")], self.palette));

        let title = format!("¹ {} Power Profile", self.icons.power);
        let inner = render_panel_block(
            buf,
            area,
            &title,
            bottom_hint,
            self.focused,
            false,
            self.phase_secs,
            self.reduced_motion,
            self.palette,
        );

        if inner.height < 3 || inner.width < 18 {
            return;
        }

        let bar_3 = if self.icons.mode == crate::ui::icons::GlyphMode::Ascii {
            "==="
        } else {
            "▪▪▪"
        };
        let bar_5 = if self.icons.mode == crate::ui::icons::GlyphMode::Ascii {
            "====="
        } else {
            "▪▪▪▪▪"
        };
        let bar_7 = if self.icons.mode == crate::ui::icons::GlyphMode::Ascii {
            "======="
        } else {
            "▪▪▪▪▪▪▪"
        };

        let profiles = [
            (
                PowerProfile::Quiet,
                self.icons.profile_quiet,
                "Quiet",
                "Silent / low power",
                bar_3,
            ),
            (
                PowerProfile::Balanced,
                self.icons.profile_balanced,
                "Balanced",
                "Adaptive efficiency",
                bar_5,
            ),
            (
                PowerProfile::Performance,
                self.icons.profile_performance,
                "Performance",
                "Maximum TDP & cooling",
                bar_7,
            ),
        ];

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(2),
                Constraint::Length(2),
                Constraint::Length(2),
                Constraint::Min(0),
            ])
            .split(inner);

        for (i, (profile, icon, name, desc, power_bar)) in profiles.iter().enumerate() {
            let is_selected = self.selected == i;
            let is_active = self.current == *profile;
            let base_col = self.palette.profile_color(*profile);
            let profile_style = Style::default().fg(base_col).add_modifier(Modifier::BOLD);

            let indicator = if is_active {
                self.icons.active_dot
            } else {
                self.icons.inactive_dot
            };
            let bracket = if is_selected && self.focused {
                self.icons.cursor
            } else if is_selected {
                "▸"
            } else {
                " "
            };

            if let Some(chunk) = chunks.get(i) {
                if is_selected && self.focused && chunk.height >= 1 {
                    buf.set_style(
                        Rect::new(chunk.x, chunk.y, chunk.width, 1),
                        self.palette.row_highlight_style(),
                    );
                }

                let mut spans = vec![
                    Span::styled(
                        format!(" {} ", bracket),
                        if is_selected {
                            self.palette.highlight_style()
                        } else {
                            self.palette.dim_style()
                        },
                    ),
                    Span::styled(
                        indicator,
                        if is_active {
                            profile_style
                        } else {
                            self.palette.dim_style()
                        },
                    ),
                    Span::styled(
                        format!(" {} {}", icon, name),
                        if is_active || is_selected {
                            profile_style
                        } else {
                            self.palette.dim_style()
                        },
                    ),
                ];

                if is_active {
                    spans.push(Span::styled(format!("  {}", power_bar), profile_style));
                    if chunk.width >= 30 {
                        spans.push(Span::raw(" "));
                        spans.push(Span::styled(" ACTIVE ", self.palette.badge_style(base_col)));
                    }
                }

                let line = Line::from(spans);
                let desc_line = Line::from(vec![
                    Span::raw("      "),
                    Span::styled(
                        *desc,
                        if is_active {
                            Style::default().fg(base_col)
                        } else {
                            self.palette.dim_style()
                        },
                    ),
                ]);

                if chunk.height >= 2 {
                    buf.set_line(chunk.x, chunk.y, &line, chunk.width);
                    buf.set_line(chunk.x, chunk.y + 1, &desc_line, chunk.width);
                } else if chunk.height == 1 {
                    buf.set_line(chunk.x, chunk.y, &line, chunk.width);
                }
            }
        }

        // Bottom AC/Battery auto-profile & tuned readout
        if let Some(footer_chunk) = chunks.get(3) {
            if footer_chunk.height >= 1 {
                let mut spans = vec![
                    Span::styled(" AC:", self.palette.dim_style()),
                    Span::styled(
                        self.ac_profile.short_str(),
                        Style::default()
                            .fg(self.palette.profile_color(self.ac_profile))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(" · Bat:", self.palette.dim_style()),
                    Span::styled(
                        self.battery_profile.short_str(),
                        Style::default()
                            .fg(self.palette.profile_color(self.battery_profile))
                            .add_modifier(Modifier::BOLD),
                    ),
                ];
                if !self.tuned_name.is_empty() && footer_chunk.width > 34 {
                    spans.push(Span::styled(" · ", self.palette.dim_style()));
                    spans.push(Span::styled(
                        truncate_chars(self.tuned_name, 14),
                        Style::default().fg(self.palette.secondary),
                    ));
                }
                buf.set_line(
                    footer_chunk.x,
                    footer_chunk.y,
                    &Line::from(spans),
                    footer_chunk.width,
                );
            }
        }
    }
}

/// Battery Katana widget - sword-shaped battery & charge-limit indicator
pub struct BatteryKatana<'a> {
    charge_limit: u8,
    limit_anim: f32,
    charge_anim: f32,
    telemetry: &'a TelemetrySnapshot,
    time_remaining: Option<&'a str>,
    focused: bool,
    editing: bool,
    phase_secs: f32,
    reduced_motion: bool,
    palette: &'a ThemePalette,
    icons: IconSet,
}

impl<'a> BatteryKatana<'a> {
    pub fn new(
        charge_limit: u8,
        telemetry: &'a TelemetrySnapshot,
        palette: &'a ThemePalette,
    ) -> Self {
        let actual = if telemetry.battery.present {
            telemetry.battery.capacity_pct as f32
        } else {
            charge_limit as f32
        };
        Self {
            charge_limit,
            limit_anim: charge_limit as f32,
            charge_anim: actual,
            telemetry,
            time_remaining: None,
            focused: false,
            editing: false,
            phase_secs: 0.0,
            reduced_motion: false,
            palette,
            icons: IconSet::nerd(),
        }
    }

    pub fn icons(mut self, icons: IconSet) -> Self {
        self.icons = icons;
        self
    }

    pub fn animated_values(mut self, charge_anim: f32, limit_anim: f32) -> Self {
        self.charge_anim = charge_anim;
        self.limit_anim = limit_anim;
        self
    }

    pub fn time_remaining(mut self, time_remaining: Option<&'a str>) -> Self {
        self.time_remaining = time_remaining;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn editing(mut self, editing: bool) -> Self {
        self.editing = editing;
        self
    }

    pub fn phase(mut self, phase_secs: f32, reduced_motion: bool) -> Self {
        self.phase_secs = phase_secs;
        self.reduced_motion = reduced_motion;
        self
    }
}

impl<'a> BatteryKatana<'a> {
    pub fn render_with_hitbox(self, area: Rect, buf: &mut Buffer, blade_hitbox: &mut Rect) {
        *blade_hitbox = Rect::ZERO;
        let bottom_hint = if self.editing {
            Some(hint_spans(
                &[("←/→", "Limit"), ("Enter", "Apply"), ("Esc", "Cancel")],
                self.palette,
            ))
        } else if self.focused {
            Some(hint_spans(
                &[("Enter", "Edit"), ("o", "100% Once")],
                self.palette,
            ))
        } else {
            None
        };

        let title = format!("² {} Battery Katana", self.icons.battery);
        let inner = render_panel_block(
            buf,
            area,
            &title,
            bottom_hint,
            self.focused,
            self.editing,
            self.phase_secs,
            self.reduced_motion,
            self.palette,
        );

        if inner.height < 3 || inner.width < 18 {
            return;
        }

        let rich_mode = inner.height >= 8;
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints(if rich_mode {
                vec![
                    Constraint::Length(1), // Row 0: Charge + Limit
                    Constraint::Length(1), // Row 1: Katana blade
                    Constraint::Length(1), // Row 2: Dynamic aligned ticks
                    Constraint::Length(1), // Row 3: Divider
                    Constraint::Length(1), // Row 4: Health + Wh + Health bar
                    Constraint::Length(1), // Row 5: Limit presets
                    Constraint::Min(0),    // Row 6: Cycles / Voltage / Draw
                ]
            } else {
                vec![
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Length(0),
                    Constraint::Length(1),
                    Constraint::Length(0),
                    Constraint::Min(0),
                ]
            })
            .split(inner);

        let bat = &self.telemetry.battery;
        let charge_pct = if bat.present {
            bat.capacity_pct
        } else {
            self.charge_limit
        };
        let limit_color = if self.charge_limit <= 60 {
            self.palette.primary
        } else if self.charge_limit <= 85 {
            self.palette.success
        } else {
            self.palette.secondary
        };

        let status_label = if !bat.present {
            "No Battery".to_string()
        } else if bat.ac_online {
            format!("{} · AC", bat.status)
        } else {
            bat.status.clone()
        };

        // Row 0: Charge % + Charge Limit %
        let header_line = Line::from(vec![
            Span::styled(" Charge ", self.palette.dim_style()),
            Span::styled(
                format!("{}%", charge_pct),
                Style::default()
                    .fg(self.palette.success)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  Limit ", self.palette.dim_style()),
            Span::styled(
                format!("{}%", self.charge_limit),
                Style::default()
                    .fg(limit_color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  ", self.palette.dim_style()),
            Span::styled(
                format!(" {} ", truncate_chars(&status_label, 14)),
                self.palette.badge_style(self.palette.accent),
            ),
        ]);
        buf.set_line(chunks[0].x, chunks[0].y, &header_line, chunks[0].width);

        // Row 1: Forged Katana Blade + Row 2: Dynamic aligned ticks
        let blade_row = chunks[1];
        if blade_row.width > 8 {
            let handle = " ┃┫";
            let handle_w = 3u16;
            buf.set_string(
                blade_row.x,
                blade_row.y,
                handle,
                Style::default()
                    .fg(self.palette.accent)
                    .add_modifier(Modifier::BOLD),
            );

            let blade_w = blade_row.width.saturating_sub(handle_w + 2);
            let blade_rect = Rect::new(blade_row.x + handle_w, blade_row.y, blade_w, 1);
            *blade_hitbox = blade_rect;

            let shimmer = if !self.reduced_motion && (bat.ac_online || bat.status == "Charging") {
                Some(self.phase_secs)
            } else {
                None
            };
            let fill_ratio = (self.charge_anim / 100.0).clamp(0.0, 1.0);
            let bar_bg = self.palette.panel_bg(self.focused, self.editing);
            draw_smooth_bar(
                buf,
                blade_rect,
                fill_ratio,
                self.palette.primary,
                limit_color,
                self.palette.text_dim,
                bar_bg,
                shimmer,
            );

            // Overlay distinct Tsuba / Guard Marker at configured charge_limit position
            if blade_w > 2 {
                let guard_offset = ((self.limit_anim / 100.0).clamp(0.0, 1.0)
                    * (blade_w - 1) as f32)
                    .round() as u16;
                let gx = blade_rect.x + guard_offset;
                if let Some(cell) = buf.cell_mut((gx, blade_rect.y)) {
                    cell.set_symbol("║").set_style(
                        Style::default()
                            .fg(self.palette.secondary)
                            .add_modifier(Modifier::BOLD),
                    );
                }
            }

            // Tip
            buf.set_string(
                blade_rect.right(),
                blade_row.y,
                "▶",
                Style::default()
                    .fg(limit_color)
                    .add_modifier(Modifier::BOLD),
            );

            // Dynamic scale ticks aligned directly under blade_rect
            if chunks[2].height >= 1 && blade_w >= 18 {
                let tick_y = chunks[2].y;
                let ticks: [(u16, &str); 5] = [
                    (0, "0%"),
                    (25, "25%"),
                    (50, "50%"),
                    (75, "75%"),
                    (100, "100%"),
                ];
                let span_w = blade_w.saturating_sub(1);
                for (pct, lbl) in ticks {
                    let lbl_len = lbl.chars().count() as u16;
                    let raw_x = blade_rect.x + ((pct as u32 * span_w as u32) / 100) as u16;
                    let tx = if pct == 100 {
                        blade_rect.right().saturating_sub(lbl_len).max(blade_rect.x)
                    } else if pct == 0 {
                        blade_rect.x
                    } else {
                        raw_x.saturating_sub(lbl_len / 2)
                    };
                    if tx + lbl_len <= chunks[2].right() {
                        buf.set_string(tx, tick_y, lbl, self.palette.dim_style());
                    }
                }
            }
        }

        if rich_mode && chunks[3].height >= 1 {
            draw_divider(buf, inner, chunks[3].y, self.palette);
        }

        // Row 4: Health & Watt-hours + mini health bar
        if chunks[4].height >= 1 && bat.present {
            let health_col = if bat.health_pct >= 75.0 {
                self.palette.success
            } else {
                self.palette.warning
            };
            let mut spans = vec![
                Span::styled(" Health ", self.palette.dim_style()),
                Span::styled(
                    format!("{:.1}%", bat.health_pct),
                    Style::default().fg(health_col).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" ({:.1}/{:.1}Wh)", bat.energy_full_wh, bat.energy_design_wh),
                    self.palette.dim_style(),
                ),
            ];
            if let Some(rem) = self.time_remaining {
                spans.push(Span::styled(
                    format!(" · {}", rem),
                    Style::default().fg(self.palette.primary),
                ));
            }
            let health_line = Line::from(spans);
            let lw = health_line.width() as u16;
            buf.set_line(chunks[4].x, chunks[4].y, &health_line, chunks[4].width);

            if rich_mode && chunks[4].width > lw + 10 {
                let bar_x = chunks[4].x + lw + 2;
                let bar_w = chunks[4].right().saturating_sub(bar_x + 1);
                if bar_w >= 4 {
                    draw_smooth_bar(
                        buf,
                        Rect::new(bar_x, chunks[4].y, bar_w, 1),
                        (bat.health_pct / 100.0).clamp(0.0, 1.0),
                        health_col,
                        self.palette.primary,
                        self.palette.text_dim,
                        self.palette.panel_bg(self.focused, self.editing),
                        None,
                    );
                }
            }
        }

        // Row 5: Charge limit preset bracket pills
        if rich_mode && chunks[5].height >= 1 {
            let desk_active = self.charge_limit <= 65;
            let bal_active = (66..=85).contains(&self.charge_limit);
            let travel_active = self.charge_limit > 85;
            let pill = |label: &'static str, active: bool| -> Span<'static> {
                if active {
                    Span::styled(
                        format!(" {} ", label),
                        self.palette.badge_style(limit_color),
                    )
                } else {
                    Span::styled(format!(" {} ", label), self.palette.muted_badge_style())
                }
            };
            let presets_line = Line::from(vec![
                Span::styled(" Mode   ", self.palette.dim_style()),
                pill("60% Desk", desk_active),
                Span::raw(" "),
                pill("80% Balanced", bal_active),
                Span::raw(" "),
                pill("100% Travel", travel_active),
            ]);
            buf.set_line(chunks[5].x, chunks[5].y, &presets_line, chunks[5].width);
        }

        // Row 6: Cycles / Voltage / Draw
        if chunks[6].height >= 1 && bat.present {
            let cycles = bat
                .cycle_count
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".into());
            let detail = Line::from(vec![
                Span::styled(" Cycles ", self.palette.dim_style()),
                Span::styled(cycles, self.palette.text_style()),
                Span::styled(" · ", self.palette.dim_style()),
                Span::styled(format!("{:.2}V", bat.voltage_v), self.palette.text_style()),
                Span::styled(" · ", self.palette.dim_style()),
                Span::styled(
                    format!("{:.1}W", bat.power_watts),
                    Style::default()
                        .fg(self.palette.accent)
                        .add_modifier(Modifier::BOLD),
                ),
            ]);
            buf.set_line(chunks[6].x, chunks[6].y, &detail, chunks[6].width);
        }
    }
}

impl Widget for BatteryKatana<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let mut dummy = Rect::ZERO;
        self.render_with_hitbox(area, buf, &mut dummy);
    }
}

/// Fan curve visualization widget with live operating point, rotor, presets, and sparklines
pub struct FanCurveGraph<'a> {
    curve: &'a FanCurve,
    target: FanCurveTarget,
    preset: FanPreset,
    supported: bool,
    selected_point: Option<usize>,
    focused: bool,
    editing: bool,
    telemetry: &'a TelemetrySnapshot,
    history: &'a TelemetryHistory,
    phase_secs: f32,
    rotor_angle: f32,
    reduced_motion: bool,
    palette: &'a ThemePalette,
    icons: IconSet,
}

impl<'a> FanCurveGraph<'a> {
    pub fn new(
        curve: &'a FanCurve,
        telemetry: &'a TelemetrySnapshot,
        history: &'a TelemetryHistory,
        palette: &'a ThemePalette,
    ) -> Self {
        Self {
            curve,
            target: FanCurveTarget::Cpu,
            preset: FanPreset::Balanced,
            supported: false,
            selected_point: None,
            focused: false,
            editing: false,
            telemetry,
            history,
            phase_secs: 0.0,
            rotor_angle: 0.0,
            reduced_motion: false,
            palette,
            icons: IconSet::nerd(),
        }
    }

    pub fn icons(mut self, icons: IconSet) -> Self {
        self.icons = icons;
        self
    }

    pub fn target(mut self, target: FanCurveTarget) -> Self {
        self.target = target;
        self
    }

    pub fn preset(mut self, preset: FanPreset) -> Self {
        self.preset = preset;
        self
    }

    pub fn supported(mut self, supported: bool) -> Self {
        self.supported = supported;
        self
    }

    pub fn selected_point(mut self, point: Option<usize>) -> Self {
        self.selected_point = point;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn editing(mut self, editing: bool) -> Self {
        self.editing = editing;
        self
    }

    pub fn phase(mut self, phase_secs: f32, rotor_angle: f32, reduced_motion: bool) -> Self {
        self.phase_secs = phase_secs;
        self.rotor_angle = rotor_angle;
        self.reduced_motion = reduced_motion;
        self
    }
}

impl<'a> FanCurveGraph<'a> {
    pub fn render_with_hitbox(
        self,
        area: Rect,
        buf: &mut Buffer,
        graph_hitbox: &mut Rect,
        mode_chip_hitbox: &mut Rect,
    ) {
        *graph_hitbox = Rect::ZERO;
        *mode_chip_hitbox = Rect::ZERO;

        let status_span = if !self.supported {
            Span::styled(
                " ◈ Preview (Board FanCurves N/A) ",
                Style::default().fg(self.palette.accent),
            )
        } else if self.curve.enabled {
            Span::styled(
                format!(" {} Custom Active ", self.icons.active_dot),
                Style::default()
                    .fg(self.palette.success)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(
                format!(" {} Auto Curve ", self.icons.inactive_dot),
                self.palette.dim_style(),
            )
        };

        let title = format!("³ {} Thermal & Fan Curve", self.icons.fan);
        let inner = render_panel_block(
            buf,
            area,
            &title,
            Some(Line::from(status_span)),
            self.focused,
            self.editing,
            self.phase_secs,
            self.reduced_motion,
            self.palette,
        );

        if inner.height < 8 || inner.width < 28 {
            let msg = Paragraph::new("Expand terminal for thermal graph")
                .style(self.palette.dim_style())
                .alignment(Alignment::Center);
            msg.render(inner, buf);
            return;
        }

        let show_sparklines = inner.height >= 17;
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints(if show_sparklines {
                vec![
                    Constraint::Length(1), // Live thermal & rotor strip
                    Constraint::Min(8),    // Curve graph
                    Constraint::Length(3), // Live sparklines
                    Constraint::Length(1), // Action hints
                ]
            } else {
                vec![
                    Constraint::Length(1),
                    Constraint::Min(6),
                    Constraint::Length(0),
                    Constraint::Length(1),
                ]
            })
            .split(inner);

        // 1) Top telemetry strip
        let cpu_temp = self.telemetry.cpu_temp_c.unwrap_or(55.0);
        let nvme_txt = self
            .telemetry
            .nvme_temp_c
            .map(|t| format!("{:.0}°C", t))
            .unwrap_or_else(|| "--".into());
        let rotor = if self.reduced_motion {
            self.icons.active_dot
        } else {
            rotor_glyph(self.rotor_angle)
        };
        let active_points: &[FanPoint] = match self.target {
            FanCurveTarget::Cpu => &self.curve.cpu_curve,
            FanCurveTarget::Gpu => &self.curve.gpu_curve,
        };

        let mut strip_spans = vec![
            Span::styled(
                format!(" {} ", self.target.label()),
                self.palette.inverted_pill_style(self.palette.primary),
            ),
            Span::styled(
                format!(" Preset:{}", self.preset.label()),
                Style::default().fg(self.palette.secondary),
            ),
            Span::styled("  ", self.palette.dim_style()),
            Span::styled(
                format!("{} {} RPM", rotor, self.telemetry.primary_fan_rpm),
                Style::default()
                    .fg(self.palette.primary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" · CPU ", self.palette.dim_style()),
            Span::styled(
                format!("{:.0}°C", cpu_temp),
                Style::default()
                    .fg(self.palette.temp_color(cpu_temp))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" · NVMe ", self.palette.dim_style()),
            Span::styled(nvme_txt, self.palette.text_style()),
        ];

        if let Some(idx) = self.selected_point {
            if let Some(pt) = active_points.get(idx) {
                strip_spans.push(Span::raw("  "));
                strip_spans.push(Span::styled(
                    format!(" Node #{}: {}°C->{}% ", idx + 1, pt.temp, pt.speed),
                    self.palette.badge_style(self.palette.danger),
                ));
            }
        }
        let chip_txt = " v Chassis ";
        let chip_w = chip_txt.chars().count() as u16;
        let left_max = if chunks[0].width > chip_w + 26 {
            let chip_x = chunks[0].right().saturating_sub(chip_w);
            buf.set_string(
                chip_x,
                chunks[0].y,
                chip_txt,
                self.palette.muted_badge_style(),
            );
            *mode_chip_hitbox = Rect::new(chip_x, chunks[0].y, chip_w, 1);
            chunks[0].width.saturating_sub(chip_w + 1)
        } else {
            chunks[0].width
        };
        buf.set_line(chunks[0].x, chunks[0].y, &Line::from(strip_spans), left_max);

        // 2) Curve graph area with clean left/bottom axes
        let graph_outer = chunks[1];
        let show_axis_line = graph_outer.height >= 7;
        let label_rows = if show_axis_line { 2 } else { 1 };
        let graph_height = graph_outer.height.saturating_sub(label_rows) as usize;
        let graph_width = graph_outer.width.saturating_sub(7) as usize;
        if graph_height >= 3 && graph_width >= 10 {
            let graph_area = Rect {
                x: graph_outer.x + 6,
                y: graph_outer.y,
                width: graph_width as u16,
                height: graph_height as u16,
            };
            *graph_hitbox = graph_area;

            draw_grid(buf, &graph_area, self.palette);

            for y in graph_area.y..graph_area.bottom() {
                buf.set_string(graph_outer.x + 5, y, "│", self.palette.divider_style());
            }

            for i in 0..=4 {
                let y = graph_outer.y + ((graph_height.saturating_sub(1)) as u16 * i / 4);
                let label = format!("{:>3}%", 100 - (i * 25));
                if y < graph_area.bottom() {
                    buf.set_string(graph_outer.x, y, &label, self.palette.dim_style());
                    buf.set_string(graph_outer.x + 5, y, "┤", self.palette.divider_style());
                }
            }

            if show_axis_line {
                let axis_y = graph_area.bottom();
                if axis_y < graph_outer.bottom() {
                    buf.set_string(graph_outer.x + 5, axis_y, "└", self.palette.divider_style());
                    let h_line = "─".repeat(graph_width);
                    buf.set_string(graph_area.x, axis_y, h_line, self.palette.divider_style());
                }
            }

            let x_labels = ["30°", "50°", "70°", "90°", "100°"];
            let x_label_y = graph_outer.bottom().saturating_sub(1);
            if x_label_y >= graph_area.bottom() {
                for (i, label) in x_labels.iter().enumerate() {
                    let x = graph_area.x + ((graph_width.saturating_sub(4)) as u16 * i as u16 / 4);
                    buf.set_string(x, x_label_y, label, self.palette.dim_style());
                }
            }

            if active_points.len() >= 2 {
                render_braille_fan_curve(
                    buf,
                    active_points,
                    self.history,
                    &graph_area,
                    self.focused || self.editing,
                    self.editing,
                    self.phase_secs,
                    self.reduced_motion,
                    self.palette,
                );
            }

            // Live operating point crosshair & thermal hairline at current CPU temp
            if self.telemetry.cpu_temp_c.is_some() && !active_points.is_empty() {
                let op_temp = cpu_temp.clamp(30.0, 100.0);
                let op_speed = interpolate_fan_speed(active_points, op_temp);
                let ox_ratio = (op_temp - 30.0) / 70.0;
                let oy_ratio = 1.0 - (op_speed / 100.0);
                let ox = graph_area.x
                    + ((graph_area.width.saturating_sub(1)) as f32 * ox_ratio).round() as u16;
                let oy = graph_area.y
                    + ((graph_area.height.saturating_sub(1)) as f32 * oy_ratio).round() as u16;
                let hairline_style =
                    Style::default().fg(lerp_rgb(self.palette.surface, self.palette.accent, 0.35));
                for y in graph_area.y..graph_area.bottom() {
                    if y != oy {
                        if let Some(cell) = buf.cell_mut((ox, y)) {
                            if cell.symbol() == " " || cell.symbol() == "·" {
                                cell.set_symbol("┊").set_style(hairline_style);
                            }
                        }
                    }
                }
                if graph_area.contains((ox, oy).into()) {
                    let op_col = if self.reduced_motion
                        || self.palette.no_color
                        || !matches!(self.palette.accent, Color::Rgb(..))
                    {
                        self.palette.accent
                    } else {
                        pulse_color(
                            self.palette.accent,
                            Color::Rgb(255, 255, 255),
                            self.phase_secs,
                            1.4,
                        )
                    };
                    buf.set_string(
                        ox,
                        oy,
                        "◎",
                        Style::default().fg(op_col).add_modifier(Modifier::BOLD),
                    );
                }

                // Overlay current actual fan RPM operating diamond if telemetry reports RPM
                if self.telemetry.primary_fan_rpm > 0 {
                    let rpm_pct = ((self.telemetry.primary_fan_rpm as f32 / 6200.0) * 100.0)
                        .clamp(0.0, 100.0);
                    let ry_ratio = 1.0 - (rpm_pct / 100.0);
                    let ry = graph_area.y
                        + ((graph_area.height.saturating_sub(1)) as f32 * ry_ratio).round() as u16;
                    if graph_area.contains((ox, ry).into()) && ry != oy {
                        buf.set_string(ox, ry, "◈", Style::default().fg(self.palette.secondary));
                    }
                }
            }

            // Control nodes
            for (i, point) in active_points.iter().enumerate() {
                let x_ratio = ((point.temp.saturating_sub(30)) as f32 / 70.0).clamp(0.0, 1.0);
                let x = graph_area.x
                    + ((graph_area.width.saturating_sub(1)) as f32 * x_ratio).round() as u16;
                let y_ratio = 1.0 - (point.speed as f32 / 100.0).clamp(0.0, 1.0);
                let y = graph_area.y
                    + ((graph_area.height.saturating_sub(1)) as f32 * y_ratio).round() as u16;

                if graph_area.contains((x, y).into()) {
                    let (symbol, style) = if self.selected_point == Some(i) {
                        if self.editing {
                            (
                                "◆",
                                Style::default()
                                    .fg(self.palette.danger)
                                    .add_modifier(Modifier::BOLD),
                            )
                        } else {
                            (
                                "◆",
                                Style::default()
                                    .fg(self.palette.secondary)
                                    .add_modifier(Modifier::BOLD),
                            )
                        }
                    } else {
                        (
                            "●",
                            Style::default()
                                .fg(self.palette.primary)
                                .add_modifier(Modifier::BOLD),
                        )
                    };
                    buf.set_string(x, y, symbol, style);

                    if self.selected_point == Some(i) {
                        let label = format!("{}°:{}%", point.temp, point.speed);
                        let lw = label.chars().count() as u16;
                        let lx = if x + lw + 2 < graph_area.right() {
                            x + 2
                        } else {
                            x.saturating_sub(lw + 1)
                        };
                        let ly = if y > graph_area.y { y - 1 } else { y + 1 };
                        if ly < graph_area.bottom() && lx >= graph_area.x {
                            buf.set_string(lx, ly, &label, self.palette.highlight_style());
                        }
                    }
                }
            }
        }

        // 3) Live Temp & CPU sparklines
        if show_sparklines && chunks[2].height >= 2 {
            let spark_cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .spacing(1)
                .split(chunks[2]);

            let temp_data = TelemetryHistory::as_u64_sparkline(&self.history.temp, 1.0);
            let cpu_data = TelemetryHistory::as_u64_sparkline(&self.history.cpu, 1.0);

            let temp_title = format!(
                " Temp Trend ({:.0}°C) ",
                self.telemetry.cpu_temp_c.unwrap_or(0.0)
            );
            Sparkline::default()
                .block(
                    Block::default()
                        .title(Span::styled(temp_title, self.palette.dim_style()))
                        .borders(Borders::TOP)
                        .border_style(self.palette.divider_style()),
                )
                .data(&temp_data)
                .max(100)
                .style(Style::default().fg(self.palette.warning))
                .render(spark_cols[0], buf);

            let cpu_title = format!(" CPU Load ({:.0}%) ", self.telemetry.cpu_usage_pct);
            Sparkline::default()
                .block(
                    Block::default()
                        .title(Span::styled(cpu_title, self.palette.dim_style()))
                        .borders(Borders::TOP)
                        .border_style(self.palette.divider_style()),
                )
                .data(&cpu_data)
                .max(100)
                .style(Style::default().fg(self.palette.primary))
                .render(spark_cols[1], buf);
        }

        // 4) Controls hint line
        let help = if self.editing {
            hint_spans(
                &[
                    ("↑↓", "Speed"),
                    ("←→", "Node"),
                    ("Drag", "Move"),
                    ("Enter", "Save"),
                    ("Esc", "Back"),
                ],
                self.palette,
            )
        } else if self.focused {
            hint_spans(
                &[
                    ("Enter", "Edit"),
                    ("c", "CPU/GPU"),
                    ("p", "Preset"),
                    ("v", "Chassis"),
                    ("e", "Toggle"),
                ],
                self.palette,
            )
        } else {
            Line::from(Span::styled(
                " ◎ Target  ◈ RPM  [Drag] Nodes  [v] Chassis",
                self.palette.dim_style(),
            ))
        };
        buf.set_line(chunks[3].x, chunks[3].y, &help, chunks[3].width);
    }
}

impl Widget for FanCurveGraph<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let mut dummy_g = Rect::ZERO;
        let mut dummy_m = Rect::ZERO;
        self.render_with_hitbox(area, buf, &mut dummy_g, &mut dummy_m);
    }
}

fn interpolate_fan_speed(points: &[FanPoint], temp: f32) -> f32 {
    if points.is_empty() {
        return 0.0;
    }
    if temp <= points[0].temp as f32 {
        return points[0].speed as f32;
    }
    for win in points.windows(2) {
        let a = win[0];
        let b = win[1];
        if temp <= b.temp as f32 {
            let span = (b.temp as f32 - a.temp as f32).max(1.0);
            let t = (temp - a.temp as f32) / span;
            return a.speed as f32 + (b.speed as f32 - a.speed as f32) * t;
        }
    }
    points.last().map(|p| p.speed as f32).unwrap_or(100.0)
}

fn draw_grid(buf: &mut Buffer, area: &Rect, palette: &ThemePalette) {
    let grid_style = Style::default().fg(lerp_rgb(palette.surface, palette.border, 0.45));
    for i in 1..4 {
        let y = area.y + (area.height * i / 4);
        for x in area.x..area.right() {
            if x % 2 == 0 {
                buf.set_string(x, y, "·", grid_style);
            }
        }
    }
    for i in 1..4 {
        let x = area.x + (area.width * i / 4);
        for y in area.y..area.bottom() {
            if y % 2 == 0 {
                buf.set_string(x, y, "·", grid_style);
            }
        }
    }
}

const BRAILLE_BITS: [[u8; 4]; 2] = [
    [0x01, 0x02, 0x04, 0x40], // dx = 0, dy = 0..4
    [0x08, 0x10, 0x20, 0x80], // dx = 1, dy = 0..4
];

fn set_braille_dot(cells: &mut [u8], width: usize, height: usize, dx: usize, dy: usize) {
    let cx = dx / 2;
    let cy = dy / 4;
    if cx < width && cy < height {
        cells[cy * width + cx] |= BRAILLE_BITS[dx % 2][dy % 4];
    }
}

#[allow(clippy::too_many_arguments)]
fn render_braille_fan_curve(
    buf: &mut Buffer,
    points: &[FanPoint],
    history: &TelemetryHistory,
    area: &Rect,
    is_active: bool,
    editing: bool,
    phase_secs: f32,
    reduced_motion: bool,
    palette: &ThemePalette,
) {
    let w = area.width as usize;
    let h = area.height as usize;
    if points.len() < 2 || w == 0 || h == 0 {
        return;
    }

    let dot_w = w * 2;
    let dot_h = h * 4;
    let panel_bg = palette.panel_bg(is_active, editing);

    let dot_coords: Vec<(f32, f32)> = points
        .iter()
        .map(|point| {
            let x_ratio = ((point.temp.saturating_sub(30)) as f32 / 70.0).clamp(0.0, 1.0);
            let y_ratio = 1.0 - (point.speed as f32 / 100.0).clamp(0.0, 1.0);
            let dx = x_ratio * (w.saturating_sub(1) as f32) * 2.0 + 0.5;
            let dy = y_ratio * (h.saturating_sub(1) as f32) * 4.0 + 1.5;
            (dx, dy)
        })
        .collect();

    let mut curve_dots = vec![0u8; w * h];
    let mut fill_dots = vec![0u8; w * h];
    let mut ghost_dots = vec![0u8; w * h];
    let mut top_dy_per_col: Vec<Option<usize>> = vec![None; dot_w];

    let mut sampled: Vec<(f32, f32)> = Vec::new();
    for i in 0..dot_coords.len() - 1 {
        let p0 = if i == 0 {
            dot_coords[0]
        } else {
            dot_coords[i - 1]
        };
        let p1 = dot_coords[i];
        let p2 = dot_coords[i + 1];
        let p3 = if i + 2 < dot_coords.len() {
            dot_coords[i + 2]
        } else {
            dot_coords[i + 1]
        };
        let steps = ((p2.0 - p1.0).abs().max((p2.1 - p1.1).abs()) as usize).max(18);
        for step in 0..=steps {
            let t = step as f32 / steps as f32;
            sampled.push(catmull_rom(p0, p1, p2, p3, t));
        }
    }

    for win in sampled.windows(2) {
        let (x0, y0) = win[0];
        let (x1, y1) = win[1];
        let span = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0) as usize;
        for step in 0..=span {
            let t = step as f32 / span as f32;
            let px = (x0 + (x1 - x0) * t).round().clamp(0.0, (dot_w - 1) as f32) as usize;
            let py = (y0 + (y1 - y0) * t).round().clamp(0.0, (dot_h - 1) as f32) as usize;
            set_braille_dot(&mut curve_dots, w, h, px, py);
            if py + 1 < dot_h && (y1 - y0).abs() > (x1 - x0).abs() {
                set_braille_dot(&mut curve_dots, w, h, px, py + 1);
            }
            top_dy_per_col[px] = Some(match top_dy_per_col[px] {
                Some(prev) => prev.min(py),
                None => py,
            });
        }
    }

    // Stippled sub-pixel thermal gradient fill beneath the spline
    for (dx, maybe_top) in top_dy_per_col.iter().enumerate() {
        if let Some(top_dy) = *maybe_top {
            let start_dy = (top_dy + 2).min(dot_h);
            for dy in start_dy..dot_h {
                let depth = dy - top_dy;
                let keep = if depth <= dot_h / 2 {
                    (dx + dy).is_multiple_of(2)
                } else {
                    (dx + dy).is_multiple_of(3)
                };
                if keep {
                    set_braille_dot(&mut fill_dots, w, h, dx, dy);
                }
            }
        }
    }

    // Ghost trace from measured temp + fan RPM history
    for (temp, rpm) in history
        .temp
        .iter()
        .rev()
        .zip(history.fan_rpm.iter().rev())
        .take(48)
    {
        if *rpm <= 0.0 {
            continue;
        }
        let tx = (((*temp - 30.0) / 70.0).clamp(0.0, 1.0) * (w.saturating_sub(1) as f32) * 2.0
            + 0.5)
            .round()
            .clamp(0.0, (dot_w - 1) as f32) as usize;
        let rpm_pct = ((*rpm / 6200.0) * 100.0).clamp(0.0, 100.0);
        let ty = ((1.0 - rpm_pct / 100.0) * (h.saturating_sub(1) as f32) * 4.0 + 1.5)
            .round()
            .clamp(0.0, (dot_h - 1) as f32) as usize;
        set_braille_dot(&mut ghost_dots, w, h, tx, ty);
    }

    let start_col = if is_active {
        palette.primary
    } else {
        lerp_rgb(palette.primary, palette.text_dim, 0.35)
    };
    let end_col = if is_active {
        palette.secondary
    } else {
        lerp_rgb(palette.secondary, palette.text_dim, 0.35)
    };
    let pulse_pos = if reduced_motion {
        -10.0
    } else {
        (phase_secs * 0.45) % 1.3 - 0.15
    };

    for cy in 0..h {
        for cx in 0..w {
            let idx = cy * w + cx;
            let c_bits = curve_dots[idx];
            let f_bits = fill_dots[idx];
            let g_bits = ghost_dots[idx];
            let combined = c_bits | f_bits | g_bits;
            if combined == 0 {
                continue;
            }
            let Some(ch) = char::from_u32(0x2800 + combined as u32) else {
                continue;
            };
            let t_x = cx as f32 / (w.saturating_sub(1).max(1)) as f32;
            let base_curve = lerp_rgb(start_col, end_col, t_x);

            let style = if c_bits != 0 {
                let mut color = base_curve;
                let dist = (t_x - pulse_pos).abs();
                if !reduced_motion
                    && !palette.no_color
                    && matches!(palette.primary, Color::Rgb(..))
                    && dist < 0.08
                {
                    let boost = 1.0 - (dist / 0.08);
                    color = lerp_rgb(color, Color::Rgb(255, 255, 255), boost * 0.55);
                }
                Style::default().fg(color).add_modifier(Modifier::BOLD)
            } else if g_bits != 0 {
                let ghost_col = if palette.no_color || !matches!(palette.accent, Color::Rgb(..)) {
                    palette.accent
                } else {
                    lerp_rgb(panel_bg, palette.accent, 0.65)
                };
                Style::default().fg(ghost_col)
            } else {
                let y_fade = 0.50 + 0.36 * (cy as f32 / h.max(1) as f32);
                let fill_col = if palette.no_color || !matches!(base_curve, Color::Rgb(..)) {
                    palette.text_dim
                } else {
                    lerp_rgb(base_curve, panel_bg, y_fade)
                };
                Style::default().fg(fill_col)
            };

            if let Some(cell) = buf.cell_mut((area.x + cx as u16, area.y + cy as u16)) {
                cell.set_char(ch).set_style(style);
            }
        }
    }
}

fn catmull_rom(
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    p3: (f32, f32),
    t: f32,
) -> (f32, f32) {
    let t2 = t * t;
    let t3 = t2 * t;

    let x = 0.5
        * ((2.0 * p1.0)
            + (-p0.0 + p2.0) * t
            + (2.0 * p0.0 - 5.0 * p1.0 + 4.0 * p2.0 - p3.0) * t2
            + (-p0.0 + 3.0 * p1.0 - 3.0 * p2.0 + p3.0) * t3);

    let y = 0.5
        * ((2.0 * p1.1)
            + (-p0.1 + p2.1) * t
            + (2.0 * p0.1 - 5.0 * p1.1 + 4.0 * p2.1 - p3.1) * t2
            + (-p0.1 + 3.0 * p1.1 - 3.0 * p2.1 + p3.1) * t3);

    (x, y)
}

// StatusBar + Animated Toast Banner
// =============================================================================

pub struct StatusBar<'a> {
    backend: HardwareBackend,
    ambient_mode: AmbientMode,
    palette: &'a ThemePalette,
    icons: IconSet,
    active_tab: ActiveTab,
    active_font: &'a str,
    active_font_size: f32,
    density: UiDensity,
    theme_name: Option<&'a str>,
    perf_label: Option<&'a str>,
    zoomed: bool,
    zen_mode: bool,
    phase_secs: f32,
    reduced_motion: bool,
}

impl<'a> StatusBar<'a> {
    pub fn new(connected: bool, ambient_mode: AmbientMode, palette: &'a ThemePalette) -> Self {
        Self {
            backend: if connected {
                HardwareBackend::AsusDbus
            } else {
                HardwareBackend::Offline
            },
            ambient_mode,
            palette,
            icons: IconSet::nerd(),
            active_tab: ActiveTab::Overview,
            active_font: "Nerd Font",
            active_font_size: 12.0,
            density: UiDensity::Spacious,
            theme_name: None,
            perf_label: None,
            zoomed: false,
            zen_mode: false,
            phase_secs: 0.0,
            reduced_motion: false,
        }
    }

    pub fn backend(mut self, backend: HardwareBackend) -> Self {
        self.backend = backend;
        self
    }

    pub fn theme_name(mut self, theme_name: &'a str) -> Self {
        self.theme_name = Some(theme_name);
        self
    }

    pub fn perf_label(mut self, perf_label: Option<&'a str>) -> Self {
        self.perf_label = perf_label;
        self
    }

    pub fn zoomed(mut self, zoomed: bool) -> Self {
        self.zoomed = zoomed;
        self
    }

    pub fn zen_mode(mut self, zen_mode: bool) -> Self {
        self.zen_mode = zen_mode;
        self
    }

    pub fn icons(mut self, icons: IconSet) -> Self {
        self.icons = icons;
        self
    }

    pub fn context(
        mut self,
        active_tab: ActiveTab,
        active_font: &'a str,
        active_font_size: f32,
        density: UiDensity,
    ) -> Self {
        self.active_tab = active_tab;
        self.active_font = active_font;
        self.active_font_size = active_font_size;
        self.density = density;
        self
    }

    pub fn phase(mut self, phase_secs: f32, reduced_motion: bool) -> Self {
        self.phase_secs = phase_secs;
        self.reduced_motion = reduced_motion;
        self
    }
}

impl Widget for StatusBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width == 0 || area.height == 0 {
            return;
        }

        buf.set_style(area, Style::default().bg(self.palette.surface));

        let (conn_col, conn_txt) = match self.backend {
            HardwareBackend::AsusDbus => (
                self.palette.success,
                format!(" {} {} ", self.icons.active_dot, self.backend.badge_label()),
            ),
            HardwareBackend::GenericLinux => (
                self.palette.primary,
                format!(" {} {} ", self.icons.active_dot, self.backend.badge_label()),
            ),
            HardwareBackend::Demo => (
                self.palette.accent,
                format!(" {} {} ", self.icons.fx, self.backend.badge_label()),
            ),
            HardwareBackend::Offline => (
                self.palette.danger,
                format!(
                    " {} {} ",
                    self.icons.inactive_dot,
                    self.backend.badge_label()
                ),
            ),
        };

        let font_label = format!(
            " {} {} {}pt ",
            self.icons.font,
            truncate_chars(self.active_font, 14),
            format_pt_size(self.active_font_size)
        );
        let shown_theme = self
            .theme_name
            .unwrap_or_else(|| self.palette.preset.name());

        let mut left_spans = vec![
            Span::styled(conn_txt, self.palette.badge_style(conn_col)),
            Span::styled("│", self.palette.divider_style()),
            Span::styled(font_label, Style::default().fg(self.palette.primary)),
        ];
        if area.width >= 76 {
            left_spans.push(Span::styled("│", self.palette.divider_style()));
            left_spans.push(Span::styled(
                format!(" {} {} ", self.icons.active_dot, shown_theme),
                Style::default().fg(self.palette.accent),
            ));
        }
        if area.width >= 96 {
            left_spans.push(Span::styled("│", self.palette.divider_style()));
            left_spans.push(Span::styled(
                format!(" {} {} ", self.icons.fx, self.ambient_mode.name()),
                Style::default().fg(self.palette.secondary),
            ));
        }
        if self.palette.transparent && !self.palette.no_color && area.width >= 60 {
            left_spans.push(Span::styled("│", self.palette.divider_style()));
            left_spans.push(Span::styled(" TRN ", self.palette.muted_badge_style()));
        }
        if self.density == UiDensity::Compact && area.width >= 60 {
            left_spans.push(Span::styled("│", self.palette.divider_style()));
            left_spans.push(Span::styled(" CMP ", self.palette.muted_badge_style()));
        }
        if self.reduced_motion && area.width >= 60 {
            left_spans.push(Span::styled("│", self.palette.divider_style()));
            left_spans.push(Span::styled(" RM ", self.palette.muted_badge_style()));
        }
        if self.zoomed && area.width >= 50 {
            left_spans.push(Span::styled("│", self.palette.divider_style()));
            left_spans.push(Span::styled(
                " ZOOM ",
                self.palette.badge_style(self.palette.accent),
            ));
        }
        if self.zen_mode && area.width >= 50 {
            left_spans.push(Span::styled("│", self.palette.divider_style()));
            left_spans.push(Span::styled(
                " ZEN ",
                self.palette.badge_style(self.palette.secondary),
            ));
        }
        if let Some(perf) = self.perf_label {
            if area.width >= 82 {
                left_spans.push(Span::styled("│", self.palette.divider_style()));
                left_spans.push(Span::styled(
                    format!(" {} ", perf),
                    Style::default().fg(self.palette.primary),
                ));
            }
        }
        let left_line = Line::from(left_spans);
        buf.set_line(area.x, area.y, &left_line, area.width);

        let hint_line = if self.active_tab == ActiveTab::Processes {
            hint_spans(
                &[
                    ("/", "filter"),
                    ("e", "tree"),
                    ("s", "sig"),
                    (":", "cmd"),
                    ("?", "help"),
                    ("q", "quit"),
                ],
                self.palette,
            )
        } else {
            hint_spans(
                &[
                    ("1-6", "tabs"),
                    ("z/Z", "zoom/zen"),
                    ("f", "font"),
                    ("t", "theme"),
                    (":", "cmd"),
                    ("?", "help"),
                    ("q", "quit"),
                ],
                self.palette,
            )
        };

        let left_len = left_line.width() as u16;
        let hint_len = hint_line.width() as u16;
        if area.width > left_len + hint_len + 1 {
            let hx = area.right().saturating_sub(hint_len);
            buf.set_line(hx, area.y, &hint_line, hint_len);
        } else if area.width > left_len + 16 {
            let short_hint = hint_spans(
                &[("f", "font"), (":", "cmd"), ("?", "help"), ("q", "quit")],
                self.palette,
            );
            let sh_len = short_hint.width() as u16;
            if area.width > left_len + sh_len + 1 {
                let hx = area.right().saturating_sub(sh_len);
                buf.set_line(hx, area.y, &short_hint, sh_len);
            }
        }
    }
}

pub fn render_toast_banner(
    buf: &mut Buffer,
    screen: Rect,
    toast: &ToastView<'_>,
    palette: &ThemePalette,
) {
    if screen.width < 28 || screen.height < 6 {
        return;
    }

    let max_w = (screen.width.saturating_sub(4)).min(58);
    let msg = truncate_chars(toast.message, max_w.saturating_sub(6) as usize);
    let box_w = (msg.chars().count() as u16 + 6).clamp(24, max_w);
    let area = Rect::new(
        screen.right().saturating_sub(box_w + 2),
        screen.bottom().saturating_sub(4),
        box_w,
        3,
    );

    Clear.render(area, buf);
    buf.set_style(area, Style::default().bg(palette.surface_elevated));

    let accent = if toast.is_error {
        palette.danger
    } else {
        palette.primary
    };
    let icon = if toast.is_error { "▲" } else { "◈" };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(accent).add_modifier(Modifier::BOLD))
        .style(Style::default().bg(palette.surface_elevated));
    let inner = block.inner(area);
    block.render(area, buf);

    if inner.width > 0 && inner.height > 0 {
        let line = Line::from(vec![
            Span::styled(
                format!(" {} ", icon),
                Style::default().fg(accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(msg, palette.text_style()),
        ]);
        buf.set_line(inner.x, inner.y, &line, inner.width);

        // Progress bar along bottom border showing remaining toast lifetime
        let bar_w = area.width.saturating_sub(2);
        let filled = ((bar_w as f32) * toast.remaining_ratio.clamp(0.0, 1.0)).round() as u16;
        let bar_y = area.bottom().saturating_sub(1);
        for i in 0..filled {
            if let Some(cell) = buf.cell_mut((area.x + 1 + i, bar_y)) {
                cell.set_symbol("━").set_style(Style::default().fg(accent));
            }
        }
    }
}

// =============================================================================
// Help Popup & Command Palette Modals
// =============================================================================

pub struct HelpPopup<'a> {
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
}

impl HelpPopup<'_> {
    fn key_row<'a>(&self, key: &'a str, desc: &'a str) -> Line<'a> {
        let padded = format!("{:<14}", key);
        Line::from(vec![
            Span::raw("  "),
            Span::styled(padded, self.palette.keycap_style()),
            Span::raw(" "),
            Span::styled(desc, self.palette.text_style()),
        ])
    }
}

impl Widget for HelpPopup<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width < 24 || area.height < 10 {
            return;
        }
        let full_screen = *buf.area();
        dim_backdrop(buf, full_screen, self.palette);
        Clear.render(area, buf);
        buf.set_style(area, Style::default().bg(self.palette.surface_elevated));

        let block = Block::default()
            .title(Span::styled(
                format!(" {} HACHI Keybindings & Controls ", self.icons.help),
                self.palette.title_style(),
            ))
            .title_bottom(hint_spans(&[("Esc / ?", "Close")], self.palette).right_aligned())
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(self.palette.primary))
            .style(Style::default().bg(self.palette.surface_elevated));

        let inner = block.inner(area);
        block.render(area, buf);
        if inner.width < 10 || inner.height < 4 {
            return;
        }

        let (left_area, div_area, right_area) = if inner.width >= 30 {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([
                    Constraint::Percentage(49),
                    Constraint::Length(1),
                    Constraint::Min(0),
                ])
                .split(inner);
            (cols[0], Some(cols[1]), cols[2])
        } else {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(inner);
            (cols[0], None, cols[1])
        };

        let left_text = vec![
            Line::from(Span::styled(
                "Tabs & Navigation",
                self.palette.highlight_style(),
            )),
            self.key_row("1 - 6", "Switch Tab directly"),
            self.key_row("[ / ]", "Previous / Next Tab"),
            self.key_row("Tab / S-Tab", "Cycle panels in tab"),
            self.key_row("H / L", "Previous / Next panel"),
            self.key_row("j / k / ↑ / ↓", "Navigate items"),
            self.key_row("← / → / h / l", "Adjust slider / cycle"),
            self.key_row("Enter / Space", "Confirm / Toggle / Edit"),
            self.key_row("Mouse Click", "Focus tab, chip, row, sort"),
            self.key_row("Mouse Drag", "Drag fan nodes & battery guard"),
            self.key_row("Scroll Wheel", "Scroll or adjust gauge"),
            Line::from(""),
            Line::from(Span::styled(
                "Tab 5: Processes (btop)",
                self.palette.highlight_style(),
            )),
            self.key_row("f / /", "Filter (!term negates)"),
            self.key_row("e / Space", "Tree mode / Collapse node"),
            self.key_row("← / → / r", "Sort column / Reverse"),
            self.key_row("c / M / A / u", "Core%, Mem%, Aggr, Mine"),
            Line::from(""),
            Line::from(Span::styled(
                "Tab 6: Toolbox",
                self.palette.highlight_style(),
            )),
            self.key_row("Enter / u / p", "Fastfetch, Updates, Ping"),
            self.key_row("e (Health)", "Errors <-> Warnings"),
            self.key_row("v/b/i/o/←→ (Storage)", "R/W Scope, Log, Drive, Sort, Scrub"),
            self.key_row("j/k PgUp/Dn", "Scroll focused list"),
        ];

        let right_text = vec![
            Line::from(Span::styled(
                "Appearance & Global",
                self.palette.highlight_style(),
            )),
            self.key_row("f (Tabs 1-4,6)", "Open Nerd Font Studio"),
            self.key_row(": or Ctrl+P", "Open Command Palette"),
            self.key_row("Space / !", "Which-Key Drawer / Fix Alert"),
            self.key_row("t / T / d", "Theme / Transparent / Density"),
            self.key_row("z / DblClick", "Zoom focused panel (Esc unzoom)"),
            self.key_row("Z / v", "Zen HUD / Toggle Chassis View"),
            self.key_row("s / m / X", "Ambient FX / Motion / Stress"),
            self.key_row("r", "Refresh all backends"),
            self.key_row("? / Esc", "Help / Cancel"),
            self.key_row("q / Ctrl+C", "Quit"),
            Line::from(""),
            Line::from(Span::styled(
                "Media, Time-Machine & Tools",
                self.palette.highlight_style(),
            )),
            self.key_row("←/→ (Tab4 P1/P2)", "Time-Machine history scrub"),
            self.key_row("v/g/i/c (Tab4 P2)", "Scope mode, Log/Lin, Net, Reset"),
            self.key_row("v/b/o/x/R (Tab3)", "Wi-Fi RF/Radar, Filter, Sort, Disc"),
            self.key_row(
                "v/b/i/0/{/} (Tab3 P1)",
                "Audio Scope, Style, Out/In, Unity, Seek",
            ),
            self.key_row("k / K / y", "Kill culprit/socket · Copy OSC52"),
            self.key_row("p / < / >", "Media Play/Pause & Prev/Next"),
            self.key_row("+ / - / i", "Font Studio size / install"),
            Line::from(""),
            Line::from(Span::styled(
                "Processes & Hardware",
                self.palette.highlight_style(),
            )),
            self.key_row("Enter (Proc)", "Detailed Inspector"),
            self.key_row("t / K / s / n", "TERM, KILL, Sig, Nice/IO"),
            self.key_row("a / b / o", "AC/Bat profile, 100% Once"),
            self.key_row("c / p / e", "Fan CPU/GPU, Preset, En"),
        ];

        Paragraph::new(left_text)
            .style(self.palette.text_style())
            .alignment(Alignment::Left)
            .render(left_area, buf);
        if let Some(div) = div_area {
            for y in div.y..div.bottom() {
                buf.set_string(div.x, y, "│", self.palette.divider_style());
            }
        }
        Paragraph::new(right_text)
            .style(self.palette.text_style())
            .alignment(Alignment::Left)
            .render(right_area, buf);
    }
}

pub struct CommandPalettePopup<'a> {
    pub query: &'a str,
    pub selected: usize,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
}

impl Widget for CommandPalettePopup<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width < 30 || area.height < 8 {
            return;
        }
        let full_screen = *buf.area();
        dim_backdrop(buf, full_screen, self.palette);
        Clear.render(area, buf);
        buf.set_style(area, Style::default().bg(self.palette.surface_elevated));

        let block = Block::default()
            .title(Span::styled(
                format!(" {} Command Palette ", self.icons.palette),
                self.palette.title_style(),
            ))
            .title_bottom(
                hint_spans(
                    &[("↑/↓", "Select"), ("Enter", "Run"), ("Esc", "Close")],
                    self.palette,
                )
                .right_aligned(),
            )
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(self.palette.primary))
            .style(Style::default().bg(self.palette.surface_elevated));

        let inner = block.inner(area);
        block.render(area, buf);

        if inner.height < 3 || inner.width < 12 {
            return;
        }

        let matches = filter_commands(self.query);

        // Input line + right-aligned match counter
        let cursor = if self.reduced_motion || ((self.phase_secs * 2.0) as u32).is_multiple_of(2) {
            "▌"
        } else {
            " "
        };
        let prompt = Line::from(vec![
            Span::styled(" > ", self.palette.highlight_style()),
            Span::styled(
                self.query,
                self.palette.text_style().add_modifier(Modifier::BOLD),
            ),
            Span::styled(cursor, Style::default().fg(self.palette.secondary)),
        ]);
        buf.set_line(inner.x, inner.y, &prompt, inner.width);

        if inner.width >= 26 {
            let sel_display = if matches.is_empty() {
                0
            } else {
                self.selected.min(matches.len().saturating_sub(1)) + 1
            };
            let count_txt = format!(" {}/{} ", sel_display, matches.len());
            let cw = count_txt.chars().count() as u16;
            if inner.width > prompt.width() as u16 + cw + 2 {
                buf.set_string(
                    inner.right().saturating_sub(cw),
                    inner.y,
                    count_txt,
                    self.palette.dim_style(),
                );
            }
        }

        // Separator
        if inner.height >= 2 {
            let sep = "─".repeat(inner.width as usize);
            buf.set_string(inner.x, inner.y + 1, sep, self.palette.divider_style());
        }

        // Filtered commands
        let list_start_y = inner.y + 2;
        let max_rows = inner.bottom().saturating_sub(list_start_y) as usize;
        if max_rows == 0 {
            return;
        }

        if matches.is_empty() {
            buf.set_string(
                inner.x + 2,
                list_start_y,
                "No matching commands",
                self.palette.dim_style(),
            );
            return;
        }

        let sel = self.selected.min(matches.len().saturating_sub(1));
        let scroll = sel.saturating_sub(max_rows.saturating_sub(1));

        for (row_idx, cmd) in matches.iter().skip(scroll).take(max_rows).enumerate() {
            let abs_idx = scroll + row_idx;
            let is_sel = abs_idx == sel;
            let y = list_start_y + row_idx as u16;
            let row_rect = Rect::new(inner.x, y, inner.width, 1);

            if is_sel {
                buf.set_style(row_rect, self.palette.row_highlight_style());
            }

            let badge_col = match cmd.category {
                "POWER" => self.palette.performance,
                "BATTERY" => self.palette.success,
                "LIGHT" | "DEMO" => self.palette.accent,
                "FONT" | "UI" => self.palette.secondary,
                "AUDIO" | "TOOLS" => self.palette.primary,
                "NET" | "BT" => self.palette.balanced,
                _ => self.palette.accent,
            };

            let label_max = (inner.width as usize).saturating_sub(13);
            let label_txt = truncate_chars(cmd.label, label_max);
            let hint_space = label_max.saturating_sub(label_txt.chars().count() + 4);

            let mut spans = vec![
                Span::styled(
                    if is_sel {
                        format!(" {} ", self.icons.cursor)
                    } else {
                        "   ".into()
                    },
                    self.palette.highlight_style(),
                ),
                Span::styled(
                    format!("{:<7}", cmd.category),
                    Style::default().fg(badge_col).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(
                    label_txt,
                    if is_sel {
                        self.palette.text_style().add_modifier(Modifier::BOLD)
                    } else {
                        self.palette.text_style()
                    },
                ),
            ];
            if hint_space > 3 {
                spans.push(Span::styled(
                    format!("  · {}", truncate_chars(cmd.hint, hint_space)),
                    self.palette.dim_style(),
                ));
            }
            buf.set_line(inner.x, y, &Line::from(spans), inner.width);
        }
    }
}

/// Legacy compatibility shim so older call sites compile seamlessly
pub struct Header;
impl Header {
    pub fn new() -> Self {
        Self
    }
}
impl Default for Header {
    fn default() -> Self {
        Self::new()
    }
}
impl Widget for Header {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let palette = ThemePalette::default();
        render_animated_header_logo(buf, area, 0.0, &palette, true);
    }
}

/// Render the top-of-workspace Ronin Diagnostics banner when an anomaly is active.
pub fn render_diagnostics_banner(
    area: Rect,
    buf: &mut Buffer,
    alerts: &[DiagnosticAlert],
    palette: &ThemePalette,
    fix_rect: &mut Rect,
    dismiss_rect: &mut Rect,
) {
    *fix_rect = Rect::ZERO;
    *dismiss_rect = Rect::ZERO;
    let Some(alert) = alerts.first() else {
        return;
    };
    if area.width < 28 || area.height == 0 {
        return;
    }

    buf.set_style(area, Style::default().bg(palette.surface_elevated));
    let sev_col = match alert.severity {
        AlertSeverity::Critical => palette.danger,
        AlertSeverity::Warning => palette.warning,
        AlertSeverity::Info => palette.primary,
    };

    let fix_txt = format!(" ! {} ", alert.fix_label);
    let dis_txt = " x ";
    let fix_w = fix_txt.chars().count() as u16;
    let dis_w = dis_txt.chars().count() as u16;
    let mut right_edge = area.right();

    if area.width > dis_w + 16 {
        let dx = right_edge.saturating_sub(dis_w);
        buf.set_string(dx, area.y, dis_txt, palette.muted_badge_style());
        *dismiss_rect = Rect::new(dx, area.y, dis_w, 1);
        right_edge = dx.saturating_sub(1);
    }
    if right_edge > area.x + fix_w + 16 {
        let fx = right_edge.saturating_sub(fix_w);
        buf.set_string(fx, area.y, &fix_txt, palette.badge_style(sev_col));
        *fix_rect = Rect::new(fx, area.y, fix_w, 1);
        right_edge = fx.saturating_sub(1);
    }

    let badge = format!(" RONIN {} ", alert.severity.label());
    let extra = if alerts.len() > 1 {
        format!(" (+{})", alerts.len() - 1)
    } else {
        String::new()
    };
    let msg_max = right_edge
        .saturating_sub(area.x + badge.chars().count() as u16 + extra.chars().count() as u16 + 2)
        as usize;
    let msg = truncate_chars(&alert.title, msg_max);
    let line = Line::from(vec![
        Span::styled(badge, palette.badge_style(sev_col)),
        Span::raw(" "),
        Span::styled(msg, palette.text_style().add_modifier(Modifier::BOLD)),
        Span::styled(extra, palette.dim_style()),
    ]);
    buf.set_line(area.x, area.y, &line, right_edge.saturating_sub(area.x));
}

/// Compact Vim/helix-style `Space` leader drawer overlay pinned near the bottom edge.
pub struct WhichKeyPopup<'a> {
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
    pub has_alert: bool,
}

impl Widget for WhichKeyPopup<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width < 36 || area.height < 6 {
            return;
        }
        Clear.render(area, buf);
        buf.set_style(area, Style::default().bg(self.palette.surface_elevated));

        let block = Block::default()
            .title(Span::styled(
                format!(" {} Leader Chords [Space] ", self.icons.palette),
                self.palette.title_style(),
            ))
            .title_bottom(
                hint_spans(&[("Key", "Run"), ("Esc/Space", "Close")], self.palette).right_aligned(),
            )
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(self.palette.accent))
            .style(Style::default().bg(self.palette.surface_elevated));

        let inner = block.inner(area);
        block.render(area, buf);
        if inner.width < 20 || inner.height < 3 {
            return;
        }

        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(34),
                Constraint::Percentage(33),
                Constraint::Percentage(33),
            ])
            .split(inner);

        let item = |k: &'static str, desc: &'static str| -> Line<'static> {
            Line::from(vec![
                Span::styled(format!(" {} ", k), self.palette.keycap_style()),
                Span::styled(format!(" {}", desc), self.palette.text_style()),
            ])
        };

        let c0 = [
            item("q", "Quiet profile"),
            item("b", "Balanced profile"),
            item("p", "Performance"),
            item(
                "!",
                if self.has_alert {
                    "Fix active alert"
                } else {
                    "Check diagnostics"
                },
            ),
        ];
        let c1 = [
            item("a", "Cycle Aura link"),
            item("c", "Thermal Chassis"),
            item("z", "Zoom panel"),
            item("Z", "Zen Mini-HUD"),
        ];
        let c2 = [
            item("e", "Export Markdown"),
            item("j", "Export JSON"),
            item("y", "Copy status OSC52"),
            item("f", "Nerd Font Studio"),
        ];

        for (col_area, lines) in [(cols[0], &c0), (cols[1], &c1), (cols[2], &c2)] {
            for (r, line) in lines.iter().enumerate() {
                let y = col_area.y + r as u16;
                if y < col_area.bottom() {
                    buf.set_line(col_area.x, y, line, col_area.width);
                }
            }
        }
    }
}
