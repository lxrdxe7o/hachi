use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Sparkline, Widget},
};

use crate::cli_tools::ToolsState;
use crate::daemon::HardwareState;
use crate::fonts::format_pt_size;
use crate::telemetry::{TelemetryHistory, TelemetrySnapshot};
use crate::ui::animation::{
    draw_divider, draw_scrollbar, draw_smooth_bar, format_rate_kbs, format_uptime, pulse_color,
    truncate_chars, SpringValue,
};
use crate::ui::effects::AmbientMode;
use crate::ui::header_art::HeaderLogoStyle;
use crate::ui::icons::{GlyphMode, IconSet};
use crate::ui::telemetry_graph::{render_telemetry_scope, TelemetryGraphProps};
use crate::ui::theme::{ThemePalette, UiDensity};
use crate::ui::widgets::{hint_spans, render_panel_block};

pub struct SystemViewProps<'a> {
    pub hardware: &'a HardwareState,
    pub telemetry: &'a TelemetrySnapshot,
    pub history: &'a TelemetryHistory,
    pub tools: &'a ToolsState,
    pub focused_panel: usize,
    pub action_idx: usize,
    pub cpu_anim: f32,
    pub mem_anim: f32,
    pub temp_anim: f32,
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
pub fn render_system_view(area: Rect, buf: &mut Buffer, props: &SystemViewProps<'_>) -> Vec<Rect> {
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
            1 => render_mem_net_panel(area, buf, props, true),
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
    render_mem_net_panel(top_cols[1], buf, props, props.focused_panel == 1);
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

fn render_mem_net_panel(area: Rect, buf: &mut Buffer, props: &SystemViewProps<'_>, focused: bool) {
    let title = format!("² {} Memory, Power Recorder & Net", props.icons.storage);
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
    if inner.height < 5 || inner.width < 18 {
        return;
    }

    let show_swap_bar = inner.height >= 10;
    let show_power_row = inner.height >= 8;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),                                  // RAM text
            Constraint::Length(1),                                  // RAM bar
            Constraint::Length(1),                                  // Swap + Uptime
            Constraint::Length(if show_swap_bar { 1 } else { 0 }),  // Swap bar
            Constraint::Length(if show_power_row { 1 } else { 0 }), // Power Flight Recorder
            Constraint::Length(1),                                  // Net stats
            Constraint::Min(2),                                     // Power + Net RX/TX sparklines
        ])
        .split(inner);

    let ram_line = Line::from(vec![
        Span::styled(" RAM  ", props.palette.dim_style()),
        Span::styled(
            format!(
                "{:.1} / {:.1} GiB ({:.0}%)",
                props.telemetry.mem_used_mb as f32 / 1024.0,
                props.telemetry.mem_total_mb as f32 / 1024.0,
                props.mem_anim
            ),
            Style::default()
                .fg(props.palette.primary)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    buf.set_line(chunks[0].x, chunks[0].y, &ram_line, chunks[0].width);

    let panel_bg = props.palette.panel_bg(focused, false);
    if chunks[1].width > 4 {
        draw_smooth_bar(
            buf,
            Rect::new(
                chunks[1].x + 1,
                chunks[1].y,
                chunks[1].width.saturating_sub(2),
                1,
            ),
            (props.mem_anim / 100.0).clamp(0.0, 1.0),
            props.palette.primary,
            props.palette.warning,
            props.palette.text_dim,
            panel_bg,
            None,
        );
    }

    let swap_line = Line::from(vec![
        Span::styled(" Swap ", props.palette.dim_style()),
        Span::styled(
            format!(
                "{:.1}/{:.1} GiB",
                props.telemetry.swap_used_mb as f32 / 1024.0,
                props.telemetry.swap_total_mb as f32 / 1024.0
            ),
            props.palette.text_style(),
        ),
        Span::styled("  Up ", props.palette.dim_style()),
        Span::styled(
            format_uptime(props.telemetry.uptime_secs),
            Style::default().fg(props.palette.accent),
        ),
    ]);
    buf.set_line(chunks[2].x, chunks[2].y, &swap_line, chunks[2].width);

    if show_swap_bar && chunks[3].width > 4 {
        let swap_ratio = if props.telemetry.swap_total_mb > 0 {
            (props.telemetry.swap_used_mb as f32 / props.telemetry.swap_total_mb as f32)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        draw_smooth_bar(
            buf,
            Rect::new(
                chunks[3].x + 1,
                chunks[3].y,
                chunks[3].width.saturating_sub(2),
                1,
            ),
            swap_ratio,
            props.palette.balanced,
            props.palette.accent,
            props.palette.text_dim,
            panel_bg,
            None,
        );
    }

    if show_power_row {
        let now_w = props.telemetry.battery.power_watts;
        let avg_w = props.history.avg_power_watts().unwrap_or(now_w);
        let eta = if !props.telemetry.battery.present {
            "AC".into()
        } else if props.telemetry.battery.ac_online {
            "Charging".into()
        } else if avg_w > 0.5 && props.telemetry.battery.energy_wh > 0.1 {
            let hrs = props.telemetry.battery.energy_wh / avg_w;
            let h = hrs.floor() as u32;
            let m = ((hrs - h as f32) * 60.0).round() as u32;
            format!("~{}h{:02}m", h, m)
        } else {
            "--".into()
        };
        let pwr_line = Line::from(vec![
            Span::styled(" PWR  ", props.palette.dim_style()),
            Span::styled(
                format!("{:.1}W", now_w),
                Style::default()
                    .fg(props.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" · avg {:.1}W · est {}", avg_w, eta),
                props.palette.dim_style(),
            ),
        ]);
        buf.set_line(chunks[4].x, chunks[4].y, &pwr_line, chunks[4].width);
    }

    let net_line = Line::from(vec![
        Span::styled(
            format!(
                " Net({}) ",
                if props.telemetry.net_iface.is_empty() {
                    "-"
                } else {
                    &props.telemetry.net_iface
                }
            ),
            props.palette.dim_style(),
        ),
        Span::styled("↓ ", Style::default().fg(props.palette.primary)),
        Span::styled(
            format_rate_kbs(props.telemetry.net_rx_kbs),
            props.palette.text_style(),
        ),
        Span::styled("  ↑ ", Style::default().fg(props.palette.secondary)),
        Span::styled(
            format_rate_kbs(props.telemetry.net_tx_kbs),
            props.palette.text_style(),
        ),
    ]);
    buf.set_line(chunks[5].x, chunks[5].y, &net_line, chunks[5].width);

    if chunks[6].height >= 2 {
        let pwr_data = TelemetryHistory::as_u64_sparkline(&props.history.power_w, 10.0);
        let rx_data = TelemetryHistory::as_u64_sparkline(&props.history.net_rx, 1.0);
        let tx_data = TelemetryHistory::as_u64_sparkline(&props.history.net_tx, 1.0);
        if chunks[6].height >= 6 && pwr_data.iter().any(|&v| v > 0) {
            let spark_rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Percentage(34),
                    Constraint::Percentage(33),
                    Constraint::Percentage(33),
                ])
                .split(chunks[6]);
            Sparkline::default()
                .block(
                    Block::default()
                        .title(Span::styled(
                            " Power Draw (0.1W) ",
                            props.palette.dim_style(),
                        ))
                        .borders(Borders::TOP)
                        .border_style(props.palette.divider_style()),
                )
                .data(&pwr_data)
                .style(Style::default().fg(props.palette.accent))
                .render(spark_rows[0], buf);
            Sparkline::default()
                .block(
                    Block::default()
                        .title(Span::styled(" RX Download ", props.palette.dim_style()))
                        .borders(Borders::TOP)
                        .border_style(props.palette.divider_style()),
                )
                .data(&rx_data)
                .style(Style::default().fg(props.palette.primary))
                .render(spark_rows[1], buf);
            Sparkline::default()
                .block(
                    Block::default()
                        .title(Span::styled(" TX Upload ", props.palette.dim_style()))
                        .borders(Borders::TOP)
                        .border_style(props.palette.divider_style()),
                )
                .data(&tx_data)
                .style(Style::default().fg(props.palette.secondary))
                .render(spark_rows[2], buf);
        } else {
            let spark_rows = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(chunks[6]);
            if spark_rows[0].height >= 2 {
                Sparkline::default()
                    .block(
                        Block::default()
                            .title(Span::styled(" RX Download ", props.palette.dim_style()))
                            .borders(Borders::TOP)
                            .border_style(props.palette.divider_style()),
                    )
                    .data(&rx_data)
                    .style(Style::default().fg(props.palette.primary))
                    .render(spark_rows[0], buf);
                Sparkline::default()
                    .block(
                        Block::default()
                            .title(Span::styled(" TX Upload ", props.palette.dim_style()))
                            .borders(Borders::TOP)
                            .border_style(props.palette.divider_style()),
                    )
                    .data(&tx_data)
                    .style(Style::default().fg(props.palette.secondary))
                    .render(spark_rows[1], buf);
            } else {
                Sparkline::default()
                    .data(&rx_data)
                    .style(Style::default().fg(props.palette.primary))
                    .render(spark_rows[0], buf);
                Sparkline::default()
                    .data(&tx_data)
                    .style(Style::default().fg(props.palette.secondary))
                    .render(spark_rows[1], buf);
            }
        }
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
