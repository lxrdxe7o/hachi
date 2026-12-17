use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    layout::{Constraint, Direction, Layout, Margin, Rect},
    style::Style,
    widgets::Widget,
};

use crate::audio_fft::{
    AudioFftHandle, MprisCommand, MprisState, SpectrumState, SPECTRUM_BANDS, WAVEFORM_SAMPLES,
};
use crate::cli::LaunchOverrides;
use crate::cli_tools::{CliToolsHandle, ToolIntent, ToolUpdate, ToolsState};
use crate::config::{load_config, save_config, HachiConfig};
use crate::daemon::{
    format_rgb_hex, thermal_rgb_for_temp, AuraLinkMode, DaemonHandle, FanPoint, FanPreset,
    HardwareBackend, HardwareState, HardwareUpdate, PowerProfile,
};
use crate::demo::DemoSim;
use crate::diagnostics::{
    build_diagnostic_json, build_diagnostic_markdown, evaluate_diagnostics, format_osc52_copy,
    write_diagnostic_snapshot, DiagnosticAlert,
};
use crate::fonts::{
    build_font_entries, format_pt_size, FontIntent, FontUpdate, FontsHandle, FontsState,
    InstallJobState,
};
use crate::processes::{
    build_visible_rows, IoNiceClass, ProcessDetail, ProcessHandle, ProcessInfo, ProcessSnapshot,
    ProcessSummary, ProcessUpdate, ProcessViewOptions, VisibleProcessRow, COMMON_SIGNALS,
};
use crate::telemetry::{
    mount_source_to_block_dev, TelemetryHandle, TelemetryHistory, TelemetrySnapshot,
};
use crate::toolbox::{ToolboxHandle, ToolboxIntent, ToolboxState, ToolboxUpdate};
use crate::ui::animation::{format_rate_compact, SpringValue};
use crate::ui::audio_viz::{map_pos_to_audio_volume, map_pos_to_mpris_secs};
use crate::ui::font_modal::filter_font_entries;
use crate::ui::storage_graph::sorted_disk_indices;
use crate::ui::theme::{load_custom_themes, CustomTheme, ThemePalette, ThemePreset};
use crate::ui::views_hardware::{render_hardware_view, HardwareViewProps};
use crate::ui::views_media_net::{render_media_net_view, MediaNetHitboxes, MediaNetViewProps};
use crate::ui::views_processes::{
    render_processes_view, ProcessHitboxes, ProcessModal, ProcessesViewProps,
};
use crate::ui::views_system::{
    render_system_view, SystemPanelHitboxes, SystemViewProps, SYSTEM_ACTIONS,
};
use crate::ui::views_toolbox::{render_toolbox_view, ToolboxHitboxes, ToolboxViewProps};
use crate::ui::widgets::{
    filter_commands, render_diagnostics_banner, render_toast_banner, ActiveTab, BatteryKatana,
    CommandPalettePopup, FanCurveGraph, FanCurveTarget, HeaderBar, HelpPopup, LayoutHitboxes,
    PowerProfileSelector, StatusBar, ToastView, WhichKeyPopup, TAB_COUNT,
};
use crate::ui::wifi_graph::filtered_wifi_indices;
use crate::ui::{
    AmbientEngine, AmbientMode, AudioVizMode, ChassisBlueprint, ChassisNode, EffectManager,
    FontFilterTab, FontModalState, FontStudioPopup, GlyphMode, HeaderLogoStyle, IconSet,
    MemNetGraphMode, StorageScopeMode, StorageSortMode, UiDensity, WifiFilterMode, WifiRfBandView,
    WifiScopeMode, WifiSortMode,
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

/// Active mouse drag interaction target
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DragTarget {
    #[default]
    None,
    FanNode {
        index: usize,
    },
    BatteryGuard,
    AudioSinkFader,
    AudioSourceFader,
    AudioStreamFader {
        index: usize,
    },
    MprisSeekBar,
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
    pub swap_pct: SpringValue,
    pub mem_cache_pct: SpringValue,
    pub mem_peak_pct: f32,
    pub cpu_temp: SpringValue,
    pub cpu_freq: SpringValue,
    pub fan_rpm: SpringValue,
    pub power_watts: SpringValue,
    pub net_rx_kbs: SpringValue,
    pub net_tx_kbs: SpringValue,
    pub disk_read_kbs: SpringValue,
    pub disk_write_kbs: SpringValue,
    pub per_core_pct: Vec<SpringValue>,
    pub per_core_peaks: Vec<f32>,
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
            swap_pct: SpringValue::standard(0.0),
            mem_cache_pct: SpringValue::standard(0.0),
            mem_peak_pct: 0.0,
            cpu_temp: SpringValue::standard(45.0),
            cpu_freq: SpringValue::standard(1500.0),
            fan_rpm: SpringValue::standard(0.0),
            power_watts: SpringValue::standard(0.0),
            net_rx_kbs: SpringValue::standard(0.0),
            net_tx_kbs: SpringValue::standard(0.0),
            disk_read_kbs: SpringValue::standard(0.0),
            disk_write_kbs: SpringValue::standard(0.0),
            per_core_pct: Vec::new(),
            per_core_peaks: Vec::new(),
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
        self.swap_pct.update_or_snap(dt, reduced_motion);
        self.mem_cache_pct.update_or_snap(dt, reduced_motion);
        if reduced_motion {
            self.mem_peak_pct = self.mem_pct.value();
        } else {
            self.mem_peak_pct = (self.mem_peak_pct - dt * 0.25).max(self.mem_pct.value());
        }
        self.cpu_temp.update_or_snap(dt, reduced_motion);
        self.cpu_freq.update_or_snap(dt, reduced_motion);
        self.fan_rpm.update_or_snap(dt, reduced_motion);
        self.power_watts.update_or_snap(dt, reduced_motion);
        self.net_rx_kbs.update_or_snap(dt, reduced_motion);
        self.net_tx_kbs.update_or_snap(dt, reduced_motion);
        self.disk_read_kbs.update_or_snap(dt, reduced_motion);
        self.disk_write_kbs.update_or_snap(dt, reduced_motion);
        for (i, spring) in self.per_core_pct.iter_mut().enumerate() {
            spring.update_or_snap(dt, reduced_motion);
            if let Some(peak) = self.per_core_peaks.get_mut(i) {
                if reduced_motion {
                    *peak = spring.value();
                } else {
                    *peak = (*peak - dt * 14.0).max(spring.value());
                }
            }
        }
    }

    pub fn is_active(&self) -> bool {
        !(self.battery_charge.is_settled()
            && self.battery_limit.is_settled()
            && self.display_brightness.is_settled()
            && self.kbd_brightness.is_settled()
            && self.audio_sink_vol.is_settled()
            && self.audio_source_vol.is_settled()
            && self.cpu_pct.is_settled()
            && self.mem_pct.is_settled()
            && self.swap_pct.is_settled()
            && self.mem_cache_pct.is_settled()
            && self.cpu_temp.is_settled()
            && self.cpu_freq.is_settled()
            && self.fan_rpm.is_settled()
            && self.power_watts.is_settled()
            && self.net_rx_kbs.is_settled()
            && self.net_tx_kbs.is_settled()
            && self.disk_read_kbs.is_settled()
            && self.disk_write_kbs.is_settled()
            && self.per_core_pct.iter().all(|s| s.is_settled()))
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
    audio_fft: AudioFftHandle,

    pub state: HardwareState,
    pub telemetry: TelemetrySnapshot,
    pub history: TelemetryHistory,
    pub tools: ToolsState,
    pub proc_tab: ProcessTabState,
    pub toolbox: ToolboxState,
    pub fonts: FontsState,
    pub spectrum: SpectrumState,
    pub mpris: MprisState,
    latest_fft_bands: [f32; SPECTRUM_BANDS],
    latest_fft_waveform: [f32; WAVEFORM_SAMPLES],
    latest_fft_rms: f32,
    latest_fft_peak: f32,
    latest_fft_live: bool,
    demo_track_idx: usize,
    demo_player_idx: usize,
    demo_mpris_accum: f32,
    mpris_seek_origin_secs: u64,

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
    pub audio_viz_mode: AudioVizMode,
    pub audio_viz_alt: bool,
    pub audio_show_sources: bool,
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
    pub custom_themes: Vec<CustomTheme>,
    pub active_custom_theme: Option<usize>,
    pub transparent: bool,
    pub no_color: bool,
    pub show_perf_hud: bool,
    pub last_frame_ms: f32,
    pub demo: Option<DemoSim>,
    pub glyph_mode: GlyphMode,
    pub header_style: HeaderLogoStyle,
    pub density: UiDensity,
    pub reduced_motion: bool,
    persist_config: bool,
    pub should_quit: bool,

    pub springs: UiSprings,
    pub phase_secs: f32,
    pub rotor_angle: f32,
    telemetry_pulse_age: f32,
    last_telemetry_seq: u64,
    boot_animated: bool,
    pub hardware_show_chassis: bool,
    pub overview_show_chassis: bool,
    pub chassis_node: ChassisNode,
    pub zoomed_panel: Option<usize>,
    pub zen_mode: bool,
    pub drag_target: DragTarget,
    last_click: Option<(Instant, ActiveTab, usize)>,
    pub diag_dismissed: bool,
    pub which_key_open: bool,
    pub scrub_offset: Option<usize>,
    pub mem_net_mode: MemNetGraphMode,
    pub mem_net_log_scale: bool,
    pub selected_net_iface: Option<String>,
    pub net_session_rx_bytes: u64,
    pub net_session_tx_bytes: u64,
    net_last_iface: String,
    net_last_rx_total: u64,
    net_last_tx_total: u64,
    pub net_session_peak_rx: f32,
    pub net_session_peak_tx: f32,
    pub wifi_scope_mode: WifiScopeMode,
    pub wifi_rf_band: WifiRfBandView,
    pub wifi_net_log_scale: bool,
    pub wifi_filter: WifiFilterMode,
    pub wifi_sort: WifiSortMode,
    pub wifi_scan_age: f32,
    pub wifi_pass_prompt: Option<(String, String)>,
    pub storage_mode: StorageScopeMode,
    pub storage_log_scale: bool,
    pub storage_sort: StorageSortMode,
    pub selected_disk_dev: Option<String>,
    pub storage_session_read_bytes: u64,
    pub storage_session_write_bytes: u64,
    storage_last_dev: String,
    storage_last_read_total: u64,
    storage_last_write_total: u64,
    pub storage_peak_read_kbs: f32,
    pub storage_peak_write_kbs: f32,
    aura_color_idx: usize,
    thermal_aura_accum: f32,
    last_thermal_rgb: (u8, u8, u8),
    pending_terminal_osc: Vec<String>,
    pub(crate) hitboxes: LayoutHitboxes,
}

impl App {
    pub fn new(
        daemon: DaemonHandle,
        telemetry_handle: TelemetryHandle,
        cli_tools: CliToolsHandle,
        processes: ProcessHandle,
        toolbox_handle: ToolboxHandle,
        fonts_handle: FontsHandle,
        audio_fft: AudioFftHandle,
    ) -> Self {
        Self::new_with_overrides(
            daemon,
            telemetry_handle,
            cli_tools,
            processes,
            toolbox_handle,
            fonts_handle,
            audio_fft,
            LaunchOverrides::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_overrides(
        daemon: DaemonHandle,
        telemetry_handle: TelemetryHandle,
        cli_tools: CliToolsHandle,
        processes: ProcessHandle,
        toolbox_handle: ToolboxHandle,
        fonts_handle: FontsHandle,
        audio_fft: AudioFftHandle,
        overrides: LaunchOverrides,
    ) -> Self {
        let cfg = load_config();
        let mut app = Self::with_config(
            daemon,
            telemetry_handle,
            cli_tools,
            processes,
            toolbox_handle,
            fonts_handle,
            audio_fft,
            cfg.clone(),
            true,
        );
        app.apply_config_and_overrides(&cfg, &overrides);
        app
    }

    /// Create an isolated interactive `--demo` sandbox with live simulated hardware & telemetry.
    pub fn new_demo(cfg: HachiConfig, overrides: LaunchOverrides) -> Self {
        let mut app = Self::with_config(
            DaemonHandle::detached(),
            TelemetryHandle::detached(),
            CliToolsHandle::detached(),
            ProcessHandle::detached(),
            ToolboxHandle::detached(),
            FontsHandle::detached(),
            AudioFftHandle::detached(),
            cfg.clone(),
            false,
        );
        app.fonts.entries = build_font_entries(
            &[
                "JetBrainsMono Nerd Font".into(),
                "MesloLGS NF".into(),
                "CaskaydiaCove Nerd Font".into(),
            ],
            &[
                "JetBrainsMono Nerd Font".into(),
                "MesloLGS NF".into(),
                "CaskaydiaCove Nerd Font".into(),
            ],
        );
        app.fonts.active_family = "JetBrainsMono Nerd Font".into();
        app.fonts.active_size = 12.0;
        app.fonts.has_fc_list = true;
        DemoSim::seed_app(
            &mut app.state,
            &mut app.telemetry,
            &mut app.history,
            &mut app.tools,
            &mut app.proc_tab.snapshot,
            &mut app.toolbox,
        );
        app.proc_tab.mark_snapshot_changed();
        app.proc_tab.sync_selection();
        app.selected_profile = profile_to_idx(app.state.power_profile);
        app.mpris = DemoSim::seed_mpris();
        app.spectrum.step_demo(0.5, 0.72, false, 0.016, false);
        app.demo = Some(DemoSim::new());
        app.record_telemetry_metrics();
        app.sync_springs();
        app.apply_config_and_overrides(&cfg, &overrides);
        app.init_ambient(120, 40);
        app.set_toast("DEMO sandbox active — press [X] for thermal spike", false);
        app
    }

    #[allow(clippy::too_many_arguments)]
    fn with_config(
        daemon: DaemonHandle,
        telemetry_handle: TelemetryHandle,
        cli_tools: CliToolsHandle,
        processes: ProcessHandle,
        toolbox_handle: ToolboxHandle,
        fonts_handle: FontsHandle,
        audio_fft: AudioFftHandle,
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
            audio_fft,
            state: HardwareState::default(),
            telemetry: TelemetrySnapshot::default(),
            history: TelemetryHistory::new(),
            tools: ToolsState::default(),
            proc_tab: ProcessTabState::default(),
            toolbox: ToolboxState::default(),
            fonts,
            spectrum: SpectrumState::default(),
            mpris: MprisState::default(),
            latest_fft_bands: [0.0; SPECTRUM_BANDS],
            latest_fft_waveform: [0.0; WAVEFORM_SAMPLES],
            latest_fft_rms: 0.0,
            latest_fft_peak: 0.0,
            latest_fft_live: false,
            demo_track_idx: 0,
            demo_player_idx: 0,
            demo_mpris_accum: 0.0,
            mpris_seek_origin_secs: 0,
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
            audio_viz_mode: AudioVizMode::HarmonicSpectrum,
            audio_viz_alt: false,
            audio_show_sources: false,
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
            theme: ThemePalette::from_preset(cfg.theme).with_transparent(cfg.transparent),
            custom_themes: Vec::new(),
            active_custom_theme: None,
            transparent: cfg.transparent,
            no_color: false,
            show_perf_hud: false,
            last_frame_ms: 0.0,
            demo: None,
            glyph_mode: cfg.glyph_mode,
            header_style: cfg.header_style,
            density: cfg.density,
            reduced_motion: cfg.reduced_motion,
            persist_config,
            should_quit: false,
            springs: UiSprings::default(),
            phase_secs: 0.0,
            rotor_angle: 0.0,
            telemetry_pulse_age: 10.0,
            last_telemetry_seq: 0,
            boot_animated: false,
            hardware_show_chassis: true,
            overview_show_chassis: false,
            chassis_node: ChassisNode::Cpu,
            zoomed_panel: None,
            zen_mode: false,
            drag_target: DragTarget::None,
            last_click: None,
            diag_dismissed: false,
            which_key_open: false,
            scrub_offset: None,
            mem_net_mode: MemNetGraphMode::NetMirror,
            mem_net_log_scale: true,
            selected_net_iface: None,
            net_session_rx_bytes: 0,
            net_session_tx_bytes: 0,
            net_last_iface: String::new(),
            net_last_rx_total: 0,
            net_last_tx_total: 0,
            net_session_peak_rx: 0.0,
            net_session_peak_tx: 0.0,
            wifi_scope_mode: WifiScopeMode::RfSpectrum,
            wifi_rf_band: WifiRfBandView::All,
            wifi_net_log_scale: true,
            wifi_filter: WifiFilterMode::All,
            wifi_sort: WifiSortMode::SignalDesc,
            wifi_scan_age: 10.0,
            wifi_pass_prompt: None,
            storage_mode: StorageScopeMode::IoMirror,
            storage_log_scale: true,
            storage_sort: StorageSortMode::MountAsc,
            selected_disk_dev: None,
            storage_session_read_bytes: 0,
            storage_session_write_bytes: 0,
            storage_last_dev: String::new(),
            storage_last_read_total: 0,
            storage_last_write_total: 0,
            storage_peak_read_kbs: 0.0,
            storage_peak_write_kbs: 0.0,
            aura_color_idx: 0,
            thermal_aura_accum: 0.0,
            last_thermal_rgb: (0, 0, 0),
            pending_terminal_osc: Vec::new(),
            hitboxes: LayoutHitboxes::default(),
        }
    }

    fn apply_config_and_overrides(&mut self, cfg: &HachiConfig, ov: &LaunchOverrides) {
        self.custom_themes = load_custom_themes();
        if let Some(ref key) = cfg.custom_theme {
            if let Some(idx) = self.find_custom_theme_idx(key) {
                self.active_custom_theme = Some(idx);
            }
        }
        self.transparent = cfg.transparent;

        if let Some(tab) = ov.tab {
            self.active_tab = tab;
        }
        if let Some(ref theme_arg) = ov.theme {
            let _ = self.apply_theme_by_key(theme_arg);
        }
        if let Some(trn) = ov.transparent {
            self.transparent = trn;
        }
        if ov.no_fx {
            self.initial_ambient = AmbientMode::Off;
            if let Some(ref mut amb) = self.ambient {
                amb.set_mode(AmbientMode::Off);
            }
        }
        if ov.reduced_motion {
            self.reduced_motion = true;
        }
        if let Some(dens) = ov.density {
            self.density = dens;
        }
        if ov.no_color {
            self.no_color = true;
        }
        if ov.perf_hud {
            self.show_perf_hud = true;
        }
        self.rebuild_theme_palette();
        self.processes
            .set_active(self.active_tab == ActiveTab::Processes);
        self.toolbox_handle
            .set_active(self.active_tab == ActiveTab::Toolbox);
        self.audio_fft
            .set_active(self.active_tab == ActiveTab::MediaNet);
    }

    fn find_custom_theme_idx(&self, raw_key: &str) -> Option<usize> {
        let key = raw_key
            .trim()
            .strip_prefix("custom:")
            .or_else(|| raw_key.trim().strip_prefix("CUSTOM:"))
            .unwrap_or(raw_key.trim())
            .to_ascii_lowercase();
        self.custom_themes.iter().position(|t| t.key == key)
    }

    pub fn active_theme_name(&self) -> &str {
        if let Some(idx) = self.active_custom_theme {
            if let Some(t) = self.custom_themes.get(idx) {
                return &t.name;
            }
        }
        self.theme.preset.name()
    }

    pub fn rebuild_theme_palette(&mut self) {
        let base = if let Some(idx) = self.active_custom_theme {
            self.custom_themes
                .get(idx)
                .map(|t| t.palette)
                .unwrap_or_else(|| ThemePalette::from_preset(self.theme.preset))
        } else {
            ThemePalette::from_preset(self.theme.preset)
        };
        self.theme = if self.no_color {
            base.into_monochrome()
        } else {
            base.with_transparent(self.transparent)
        };
        self.sync_aura_with_theme();
    }

    pub fn apply_theme_by_key(&mut self, key: &str) -> bool {
        if let Some(idx) = self.find_custom_theme_idx(key) {
            self.active_custom_theme = Some(idx);
            self.rebuild_theme_palette();
            return true;
        }
        if let Some(preset) = ThemePreset::from_key(key) {
            self.active_custom_theme = None;
            self.theme = ThemePalette::from_preset(preset);
            self.rebuild_theme_palette();
            return true;
        }
        false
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
            AudioFftHandle::detached(),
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
        app.state.backend = HardwareBackend::AsusDbus;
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
        let custom_theme = self
            .active_custom_theme
            .and_then(|idx| self.custom_themes.get(idx))
            .map(|t| t.key.clone());
        let cfg = HachiConfig {
            theme: self.theme.preset,
            custom_theme,
            transparent: self.transparent,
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

    pub fn process_updates(&mut self) -> bool {
        let mut changed = false;
        while let Some(update) = self.daemon.try_recv() {
            changed = true;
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
            changed = true;
            self.history.push_snapshot(&snap);
            self.telemetry = snap;
            self.telemetry_pulse_age = 0.0;
            self.last_telemetry_seq = self.history.sample_seq;
            self.record_telemetry_metrics();
            self.sync_springs();
        }

        while let Some(update) = self.cli_tools.try_recv() {
            changed = true;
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
            changed = true;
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
            changed = true;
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
            changed = true;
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

        while let Some(snap) = self.audio_fft.try_recv() {
            changed = true;
            self.latest_fft_bands = snap.bands;
            self.latest_fft_waveform = snap.waveform;
            self.latest_fft_rms = snap.rms;
            self.latest_fft_peak = snap.peak;
            self.latest_fft_live = snap.capture_live;
            if self.demo.is_none() {
                self.mpris = snap.mpris;
            }
        }

        if let Some(ref t) = self.toast {
            if t.created_at.elapsed().as_secs_f32() > TOAST_LIFETIME_SECS {
                self.toast = None;
                changed = true;
            }
        }
        changed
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
        self.springs.swap_pct.set_target(self.telemetry.swap_pct);
        self.springs
            .mem_cache_pct
            .set_target(self.telemetry.mem_detail.cache_reclaimable_pct());
        let eff_pwr = if self.telemetry.battery.power_watts > 0.05 {
            self.telemetry.battery.power_watts
        } else {
            self.telemetry.cpu_pkg_power_watts.unwrap_or(0.0)
        };
        self.springs.power_watts.set_target(eff_pwr);
        self.springs
            .net_rx_kbs
            .set_target(self.telemetry.net_rx_kbs);
        self.springs
            .net_tx_kbs
            .set_target(self.telemetry.net_tx_kbs);
        self.springs
            .disk_read_kbs
            .set_target(self.telemetry.disk_io.read_kbs);
        self.springs
            .disk_write_kbs
            .set_target(self.telemetry.disk_io.write_kbs);
        self.springs
            .cpu_temp
            .set_target(self.telemetry.cpu_temp_c.unwrap_or(45.0));
        self.springs
            .cpu_freq
            .set_target(self.telemetry.cpu_freq_mhz as f32);
        self.springs
            .fan_rpm
            .set_target(self.telemetry.primary_fan_rpm as f32);

        let core_n = self.telemetry.per_core_pct.len().min(24);
        if core_n < self.springs.per_core_pct.len() {
            self.springs.per_core_pct.truncate(core_n);
            self.springs.per_core_peaks.truncate(core_n);
        }
        for (i, &pct) in self.telemetry.per_core_pct.iter().take(core_n).enumerate() {
            if i < self.springs.per_core_pct.len() {
                self.springs.per_core_pct[i].set_target(pct);
            } else {
                self.springs.per_core_pct.push(SpringValue::standard(pct));
                self.springs.per_core_peaks.push(pct);
            }
        }

        if let Some(ref mut amb) = self.ambient {
            let heat = ((self.telemetry.cpu_temp_c.unwrap_or(45.0) - 38.0) / 52.0).clamp(0.0, 1.0);
            amb.set_thermal_heat(heat);
        }
    }

    pub fn tick(&mut self, delta: Duration) {
        let dt = delta.as_secs_f32().clamp(0.0, 0.05);
        self.phase_secs += dt;
        self.telemetry_pulse_age = (self.telemetry_pulse_age + dt).min(10.0);
        self.wifi_scan_age = (self.wifi_scan_age + dt).min(10.0);

        if let Some(ref mut demo) = self.demo {
            if demo.step(
                dt,
                &self.state,
                &mut self.telemetry,
                &mut self.history,
                &mut self.proc_tab.snapshot,
            ) {
                if self.history.sample_seq != self.last_telemetry_seq {
                    self.last_telemetry_seq = self.history.sample_seq;
                    self.telemetry_pulse_age = 0.0;
                }
                if !self.proc_tab.paused {
                    self.proc_tab.mark_snapshot_changed();
                    self.proc_tab.sync_selection();
                    self.sync_process_detail_springs();
                }
                self.record_telemetry_metrics();
                self.sync_springs();
            }
        }

        self.springs.update_all(dt, self.reduced_motion);
        if self.demo.is_some() {
            self.spectrum.step_demo(
                self.phase_secs,
                self.tools.audio.sink_volume as f32 / 100.0,
                self.tools.audio.sink_muted,
                dt,
                self.reduced_motion,
            );
            if self.mpris.active && self.mpris.status == "Playing" {
                self.demo_mpris_accum += dt;
                while self.demo_mpris_accum >= 1.0 {
                    self.demo_mpris_accum -= 1.0;
                    self.mpris.position_secs += 1;
                    if self.mpris.position_secs >= self.mpris.length_secs.max(1) {
                        let tracks = DemoSim::demo_tracks();
                        self.demo_track_idx = (self.demo_track_idx + 1) % tracks.len();
                        let (title, artist, len) = tracks[self.demo_track_idx];
                        self.mpris.title = title.into();
                        self.mpris.artist = artist.into();
                        self.mpris.length_secs = len;
                        self.mpris.position_secs = 0;
                    }
                }
            }
        } else if self.active_tab == ActiveTab::MediaNet {
            self.spectrum.update_from_target(
                &self.latest_fft_bands,
                dt,
                self.reduced_motion,
                self.latest_fft_live,
            );
            self.spectrum.update_pcm_telemetry(
                &self.latest_fft_waveform,
                self.latest_fft_rms,
                self.latest_fft_peak,
                dt,
                self.reduced_motion,
                self.tools.audio.sink_muted,
            );
        }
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

        if !self.reduced_motion && !self.no_color {
            if let Some(ref mut amb) = self.ambient {
                amb.update(delta);
            }
        }

        if self.state.aura.supported && self.state.aura.link_mode == AuraLinkMode::ThermalAura {
            self.thermal_aura_accum += dt;
            if self.thermal_aura_accum >= 1.5 {
                self.thermal_aura_accum = 0.0;
                let rgb = thermal_rgb_for_temp(self.telemetry.cpu_temp_c.unwrap_or(50.0));
                if rgb != self.last_thermal_rgb {
                    self.last_thermal_rgb = rgb;
                    self.state.aura.color1 = rgb;
                    self.apply_aura_hardware();
                }
            }
        }
    }

    pub fn pacing_mode(&self) -> (&'static str, Duration) {
        let ambient_active = !self.reduced_motion
            && !self.no_color
            && self
                .ambient
                .as_ref()
                .is_some_and(|a| a.mode() != AmbientMode::Off);
        let springs_active = self.springs.is_active()
            || !self.proc_tab.detail_cpu_spring.is_settled()
            || !self.proc_tab.detail_mem_spring.is_settled();
        let media_fft_active = self.active_tab == ActiveTab::MediaNet
            && (self.latest_fft_live || self.spectrum.active_signal);
        let media_net_scope_active = self.active_tab == ActiveTab::MediaNet && !self.no_color;
        let system_scope_active = self.active_tab == ActiveTab::System && !self.no_color;
        let toolbox_scope_active = self.active_tab == ActiveTab::Toolbox && !self.no_color;
        let dragging = self.drag_target != DragTarget::None;
        let high_rate = !self.reduced_motion
            && (ambient_active
                || (self.effects.has_active_effects() && !self.no_color)
                || springs_active
                || self.demo.is_some()
                || self.toast.is_some()
                || media_fft_active
                || media_net_scope_active
                || system_scope_active
                || toolbox_scope_active
                || dragging);

        if self.reduced_motion
            && (!self.effects.has_active_effects() || self.no_color)
            && !springs_active
            && self.demo.is_none()
            && self.toast.is_none()
            && !media_fft_active
            && !dragging
        {
            ("IDLE", Duration::from_millis(500))
        } else if high_rate {
            ("60Hz", Duration::from_micros(16_667))
        } else {
            ("10Hz", Duration::from_millis(100))
        }
    }

    pub fn target_frame_interval(&self) -> Duration {
        self.pacing_mode().1
    }

    pub fn record_frame_time(&mut self, elapsed: Duration) {
        let ms = elapsed.as_secs_f32() * 1000.0;
        self.last_frame_ms = if self.last_frame_ms <= 0.0 {
            ms
        } else {
            self.last_frame_ms * 0.8 + ms * 0.2
        };
    }

    pub fn perf_hud_text(&self) -> Option<String> {
        if !self.show_perf_hud {
            return None;
        }
        let (label, _) = self.pacing_mode();
        Some(format!("{} {:.1}ms", label, self.last_frame_ms))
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
        self.audio_fft.shutdown();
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

        if self.which_key_open {
            self.handle_which_key(key);
            return;
        }

        if let Some((ssid, mut password)) = self.wifi_pass_prompt.take() {
            match key.code {
                KeyCode::Esc => {
                    self.set_toast(format!("Cancelled Wi-Fi auth for {}", ssid), false);
                }
                KeyCode::Enter => {
                    if password.is_empty() {
                        self.cli_tools.send(ToolIntent::WifiConnect(ssid));
                    } else {
                        self.cli_tools
                            .send(ToolIntent::WifiConnectWithPassword { ssid, password });
                    }
                }
                KeyCode::Backspace => {
                    password.pop();
                    self.wifi_pass_prompt = Some((ssid, password));
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    if password.len() < 128 {
                        password.push(c);
                    }
                    self.wifi_pass_prompt = Some((ssid, password));
                }
                _ => {
                    self.wifi_pass_prompt = Some((ssid, password));
                }
            }
            return;
        }

        // Global shortcuts when not in active edit mode
        match key.code {
            KeyCode::Esc => {
                self.drag_target = DragTarget::None;
                if self.show_help {
                    self.show_help = false;
                } else if self.edit_mode != EditMode::None {
                    self.edit_mode = EditMode::None;
                } else if self.scrub_offset.is_some() {
                    self.scrub_offset = None;
                } else if self.zoomed_panel.is_some() {
                    self.zoomed_panel = None;
                } else if self.active_tab == ActiveTab::Processes
                    && self.proc_tab.inspected_pid.is_some()
                {
                    self.set_inspected_process(None);
                }
                return;
            }
            KeyCode::Char('!') if self.edit_mode == EditMode::None && !self.show_help => {
                self.trigger_top_diagnostic_fix();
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
            KeyCode::Char('Z') => {
                self.execute_command("zen_toggle");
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
            KeyCode::Char('T') => {
                self.execute_command("transparent_toggle");
                return;
            }
            KeyCode::Char('X') => {
                self.execute_command("demo_stress");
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
            KeyCode::Char('z') => {
                self.execute_command("zoom_toggle");
                return;
            }
            KeyCode::Char(' ') => {
                self.which_key_open = true;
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
        self.zoomed_panel = None;
        self.which_key_open = false;
        self.scrub_offset = None;
        self.wifi_pass_prompt = None;
        self.drag_target = DragTarget::None;
        self.processes.set_active(next == ActiveTab::Processes);
        self.toolbox_handle.set_active(next == ActiveTab::Toolbox);
        self.audio_fft.set_active(next == ActiveTab::MediaNet);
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
        if self.zoomed_panel.is_some() {
            self.zoomed_panel = Some(next);
        }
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
                KeyCode::Char('v') => {
                    self.overview_show_chassis = !self.overview_show_chassis;
                    self.set_toast(
                        if self.overview_show_chassis {
                            "Thermal Blueprint view enabled"
                        } else {
                            "Braille Fan Curve view enabled"
                        },
                        false,
                    );
                }
                KeyCode::Left | KeyCode::Char('h') if self.overview_show_chassis => {
                    self.chassis_node = self.chassis_node.prev();
                }
                KeyCode::Right | KeyCode::Char('l') if self.overview_show_chassis => {
                    self.chassis_node = self.chassis_node.next();
                }
                KeyCode::Char('c') if !self.overview_show_chassis => {
                    self.fan_target = self.fan_target.toggle();
                    self.set_toast(
                        format!("Viewing {} fan curve", self.fan_target.label()),
                        false,
                    );
                }
                KeyCode::Char('p') if !self.overview_show_chassis => {
                    self.apply_next_fan_preset();
                }
                KeyCode::Char('e') if !self.overview_show_chassis => {
                    self.state.fan_curve.enabled = !self.state.fan_curve.enabled;
                    self.daemon
                        .set_fan_curve_enabled(self.state.fan_curve.enabled);
                }
                KeyCode::Enter | KeyCode::Char(' ') if !self.overview_show_chassis => {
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
                if self.demo.is_some() {
                    self.set_toast(
                        format!("Demo battery limit -> {}%", self.state.charge_limit),
                        false,
                    );
                } else {
                    self.daemon.set_charge_limit(self.state.charge_limit);
                }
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
                KeyCode::Up | KeyCode::Char('k') => {
                    self.light_row = self.light_row.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.light_row = (self.light_row + 1).min(5);
                }
                KeyCode::Left | KeyCode::Char('h') => match self.light_row {
                    0 => self.adjust_display_brightness(-5),
                    1 => self.adjust_kbd_brightness(-1),
                    2 => {
                        self.state.aura.mode = self.state.aura.mode.prev();
                        self.apply_aura_hardware();
                    }
                    3 => self.adjust_armoury_spl(-5),
                    4 => self.toggle_panel_overdrive(),
                    5 => self.adjust_slash_brightness(-15),
                    _ => {}
                },
                KeyCode::Right | KeyCode::Char('l') => match self.light_row {
                    0 => self.adjust_display_brightness(5),
                    1 => self.adjust_kbd_brightness(1),
                    2 => {
                        self.state.aura.mode = self.state.aura.mode.next();
                        self.apply_aura_hardware();
                    }
                    3 => self.adjust_armoury_spl(5),
                    4 => self.toggle_mini_led(),
                    5 => self.adjust_slash_brightness(15),
                    _ => {}
                },
                KeyCode::Char('c') if self.light_row == 2 => {
                    const PRESETS: [(u8, u8, u8); 5] = [
                        (212, 168, 83),
                        (105, 195, 255),
                        (235, 95, 165),
                        (90, 225, 145),
                        (235, 85, 85),
                    ];
                    self.aura_color_idx = (self.aura_color_idx + 1) % PRESETS.len();
                    self.state.aura.link_mode = AuraLinkMode::Manual;
                    self.state.aura.color1 = PRESETS[self.aura_color_idx];
                    self.apply_aura_hardware();
                    self.set_toast(
                        format!("Aura Color -> #{}", format_rgb_hex(self.state.aura.color1)),
                        false,
                    );
                }
                KeyCode::Enter => match self.light_row {
                    1 => self.execute_command("kbd_cycle"),
                    2 => self.execute_command("aura_link_cycle"),
                    3 => self.cycle_armoury_sppt(),
                    4 => self.toggle_panel_overdrive(),
                    5 => self.toggle_slash_enabled(),
                    _ => {}
                },
                _ => {}
            },
            1 => {
                let modes_len = self.tools.gpu.supported_modes.len();
                let culprits_len = self.tools.gpu.dgpu.wake_culprits.len();
                let total_len = modes_len + culprits_len;
                if total_len > 0 {
                    match key.code {
                        KeyCode::Up => {
                            self.gpu_idx = self.gpu_idx.saturating_sub(1);
                        }
                        KeyCode::Char('k') if self.gpu_idx < modes_len => {
                            self.gpu_idx = self.gpu_idx.saturating_sub(1);
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            self.gpu_idx = (self.gpu_idx + 1).min(total_len - 1);
                        }
                        KeyCode::Char('k') | KeyCode::Char('K') if self.gpu_idx >= modes_len => {
                            let c_idx = self.gpu_idx - modes_len;
                            if let Some(c) = self.tools.gpu.dgpu.wake_culprits.get(c_idx).cloned() {
                                let sig = if key.code == KeyCode::Char('K') {
                                    9
                                } else {
                                    15
                                };
                                self.kill_or_inspect_pid(c.pid, &c.name, sig);
                                if self.demo.is_some()
                                    && c_idx < self.tools.gpu.dgpu.wake_culprits.len()
                                {
                                    self.tools.gpu.dgpu.wake_culprits.remove(c_idx);
                                    let new_total = self.tools.gpu.supported_modes.len()
                                        + self.tools.gpu.dgpu.wake_culprits.len();
                                    if new_total > 0 {
                                        self.gpu_idx = self.gpu_idx.min(new_total - 1);
                                    } else {
                                        self.gpu_idx = 0;
                                    }
                                }
                            }
                        }
                        KeyCode::Enter => {
                            if self.gpu_idx < modes_len {
                                if let Some(mode) =
                                    self.tools.gpu.supported_modes.get(self.gpu_idx).cloned()
                                {
                                    if self.demo.is_some() {
                                        self.tools.gpu.current_mode = mode.clone();
                                        self.set_toast(format!("Demo GPU mode -> {}", mode), false);
                                    } else {
                                        self.cli_tools.send(ToolIntent::GpuSetMode(mode));
                                    }
                                }
                            } else if let Some(c) = self
                                .tools
                                .gpu
                                .dgpu
                                .wake_culprits
                                .get(self.gpu_idx - modes_len)
                                .cloned()
                            {
                                self.jump_to_process_inspector(c.pid, &c.name);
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
                            if let Some(prof) = self
                                .tools
                                .tuned
                                .available_profiles
                                .get(self.tuned_idx)
                                .cloned()
                            {
                                if self.demo.is_some() {
                                    self.tools.tuned.active_profile = prof.clone();
                                    self.set_toast(format!("Demo Tuned -> {}", prof), false);
                                } else {
                                    self.cli_tools.send(ToolIntent::TunedSetProfile(prof));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            3 => match key.code {
                KeyCode::Char('v') => {
                    self.hardware_show_chassis = !self.hardware_show_chassis;
                    self.set_toast(
                        if self.hardware_show_chassis {
                            "Panel 4 -> Live Thermal Chassis Blueprint"
                        } else {
                            "Panel 4 -> Thermal Sensor Matrix"
                        },
                        false,
                    );
                }
                KeyCode::Left | KeyCode::Char('h') | KeyCode::Up | KeyCode::Char('k')
                    if self.hardware_show_chassis =>
                {
                    self.chassis_node = self.chassis_node.prev();
                }
                KeyCode::Right | KeyCode::Char('l') | KeyCode::Down | KeyCode::Char('j')
                    if self.hardware_show_chassis =>
                {
                    self.chassis_node = self.chassis_node.next();
                }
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
                self.clamp_audio_idx();
                let max_idx = self.audio_max_idx();
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.audio_idx = self.audio_idx.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.audio_idx = (self.audio_idx + 1).min(max_idx);
                    }
                    KeyCode::Char('v') => self.cycle_audio_viz_mode(),
                    KeyCode::Char('b') => self.toggle_audio_viz_alt(),
                    KeyCode::Char('i') => self.toggle_audio_device_view(),
                    KeyCode::Char('p') => {
                        self.trigger_mpris(MprisCommand::PlayPause);
                    }
                    KeyCode::Char('P') => {
                        self.trigger_mpris(MprisCommand::CyclePlayer);
                    }
                    KeyCode::Char('<') | KeyCode::Char(',') => {
                        self.trigger_mpris(MprisCommand::Previous);
                    }
                    KeyCode::Char('>') | KeyCode::Char('.') => {
                        self.trigger_mpris(MprisCommand::Next);
                    }
                    KeyCode::Char('{') => {
                        self.trigger_mpris(MprisCommand::SeekBySecs(-10));
                    }
                    KeyCode::Char('}') => {
                        self.trigger_mpris(MprisCommand::SeekBySecs(10));
                    }
                    KeyCode::Left | KeyCode::Char('h') => {
                        self.adjust_selected_audio_delta(-5);
                    }
                    KeyCode::Right | KeyCode::Char('l') => {
                        self.adjust_selected_audio_delta(5);
                    }
                    KeyCode::Char('-') => {
                        self.adjust_selected_audio_delta(-1);
                    }
                    KeyCode::Char('+') | KeyCode::Char('=') => {
                        self.adjust_selected_audio_delta(1);
                    }
                    KeyCode::Char('0') => {
                        self.set_selected_audio_exact(100);
                    }
                    KeyCode::Char('M') => {
                        self.toggle_sink_mute();
                    }
                    KeyCode::Char('u') => {
                        self.toggle_source_mute();
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        self.toggle_selected_audio_or_activate();
                    }
                    _ => {}
                }
            }
            1 => {
                let vis = filtered_wifi_indices(&self.tools.wifi, self.wifi_filter, self.wifi_sort);
                let max_idx = vis.len();
                self.wifi_idx = self.wifi_idx.min(max_idx);
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.wifi_idx = self.wifi_idx.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.wifi_idx = (self.wifi_idx + 1).min(max_idx);
                    }
                    KeyCode::Left | KeyCode::Char('h') => match self.wifi_scope_mode {
                        WifiScopeMode::NetScope => {
                            let max_back = self.history.cpu.len().saturating_sub(1);
                            if max_back > 0 {
                                let cur = self.scrub_offset.unwrap_or(0);
                                self.scrub_offset = Some((cur + 1).min(max_back));
                            }
                        }
                        WifiScopeMode::RfSpectrum => {
                            self.wifi_rf_band = self.wifi_rf_band.prev();
                            self.set_toast(
                                format!("RF Band -> {}", self.wifi_rf_band.short_label()),
                                false,
                            );
                        }
                        WifiScopeMode::SignalRadar => {
                            self.wifi_filter = self.wifi_filter.next();
                            let new_max = filtered_wifi_indices(
                                &self.tools.wifi,
                                self.wifi_filter,
                                self.wifi_sort,
                            )
                            .len();
                            self.wifi_idx = self.wifi_idx.min(new_max);
                            self.set_toast(
                                format!("Wi-Fi Filter -> {}", self.wifi_filter.short_label()),
                                false,
                            );
                        }
                    },
                    KeyCode::Right | KeyCode::Char('l') => match self.wifi_scope_mode {
                        WifiScopeMode::NetScope => {
                            if let Some(cur) = self.scrub_offset {
                                self.scrub_offset = if cur <= 1 { None } else { Some(cur - 1) };
                            }
                        }
                        WifiScopeMode::RfSpectrum => {
                            self.wifi_rf_band = self.wifi_rf_band.next();
                            self.set_toast(
                                format!("RF Band -> {}", self.wifi_rf_band.short_label()),
                                false,
                            );
                        }
                        WifiScopeMode::SignalRadar => {
                            self.wifi_filter = self.wifi_filter.next();
                            let new_max = filtered_wifi_indices(
                                &self.tools.wifi,
                                self.wifi_filter,
                                self.wifi_sort,
                            )
                            .len();
                            self.wifi_idx = self.wifi_idx.min(new_max);
                            self.set_toast(
                                format!("Wi-Fi Filter -> {}", self.wifi_filter.short_label()),
                                false,
                            );
                        }
                    },
                    KeyCode::Char('0') => {
                        self.scrub_offset = None;
                    }
                    KeyCode::Char('v') => {
                        self.wifi_scope_mode = self.wifi_scope_mode.next();
                        if self.wifi_scope_mode != WifiScopeMode::NetScope {
                            self.scrub_offset = None;
                        }
                        if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                            self.effects.trigger_focus_glint(r, self.theme.primary);
                        }
                        self.set_toast(
                            format!("Wi-Fi Scope -> {}", self.wifi_scope_mode.name()),
                            false,
                        );
                    }
                    KeyCode::Char('g') => match self.wifi_scope_mode {
                        WifiScopeMode::NetScope => {
                            self.wifi_net_log_scale = !self.wifi_net_log_scale;
                            self.set_toast(
                                format!(
                                    "Net Scale -> {}",
                                    if self.wifi_net_log_scale {
                                        "Symlog"
                                    } else {
                                        "Linear"
                                    }
                                ),
                                false,
                            );
                        }
                        WifiScopeMode::RfSpectrum | WifiScopeMode::SignalRadar => {
                            self.wifi_rf_band = self.wifi_rf_band.next();
                            self.set_toast(
                                format!("RF Band -> {}", self.wifi_rf_band.short_label()),
                                false,
                            );
                        }
                    },
                    KeyCode::Char('b') => {
                        self.wifi_filter = self.wifi_filter.next();
                        let new_max = filtered_wifi_indices(
                            &self.tools.wifi,
                            self.wifi_filter,
                            self.wifi_sort,
                        )
                        .len();
                        self.wifi_idx = self.wifi_idx.min(new_max);
                        self.set_toast(
                            format!("Wi-Fi Filter -> {}", self.wifi_filter.short_label()),
                            false,
                        );
                    }
                    KeyCode::Char('o') => {
                        self.wifi_sort = self.wifi_sort.next();
                        let new_max = filtered_wifi_indices(
                            &self.tools.wifi,
                            self.wifi_filter,
                            self.wifi_sort,
                        )
                        .len();
                        self.wifi_idx = self.wifi_idx.min(new_max);
                        self.set_toast(
                            format!("Wi-Fi Sort -> {}", self.wifi_sort.short_label()),
                            false,
                        );
                    }
                    KeyCode::Char('R') => {
                        self.trigger_wifi_rescan();
                    }
                    KeyCode::Char('x') => {
                        self.disconnect_active_wifi();
                    }
                    KeyCode::Char('D') => {
                        if let Some(&net_idx) =
                            self.wifi_idx.checked_sub(1).and_then(|p| vis.get(p))
                        {
                            self.forget_wifi_profile(net_idx);
                        }
                    }
                    KeyCode::Char('c') => {
                        self.net_session_rx_bytes = 0;
                        self.net_session_tx_bytes = 0;
                        self.net_session_peak_rx = 0.0;
                        self.net_session_peak_tx = 0.0;
                        self.net_last_rx_total = self.telemetry.net_rx_bytes_total;
                        self.net_last_tx_total = self.telemetry.net_tx_bytes_total;
                        self.set_toast("Net session counters reset", false);
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        if self.scrub_offset.is_some() {
                            self.scrub_offset = None;
                        } else {
                            self.activate_selected_wifi(&vis);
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
                        if self.demo.is_some() {
                            if self.bt_idx == 0 {
                                self.tools.bluetooth.powered = !self.tools.bluetooth.powered;
                            } else if let Some(dev) =
                                self.tools.bluetooth.devices.get_mut(self.bt_idx - 1)
                            {
                                dev.connected = !dev.connected;
                                let msg = format!(
                                    "Demo BT {} -> {}",
                                    dev.name,
                                    if dev.connected {
                                        "connected"
                                    } else {
                                        "disconnected"
                                    }
                                );
                                self.set_toast(msg, false);
                            }
                        } else if self.bt_idx == 0 {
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

    fn trigger_wifi_rescan(&mut self) {
        self.wifi_scan_age = 0.0;
        if self.demo.is_some() {
            self.set_toast("Demo Wi-Fi RF scan complete", false);
        } else {
            self.cli_tools.send(ToolIntent::WifiRescan);
        }
    }

    fn disconnect_active_wifi(&mut self) {
        if self.demo.is_some() {
            for net in &mut self.tools.wifi.networks {
                net.in_use = false;
            }
            for ap in &mut self.tools.wifi.aps {
                ap.in_use = false;
            }
            self.tools.wifi.active_ssid = None;
            self.tools.wifi.ip4_address = None;
            self.tools.wifi.gateway = None;
            self.set_toast("Demo Wi-Fi disconnected", false);
        } else {
            let ssid = self.tools.wifi.active_ssid.clone().unwrap_or_default();
            self.cli_tools.send(ToolIntent::WifiDisconnect(ssid));
        }
    }

    fn forget_wifi_profile(&mut self, net_idx: usize) {
        let Some(net) = self.tools.wifi.networks.get(net_idx) else {
            return;
        };
        let ssid = net.ssid.clone();
        let is_saved = net.saved;
        if self.demo.is_some() {
            if let Some(n) = self.tools.wifi.networks.get_mut(net_idx) {
                n.saved = false;
            }
            self.tools.wifi.saved_profiles.retain(|p| p != &ssid);
            self.set_toast(format!("Forgot demo Wi-Fi profile: {}", ssid), false);
        } else if is_saved {
            self.cli_tools.send(ToolIntent::WifiForget(ssid));
        } else {
            self.set_toast(format!("{} is not a saved profile", ssid), false);
        }
    }

    fn activate_selected_wifi(&mut self, vis: &[usize]) {
        if self.wifi_idx == 0 {
            if self.demo.is_some() {
                self.tools.wifi.radio_enabled = !self.tools.wifi.radio_enabled;
                if !self.tools.wifi.radio_enabled {
                    for net in &mut self.tools.wifi.networks {
                        net.in_use = false;
                    }
                    for ap in &mut self.tools.wifi.aps {
                        ap.in_use = false;
                    }
                    self.tools.wifi.active_ssid = None;
                }
            } else {
                let target = !self.tools.wifi.radio_enabled;
                self.cli_tools.send(ToolIntent::WifiToggleRadio(target));
            }
            return;
        }

        let Some(&net_idx) = vis.get(self.wifi_idx - 1) else {
            return;
        };
        let Some(net) = self.tools.wifi.networks.get(net_idx).cloned() else {
            return;
        };

        if self.demo.is_some() {
            for (i, n) in self.tools.wifi.networks.iter_mut().enumerate() {
                n.in_use = i == net_idx;
                if i == net_idx {
                    n.saved = true;
                }
            }
            let mut marked = false;
            for ap in &mut self.tools.wifi.aps {
                if !marked && ap.ssid == net.ssid {
                    ap.in_use = true;
                    marked = true;
                } else {
                    ap.in_use = false;
                }
            }
            self.tools.wifi.active_ssid = Some(net.ssid.clone());
            self.tools.wifi.ip4_address = Some("192.168.1.42/24".into());
            self.tools.wifi.gateway = Some("192.168.1.1".into());
            if !self
                .tools
                .wifi
                .saved_profiles
                .iter()
                .any(|p| p == &net.ssid)
            {
                self.tools.wifi.saved_profiles.push(net.ssid.clone());
            }
            self.set_toast(format!("Demo Wi-Fi -> {}", net.ssid), false);
        } else if net.saved || net.security_short() == "OPEN" {
            self.cli_tools.send(ToolIntent::WifiConnect(net.ssid));
        } else {
            self.wifi_pass_prompt = Some((net.ssid, String::new()));
        }
    }

    fn record_telemetry_metrics(&mut self) {
        let iface = &self.telemetry.net_iface;
        if iface != &self.net_last_iface {
            self.net_last_iface = iface.clone();
            self.net_last_rx_total = self.telemetry.net_rx_bytes_total;
            self.net_last_tx_total = self.telemetry.net_tx_bytes_total;
        } else {
            if self.telemetry.net_rx_bytes_total >= self.net_last_rx_total {
                self.net_session_rx_bytes = self
                    .net_session_rx_bytes
                    .saturating_add(self.telemetry.net_rx_bytes_total - self.net_last_rx_total);
            }
            if self.telemetry.net_tx_bytes_total >= self.net_last_tx_total {
                self.net_session_tx_bytes = self
                    .net_session_tx_bytes
                    .saturating_add(self.telemetry.net_tx_bytes_total - self.net_last_tx_total);
            }
            self.net_last_rx_total = self.telemetry.net_rx_bytes_total;
            self.net_last_tx_total = self.telemetry.net_tx_bytes_total;
        }
        if self.telemetry.net_rx_kbs.is_finite() {
            self.net_session_peak_rx = self.net_session_peak_rx.max(self.telemetry.net_rx_kbs);
        }
        if self.telemetry.net_tx_kbs.is_finite() {
            self.net_session_peak_tx = self.net_session_peak_tx.max(self.telemetry.net_tx_kbs);
        }
        if self.telemetry.mem_pct.is_finite() {
            self.springs.mem_peak_pct = self.springs.mem_peak_pct.max(self.telemetry.mem_pct);
        }

        let dev = &self.telemetry.disk_io.device;
        if dev != &self.storage_last_dev {
            self.storage_last_dev = dev.clone();
            self.storage_last_read_total = self.telemetry.disk_io.read_bytes_total;
            self.storage_last_write_total = self.telemetry.disk_io.write_bytes_total;
        } else {
            if self.telemetry.disk_io.read_bytes_total >= self.storage_last_read_total {
                self.storage_session_read_bytes = self.storage_session_read_bytes.saturating_add(
                    self.telemetry.disk_io.read_bytes_total - self.storage_last_read_total,
                );
            }
            if self.telemetry.disk_io.write_bytes_total >= self.storage_last_write_total {
                self.storage_session_write_bytes = self.storage_session_write_bytes.saturating_add(
                    self.telemetry.disk_io.write_bytes_total - self.storage_last_write_total,
                );
            }
            self.storage_last_read_total = self.telemetry.disk_io.read_bytes_total;
            self.storage_last_write_total = self.telemetry.disk_io.write_bytes_total;
        }
        if self.telemetry.disk_io.read_kbs.is_finite() {
            self.storage_peak_read_kbs = self
                .storage_peak_read_kbs
                .max(self.telemetry.disk_io.read_kbs);
        }
        if self.telemetry.disk_io.write_kbs.is_finite() {
            self.storage_peak_write_kbs = self
                .storage_peak_write_kbs
                .max(self.telemetry.disk_io.write_kbs);
        }
    }

    fn set_selected_disk_device(&mut self, dev: Option<String>) {
        self.selected_disk_dev = dev.clone();
        self.scrub_offset = None;
        self.history.clear_disk();
        self.storage_session_read_bytes = 0;
        self.storage_session_write_bytes = 0;
        self.storage_peak_read_kbs = 0.0;
        self.storage_peak_write_kbs = 0.0;
        self.storage_last_dev.clear();
        self.springs.disk_read_kbs.snap(0.0);
        self.springs.disk_write_kbs.snap(0.0);

        if self.demo.is_some() {
            self.telemetry.disk_io.device = dev.clone().unwrap_or_else(|| "ALL".into());
            self.storage_last_dev = self.telemetry.disk_io.device.clone();
            self.storage_last_read_total = self.telemetry.disk_io.read_bytes_total;
            self.storage_last_write_total = self.telemetry.disk_io.write_bytes_total;
        } else {
            self.telemetry_handle.select_disk_device(dev.clone());
        }

        let label = dev.as_deref().unwrap_or("ALL");
        if let Some(&r) = self.hitboxes.panel_rects.get(1) {
            self.effects.trigger_focus_glint(r, self.theme.primary);
        }
        self.set_toast(format!("Block Device -> {}", label), false);
    }

    fn cycle_disk_device(&mut self) {
        let devs = &self.telemetry.disk_io.devices;
        let next: Option<String> = if devs.is_empty() {
            None
        } else if let Some(cur) = &self.selected_disk_dev {
            if let Some(pos) = devs.iter().position(|d| d == cur) {
                if pos + 1 < devs.len() {
                    Some(devs[pos + 1].clone())
                } else {
                    None
                }
            } else {
                Some(devs[0].clone())
            }
        } else {
            Some(devs[0].clone())
        };
        self.set_selected_disk_device(next);
    }

    fn cycle_storage_mode(&mut self) {
        self.storage_mode = self.storage_mode.next();
        if let Some(&r) = self.hitboxes.panel_rects.get(1) {
            self.effects.trigger_focus_glint(r, self.theme.primary);
        }
        self.set_toast(
            format!("Storage Scope -> {}", self.storage_mode.name()),
            false,
        );
    }

    fn toggle_storage_scale(&mut self) {
        self.storage_log_scale = !self.storage_log_scale;
        if let Some(&r) = self.hitboxes.panel_rects.get(1) {
            self.effects.trigger_focus_glint(r, self.theme.accent);
        }
        self.set_toast(
            format!(
                "Storage Scale -> {}",
                if self.storage_log_scale {
                    "Symlog"
                } else {
                    "Linear"
                }
            ),
            false,
        );
    }

    fn cycle_storage_sort(&mut self) {
        self.storage_sort = self.storage_sort.next();
        self.tb_scroll[1] = 0;
        self.set_toast(
            format!("Mount Sort -> {}", self.storage_sort.short_label()),
            false,
        );
    }

    fn trigger_storage_refresh(&mut self) {
        self.toolbox_handle.send(ToolboxIntent::RefreshDisks);
        self.telemetry_handle.refresh();
        self.set_toast("Refreshing storage mounts & diskstats...", false);
    }

    fn cycle_net_iface(&mut self) {
        let ifaces = &self.telemetry.net_ifaces;
        let next: Option<String> = if ifaces.is_empty() {
            None
        } else if let Some(cur) = &self.selected_net_iface {
            if let Some(pos) = ifaces.iter().position(|n| n == cur) {
                if pos + 1 < ifaces.len() {
                    Some(ifaces[pos + 1].clone())
                } else {
                    None
                }
            } else {
                Some(ifaces[0].clone())
            }
        } else {
            Some(ifaces[0].clone())
        };

        self.selected_net_iface = next.clone();
        self.history.clear_net();
        self.net_session_rx_bytes = 0;
        self.net_session_tx_bytes = 0;
        self.net_session_peak_rx = 0.0;
        self.net_session_peak_tx = 0.0;
        self.net_last_iface.clear();
        self.springs.net_rx_kbs.snap(0.0);
        self.springs.net_tx_kbs.snap(0.0);

        if self.demo.is_some() {
            let target_iface = next
                .clone()
                .or_else(|| self.telemetry.net_ifaces.first().cloned())
                .unwrap_or_else(|| "wlo1".into());
            self.telemetry.net_iface = target_iface;
            self.net_last_iface = self.telemetry.net_iface.clone();
            self.net_last_rx_total = self.telemetry.net_rx_bytes_total;
            self.net_last_tx_total = self.telemetry.net_tx_bytes_total;
        } else {
            self.telemetry_handle.select_net_iface(next.clone());
        }

        let label = next.as_deref().unwrap_or("Auto");
        if let Some(&r) = self.hitboxes.panel_rects.get(1) {
            self.effects.trigger_focus_glint(r, self.theme.primary);
        }
        self.set_toast(format!("Net Interface -> {}", label), false);
    }

    fn handle_system_key(&mut self, key: KeyEvent) {
        match self.current_panel() {
            0 => match key.code {
                KeyCode::Left | KeyCode::Char('h') => {
                    let max_back = self.history.cpu.len().saturating_sub(1);
                    if max_back > 0 {
                        let cur = self.scrub_offset.unwrap_or(0);
                        self.scrub_offset = Some((cur + 1).min(max_back));
                    }
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    if let Some(cur) = self.scrub_offset {
                        self.scrub_offset = if cur <= 1 { None } else { Some(cur - 1) };
                    }
                }
                KeyCode::Enter | KeyCode::Char('0') => {
                    self.scrub_offset = None;
                }
                _ => {}
            },
            1 => match key.code {
                KeyCode::Left | KeyCode::Char('h') => {
                    let max_back = self.history.cpu.len().saturating_sub(1);
                    if max_back > 0 {
                        let cur = self.scrub_offset.unwrap_or(0);
                        self.scrub_offset = Some((cur + 1).min(max_back));
                    }
                }
                KeyCode::Right | KeyCode::Char('l') => {
                    if let Some(cur) = self.scrub_offset {
                        self.scrub_offset = if cur <= 1 { None } else { Some(cur - 1) };
                    }
                }
                KeyCode::Enter | KeyCode::Char('0') => {
                    self.scrub_offset = None;
                }
                KeyCode::Char('v') | KeyCode::Down | KeyCode::Char('j') => {
                    self.mem_net_mode = self.mem_net_mode.next();
                    if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                        self.effects.trigger_focus_glint(r, self.theme.primary);
                    }
                    self.set_toast(format!("Scope Mode -> {}", self.mem_net_mode.name()), false);
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.mem_net_mode = self.mem_net_mode.prev();
                    if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                        self.effects.trigger_focus_glint(r, self.theme.primary);
                    }
                    self.set_toast(format!("Scope Mode -> {}", self.mem_net_mode.name()), false);
                }
                KeyCode::Char('g') => {
                    self.mem_net_log_scale = !self.mem_net_log_scale;
                    if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                        self.effects.trigger_focus_glint(r, self.theme.accent);
                    }
                    self.set_toast(
                        format!(
                            "Net Scale -> {}",
                            if self.mem_net_log_scale {
                                "Symlog"
                            } else {
                                "Linear"
                            }
                        ),
                        false,
                    );
                }
                KeyCode::Char('i') => {
                    self.cycle_net_iface();
                }
                KeyCode::Char('c') => {
                    self.net_session_rx_bytes = 0;
                    self.net_session_tx_bytes = 0;
                    self.net_session_peak_rx = 0.0;
                    self.net_session_peak_tx = 0.0;
                    self.net_last_rx_total = self.telemetry.net_rx_bytes_total;
                    self.net_last_tx_total = self.telemetry.net_tx_bytes_total;
                    self.set_toast("Net session counters reset", false);
                }
                _ => {}
            },
            3 => {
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
                    KeyCode::Enter => {
                        if let Some((cmd_id, _)) = SYSTEM_ACTIONS.get(self.action_idx) {
                            self.execute_command(cmd_id);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn cycle_system_appearance(&mut self, forward: bool) {
        let Some((cmd_id, _)) = SYSTEM_ACTIONS.get(self.action_idx) else {
            return;
        };
        match *cmd_id {
            "font_studio" => self.adjust_font_size(if forward { 0.5 } else { -0.5 }),
            "theme_cycle" => self.cycle_theme(forward),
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

    fn cycle_theme(&mut self, forward: bool) {
        if self.custom_themes.is_empty() {
            let next = if forward {
                self.theme.preset.next()
            } else {
                self.theme.preset.prev()
            };
            self.set_theme_preset(next);
            return;
        }
        if let Some(idx) = self.active_custom_theme {
            if forward {
                if idx + 1 < self.custom_themes.len() {
                    self.active_custom_theme = Some(idx + 1);
                    self.rebuild_theme_palette();
                    self.effects
                        .trigger_action_pulse(self.hitboxes.content_area, self.theme.primary);
                    self.save_preferences();
                    self.set_toast(format!("Theme -> {}", self.active_theme_name()), false);
                } else {
                    self.set_theme_preset(ThemePreset::Ronin);
                }
            } else if idx > 0 {
                self.active_custom_theme = Some(idx - 1);
                self.rebuild_theme_palette();
                self.effects
                    .trigger_action_pulse(self.hitboxes.content_area, self.theme.primary);
                self.save_preferences();
                self.set_toast(format!("Theme -> {}", self.active_theme_name()), false);
            } else {
                self.set_theme_preset(ThemePreset::NativeAnsi);
            }
        } else if forward && self.theme.preset == ThemePreset::NativeAnsi {
            self.active_custom_theme = Some(0);
            self.rebuild_theme_palette();
            self.effects
                .trigger_action_pulse(self.hitboxes.content_area, self.theme.primary);
            self.save_preferences();
            self.set_toast(format!("Theme -> {}", self.active_theme_name()), false);
        } else if !forward && self.theme.preset == ThemePreset::Ronin {
            self.active_custom_theme = Some(self.custom_themes.len() - 1);
            self.rebuild_theme_palette();
            self.effects
                .trigger_action_pulse(self.hitboxes.content_area, self.theme.primary);
            self.save_preferences();
            self.set_toast(format!("Theme -> {}", self.active_theme_name()), false);
        } else {
            let next = if forward {
                self.theme.preset.next()
            } else {
                self.theme.preset.prev()
            };
            self.set_theme_preset(next);
        }
    }

    fn set_theme_preset(&mut self, preset: ThemePreset) {
        self.active_custom_theme = None;
        self.theme = ThemePalette::from_preset(preset);
        self.rebuild_theme_palette();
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
            KeyCode::Up => {
                self.tb_scroll[p] = self.tb_scroll[p].saturating_sub(1);
            }
            KeyCode::Char('k') if p != 3 => {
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
            KeyCode::Char('v') if p == 1 => {
                self.cycle_storage_mode();
            }
            KeyCode::Char('b') if p == 1 => {
                if self.storage_mode == StorageScopeMode::CapacityMap {
                    self.cycle_storage_sort();
                } else {
                    self.toggle_storage_scale();
                }
            }
            KeyCode::Char('i') if p == 1 => {
                self.cycle_disk_device();
            }
            KeyCode::Char('o') if p == 1 => {
                self.cycle_storage_sort();
            }
            KeyCode::Char('R') if p == 1 => {
                self.trigger_storage_refresh();
            }
            KeyCode::Char('c') if p == 1 => {
                self.storage_session_read_bytes = 0;
                self.storage_session_write_bytes = 0;
                self.storage_peak_read_kbs = self.telemetry.disk_io.read_kbs;
                self.storage_peak_write_kbs = self.telemetry.disk_io.write_kbs;
                self.set_toast("Storage session counters reset", false);
            }
            KeyCode::Left | KeyCode::Char('h') if p == 1 => {
                let max_back = self.history.disk_read.len().saturating_sub(1);
                if max_back > 0 {
                    let next = match self.scrub_offset {
                        None => 1.min(max_back),
                        Some(cur) => (cur + 2).min(max_back),
                    };
                    self.scrub_offset = Some(next);
                }
            }
            KeyCode::Right | KeyCode::Char('l') if p == 1 => {
                if let Some(cur) = self.scrub_offset {
                    self.scrub_offset = if cur <= 2 { None } else { Some(cur - 2) };
                }
            }
            KeyCode::Char('0') if p == 1 => {
                self.scrub_offset = None;
            }
            KeyCode::Enter if p == 1 => {
                if self.scrub_offset.is_some() {
                    self.scrub_offset = None;
                } else {
                    let order = sorted_disk_indices(&self.toolbox.disks, self.storage_sort);
                    if let Some(&orig_idx) = order.get(self.tb_scroll[1]) {
                        if let Some(disk) = self.toolbox.disks.get(orig_idx) {
                            if let Some(blk) = mount_source_to_block_dev(&disk.source) {
                                if self.selected_disk_dev.as_deref() == Some(blk.as_str()) {
                                    self.set_selected_disk_device(None);
                                } else {
                                    self.set_selected_disk_device(Some(blk));
                                }
                            } else {
                                self.cycle_disk_device();
                            }
                        }
                    }
                }
            }
            KeyCode::Char('y') if p == 1 => {
                let order = sorted_disk_indices(&self.toolbox.disks, self.storage_sort);
                let mount_str = order
                    .get(self.tb_scroll[1])
                    .and_then(|&idx| self.toolbox.disks.get(idx))
                    .map(|d| {
                        let t = d.targets.join(",");
                        let g = 1024.0 * 1024.0 * 1024.0;
                        format!(
                            "{} ({}) {:.1}/{:.1}G {}%",
                            t,
                            d.fstype,
                            d.used as f64 / g,
                            d.size as f64 / g,
                            d.pct
                        )
                    })
                    .unwrap_or_else(|| "no mounts".into());
                let io = &self.telemetry.disk_io;
                let summary = format!(
                    "{} | {}: R:{} W:{} Busy:{:.0}%",
                    mount_str,
                    if io.device.is_empty() {
                        "ALL"
                    } else {
                        &io.device
                    },
                    format_rate_compact(io.read_kbs),
                    format_rate_compact(io.write_kbs),
                    io.busy_pct
                );
                self.copy_to_clipboard(&summary, "storage");
            }
            KeyCode::Char('y') if p == 3 => {
                if let Some(sock) = self.toolbox.net.sockets.get(self.tb_scroll[3]).cloned() {
                    let pname = sock.process.as_deref().unwrap_or("-");
                    let txt = format!("{} {}:{} {}", sock.proto, sock.addr, sock.port, pname);
                    self.copy_to_clipboard(&txt, "socket");
                }
            }
            KeyCode::Char('k') | KeyCode::Char('K') if p == 3 => {
                let idx = self.tb_scroll[3];
                if let Some(sock) = self.toolbox.net.sockets.get(idx).cloned() {
                    if let Some(pid) = sock.pid {
                        let sig = if key.code == KeyCode::Char('K') {
                            9
                        } else {
                            15
                        };
                        let label = sock.process.as_deref().unwrap_or("socket");
                        self.kill_or_inspect_pid(pid, label, sig);
                        if self.demo.is_some() && idx < self.toolbox.net.sockets.len() {
                            self.toolbox.net.sockets.remove(idx);
                            let nlen = self.toolbox.net.sockets.len();
                            self.tb_scroll[3] = self.tb_scroll[3].min(nlen.saturating_sub(1));
                        }
                    } else {
                        self.set_toast("Socket PID unknown (needs privileges)", true);
                    }
                }
            }
            KeyCode::Enter if p == 3 => {
                if let Some(sock) = self.toolbox.net.sockets.get(self.tb_scroll[3]).cloned() {
                    if let Some(pid) = sock.pid {
                        let label = sock.process.as_deref().unwrap_or("socket");
                        self.jump_to_process_inspector(pid, label);
                    } else {
                        self.set_toast("Socket PID unknown", true);
                    }
                }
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
        if self.show_help || self.palette_modal.open || self.proc_tab.modal != ProcessModal::None {
            return;
        }
        let pos = ratatui::layout::Position::new(mouse.column, mouse.row);
        if self.drag_target != DragTarget::None {
            match mouse.kind {
                MouseEventKind::Drag(MouseButton::Left) => {
                    self.apply_active_drag(pos);
                    return;
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    self.finish_active_drag(pos);
                    return;
                }
                _ => {}
            }
        }
        if self.edit_mode != EditMode::None {
            return;
        }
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
                if self.hitboxes.diag_fix_rect.contains(pos) {
                    self.trigger_top_diagnostic_fix();
                    return;
                }
                if self.hitboxes.diag_dismiss_rect.contains(pos) {
                    self.diag_dismissed = true;
                    return;
                }
                for (i, rect) in self.hitboxes.tab_rects.iter().enumerate() {
                    if rect.contains(pos) {
                        self.switch_tab(ActiveTab::from_index(i));
                        return;
                    }
                }
                if self.active_tab == ActiveTab::Overview
                    && self.hitboxes.overview_mode_chip_rect.contains(pos)
                {
                    self.overview_show_chassis = !self.overview_show_chassis;
                    return;
                }
                if self.active_tab == ActiveTab::Hardware
                    && self.hitboxes.hw_sensor_mode_chip_rect.contains(pos)
                {
                    self.hardware_show_chassis = !self.hardware_show_chassis;
                    return;
                }
                if self.active_tab == ActiveTab::System
                    && self.hitboxes.sys_mem_mode_chip_rect.contains(pos)
                {
                    self.panel_focus[ActiveTab::System.index()] = 1;
                    self.mem_net_mode = self.mem_net_mode.next();
                    if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                        self.effects.trigger_focus_glint(r, self.theme.primary);
                    }
                    self.set_toast(format!("Scope Mode -> {}", self.mem_net_mode.name()), false);
                    return;
                }
                if self.active_tab == ActiveTab::System
                    && self.hitboxes.sys_mem_scale_chip_rect.contains(pos)
                {
                    self.panel_focus[ActiveTab::System.index()] = 1;
                    self.mem_net_log_scale = !self.mem_net_log_scale;
                    if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                        self.effects.trigger_focus_glint(r, self.theme.accent);
                    }
                    self.set_toast(
                        format!(
                            "Net Scale -> {}",
                            if self.mem_net_log_scale {
                                "Symlog"
                            } else {
                                "Linear"
                            }
                        ),
                        false,
                    );
                    return;
                }
                if self.active_tab == ActiveTab::System
                    && self.hitboxes.sys_net_iface_chip_rect.contains(pos)
                {
                    self.panel_focus[ActiveTab::System.index()] = 1;
                    self.cycle_net_iface();
                    return;
                }
                if self.active_tab == ActiveTab::MediaNet {
                    if self.hitboxes.audio_mode_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.cycle_audio_viz_mode();
                        return;
                    }
                    if self.hitboxes.audio_sub_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.toggle_audio_viz_alt();
                        return;
                    }
                    if self.hitboxes.audio_mpris_prev_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.trigger_mpris(MprisCommand::Previous);
                        return;
                    }
                    if self.hitboxes.audio_mpris_play_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.trigger_mpris(MprisCommand::PlayPause);
                        return;
                    }
                    if self.hitboxes.audio_mpris_next_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.trigger_mpris(MprisCommand::Next);
                        return;
                    }
                    if self.hitboxes.audio_mpris_player_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.trigger_mpris(MprisCommand::CyclePlayer);
                        return;
                    }
                    if self.hitboxes.audio_mpris_bar_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.mpris_seek_origin_secs = self.mpris.position_secs;
                        self.drag_target = DragTarget::MprisSeekBar;
                        self.apply_active_drag(pos);
                        return;
                    }
                    if self.hitboxes.audio_sink_mute_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.audio_idx = 0;
                        self.toggle_sink_mute();
                        return;
                    }
                    if self.hitboxes.audio_sink_bar_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.audio_idx = 0;
                        self.drag_target = DragTarget::AudioSinkFader;
                        self.apply_active_drag(pos);
                        return;
                    }
                    if self.hitboxes.audio_source_mute_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.audio_idx = 1;
                        self.toggle_source_mute();
                        return;
                    }
                    if self.hitboxes.audio_source_bar_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.audio_idx = 1;
                        self.drag_target = DragTarget::AudioSourceFader;
                        self.apply_active_drag(pos);
                        return;
                    }
                    if self.hitboxes.audio_dev_toggle_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.toggle_audio_device_view();
                        return;
                    }
                    if let Some(&(_, bar_rect, s_idx)) = self
                        .hitboxes
                        .audio_stream_rects
                        .iter()
                        .find(|(row_rect, _, _)| row_rect.contains(pos))
                    {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        self.audio_idx = 2 + s_idx;
                        if bar_rect.width >= 4 && bar_rect.contains(pos) {
                            self.drag_target = DragTarget::AudioStreamFader { index: s_idx };
                            self.apply_active_drag(pos);
                        } else {
                            self.toggle_stream_mute(s_idx);
                        }
                        return;
                    }
                    if let Some(&(_, item_idx)) = self
                        .hitboxes
                        .audio_device_rects
                        .iter()
                        .find(|(rect, _)| rect.contains(pos))
                    {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                        if self.audio_idx == item_idx {
                            self.toggle_selected_audio_or_activate();
                        } else {
                            self.audio_idx = item_idx;
                        }
                        return;
                    }
                    if self.hitboxes.wifi_mode_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 1;
                        self.wifi_scope_mode = self.wifi_scope_mode.next();
                        if self.wifi_scope_mode != WifiScopeMode::NetScope {
                            self.scrub_offset = None;
                        }
                        if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                            self.effects.trigger_focus_glint(r, self.theme.primary);
                        }
                        self.set_toast(
                            format!("Wi-Fi Scope -> {}", self.wifi_scope_mode.name()),
                            false,
                        );
                        return;
                    }
                    if self.hitboxes.wifi_sub_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 1;
                        match self.wifi_scope_mode {
                            WifiScopeMode::RfSpectrum => {
                                self.wifi_rf_band = self.wifi_rf_band.next();
                                self.set_toast(
                                    format!("RF Band -> {}", self.wifi_rf_band.short_label()),
                                    false,
                                );
                            }
                            WifiScopeMode::NetScope => {
                                self.wifi_net_log_scale = !self.wifi_net_log_scale;
                                self.set_toast(
                                    format!(
                                        "Net Scale -> {}",
                                        if self.wifi_net_log_scale {
                                            "Symlog"
                                        } else {
                                            "Linear"
                                        }
                                    ),
                                    false,
                                );
                            }
                            WifiScopeMode::SignalRadar => {
                                self.trigger_wifi_rescan();
                            }
                        }
                        return;
                    }
                    if self.hitboxes.wifi_filter_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 1;
                        self.wifi_filter = self.wifi_filter.next();
                        let new_max = filtered_wifi_indices(
                            &self.tools.wifi,
                            self.wifi_filter,
                            self.wifi_sort,
                        )
                        .len();
                        self.wifi_idx = self.wifi_idx.min(new_max);
                        self.set_toast(
                            format!("Wi-Fi Filter -> {}", self.wifi_filter.short_label()),
                            false,
                        );
                        return;
                    }
                    if self.hitboxes.wifi_sort_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 1;
                        self.wifi_sort = self.wifi_sort.next();
                        let new_max = filtered_wifi_indices(
                            &self.tools.wifi,
                            self.wifi_filter,
                            self.wifi_sort,
                        )
                        .len();
                        self.wifi_idx = self.wifi_idx.min(new_max);
                        self.set_toast(
                            format!("Wi-Fi Sort -> {}", self.wifi_sort.short_label()),
                            false,
                        );
                        return;
                    }
                    if self.hitboxes.wifi_scan_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 1;
                        self.trigger_wifi_rescan();
                        return;
                    }
                    if self.hitboxes.wifi_radio_rect.contains(pos) {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 1;
                        if self.wifi_idx == 0 {
                            let vis = filtered_wifi_indices(
                                &self.tools.wifi,
                                self.wifi_filter,
                                self.wifi_sort,
                            );
                            self.activate_selected_wifi(&vis);
                        } else {
                            self.wifi_idx = 0;
                        }
                        return;
                    }
                    if let Some(&(_, item_idx)) = self
                        .hitboxes
                        .wifi_row_rects
                        .iter()
                        .find(|(rect, _)| rect.contains(pos))
                    {
                        self.panel_focus[ActiveTab::MediaNet.index()] = 1;
                        if self.wifi_idx == item_idx {
                            let vis = filtered_wifi_indices(
                                &self.tools.wifi,
                                self.wifi_filter,
                                self.wifi_sort,
                            );
                            self.activate_selected_wifi(&vis);
                        } else {
                            self.wifi_idx = item_idx;
                        }
                        return;
                    }
                }
                if self.active_tab == ActiveTab::Overview
                    && !self.overview_show_chassis
                    && self.hitboxes.fan_graph_rect.contains(pos)
                {
                    self.start_fan_curve_drag(pos);
                    return;
                }
                if self.active_tab == ActiveTab::Overview
                    && self.hitboxes.battery_blade_rect.contains(pos)
                {
                    self.start_battery_guard_drag(pos);
                    return;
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
                if self.active_tab == ActiveTab::Toolbox {
                    if self.hitboxes.storage_mode_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::Toolbox.index()] = 1;
                        self.cycle_storage_mode();
                        return;
                    }
                    if self.hitboxes.storage_sub_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::Toolbox.index()] = 1;
                        if self.storage_mode == StorageScopeMode::CapacityMap {
                            self.cycle_storage_sort();
                        } else {
                            self.toggle_storage_scale();
                        }
                        return;
                    }
                    if self.hitboxes.storage_dev_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::Toolbox.index()] = 1;
                        self.cycle_disk_device();
                        return;
                    }
                    if self.hitboxes.storage_sort_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::Toolbox.index()] = 1;
                        self.cycle_storage_sort();
                        return;
                    }
                    if self.hitboxes.storage_refresh_chip_rect.contains(pos) {
                        self.panel_focus[ActiveTab::Toolbox.index()] = 1;
                        self.trigger_storage_refresh();
                        return;
                    }
                    if let Some(&(_, vis_idx)) = self
                        .hitboxes
                        .storage_row_rects
                        .iter()
                        .find(|(rect, _)| rect.contains(pos))
                    {
                        self.panel_focus[ActiveTab::Toolbox.index()] = 1;
                        self.tb_scroll[1] = vis_idx;
                        return;
                    }
                }
                for (i, rect) in self.hitboxes.panel_rects.iter().enumerate() {
                    if rect.contains(pos) {
                        let tab_idx = self.active_tab.index();
                        let is_double = self.last_click.is_some_and(|(at, tab, p_idx)| {
                            tab == self.active_tab
                                && p_idx == i
                                && at.elapsed() <= Duration::from_millis(400)
                        });
                        if self.panel_focus[tab_idx] != i {
                            self.panel_focus[tab_idx] = i;
                            self.effects.trigger_focus_glint(*rect, self.theme.primary);
                        }
                        if is_double && self.active_tab != ActiveTab::Processes {
                            self.last_click = None;
                            self.zoomed_panel = if self.zoomed_panel == Some(i) {
                                None
                            } else {
                                Some(i)
                            };
                        } else {
                            self.last_click = Some((Instant::now(), self.active_tab, i));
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
                    if self.hardware_show_chassis {
                        self.chassis_node = self.chassis_node.prev();
                    } else {
                        self.sensor_scroll = self.sensor_scroll.saturating_sub(1);
                    }
                }
                ActiveTab::MediaNet if self.current_panel() == 0 => {
                    if self.audio_idx <= 1 + self.tools.audio.streams.len() {
                        self.adjust_selected_audio_delta(5);
                    } else {
                        self.audio_idx = self.audio_idx.saturating_sub(1);
                    }
                }
                ActiveTab::MediaNet if self.current_panel() == 1 => {
                    self.wifi_idx = self.wifi_idx.saturating_sub(1);
                }
                ActiveTab::System if self.current_panel() == 1 => {
                    if let Some(cur) = self.scrub_offset {
                        self.scrub_offset = if cur <= 1 { None } else { Some(cur - 1) };
                    } else {
                        self.mem_net_mode = self.mem_net_mode.prev();
                    }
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
                    if self.hardware_show_chassis {
                        self.chassis_node = self.chassis_node.next();
                    } else {
                        let max_s = self.telemetry.temps.len().saturating_sub(1);
                        self.sensor_scroll = (self.sensor_scroll + 1).min(max_s);
                    }
                }
                ActiveTab::MediaNet if self.current_panel() == 0 => {
                    if self.audio_idx <= 1 + self.tools.audio.streams.len() {
                        self.adjust_selected_audio_delta(-5);
                    } else {
                        let max_idx = self.audio_max_idx();
                        self.audio_idx = (self.audio_idx + 1).min(max_idx);
                    }
                }
                ActiveTab::MediaNet if self.current_panel() == 1 => {
                    let max_idx =
                        filtered_wifi_indices(&self.tools.wifi, self.wifi_filter, self.wifi_sort)
                            .len();
                    self.wifi_idx = (self.wifi_idx + 1).min(max_idx);
                }
                ActiveTab::System if self.current_panel() == 1 => {
                    if let Some(cur) = self.scrub_offset {
                        let max_back = self.history.cpu.len().saturating_sub(1);
                        if max_back > 0 {
                            self.scrub_offset = Some((cur + 1).min(max_back));
                        }
                    } else {
                        self.mem_net_mode = self.mem_net_mode.next();
                    }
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
                if self.demo.is_some() {
                    self.state.charge_limit = 100;
                    self.springs.battery_limit.set_target(100.0);
                    self.telemetry.battery.status = "Charging (One-Shot)".into();
                    self.set_toast("Demo: One-shot 100% charge enabled", false);
                } else {
                    self.daemon.trigger_one_shot_charge();
                }
                self.effects
                    .trigger_action_pulse(self.hitboxes.content_area, self.theme.accent);
            }
            "bat_limit_80" => {
                if self.demo.is_some() {
                    self.state.charge_limit = 80;
                    self.springs.battery_limit.set_target(80.0);
                    self.set_toast("Demo battery limit -> 80%", false);
                } else {
                    self.daemon.set_charge_limit(80);
                }
            }
            "bat_limit_60" => {
                if self.demo.is_some() {
                    self.state.charge_limit = 60;
                    self.springs.battery_limit.set_target(60.0);
                    self.set_toast("Demo battery limit -> 60%", false);
                } else {
                    self.daemon.set_charge_limit(60);
                }
            }
            "bat_limit_100" => {
                if self.demo.is_some() {
                    self.state.charge_limit = 100;
                    self.springs.battery_limit.set_target(100.0);
                    self.set_toast("Demo battery limit -> 100%", false);
                } else {
                    self.daemon.set_charge_limit(100);
                }
            }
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
            "audio_mute" => {
                if self.demo.is_some() {
                    self.tools.audio.sink_muted = !self.tools.audio.sink_muted;
                } else {
                    self.cli_tools.send(ToolIntent::AudioSinkToggleMute);
                }
            }
            "mic_mute" => {
                if self.demo.is_some() {
                    self.tools.audio.source_muted = !self.tools.audio.source_muted;
                } else {
                    self.cli_tools.send(ToolIntent::AudioSourceToggleMute);
                }
            }
            "wifi_rescan" => {
                self.trigger_wifi_rescan();
            }
            "wifi_toggle" => {
                if self.demo.is_some() {
                    self.tools.wifi.radio_enabled = !self.tools.wifi.radio_enabled;
                } else {
                    let target = !self.tools.wifi.radio_enabled;
                    self.cli_tools.send(ToolIntent::WifiToggleRadio(target));
                }
            }
            "wifi_mode_cycle" => {
                self.switch_tab(ActiveTab::MediaNet);
                self.panel_focus[ActiveTab::MediaNet.index()] = 1;
                self.wifi_scope_mode = self.wifi_scope_mode.next();
                if self.wifi_scope_mode != WifiScopeMode::NetScope {
                    self.scrub_offset = None;
                }
                if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                    self.effects.trigger_focus_glint(r, self.theme.primary);
                }
                self.set_toast(
                    format!("Wi-Fi Scope -> {}", self.wifi_scope_mode.name()),
                    false,
                );
            }
            "wifi_disconnect" => {
                self.disconnect_active_wifi();
            }
            "bt_toggle" => {
                if self.demo.is_some() {
                    self.tools.bluetooth.powered = !self.tools.bluetooth.powered;
                } else {
                    let target = !self.tools.bluetooth.powered;
                    self.cli_tools.send(ToolIntent::BtTogglePower(target));
                }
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
                self.cycle_theme(true);
            }
            "theme_ronin" => self.set_theme_preset(ThemePreset::Ronin),
            "theme_golden_hachi" => self.set_theme_preset(ThemePreset::GoldenHachi),
            "theme_sakura_dusk" => self.set_theme_preset(ThemePreset::SakuraDusk),
            "theme_emerald_matrix" => self.set_theme_preset(ThemePreset::EmeraldMatrix),
            "theme_tokyo_night" => self.set_theme_preset(ThemePreset::TokyoNight),
            "theme_catppuccin" => self.set_theme_preset(ThemePreset::CatppuccinMocha),
            "theme_kanagawa" => self.set_theme_preset(ThemePreset::Kanagawa),
            "theme_native" => self.set_theme_preset(ThemePreset::NativeAnsi),
            "transparent_toggle" => {
                self.transparent = !self.transparent;
                self.rebuild_theme_palette();
                self.save_preferences();
                self.set_toast(
                    if self.transparent {
                        "Transparent canvas enabled"
                    } else {
                        "Opaque theme canvas enabled"
                    },
                    false,
                );
            }
            "themes_reload" => {
                let prev_key = self
                    .active_custom_theme
                    .and_then(|idx| self.custom_themes.get(idx))
                    .map(|t| t.key.clone());
                self.custom_themes = load_custom_themes();
                self.active_custom_theme = prev_key.and_then(|k| self.find_custom_theme_idx(&k));
                self.rebuild_theme_palette();
                self.set_toast(
                    format!("Loaded {} custom TOML theme(s)", self.custom_themes.len()),
                    false,
                );
            }
            "perf_hud_toggle" => {
                self.show_perf_hud = !self.show_perf_hud;
                self.set_toast(
                    if self.show_perf_hud {
                        "Render Perf HUD enabled"
                    } else {
                        "Render Perf HUD hidden"
                    },
                    false,
                );
            }
            "demo_stress" => {
                if let Some(ref mut d) = self.demo {
                    d.trigger_stress();
                    if let Some(ref mut amb) = self.ambient {
                        amb.trigger_gust(2.5);
                    }
                    self.effects
                        .trigger_profile_surge(self.hitboxes.content_area, self.theme.danger);
                    self.set_toast("Demo: 12s thermal & CPU stress spike triggered!", false);
                } else {
                    self.set_toast("Stress simulation requires --demo mode", true);
                }
            }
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
            "zoom_toggle" => {
                if self.active_tab == ActiveTab::Processes {
                    self.set_toast("Processes tab uses full-screen inspector", false);
                } else {
                    self.zoomed_panel = if self.zoomed_panel.is_some() {
                        None
                    } else {
                        Some(self.current_panel())
                    };
                }
            }
            "zen_toggle" => {
                self.zen_mode = !self.zen_mode;
                self.set_toast(
                    if self.zen_mode {
                        "Zen Mini-HUD enabled (press Z to restore)"
                    } else {
                        "Full header HUD restored"
                    },
                    false,
                );
            }
            "open_chassis" => {
                self.switch_tab(ActiveTab::Hardware);
                self.panel_focus[ActiveTab::Hardware.index()] = 3;
                self.hardware_show_chassis = true;
                self.set_toast("Viewing Cybernetic Chassis Blueprint", false);
            }
            "toggle_chassis_view" => {
                if self.active_tab == ActiveTab::Overview {
                    self.overview_show_chassis = !self.overview_show_chassis;
                } else {
                    self.switch_tab(ActiveTab::Hardware);
                    self.panel_focus[ActiveTab::Hardware.index()] = 3;
                    self.hardware_show_chassis = !self.hardware_show_chassis;
                }
            }
            "aura_link_cycle" => {
                self.state.aura.link_mode = self.state.aura.link_mode.next();
                match self.state.aura.link_mode {
                    AuraLinkMode::ThemeSync => self.sync_aura_with_theme(),
                    AuraLinkMode::ThermalAura => {
                        let rgb = thermal_rgb_for_temp(self.telemetry.cpu_temp_c.unwrap_or(50.0));
                        self.last_thermal_rgb = rgb;
                        self.state.aura.color1 = rgb;
                        self.apply_aura_hardware();
                    }
                    AuraLinkMode::Manual => self.apply_aura_hardware(),
                }
                self.set_toast(
                    format!("Aura Link -> {}", self.state.aura.link_mode.label()),
                    false,
                );
            }
            "diag_cool_down" => {
                self.apply_power_profile(PowerProfile::Balanced);
                self.state.fan_curve.enabled = true;
                self.daemon.set_fan_curve_enabled(true);
                self.diag_dismissed = true;
                self.set_toast("Ronin Fix: Balanced profile + fan curve active", false);
            }
            "diag_open_dgpu" => {
                self.switch_tab(ActiveTab::Hardware);
                self.panel_focus[ActiveTab::Hardware.index()] = 1;
                if !self.tools.gpu.dgpu.wake_culprits.is_empty() {
                    self.gpu_idx = self.tools.gpu.supported_modes.len();
                }
            }
            "diag_guard_80" => {
                self.state.charge_limit = 80;
                self.springs.battery_limit.set_target(80.0);
                if self.demo.is_none() {
                    self.daemon.set_charge_limit(80);
                }
                self.set_toast("Ronin Fix: Battery charge ceiling set to 80%", false);
            }
            "diag_open_health" => {
                self.switch_tab(ActiveTab::Toolbox);
                self.panel_focus[ActiveTab::Toolbox.index()] = 2;
            }
            "diag_open_storage" => {
                self.switch_tab(ActiveTab::Toolbox);
                self.panel_focus[ActiveTab::Toolbox.index()] = 1;
            }
            "diag_reset" => {
                self.diag_dismissed = false;
                self.set_toast("Ronin Diagnostics re-evaluated", false);
            }
            "export_md" => {
                self.export_snapshot(false);
            }
            "export_json" => {
                self.export_snapshot(true);
            }
            "copy_status" => {
                let cpu_t = self
                    .telemetry
                    .cpu_temp_c
                    .map(|t| format!("{:.0}°C", t))
                    .unwrap_or_else(|| "--".into());
                let summary = format!(
                    "Hachi {} | {} | CPU {:.0}% {} | {} RPM | BAT {}%",
                    env!("CARGO_PKG_VERSION"),
                    self.state.power_profile,
                    self.telemetry.cpu_usage_pct,
                    cpu_t,
                    self.telemetry.primary_fan_rpm,
                    self.telemetry.battery.capacity_pct
                );
                self.copy_to_clipboard(&summary, "summary");
            }
            "which_key_open" => {
                self.which_key_open = true;
            }
            "mem_net_mode_cycle" => {
                self.switch_tab(ActiveTab::System);
                self.panel_focus[ActiveTab::System.index()] = 1;
                self.mem_net_mode = self.mem_net_mode.next();
                if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                    self.effects.trigger_focus_glint(r, self.theme.primary);
                }
                self.set_toast(format!("Scope Mode -> {}", self.mem_net_mode.name()), false);
            }
            "mem_net_scale_toggle" => {
                self.switch_tab(ActiveTab::System);
                self.panel_focus[ActiveTab::System.index()] = 1;
                self.mem_net_log_scale = !self.mem_net_log_scale;
                if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                    self.effects.trigger_focus_glint(r, self.theme.accent);
                }
                self.set_toast(
                    format!(
                        "Net Scale -> {}",
                        if self.mem_net_log_scale {
                            "Symlog"
                        } else {
                            "Linear"
                        }
                    ),
                    false,
                );
            }
            "net_iface_cycle" => {
                self.switch_tab(ActiveTab::System);
                self.panel_focus[ActiveTab::System.index()] = 1;
                self.cycle_net_iface();
            }
            "audio_viz_mode_cycle" => {
                self.switch_tab(ActiveTab::MediaNet);
                self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                self.cycle_audio_viz_mode();
            }
            "audio_viz_style_toggle" => {
                self.switch_tab(ActiveTab::MediaNet);
                self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                self.toggle_audio_viz_alt();
            }
            "audio_devices_toggle" => {
                self.switch_tab(ActiveTab::MediaNet);
                self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                self.toggle_audio_device_view();
            }
            "audio_unity_gain" => {
                self.switch_tab(ActiveTab::MediaNet);
                self.panel_focus[ActiveTab::MediaNet.index()] = 0;
                self.set_selected_audio_exact(100);
            }
            "storage_mode_cycle" => {
                self.switch_tab(ActiveTab::Toolbox);
                self.panel_focus[ActiveTab::Toolbox.index()] = 1;
                self.cycle_storage_mode();
            }
            "storage_scale_toggle" => {
                self.switch_tab(ActiveTab::Toolbox);
                self.panel_focus[ActiveTab::Toolbox.index()] = 1;
                self.toggle_storage_scale();
            }
            "storage_dev_cycle" => {
                self.switch_tab(ActiveTab::Toolbox);
                self.panel_focus[ActiveTab::Toolbox.index()] = 1;
                self.cycle_disk_device();
            }
            "storage_refresh" => {
                self.switch_tab(ActiveTab::Toolbox);
                self.panel_focus[ActiveTab::Toolbox.index()] = 1;
                self.trigger_storage_refresh();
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

        self.hitboxes.fan_graph_rect = Rect::ZERO;
        self.hitboxes.battery_blade_rect = Rect::ZERO;
        self.hitboxes.overview_mode_chip_rect = Rect::ZERO;
        self.hitboxes.hw_sensor_mode_chip_rect = Rect::ZERO;
        self.hitboxes.sys_mem_mode_chip_rect = Rect::ZERO;
        self.hitboxes.sys_mem_scale_chip_rect = Rect::ZERO;
        self.hitboxes.sys_net_iface_chip_rect = Rect::ZERO;
        self.hitboxes.audio_mode_chip_rect = Rect::ZERO;
        self.hitboxes.audio_sub_chip_rect = Rect::ZERO;
        self.hitboxes.audio_mpris_prev_rect = Rect::ZERO;
        self.hitboxes.audio_mpris_play_rect = Rect::ZERO;
        self.hitboxes.audio_mpris_next_rect = Rect::ZERO;
        self.hitboxes.audio_mpris_player_rect = Rect::ZERO;
        self.hitboxes.audio_mpris_bar_rect = Rect::ZERO;
        self.hitboxes.audio_sink_mute_rect = Rect::ZERO;
        self.hitboxes.audio_sink_bar_rect = Rect::ZERO;
        self.hitboxes.audio_source_mute_rect = Rect::ZERO;
        self.hitboxes.audio_source_bar_rect = Rect::ZERO;
        self.hitboxes.audio_dev_toggle_rect = Rect::ZERO;
        self.hitboxes.audio_stream_rects.clear();
        self.hitboxes.audio_device_rects.clear();
        self.hitboxes.wifi_mode_chip_rect = Rect::ZERO;
        self.hitboxes.wifi_sub_chip_rect = Rect::ZERO;
        self.hitboxes.wifi_filter_chip_rect = Rect::ZERO;
        self.hitboxes.wifi_sort_chip_rect = Rect::ZERO;
        self.hitboxes.wifi_scan_chip_rect = Rect::ZERO;
        self.hitboxes.wifi_radio_rect = Rect::ZERO;
        self.hitboxes.wifi_row_rects.clear();
        self.hitboxes.storage_mode_chip_rect = Rect::ZERO;
        self.hitboxes.storage_sub_chip_rect = Rect::ZERO;
        self.hitboxes.storage_dev_chip_rect = Rect::ZERO;
        self.hitboxes.storage_sort_chip_rect = Rect::ZERO;
        self.hitboxes.storage_refresh_chip_rect = Rect::ZERO;
        self.hitboxes.storage_row_rects.clear();
        self.hitboxes.diag_fix_rect = Rect::ZERO;
        self.hitboxes.diag_dismiss_rect = Rect::ZERO;

        let buf = frame.buffer_mut();
        buf.set_style(area, Style::default().bg(self.theme.bg).fg(self.theme.text));
        let icons = IconSet::for_mode(self.glyph_mode);

        // 1. Background Ambient FX Layer
        if !self.reduced_motion && !self.no_color {
            if let Some(ref amb) = self.ambient {
                amb.render_with_palette(buf, area, &self.theme);
            }
        }

        // 2. Top-level Layout: Header + Main Tab Body + Status Bar
        let header_h = if self.zen_mode {
            1
        } else if area.height < 14 {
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
            if !self.reduced_motion && !self.no_color {
                self.effects
                    .trigger_boot_cascade(chunks[0], chunks[1], self.theme.bg);
            }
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
            zen_mode: self.zen_mode,
        }
        .render_with_hitboxes(chunks[0], buf, &mut self.hitboxes);

        // 4. Optional Ronin Diagnostics Banner + Active Tab View
        let alerts = self.active_diagnostics();
        let show_diag_banner =
            !alerts.is_empty() && !self.zen_mode && !self.diag_dismissed && chunks[1].height >= 12;
        let tab_area = if show_diag_banner {
            let banner_rect = Rect::new(chunks[1].x, chunks[1].y, chunks[1].width, 1);
            render_diagnostics_banner(
                banner_rect,
                buf,
                &alerts,
                &self.theme,
                &mut self.hitboxes.diag_fix_rect,
                &mut self.hitboxes.diag_dismiss_rect,
            );
            Rect::new(
                chunks[1].x,
                chunks[1].y + 1,
                chunks[1].width,
                chunks[1].height.saturating_sub(1),
            )
        } else {
            chunks[1]
        };

        let content_inner = if tab_area.width >= 20 && tab_area.height >= 8 {
            let v_pad = if self.density == UiDensity::Spacious
                && !self.zen_mode
                && self.zoomed_panel.is_none()
                && tab_area.height >= 28
            {
                1
            } else {
                0
            };
            tab_area.inner(Margin::new(1, v_pad))
        } else {
            tab_area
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
                    show_chassis: self.hardware_show_chassis,
                    chassis_node: self.chassis_node,
                    zoomed_panel: self.zoomed_panel,
                    display_bright_anim: self.springs.display_brightness.value(),
                    kbd_bright_anim: self.springs.kbd_brightness.value(),
                    cpu_freq_anim: self.springs.cpu_freq.value(),
                    phase_secs: self.phase_secs,
                    rotor_angle: self.rotor_angle,
                    reduced_motion: self.reduced_motion,
                    palette: &self.theme,
                    icons: &icons,
                },
                &mut self.hitboxes.hw_sensor_mode_chip_rect,
            ),
            ActiveTab::MediaNet => {
                let mut mn_hits = MediaNetHitboxes::default();
                let prompt_view = self
                    .wifi_pass_prompt
                    .as_ref()
                    .map(|(ssid, pass)| (ssid.as_str(), pass.chars().count()));
                let rects = render_media_net_view(
                    content_inner,
                    buf,
                    &MediaNetViewProps {
                        tools: &self.tools,
                        telemetry: &self.telemetry,
                        history: &self.history,
                        spectrum: &self.spectrum,
                        mpris: &self.mpris,
                        focused_panel: self.current_panel(),
                        audio_idx: self.audio_idx,
                        wifi_idx: self.wifi_idx,
                        bt_idx: self.bt_idx,
                        zoomed_panel: self.zoomed_panel,
                        sink_vol_anim: self.springs.audio_sink_vol.value(),
                        source_vol_anim: self.springs.audio_source_vol.value(),
                        audio_viz_mode: self.audio_viz_mode,
                        audio_viz_alt: self.audio_viz_alt,
                        audio_show_sources: self.audio_show_sources,
                        audio_dragging_sink: self.drag_target == DragTarget::AudioSinkFader,
                        audio_dragging_source: self.drag_target == DragTarget::AudioSourceFader,
                        audio_dragging_stream: match self.drag_target {
                            DragTarget::AudioStreamFader { index } => Some(index),
                            _ => None,
                        },
                        mpris_dragging_seek: self.drag_target == DragTarget::MprisSeekBar,
                        net_rx_anim: self.springs.net_rx_kbs.value(),
                        net_tx_anim: self.springs.net_tx_kbs.value(),
                        telemetry_pulse_age: self.telemetry_pulse_age,
                        wifi_scan_age: self.wifi_scan_age,
                        scrub_offset: self.scrub_offset,
                        wifi_scope_mode: self.wifi_scope_mode,
                        wifi_rf_band: self.wifi_rf_band,
                        wifi_net_log_scale: self.wifi_net_log_scale,
                        wifi_filter: self.wifi_filter,
                        wifi_sort: self.wifi_sort,
                        wifi_pass_prompt: prompt_view,
                        net_session_rx_bytes: self.net_session_rx_bytes,
                        net_session_tx_bytes: self.net_session_tx_bytes,
                        phase_secs: self.phase_secs,
                        reduced_motion: self.reduced_motion,
                        glyph_mode: self.glyph_mode,
                        palette: &self.theme,
                        icons: &icons,
                    },
                    &mut mn_hits,
                );
                self.hitboxes.audio_mode_chip_rect = mn_hits.audio_mode_chip_rect;
                self.hitboxes.audio_sub_chip_rect = mn_hits.audio_sub_chip_rect;
                self.hitboxes.audio_mpris_prev_rect = mn_hits.audio_mpris_prev_rect;
                self.hitboxes.audio_mpris_play_rect = mn_hits.audio_mpris_play_rect;
                self.hitboxes.audio_mpris_next_rect = mn_hits.audio_mpris_next_rect;
                self.hitboxes.audio_mpris_player_rect = mn_hits.audio_mpris_player_rect;
                self.hitboxes.audio_mpris_bar_rect = mn_hits.audio_mpris_bar_rect;
                self.hitboxes.audio_sink_mute_rect = mn_hits.audio_sink_mute_rect;
                self.hitboxes.audio_sink_bar_rect = mn_hits.audio_sink_bar_rect;
                self.hitboxes.audio_source_mute_rect = mn_hits.audio_source_mute_rect;
                self.hitboxes.audio_source_bar_rect = mn_hits.audio_source_bar_rect;
                self.hitboxes.audio_dev_toggle_rect = mn_hits.audio_dev_toggle_rect;
                self.hitboxes.audio_stream_rects = mn_hits.audio_stream_rects;
                self.hitboxes.audio_device_rects = mn_hits.audio_device_rects;
                self.hitboxes.wifi_mode_chip_rect = mn_hits.wifi_mode_chip_rect;
                self.hitboxes.wifi_sub_chip_rect = mn_hits.wifi_sub_chip_rect;
                self.hitboxes.wifi_filter_chip_rect = mn_hits.wifi_filter_chip_rect;
                self.hitboxes.wifi_sort_chip_rect = mn_hits.wifi_sort_chip_rect;
                self.hitboxes.wifi_scan_chip_rect = mn_hits.wifi_scan_chip_rect;
                self.hitboxes.wifi_radio_rect = mn_hits.wifi_radio_rect;
                self.hitboxes.wifi_row_rects = mn_hits.wifi_row_rects;
                rects
            }
            ActiveTab::System => {
                let mut sys_hits = SystemPanelHitboxes::default();
                let rects = render_system_view(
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
                        swap_anim: self.springs.swap_pct.value(),
                        mem_cache_anim: self.springs.mem_cache_pct.value(),
                        mem_peak_pct: self.springs.mem_peak_pct,
                        temp_anim: self.springs.cpu_temp.value(),
                        power_anim: self.springs.power_watts.value(),
                        net_rx_anim: self.springs.net_rx_kbs.value(),
                        net_tx_anim: self.springs.net_tx_kbs.value(),
                        telemetry_pulse_age: self.telemetry_pulse_age,
                        per_core_anim: &self.springs.per_core_pct,
                        per_core_peaks: &self.springs.per_core_peaks,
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
                        theme_name: self.active_theme_name(),
                        zoomed_panel: self.zoomed_panel,
                        scrub_offset: self.scrub_offset,
                        mem_net_mode: self.mem_net_mode,
                        mem_net_log_scale: self.mem_net_log_scale,
                        net_iface_pinned: self.selected_net_iface.is_some(),
                        net_session_rx_bytes: self.net_session_rx_bytes,
                        net_session_tx_bytes: self.net_session_tx_bytes,
                        net_session_peak_rx: self.net_session_peak_rx,
                        net_session_peak_tx: self.net_session_peak_tx,
                    },
                    &mut sys_hits,
                );
                self.hitboxes.sys_mem_mode_chip_rect = sys_hits.mem_mode_chip_rect;
                self.hitboxes.sys_mem_scale_chip_rect = sys_hits.mem_scale_chip_rect;
                self.hitboxes.sys_net_iface_chip_rect = sys_hits.net_iface_chip_rect;
                rects
            }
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
            ActiveTab::Toolbox => {
                let mut tb_hits = ToolboxHitboxes::default();
                let rects = render_toolbox_view(
                    content_inner,
                    buf,
                    &ToolboxViewProps {
                        state: &self.toolbox,
                        telemetry: &self.telemetry,
                        history: &self.history,
                        focused_panel: self.current_panel(),
                        scroll: self.tb_scroll,
                        zoomed_panel: self.zoomed_panel,
                        updates_checking: self.tb_updates_checking,
                        ping_running: self.tb_ping_running,
                        disk_read_anim: self.springs.disk_read_kbs.value(),
                        disk_write_anim: self.springs.disk_write_kbs.value(),
                        telemetry_pulse_age: self.telemetry_pulse_age,
                        scrub_offset: self.scrub_offset,
                        storage_mode: self.storage_mode,
                        storage_log_scale: self.storage_log_scale,
                        storage_sort: self.storage_sort,
                        storage_session_read_bytes: self.storage_session_read_bytes,
                        storage_session_write_bytes: self.storage_session_write_bytes,
                        storage_peak_read_kbs: self.storage_peak_read_kbs,
                        storage_peak_write_kbs: self.storage_peak_write_kbs,
                        phase_secs: self.phase_secs,
                        reduced_motion: self.reduced_motion,
                        glyph_mode: self.glyph_mode,
                        palette: &self.theme,
                        icons: &icons,
                    },
                    &mut tb_hits,
                );
                self.hitboxes.storage_mode_chip_rect = tb_hits.storage_mode_chip_rect;
                self.hitboxes.storage_sub_chip_rect = tb_hits.storage_sub_chip_rect;
                self.hitboxes.storage_dev_chip_rect = tb_hits.storage_dev_chip_rect;
                self.hitboxes.storage_sort_chip_rect = tb_hits.storage_sort_chip_rect;
                self.hitboxes.storage_refresh_chip_rect = tb_hits.storage_refresh_chip_rect;
                self.hitboxes.storage_row_rects = tb_hits.storage_row_rects;
                rects
            }
        };

        // 5. Render Status Bar
        let perf_str = self.perf_hud_text();
        StatusBar::new(self.state.connected, ambient_mode, &self.theme)
            .backend(self.state.backend)
            .theme_name(self.active_theme_name())
            .perf_label(perf_str.as_deref())
            .zoomed(self.zoomed_panel.is_some())
            .zen_mode(self.zen_mode)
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
                theme_name: self.active_theme_name(),
            }
            .render_modal(area, buf);
            self.font_modal.visible_rows = vis;
        } else if self.which_key_open {
            let wk_w = area.width.saturating_sub(4).clamp(36, 78);
            let wk_h = 8u16.min(area.height.saturating_sub(2));
            if wk_h >= 6 && area.width >= 38 {
                let wk_area = Rect::new(
                    area.x + area.width.saturating_sub(wk_w) / 2,
                    area.bottom().saturating_sub(wk_h + 1),
                    wk_w,
                    wk_h,
                );
                WhichKeyPopup {
                    palette: &self.theme,
                    icons: &icons,
                    has_alert: !alerts.is_empty(),
                }
                .render(wk_area, buf);
            }
        }

        // 8. Process active TachyonFX shader effects
        self.effects
            .process(delta, buf, area, self.reduced_motion || self.no_color);
    }

    pub fn render(&mut self, frame: &mut ratatui::Frame) {
        self.render_with_delta(frame, Duration::from_millis(16));
    }

    pub fn take_pending_osc(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_terminal_osc)
    }

    pub fn copy_to_clipboard(&mut self, text: &str, label: &str) {
        self.pending_terminal_osc.push(format_osc52_copy(text));
        self.set_toast(format!("Copied {} to clipboard (OSC 52)", label), false);
    }

    pub fn active_diagnostics(&self) -> Vec<DiagnosticAlert> {
        evaluate_diagnostics(&self.state, &self.telemetry, &self.tools, &self.toolbox)
    }

    fn trigger_top_diagnostic_fix(&mut self) {
        self.diag_dismissed = false;
        let alerts = self.active_diagnostics();
        if let Some(alert) = alerts.first() {
            self.execute_command(alert.fix_command);
        } else {
            self.set_toast("Ronin Diagnostics: all systems nominal", false);
        }
    }

    fn handle_which_key(&mut self, key: KeyEvent) {
        self.which_key_open = false;
        match key.code {
            KeyCode::Esc | KeyCode::Char(' ') => {}
            KeyCode::Char('q') => self.execute_command("profile_quiet"),
            KeyCode::Char('b') => self.execute_command("profile_balanced"),
            KeyCode::Char('p') => self.execute_command("profile_performance"),
            KeyCode::Char('!') => self.trigger_top_diagnostic_fix(),
            KeyCode::Char('a') => self.execute_command("aura_link_cycle"),
            KeyCode::Char('c') => self.execute_command("open_chassis"),
            KeyCode::Char('z') => self.execute_command("zoom_toggle"),
            KeyCode::Char('Z') => self.execute_command("zen_toggle"),
            KeyCode::Char('e') => self.execute_command("export_md"),
            KeyCode::Char('j') => self.execute_command("export_json"),
            KeyCode::Char('y') => self.execute_command("copy_status"),
            KeyCode::Char('f') => self.open_font_studio(),
            KeyCode::Char('t') => self.execute_command("theme_cycle"),
            KeyCode::Char(':') => self.toggle_command_palette(),
            KeyCode::Char('r') => self.execute_command("refresh_all"),
            _ => {}
        }
    }

    fn theme_accent_rgb(&self) -> (u8, u8, u8) {
        if let ratatui::style::Color::Rgb(r, g, b) = self.theme.primary {
            (r, g, b)
        } else {
            (212, 168, 83)
        }
    }

    fn apply_aura_hardware(&self) {
        if self.demo.is_none() && self.state.aura.supported {
            self.daemon.set_aura_effect(
                self.state.aura.mode,
                self.state.aura.color1,
                self.state.aura.color2,
                self.state.aura.speed,
            );
        }
    }

    fn sync_aura_with_theme(&mut self) {
        if self.state.aura.link_mode != AuraLinkMode::ThemeSync {
            return;
        }
        self.state.aura.color1 = self.theme_accent_rgb();
        if let ratatui::style::Color::Rgb(r, g, b) = self.theme.secondary {
            self.state.aura.color2 = (r, g, b);
        }
        self.apply_aura_hardware();
    }

    fn adjust_armoury_spl(&mut self, delta: i32) {
        let (lo, hi) = if self.state.armoury.ppt_pl1_range.1 > 0 {
            self.state.armoury.ppt_pl1_range
        } else {
            (15, 80)
        };
        let cur = self.state.armoury.ppt_pl1_spl.unwrap_or(45) as i32;
        let next = (cur + delta).clamp(lo as i32, hi as i32) as u32;
        self.state.armoury.ppt_pl1_spl = Some(next);
        if self.demo.is_none() {
            self.daemon
                .set_armoury_attr("ppt_pl1_spl", next.to_string());
        }
        self.set_toast(format!("Armoury SPL -> {}W", next), false);
    }

    fn cycle_armoury_sppt(&mut self) {
        let (lo, hi) = if self.state.armoury.ppt_pl2_range.1 > 0 {
            self.state.armoury.ppt_pl2_range
        } else {
            (25, 115)
        };
        let cur = self.state.armoury.ppt_pl2_sppt.unwrap_or(65);
        let next = if cur + 10 > hi { lo } else { cur + 10 };
        self.state.armoury.ppt_pl2_sppt = Some(next);
        if self.demo.is_none() {
            self.daemon
                .set_armoury_attr("ppt_pl2_sppt", next.to_string());
        }
        self.set_toast(format!("Armoury SPPT -> {}W", next), false);
    }

    fn toggle_panel_overdrive(&mut self) {
        let next = !self.state.armoury.panel_overdrive.unwrap_or(false);
        self.state.armoury.panel_overdrive = Some(next);
        if self.demo.is_none() {
            self.daemon
                .set_armoury_attr("panel_overdrive", if next { "1" } else { "0" });
        }
        self.set_toast(
            format!("Panel Overdrive -> {}", if next { "ON" } else { "OFF" }),
            false,
        );
    }

    fn toggle_mini_led(&mut self) {
        let next = !self.state.armoury.mini_led_mode.unwrap_or(false);
        self.state.armoury.mini_led_mode = Some(next);
        if self.demo.is_none() {
            self.daemon
                .set_armoury_attr("mini_led_mode", if next { "1" } else { "0" });
        }
        self.set_toast(
            format!("MiniLED Zone -> {}", if next { "ON" } else { "OFF" }),
            false,
        );
    }

    fn adjust_slash_brightness(&mut self, delta: i16) {
        let cur = self.state.armoury.slash_brightness as i16;
        let next = (cur + delta).clamp(0, 255) as u8;
        self.state.armoury.slash_brightness = next;
        if self.demo.is_none() {
            self.daemon.set_slash(
                self.state.armoury.slash_enabled,
                self.state.armoury.slash_mode.clone(),
                next,
            );
        }
        self.set_toast(format!("Slash LED Brightness -> {}", next), false);
    }

    fn toggle_slash_enabled(&mut self) {
        let next = !self.state.armoury.slash_enabled;
        self.state.armoury.slash_enabled = next;
        if self.demo.is_none() {
            self.daemon.set_slash(
                next,
                self.state.armoury.slash_mode.clone(),
                self.state.armoury.slash_brightness,
            );
        }
        self.set_toast(
            format!("Slash LED -> {}", if next { "ON" } else { "OFF" }),
            false,
        );
    }

    fn kill_or_inspect_pid(&mut self, pid: u32, name: &str, sig: u8) {
        let sig_label = if sig == 9 { "SIGKILL" } else { "SIGTERM" };
        if self.demo.is_some() {
            self.set_toast(
                format!("Demo {} sent to {} (PID {})", sig_label, name, pid),
                false,
            );
        } else {
            self.processes.send_signal(pid, sig);
            self.set_toast(
                format!("Sent {} to {} (PID {})", sig_label, name, pid),
                false,
            );
        }
    }

    fn jump_to_process_inspector(&mut self, pid: u32, name: &str) {
        self.switch_tab(ActiveTab::Processes);
        if self
            .proc_tab
            .snapshot
            .processes
            .iter()
            .any(|p| p.pid == pid)
        {
            self.set_inspected_process(Some(pid));
            self.set_toast(format!("Inspecting {} (PID {})", name, pid), false);
        } else {
            self.proc_tab.options.filter = name.to_string();
            self.proc_tab.sync_selection();
            self.set_toast(format!("Filtered processes by '{}'", name), false);
        }
    }

    fn export_snapshot(&mut self, json: bool) {
        let alerts = self.active_diagnostics();
        let (ext, content) = if json {
            (
                "json",
                build_diagnostic_json(
                    &self.state,
                    &self.telemetry,
                    &self.tools,
                    &self.toolbox,
                    &alerts,
                ),
            )
        } else {
            (
                "md",
                build_diagnostic_markdown(
                    &self.state,
                    &self.telemetry,
                    &self.tools,
                    &self.toolbox,
                    &alerts,
                ),
            )
        };
        match write_diagnostic_snapshot(ext, &content) {
            Ok(path) => {
                self.set_toast(format!("Exported -> {}", path.display()), false);
            }
            Err(e) => {
                self.set_toast(format!("Export failed: {}", e), true);
            }
        }
    }

    fn trigger_mpris(&mut self, cmd: MprisCommand) {
        if self.demo.is_some() {
            match cmd {
                MprisCommand::PlayPause => {
                    self.mpris.status = if self.mpris.status == "Playing" {
                        "Paused".into()
                    } else {
                        "Playing".into()
                    };
                }
                MprisCommand::Next => {
                    let tracks = DemoSim::demo_tracks();
                    self.demo_track_idx = (self.demo_track_idx + 1) % tracks.len();
                    let (title, artist, len) = tracks[self.demo_track_idx];
                    self.mpris.title = title.into();
                    self.mpris.artist = artist.into();
                    self.mpris.length_secs = len;
                    self.mpris.position_secs = 0;
                    self.mpris.status = "Playing".into();
                }
                MprisCommand::Previous => {
                    let tracks = DemoSim::demo_tracks();
                    self.demo_track_idx = (self.demo_track_idx + tracks.len() - 1) % tracks.len();
                    let (title, artist, len) = tracks[self.demo_track_idx];
                    self.mpris.title = title.into();
                    self.mpris.artist = artist.into();
                    self.mpris.length_secs = len;
                    self.mpris.position_secs = 0;
                    self.mpris.status = "Playing".into();
                }
                MprisCommand::SeekBySecs(delta) => {
                    let cur = self.mpris.position_secs as i64;
                    let max_s = self.mpris.length_secs as i64;
                    self.mpris.position_secs = (cur + delta).clamp(0, max_s) as u64;
                }
                MprisCommand::CyclePlayer => {
                    let players = DemoSim::demo_players();
                    self.demo_player_idx = (self.demo_player_idx + 1) % players.len();
                    let name = players[self.demo_player_idx];
                    self.mpris.player_name = name.into();
                    self.mpris.bus_name = format!("org.mpris.MediaPlayer2.{}", name);
                    self.set_toast(format!("MPRIS Player -> {}", name), false);
                }
            }
            return;
        }
        self.audio_fft.send_mpris(cmd);
    }

    fn audio_max_idx(&self) -> usize {
        let streams_len = self.tools.audio.streams.len();
        let devs_len = if self.audio_show_sources {
            self.tools.audio.sources.len()
        } else {
            self.tools.audio.sinks.len()
        };
        1 + streams_len + devs_len
    }

    fn clamp_audio_idx(&mut self) {
        self.audio_idx = self.audio_idx.min(self.audio_max_idx());
    }

    fn cycle_audio_viz_mode(&mut self) {
        self.audio_viz_mode = self.audio_viz_mode.next();
        if let Some(&r) = self.hitboxes.panel_rects.first() {
            self.effects.trigger_focus_glint(r, self.theme.primary);
        }
        self.set_toast(
            format!("Audio Scope -> {}", self.audio_viz_mode.name()),
            false,
        );
    }

    fn toggle_audio_viz_alt(&mut self) {
        self.audio_viz_alt = !self.audio_viz_alt;
        self.set_toast(
            format!(
                "Audio Style -> {}",
                self.audio_viz_mode.sub_label(self.audio_viz_alt)
            ),
            false,
        );
    }

    fn toggle_audio_device_view(&mut self) {
        self.audio_show_sources = !self.audio_show_sources;
        self.clamp_audio_idx();
        self.set_toast(
            if self.audio_show_sources {
                "Audio Devices -> Input Mics"
            } else {
                "Audio Devices -> Output Sinks"
            },
            false,
        );
    }

    fn adjust_selected_audio_delta(&mut self, delta: i8) {
        if self.demo.is_some() {
            if self.audio_idx == 0 {
                let next = (self.tools.audio.sink_volume as i16 + delta as i16).clamp(0, 150) as u8;
                self.tools.audio.sink_volume = next;
                self.sync_springs();
            } else if self.audio_idx == 1 {
                let next =
                    (self.tools.audio.source_volume as i16 + delta as i16).clamp(0, 100) as u8;
                self.tools.audio.source_volume = next;
                self.sync_springs();
            } else if let Some(s) = self.tools.audio.streams.get_mut(self.audio_idx - 2) {
                s.volume = (s.volume as i16 + delta as i16).clamp(0, 150) as u8;
            }
        } else if self.audio_idx == 0 {
            self.cli_tools.send(ToolIntent::AudioSinkVolumeDelta(delta));
        } else if self.audio_idx == 1 {
            self.cli_tools
                .send(ToolIntent::AudioSourceVolumeDelta(delta));
        } else if let Some(s) = self.tools.audio.streams.get(self.audio_idx - 2) {
            self.cli_tools
                .send(ToolIntent::AudioStreamVolumeDelta { id: s.id, delta });
        }
    }

    fn set_selected_audio_exact(&mut self, volume: u8) {
        let sink_vol = volume.min(150);
        let src_vol = volume.min(100);
        if self.demo.is_some() {
            if self.audio_idx == 0 {
                self.tools.audio.sink_volume = sink_vol;
                self.sync_springs();
            } else if self.audio_idx == 1 {
                self.tools.audio.source_volume = src_vol;
                self.sync_springs();
            } else if let Some(s) = self.tools.audio.streams.get_mut(self.audio_idx - 2) {
                s.volume = sink_vol;
            }
        } else if self.audio_idx == 0 {
            self.cli_tools
                .send(ToolIntent::AudioSinkSetVolume(sink_vol));
        } else if self.audio_idx == 1 {
            self.cli_tools
                .send(ToolIntent::AudioSourceSetVolume(src_vol));
        } else if let Some(s) = self.tools.audio.streams.get(self.audio_idx - 2) {
            self.cli_tools.send(ToolIntent::AudioStreamSetVolume {
                id: s.id,
                volume: sink_vol,
            });
        }
        self.set_toast(
            format!(
                "Gain -> {}%{}",
                if self.audio_idx == 1 {
                    src_vol
                } else {
                    sink_vol
                },
                if volume == 100 { " (Unity 0.0dB)" } else { "" }
            ),
            false,
        );
    }

    fn toggle_sink_mute(&mut self) {
        if self.demo.is_some() {
            self.tools.audio.sink_muted = !self.tools.audio.sink_muted;
        } else {
            self.cli_tools.send(ToolIntent::AudioSinkToggleMute);
        }
    }

    fn toggle_source_mute(&mut self) {
        if self.demo.is_some() {
            self.tools.audio.source_muted = !self.tools.audio.source_muted;
        } else {
            self.cli_tools.send(ToolIntent::AudioSourceToggleMute);
        }
    }

    fn toggle_stream_mute(&mut self, stream_idx: usize) {
        if self.demo.is_some() {
            if let Some(s) = self.tools.audio.streams.get_mut(stream_idx) {
                s.muted = !s.muted;
            }
        } else if let Some(s) = self.tools.audio.streams.get(stream_idx) {
            self.cli_tools.send(ToolIntent::AudioStreamToggleMute(s.id));
        }
    }

    fn toggle_selected_audio_or_activate(&mut self) {
        let streams_len = self.tools.audio.streams.len();
        if self.audio_idx == 0 {
            self.toggle_sink_mute();
        } else if self.audio_idx == 1 {
            self.toggle_source_mute();
        } else if self.audio_idx < 2 + streams_len {
            self.toggle_stream_mute(self.audio_idx - 2);
        } else {
            let dev_idx = self.audio_idx - 2 - streams_len;
            if self.audio_show_sources {
                if self.demo.is_some() {
                    if dev_idx < self.tools.audio.sources.len() {
                        for (i, s) in self.tools.audio.sources.iter_mut().enumerate() {
                            s.is_default = i == dev_idx;
                            if s.is_default {
                                self.tools.audio.source_name = s.name.clone();
                            }
                        }
                        self.set_toast(
                            format!("Demo Mic -> {}", self.tools.audio.source_name),
                            false,
                        );
                    }
                } else if let Some(src) = self.tools.audio.sources.get(dev_idx) {
                    self.cli_tools
                        .send(ToolIntent::AudioSetDefaultSource(src.id));
                }
            } else if self.demo.is_some() {
                if dev_idx < self.tools.audio.sinks.len() {
                    for (i, s) in self.tools.audio.sinks.iter_mut().enumerate() {
                        s.is_default = i == dev_idx;
                        if s.is_default {
                            self.tools.audio.sink_name = s.name.clone();
                        }
                    }
                    self.set_toast(
                        format!("Demo Sink -> {}", self.tools.audio.sink_name),
                        false,
                    );
                }
            } else if let Some(sink) = self.tools.audio.sinks.get(dev_idx) {
                self.cli_tools
                    .send(ToolIntent::AudioSetDefaultSink(sink.id));
            }
        }
    }

    fn start_fan_curve_drag(&mut self, pos: ratatui::layout::Position) {
        let rect = self.hitboxes.fan_graph_rect;
        if rect.width < 2 || rect.height < 2 {
            return;
        }
        self.panel_focus[ActiveTab::Overview.index()] = 2;
        let pts = match self.fan_target {
            FanCurveTarget::Cpu => &self.state.fan_curve.cpu_curve,
            FanCurveTarget::Gpu => &self.state.fan_curve.gpu_curve,
        };
        if pts.is_empty() {
            return;
        }
        let mut best_idx = 0usize;
        let mut best_dist = f32::INFINITY;
        for (i, pt) in pts.iter().enumerate() {
            let xr = ((pt.temp.saturating_sub(30)) as f32 / 70.0).clamp(0.0, 1.0);
            let yr = 1.0 - (pt.speed as f32 / 100.0).clamp(0.0, 1.0);
            let nx = rect.x as f32 + rect.width.saturating_sub(1) as f32 * xr;
            let ny = rect.y as f32 + rect.height.saturating_sub(1) as f32 * yr;
            let d2 = (nx - pos.x as f32).powi(2) + (ny - pos.y as f32).powi(2);
            if d2 < best_dist {
                best_dist = d2;
                best_idx = i;
            }
        }
        self.drag_target = DragTarget::FanNode { index: best_idx };
        self.edit_mode = EditMode::FanCurve {
            point_index: best_idx,
        };
        self.apply_active_drag(pos);
    }

    fn start_battery_guard_drag(&mut self, pos: ratatui::layout::Position) {
        if self.hitboxes.battery_blade_rect.width < 2 {
            return;
        }
        self.panel_focus[ActiveTab::Overview.index()] = 1;
        self.drag_target = DragTarget::BatteryGuard;
        self.edit_mode = EditMode::Battery;
        self.apply_active_drag(pos);
    }

    fn apply_active_drag(&mut self, pos: ratatui::layout::Position) {
        match self.drag_target {
            DragTarget::None => {}
            DragTarget::FanNode { index } => {
                let rect = self.hitboxes.fan_graph_rect;
                let (temp, speed) = map_pos_to_fan_temp_speed(rect, pos.x, pos.y);
                let pts = match self.fan_target {
                    FanCurveTarget::Cpu => &mut self.state.fan_curve.cpu_curve,
                    FanCurveTarget::Gpu => &mut self.state.fan_curve.gpu_curve,
                };
                update_fan_point_monotonic(pts, index, temp, speed);
            }
            DragTarget::BatteryGuard => {
                let limit = map_pos_to_battery_limit(self.hitboxes.battery_blade_rect, pos.x);
                self.state.charge_limit = limit;
                self.springs.battery_limit.set_target(limit as f32);
            }
            DragTarget::AudioSinkFader => {
                let vol = map_pos_to_audio_volume(self.hitboxes.audio_sink_bar_rect, pos.x, 150);
                self.tools.audio.sink_volume = vol;
                self.springs.audio_sink_vol.snap(vol as f32);
            }
            DragTarget::AudioSourceFader => {
                let vol = map_pos_to_audio_volume(self.hitboxes.audio_source_bar_rect, pos.x, 100);
                self.tools.audio.source_volume = vol;
                self.springs.audio_source_vol.snap(vol as f32);
            }
            DragTarget::AudioStreamFader { index } => {
                if let Some(&(_, bar_rect, _)) = self
                    .hitboxes
                    .audio_stream_rects
                    .iter()
                    .find(|(_, _, idx)| *idx == index)
                {
                    let vol = map_pos_to_audio_volume(bar_rect, pos.x, 150);
                    if let Some(stream) = self.tools.audio.streams.get_mut(index) {
                        stream.volume = vol;
                    }
                }
            }
            DragTarget::MprisSeekBar => {
                let target_secs = map_pos_to_mpris_secs(
                    self.hitboxes.audio_mpris_bar_rect,
                    pos.x,
                    self.mpris.length_secs,
                );
                self.mpris.position_secs = target_secs;
            }
        }
    }

    fn finish_active_drag(&mut self, pos: ratatui::layout::Position) {
        self.apply_active_drag(pos);
        match self.drag_target {
            DragTarget::None => {}
            DragTarget::FanNode { .. } => {
                if self.demo.is_some() {
                    self.set_toast(
                        format!("Demo {} fan curve updated", self.fan_target.label()),
                        false,
                    );
                } else {
                    self.daemon.set_fan_curve(self.state.fan_curve.clone());
                }
                if let Some(&r) = self.hitboxes.panel_rects.get(2) {
                    self.effects.trigger_action_pulse(r, self.theme.success);
                }
            }
            DragTarget::BatteryGuard => {
                if self.demo.is_some() {
                    self.set_toast(
                        format!("Demo battery limit -> {}%", self.state.charge_limit),
                        false,
                    );
                } else {
                    self.daemon.set_charge_limit(self.state.charge_limit);
                }
                if let Some(&r) = self.hitboxes.panel_rects.get(1) {
                    self.effects.trigger_action_pulse(r, self.theme.success);
                }
            }
            DragTarget::AudioSinkFader => {
                let vol = self.tools.audio.sink_volume;
                if self.demo.is_none() {
                    self.cli_tools.send(ToolIntent::AudioSinkSetVolume(vol));
                }
                if let Some(&r) = self.hitboxes.panel_rects.first() {
                    self.effects.trigger_action_pulse(r, self.theme.primary);
                }
            }
            DragTarget::AudioSourceFader => {
                let vol = self.tools.audio.source_volume;
                if self.demo.is_none() {
                    self.cli_tools.send(ToolIntent::AudioSourceSetVolume(vol));
                }
                if let Some(&r) = self.hitboxes.panel_rects.first() {
                    self.effects.trigger_action_pulse(r, self.theme.success);
                }
            }
            DragTarget::AudioStreamFader { index } => {
                if let Some(stream) = self.tools.audio.streams.get(index) {
                    let id = stream.id;
                    let volume = stream.volume;
                    if self.demo.is_none() {
                        self.cli_tools
                            .send(ToolIntent::AudioStreamSetVolume { id, volume });
                    }
                }
            }
            DragTarget::MprisSeekBar => {
                let delta = self.mpris.position_secs as i64 - self.mpris_seek_origin_secs as i64;
                if self.demo.is_none() && delta != 0 {
                    self.audio_fft.send_mpris(MprisCommand::SeekBySecs(delta));
                }
            }
        }
        self.drag_target = DragTarget::None;
        self.edit_mode = EditMode::None;
    }

    fn render_overview(
        &mut self,
        area: Rect,
        buf: &mut ratatui::buffer::Buffer,
        icons: IconSet,
    ) -> Vec<Rect> {
        if area.width < 12 || area.height < 6 {
            return Vec::new();
        }

        let focused_panel = self.current_panel();
        let time_rem = self
            .tools
            .upower_extra
            .as_ref()
            .and_then(|u| u.time_to_empty.as_deref().or(u.time_to_full.as_deref()));

        if let Some(zoomed) = self.zoomed_panel {
            let mut rects = vec![Rect::ZERO; 3];
            if zoomed < 3 {
                rects[zoomed] = area;
            }
            match zoomed {
                0 => {
                    PowerProfileSelector::new(self.state.power_profile, &self.theme)
                        .icons(icons)
                        .selected(self.selected_profile)
                        .focused(true)
                        .auto_profiles(self.state.ac_profile, self.state.battery_profile)
                        .tuned_name(&self.tools.tuned.active_profile)
                        .phase(self.phase_secs, self.reduced_motion)
                        .render(area, buf);
                }
                1 => {
                    BatteryKatana::new(self.state.charge_limit, &self.telemetry, &self.theme)
                        .icons(icons)
                        .animated_values(
                            self.springs.battery_charge.value(),
                            self.springs.battery_limit.value(),
                        )
                        .time_remaining(time_rem)
                        .focused(true)
                        .editing(self.edit_mode == EditMode::Battery)
                        .phase(self.phase_secs, self.reduced_motion)
                        .render_with_hitbox(area, buf, &mut self.hitboxes.battery_blade_rect);
                }
                2 => self.render_overview_right_panel(area, buf, icons, true, true),
                _ => {}
            }
            return rects;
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

        PowerProfileSelector::new(self.state.power_profile, &self.theme)
            .icons(icons)
            .selected(self.selected_profile)
            .focused(focused_panel == 0)
            .auto_profiles(self.state.ac_profile, self.state.battery_profile)
            .tuned_name(&self.tools.tuned.active_profile)
            .phase(self.phase_secs, self.reduced_motion)
            .render(left_chunks[0], buf);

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
            .render_with_hitbox(left_chunks[1], buf, &mut self.hitboxes.battery_blade_rect);

        self.render_overview_right_panel(content_chunks[1], buf, icons, focused_panel == 2, false);

        vec![left_chunks[0], left_chunks[1], content_chunks[1]]
    }

    fn render_overview_right_panel(
        &mut self,
        area: Rect,
        buf: &mut ratatui::buffer::Buffer,
        icons: IconSet,
        focused: bool,
        zoomed: bool,
    ) {
        if self.overview_show_chassis {
            ChassisBlueprint {
                hardware: &self.state,
                telemetry: &self.telemetry,
                tools: &self.tools,
                selected: self.chassis_node,
                focused,
                zoomed,
                panel_num: "³",
                toggle_label: "Fan Curve",
                phase_secs: self.phase_secs,
                rotor_angle: self.rotor_angle,
                reduced_motion: self.reduced_motion,
                palette: &self.theme,
                icons: &icons,
            }
            .render_with_hitbox(area, buf, &mut self.hitboxes.overview_mode_chip_rect);
            return;
        }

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
        .focused(focused)
        .editing(matches!(self.edit_mode, EditMode::FanCurve { .. }))
        .phase(self.phase_secs, self.rotor_angle, self.reduced_motion)
        .render_with_hitbox(
            area,
            buf,
            &mut self.hitboxes.fan_graph_rect,
            &mut self.hitboxes.overview_mode_chip_rect,
        );
    }
}

/// Update one fan curve control node while keeping temperatures strictly ascending
/// (minimum 2°C spacing inside 30..=100°C) and speeds monotonically non-decreasing (0..=100%).
pub fn update_fan_point_monotonic(
    points: &mut [FanPoint],
    index: usize,
    target_temp: u8,
    target_speed: u8,
) {
    if points.is_empty() || index >= points.len() {
        return;
    }
    let min_temp = if index == 0 {
        30
    } else {
        points[index - 1].temp.saturating_add(2)
    };
    let max_temp = if index + 1 >= points.len() {
        100
    } else {
        points[index + 1].temp.saturating_sub(2)
    };
    points[index].temp = target_temp.clamp(min_temp, max_temp.max(min_temp));
    points[index].speed = target_speed.min(100);

    for i in (0..index).rev() {
        if points[i].speed > points[i + 1].speed {
            points[i].speed = points[i + 1].speed;
        }
    }
    for i in (index + 1)..points.len() {
        if points[i].speed < points[i - 1].speed {
            points[i].speed = points[i - 1].speed;
        }
    }
}

fn map_pos_to_fan_temp_speed(rect: Rect, col: u16, row: u16) -> (u8, u8) {
    let w = rect.width.saturating_sub(1).max(1) as f32;
    let h = rect.height.saturating_sub(1).max(1) as f32;
    let x_ratio = ((col.saturating_sub(rect.x)) as f32 / w).clamp(0.0, 1.0);
    let y_ratio = 1.0 - ((row.saturating_sub(rect.y)) as f32 / h).clamp(0.0, 1.0);
    let temp = (30.0 + x_ratio * 70.0).round().clamp(30.0, 100.0) as u8;
    let speed = (y_ratio * 100.0).round().clamp(0.0, 100.0) as u8;
    (temp, speed)
}

fn map_pos_to_battery_limit(rect: Rect, col: u16) -> u8 {
    let w = rect.width.saturating_sub(1).max(1) as f32;
    let ratio = ((col.saturating_sub(rect.x)) as f32 / w).clamp(0.0, 1.0);
    (ratio * 100.0).round().clamp(20.0, 100.0) as u8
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
