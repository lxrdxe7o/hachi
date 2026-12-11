use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::cli_tools::ToolsState;
use crate::daemon::HardwareState;
use crate::telemetry::TelemetrySnapshot;
use crate::ui::animation::{
    draw_divider, draw_scrollbar, draw_smooth_bar, rotor_glyph, truncate_chars,
};
use crate::ui::icons::{GlyphMode, IconSet};
use crate::ui::theme::ThemePalette;
use crate::ui::widgets::{hint_spans, render_panel_block};

pub struct HardwareViewProps<'a> {
    pub hardware: &'a HardwareState,
    pub telemetry: &'a TelemetrySnapshot,
    pub tools: &'a ToolsState,
    pub focused_panel: usize,
    pub light_row: usize,
    pub gpu_idx: usize,
    pub tuned_idx: usize,
    pub sensor_scroll: usize,
    pub display_bright_anim: f32,
    pub kbd_bright_anim: f32,
    pub cpu_freq_anim: f32,
    pub phase_secs: f32,
    pub rotor_angle: f32,
    pub reduced_motion: bool,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
}

/// Render Tab 2 (Hardware) as a 2x2 grid and return the 4 panel Rects for mouse hitboxes.
pub fn render_hardware_view(
    area: Rect,
    buf: &mut Buffer,
    props: &HardwareViewProps<'_>,
) -> Vec<Rect> {
    if area.width < 12 || area.height < 6 {
        return Vec::new();
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(46), Constraint::Percentage(54)])
        .spacing(if area.height >= 16 { 1 } else { 0 })
        .split(area);

    let top_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .spacing(if area.width >= 60 { 1 } else { 0 })
        .split(rows[0]);

    let bot_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .spacing(if area.width >= 60 { 1 } else { 0 })
        .split(rows[1]);

    render_illumination_panel(top_cols[0], buf, props, props.focused_panel == 0);
    render_gpu_panel(top_cols[1], buf, props, props.focused_panel == 1);
    render_tuned_cpu_panel(bot_cols[0], buf, props, props.focused_panel == 2);
    render_sensors_panel(bot_cols[1], buf, props, props.focused_panel == 3);

    vec![top_cols[0], top_cols[1], bot_cols[0], bot_cols[1]]
}

fn render_illumination_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &HardwareViewProps<'_>,
    focused: bool,
) {
    let hint = focused.then(|| hint_spans(&[("↑↓", "Select"), ("←/→", "Adjust")], props.palette));

    let title = format!("¹ {} Illumination & Backlight", props.icons.display);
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
    if inner.height < 4 || inner.width < 16 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .split(inner);

    let panel_bg = props.palette.panel_bg(focused, false);
    let disp_pct = props
        .hardware
        .display_brightness
        .or(props.telemetry.backlight_pct)
        .unwrap_or(50);
    let sel_disp = props.light_row == 0;
    if sel_disp && focused {
        buf.set_style(
            chunks[0],
            Style::default().bg(props.palette.row_highlight_bg()),
        );
    }

    let disp_label = Line::from(vec![
        Span::styled(
            if sel_disp && focused {
                format!(" {} ", props.icons.cursor)
            } else {
                "   ".into()
            },
            props.palette.highlight_style(),
        ),
        Span::styled(
            format!("{} Display Backlight", props.icons.display),
            if sel_disp {
                props.palette.text_style().add_modifier(Modifier::BOLD)
            } else {
                props.palette.dim_style()
            },
        ),
        Span::styled(
            format!("  {}%", disp_pct),
            Style::default()
                .fg(props.palette.primary)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    buf.set_line(chunks[0].x, chunks[0].y, &disp_label, chunks[0].width);

    if chunks[1].width > 6 {
        let bar_rect = Rect::new(
            chunks[1].x + 3,
            chunks[1].y,
            chunks[1].width.saturating_sub(5),
            1,
        );
        draw_smooth_bar(
            buf,
            bar_rect,
            (props.display_bright_anim / 100.0).clamp(0.0, 1.0),
            props.palette.primary,
            props.palette.accent,
            props.palette.text_dim,
            panel_bg,
            None,
        );
    }

    // Keyboard backlight
    let kbd_max = props.hardware.kbd_max_brightness.max(1);
    let kbd_lvl = props
        .telemetry
        .kbd_backlight_level
        .unwrap_or(props.hardware.kbd_brightness)
        .min(kbd_max);
    let kbd_label_txt = match (kbd_lvl, kbd_max) {
        (0, _) => "OFF",
        (1, 3) => "LOW (1/3)",
        (2, 3) => "MED (2/3)",
        (3, 3) => "HIGH (3/3)",
        (v, m) => {
            let _ = (v, m);
            "CUSTOM"
        }
    };
    let sel_kbd = props.light_row == 1;
    if sel_kbd && focused {
        buf.set_style(
            chunks[3],
            Style::default().bg(props.palette.row_highlight_bg()),
        );
    }

    let step_filled = if props.icons.mode == GlyphMode::Ascii {
        "##"
    } else {
        "██"
    };
    let step_empty = if props.icons.mode == GlyphMode::Ascii {
        "--"
    } else {
        "░░"
    };
    let mut kbd_spans = vec![
        Span::styled(
            if sel_kbd && focused {
                format!(" {} ", props.icons.cursor)
            } else {
                "   ".into()
            },
            props.palette.highlight_style(),
        ),
        Span::styled(
            format!("{} Keyboard Backlight", props.icons.keyboard),
            if sel_kbd {
                props.palette.text_style().add_modifier(Modifier::BOLD)
            } else {
                props.palette.dim_style()
            },
        ),
        Span::styled(
            format!("  {} ({}/{})", kbd_label_txt, kbd_lvl, kbd_max),
            Style::default()
                .fg(props.palette.accent)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if chunks[3].width >= 48 && kbd_max <= 6 {
        kbd_spans.push(Span::raw("  "));
        for s in 1..=kbd_max {
            if s > 1 {
                kbd_spans.push(Span::raw(" "));
            }
            if s <= kbd_lvl {
                kbd_spans.push(Span::styled(
                    step_filled,
                    Style::default().fg(props.palette.accent),
                ));
            } else {
                kbd_spans.push(Span::styled(step_empty, props.palette.dim_style()));
            }
        }
    }
    let kbd_line = Line::from(kbd_spans);
    buf.set_line(chunks[3].x, chunks[3].y, &kbd_line, chunks[3].width);

    if chunks[4].width > 6 {
        let step_ratio = (props.kbd_bright_anim / kbd_max as f32).clamp(0.0, 1.0);
        let bar_rect = Rect::new(
            chunks[4].x + 3,
            chunks[4].y,
            chunks[4].width.saturating_sub(5),
            1,
        );
        draw_smooth_bar(
            buf,
            bar_rect,
            step_ratio,
            props.palette.secondary,
            props.palette.accent,
            props.palette.text_dim,
            panel_bg,
            None,
        );
    }

    if chunks[5].height >= 1 {
        let src_note = Line::from(vec![
            Span::styled("   Backends: ", props.palette.dim_style()),
            Span::styled("asusd Backlight", props.palette.text_style()),
            Span::styled(" · ", props.palette.dim_style()),
            Span::styled("UPower KbdBacklight", props.palette.text_style()),
        ]);
        buf.set_line(chunks[5].x, chunks[5].y, &src_note, chunks[5].width);
    }
}

fn render_gpu_panel(area: Rect, buf: &mut Buffer, props: &HardwareViewProps<'_>, focused: bool) {
    let hint = focused.then(|| hint_spans(&[("Enter", "Switch GPU Mode")], props.palette));

    let title = format!("² {} GPU & Graphics (supergfxctl)", props.icons.gpu);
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

    let gpu = &props.tools.gpu;
    let max_w = inner.width.saturating_sub(2) as usize;
    let lines_top = [
        Line::from(vec![
            Span::styled(" Adapter  ", props.palette.dim_style()),
            Span::styled(
                truncate_chars(&props.telemetry.gpu_name, max_w.saturating_sub(10)),
                props.palette.text_style().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled(" Mode     ", props.palette.dim_style()),
            Span::styled(
                if gpu.current_mode.is_empty() {
                    "Unknown"
                } else {
                    &gpu.current_mode
                },
                Style::default()
                    .fg(props.palette.primary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  Status: ", props.palette.dim_style()),
            Span::styled(
                truncate_chars(&gpu.power_status, max_w.saturating_sub(26)),
                Style::default().fg(if gpu.has_dgpu {
                    props.palette.success
                } else {
                    props.palette.accent
                }),
            ),
        ]),
    ];

    for (idx, line) in lines_top.iter().enumerate() {
        let y = inner.y + idx as u16;
        if y < inner.bottom() {
            buf.set_line(inner.x, y, line, inner.width);
        }
    }

    let (hdr_y, list_y) = if inner.height >= 7 {
        draw_divider(buf, inner, inner.y + 2, props.palette);
        (inner.y + 3, inner.y + 4)
    } else {
        (inner.y + 2, inner.y + 3)
    };
    if list_y < inner.bottom() {
        buf.set_line(
            inner.x,
            hdr_y,
            &Line::from(Span::styled(" Supported Modes:", props.palette.dim_style())),
            inner.width,
        );

        if gpu.supported_modes.is_empty() {
            buf.set_string(
                inner.x + 2,
                list_y,
                "No switchable modes reported",
                props.palette.dim_style(),
            );
        } else {
            let sel = props
                .gpu_idx
                .min(gpu.supported_modes.len().saturating_sub(1));
            for (i, mode) in gpu.supported_modes.iter().enumerate() {
                let y = list_y + i as u16;
                if y >= inner.bottom() {
                    break;
                }
                let is_active = mode.eq_ignore_ascii_case(&gpu.current_mode);
                let is_sel = i == sel;
                if is_sel && focused {
                    buf.set_style(
                        Rect::new(inner.x, y, inner.width, 1),
                        Style::default().bg(props.palette.row_highlight_bg()),
                    );
                }
                let line = Line::from(vec![
                    Span::styled(
                        if is_sel && focused {
                            format!(" {} ", props.icons.cursor)
                        } else {
                            "   ".into()
                        },
                        props.palette.highlight_style(),
                    ),
                    Span::styled(
                        format!(
                            "{} ",
                            if is_active {
                                props.icons.active_dot
                            } else {
                                props.icons.inactive_dot
                            }
                        ),
                        Style::default().fg(if is_active {
                            props.palette.success
                        } else {
                            props.palette.text_dim
                        }),
                    ),
                    Span::styled(
                        mode,
                        if is_active || is_sel {
                            props.palette.text_style().add_modifier(Modifier::BOLD)
                        } else {
                            props.palette.dim_style()
                        },
                    ),
                ]);
                buf.set_line(inner.x, y, &line, inner.width);
            }
        }
    }
}

fn render_tuned_cpu_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &HardwareViewProps<'_>,
    focused: bool,
) {
    let hint =
        focused.then(|| hint_spans(&[("↑↓", "Select"), ("Enter", "Apply Tuned")], props.palette));

    let title = format!("³ {} CPU Scaling & tuned-adm", props.icons.cpu);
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

    let max_mhz = props.telemetry.cpu_max_freq_mhz.max(1);
    let cur_mhz = props.telemetry.cpu_freq_mhz;
    let freq_ratio = (props.cpu_freq_anim / max_mhz as f32).clamp(0.0, 1.0);

    let line0 = Line::from(vec![
        Span::styled(" Clock ", props.palette.dim_style()),
        Span::styled(
            format!("{} / {} MHz", cur_mhz, max_mhz),
            Style::default()
                .fg(props.palette.primary)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("  Gov: ", props.palette.dim_style()),
        Span::styled(
            &props.telemetry.cpu_governor,
            Style::default().fg(props.palette.accent),
        ),
    ]);
    buf.set_line(inner.x, inner.y, &line0, inner.width);

    let panel_bg = props.palette.panel_bg(focused, false);
    if inner.height >= 2 && inner.width > 4 {
        let bar_rect = Rect::new(inner.x + 1, inner.y + 1, inner.width.saturating_sub(2), 1);
        draw_smooth_bar(
            buf,
            bar_rect,
            freq_ratio,
            props.palette.balanced,
            props.palette.secondary,
            props.palette.text_dim,
            panel_bg,
            None,
        );
    }

    if inner.height >= 3 {
        let epp_line = Line::from(vec![
            Span::styled(" EPP: ", props.palette.dim_style()),
            Span::styled(&props.telemetry.cpu_epp, props.palette.text_style()),
            Span::styled("  Active Tuned: ", props.palette.dim_style()),
            Span::styled(
                truncate_chars(&props.tools.tuned.active_profile, 18),
                Style::default()
                    .fg(props.palette.success)
                    .add_modifier(Modifier::BOLD),
            ),
        ]);
        buf.set_line(inner.x, inner.y + 2, &epp_line, inner.width);
    }

    if inner.height >= 7 {
        draw_divider(buf, inner, inner.y + 3, props.palette);
    }

    let list_y = inner.y + 4;
    if list_y < inner.bottom() {
        let profiles = &props.tools.tuned.available_profiles;
        if profiles.is_empty() {
            buf.set_string(
                inner.x + 2,
                list_y,
                "tuned-adm unavailable",
                props.palette.dim_style(),
            );
            return;
        }
        let max_rows = inner.bottom().saturating_sub(list_y) as usize;
        let sel = props.tuned_idx.min(profiles.len().saturating_sub(1));
        let scroll = sel.saturating_sub(max_rows.saturating_sub(1));
        let has_sb = profiles.len() > max_rows;
        let row_w = inner.width.saturating_sub(if has_sb { 1 } else { 0 });

        for (row_idx, prof) in profiles.iter().skip(scroll).take(max_rows).enumerate() {
            let abs = scroll + row_idx;
            let is_sel = abs == sel;
            let is_active = prof == &props.tools.tuned.active_profile;
            let y = list_y + row_idx as u16;

            if is_sel && focused {
                buf.set_style(
                    Rect::new(inner.x, y, row_w, 1),
                    Style::default().bg(props.palette.row_highlight_bg()),
                );
            }

            let line = Line::from(vec![
                Span::styled(
                    if is_sel && focused {
                        format!(" {} ", props.icons.cursor)
                    } else {
                        "   ".into()
                    },
                    props.palette.highlight_style(),
                ),
                Span::styled(
                    format!(
                        "{} ",
                        if is_active {
                            props.icons.active_dot
                        } else {
                            props.icons.inactive_dot
                        }
                    ),
                    Style::default().fg(if is_active {
                        props.palette.success
                    } else {
                        props.palette.text_dim
                    }),
                ),
                Span::styled(
                    truncate_chars(prof, row_w.saturating_sub(7) as usize),
                    if is_active || is_sel {
                        props.palette.text_style().add_modifier(Modifier::BOLD)
                    } else {
                        props.palette.dim_style()
                    },
                ),
            ]);
            buf.set_line(inner.x, y, &line, row_w);
        }

        if has_sb {
            draw_scrollbar(
                buf,
                Rect::new(inner.x, list_y, inner.width, max_rows as u16),
                profiles.len(),
                max_rows,
                scroll,
                props.palette,
            );
        }
    }
}

fn render_sensors_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &HardwareViewProps<'_>,
    focused: bool,
) {
    let rotor = if props.reduced_motion {
        props.icons.active_dot
    } else {
        rotor_glyph(props.rotor_angle)
    };
    let mut bottom_spans = vec![Span::styled(
        format!(" {} {} RPM ", rotor, props.telemetry.primary_fan_rpm),
        Style::default()
            .fg(props.palette.primary)
            .add_modifier(Modifier::BOLD),
    )];
    if focused {
        bottom_spans.push(Span::styled("↑↓", props.palette.keycap_style()));
        bottom_spans.push(Span::styled(" Scroll ", props.palette.dim_style()));
    }
    let bottom = Line::from(bottom_spans);

    let title = format!("⁴ {} Thermal & Fan Sensor Matrix", props.icons.sensor);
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
    if inner.height < 2 || inner.width < 18 {
        return;
    }

    let temps = &props.telemetry.temps;
    if temps.is_empty() {
        buf.set_string(
            inner.x + 2,
            inner.y,
            "No hwmon temperature sensors detected",
            props.palette.dim_style(),
        );
        return;
    }

    let panel_bg = props.palette.panel_bg(focused, false);
    let max_rows = inner.height as usize;
    let max_scroll = temps.len().saturating_sub(max_rows);
    let scroll = props.sensor_scroll.min(max_scroll);
    let has_sb = temps.len() > max_rows;
    let content_right = inner.right().saturating_sub(if has_sb { 1 } else { 0 });

    for (row_idx, sensor) in temps.iter().skip(scroll).take(max_rows).enumerate() {
        let y = inner.y + row_idx as u16;
        let t_col = props.palette.temp_color(sensor.celsius);
        let label = format!("{}/{}", sensor.source, sensor.label);
        let label_w = (inner.width / 2).min(24) as usize;

        let name_str = format!(" {:<w$}", truncate_chars(&label, label_w), w = label_w);
        let val_str = format!("{:>5.1}°C ", sensor.celsius);
        buf.set_string(inner.x, y, &name_str, props.palette.text_style());

        let val_x = inner.x + label_w as u16 + 2;
        if val_x + 8 < content_right {
            buf.set_string(
                val_x,
                y,
                &val_str,
                Style::default().fg(t_col).add_modifier(Modifier::BOLD),
            );
            let bar_x = val_x + 9;
            let bar_w = content_right.saturating_sub(bar_x + 1);
            if bar_w >= 4 {
                let ratio = ((sensor.celsius - 20.0) / 80.0).clamp(0.0, 1.0);
                draw_smooth_bar(
                    buf,
                    Rect::new(bar_x, y, bar_w, 1),
                    ratio,
                    props.palette.primary,
                    t_col,
                    props.palette.text_dim,
                    panel_bg,
                    None,
                );
            }
        }
    }
    if has_sb {
        draw_scrollbar(buf, inner, temps.len(), max_rows, scroll, props.palette);
    }
}
