use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    layout::{Constraint, Direction, Layout, Margin, Rect},
    style::Style,
    widgets::Widget,
};

use crate::cli_tools::{CliToolsHandle, ToolIntent, ToolUpdate, ToolsState};
use crate::config::{load_config, save_config, HachiConfig};
use crate::daemon::{DaemonHandle, FanPreset, HardwareState, HardwareUpdate, PowerProfile};
use crate::fonts::{
    build_font_entries, format_pt_size, FontIntent, FontUpdate, FontsHandle, FontsState,
    InstallJobState,
};
use crate::processes::{
    build_visible_rows, IoNiceClass, ProcessDetail, ProcessHandle, ProcessInfo, ProcessSnapshot,
    ProcessSummary, ProcessUpdate, ProcessViewOptions, VisibleProcessRow, COMMON_SIGNALS,
};
use crate::telemetry::{TelemetryHandle, TelemetryHistory, TelemetrySnapshot};
use crate::toolbox::{ToolboxHandle, ToolboxIntent, ToolboxState, ToolboxUpdate};
use crate::ui::animation::SpringValue;
use crate::ui::font_modal::filter_font_entries;
use crate::ui::theme::{ThemePalette, ThemePreset};
use crate::ui::views_hardware::{render_hardware_view, HardwareViewProps};
use crate::ui::views_media_net::{render_media_net_view, MediaNetViewProps};
use crate::ui::views_processes::{
    render_processes_view, ProcessHitboxes, ProcessModal, ProcessesViewProps,
};
use crate::ui::views_system::{render_system_view, SystemViewProps, SYSTEM_ACTIONS};
use crate::ui::views_toolbox::{render_toolbox_view, ToolboxViewProps};
use crate::ui::widgets::{
    filter_commands, render_toast_banner, ActiveTab, BatteryKatana, CommandPalettePopup,
    FanCurveGraph, FanCurveTarget, HeaderBar, HelpPopup, LayoutHitboxes, PowerProfileSelector,
    StatusBar, ToastView, TAB_COUNT,
};
use crate::ui::{
    AmbientEngine, AmbientMode, EffectManager, FontFilterTab, FontModalState, FontStudioPopup,
    GlyphMode, HeaderLogoStyle, IconSet, UiDensity,
};

/// Legacy focus enum kept for compatibility
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusedPanel {
    PowerProfile,
    Battery,
    FanCurve,
}

/// Interactive edit state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditMode {
    None,
    Battery,
    FanCurve { point_index: usize },
}

/// Command palette state
#[derive(Debug, Clone, Default)]
pub struct CommandPaletteState {
    pub open: bool,
    pub query: String,
    pub selected: usize,
}

/// Spring-interpolated UI telemetry values for smooth 60 FPS animations
pub struct UiSprings {
    pub battery_charge: SpringValue,
    pub battery_limit: SpringValue,
    pub display_brightness: SpringValue,
    pub kbd_brightness: SpringValue,
    pub audio_sink_vol: SpringValue,
    pub audio_source_vol: SpringValue,
    pub cpu_pct: SpringValue,
    pub mem_pct: SpringValue,
    pub cpu_temp: SpringValue,
    pub cpu_freq: SpringValue,
    pub fan_rpm: SpringValue,
}

impl Default for UiSprings {
    fn default() -> Self {
        Self {
            battery_charge: SpringValue::standard(80.0),
            battery_limit: SpringValue::standard(80.0),
            display_brightness: SpringValue::standard(50.0),
            kbd_brightness: SpringValue::standard(1.0),
            audio_sink_vol: SpringValue::standard(50.0),
            audio_source_vol: SpringValue::standard(50.0),
            cpu_pct: SpringValue::standard(0.0),
            mem_pct: SpringValue::standard(0.0),
            cpu_temp: SpringValue::standard(45.0),
            cpu_freq: SpringValue::standard(1500.0),
            fan_rpm: SpringValue::standard(0.0),
        }
    }
}

impl UiSprings {
    fn update_all(&mut self, dt: f32, reduced_motion: bool) {
        self.battery_charge.update_or_snap(dt, reduced_motion);
        self.battery_limit.update_or_snap(dt, reduced_motion);
        self.display_brightness.update_or_snap(dt, reduced_motion);
        self.kbd_brightness.update_or_snap(dt, reduced_motion);
        self.audio_sink_vol.update_or_snap(dt, reduced_motion);
        self.audio_source_vol.update_or_snap(dt, reduced_motion);
        self.cpu_pct.update_or_snap(dt, reduced_motion);
        self.mem_pct.update_or_snap(dt, reduced_motion);
        self.cpu_temp.update_or_snap(dt, reduced_motion);
        self.cpu_freq.update_or_snap(dt, reduced_motion);
        self.fan_rpm.update_or_snap(dt, reduced_motion);
    }
}

#[derive(Debug, Clone)]
struct ToastState {
    message: String,
    is_error: bool,
    created_at: Instant,
}

const TOAST_LIFETIME_SECS: f32 = 4.0;

/// State for Tab 5: btop-style Processes Monitor
pub struct ProcessTabState {
    pub snapshot: ProcessSnapshot,
    pub frozen_snapshot: Option<ProcessSnapshot>,
    pub options: ProcessViewOptions,
    pub filter_editing: bool,
    pub selected_pid: Option<u32>,
    pub selected_idx: usize,
    pub scroll_offset: usize,
    pub follow_pid: bool,
    pub inspected_pid: Option<u32>,
    pub paused: bool,
    pub modal: ProcessModal,
    pub hitboxes: ProcessHitboxes,
    pub detail_cpu_spring: SpringValue,
    pub detail_mem_spring: SpringValue,
    pub snapshot_gen: u64,
    pub cache_gen: u64,
    pub cached_options: ProcessViewOptions,
    pub cached_rows: Vec<VisibleProcessRow>,
    pub cache_valid: bool,
}

impl Default for ProcessTabState {
    fn default() -> Self {
        Self {
            snapshot: ProcessSnapshot::default(),
            frozen_snapshot: None,
            options: ProcessViewOptions::default(),
            filter_editing: false,
            selected_pid: None,
            selected_idx: 0,
            scroll_offset: 0,
            follow_pid: false,
            inspected_pid: None,
            paused: false,
            modal: ProcessModal::None,
            hitboxes: ProcessHitboxes::default(),
            detail_cpu_spring: SpringValue::standard(0.0),
            detail_mem_spring: SpringValue::standard(0.0),
            snapshot_gen: 0,
            cache_gen: 0,
            cached_options: ProcessViewOptions::default(),
            cached_rows: Vec::new(),
            cache_valid: false,
        }
    }
}

impl ProcessTabState {
    pub fn active_snapshot(&self) -> &ProcessSnapshot {
        if self.paused {
            self.frozen_snapshot.as_ref().unwrap_or(&self.snapshot)
        } else {
            &self.snapshot
        }
    }

    pub fn mark_snapshot_changed(&mut self) {
        self.snapshot_gen = self.snapshot_gen.wrapping_add(1);
        self.cache_valid = false;
    }

    pub fn visible_rows(&self) -> Vec<VisibleProcessRow> {
        build_visible_rows(self.active_snapshot(), &self.options)
    }

    pub fn cached_visible_rows(&mut self) -> &[VisibleProcessRow] {
        if !self.cache_valid
            || self.cache_gen != self.snapshot_gen
            || self.cached_options != self.options
        {
            self.cached_rows = build_visible_rows(self.active_snapshot(), &self.options);
            self.cached_options = self.options.clone();
            self.cache_gen = self.snapshot_gen;
            self.cache_valid = true;
        }
        &self.cached_rows
    }

    pub fn sync_selection(&mut self) {
        let len = self.cached_visible_rows().len();
        if len == 0 {
            self.selected_idx = 0;
            self.scroll_offset = 0;
            if !self.follow_pid {
                self.selected_pid = None;
            }
            return;
        }

        if self.follow_pid {
            if let Some(pid) = self.selected_pid {
                if let Some(pos) = self.cached_rows.iter().position(|r| r.info.pid == pid) {
                    self.selected_idx = pos;
                } else {
                    self.selected_idx = self.selected_idx.min(len - 1);
                    self.selected_pid = Some(self.cached_rows[self.selected_idx].info.pid);
                }
            }
        } else {
            self.selected_idx = self.selected_idx.min(len - 1);
            self.selected_pid = Some(self.cached_rows[self.selected_idx].info.pid);
        }

        let page_h = self.hitboxes.visible_data_rows.max(1);
        if self.selected_idx < self.scroll_offset {
            self.scroll_offset = self.selected_idx;
        } else if self.selected_idx >= self.scroll_offset + page_h {
            self.scroll_offset = self.selected_idx.saturating_sub(page_h - 1);
        }
        self.scroll_offset = self.scroll_offset.min(len.saturating_sub(page_h));
    }

    pub fn selected_process(&mut self) -> Option<ProcessInfo> {
        let idx = self.selected_idx;
        self.cached_visible_rows().get(idx).map(|r| r.info.clone())
    }
}

/// Main application state
pub struct App {
    daemon: DaemonHandle,
    telemetry_handle: TelemetryHandle,
    cli_tools: CliToolsHandle,
    processes: ProcessHandle,
    toolbox_handle: ToolboxHandle,
    fonts_handle: FontsHandle,

    pub state: HardwareState,
    pub telemetry: TelemetrySnapshot,
    pub history: TelemetryHistory,
    pub tools: ToolsState,
    pub proc_tab: ProcessTabState,
    pub toolbox: ToolboxState,
    pub fonts: FontsState,

    pub active_tab: ActiveTab,
    pub panel_focus: [usize; TAB_COUNT],
    pub selected_profile: usize,
    pub fan_target: FanCurveTarget,
    pub fan_preset: FanPreset,
    pub edit_mode: EditMode,

    // Per-tab list/control cursors
    pub light_row: usize,
    pub gpu_idx: usize,
    pub tuned_idx: usize,
    pub sensor_scroll: usize,
    pub audio_idx: usize,
    pub wifi_idx: usize,
    pub bt_idx: usize,
    pub action_idx: usize,
    pub tb_scroll: [usize; 4],
    pub tb_updates_checking: bool,
    pub tb_ping_running: bool,
    pub tb_journal_warnings: bool,

    pub show_help: bool,
    pub palette_modal: CommandPaletteState,
    pub font_modal: FontModalState,
    toast: Option<ToastState>,

    pub effects: EffectManager,
    pub ambient: Option<AmbientEngine>,
    initial_ambient: AmbientMode,
    pub theme: ThemePalette,
    pub glyph_mode: GlyphMode,
    pub header_style: HeaderLogoStyle,
    pub density: UiDensity,
    pub reduced_motion: bool,
    persist_config: bool,
    pub should_quit: bool,

    pub springs: UiSprings,
    pub phase_secs: f32,
    pub rotor_angle: f32,
    boot_animated: bool,
    hitboxes: LayoutHitboxes,
}

impl App {
    pub fn new(
        daemon: DaemonHandle,
        telemetry_handle: TelemetryHandle,
        cli_tools: CliToolsHandle,
        processes: ProcessHandle,
        toolbox_handle: ToolboxHandle,
        fonts_handle: FontsHandle,
    ) -> Self {
        let cfg = load_config();
        Self::with_config(
            daemon,
            telemetry_handle,
            cli_tools,
            processes,
            toolbox_handle,
            fonts_handle,
            cfg,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn with_config(
        daemon: DaemonHandle,
        telemetry_handle: TelemetryHandle,
        cli_tools: CliToolsHandle,
        processes: ProcessHandle,
        toolbox_handle: ToolboxHandle,
        fonts_handle: FontsHandle,
        cfg: HachiConfig,
        persist_config: bool,
    ) -> Self {
        let fonts = FontsState {
            target: cfg.font_target,
            ..Default::default()
        };
        Self {
            daemon,
            telemetry_handle,
            cli_tools,
            processes,
            toolbox_handle,
            fonts_handle,
            state: HardwareState::default(),
            telemetry: TelemetrySnapshot::default(),
            history: TelemetryHistory::new(),
            tools: ToolsState::default(),
            proc_tab: ProcessTabState::default(),
            toolbox: ToolboxState::default(),
            fonts,
            active_tab: ActiveTab::Overview,
            panel_focus: [0; TAB_COUNT],
            selected_profile: 1,
            fan_target: FanCurveTarget::Cpu,
            fan_preset: FanPreset::Balanced,
            edit_mode: EditMode::None,
            light_row: 0,
            gpu_idx: 0,
            tuned_idx: 0,
            sensor_scroll: 0,
            audio_idx: 0,
            wifi_idx: 0,
            bt_idx: 0,
            action_idx: 0,
            tb_scroll: [0; 4],
            tb_updates_checking: false,
            tb_ping_running: false,
            tb_journal_warnings: false,
            show_help: false,
            palette_modal: CommandPaletteState::default(),
            font_modal: FontModalState::default(),
            toast: None,
            effects: EffectManager::new(),
            ambient: None,
            initial_ambient: cfg.ambient,
            theme: ThemePalette::from_preset(cfg.theme),
            glyph_mode: cfg.glyph_mode,
            header_style: cfg.header_style,
            density: cfg.density,
            reduced_motion: cfg.reduced_motion,
            persist_config,
            should_quit: false,
            springs: UiSprings::default(),
            phase_secs: 0.0,
            rotor_angle: 0.0,
            boot_animated: false,
            hitboxes: LayoutHitboxes::default(),
        }
    }

    /// Create an isolated `App` for deterministic rendering/unit tests without spawning actors.
    pub fn new_detached() -> Self {
        use std::path::PathBuf;
        let mut app = Self::with_config(
            DaemonHandle::detached(),
            TelemetryHandle::detached(),
            CliToolsHandle::detached(),
            ProcessHandle::detached(),
            ToolboxHandle::detached(),
            FontsHandle::detached(),
            HachiConfig::default(),
            false,
        );
        app.fonts.entries = build_font_entries(
            &[
                "MesloLGS NF".into(),
                "JetBrainsMono Nerd Font".into(),
                "Adwaita Mono".into(),
            ],
            &[
                "MesloLGS NF".into(),
                "JetBrainsMono Nerd Font".into(),
                "Adwaita Mono".into(),
            ],
        );
        app.fonts.active_family = "MesloLGS NF".into();
        app.fonts.active_size = 12.0;
        app.fonts.detected.ghostty = Some(PathBuf::from("/tmp/hachi-test-ghostty"));
        app.fonts.detected.kitty = Some(PathBuf::from("/tmp/hachi-test-kitty"));
        app.fonts.has_fc_list = true;
        app.fonts.has_curl = true;
        app.fonts.has_tar = true;
        app.state.connected = true;
        app.state.charge_limit = 80;
        app.state.kbd_max_brightness = 3;
        app.state.display_brightness = Some(75);
        app.state.fan_curve = crate::daemon::FanCurve::default_curve();
        app.telemetry.cpu_temp_c = Some(58.0);
        app.telemetry.primary_fan_rpm = 2400;
        app.telemetry.cpu_usage_pct = 24.0;
        app.telemetry.mem_used_mb = 8192;
        app.telemetry.mem_total_mb = 16384;
        app.telemetry.mem_pct = 50.0;
        app.telemetry.battery.present = true;
        app.telemetry.battery.capacity_pct = 79;
        app.telemetry.battery.status = "Not charging".into();
        app.telemetry.battery.ac_online = true;
        app.telemetry.battery.health_pct = 70.0;
        app.proc_tab.snapshot = sample_process_snapshot();
        app.proc_tab.mark_snapshot_changed();
        app.proc_tab.sync_selection();
        app.toolbox = sample_toolbox_state();
        app.init_ambient(120, 40);
        app
    }

    pub fn init_ambient(&mut self, width: u16, height: u16) {
        let density = ((width as usize * height as usize) / 75).clamp(16, 110);
        let mut engine = AmbientEngine::new(width, height, density);
        engine.set_mode(self.initial_ambient);
        self.ambient = Some(engine);
    }

    fn save_preferences(&self) {
        if !self.persist_config {
            return;
        }
        let cfg = HachiConfig {
            theme: self.theme.preset,
            ambient: self
                .ambient
                .as_ref()
                .map(|a| a.mode())
                .unwrap_or(self.initial_ambient),
            glyph_mode: self.glyph_mode,
            header_style: self.header_style,
            density: self.density,
            reduced_motion: self.reduced_motion,
            font_target: self.fonts.target,
        };
        save_config(&cfg);
    }

    /// Backwards-compatible alias for `init_ambient`
    pub fn init_sakura(&mut self, width: u16, height: u16) {
        self.init_ambient(width, height);
    }

    fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some(ToastState {
            message: msg.into(),
            is_error,
            created_at: Instant::now(),
        });
    }

    pub fn process_updates(&mut self) {
        while let Some(update) = self.daemon.try_recv() {
            match update {
                HardwareUpdate::StateRefresh(new_state) => {
                    self.state = new_state;
                    self.selected_profile = profile_to_idx(self.state.power_profile);
                    self.sync_springs();
                }
                HardwareUpdate::PowerProfileChanged(profile) => {
                    self.state.power_profile = profile;
                    self.selected_profile = profile_to_idx(profile);
                    self.set_toast(format!("Power profile -> {}", profile), false);
                }
                HardwareUpdate::AcProfileChanged(profile) => {
                    self.state.ac_profile = profile;
                    self.set_toast(format!("AC auto-profile -> {}", profile), false);
                }
                HardwareUpdate::BatteryProfileChanged(profile) => {
                    self.state.battery_profile = profile;
                    self.set_toast(format!("Battery auto-profile -> {}", profile), false);
                }
                HardwareUpdate::ChargeLimitChanged(limit) => {
                    self.state.charge_limit = limit;
                    self.springs.battery_limit.set_target(limit as f32);
                    self.set_toast(format!("Battery charge limit set to {}%", limit), false);
                }
                HardwareUpdate::FanCurveChanged(curve) => {
                    self.state.fan_curve = curve;
                }
                HardwareUpdate::DisplayBrightnessChanged(val) => {
                    self.state.display_brightness = Some(val);
                    self.springs.display_brightness.set_target(val as f32);
                }
                HardwareUpdate::KbdBrightnessChanged(val) => {
                    self.state.kbd_brightness = val;
                    self.springs.kbd_brightness.set_target(val as f32);
                }
                HardwareUpdate::ConnectionStatus(connected) => {
                    self.state.connected = connected;
                    if !connected {
                        self.set_toast("Disconnected from asusd D-Bus", true);
                    }
                }
                HardwareUpdate::Info(msg) => {
                    self.set_toast(msg, false);
                }
                HardwareUpdate::Error(err) => {
                    self.set_toast(err.to_string(), true);
                }
            }
        }

        if let Some(snap) = self.telemetry_handle.try_recv() {
            self.history.push_snapshot(&snap);
            self.telemetry = snap;
            self.sync_springs();
        }

        while let Some(update) = self.cli_tools.try_recv() {
            match update {
                ToolUpdate::Availability(avail) => {
                    self.tools.available = avail;
                }
                ToolUpdate::FullRefresh(state) => {
                    self.tools = *state;
                    self.sync_springs();
                }
                ToolUpdate::AudioUpdated(audio) => {
                    self.tools.audio = audio;
                    self.sync_springs();
                }
                ToolUpdate::WifiUpdated(wifi) => {
                    self.tools.wifi = wifi;
                }
                ToolUpdate::BluetoothUpdated(bt) => {
                    self.tools.bluetooth = bt;
                }
                ToolUpdate::RfkillUpdated(rfkill) => {
                    self.tools.rfkill = rfkill;
                }
                ToolUpdate::GpuUpdated(gpu) => {
                    self.tools.gpu = gpu;
                }
                ToolUpdate::TunedUpdated(tuned) => {
                    self.tools.tuned = tuned;
                }
                ToolUpdate::ServicesUpdated(services) => {
                    self.tools.services = services;
                }
                ToolUpdate::UpowerUpdated(upower) => {
                    self.tools.upower_extra = upower;
                }
                ToolUpdate::Toast { message, is_error } => {
                    self.set_toast(message, is_error);
                }
            }
        }

        while let Some(update) = self.processes.try_recv() {
            match update {
                ProcessUpdate::Snapshot(snap) => {
                    self.proc_tab.snapshot = *snap;
                    if !self.proc_tab.paused {
                        self.proc_tab.mark_snapshot_changed();
                        self.proc_tab.sync_selection();
                        self.sync_process_detail_springs();
                    }
                }
                ProcessUpdate::ActionResult { message, is_error } => {
                    self.set_toast(message, is_error);
                }
            }
        }

        while let Some(update) = self.toolbox_handle.try_recv() {
            match update {
                ToolboxUpdate::SysInfo(info) => {
                    self.toolbox.sysinfo = info;
                    self.tb_scroll[0] =
                        self.tb_scroll[0].min(self.toolbox.sysinfo.rows.len().saturating_sub(1));
                }
                ToolboxUpdate::Disks(disks) => {
                    self.toolbox.disks = disks;
                    self.tb_scroll[1] =
                        self.tb_scroll[1].min(self.toolbox.disks.len().saturating_sub(1));
                }
                ToolboxUpdate::Health(health) => {
                    self.toolbox.health = health;
                    self.tb_scroll[2] =
                        self.tb_scroll[2].min(self.toolbox.health.journal.len().saturating_sub(1));
                }
                ToolboxUpdate::Net(mut net) => {
                    net.ping_lan = self.toolbox.net.ping_lan.take();
                    net.ping_wan = self.toolbox.net.ping_wan.take();
                    self.toolbox.net = net;
                    self.tb_scroll[3] =
                        self.tb_scroll[3].min(self.toolbox.net.sockets.len().saturating_sub(1));
                }
                ToolboxUpdate::Ping { lan, wan } => {
                    self.toolbox.net.ping_lan = lan;
                    self.toolbox.net.ping_wan = wan;
                    self.tb_ping_running = false;
                }
                ToolboxUpdate::Updates(updates) => {
                    self.toolbox.updates = updates;
                    self.tb_updates_checking = false;
                }
                ToolboxUpdate::Toast { message, is_error } => {
                    if message.contains("No supported package manager") {
                        self.tb_updates_checking = false;
                    }
                    self.set_toast(message, is_error);
                }
            }
        }

        while let Some(update) = self.fonts_handle.try_recv() {
            match update {
                FontUpdate::StateRefreshed(mut new_state) => {
                    let prev_target = self.fonts.target;
                    let prev_job = self.fonts.install_job.clone();
                    new_state.target = prev_target;
                    new_state.install_job = prev_job;
                    self.fonts = *new_state;
                    let matches_len = filter_font_entries(
                        &self.fonts.entries,
                        self.font_modal.filter_tab,
                        &self.font_modal.query,
                    )
                    .len();
                    self.font_modal.sync_selection(matches_len);
                }
                FontUpdate::Applied {
                    family,
                    size,
                    summary,
                } => {
                    self.fonts.active_family = family.clone();
                    self.fonts.active_size = size;
                    self.effects
                        .trigger_action_pulse(self.hitboxes.content_area, self.theme.primary);
                    self.set_toast(
                        format!(
                            "Font -> {} {}pt ({})",
                            family,
                            format_pt_size(size),
                            summary
                        ),
                        false,
                    );
                }
                FontUpdate::InstallProgress {
                    id,
                    display_name,
                    stage,
                } => {
                    self.fonts.install_job = InstallJobState::Running {
                        id,
                        display_name,
                        stage,
                    };
                }
                FontUpdate::InstallFinished {
                    id: _,
                    family: _,
                    success,
                    message,
                } => {
                    self.fonts.install_job = InstallJobState::Idle;
                    self.set_toast(message, !success);
                }
                FontUpdate::Toast { message, is_error } => {
                    self.set_toast(message, is_error);
                }
            }
        }

        if let Some(ref t) = self.toast {
            if t.created_at.elapsed().as_secs_f32() > TOAST_LIFETIME_SECS {
                self.toast = None;
            }
        }
    }

    fn sync_process_detail_springs(&mut self) {
        if let Some(pid) = self.proc_tab.inspected_pid {
            let targets = {
                let snap = self.proc_tab.active_snapshot();
                let cores = snap.summary.num_cores.max(1) as f32;
                snap.processes.iter().find(|p| p.pid == pid).map(|p| {
                    let cpu_val = if self.proc_tab.options.per_core_cpu {
                        p.cpu_pct_total * cores
                    } else {
                        p.cpu_pct_total
                    };
                    (cpu_val, p.mem_pct)
                })
            };
            if let Some((cpu_val, mem_pct)) = targets {
                self.proc_tab.detail_cpu_spring.set_target(cpu_val);
                self.proc_tab.detail_mem_spring.set_target(mem_pct);
            }
        }
    }

    fn sync_springs(&mut self) {
        let bat = if self.telemetry.battery.present {
            self.telemetry.battery.capacity_pct as f32
        } else {
            self.state.charge_limit as f32
        };
        self.springs.battery_charge.set_target(bat);
        self.springs
            .battery_limit
            .set_target(self.state.charge_limit as f32);

        if let Some(b) = self
            .state
            .display_brightness
            .or(self.telemetry.backlight_pct)
        {
            self.springs.display_brightness.set_target(b as f32);
        }

        let kbd = self
            .telemetry
            .kbd_backlight_level
            .unwrap_or(self.state.kbd_brightness);
        self.springs.kbd_brightness.set_target(kbd as f32);

        self.springs
            .audio_sink_vol
            .set_target(self.tools.audio.sink_volume as f32);
        self.springs
            .audio_source_vol
            .set_target(self.tools.audio.source_volume as f32);

        self.springs
            .cpu_pct
            .set_target(self.telemetry.cpu_usage_pct);
        self.springs.mem_pct.set_target(self.telemetry.mem_pct);
        self.springs
            .cpu_temp
            .set_target(self.telemetry.cpu_temp_c.unwrap_or(45.0));
        self.springs
            .cpu_freq
            .set_target(self.telemetry.cpu_freq_mhz as f32);
        self.springs
            .fan_rpm
            .set_target(self.telemetry.primary_fan_rpm as f32);

        if let Some(ref mut amb) = self.ambient {
            let heat = ((self.telemetry.cpu_temp_c.unwrap_or(45.0) - 38.0) / 52.0).clamp(0.0, 1.0);
            amb.set_thermal_heat(heat);
        }
    }

    pub fn tick(&mut self, delta: Duration) {
        let dt = delta.as_secs_f32().clamp(0.0, 0.05);
        self.phase_secs += dt;
        self.springs.update_all(dt, self.reduced_motion);
        self.proc_tab
            .detail_cpu_spring
            .update_or_snap(dt, self.reduced_motion);
        self.proc_tab
            .detail_mem_spring
            .update_or_snap(dt, self.reduced_motion);

        let rpm = self.springs.fan_rpm.value();
        let spin_rate = if rpm > 50.0 {
            3.0 + (rpm / 350.0).min(18.0)
        } else {
            0.0
        };
        self.rotor_angle += dt * spin_rate;

        if !self.reduced_motion {
            if let Some(ref mut amb) = self.ambient {
                amb.update(delta);
            }
        }
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        if let Some(ref mut amb) = self.ambient {
            amb.resize(width, height);
        }
    }

    pub fn shutdown(&self) {
        self.daemon.shutdown();
        self.telemetry_handle.shutdown();
        self.cli_tools.shutdown();
        self.processes.shutdown();
        self.toolbox_handle.shutdown();
        self.fonts_handle.shutdown();
    }

    // =========================================================================
    // Keyboard & Mouse Input Handling
    // =========================================================================

    pub fn handle_key(&mut self, key: KeyEvent) {
        // Always allow Ctrl+C quit
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }

        // Ctrl+P toggles Command Palette globally (unless editing or inside process modals)
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && key.code == KeyCode::Char('p')
            && self.edit_mode == EditMode::None
            && !self.proc_tab.filter_editing
            && self.proc_tab.modal == ProcessModal::None
        {
            self.toggle_command_palette();
            return;
        }

        // Command palette modal input takes priority when open
        if self.palette_modal.open {
            self.handle_palette_key(key);
            return;
        }

        // Nerd Font Studio modal input takes priority when open
        if self.font_modal.open {
            self.handle_font_modal_key(key);
            return;
        }

        // Processes tab modals & inline filter capture priority
        if self.active_tab == ActiveTab::Processes {
            if self.proc_tab.modal != ProcessModal::None {
                self.handle_process_modal_key(key);
                return;
            }
            if self.proc_tab.filter_editing {
                self.handle_process_filter_key(key);
                return;
            }
        }

        // Global shortcuts when not in active edit mode
        match key.code {
            KeyCode::Esc => {
                if self.show_help {
                    self.show_help = false;
                } else if self.edit_mode != EditMode::None {
                    self.edit_mode = EditMode::None;
                } else if self.active_tab == ActiveTab::Processes
                    && self.proc_tab.inspected_pid.is_some()
                {
                    self.set_inspected_process(None);
                }
                return;
            }
            KeyCode::Char('?') if self.edit_mode == EditMode::None => {
                self.show_help = !self.show_help;
                if self.show_help {
                    let modal = centered_rect(72, 66, self.hitboxes.content_area);
                    self.effects.trigger_modal_open(modal);
                }
                return;
            }
            KeyCode::Char('q') if self.edit_mode == EditMode::None && !self.show_help => {
                self.should_quit = true;
                return;
            }
            KeyCode::Char(':') if self.edit_mode == EditMode::None && !self.show_help => {
                self.toggle_command_palette();
                return;
            }
            _ => {}
        }

        if self.show_help {
            return;
        }

        match self.edit_mode {
            EditMode::Battery => self.handle_battery_edit(key),
            EditMode::FanCurve { point_index } => self.handle_fan_curve_edit(key, point_index),
            EditMode::None => self.handle_normal_key(key),
        }
    }

    fn toggle_command_palette(&mut self) {
        self.palette_modal.open = !self.palette_modal.open;
        if self.palette_modal.open {
            self.show_help = false;
            self.font_modal.open = false;
            self.palette_modal.query.clear();
            self.palette_modal.selected = 0;
            let modal = centered_rect(64, 62, self.hitboxes.content_area);
            self.effects.trigger_modal_open(modal);
        }
    }

    fn open_font_studio(&mut self) {
        self.show_help = false;
        self.palette_modal.open = false;
        self.font_modal.open = true;
        self.font_modal.search_focused = false;
        self.font_modal.query.clear();
        self.font_modal.filter_tab = FontFilterTab::All;
        let active_idx = self
            .fonts
            .entries
            .iter()
            .position(|e| {
                e.family_name
                    .eq_ignore_ascii_case(&self.fonts.active_family)
                    || e.display_name
                        .eq_ignore_ascii_case(&self.fonts.active_family)
            })
            .unwrap_or(0);
        self.font_modal.selected = active_idx;
        self.font_modal.sync_selection(self.fonts.entries.len());
        self.fonts_handle.send(FontIntent::Refresh);
        self.effects.trigger_modal_open(self.hitboxes.content_area);
    }

    fn adjust_font_size(&mut self, delta: f32) {
        let next = (((self.fonts.active_size + delta) * 2.0).round() / 2.0).clamp(7.0, 28.0);
        self.fonts.active_size = next;
        self.fonts_handle.send(FontIntent::AdjustSize {
            size: next,
            target: self.fonts.target,
        });
    }

    fn handle_font_modal_key(&mut self, key: KeyEvent) {
        let filtered_len = filter_font_entries(
            &self.fonts.entries,
            self.font_modal.filter_tab,
            &self.font_modal.query,
        )
        .len();
        let page = self.font_modal.visible_rows.max(6);

        if self.font_modal.search_focused {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => {
                    self.font_modal.search_focused = false;
                }
                KeyCode::Backspace => {
                    self.font_modal.query.pop();
                    self.font_modal.selected = 0;
                    self.font_modal.scroll = 0;
                }
                KeyCode::Up => {
                    self.font_modal.selected = self.font_modal.selected.saturating_sub(1);
                    self.font_modal.sync_selection(filtered_len);
                }
                KeyCode::Down => {
                    if filtered_len > 0 {
                        self.font_modal.selected =
                            (self.font_modal.selected + 1).min(filtered_len - 1);
                    }
                    self.font_modal.sync_selection(filtered_len);
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.font_modal.query.push(c);
                    self.font_modal.selected = 0;
                    self.font_modal.scroll = 0;
                }
                _ => {}
            }
            return;
        }

        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.font_modal.open = false;
            }
            KeyCode::Char('/') => {
                self.font_modal.search_focused = true;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.font_modal.selected = self.font_modal.selected.saturating_sub(1);
                self.font_modal.sync_selection(filtered_len);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if filtered_len > 0 {
                    self.font_modal.selected = (self.font_modal.selected + 1).min(filtered_len - 1);
                }
                self.font_modal.sync_selection(filtered_len);
            }
            KeyCode::PageUp => {
                self.font_modal.selected = self.font_modal.selected.saturating_sub(page);
                self.font_modal.sync_selection(filtered_len);
            }
            KeyCode::PageDown => {
                if filtered_len > 0 {
                    self.font_modal.selected =
                        (self.font_modal.selected + page).min(filtered_len - 1);
                }
                self.font_modal.sync_selection(filtered_len);
            }
            KeyCode::Home => {
                self.font_modal.selected = 0;
                self.font_modal.sync_selection(filtered_len);
            }
            KeyCode::End => {
                if filtered_len > 0 {
                    self.font_modal.selected = filtered_len - 1;
                }
                self.font_modal.sync_selection(filtered_len);
            }
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                self.font_modal.filter_tab = self.font_modal.filter_tab.next();
                self.font_modal.selected = 0;
                self.font_modal.scroll = 0;
            }
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => {
                self.font_modal.filter_tab = self.font_modal.filter_tab.prev();
                self.font_modal.selected = 0;
                self.font_modal.scroll = 0;
            }
            KeyCode::Char('t') => {
                self.fonts.target = self
                    .fonts
                    .target
                    .cycle_available(&self.fonts.detected, true);
                self.save_preferences();
                self.set_toast(
                    format!("Font target -> {}", self.fonts.target.label()),
                    false,
                );
            }
            KeyCode::Char('+') | KeyCode::Char('=') => {
                self.adjust_font_size(0.5);
            }
            KeyCode::Char('-') | KeyCode::Char('_') => {
                self.adjust_font_size(-0.5);
            }
            KeyCode::Char('g') => {
                self.execute_command("glyph_cycle");
            }
            KeyCode::Char('L') => {
                self.execute_command("header_style_cycle");
            }
            KeyCode::Char('d') => {
                self.execute_command("density_toggle");
            }
            KeyCode::Char('c') => {
                self.execute_command("theme_cycle");
            }
            KeyCode::Char('r') => {
                self.fonts_handle.send(FontIntent::Refresh);
                self.set_toast("Refreshing Fontconfig catalog…", false);
            }
            KeyCode::Char('i') => {
                let item = filter_font_entries(
                    &self.fonts.entries,
                    self.font_modal.filter_tab,
                    &self.font_modal.query,
                )
                .get(self.font_modal.selected)
                .cloned()
                .cloned();
                if let Some(entry) = item {
                    if entry.installed {
                        self.set_toast(
                            format!("{} is already installed", entry.display_name),
                            false,
                        );
                    } else if entry.archive_name.is_some() {
                        self.start_font_install(entry.id, entry.display_name, false);
                    }
                }
            }
            KeyCode::Enter => {
                let item = filter_font_entries(
                    &self.fonts.entries,
                    self.font_modal.filter_tab,
                    &self.font_modal.query,
                )
                .get(self.font_modal.selected)
                .cloned()
                .cloned();
                if let Some(entry) = item {
                    if entry.installed {
                        self.fonts.active_family = entry.family_name.clone();
                        self.fonts_handle.send(FontIntent::ApplyFont {
                            family: entry.family_name,
                            size: self.fonts.active_size,
                            target: self.fonts.target,
                        });
                    } else if entry.archive_name.is_some() {
                        self.start_font_install(entry.id, entry.display_name, true);
                    }
                }
            }
            _ => {}
        }
    }

    fn start_font_install(&mut self, id: String, display_name: String, apply_after: bool) {
        if !matches!(self.fonts.install_job, InstallJobState::Idle) {
            self.set_toast("A Nerd Font installation is already running", false);
            return;
        }
        self.fonts.install_job = InstallJobState::Running {
            id: id.clone(),
            display_name: display_name.clone(),
            stage: "Starting download…".into(),
        };
        self.fonts_handle.send(FontIntent::InstallFont {
            id,
            apply_after,
            size: self.fonts.active_size,
            target: self.fonts.target,
        });
        self.set_toast(format!("Installing {}…", display_name), false);
    }

    fn handle_palette_key(&mut self, key: KeyEvent) {
        let matches = filter_commands(&self.palette_modal.query);
        let len = matches.len();

        match key.code {
            KeyCode::Esc => {
                self.palette_modal.open = false;
            }
            KeyCode::Up | KeyCode::BackTab => {
                if len > 0 {
                    self.palette_modal.selected = self
                        .palette_modal
                        .selected
                        .checked_sub(1)
                        .unwrap_or(len - 1);
                }
            }
            KeyCode::Down | KeyCode::Tab => {
                if len > 0 {
                    self.palette_modal.selected = (self.palette_modal.selected + 1) % len;
                }
            }
            KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if len > 0 {
                    self.palette_modal.selected = self
                        .palette_modal
                        .selected
                        .checked_sub(1)
                        .unwrap_or(len - 1);
                }
            }
            KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if len > 0 {
                    self.palette_modal.selected = (self.palette_modal.selected + 1) % len;
                }
            }
            KeyCode::Backspace => {
                self.palette_modal.query.pop();
                self.palette_modal.selected = 0;
            }
            KeyCode::Enter => {
                if let Some(cmd) = matches.get(self.palette_modal.selected) {
                    let id = cmd.id;
                    self.palette_modal.open = false;
                    self.execute_command(id);
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.palette_modal.query.push(c);
                self.palette_modal.selected = 0;
            }
            _ => {}
        }
    }

    fn handle_normal_key(&mut self, key: KeyEvent) {
        // Tab switches (1-5, [, ]) always work in normal mode
        match key.code {
            KeyCode::Char('1') => {
                self.switch_tab(ActiveTab::Overview);
                return;
            }
            KeyCode::Char('2') => {
                self.switch_tab(ActiveTab::Hardware);
                return;
            }
            KeyCode::Char('3') => {
                self.switch_tab(ActiveTab::MediaNet);
                return;
            }
            KeyCode::Char('4') => {
                self.switch_tab(ActiveTab::System);
                return;
            }
            KeyCode::Char('5') => {
                self.switch_tab(ActiveTab::Processes);
                return;
            }
            KeyCode::Char('6') => {
                self.switch_tab(ActiveTab::Toolbox);
                return;
            }
            KeyCode::Char(']') => {
                self.switch_tab(self.active_tab.next());
                return;
            }
            KeyCode::Char('[') => {
                self.switch_tab(self.active_tab.prev());
                return;
            }
            KeyCode::Tab => {
                self.cycle_panel(true);
                return;
            }
            KeyCode::BackTab => {
                self.cycle_panel(false);
                return;
            }
            KeyCode::Char('m') => {
                self.execute_command("motion_toggle");
                return;
            }
            _ => {}
        }

        // Processes tab owns btop single-letter shortcuts (t, s, r, h, l, etc.)
        if self.active_tab == ActiveTab::Processes {
            self.handle_processes_key(key);
            return;
        }

        match key.code {
            KeyCode::Char('L') => {
                self.cycle_panel(true);
                return;
            }
            KeyCode::Char('H') => {
                self.cycle_panel(false);
                return;
            }
            KeyCode::Char('s') => {
                self.execute_command("fx_cycle");
                return;
            }
            KeyCode::Char('t') => {
                self.execute_command("theme_cycle");
                return;
            }
            KeyCode::Char('f') => {
                self.open_font_studio();
                return;
            }
            KeyCode::Char('d') => {
                self.execute_command("density_toggle");
                return;
            }
            KeyCode::Char('r') => {
                self.execute_command("refresh_all");
                return;
            }
            _ => {}
        }

        // Per-tab dispatch
        match self.active_tab {
            ActiveTab::Overview => self.handle_overview_key(key),
            ActiveTab::Hardware => self.handle_hardware_key(key),
            ActiveTab::MediaNet => self.handle_media_net_key(key),
            ActiveTab::System => self.handle_system_key(key),
            ActiveTab::Processes => {}
            ActiveTab::Toolbox => self.handle_toolbox_key(key),
        }
    }

    fn switch_tab(&mut self, next: ActiveTab) {
        if next == self.active_tab {
            return;
        }
        let going_right = next.index() > self.active_tab.index();
        self.active_tab = next;
        self.processes.set_active(next == ActiveTab::Processes);
        self.toolbox_handle.set_active(next == ActiveTab::Toolbox);
        self.effects
            .trigger_tab_transition(self.hitboxes.content_area, going_right, self.theme.bg);
        if let Some(ref mut amb) = self.ambient {
            amb.trigger_gust(1.0);
        }
    }

    fn panel_count_for_tab(tab: ActiveTab) -> usize {
        match tab {
            ActiveTab::Overview => 3,
            ActiveTab::Hardware => 4,
            ActiveTab::MediaNet => 3,
            ActiveTab::System => 4,
            ActiveTab::Processes => 1,
            ActiveTab::Toolbox => 4,
        }
    }

    fn current_panel(&self) -> usize {
        self.panel_focus[self.active_tab.index()]
    }

    fn cycle_panel(&mut self, forward: bool) {
        let idx = self.active_tab.index();
        let count = Self::panel_count_for_tab(self.active_tab);
        let cur = self.panel_focus[idx];
        let next = if forward {
            (cur + 1) % count
        } else {
            (cur + count - 1) % count
        };
        self.panel_focus[idx] = next;
        if let Some(&rect) = self.hitboxes.panel_rects.get(next) {
            self.effects.trigger_focus_glint(rect, self.theme.primary);
        }
    }

    fn handle_overview_key(&mut self, key: KeyEvent) {
        let panel = self.current_panel();
        match panel {
            0 => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.selected_profile = self.selected_profile.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.selected_profile = (self.selected_profile + 1).min(2);
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    let prof = idx_to_profile(self.selected_profile);
                    self.apply_power_profile(prof);
                }
                KeyCode::Char('a') => {
                    let next = self.state.ac_profile.cycle_next();
                    self.state.ac_profile = next;
                    self.daemon.set_ac_profile(next);
                }
                KeyCode::Char('b') => {
                    let next = self.state.battery_profile.cycle_next();
                    self.state.battery_profile = next;
                    self.daemon.set_battery_profile(next);
                }
                _ => {}
            },
            1 => match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.edit_mode = EditMode::Battery;
                }
                KeyCode::Char('o') => {
                    self.execute_command("bat_oneshot");
                }
                _ => {}
            },
            2 => match key.code {
                KeyCode::Char('c') => {
                    self.fan_target = self.fan_target.toggle();
                    self.set_toast(
                        format!("Viewing {} fan curve", self.fan_target.label()),
                        false,
                    );
                }
                KeyCode::Char('p') => {
                    self.apply_next_fan_preset();
                }
                KeyCode::Char('e') => {
                    self.state.fan_curve.enabled = !self.state.fan_curve.enabled;
                    self.daemon
                        .set_fan_curve_enabled(self.state.fan_curve.enabled);
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.edit_mode = EditMode::FanCurve { point_index: 0 };
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn handle_battery_edit(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Left | KeyCode::Char('h') => {
                self.state.charge_limit = self.state.charge_limit.saturating_sub(5).max(20);
                self.springs
                    .battery_limit
                    .set_target(self.state.charge_limit as f32);
            }
            KeyCode::Right | KeyCode::Char('l') => {
                self.state.charge_limit = (self.state.charge_limit + 5).min(100);
                self.springs
                    .battery_limit
                    .set_target(self.state.charge_limit as f32);
            }
            KeyCode::Enter => {
                self.daemon.set_charge_limit(self.state.charge_limit);
                self.edit_mode = EditMode::None;
                if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                    self.effects.trigger_action_pulse(r, self.theme.success);
                }
            }
            _ => {}
        }
    }

    fn handle_fan_curve_edit(&mut self, key: KeyEvent, point_index: usize) {
        let len = match self.fan_target {
            FanCurveTarget::Cpu => self.state.fan_curve.cpu_curve.len(),
            FanCurveTarget::Gpu => self.state.fan_curve.gpu_curve.len(),
        };
        if len == 0 {
            self.edit_mode = EditMode::None;
            return;
        }

        match key.code {
            KeyCode::Left | KeyCode::Char('h') => {
                if point_index > 0 {
                    self.edit_mode = EditMode::FanCurve {
                        point_index: point_index - 1,
                    };
                }
            }
            KeyCode::Right | KeyCode::Char('l') => {
                if point_index + 1 < len {
                    self.edit_mode = EditMode::FanCurve {
                        point_index: point_index + 1,
                    };
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let pts = match self.fan_target {
                    FanCurveTarget::Cpu => &mut self.state.fan_curve.cpu_curve,
                    FanCurveTarget::Gpu => &mut self.state.fan_curve.gpu_curve,
                };
                if let Some(point) = pts.get_mut(point_index) {
                    point.speed = (point.speed + 5).min(100);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let pts = match self.fan_target {
                    FanCurveTarget::Cpu => &mut self.state.fan_curve.cpu_curve,
                    FanCurveTarget::Gpu => &mut self.state.fan_curve.gpu_curve,
                };
                if let Some(point) = pts.get_mut(point_index) {
                    point.speed = point.speed.saturating_sub(5);
                }
            }
            KeyCode::Char('p') => {
                self.apply_next_fan_preset();
            }
            KeyCode::Char('c') => {
                self.fan_target = self.fan_target.toggle();
            }
            KeyCode::Enter => {
                self.daemon.set_fan_curve(self.state.fan_curve.clone());
                self.edit_mode = EditMode::None;
            }
            _ => {}
        }
    }

    fn apply_next_fan_preset(&mut self) {
        self.fan_preset = self.fan_preset.next();
        let pts = self.fan_preset.points();
        match self.fan_target {
            FanCurveTarget::Cpu => self.state.fan_curve.cpu_curve = pts,
            FanCurveTarget::Gpu => self.state.fan_curve.gpu_curve = pts,
        }
        self.daemon.set_fan_curve(self.state.fan_curve.clone());
        self.set_toast(
            format!(
                "Applied {} preset to {} curve",
                self.fan_preset.label(),
                self.fan_target.label()
            ),
            false,
        );
    }

    fn handle_hardware_key(&mut self, key: KeyEvent) {
        let panel = self.current_panel();
        match panel {
            0 => match key.code {
                KeyCode::Up | KeyCode::Down | KeyCode::Char('k') | KeyCode::Char('j') => {
                    self.light_row = 1 - self.light_row;
                }
                KeyCode::Left | KeyCode::Char('h') => {
                    if self.light_row == 0 {
                        self.adjust_display_brightness(-5);
                    } else {
                        self.adjust_kbd_brightness(-1);
                    }
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    if self.light_row == 0 {
                        self.adjust_display_brightness(5);
                    } else {
                        self.adjust_kbd_brightness(1);
                    }
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    if self.light_row == 1 {
                        self.execute_command("kbd_cycle");
                    }
                }
                _ => {}
            },
            1 => {
                let len = self.tools.gpu.supported_modes.len();
                if len > 0 {
                    match key.code {
                        KeyCode::Up | KeyCode::Char('k') => {
                            self.gpu_idx = self.gpu_idx.saturating_sub(1);
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            self.gpu_idx = (self.gpu_idx + 1).min(len - 1);
                        }
                        KeyCode::Enter | KeyCode::Char(' ') => {
                            if let Some(mode) = self.tools.gpu.supported_modes.get(self.gpu_idx) {
                                self.cli_tools.send(ToolIntent::GpuSetMode(mode.clone()));
                            }
                        }
                        _ => {}
                    }
                }
            }
            2 => {
                let len = self.tools.tuned.available_profiles.len();
                if len > 0 {
                    match key.code {
                        KeyCode::Up | KeyCode::Char('k') => {
                            self.tuned_idx = self.tuned_idx.saturating_sub(1);
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            self.tuned_idx = (self.tuned_idx + 1).min(len - 1);
                        }
                        KeyCode::Enter | KeyCode::Char(' ') => {
                            if let Some(prof) =
                                self.tools.tuned.available_profiles.get(self.tuned_idx)
                            {
                                self.cli_tools
                                    .send(ToolIntent::TunedSetProfile(prof.clone()));
                            }
                        }
                        _ => {}
                    }
                }
            }
            3 => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.sensor_scroll = self.sensor_scroll.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    let max_s = self.telemetry.temps.len().saturating_sub(1);
                    self.sensor_scroll = (self.sensor_scroll + 1).min(max_s);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn handle_media_net_key(&mut self, key: KeyEvent) {
        let panel = self.current_panel();
        match panel {
            0 => {
                let max_idx = 1 + self.tools.audio.sinks.len();
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.audio_idx = self.audio_idx.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.audio_idx = (self.audio_idx + 1).min(max_idx);
                    }
                    KeyCode::Left | KeyCode::Char('h') => {
                        if self.audio_idx == 0 {
                            self.cli_tools.send(ToolIntent::AudioSinkVolumeDelta(-5));
                        } else if self.audio_idx == 1 {
                            self.cli_tools.send(ToolIntent::AudioSourceVolumeDelta(-5));
                        }
                    }
                    KeyCode::Right | KeyCode::Char('l') => {
                        if self.audio_idx == 0 {
                            self.cli_tools.send(ToolIntent::AudioSinkVolumeDelta(5));
                        } else if self.audio_idx == 1 {
                            self.cli_tools.send(ToolIntent::AudioSourceVolumeDelta(5));
                        }
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        if self.audio_idx == 0 {
                            self.cli_tools.send(ToolIntent::AudioSinkToggleMute);
                        } else if self.audio_idx == 1 {
                            self.cli_tools.send(ToolIntent::AudioSourceToggleMute);
                        } else if let Some(sink) = self.tools.audio.sinks.get(self.audio_idx - 2) {
                            self.cli_tools
                                .send(ToolIntent::AudioSetDefaultSink(sink.id));
                        }
                    }
                    _ => {}
                }
            }
            1 => {
                let max_idx = self.tools.wifi.networks.len();
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.wifi_idx = self.wifi_idx.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.wifi_idx = (self.wifi_idx + 1).min(max_idx);
                    }
                    KeyCode::Char('R') => {
                        self.cli_tools.send(ToolIntent::WifiRescan);
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        if self.wifi_idx == 0 {
                            let target = !self.tools.wifi.radio_enabled;
                            self.cli_tools.send(ToolIntent::WifiToggleRadio(target));
                        } else if let Some(net) = self.tools.wifi.networks.get(self.wifi_idx - 1) {
                            self.cli_tools
                                .send(ToolIntent::WifiConnect(net.ssid.clone()));
                        }
                    }
                    _ => {}
                }
            }
            2 => {
                let max_idx = self.tools.bluetooth.devices.len();
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.bt_idx = self.bt_idx.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.bt_idx = (self.bt_idx + 1).min(max_idx);
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        if self.bt_idx == 0 {
                            let target = !self.tools.bluetooth.powered;
                            self.cli_tools.send(ToolIntent::BtTogglePower(target));
                        } else if let Some(dev) = self.tools.bluetooth.devices.get(self.bt_idx - 1)
                        {
                            self.cli_tools.send(ToolIntent::BtToggleConnect {
                                mac: dev.mac.clone(),
                                connect: !dev.connected,
                            });
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn handle_system_key(&mut self, key: KeyEvent) {
        if self.current_panel() == 3 {
            let max_idx = SYSTEM_ACTIONS.len().saturating_sub(1);
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.action_idx = self.action_idx.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.action_idx = (self.action_idx + 1).min(max_idx);
                }
                KeyCode::Left | KeyCode::Char('h') => {
                    self.cycle_system_appearance(false);
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    self.cycle_system_appearance(true);
                }
                KeyCode::Enter | KeyCode::Char(' ') => {
                    if let Some((cmd_id, _)) = SYSTEM_ACTIONS.get(self.action_idx) {
                        self.execute_command(cmd_id);
                    }
                }
                _ => {}
            }
        }
    }

    fn cycle_system_appearance(&mut self, forward: bool) {
        let Some((cmd_id, _)) = SYSTEM_ACTIONS.get(self.action_idx) else {
            return;
        };
        match *cmd_id {
            "font_studio" => self.adjust_font_size(if forward { 0.5 } else { -0.5 }),
            "theme_cycle" => {
                let next = if forward {
                    self.theme.preset.next()
                } else {
                    self.theme.preset.prev()
                };
                self.set_theme_preset(next);
            }
            "glyph_cycle" => {
                self.glyph_mode = if forward {
                    self.glyph_mode.next()
                } else {
                    self.glyph_mode.prev()
                };
                self.save_preferences();
                self.set_toast(format!("Glyph Pack -> {}", self.glyph_mode.name()), false);
            }
            "header_style_cycle" => {
                self.header_style = if forward {
                    self.header_style.next()
                } else {
                    self.header_style.prev()
                };
                self.save_preferences();
                self.set_toast(
                    format!("Header Logo -> {}", self.header_style.name()),
                    false,
                );
            }
            "density_toggle" => self.execute_command("density_toggle"),
            "fx_cycle" => self.execute_command("fx_cycle"),
            _ => {}
        }
    }

    fn set_theme_preset(&mut self, preset: ThemePreset) {
        self.theme = ThemePalette::from_preset(preset);
        self.effects
            .trigger_action_pulse(self.hitboxes.content_area, self.theme.primary);
        self.save_preferences();
        self.set_toast(format!("Theme -> {}", preset.name()), false);
    }

    fn toolbox_panel_len(&self, panel: usize) -> usize {
        match panel {
            0 => self.toolbox.sysinfo.rows.len(),
            1 => self.toolbox.disks.len(),
            2 => self.toolbox.health.journal.len(),
            3 => self.toolbox.net.sockets.len(),
            _ => 0,
        }
    }

    fn handle_toolbox_key(&mut self, key: KeyEvent) {
        let p = self.current_panel();
        let len = self.toolbox_panel_len(p);
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                if len > 0 {
                    self.tb_scroll[p] = (self.tb_scroll[p] + 1).min(len - 1);
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.tb_scroll[p] = self.tb_scroll[p].saturating_sub(1);
            }
            KeyCode::PageDown => {
                if len > 0 {
                    self.tb_scroll[p] = (self.tb_scroll[p] + 8).min(len - 1);
                }
            }
            KeyCode::PageUp => {
                self.tb_scroll[p] = self.tb_scroll[p].saturating_sub(8);
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.tb_scroll[p] = 0;
            }
            KeyCode::End | KeyCode::Char('G') => {
                if len > 0 {
                    self.tb_scroll[p] = len - 1;
                }
            }
            KeyCode::Enter if p == 0 => {
                self.execute_command("fastfetch_refresh");
            }
            KeyCode::Char('u') => {
                self.execute_command("updates_check");
            }
            KeyCode::Char('p') => {
                self.execute_command("net_ping");
            }
            KeyCode::Char('e') if p == 2 => {
                self.execute_command("journal_toggle");
            }
            _ => {}
        }
    }

    fn set_inspected_process(&mut self, pid: Option<u32>) {
        self.proc_tab.inspected_pid = pid;
        self.processes.set_inspected_pid(pid);
        if let Some(target_pid) = pid {
            let snap_vals = {
                let snap = self.proc_tab.active_snapshot();
                let cores = snap.summary.num_cores.max(1) as f32;
                snap.processes
                    .iter()
                    .find(|p| p.pid == target_pid)
                    .map(|p| {
                        let cpu_val = if self.proc_tab.options.per_core_cpu {
                            p.cpu_pct_total * cores
                        } else {
                            p.cpu_pct_total
                        };
                        (cpu_val, p.mem_pct)
                    })
            };
            if let Some((cpu_val, mem_pct)) = snap_vals {
                self.proc_tab.detail_cpu_spring.snap(cpu_val);
                self.proc_tab.detail_mem_spring.snap(mem_pct);
            }
            self.effects.trigger_modal_open(self.hitboxes.content_area);
        }
    }

    fn handle_process_filter_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.proc_tab.filter_editing = false;
                self.proc_tab.options.filter.clear();
                self.proc_tab.sync_selection();
            }
            KeyCode::Enter => {
                self.proc_tab.filter_editing = false;
            }
            KeyCode::Backspace => {
                self.proc_tab.options.filter.pop();
                self.proc_tab.sync_selection();
            }
            KeyCode::Delete => {
                self.proc_tab.options.filter.clear();
                self.proc_tab.sync_selection();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.proc_tab.options.filter.push(c);
                self.proc_tab.selected_idx = 0;
                self.proc_tab.scroll_offset = 0;
                self.proc_tab.sync_selection();
            }
            _ => {}
        }
    }

    fn handle_process_modal_key(&mut self, key: KeyEvent) {
        let modal = self.proc_tab.modal.clone();
        match modal {
            ProcessModal::None => {}
            ProcessModal::ConfirmSignal { pid, signal, .. } => match key.code {
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                    self.proc_tab.modal = ProcessModal::None;
                }
                KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => {
                    self.processes.send_signal(pid, signal);
                    self.proc_tab.modal = ProcessModal::None;
                    self.effects
                        .trigger_action_pulse(self.hitboxes.content_area, self.theme.warning);
                }
                _ => {}
            },
            ProcessModal::SignalPicker {
                pid,
                name,
                mut selected,
                mut custom_input,
            } => match key.code {
                KeyCode::Esc => {
                    self.proc_tab.modal = ProcessModal::None;
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    custom_input.clear();
                    selected = selected.saturating_sub(1);
                    self.proc_tab.modal = ProcessModal::SignalPicker {
                        pid,
                        name,
                        selected,
                        custom_input,
                    };
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    custom_input.clear();
                    selected = (selected + 1).min(COMMON_SIGNALS.len().saturating_sub(1));
                    self.proc_tab.modal = ProcessModal::SignalPicker {
                        pid,
                        name,
                        selected,
                        custom_input,
                    };
                }
                KeyCode::Backspace => {
                    custom_input.pop();
                    self.proc_tab.modal = ProcessModal::SignalPicker {
                        pid,
                        name,
                        selected,
                        custom_input,
                    };
                }
                KeyCode::Char(c) if c.is_ascii_digit() && custom_input.len() < 2 => {
                    custom_input.push(c);
                    self.proc_tab.modal = ProcessModal::SignalPicker {
                        pid,
                        name,
                        selected,
                        custom_input,
                    };
                }
                KeyCode::Enter => {
                    let sig = if !custom_input.is_empty() {
                        custom_input
                            .parse::<u8>()
                            .ok()
                            .filter(|&n| (1..=64).contains(&n))
                    } else {
                        COMMON_SIGNALS.get(selected).map(|s| s.num)
                    };
                    if let Some(sig_num) = sig {
                        self.processes.send_signal(pid, sig_num);
                        self.proc_tab.modal = ProcessModal::None;
                        self.effects
                            .trigger_action_pulse(self.hitboxes.content_area, self.theme.secondary);
                    } else {
                        self.set_toast("Signal must be between 1 and 64", true);
                    }
                }
                _ => {}
            },
            ProcessModal::PriorityEditor {
                pid,
                name,
                mut nice,
                mut ionice_class,
                mut ionice_level,
                mut active_row,
            } => match key.code {
                KeyCode::Esc => {
                    self.proc_tab.modal = ProcessModal::None;
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    active_row = active_row.saturating_sub(1);
                    self.proc_tab.modal = ProcessModal::PriorityEditor {
                        pid,
                        name,
                        nice,
                        ionice_class,
                        ionice_level,
                        active_row,
                    };
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    active_row = (active_row + 1).min(2);
                    self.proc_tab.modal = ProcessModal::PriorityEditor {
                        pid,
                        name,
                        nice,
                        ionice_class,
                        ionice_level,
                        active_row,
                    };
                }
                KeyCode::Left | KeyCode::Char('h') => {
                    match active_row {
                        0 => nice = (nice - 1).clamp(-20, 19),
                        1 => ionice_class = ionice_class.prev(),
                        _ => ionice_level = ionice_level.saturating_sub(1),
                    }
                    self.proc_tab.modal = ProcessModal::PriorityEditor {
                        pid,
                        name,
                        nice,
                        ionice_class,
                        ionice_level,
                        active_row,
                    };
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    match active_row {
                        0 => nice = (nice + 1).clamp(-20, 19),
                        1 => ionice_class = ionice_class.next(),
                        _ => ionice_level = (ionice_level + 1).min(7),
                    }
                    self.proc_tab.modal = ProcessModal::PriorityEditor {
                        pid,
                        name,
                        nice,
                        ionice_class,
                        ionice_level,
                        active_row,
                    };
                }
                KeyCode::Enter => {
                    if active_row == 0 {
                        self.processes.set_nice(pid, nice);
                    } else {
                        self.processes.set_ionice(pid, ionice_class, ionice_level);
                    }
                    self.proc_tab.modal = ProcessModal::None;
                    self.effects
                        .trigger_action_pulse(self.hitboxes.content_area, self.theme.primary);
                }
                _ => {}
            },
        }
    }

    fn handle_processes_key(&mut self, key: KeyEvent) {
        let len = self.proc_tab.cached_visible_rows().len();
        let page = self.proc_tab.hitboxes.visible_data_rows.max(10);

        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.proc_tab.selected_idx = self.proc_tab.selected_idx.saturating_sub(1);
                self.proc_tab.sync_selection();
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if len > 0 {
                    self.proc_tab.selected_idx = (self.proc_tab.selected_idx + 1).min(len - 1);
                }
                self.proc_tab.sync_selection();
            }
            KeyCode::PageUp => {
                self.proc_tab.selected_idx = self.proc_tab.selected_idx.saturating_sub(page);
                self.proc_tab.sync_selection();
            }
            KeyCode::PageDown => {
                if len > 0 {
                    self.proc_tab.selected_idx = (self.proc_tab.selected_idx + page).min(len - 1);
                }
                self.proc_tab.sync_selection();
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.proc_tab.selected_idx = 0;
                self.proc_tab.sync_selection();
            }
            KeyCode::End | KeyCode::Char('G') => {
                if len > 0 {
                    self.proc_tab.selected_idx = len - 1;
                }
                self.proc_tab.sync_selection();
            }
            KeyCode::Left | KeyCode::Char('h') => {
                self.proc_tab.options.sort_by = self.proc_tab.options.sort_by.prev();
                self.proc_tab.sync_selection();
            }
            KeyCode::Right | KeyCode::Char('l') => {
                self.proc_tab.options.sort_by = self.proc_tab.options.sort_by.next();
                self.proc_tab.sync_selection();
            }
            KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.processes.refresh_now();
                self.set_toast("Refreshing /proc snapshot...", false);
            }
            KeyCode::F(5) => {
                self.processes.refresh_now();
                self.set_toast("Refreshing /proc snapshot...", false);
            }
            KeyCode::Char('r') => {
                self.proc_tab.options.reverse = !self.proc_tab.options.reverse;
                self.proc_tab.sync_selection();
            }
            KeyCode::Char('f') | KeyCode::Char('/') => {
                self.proc_tab.filter_editing = true;
            }
            KeyCode::Delete => {
                if !self.proc_tab.options.filter.is_empty() {
                    self.proc_tab.options.filter.clear();
                    self.proc_tab.sync_selection();
                }
            }
            KeyCode::Char('e') => {
                self.proc_tab.options.tree_mode = !self.proc_tab.options.tree_mode;
                self.proc_tab.sync_selection();
            }
            KeyCode::Char(' ') => {
                if self.proc_tab.options.tree_mode {
                    let idx = self.proc_tab.selected_idx;
                    let toggle_pid = self
                        .proc_tab
                        .cached_visible_rows()
                        .get(idx)
                        .filter(|r| r.has_children)
                        .map(|r| r.info.pid);
                    if let Some(pid) = toggle_pid {
                        if !self.proc_tab.options.collapsed_pids.remove(&pid) {
                            self.proc_tab.options.collapsed_pids.insert(pid);
                        }
                        self.proc_tab.sync_selection();
                    }
                }
            }
            KeyCode::Char('c') => {
                self.proc_tab.options.per_core_cpu = !self.proc_tab.options.per_core_cpu;
                self.sync_process_detail_springs();
            }
            KeyCode::Char('M') => {
                self.proc_tab.options.mem_as_percent = !self.proc_tab.options.mem_as_percent;
            }
            KeyCode::Char('A') => {
                self.proc_tab.options.tree_aggregate = !self.proc_tab.options.tree_aggregate;
                self.proc_tab.sync_selection();
            }
            KeyCode::Char('u') => {
                self.proc_tab.options.user_only = !self.proc_tab.options.user_only;
                self.proc_tab.selected_idx = 0;
                self.proc_tab.sync_selection();
            }
            KeyCode::Char('F') => {
                self.proc_tab.follow_pid = !self.proc_tab.follow_pid;
                self.set_toast(
                    if self.proc_tab.follow_pid {
                        "Following selected PID"
                    } else {
                        "Follow PID disabled"
                    },
                    false,
                );
            }
            KeyCode::Char('p') => {
                self.toggle_process_pause();
            }
            KeyCode::Enter => {
                if let Some(proc_info) = self.proc_tab.selected_process() {
                    let next = if self.proc_tab.inspected_pid == Some(proc_info.pid) {
                        None
                    } else {
                        Some(proc_info.pid)
                    };
                    self.set_inspected_process(next);
                }
            }
            KeyCode::Char('t') => {
                if let Some(proc_info) = self.proc_tab.selected_process() {
                    self.proc_tab.modal = ProcessModal::ConfirmSignal {
                        pid: proc_info.pid,
                        name: proc_info.name,
                        signal: 15,
                        signal_name: "SIGTERM",
                    };
                    self.effects.trigger_modal_open(self.hitboxes.content_area);
                }
            }
            KeyCode::Char('K') => {
                if let Some(proc_info) = self.proc_tab.selected_process() {
                    self.proc_tab.modal = ProcessModal::ConfirmSignal {
                        pid: proc_info.pid,
                        name: proc_info.name,
                        signal: 9,
                        signal_name: "SIGKILL",
                    };
                    self.effects.trigger_modal_open(self.hitboxes.content_area);
                }
            }
            KeyCode::Char('s') => {
                if let Some(proc_info) = self.proc_tab.selected_process() {
                    self.proc_tab.modal = ProcessModal::SignalPicker {
                        pid: proc_info.pid,
                        name: proc_info.name,
                        selected: 0,
                        custom_input: String::new(),
                    };
                    self.effects.trigger_modal_open(self.hitboxes.content_area);
                }
            }
            KeyCode::Char('n') => {
                if let Some(proc_info) = self.proc_tab.selected_process() {
                    self.proc_tab.modal = ProcessModal::PriorityEditor {
                        pid: proc_info.pid,
                        name: proc_info.name,
                        nice: proc_info.nice,
                        ionice_class: IoNiceClass::BestEffort,
                        ionice_level: 4,
                        active_row: 0,
                    };
                    self.effects.trigger_modal_open(self.hitboxes.content_area);
                }
            }
            _ => {}
        }
    }

    fn toggle_process_pause(&mut self) {
        self.proc_tab.paused = !self.proc_tab.paused;
        if self.proc_tab.paused {
            self.proc_tab.frozen_snapshot = Some(self.proc_tab.snapshot.clone());
            self.proc_tab.mark_snapshot_changed();
            self.set_toast("Process sampling paused", false);
        } else {
            self.proc_tab.frozen_snapshot = None;
            self.proc_tab.mark_snapshot_changed();
            self.processes.refresh_now();
            self.set_toast("Process sampling resumed", false);
        }
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        if self.font_modal.open {
            let filtered_len = filter_font_entries(
                &self.fonts.entries,
                self.font_modal.filter_tab,
                &self.font_modal.query,
            )
            .len();
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    self.font_modal.selected = self.font_modal.selected.saturating_sub(2);
                    self.font_modal.sync_selection(filtered_len);
                }
                MouseEventKind::ScrollDown if filtered_len > 0 => {
                    self.font_modal.selected = (self.font_modal.selected + 2).min(filtered_len - 1);
                    self.font_modal.sync_selection(filtered_len);
                }
                _ => {}
            }
            return;
        }
        if self.show_help
            || self.palette_modal.open
            || self.edit_mode != EditMode::None
            || self.proc_tab.modal != ProcessModal::None
        {
            return;
        }
        let pos = ratatui::layout::Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if self.hitboxes.font_chip_rect.contains(pos) {
                    self.open_font_studio();
                    return;
                }
                if self.hitboxes.cmd_chip_rect.contains(pos) {
                    self.toggle_command_palette();
                    return;
                }
                for (i, rect) in self.hitboxes.tab_rects.iter().enumerate() {
                    if rect.contains(pos) {
                        self.switch_tab(ActiveTab::from_index(i));
                        return;
                    }
                }
                if self.active_tab == ActiveTab::Processes {
                    for (sort_col, rect) in &self.proc_tab.hitboxes.col_rects {
                        if rect.contains(pos) {
                            if self.proc_tab.options.sort_by == *sort_col {
                                self.proc_tab.options.reverse = !self.proc_tab.options.reverse;
                            } else {
                                self.proc_tab.options.sort_by = *sort_col;
                                self.proc_tab.options.reverse = false;
                            }
                            self.proc_tab.sync_selection();
                            return;
                        }
                    }
                    let clicked_pid = self
                        .proc_tab
                        .hitboxes
                        .row_pids
                        .iter()
                        .find(|(rect, _)| rect.contains(pos))
                        .map(|(_, pid)| *pid);
                    if let Some(pid) = clicked_pid {
                        let idx = self
                            .proc_tab
                            .cached_visible_rows()
                            .iter()
                            .position(|r| r.info.pid == pid);
                        if let Some(idx) = idx {
                            if self.proc_tab.selected_pid == Some(pid) {
                                let next = if self.proc_tab.inspected_pid == Some(pid) {
                                    None
                                } else {
                                    Some(pid)
                                };
                                self.set_inspected_process(next);
                            } else {
                                self.proc_tab.selected_idx = idx;
                                self.proc_tab.selected_pid = Some(pid);
                                self.proc_tab.sync_selection();
                            }
                        }
                        return;
                    }
                }
                for (i, rect) in self.hitboxes.panel_rects.iter().enumerate() {
                    if rect.contains(pos) {
                        let tab_idx = self.active_tab.index();
                        if self.panel_focus[tab_idx] != i {
                            self.panel_focus[tab_idx] = i;
                            self.effects.trigger_focus_glint(*rect, self.theme.primary);
                        }
                        return;
                    }
                }
            }
            MouseEventKind::ScrollUp => match self.active_tab {
                ActiveTab::Hardware if self.current_panel() == 0 => {
                    if self.light_row == 0 {
                        self.adjust_display_brightness(5);
                    } else {
                        self.adjust_kbd_brightness(1);
                    }
                }
                ActiveTab::Hardware if self.current_panel() == 3 => {
                    self.sensor_scroll = self.sensor_scroll.saturating_sub(1);
                }
                ActiveTab::MediaNet if self.current_panel() == 0 => {
                    self.cli_tools.send(ToolIntent::AudioSinkVolumeDelta(5));
                }
                ActiveTab::Processes => {
                    self.proc_tab.selected_idx = self.proc_tab.selected_idx.saturating_sub(3);
                    self.proc_tab.sync_selection();
                }
                ActiveTab::Toolbox => {
                    let p = self.current_panel();
                    self.tb_scroll[p] = self.tb_scroll[p].saturating_sub(1);
                }
                _ => {}
            },
            MouseEventKind::ScrollDown => match self.active_tab {
                ActiveTab::Hardware if self.current_panel() == 0 => {
                    if self.light_row == 0 {
                        self.adjust_display_brightness(-5);
                    } else {
                        self.adjust_kbd_brightness(-1);
                    }
                }
                ActiveTab::Hardware if self.current_panel() == 3 => {
                    let max_s = self.telemetry.temps.len().saturating_sub(1);
                    self.sensor_scroll = (self.sensor_scroll + 1).min(max_s);
                }
                ActiveTab::MediaNet if self.current_panel() == 0 => {
                    self.cli_tools.send(ToolIntent::AudioSinkVolumeDelta(-5));
                }
                ActiveTab::Processes => {
                    let max_idx = self.proc_tab.cached_visible_rows().len().saturating_sub(1);
                    self.proc_tab.selected_idx = (self.proc_tab.selected_idx + 3).min(max_idx);
                    self.proc_tab.sync_selection();
                }
                ActiveTab::Toolbox => {
                    let p = self.current_panel();
                    let max_idx = self.toolbox_panel_len(p).saturating_sub(1);
                    self.tb_scroll[p] = (self.tb_scroll[p] + 1).min(max_idx);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn apply_power_profile(&mut self, profile: PowerProfile) {
        self.selected_profile = profile_to_idx(profile);
        if profile != self.state.power_profile {
            self.daemon.set_power_profile(profile);
            self.state.power_profile = profile;
        }
        let col = self.theme.profile_color(profile);
        if let Some(&r) = self.hitboxes.panel_rects.first() {
            self.effects.trigger_profile_surge(r, col);
        } else {
            self.effects
                .trigger_profile_surge(self.hitboxes.content_area, col);
        }
        if let Some(ref mut amb) = self.ambient {
            amb.trigger_gust(1.6);
        }
    }

    fn adjust_display_brightness(&mut self, delta: i16) {
        let cur = self
            .state
            .display_brightness
            .or(self.telemetry.backlight_pct)
            .unwrap_or(50) as i16;
        let next = (cur + delta).clamp(5, 100) as u8;
        self.state.display_brightness = Some(next);
        self.springs.display_brightness.set_target(next as f32);
        self.daemon.set_display_brightness(next);
    }

    fn adjust_kbd_brightness(&mut self, delta: i16) {
        let max = self.state.kbd_max_brightness.max(1) as i16;
        let cur = self
            .telemetry
            .kbd_backlight_level
            .unwrap_or(self.state.kbd_brightness) as i16;
        let next = (cur + delta).clamp(0, max) as u8;
        self.state.kbd_brightness = next;
        self.telemetry.kbd_backlight_level = Some(next);
        self.springs.kbd_brightness.set_target(next as f32);
        self.daemon.set_kbd_brightness(next);
    }

    pub fn execute_command(&mut self, id: &str) {
        match id {
            "profile_quiet" => self.apply_power_profile(PowerProfile::Quiet),
            "profile_balanced" => self.apply_power_profile(PowerProfile::Balanced),
            "profile_performance" => self.apply_power_profile(PowerProfile::Performance),
            "bat_oneshot" => {
                self.daemon.trigger_one_shot_charge();
                self.effects
                    .trigger_action_pulse(self.hitboxes.content_area, self.theme.accent);
            }
            "bat_limit_80" => self.daemon.set_charge_limit(80),
            "bat_limit_60" => self.daemon.set_charge_limit(60),
            "bat_limit_100" => self.daemon.set_charge_limit(100),
            "bright_up" => self.adjust_display_brightness(10),
            "bright_down" => self.adjust_display_brightness(-10),
            "kbd_cycle" => {
                let max = self.state.kbd_max_brightness.max(1);
                let cur = self
                    .telemetry
                    .kbd_backlight_level
                    .unwrap_or(self.state.kbd_brightness);
                let next = (cur + 1) % (max + 1);
                self.state.kbd_brightness = next;
                self.telemetry.kbd_backlight_level = Some(next);
                self.springs.kbd_brightness.set_target(next as f32);
                self.daemon.set_kbd_brightness(next);
            }
            "audio_mute" => self.cli_tools.send(ToolIntent::AudioSinkToggleMute),
            "mic_mute" => self.cli_tools.send(ToolIntent::AudioSourceToggleMute),
            "wifi_rescan" => self.cli_tools.send(ToolIntent::WifiRescan),
            "wifi_toggle" => {
                let target = !self.tools.wifi.radio_enabled;
                self.cli_tools.send(ToolIntent::WifiToggleRadio(target));
            }
            "bt_toggle" => {
                let target = !self.tools.bluetooth.powered;
                self.cli_tools.send(ToolIntent::BtTogglePower(target));
            }
            "fx_cycle" => {
                if let Some(ref mut amb) = self.ambient {
                    let next = amb.mode().next();
                    amb.set_mode(next);
                    self.save_preferences();
                    self.set_toast(format!("Ambient FX -> {}", next.name()), false);
                }
            }
            "font_studio" => self.open_font_studio(),
            "font_size_up" => self.adjust_font_size(0.5),
            "font_size_down" => self.adjust_font_size(-0.5),
            "glyph_cycle" => {
                self.glyph_mode = self.glyph_mode.next();
                self.save_preferences();
                self.set_toast(format!("Glyph Pack -> {}", self.glyph_mode.name()), false);
            }
            "header_style_cycle" => {
                self.header_style = self.header_style.next();
                self.save_preferences();
                self.set_toast(
                    format!("Header Logo -> {}", self.header_style.name()),
                    false,
                );
            }
            "density_toggle" => {
                self.density = self.density.toggle();
                self.save_preferences();
                self.set_toast(format!("Layout Density -> {}", self.density.name()), false);
            }
            "theme_cycle" => {
                let next = self.theme.preset.next();
                self.set_theme_preset(next);
            }
            "theme_ronin" => self.set_theme_preset(ThemePreset::Ronin),
            "theme_golden_hachi" => self.set_theme_preset(ThemePreset::GoldenHachi),
            "theme_sakura_dusk" => self.set_theme_preset(ThemePreset::SakuraDusk),
            "theme_emerald_matrix" => self.set_theme_preset(ThemePreset::EmeraldMatrix),
            "theme_tokyo_night" => self.set_theme_preset(ThemePreset::TokyoNight),
            "theme_catppuccin" => self.set_theme_preset(ThemePreset::CatppuccinMocha),
            "theme_kanagawa" => self.set_theme_preset(ThemePreset::Kanagawa),
            "motion_toggle" => {
                self.reduced_motion = !self.reduced_motion;
                self.save_preferences();
                self.set_toast(
                    if self.reduced_motion {
                        "Reduced motion enabled"
                    } else {
                        "Smooth 60 FPS animations enabled"
                    },
                    false,
                );
            }
            "refresh_all" => {
                self.daemon.refresh();
                self.telemetry_handle.refresh();
                self.cli_tools.send(ToolIntent::RefreshAll);
                self.toolbox_handle.send(ToolboxIntent::RefreshAll);
                if self.active_tab == ActiveTab::Processes {
                    self.processes.refresh_now();
                }
                self.set_toast("Refreshing all hardware & CLI backends...", false);
            }
            "tab_processes" => {
                self.switch_tab(ActiveTab::Processes);
            }
            "proc_tree" => {
                self.switch_tab(ActiveTab::Processes);
                self.proc_tab.options.tree_mode = !self.proc_tab.options.tree_mode;
                self.proc_tab.sync_selection();
            }
            "proc_pause" => {
                self.switch_tab(ActiveTab::Processes);
                self.toggle_process_pause();
            }
            "proc_filter" => {
                self.switch_tab(ActiveTab::Processes);
                self.proc_tab.filter_editing = true;
            }
            "tab_toolbox" => {
                self.switch_tab(ActiveTab::Toolbox);
            }
            "fastfetch_refresh" => {
                self.toolbox_handle.send(ToolboxIntent::RefreshSysInfo);
            }
            "updates_check" => {
                if self.tb_updates_checking {
                    self.set_toast("Update check already running", false);
                } else {
                    self.tb_updates_checking = true;
                    self.toolbox_handle.send(ToolboxIntent::CheckUpdates);
                    self.set_toast("Checking for updates (may take a minute)…", false);
                }
            }
            "net_ping" => {
                if self.tb_ping_running {
                    self.set_toast("Ping test already running", false);
                } else {
                    self.tb_ping_running = true;
                    self.toolbox_handle.send(ToolboxIntent::PingTest);
                    self.set_toast("Running LAN + WAN ping test…", false);
                }
            }
            "journal_toggle" => {
                self.tb_journal_warnings = !self.tb_journal_warnings;
                self.tb_scroll[2] = 0;
                self.toolbox_handle
                    .send(ToolboxIntent::SetJournalWarnings(self.tb_journal_warnings));
                self.set_toast(
                    if self.tb_journal_warnings {
                        "Journal: warnings + errors"
                    } else {
                        "Journal: errors only"
                    },
                    false,
                );
            }
            _ => {}
        }
    }

    // =========================================================================
    // Rendering
    // =========================================================================

    pub fn render_with_delta(&mut self, frame: &mut ratatui::Frame, delta: Duration) {
        let area = frame.area();
        if area.width == 0 || area.height == 0 {
            return;
        }

        let buf = frame.buffer_mut();
        buf.set_style(area, Style::default().bg(self.theme.bg).fg(self.theme.text));
        let icons = IconSet::for_mode(self.glyph_mode);

        // 1. Background Ambient FX Layer
        if !self.reduced_motion {
            if let Some(ref amb) = self.ambient {
                amb.render_with_palette(buf, area, &self.theme);
            }
        }

        // 2. Top-level Layout: Header + Main Tab Body + Status Bar
        let header_h = if area.height < 14 {
            2
        } else if self.density == UiDensity::Compact
            || self.header_style == HeaderLogoStyle::Minimal
        {
            3
        } else if self.header_style == HeaderLogoStyle::Katana
            && area.height >= 22
            && area.width >= 74
        {
            5
        } else if self.header_style == HeaderLogoStyle::Cyber
            && area.height >= 26
            && area.width >= 82
        {
            7
        } else {
            3
        };

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(header_h),
                Constraint::Min(4),
                Constraint::Length(1),
            ])
            .split(area);

        self.hitboxes.header_area = chunks[0];
        self.hitboxes.content_area = chunks[1];

        if !self.boot_animated {
            self.boot_animated = true;
            self.effects
                .trigger_boot_cascade(chunks[0], chunks[1], self.theme.bg);
        }

        // 3. Render Header + Tab Bar
        HeaderBar {
            active_tab: self.active_tab,
            hardware: &self.state,
            telemetry: &self.telemetry,
            tools: &self.tools,
            phase_secs: self.phase_secs,
            rotor_angle: self.rotor_angle,
            reduced_motion: self.reduced_motion,
            palette: &self.theme,
            icons: &icons,
            logo_style: self.header_style,
            density: self.density,
            active_font: &self.fonts.active_family,
            active_font_size: self.fonts.active_size,
        }
        .render_with_hitboxes(chunks[0], buf, &mut self.hitboxes);

        // 4. Render Active Tab View
        let content_inner = if chunks[1].width >= 20 && chunks[1].height >= 8 {
            let v_pad = if self.density == UiDensity::Spacious && chunks[1].height >= 28 {
                1
            } else {
                0
            };
            chunks[1].inner(Margin::new(1, v_pad))
        } else {
            chunks[1]
        };

        let ambient_mode = self
            .ambient
            .as_ref()
            .map(|a| a.mode())
            .unwrap_or(AmbientMode::Off);

        self.hitboxes.panel_rects = match self.active_tab {
            ActiveTab::Overview => self.render_overview(content_inner, buf, icons),
            ActiveTab::Hardware => render_hardware_view(
                content_inner,
                buf,
                &HardwareViewProps {
                    hardware: &self.state,
                    telemetry: &self.telemetry,
                    tools: &self.tools,
                    focused_panel: self.current_panel(),
                    light_row: self.light_row,
                    gpu_idx: self.gpu_idx,
                    tuned_idx: self.tuned_idx,
                    sensor_scroll: self.sensor_scroll,
                    display_bright_anim: self.springs.display_brightness.value(),
                    kbd_bright_anim: self.springs.kbd_brightness.value(),
                    cpu_freq_anim: self.springs.cpu_freq.value(),
                    phase_secs: self.phase_secs,
                    rotor_angle: self.rotor_angle,
                    reduced_motion: self.reduced_motion,
                    palette: &self.theme,
                    icons: &icons,
                },
            ),
            ActiveTab::MediaNet => render_media_net_view(
                content_inner,
                buf,
                &MediaNetViewProps {
                    tools: &self.tools,
                    telemetry: &self.telemetry,
                    history: &self.history,
                    focused_panel: self.current_panel(),
                    audio_idx: self.audio_idx,
                    wifi_idx: self.wifi_idx,
                    bt_idx: self.bt_idx,
                    sink_vol_anim: self.springs.audio_sink_vol.value(),
                    source_vol_anim: self.springs.audio_source_vol.value(),
                    phase_secs: self.phase_secs,
                    reduced_motion: self.reduced_motion,
                    palette: &self.theme,
                    icons: &icons,
                },
            ),
            ActiveTab::System => render_system_view(
                content_inner,
                buf,
                &SystemViewProps {
                    hardware: &self.state,
                    telemetry: &self.telemetry,
                    history: &self.history,
                    tools: &self.tools,
                    focused_panel: self.current_panel(),
                    action_idx: self.action_idx,
                    cpu_anim: self.springs.cpu_pct.value(),
                    mem_anim: self.springs.mem_pct.value(),
                    phase_secs: self.phase_secs,
                    reduced_motion: self.reduced_motion,
                    palette: &self.theme,
                    icons: &icons,
                    active_font: &self.fonts.active_family,
                    active_font_size: self.fonts.active_size,
                    glyph_mode: self.glyph_mode,
                    header_style: self.header_style,
                    density: self.density,
                    ambient_mode,
                },
            ),
            ActiveTab::Processes => {
                let _ = self.proc_tab.cached_visible_rows();
                let snap = self.proc_tab.active_snapshot();
                let p_hits = render_processes_view(
                    content_inner,
                    buf,
                    &ProcessesViewProps {
                        snapshot: snap,
                        visible_rows: &self.proc_tab.cached_rows,
                        options: &self.proc_tab.options,
                        telemetry: &self.telemetry,
                        selected_idx: self.proc_tab.selected_idx,
                        scroll_offset: self.proc_tab.scroll_offset,
                        inspected_pid: self.proc_tab.inspected_pid,
                        filter_editing: self.proc_tab.filter_editing,
                        paused: self.proc_tab.paused,
                        follow_pid: self.proc_tab.follow_pid,
                        modal: &self.proc_tab.modal,
                        cpu_anim: self.springs.cpu_pct.value(),
                        mem_anim: self.springs.mem_pct.value(),
                        detail_cpu_anim: self.proc_tab.detail_cpu_spring.value(),
                        detail_mem_anim: self.proc_tab.detail_mem_spring.value(),
                        phase_secs: self.phase_secs,
                        reduced_motion: self.reduced_motion,
                        palette: &self.theme,
                        icons: &icons,
                    },
                );
                let panels = p_hits.panel_rects.clone();
                self.proc_tab.hitboxes = p_hits;
                panels
            }
            ActiveTab::Toolbox => render_toolbox_view(
                content_inner,
                buf,
                &ToolboxViewProps {
                    state: &self.toolbox,
                    focused_panel: self.current_panel(),
                    scroll: self.tb_scroll,
                    updates_checking: self.tb_updates_checking,
                    ping_running: self.tb_ping_running,
                    phase_secs: self.phase_secs,
                    reduced_motion: self.reduced_motion,
                    palette: &self.theme,
                    icons: &icons,
                },
            ),
        };

        // 5. Render Status Bar
        StatusBar::new(self.state.connected, ambient_mode, &self.theme)
            .icons(icons)
            .context(
                self.active_tab,
                &self.fonts.active_family,
                self.fonts.active_size,
                self.density,
            )
            .phase(self.phase_secs, self.reduced_motion)
            .render(chunks[2], buf);

        // 6. Floating Animated Toast
        if let Some(ref toast) = self.toast {
            let elapsed = toast.created_at.elapsed().as_secs_f32();
            let remaining_ratio = (1.0 - elapsed / TOAST_LIFETIME_SECS).clamp(0.0, 1.0);
            render_toast_banner(
                buf,
                area,
                &ToastView {
                    message: &toast.message,
                    is_error: toast.is_error,
                    remaining_ratio,
                },
                &self.theme,
            );
        }

        // 7. Modals
        if self.show_help {
            let popup_area = centered_rect(76, 70, area);
            HelpPopup {
                palette: &self.theme,
                icons: &icons,
            }
            .render(popup_area, buf);
        } else if self.palette_modal.open {
            let cp_w = ((area.width as u32 * 64) / 100)
                .clamp(54, 88)
                .min(area.width as u32) as u16;
            let cp_h = ((area.height as u32 * 62) / 100)
                .clamp(12, 28)
                .min(area.height as u32) as u16;
            let popup_area = Rect::new(
                area.x + area.width.saturating_sub(cp_w) / 2,
                area.y + area.height.saturating_sub(cp_h) / 2,
                cp_w,
                cp_h,
            );
            CommandPalettePopup {
                query: &self.palette_modal.query,
                selected: self.palette_modal.selected,
                phase_secs: self.phase_secs,
                reduced_motion: self.reduced_motion,
                palette: &self.theme,
                icons: &icons,
            }
            .render(popup_area, buf);
        } else if self.font_modal.open {
            let vis = FontStudioPopup {
                fonts: &self.fonts,
                modal: &self.font_modal,
                palette: &self.theme,
                icons: &icons,
                glyph_mode: self.glyph_mode,
                header_style: self.header_style,
                density: self.density,
                phase_secs: self.phase_secs,
                reduced_motion: self.reduced_motion,
            }
            .render_modal(area, buf);
            self.font_modal.visible_rows = vis;
        }

        // 8. Process active TachyonFX shader effects
        self.effects.process(delta, buf, area, self.reduced_motion);
    }

    pub fn render(&mut self, frame: &mut ratatui::Frame) {
        self.render_with_delta(frame, Duration::from_millis(16));
    }

    fn render_overview(
        &self,
        area: Rect,
        buf: &mut ratatui::buffer::Buffer,
        icons: IconSet,
    ) -> Vec<Rect> {
        if area.width < 12 || area.height < 6 {
            return Vec::new();
        }

        let content_chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(37), Constraint::Percentage(63)])
            .spacing(if area.width >= 60 { 1 } else { 0 })
            .split(area);

        let left_chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(10), Constraint::Min(6)])
            .spacing(if area.height >= 18 { 1 } else { 0 })
            .split(content_chunks[0]);

        let focused_panel = self.current_panel();

        PowerProfileSelector::new(self.state.power_profile, &self.theme)
            .icons(icons)
            .selected(self.selected_profile)
            .focused(focused_panel == 0)
            .auto_profiles(self.state.ac_profile, self.state.battery_profile)
            .tuned_name(&self.tools.tuned.active_profile)
            .phase(self.phase_secs, self.reduced_motion)
            .render(left_chunks[0], buf);

        let time_rem = self
            .tools
            .upower_extra
            .as_ref()
            .and_then(|u| u.time_to_empty.as_deref().or(u.time_to_full.as_deref()));

        BatteryKatana::new(self.state.charge_limit, &self.telemetry, &self.theme)
            .icons(icons)
            .animated_values(
                self.springs.battery_charge.value(),
                self.springs.battery_limit.value(),
            )
            .time_remaining(time_rem)
            .focused(focused_panel == 1)
            .editing(self.edit_mode == EditMode::Battery)
            .phase(self.phase_secs, self.reduced_motion)
            .render(left_chunks[1], buf);

        let fan_selected_point = match self.edit_mode {
            EditMode::FanCurve { point_index } => Some(point_index),
            _ => None,
        };

        FanCurveGraph::new(
            &self.state.fan_curve,
            &self.telemetry,
            &self.history,
            &self.theme,
        )
        .icons(icons)
        .target(self.fan_target)
        .preset(self.fan_preset)
        .supported(self.state.fan_curves_supported)
        .selected_point(fan_selected_point)
        .focused(focused_panel == 2)
        .editing(matches!(self.edit_mode, EditMode::FanCurve { .. }))
        .phase(self.phase_secs, self.rotor_angle, self.reduced_motion)
        .render(content_chunks[1], buf);

        vec![left_chunks[0], left_chunks[1], content_chunks[1]]
    }
}

fn profile_to_idx(profile: PowerProfile) -> usize {
    match profile {
        PowerProfile::Quiet => 0,
        PowerProfile::Balanced => 1,
        PowerProfile::Performance => 2,
    }
}

fn idx_to_profile(idx: usize) -> PowerProfile {
    match idx {
        0 => PowerProfile::Quiet,
        1 => PowerProfile::Balanced,
        _ => PowerProfile::Performance,
    }
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

fn sample_process_snapshot() -> ProcessSnapshot {
    use std::collections::VecDeque;

    let procs = vec![
        ProcessInfo {
            pid: 1,
            ppid: 0,
            name: "systemd".into(),
            cmdline: "/sbin/init".into(),
            user: "root".into(),
            uid: 0,
            state: 'S',
            threads: 1,
            nice: 0,
            priority: 20,
            cpu_pct_total: 0.4,
            cpu_time_secs: 42.0,
            mem_rss_bytes: 16 * 1024 * 1024,
            mem_vsize_bytes: 180 * 1024 * 1024,
            mem_swap_bytes: 0,
            mem_pct: 0.1,
            ..Default::default()
        },
        ProcessInfo {
            pid: 1638,
            ppid: 1,
            name: "gnome-shell".into(),
            cmdline: "/usr/bin/gnome-shell".into(),
            user: "lxrdxe7o".into(),
            uid: 1000,
            state: 'R',
            threads: 12,
            nice: 0,
            priority: 20,
            cpu_pct_total: 12.5,
            cpu_time_secs: 920.0,
            mem_rss_bytes: 420 * 1024 * 1024,
            mem_vsize_bytes: 4 * 1024 * 1024 * 1024,
            mem_swap_bytes: 0,
            mem_pct: 2.6,
            io_read_bps: Some(1024.0),
            io_write_bps: Some(512.0),
            io_read_total: Some(64 * 1024 * 1024),
            io_write_total: Some(12 * 1024 * 1024),
        },
        ProcessInfo {
            pid: 4200,
            ppid: 1638,
            name: "rust-analyzer".into(),
            cmdline: "/usr/bin/rust-analyzer --stdio".into(),
            user: "lxrdxe7o".into(),
            uid: 1000,
            state: 'R',
            threads: 16,
            nice: 5,
            priority: 25,
            cpu_pct_total: 35.0,
            cpu_time_secs: 310.0,
            mem_rss_bytes: 1280 * 1024 * 1024,
            mem_vsize_bytes: 2 * 1024 * 1024 * 1024,
            mem_swap_bytes: 0,
            mem_pct: 7.8,
            io_read_bps: Some(4096.0),
            io_write_bps: Some(256.0),
            io_read_total: Some(120 * 1024 * 1024),
            io_write_total: Some(8 * 1024 * 1024),
        },
        ProcessInfo {
            pid: 9001,
            ppid: 1638,
            name: "hachi".into(),
            cmdline: "./target/release/hachi".into(),
            user: "lxrdxe7o".into(),
            uid: 1000,
            state: 'S',
            threads: 4,
            nice: 0,
            priority: 20,
            cpu_pct_total: 1.8,
            cpu_time_secs: 4.5,
            mem_rss_bytes: 24 * 1024 * 1024,
            mem_vsize_bytes: 120 * 1024 * 1024,
            mem_swap_bytes: 0,
            mem_pct: 0.2,
            ..Default::default()
        },
    ];

    ProcessSnapshot {
        processes: procs,
        summary: ProcessSummary {
            total: 4,
            running: 2,
            sleeping: 2,
            idle: 0,
            stopped: 0,
            zombie: 0,
            total_threads: 33,
            num_cores: 16,
            mem_total_bytes: 16 * 1024 * 1024 * 1024,
            current_user: "lxrdxe7o".into(),
        },
        detail: Some(ProcessDetail {
            pid: 4200,
            parent_name: "gnome-shell".into(),
            exe_path: "/usr/bin/rust-analyzer".into(),
            cwd: "/home/lxrdxe7o/Dev/Personal/hachi".into(),
            fd_count: Some(42),
            oom_score: Some(320),
            rss_anon_bytes: 1100 * 1024 * 1024,
            rss_file_bytes: 180 * 1024 * 1024,
            rss_shmem_bytes: 0,
            voluntary_ctxt_switches: 14200,
            nonvoluntary_ctxt_switches: 830,
            cpu_history: VecDeque::from(vec![18.0, 24.0, 40.0, 52.0, 35.0]),
            mem_mb_history: VecDeque::from(vec![980.0, 1050.0, 1180.0, 1250.0, 1280.0]),
        }),
    }
}

fn sample_toolbox_state() -> ToolboxState {
    use crate::toolbox::{
        DiskUsage, FailedUnit, HealthState, JournalEntry, ListenSocket, NetDiagState, NetIface,
        PingResult, SysInfo, UpdatesState,
    };

    ToolboxState {
        sysinfo: SysInfo {
            title: "lxrdxe7o@xe7o-dev".into(),
            logo: vec![
                "   ,'''''.  ".into(),
                "  |  ,.   | ".into(),
                "   '.___.'  ".into(),
            ],
            rows: vec![
                ("OS".into(), "Fedora Linux 44 (Workstation Edition)".into()),
                ("Host".into(), "Vivobook_ASUSLaptop X1503ZA".into()),
                ("Kernel".into(), "Linux 7.3.6-200.fc44.x86_64".into()),
                ("CPU".into(), "12th Gen Intel Core i5-12500H".into()),
                ("Memory".into(), "5.40 GiB / 15.29 GiB (35%)".into()),
            ],
            source: "fastfetch",
        },
        disks: vec![
            DiskUsage {
                source: "/dev/nvme0n1p3".into(),
                fstype: "btrfs".into(),
                size: 500 * 1024 * 1024 * 1024,
                used: 265 * 1024 * 1024 * 1024,
                avail: 235 * 1024 * 1024 * 1024,
                pct: 53,
                targets: vec!["/".into(), "/home".into()],
            },
            DiskUsage {
                source: "/dev/nvme0n1p2".into(),
                fstype: "ext4".into(),
                size: 2 * 1024 * 1024 * 1024,
                used: (186 * 1024 * 1024 * 1024) / 100,
                avail: 140 * 1024 * 1024,
                pct: 93,
                targets: vec!["/boot".into()],
            },
        ],
        health: HealthState {
            failed: vec![FailedUnit {
                name: "sample-test.service".into(),
                user_unit: false,
                description: "Sample failed service".into(),
            }],
            journal: vec![
                JournalEntry {
                    time: "18:40:45".into(),
                    ident: "systemd-coredump".into(),
                    message: "Process 1793 (anydesk) dumped core.".into(),
                },
                JournalEntry {
                    time: "18:40:44".into(),
                    ident: "dbus-broker".into(),
                    message: "Ignoring duplicate name in service file".into(),
                },
                JournalEntry {
                    time: "18:40:38".into(),
                    ident: "kernel".into(),
                    message: "ACPI Error: Aborting method SEN4._AC0".into(),
                },
            ],
            include_warnings: false,
            journal_error: None,
        },
        net: NetDiagState {
            gateway: Some("192.168.0.1".into()),
            gateway_dev: Some("wlo1".into()),
            ifaces: vec![NetIface {
                name: "wlo1".into(),
                state: "UP".into(),
                addrs: vec!["192.168.0.107/24".into()],
            }],
            sockets: vec![
                ListenSocket {
                    proto: "tcp".into(),
                    addr: "127.0.0.1".into(),
                    port: 35445,
                    process: Some("agy".into()),
                    pid: Some(13700),
                },
                ListenSocket {
                    proto: "udp".into(),
                    addr: "127.0.0.53".into(),
                    port: 53,
                    process: None,
                    pid: None,
                },
                ListenSocket {
                    proto: "udp".into(),
                    addr: "::".into(),
                    port: 5353,
                    process: None,
                    pid: None,
                },
            ],
            ping_lan: Some(PingResult {
                target: "192.168.0.1".into(),
                transmitted: 4,
                received: 4,
                loss_pct: 0.0,
                avg_ms: Some(2.1),
                min_ms: Some(1.6),
                max_ms: Some(2.8),
            }),
            ping_wan: Some(PingResult {
                target: "1.1.1.1".into(),
                transmitted: 4,
                received: 4,
                loss_pct: 0.0,
                avg_ms: Some(4.956),
                min_ms: Some(4.08),
                max_ms: Some(6.671),
            }),
        },
        updates: UpdatesState::default(),
    }
}
