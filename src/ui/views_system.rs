use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::cli_tools::ToolsState;
use crate::daemon::HardwareState;
use crate::fonts::format_pt_size;
use crate::telemetry::{PowerSource, TelemetryHistory, TelemetrySnapshot};
use crate::ui::animation::{
    draw_divider, draw_scrollbar, draw_smooth_bar, format_bytes_compact, format_rate_compact,
    format_rate_kbs, format_uptime, pulse_color, truncate_chars, SpringValue,
};
use crate::ui::effects::AmbientMode;
use crate::ui::header_art::HeaderLogoStyle;
use crate::ui::icons::{GlyphMode, IconSet};
use crate::ui::mem_net_graph::{
    draw_segmented_memory_bar, render_mem_net_scope, MemNetGraphMode, MemNetGraphProps,
};
use crate::ui::telemetry_graph::{render_telemetry_scope, TelemetryGraphProps};
use crate::ui::theme::{ThemePalette, UiDensity};
use crate::ui::widgets::{hint_spans, render_panel_block};

/// Interactive clickable regions exposed by System Tab panels.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemPanelHitboxes {
    pub mem_mode_chip_rect: Rect,
    pub mem_scale_chip_rect: Rect,
    pub net_iface_chip_rect: Rect,
}

pub struct SystemViewProps<'a> {
    pub hardware: &'a HardwareState,
    pub telemetry: &'a TelemetrySnapshot,
    pub history: &'a TelemetryHistory,
    pub tools: &'a ToolsState,
    pub focused_panel: usize,
    pub action_idx: usize,
    pub cpu_anim: f32,
    pub mem_anim: f32,
    pub swap_anim: f32,
    pub mem_cache_anim: f32,
    pub mem_peak_pct: f32,
    pub temp_anim: f32,
    pub power_anim: f32,
    pub net_rx_anim: f32,
    pub net_tx_anim: f32,
    pub telemetry_pulse_age: f32,
    pub per_core_anim: &'a [SpringValue],
    pub per_core_peaks: &'a [f32],
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
    pub active_font: &'a str,
    pub active_font_size: f32,
    pub glyph_mode: GlyphMode,
    pub header_style: HeaderLogoStyle,
    pub density: UiDensity,
    pub ambient_mode: AmbientMode,
    pub theme_name: &'a str,
    pub zoomed_panel: Option<usize>,
    pub scrub_offset: Option<usize>,
    pub mem_net_mode: MemNetGraphMode,
    pub mem_net_log_scale: bool,
    pub net_iface_pinned: bool,
    pub net_session_rx_bytes: u64,
    pub net_session_tx_bytes: u64,
    pub net_session_peak_rx: f32,
    pub net_session_peak_tx: f32,
}

pub const SYSTEM_ACTIONS: [(&str, &str); 11] = [
    ("font_studio", "Nerd Font Studio"),
    ("theme_cycle", "Color Theme"),
    ("glyph_cycle", "Glyph Pack"),
    ("header_style_cycle", "Header Logo"),
    ("density_toggle", "Layout Density"),
    ("fx_cycle", "Ambient FX Mode"),
    ("bat_oneshot", "Battery One-Shot 100% Charge"),
    ("wifi_rescan", "Rescan Wi-Fi Networks (nmcli)"),
    ("refresh_all", "Refresh All Hardware & CLI Backends"),
    ("updates_check", "Check Package Updates"),
    ("net_ping", "Ping Test (LAN + WAN)"),
];

/// Render Tab 4 (System & Telemetry) as a 2x2 grid (or zoomed panel) and return panel Rects.
pub fn render_system_view(
    area: Rect,
    buf: &mut Buffer,
    props: &SystemViewProps<'_>,
    hitboxes: &mut SystemPanelHitboxes,
) -> Vec<Rect> {
    if area.width < 16 || area.height < 6 {
        return Vec::new();
    }

    if let Some(zoomed) = props.zoomed_panel {
        let mut rects = vec![Rect::ZERO; 4];
        if zoomed < 4 {
            rects[zoomed] = area;
        }
        match zoomed {
            0 => render_cpu_canvas_panel(area, buf, props, true),
            1 => render_mem_net_panel(area, buf, props, true, hitboxes),
            2 => render_daemons_panel(area, buf, props, true),
            3 => render_actions_matrix_panel(area, buf, props, true),
            _ => {}
        }
        return rects;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
        .spacing(if area.height >= 16 { 1 } else { 0 })
        .split(area);

    let top_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .spacing(if area.width >= 60 { 1 } else { 0 })
        .split(rows[0]);

    let bot_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
        .spacing(if area.width >= 60 { 1 } else { 0 })
        .split(rows[1]);

    render_cpu_canvas_panel(top_cols[0], buf, props, props.focused_panel == 0);
    render_mem_net_panel(top_cols[1], buf, props, props.focused_panel == 1, hitboxes);
    render_daemons_panel(bot_cols[0], buf, props, props.focused_panel == 2);
    render_actions_matrix_panel(bot_cols[1], buf, props, props.focused_panel == 3);

    vec![top_cols[0], top_cols[1], bot_cols[0], bot_cols[1]]
}

fn render_cpu_canvas_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &SystemViewProps<'_>,
    focused: bool,
) {
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let swatch_line = if ascii { "-" } else { "━" };
    let swatch_dash = if ascii { "~" } else { "┄" };
    let bottom = if focused {
        let mut spans = vec![Span::raw(" ")];
        if props.scrub_offset.is_some() {
            spans.push(Span::styled("←/→", props.palette.keycap_style()));
            spans.push(Span::styled(" Scrub ", props.palette.dim_style()));
            spans.push(Span::styled("Enter/0", props.palette.keycap_style()));
            spans.push(Span::styled(" Live", props.palette.dim_style()));
        } else {
            spans.push(Span::styled("←/→", props.palette.keycap_style()));
            spans.push(Span::styled(" Time-Machine", props.palette.dim_style()));
        }
        spans.push(Span::styled(
            format!(" {swatch_line} "),
            Style::default()
                .fg(props.palette.primary)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled("CPU%", props.palette.dim_style()));
        spans.push(Span::styled(
            format!(" {swatch_line} "),
            Style::default()
                .fg(props.palette.secondary)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled("Temp°C", props.palette.dim_style()));
        if area.width >= 54 {
            spans.push(Span::styled(
                format!(" {swatch_dash} "),
                Style::default()
                    .fg(props.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled("EMA", props.palette.dim_style()));
        }
        spans.push(Span::raw(" "));
        Line::from(spans)
    } else {
        let mut spans = vec![
            Span::styled(
                format!(" {swatch_line} "),
                Style::default()
                    .fg(props.palette.primary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("CPU%", props.palette.dim_style()),
            Span::styled(
                format!("  {swatch_line} "),
                Style::default()
                    .fg(props.palette.secondary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("Temp°C", props.palette.dim_style()),
        ];
        if area.width >= 42 {
            spans.push(Span::styled(
                format!("  {swatch_dash} "),
                Style::default()
                    .fg(props.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled("EMA", props.palette.dim_style()));
        }
        spans.push(Span::raw(" "));
        Line::from(spans)
    };

    let title = format!("¹ {} Live CPU & Thermal Telemetry", props.icons.cpu);
    let inner = render_panel_block(
        buf,
        area,
        &title,
        Some(bottom),
        focused,
        false,
        props.phase_secs,
        props.reduced_motion,
        props.palette,
    );
    if inner.height < 4 || inner.width < 18 {
        return;
    }

    let core_count = props.telemetry.per_core_pct.len().min(24);
    let cols: usize = if inner.width >= 54 && core_count > 12 {
        6
    } else {
        4
    };
    let needed_core_rows = if core_count == 0 {
        0
    } else {
        core_count.div_ceil(cols) as u16
    };
    let max_core_rows = if inner.height >= 10 { 4 } else { 2 };
    let core_rows = needed_core_rows.min(max_core_rows);
    let show_stats = props.zoomed_panel == Some(0) && inner.height >= 12;
    let stats_h = if show_stats { 1 } else { 0 };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(stats_h),
            Constraint::Min(4),
            Constraint::Length(core_rows),
        ])
        .split(inner);

    let temp_txt = props
        .telemetry
        .cpu_temp_c
        .map(|t| format!("{:.0}°C", t))
        .unwrap_or_else(|| "--°C".into());
    let scrub_frame = props
        .scrub_offset
        .and_then(|k| props.history.sample_from_end(k));
    let hdr = if let Some(frame) = scrub_frame {
        Line::from(vec![
            Span::styled(
                format!(" ⏮ T-{}s ", frame.secs_ago),
                props.palette.badge_style(props.palette.accent),
            ),
            Span::styled(
                format!(
                    " CPU {:.0}% · {:.0}°C · {:.0}RPM · {:.1}W",
                    frame.cpu, frame.temp, frame.fan_rpm, frame.power_w
                ),
                props.palette.text_style().add_modifier(Modifier::BOLD),
            ),
        ])
    } else {
        let dot_sym = if ascii { "*" } else { "◉" };
        let dot_col = if props.reduced_motion || props.palette.no_color {
            props.palette.success
        } else {
            pulse_color(
                props.palette.success,
                props.palette.primary,
                props.phase_secs,
                0.9,
            )
        };
        let trend_delta = cpu_trend_delta(&props.history.cpu, props.cpu_anim);
        let (trend_sym, trend_style) = if trend_delta > 2.5 {
            (
                if ascii { "^" } else { "↗" },
                Style::default()
                    .fg(props.palette.warning)
                    .add_modifier(Modifier::BOLD),
            )
        } else if trend_delta < -2.5 {
            (
                if ascii { "v" } else { "↘" },
                Style::default()
                    .fg(props.palette.success)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            (if ascii { "-" } else { "·" }, props.palette.dim_style())
        };
        let mut spans = vec![
            Span::styled(format!(" {dot_sym} "), Style::default().fg(dot_col)),
            Span::styled("Usage ", props.palette.dim_style()),
            Span::styled(
                format!("{:.1}%", props.cpu_anim),
                Style::default()
                    .fg(props.palette.primary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(trend_sym, trend_style),
            Span::styled("  Pkg Temp ", props.palette.dim_style()),
            Span::styled(
                temp_txt,
                Style::default()
                    .fg(props
                        .palette
                        .temp_color(props.telemetry.cpu_temp_c.unwrap_or(50.0)))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    "  Load {:.2} {:.2} {:.2}",
                    props.telemetry.load_avg.0,
                    props.telemetry.load_avg.1,
                    props.telemetry.load_avg.2
                ),
                props.palette.dim_style(),
            ),
        ];
        if chunks[0].width >= 66 && props.telemetry.cpu_freq_mhz > 0 {
            spans.push(Span::styled(
                format!("  {:.2}GHz", props.telemetry.cpu_freq_mhz as f32 / 1000.0),
                Style::default()
                    .fg(props.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        Line::from(spans)
    };
    buf.set_line(chunks[0].x, chunks[0].y, &hdr, chunks[0].width);

    if show_stats {
        let cpu_stats = min_avg_max(props.history.cpu.iter().copied());
        let temp_stats = min_avg_max(props.history.temp.iter().copied().filter(|&t| t > 0.0));
        let mut stats_spans = vec![Span::styled(" Window ", props.palette.dim_style())];
        if let Some((min_c, avg_c, max_c)) = cpu_stats {
            stats_spans.push(Span::styled(
                format!("CPU Min/Avg/Max {:.0}/{:.0}/{:.0}%", min_c, avg_c, max_c),
                Style::default().fg(props.palette.primary),
            ));
        } else {
            stats_spans.push(Span::styled("CPU --/--/--%", props.palette.dim_style()));
        }
        stats_spans.push(Span::styled("  │  ", props.palette.divider_style()));
        if let Some((min_t, avg_t, max_t)) = temp_stats {
            stats_spans.push(Span::styled(
                format!("Temp Min/Avg/Max {:.0}/{:.0}/{:.0}°C", min_t, avg_t, max_t),
                Style::default().fg(props.palette.secondary),
            ));
        } else {
            stats_spans.push(Span::styled("Temp --/--/--°C", props.palette.dim_style()));
        }
        buf.set_line(
            chunks[1].x,
            chunks[1].y,
            &Line::from(stats_spans),
            chunks[1].width,
        );
    }

    let panel_bg = props.palette.panel_bg(focused, false);

    // Multi-layered animated dual-channel Braille telemetry oscilloscope
    let canvas_area = chunks[2];
    if canvas_area.height >= 3 && canvas_area.width >= 10 {
        let temp_live = props
            .telemetry
            .cpu_temp_c
            .map(|_| props.temp_anim)
            .or_else(|| props.history.temp.back().copied())
            .unwrap_or(props.temp_anim);
        render_telemetry_scope(
            canvas_area,
            buf,
            &TelemetryGraphProps {
                cpu_history: &props.history.cpu,
                temp_history: &props.history.temp,
                cpu_live: props.cpu_anim,
                temp_live,
                sample_pulse_age: props.telemetry_pulse_age,
                scrub_frame,
                focused,
                zoomed: props.zoomed_panel == Some(0),
                phase_secs: props.phase_secs,
                reduced_motion: props.reduced_motion,
                glyph_mode: props.glyph_mode,
                palette: props.palette,
            },
        );
    }

    // Per-core mini bars (up to 24 cores dynamically laid out in 4 or 6 columns)
    let cores_area = chunks[3];
    if !props.telemetry.per_core_pct.is_empty() && cores_area.height >= 1 {
        let max_cores = (cols * cores_area.height as usize).min(24);
        let col_w = (cores_area.width / cols as u16).max(6);
        let pip_sym = if ascii { "|" } else { "▕" };
        for (i, &pct) in props
            .telemetry
            .per_core_pct
            .iter()
            .take(max_cores)
            .enumerate()
        {
            let row = (i / cols) as u16;
            let col = (i % cols) as u16;
            let y = cores_area.y + row;
            if y >= cores_area.bottom() {
                break;
            }
            let anim_pct = props
                .per_core_anim
                .get(i)
                .map(|s| s.value())
                .unwrap_or(pct)
                .clamp(0.0, 100.0);
            let peak_pct = props
                .per_core_peaks
                .get(i)
                .copied()
                .unwrap_or(anim_pct)
                .clamp(0.0, 100.0);
            let label_style = if anim_pct >= 80.0 {
                Style::default()
                    .fg(props.palette.danger)
                    .add_modifier(Modifier::BOLD)
            } else if anim_pct >= 55.0 {
                Style::default()
                    .fg(props.palette.warning)
                    .add_modifier(Modifier::BOLD)
            } else if anim_pct >= 18.0 {
                Style::default().fg(props.palette.primary)
            } else {
                props.palette.dim_style()
            };
            let x = cores_area.x + col * col_w;
            let label = format!("C{:02} ", i);
            buf.set_string(x, y, &label, label_style);
            let bar_x = x + 4;
            let bar_w = col_w.saturating_sub(5);
            if bar_w >= 2 && bar_x + bar_w <= cores_area.right() {
                let end_col = if anim_pct >= 75.0 {
                    props.palette.danger
                } else {
                    props.palette.secondary
                };
                let shimmer = (!props.reduced_motion && anim_pct > 3.0)
                    .then_some(props.phase_secs + i as f32 * 0.28);
                draw_smooth_bar(
                    buf,
                    Rect::new(bar_x, y, bar_w, 1),
                    (anim_pct / 100.0).clamp(0.0, 1.0),
                    props.palette.primary,
                    end_col,
                    props.palette.text_dim,
                    panel_bg,
                    shimmer,
                );
                if peak_pct > anim_pct + 6.0 && bar_w >= 3 {
                    let peak_col = ((peak_pct / 100.0) * (bar_w - 1) as f32).round() as u16;
                    let px = bar_x + peak_col.min(bar_w - 1);
                    if let Some(cell) = buf.cell_mut((px, y)) {
                        cell.set_symbol(pip_sym)
                            .set_style(Style::default().fg(props.palette.accent).bg(panel_bg));
                    }
                }
            }
        }
    }
}

fn cpu_trend_delta(history: &std::collections::VecDeque<f32>, live: f32) -> f32 {
    if history.len() < 2 {
        return 0.0;
    }
    let window = history.len().min(4);
    let sum: f32 = history.iter().rev().take(window).copied().sum();
    live - (sum / window as f32)
}

fn min_avg_max(iter: impl Iterator<Item = f32>) -> Option<(f32, f32, f32)> {
    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;
    let mut sum = 0.0f32;
    let mut count = 0usize;
    for v in iter {
        if v.is_finite() {
            min_v = min_v.min(v);
            max_v = max_v.max(v);
            sum += v;
            count += 1;
        }
    }
    if count == 0 {
        None
    } else {
        Some((min_v, sum / count as f32, max_v))
    }
}

fn format_eta_hm(hours: f32) -> String {
    if !hours.is_finite() || hours <= 0.0 || hours > 99.0 {
        return "--".into();
    }
    let total_mins = (hours * 60.0).round() as u32;
    let h = total_mins / 60;
    let m = total_mins % 60;
    if h > 0 {
        format!("~{}h{:02}m", h, m)
    } else {
        format!("~{}m", m.max(1))
    }
}

fn render_mem_net_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &SystemViewProps<'_>,
    focused: bool,
    hitboxes: &mut SystemPanelHitboxes,
) {
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let swatch_line = if ascii { "-" } else { "━" };
    let swatch_dash = if ascii { "~" } else { "┄" };

    let mut bottom_spans = vec![Span::raw(" ")];
    if focused {
        if props.scrub_offset.is_some() {
            bottom_spans.push(Span::styled("←/→", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scrub ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("Enter/0", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Live ", props.palette.dim_style()));
        } else if area.width >= 58 {
            bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Mode ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("g", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scale ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("i", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Net ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("←/→", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scrub ", props.palette.dim_style()));
        } else if area.width >= 46 {
            bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Mode ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("g", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scale ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("←/→", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scrub ", props.palette.dim_style()));
        } else {
            bottom_spans.push(Span::styled("←/→", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scrub ", props.palette.dim_style()));
        }
    }

    match props.mem_net_mode {
        MemNetGraphMode::NetMirror => {
            bottom_spans.push(Span::styled(
                format!("{swatch_line} "),
                Style::default()
                    .fg(props.palette.primary)
                    .add_modifier(Modifier::BOLD),
            ));
            bottom_spans.push(Span::styled(
                if ascii { "vRX" } else { "↓RX" },
                props.palette.dim_style(),
            ));
            bottom_spans.push(Span::styled(
                format!(" {swatch_line} "),
                Style::default()
                    .fg(props.palette.secondary)
                    .add_modifier(Modifier::BOLD),
            ));
            bottom_spans.push(Span::styled(
                if ascii { "^TX" } else { "↑TX" },
                props.palette.dim_style(),
            ));
            if area.width >= 44 && !focused {
                bottom_spans.push(Span::styled(
                    format!(" {swatch_dash} "),
                    Style::default().fg(props.palette.accent),
                ));
                bottom_spans.push(Span::styled("EMA", props.palette.dim_style()));
            }
        }
        MemNetGraphMode::PowerRam => {
            bottom_spans.push(Span::styled(
                format!("{swatch_line} "),
                Style::default()
                    .fg(props.palette.primary)
                    .add_modifier(Modifier::BOLD),
            ));
            bottom_spans.push(Span::styled("RAM%", props.palette.dim_style()));
            bottom_spans.push(Span::styled(
                format!(" {swatch_line} "),
                Style::default()
                    .fg(props.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ));
            bottom_spans.push(Span::styled("PWR", props.palette.dim_style()));
            if area.width >= 44 && !focused {
                bottom_spans.push(Span::styled(
                    format!(" {swatch_dash} "),
                    Style::default().fg(props.palette.balanced),
                ));
                bottom_spans.push(Span::styled("Swap", props.palette.dim_style()));
            }
        }
        MemNetGraphMode::TriSync => {
            bottom_spans.push(Span::styled(
                format!("{swatch_line} "),
                Style::default()
                    .fg(props.palette.primary)
                    .add_modifier(Modifier::BOLD),
            ));
            bottom_spans.push(Span::styled("RX/RAM", props.palette.dim_style()));
            bottom_spans.push(Span::styled(
                format!(" {swatch_line} "),
                Style::default()
                    .fg(props.palette.secondary)
                    .add_modifier(Modifier::BOLD),
            ));
            bottom_spans.push(Span::styled("TX", props.palette.dim_style()));
            bottom_spans.push(Span::styled(
                format!(" {swatch_line} "),
                Style::default()
                    .fg(props.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ));
            bottom_spans.push(Span::styled("PWR", props.palette.dim_style()));
        }
    }
    bottom_spans.push(Span::raw(" "));

    let title = format!("² {} Memory, Power Recorder & Net", props.icons.storage);
    let inner = render_panel_block(
        buf,
        area,
        &title,
        Some(Line::from(bottom_spans)),
        focused,
        false,
        props.phase_secs,
        props.reduced_motion,
        props.palette,
    );
    if inner.height < 5 || inner.width < 18 {
        return;
    }

    let zoomed = props.zoomed_panel == Some(1);
    let show_comp_row = zoomed && inner.height >= 14;
    let show_swap_bar_row = inner.height >= 18;
    let show_power_row = inner.height >= 8;
    let show_analytics_row = zoomed && inner.height >= 16;

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // 0: RAM KPI or Scrub header
            Constraint::Length(1), // 1: Segmented RAM bar
            Constraint::Length(if show_comp_row { 1 } else { 0 }), // 2: Zoomed mem comp & PSI
            Constraint::Length(1), // 3: Swap + Uptime
            Constraint::Length(if show_swap_bar_row { 1 } else { 0 }), // 4: Dedicated Swap bar
            Constraint::Length(if show_power_row { 1 } else { 0 }), // 5: Power Flight Recorder
            Constraint::Length(1), // 6: Net KPI + Mode/Scale
            Constraint::Length(if show_analytics_row { 1 } else { 0 }), // 7: Zoomed analytics
            Constraint::Min(2),    // 8: Braille Oscilloscope
        ])
        .split(inner);

    let panel_bg = props.palette.panel_bg(focused, false);
    let scrub_frame = props
        .scrub_offset
        .and_then(|k| props.history.sample_from_end(k));

    // Row 0: Synchronized Scrub Header OR Live RAM KPI Strip
    let ram_hdr = if let Some(frame) = scrub_frame {
        let rew = if ascii { "<<" } else { "⏮" };
        let (rx_sym, tx_sym) = if ascii { ("v", "^") } else { ("↓", "↑") };
        Line::from(vec![
            Span::styled(
                format!(" {rew} T-{}s ", frame.secs_ago),
                props.palette.badge_style(props.palette.accent),
            ),
            Span::styled(
                format!(
                    " RAM {:.0}% · SWP {:.0}% · {:.1}W · {}{} {}{}",
                    frame.mem,
                    frame.swap,
                    frame.power_w,
                    rx_sym,
                    format_rate_compact(frame.net_rx),
                    tx_sym,
                    format_rate_compact(frame.net_tx)
                ),
                props.palette.text_style().add_modifier(Modifier::BOLD),
            ),
        ])
    } else {
        let mem_col = if props.mem_anim >= 85.0 {
            props.palette.danger
        } else if props.mem_anim >= 65.0 {
            props.palette.warning
        } else {
            props.palette.primary
        };
        let orb_sym = if ascii { "*" } else { "◉" };
        let orb_col = if props.reduced_motion || props.palette.no_color {
            mem_col
        } else {
            pulse_color(mem_col, props.palette.accent, props.phase_secs, 0.85)
        };
        let delta = cpu_trend_delta(&props.history.mem, props.mem_anim);
        let (trend_sym, trend_style) = if delta > 1.2 {
            (
                if ascii { "^" } else { "↗" },
                Style::default()
                    .fg(props.palette.warning)
                    .add_modifier(Modifier::BOLD),
            )
        } else if delta < -1.2 {
            (
                if ascii { "v" } else { "↘" },
                Style::default()
                    .fg(props.palette.success)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            (if ascii { "-" } else { "·" }, props.palette.dim_style())
        };

        let mut spans = vec![
            Span::styled(format!(" {orb_sym} "), Style::default().fg(orb_col)),
            Span::styled("RAM ", props.palette.dim_style()),
            Span::styled(
                format!(
                    "{:.1} / {:.1} GiB ({:.1}%)",
                    props.telemetry.mem_used_mb as f32 / 1024.0,
                    props.telemetry.mem_total_mb as f32 / 1024.0,
                    props.mem_anim
                ),
                Style::default().fg(mem_col).add_modifier(Modifier::BOLD),
            ),
            Span::styled(trend_sym, trend_style),
        ];

        if chunks[0].width >= 48 {
            if let Some(psi) = props
                .telemetry
                .mem_detail
                .psi_some_avg10
                .filter(|&p| p >= 1.0)
            {
                spans.push(Span::styled(
                    format!(" · PSI {:.1}%", psi),
                    Style::default()
                        .fg(if psi >= 5.0 {
                            props.palette.danger
                        } else {
                            props.palette.warning
                        })
                        .add_modifier(Modifier::BOLD),
                ));
            } else {
                let cache_mb = props.telemetry.mem_detail.cache_reclaimable_mb();
                if cache_mb > 0 {
                    spans.push(Span::styled(
                        format!(" · Cache {:.1}G", cache_mb as f32 / 1024.0),
                        props.palette.dim_style(),
                    ));
                }
            }
        }
        Line::from(spans)
    };
    buf.set_line(chunks[0].x, chunks[0].y, &ram_hdr, chunks[0].width);

    // Row 1: Multi-Segment Animated Memory Gauge
    if chunks[1].width > 4 {
        draw_segmented_memory_bar(
            buf,
            Rect::new(
                chunks[1].x + 1,
                chunks[1].y,
                chunks[1].width.saturating_sub(2),
                1,
            ),
            (props.mem_anim / 100.0).clamp(0.0, 1.0),
            (props.mem_cache_anim / 100.0).clamp(0.0, 1.0),
            (props.mem_peak_pct / 100.0).clamp(0.0, 1.0),
            panel_bg,
            props.phase_secs,
            props.reduced_motion,
            ascii,
            props.palette,
        );
    }

    // Row 2 (Zoomed): Memory Composition & PSI Strip
    if show_comp_row {
        let d = &props.telemetry.mem_detail;
        let psi_txt = match (d.psi_some_avg10, d.psi_full_avg10) {
            (Some(s), Some(f)) => format!(" │ PSI {:.2}/{:.2}", s, f),
            (Some(s), None) => format!(" │ PSI {:.2}", s),
            _ => String::new(),
        };
        let app_sym = if ascii { "#" } else { "█" };
        let cache_sym = if ascii { "=" } else { "▒" };
        let comp_line = Line::from(vec![
            Span::styled(
                format!(" {app_sym} App {:.1}G", d.used_mb as f32 / 1024.0),
                Style::default().fg(props.palette.primary),
            ),
            Span::styled(" · ", props.palette.dim_style()),
            Span::styled(
                format!(
                    "{cache_sym} Cache {:.1}G",
                    d.cache_reclaimable_mb() as f32 / 1024.0
                ),
                Style::default().fg(props.palette.balanced),
            ),
            Span::styled(
                format!(
                    " · Buf {}M · Slab {:.1}G · Shm {}M · Dirty {}M{}",
                    d.buffers_mb,
                    d.sreclaimable_mb as f32 / 1024.0,
                    d.shmem_mb,
                    d.dirty_mb,
                    psi_txt
                ),
                props.palette.dim_style(),
            ),
        ]);
        buf.set_line(chunks[2].x, chunks[2].y, &comp_line, chunks[2].width);
    }

    // Row 3 & Row 4: Swap & Uptime
    let swap_used_g = props.telemetry.swap_used_mb as f32 / 1024.0;
    let swap_total_g = props.telemetry.swap_total_mb as f32 / 1024.0;
    let swap_ratio = (props.swap_anim / 100.0).clamp(0.0, 1.0);
    let uptime_str = format_uptime(props.telemetry.uptime_secs);
    let swap_shimmer = (!props.reduced_motion && swap_ratio > 0.01).then_some(props.phase_secs);

    if show_swap_bar_row {
        let swap_line = Line::from(vec![
            Span::styled(" Swap ", props.palette.dim_style()),
            Span::styled(
                format!(
                    "{:.1}/{:.1} GiB ({:.0}%)",
                    swap_used_g, swap_total_g, props.swap_anim
                ),
                props.palette.text_style(),
            ),
            Span::styled(
                format!(" · SwpCache {}M", props.telemetry.mem_detail.swap_cached_mb),
                props.palette.dim_style(),
            ),
            Span::styled("  Up ", props.palette.dim_style()),
            Span::styled(uptime_str, Style::default().fg(props.palette.accent)),
        ]);
        buf.set_line(chunks[3].x, chunks[3].y, &swap_line, chunks[3].width);

        if chunks[4].width > 4 {
            draw_smooth_bar(
                buf,
                Rect::new(
                    chunks[4].x + 1,
                    chunks[4].y,
                    chunks[4].width.saturating_sub(2),
                    1,
                ),
                swap_ratio,
                props.palette.balanced,
                props.palette.accent,
                props.palette.text_dim,
                panel_bg,
                swap_shimmer,
            );
        }
    } else {
        let prefix = format!(" Swap {:.1}/{:.1}G ", swap_used_g, swap_total_g);
        let pct_txt = format!(" {:.0}%", props.swap_anim);
        let up_prefix = "  Up ";
        let fixed_w = prefix.chars().count()
            + pct_txt.chars().count()
            + up_prefix.chars().count()
            + uptime_str.chars().count()
            + 1;
        let rem_w = (chunks[3].width as usize).saturating_sub(fixed_w);
        if rem_w >= 4 {
            let bar_w = rem_w.min(14) as u16;
            let x0 = chunks[3].x;
            let y0 = chunks[3].y;
            let p_len = prefix.chars().count() as u16;
            buf.set_line(
                x0,
                y0,
                &Line::from(vec![
                    Span::styled(" Swap ", props.palette.dim_style()),
                    Span::styled(
                        format!("{:.1}/{:.1}G ", swap_used_g, swap_total_g),
                        props.palette.text_style(),
                    ),
                ]),
                p_len,
            );
            draw_smooth_bar(
                buf,
                Rect::new(x0 + p_len, y0, bar_w, 1),
                swap_ratio,
                props.palette.balanced,
                props.palette.accent,
                props.palette.text_dim,
                panel_bg,
                swap_shimmer,
            );
            let after_x = x0 + p_len + bar_w;
            let after_w = chunks[3].right().saturating_sub(after_x);
            buf.set_line(
                after_x,
                y0,
                &Line::from(vec![
                    Span::styled(pct_txt, props.palette.dim_style()),
                    Span::styled(up_prefix, props.palette.dim_style()),
                    Span::styled(uptime_str, Style::default().fg(props.palette.accent)),
                ]),
                after_w,
            );
        } else {
            let swap_line = Line::from(vec![
                Span::styled(" Swap ", props.palette.dim_style()),
                Span::styled(
                    format!("{:.1}/{:.1}G", swap_used_g, swap_total_g),
                    props.palette.text_style(),
                ),
                Span::styled("  Up ", props.palette.dim_style()),
                Span::styled(uptime_str, Style::default().fg(props.palette.accent)),
            ]);
            buf.set_line(chunks[3].x, chunks[3].y, &swap_line, chunks[3].width);
        }
    }

    // Row 5: Power Flight Recorder (accurate AC Guard / Charging / Discharging / RAPL)
    if show_power_row {
        let bat = &props.telemetry.battery;
        let resolved_limit = bat.charge_limit_sysfs.filter(|&l| l > 0).unwrap_or(
            if props.hardware.charge_limit > 0 {
                props.hardware.charge_limit
            } else {
                100
            },
        );
        let now_w = props.power_anim.max(0.0);
        let avg_w = props.history.avg_power_watts().unwrap_or(now_w);
        let step = if props.reduced_motion {
            1
        } else {
            ((props.phase_secs * 3.0).floor() as usize) % 3
        };
        let bolt_col = if props.reduced_motion || props.palette.no_color {
            props.palette.accent
        } else {
            pulse_color(
                props.palette.accent,
                props.palette.primary,
                props.phase_secs,
                1.1,
            )
        };

        let pwr_line = if bat.present
            && bat.ac_online
            && bat.status.eq_ignore_ascii_case("Charging")
            && (bat.power_watts > 0.05 || now_w > 0.3)
        {
            let flux = if ascii {
                ["> ", ">>", " >"][step]
            } else {
                ["▸ ", "▸▸", " ▸"][step]
            };
            let eta = props
                .tools
                .upower_extra
                .as_ref()
                .and_then(|u| u.time_to_full.clone())
                .unwrap_or_else(|| {
                    let limit = resolved_limit as f32 / 100.0;
                    let target_wh = bat.energy_full_wh * limit;
                    if avg_w > 0.5 && target_wh > bat.energy_wh {
                        format_eta_hm((target_wh - bat.energy_wh) / avg_w)
                    } else {
                        "--".into()
                    }
                });
            Line::from(vec![
                Span::styled(" PWR ", props.palette.dim_style()),
                Span::styled(
                    format!("{} ", props.icons.bolt),
                    Style::default().fg(bolt_col),
                ),
                Span::styled(
                    format!("+{:.1}W ", now_w),
                    Style::default()
                        .fg(props.palette.success)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(flux, Style::default().fg(props.palette.success)),
                Span::styled(
                    format!(
                        " · avg {:.1}W · full {} · {}%",
                        avg_w, eta, bat.capacity_pct
                    ),
                    props.palette.dim_style(),
                ),
            ])
        } else if props.telemetry.power_source == PowerSource::BatteryDischarge
            || (bat.present && !bat.ac_online)
        {
            let flux = if ascii {
                ["< ", "<<", " <"][step]
            } else {
                ["◂ ", "◂◂", " ◂"][step]
            };
            let eta = props
                .tools
                .upower_extra
                .as_ref()
                .and_then(|u| u.time_to_empty.clone())
                .unwrap_or_else(|| {
                    if avg_w > 0.5 && bat.energy_wh > 0.1 {
                        format_eta_hm(bat.energy_wh / avg_w)
                    } else {
                        "--".into()
                    }
                });
            Line::from(vec![
                Span::styled(" PWR ", props.palette.dim_style()),
                Span::styled(
                    format!("{} ", props.icons.bolt),
                    Style::default().fg(bolt_col),
                ),
                Span::styled(
                    format!("-{:.1}W ", now_w),
                    Style::default()
                        .fg(props.palette.warning)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(flux, Style::default().fg(props.palette.warning)),
                Span::styled(
                    format!(
                        " · avg {:.1}W · est {} · {}% {:.1}V",
                        avg_w, eta, bat.capacity_pct, bat.voltage_v
                    ),
                    props.palette.dim_style(),
                ),
            ])
        } else if bat.present {
            let guard_sym = if ascii { "=o=" } else { "━◉━" };
            let extra_w = if let Some(cw) = props.telemetry.cpu_pkg_power_watts.filter(|&w| w > 0.1)
            {
                format!("CPU {:.1}W · ", cw)
            } else if let Some(gw) = props.tools.gpu.dgpu.power_w.filter(|&w| w > 1.0) {
                format!("dGPU {:.1}W · ", gw)
            } else {
                String::new()
            };
            let state_txt = if bat.status.eq_ignore_ascii_case("Full") || bat.capacity_pct >= 99 {
                format!(
                    "{}AC Full {}% · {:.1}V · {:.1}Wh",
                    extra_w, bat.capacity_pct, bat.voltage_v, bat.energy_full_wh
                )
            } else {
                format!(
                    "{}AC Guard {}%/{}% · {:.1}V · {:.1}/{:.1}Wh",
                    extra_w,
                    bat.capacity_pct,
                    resolved_limit,
                    bat.voltage_v,
                    bat.energy_wh,
                    bat.energy_full_wh
                )
            };
            Line::from(vec![
                Span::styled(" PWR ", props.palette.dim_style()),
                Span::styled(
                    format!("{} ", props.icons.bolt),
                    Style::default().fg(bolt_col),
                ),
                Span::styled(
                    format!("{guard_sym} "),
                    Style::default()
                        .fg(props.palette.primary)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(state_txt, props.palette.text_style()),
            ])
        } else {
            let txt = if let Some(cw) = props.telemetry.cpu_pkg_power_watts.filter(|&w| w > 0.1) {
                format!("CPU {:.1}W · avg {:.1}W", cw, avg_w)
            } else if let Some(gw) = props.tools.gpu.dgpu.power_w.filter(|&w| w > 1.0) {
                format!("dGPU {:.1}W · AC Direct", gw)
            } else {
                "AC Direct".into()
            };
            Line::from(vec![
                Span::styled(" PWR ", props.palette.dim_style()),
                Span::styled(
                    format!("{} ", props.icons.bolt),
                    Style::default().fg(bolt_col),
                ),
                Span::styled(txt, props.palette.text_style()),
            ])
        };
        buf.set_line(chunks[5].x, chunks[5].y, &pwr_line, chunks[5].width);
    }

    // Row 6: Network KPI + Interactive Mode/Scale Control Ribbon
    let row_y = chunks[6].y;
    let row_w = chunks[6].width;
    let mode_lbl = format!("[{}]", props.mem_net_mode.short_label());
    let scale_lbl = (props.mem_net_mode != MemNetGraphMode::PowerRam).then(|| {
        format!(
            "[{}]",
            if props.mem_net_log_scale {
                "LOG"
            } else {
                "LIN"
            }
        )
    });
    let mode_w = mode_lbl.chars().count() as u16;
    let scale_w = scale_lbl
        .as_ref()
        .map(|s| s.chars().count() as u16)
        .unwrap_or(0);
    let chips_w = mode_w + if scale_w > 0 { 1 + scale_w } else { 0 };
    let show_chips = row_w >= chips_w + 18;

    if show_chips {
        let mode_x = chunks[6].right().saturating_sub(chips_w + 1);
        hitboxes.mem_mode_chip_rect = Rect::new(mode_x, row_y, mode_w, 1);
        buf.set_string(
            mode_x,
            row_y,
            &mode_lbl,
            props.palette.badge_style(if focused {
                props.palette.primary
            } else {
                props.palette.accent
            }),
        );
        if let Some(sl) = &scale_lbl {
            let scale_x = mode_x + mode_w + 1;
            hitboxes.mem_scale_chip_rect = Rect::new(scale_x, row_y, scale_w, 1);
            buf.set_string(
                scale_x,
                row_y,
                sl,
                props.palette.badge_style(if props.mem_net_log_scale {
                    props.palette.primary
                } else {
                    props.palette.secondary
                }),
            );
        }
    }

    let left_avail = row_w.saturating_sub(if show_chips { chips_w + 2 } else { 0 });
    let iface_name = if props.telemetry.net_iface.is_empty() {
        "-"
    } else {
        &props.telemetry.net_iface
    };
    let iface_chip = if props.net_iface_pinned {
        format!("Net({iface_name}*)")
    } else {
        format!("Net({iface_name})")
    };
    let iface_len = (iface_chip.chars().count() as u16).min(left_avail.saturating_sub(1));
    if iface_len > 0 {
        hitboxes.net_iface_chip_rect = Rect::new(chunks[6].x + 1, row_y, iface_len, 1);
    }

    let rx_led = if ascii { "v" } else { "▼" };
    let tx_led = if ascii { "^" } else { "▲" };
    let rx_led_col = if props.net_rx_anim > 1.0 && !props.reduced_motion && !props.palette.no_color
    {
        pulse_color(
            props.palette.primary,
            props.palette.accent,
            props.phase_secs,
            2.6,
        )
    } else if props.net_rx_anim > 0.5 {
        props.palette.primary
    } else {
        props.palette.text_dim
    };
    let tx_led_col = if props.net_tx_anim > 1.0 && !props.reduced_motion && !props.palette.no_color
    {
        pulse_color(
            props.palette.secondary,
            props.palette.warning,
            props.phase_secs,
            2.6,
        )
    } else if props.net_tx_anim > 0.5 {
        props.palette.secondary
    } else {
        props.palette.text_dim
    };

    let rx_str = format_rate_kbs(props.net_rx_anim);
    let tx_str = format_rate_kbs(props.net_tx_anim);
    let mut net_spans = vec![
        Span::raw(" "),
        Span::styled(
            iface_chip.clone(),
            if props.net_iface_pinned {
                props.palette.badge_style(props.palette.primary)
            } else if focused {
                Style::default().fg(props.palette.primary)
            } else {
                props.palette.dim_style()
            },
        ),
        Span::raw(" "),
        Span::styled(
            format!("{rx_led} "),
            Style::default().fg(rx_led_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(rx_str.clone(), props.palette.text_style()),
        Span::styled("  ", props.palette.dim_style()),
        Span::styled(
            format!("{tx_led} "),
            Style::default().fg(tx_led_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(tx_str.clone(), props.palette.text_style()),
    ];

    let used_chars = 1
        + iface_chip.chars().count()
        + 1
        + 2
        + rx_str.chars().count()
        + 2
        + 2
        + tx_str.chars().count();
    let sess_txt = if ascii {
        format!(
            "  Sum v{} ^{}",
            format_bytes_compact(props.net_session_rx_bytes),
            format_bytes_compact(props.net_session_tx_bytes)
        )
    } else {
        format!(
            "  Σ↓{} ↑{}",
            format_bytes_compact(props.net_session_rx_bytes),
            format_bytes_compact(props.net_session_tx_bytes)
        )
    };
    if used_chars + sess_txt.chars().count() <= left_avail as usize {
        net_spans.push(Span::styled(sess_txt, props.palette.dim_style()));
    }
    buf.set_line(chunks[6].x, row_y, &Line::from(net_spans), left_avail);

    // Row 7 (Zoomed): Analytics Summary Strip
    if show_analytics_row {
        let (_, rx_avg, rx_max) =
            min_avg_max(props.history.net_rx.iter().copied()).unwrap_or((0.0, 0.0, 0.0));
        let (_, tx_avg, tx_max) =
            min_avg_max(props.history.net_tx.iter().copied()).unwrap_or((0.0, 0.0, 0.0));
        let rx_pk = rx_max.max(props.net_session_peak_rx);
        let tx_pk = tx_max.max(props.net_session_peak_tx);
        let errs = props
            .telemetry
            .net_rx_errors
            .saturating_add(props.telemetry.net_tx_errors);
        let link_txt = props
            .telemetry
            .net_link_speed_mbps
            .map(|s| format!(" · {s}Mb"))
            .unwrap_or_default();
        let bat = &props.telemetry.battery;
        let bat_txt = if bat.present {
            let cyc = bat
                .cycle_count
                .map(|c| format!(" {c}cyc"))
                .unwrap_or_default();
            format!(" │ Bat {:.0}%{cyc}", bat.health_pct)
        } else {
            String::new()
        };
        let pwr_pk = props.history.peak_power_watts();
        let pwr_txt = if pwr_pk > 0.1 {
            format!(" │ PwrPk {:.1}W", pwr_pk)
        } else {
            String::new()
        };
        let analytics = Line::from(vec![
            Span::styled(" Analytics ", props.palette.dim_style()),
            Span::styled(
                format!(
                    "RX avg/pk {}/{}",
                    format_rate_compact(rx_avg),
                    format_rate_compact(rx_pk)
                ),
                Style::default().fg(props.palette.primary),
            ),
            Span::styled(" · ", props.palette.dim_style()),
            Span::styled(
                format!(
                    "TX avg/pk {}/{}",
                    format_rate_compact(tx_avg),
                    format_rate_compact(tx_pk)
                ),
                Style::default().fg(props.palette.secondary),
            ),
            Span::styled(
                format!(
                    " · {:.0}/{:.0}pps · err {}{}{}{}",
                    props.telemetry.net_rx_pps,
                    props.telemetry.net_tx_pps,
                    errs,
                    link_txt,
                    pwr_txt,
                    bat_txt
                ),
                props.palette.dim_style(),
            ),
        ]);
        buf.set_line(chunks[7].x, chunks[7].y, &analytics, chunks[7].width);
    }

    // Row 8: Multi-Mode Animated Braille Oscilloscope
    let scope_area = chunks[8];
    if scope_area.height >= 2 && scope_area.width >= 10 {
        render_mem_net_scope(
            scope_area,
            buf,
            &MemNetGraphProps {
                mem_history: &props.history.mem,
                swap_history: &props.history.swap,
                power_history: &props.history.power_w,
                net_rx_history: &props.history.net_rx,
                net_tx_history: &props.history.net_tx,
                mem_live: props.mem_anim,
                swap_live: props.swap_anim,
                power_live: props.power_anim,
                net_rx_live: props.net_rx_anim,
                net_tx_live: props.net_tx_anim,
                mode: props.mem_net_mode,
                log_scale: props.mem_net_log_scale,
                sample_pulse_age: props.telemetry_pulse_age,
                scrub_frame,
                focused,
                zoomed,
                phase_secs: props.phase_secs,
                reduced_motion: props.reduced_motion,
                glyph_mode: props.glyph_mode,
                palette: props.palette,
            },
        );
    }
}

fn render_daemons_panel(area: Rect, buf: &mut Buffer, props: &SystemViewProps<'_>, focused: bool) {
    let title = format!("³ {} Daemons & Host Info", props.icons.daemon);
    let inner = render_panel_block(
        buf,
        area,
        &title,
        None,
        focused,
        false,
        props.phase_secs,
        props.reduced_motion,
        props.palette,
    );
    if inner.height < 4 || inner.width < 18 {
        return;
    }

    let info_lines = [
        Line::from(vec![
            Span::styled(" Host   ", props.palette.dim_style()),
            Span::styled(
                truncate_chars(&props.telemetry.hostname, 22),
                props.palette.text_style().add_modifier(Modifier::BOLD),
            ),
            Span::styled(" · asusd ", props.palette.dim_style()),
            Span::styled(
                if props.hardware.asusd_version.is_empty() {
                    "-"
                } else {
                    &props.hardware.asusd_version
                },
                Style::default().fg(props.palette.primary),
            ),
        ]),
        Line::from(vec![
            Span::styled(" Kernel ", props.palette.dim_style()),
            Span::styled(
                truncate_chars(
                    &props.telemetry.kernel,
                    inner.width.saturating_sub(10) as usize,
                ),
                props.palette.text_style(),
            ),
        ]),
    ];

    for (idx, line) in info_lines.iter().enumerate() {
        let y = inner.y + idx as u16;
        if y < inner.bottom() {
            buf.set_line(inner.x, y, line, inner.width);
        }
    }

    let (hdr_y, svc_start) = if inner.height >= 10 {
        draw_divider(buf, inner, inner.y + 2, props.palette);
        (inner.y + 3, inner.y + 4)
    } else {
        (inner.y + 2, inner.y + 3)
    };
    if svc_start < inner.bottom() {
        buf.set_string(
            inner.x + 1,
            hdr_y,
            "Systemd Services:",
            props.palette.dim_style(),
        );
        for (i, svc) in props.tools.services.iter().enumerate() {
            let y = svc_start + i as u16;
            if y >= inner.bottom() {
                break;
            }
            let dot_col = if svc.active {
                if props.reduced_motion {
                    props.palette.success
                } else {
                    pulse_color(
                        props.palette.success,
                        props.palette.primary,
                        props.phase_secs + i as f32 * 0.25,
                        0.6,
                    )
                }
            } else {
                props.palette.danger
            };

            let scope = if svc.user_unit { "user" } else { "sys " };
            let badge_col = if svc.active {
                props.palette.success
            } else {
                props.palette.warning
            };
            let line = Line::from(vec![
                Span::styled(
                    format!("  {} ", props.icons.active_dot),
                    Style::default().fg(dot_col),
                ),
                Span::styled(
                    format!("{:<16}", truncate_chars(&svc.name, 16)),
                    props.palette.text_style(),
                ),
                Span::styled(format!(" [{}] ", scope), props.palette.dim_style()),
                Span::styled(
                    format!(" {} ", svc.state_text),
                    props.palette.badge_style(badge_col),
                ),
            ]);
            buf.set_line(inner.x, y, &line, inner.width);
        }
    }
}

fn action_icon<'a>(id: &str, icons: &'a IconSet) -> &'a str {
    match id {
        "font_studio" => icons.font,
        "theme_cycle" => icons.theme,
        "glyph_cycle" => icons.logo,
        "header_style_cycle" => icons.logo,
        "density_toggle" => icons.density,
        "fx_cycle" => icons.fx,
        "bat_oneshot" => icons.bolt,
        "wifi_rescan" => icons.wifi,
        "refresh_all" => icons.refresh,
        "updates_check" => icons.update,
        "net_ping" => icons.ping,
        _ => icons.cli,
    }
}

fn render_actions_matrix_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &SystemViewProps<'_>,
    focused: bool,
) {
    let hint = focused.then(|| {
        hint_spans(
            &[("↑↓", "Select"), ("←/→", "Cycle"), ("Enter", "Run")],
            props.palette,
        )
    });

    let title = format!("⁴ {} Appearance & Quick Utilities", props.icons.cli);
    let inner = render_panel_block(
        buf,
        area,
        &title,
        hint,
        focused,
        false,
        props.phase_secs,
        props.reduced_motion,
        props.palette,
    );
    if inner.height < 4 || inner.width < 18 {
        return;
    }

    // Flowing wrap layout for CLI tools availability
    let tools_list = props.tools.available.as_list();
    let mut cur_row = 0u16;
    let mut cur_x = 1u16;

    for (name, present) in &tools_list {
        let seg_w = (2 + name.chars().count()) as u16;
        if cur_x > 1 && cur_x + 2 + seg_w > inner.width {
            cur_row += 1;
            cur_x = 1;
        }
        if cur_x > 1 {
            cur_x += 2;
        }

        let y = inner.y + cur_row;
        if y < inner.bottom() {
            let sym = if *present {
                props.icons.active_dot
            } else {
                props.icons.inactive_dot
            };
            let col = if *present {
                props.palette.success
            } else {
                props.palette.text_dim
            };
            let avail_w = inner.width.saturating_sub(cur_x);
            let name_w = avail_w.saturating_sub(2) as usize;
            buf.set_line(
                inner.x + cur_x,
                y,
                &Line::from(vec![
                    Span::styled(format!("{} ", sym), Style::default().fg(col)),
                    Span::styled(
                        truncate_chars(name, name_w),
                        if *present {
                            props.palette.text_style()
                        } else {
                            props.palette.dim_style()
                        },
                    ),
                ]),
                avail_w,
            );
        }
        cur_x += seg_w;
    }
    let matrix_rows = if tools_list.is_empty() {
        0
    } else {
        cur_row as usize + 1
    };

    let mut next_y = inner.y + matrix_rows as u16;
    if next_y < inner.bottom().saturating_sub(2) {
        draw_divider(buf, inner, next_y, props.palette);
        next_y += 1;
    }

    // Live Appearance Summary Strip when height permits
    if inner.bottom().saturating_sub(next_y) >= 5 {
        let sw = props.palette.preset.swatch_colors();
        let summary = Line::from(vec![
            Span::styled(
                format!(" {} ", props.icons.font),
                Style::default().fg(props.palette.primary),
            ),
            Span::styled(
                format!(
                    "{} {}pt",
                    truncate_chars(props.active_font, 16),
                    format_pt_size(props.active_font_size)
                ),
                props.palette.text_style().add_modifier(Modifier::BOLD),
            ),
            Span::styled(" │ ", props.palette.divider_style()),
            Span::styled(
                format!("{} ", props.theme_name),
                Style::default().fg(props.palette.accent),
            ),
            Span::styled(props.icons.active_dot, Style::default().fg(sw[0])),
            Span::styled(props.icons.active_dot, Style::default().fg(sw[1])),
            Span::styled(props.icons.active_dot, Style::default().fg(sw[2])),
            Span::styled(props.icons.active_dot, Style::default().fg(sw[3])),
        ]);
        buf.set_line(inner.x, next_y, &summary, inner.width);
        next_y += 1;
    }

    if next_y >= inner.bottom() {
        return;
    }

    let list_h = inner.bottom().saturating_sub(next_y) as usize;
    let total = SYSTEM_ACTIONS.len();
    let sel = props.action_idx.min(total.saturating_sub(1));
    let scroll = sel.saturating_sub(list_h.saturating_sub(1));
    let has_sb = total > list_h;
    let row_w = inner.width.saturating_sub(if has_sb { 1 } else { 0 });

    for (row_idx, (id, label)) in SYSTEM_ACTIONS.iter().skip(scroll).take(list_h).enumerate() {
        let abs = scroll + row_idx;
        let y = next_y + row_idx as u16;
        let is_sel = abs == sel;
        if is_sel && focused {
            buf.set_style(
                Rect::new(inner.x, y, row_w, 1),
                props.palette.row_highlight_style(),
            );
        }

        let val_badge: Option<String> = match *id {
            "font_studio" => Some(format!(
                "< {} {}pt >",
                truncate_chars(props.active_font, 12),
                format_pt_size(props.active_font_size)
            )),
            "theme_cycle" => Some(format!("< {} >", props.theme_name)),
            "glyph_cycle" => Some(format!("< {} >", props.glyph_mode.name())),
            "header_style_cycle" => Some(format!("< {} >", props.header_style.name())),
            "density_toggle" => Some(format!("< {} >", props.density.name())),
            "fx_cycle" => Some(format!("< {} >", props.ambient_mode.name())),
            _ => None,
        };

        let icon = action_icon(id, props.icons);
        let badge_w = val_badge
            .as_ref()
            .map(|b| b.chars().count() + 2)
            .unwrap_or(0);
        let label_max = (row_w as usize).saturating_sub(6 + badge_w);
        let label_txt = truncate_chars(label, label_max);

        let mut spans = vec![
            Span::styled(
                if is_sel && focused {
                    format!(" {} ", props.icons.cursor)
                } else {
                    "   ".into()
                },
                props.palette.highlight_style(),
            ),
            Span::styled(
                format!("{} ", icon),
                Style::default().fg(if is_sel {
                    props.palette.primary
                } else {
                    props.palette.accent
                }),
            ),
            Span::styled(
                label_txt.clone(),
                if is_sel {
                    props.palette.highlight_style()
                } else {
                    props.palette.text_style()
                },
            ),
        ];

        if let Some(badge) = val_badge {
            let used = 3 + icon.chars().count() + 1 + label_txt.chars().count();
            let gap = (row_w as usize).saturating_sub(used + badge.chars().count() + 1);
            if gap >= 1 {
                spans.push(Span::raw(" ".repeat(gap)));
                spans.push(Span::styled(
                    badge,
                    if is_sel {
                        props.palette.badge_style(props.palette.secondary)
                    } else {
                        props.palette.muted_badge_style()
                    },
                ));
            }
        }
        buf.set_line(inner.x, y, &Line::from(spans), row_w);
    }

    if has_sb {
        draw_scrollbar(
            buf,
            Rect::new(inner.x, next_y, inner.width, list_h as u16),
            total,
            list_h,
            scroll,
            props.palette,
        );
    }
}
