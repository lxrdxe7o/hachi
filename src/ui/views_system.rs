use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    symbols::Marker,
    text::{Line, Span},
    widgets::{
        canvas::{Canvas, Line as CanvasLine},
        Sparkline, Widget,
    },
};

use crate::cli_tools::ToolsState;
use crate::daemon::HardwareState;
use crate::telemetry::{TelemetryHistory, TelemetrySnapshot};
use crate::ui::animation::{
    draw_divider, draw_smooth_bar, format_rate_kbs, format_uptime, pulse_color, truncate_chars,
};
use crate::ui::theme::ThemePalette;
use crate::ui::widgets::render_panel_block;

pub struct SystemViewProps<'a> {
    pub hardware: &'a HardwareState,
    pub telemetry: &'a TelemetrySnapshot,
    pub history: &'a TelemetryHistory,
    pub tools: &'a ToolsState,
    pub focused_panel: usize,
    pub action_idx: usize,
    pub cpu_anim: f32,
    pub mem_anim: f32,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub palette: &'a ThemePalette,
}

pub const SYSTEM_ACTIONS: [(&str, &str); 7] = [
    ("bat_oneshot", "⚡ Battery One-Shot 100% Charge"),
    ("wifi_rescan", "󰖩 Rescan Wi-Fi Networks (nmcli)"),
    ("refresh_all", "󰑐 Refresh All Hardware & CLI Backends"),
    ("fx_cycle", "✿ Cycle Ambient Particle Shader"),
    ("theme_cycle", "󰏘 Cycle Visual Color Theme"),
    ("updates_check", "󰚰 Check Package Updates"),
    ("net_ping", "󰓅 Ping Test (LAN + WAN)"),
];

/// Render Tab 4 (System & Telemetry) as a 2x2 grid and return panel Rects.
pub fn render_system_view(area: Rect, buf: &mut Buffer, props: &SystemViewProps<'_>) -> Vec<Rect> {
    if area.width < 16 || area.height < 6 {
        return Vec::new();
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
    let bottom = Line::from(vec![
        Span::styled(" ━ CPU% ", Style::default().fg(props.palette.primary)),
        Span::styled(" ━ Temp°C ", Style::default().fg(props.palette.secondary)),
    ]);

    let inner = render_panel_block(
        buf,
        area,
        "¹ Live CPU & Thermal Telemetry",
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

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(4),
            Constraint::Length(3),
        ])
        .split(inner);

    let temp_txt = props
        .telemetry
        .cpu_temp_c
        .map(|t| format!("{:.0}°C", t))
        .unwrap_or_else(|| "--°C".into());
    let hdr = Line::from(vec![
        Span::styled(" Usage ", props.palette.dim_style()),
        Span::styled(
            format!("{:.1}%", props.cpu_anim),
            Style::default()
                .fg(props.palette.primary)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("   Pkg Temp ", props.palette.dim_style()),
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
                "   Load {:.2} {:.2} {:.2}",
                props.telemetry.load_avg.0, props.telemetry.load_avg.1, props.telemetry.load_avg.2
            ),
            props.palette.dim_style(),
        ),
    ]);
    buf.set_line(chunks[0].x, chunks[0].y, &hdr, chunks[0].width);

    let panel_bg = props.palette.panel_bg(focused, false);

    // High-res Braille line plot of CPU% + Temp°C
    let canvas_area = chunks[1];
    if canvas_area.height >= 3 && canvas_area.width >= 10 {
        let cpu_pts: Vec<f32> = props.history.cpu.iter().copied().collect();
        let temp_pts: Vec<f32> = props.history.temp.iter().copied().collect();
        let cpu_col = props.palette.primary;
        let temp_col = props.palette.secondary;

        Canvas::default()
            .background_color(panel_bg)
            .marker(Marker::Braille)
            .x_bounds([0.0, 90.0])
            .y_bounds([0.0, 100.0])
            .paint(move |ctx| {
                if cpu_pts.len() >= 2 {
                    let offset = 90.0 - cpu_pts.len() as f64;
                    for (i, w) in cpu_pts.windows(2).enumerate() {
                        ctx.draw(&CanvasLine {
                            x1: offset + i as f64,
                            y1: w[0].clamp(0.0, 100.0) as f64,
                            x2: offset + (i + 1) as f64,
                            y2: w[1].clamp(0.0, 100.0) as f64,
                            color: cpu_col,
                        });
                    }
                }
                if temp_pts.len() >= 2 {
                    let offset = 90.0 - temp_pts.len() as f64;
                    for (i, w) in temp_pts.windows(2).enumerate() {
                        ctx.draw(&CanvasLine {
                            x1: offset + i as f64,
                            y1: w[0].clamp(0.0, 100.0) as f64,
                            x2: offset + (i + 1) as f64,
                            y2: w[1].clamp(0.0, 100.0) as f64,
                            color: temp_col,
                        });
                    }
                }
            })
            .render(canvas_area, buf);
    }

    // Per-core mini bars (up to 16 cores in 2 columns)
    let cores_area = chunks[2];
    if !props.telemetry.per_core_pct.is_empty() && cores_area.height >= 2 {
        let max_cores = props.telemetry.per_core_pct.len().min(12);
        let cols = 4u16;
        let col_w = (cores_area.width / cols).max(6);
        for (i, &pct) in props
            .telemetry
            .per_core_pct
            .iter()
            .take(max_cores)
            .enumerate()
        {
            let row = (i as u16) / cols;
            let col = (i as u16) % cols;
            let y = cores_area.y + row;
            if y >= cores_area.bottom() {
                break;
            }
            let x = cores_area.x + col * col_w;
            let label = format!("C{:02} ", i);
            buf.set_string(x, y, &label, props.palette.dim_style());
            let bar_x = x + 4;
            let bar_w = col_w.saturating_sub(5);
            if bar_w >= 2 && bar_x + bar_w <= cores_area.right() {
                draw_smooth_bar(
                    buf,
                    Rect::new(bar_x, y, bar_w, 1),
                    (pct / 100.0).clamp(0.0, 1.0),
                    props.palette.primary,
                    props.palette.secondary,
                    props.palette.text_dim,
                    panel_bg,
                    None,
                );
            }
        }
    }
}

fn render_mem_net_panel(area: Rect, buf: &mut Buffer, props: &SystemViewProps<'_>, focused: bool) {
    let inner = render_panel_block(
        buf,
        area,
        "² Memory, Swap & Net I/O",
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

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // RAM text
            Constraint::Length(1), // RAM bar
            Constraint::Length(1), // Swap + Uptime
            Constraint::Length(1), // Net stats
            Constraint::Min(2),    // Net RX/TX sparklines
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
    buf.set_line(chunks[3].x, chunks[3].y, &net_line, chunks[3].width);

    if chunks[4].height >= 2 {
        let spark_rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(chunks[4]);
        let rx_data = TelemetryHistory::as_u64_sparkline(&props.history.net_rx, 1.0);
        let tx_data = TelemetryHistory::as_u64_sparkline(&props.history.net_tx, 1.0);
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

fn render_daemons_panel(area: Rect, buf: &mut Buffer, props: &SystemViewProps<'_>, focused: bool) {
    let inner = render_panel_block(
        buf,
        area,
        "³ Daemons & Host Info",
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
            let line = Line::from(vec![
                Span::styled("  ● ", Style::default().fg(dot_col)),
                Span::styled(
                    format!("{:<16}", truncate_chars(&svc.name, 16)),
                    props.palette.text_style(),
                ),
                Span::styled(format!(" [{}] ", scope), props.palette.dim_style()),
                Span::styled(
                    &svc.state_text,
                    Style::default().fg(if svc.active {
                        props.palette.success
                    } else {
                        props.palette.warning
                    }),
                ),
            ]);
            buf.set_line(inner.x, y, &line, inner.width);
        }
    }
}

fn render_actions_matrix_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &SystemViewProps<'_>,
    focused: bool,
) {
    let hint = focused.then(|| {
        Line::from(vec![
            Span::styled(" [↑↓]", props.palette.highlight_style()),
            Span::styled(" Select  ", props.palette.dim_style()),
            Span::styled("[Enter]", props.palette.highlight_style()),
            Span::styled(" Execute ", props.palette.dim_style()),
        ])
    });

    let inner = render_panel_block(
        buf,
        area,
        "⁴ CLI Matrix & Quick Utilities",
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
            let sym = if *present { "●" } else { "○" };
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

    // Actionable Quick Utilities
    let use_div = inner.height >= matrix_rows as u16 + SYSTEM_ACTIONS.len() as u16 + 2;
    let act_start = if use_div {
        draw_divider(buf, inner, inner.y + matrix_rows as u16, props.palette);
        inner.y + matrix_rows as u16 + 2
    } else {
        inner.y + matrix_rows as u16 + 1
    };
    if act_start < inner.bottom() {
        buf.set_string(
            inner.x + 1,
            act_start - 1,
            "Quick Actions:",
            props.palette.dim_style(),
        );
        let sel = props.action_idx.min(SYSTEM_ACTIONS.len().saturating_sub(1));
        for (i, (_id, label)) in SYSTEM_ACTIONS.iter().enumerate() {
            let y = act_start + i as u16;
            if y >= inner.bottom() {
                break;
            }
            let is_sel = i == sel;
            if is_sel && focused {
                buf.set_style(
                    Rect::new(inner.x, y, inner.width, 1),
                    Style::default().bg(props.palette.row_highlight_bg()),
                );
            }
            let line = Line::from(vec![
                Span::styled(
                    if is_sel && focused { " ▶ " } else { "   " },
                    props.palette.highlight_style(),
                ),
                Span::styled(
                    truncate_chars(label, inner.width.saturating_sub(4) as usize),
                    if is_sel {
                        props.palette.highlight_style()
                    } else {
                        props.palette.text_style()
                    },
                ),
            ]);
            buf.set_line(inner.x, y, &line, inner.width);
        }
    }
}
