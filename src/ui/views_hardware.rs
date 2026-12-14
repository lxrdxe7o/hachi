use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::cli_tools::ToolsState;
use crate::daemon::{format_rgb_hex, HardwareState};
use crate::telemetry::TelemetrySnapshot;
use crate::ui::animation::{
    draw_divider, draw_scrollbar, draw_smooth_bar, rotor_glyph, truncate_chars,
};
use crate::ui::chassis::{ChassisBlueprint, ChassisNode};
use crate::ui::icons::IconSet;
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
    pub show_chassis: bool,
    pub chassis_node: ChassisNode,
    pub zoomed_panel: Option<usize>,
    pub display_bright_anim: f32,
    pub kbd_bright_anim: f32,
    pub cpu_freq_anim: f32,
    pub phase_secs: f32,
    pub rotor_angle: f32,
    pub reduced_motion: bool,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
}

/// Render Tab 2 (Hardware) as a 2x2 grid (or zoomed panel) and return the 4 panel Rects.
pub fn render_hardware_view(
    area: Rect,
    buf: &mut Buffer,
    props: &HardwareViewProps<'_>,
    sensor_mode_chip: &mut Rect,
) -> Vec<Rect> {
    *sensor_mode_chip = Rect::ZERO;
    if area.width < 12 || area.height < 6 {
        return Vec::new();
    }

    if let Some(zoomed) = props.zoomed_panel {
        let mut rects = vec![Rect::ZERO; 4];
        if zoomed < 4 {
            rects[zoomed] = area;
        }
        match zoomed {
            0 => render_illumination_panel(area, buf, props, true),
            1 => render_gpu_panel(area, buf, props, true),
            2 => render_tuned_cpu_panel(area, buf, props, true),
            3 => render_sensor_or_chassis_panel(area, buf, props, true, sensor_mode_chip),
            _ => {}
        }
        return rects;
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
    render_sensor_or_chassis_panel(
        bot_cols[1],
        buf,
        props,
        props.focused_panel == 3,
        sensor_mode_chip,
    );

    vec![top_cols[0], top_cols[1], bot_cols[0], bot_cols[1]]
}

fn render_sensor_or_chassis_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &HardwareViewProps<'_>,
    focused: bool,
    sensor_mode_chip: &mut Rect,
) {
    if props.show_chassis {
        ChassisBlueprint {
            hardware: props.hardware,
            telemetry: props.telemetry,
            tools: props.tools,
            selected: props.chassis_node,
            focused,
            zoomed: props.zoomed_panel == Some(3),
            panel_num: "⁴",
            toggle_label: "Sensors",
            phase_secs: props.phase_secs,
            rotor_angle: props.rotor_angle,
            reduced_motion: props.reduced_motion,
            palette: props.palette,
            icons: props.icons,
        }
        .render_with_hitbox(area, buf, sensor_mode_chip);
    } else {
        render_sensors_panel(area, buf, props, focused, sensor_mode_chip);
    }
}

fn render_illumination_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &HardwareViewProps<'_>,
    focused: bool,
) {
    let hint = focused.then(|| {
        hint_spans(
            &[
                ("↑↓", "Row"),
                ("←/→", "Adj"),
                ("Enter", "Toggle"),
                ("c", "Color"),
            ],
            props.palette,
        )
    });

    let title = format!("¹ {} Illumination & Aura Studio", props.icons.display);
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

    let panel_bg = props.palette.panel_bg(focused, false);
    let disp_pct = props
        .hardware
        .display_brightness
        .or(props.telemetry.backlight_pct)
        .unwrap_or(50);
    let kbd_max = props.hardware.kbd_max_brightness.max(1);
    let kbd_lvl = props
        .telemetry
        .kbd_backlight_level
        .unwrap_or(props.hardware.kbd_brightness)
        .min(kbd_max);
    let kbd_label_txt = match (kbd_lvl, kbd_max) {
        (0, _) => "OFF",
        (1, 3) => "LOW",
        (2, 3) => "MED",
        (3, 3) => "HIGH",
        _ => "CUSTOM",
    };

    let aura = &props.hardware.aura;
    let arm = &props.hardware.armoury;
    let show_bars = inner.height >= 9;

    // Selectable rows (0..=5) mapped cleanly so compact heights scroll to active row
    let sel = props.light_row.min(5);
    let mut y = inner.y;
    let cursor_span = |row: usize| -> Span<'static> {
        if sel == row && focused {
            Span::styled(
                format!(" {} ", props.icons.cursor),
                props.palette.highlight_style(),
            )
        } else {
            Span::styled("   ", props.palette.highlight_style())
        }
    };
    let label_style = |row: usize| -> Style {
        if sel == row {
            props.palette.text_style().add_modifier(Modifier::BOLD)
        } else {
            props.palette.dim_style()
        }
    };

    // Always keep row 0..=1 visible unless tiny height forces skipping top rows
    let start_row = if inner.height >= 7 {
        0
    } else {
        sel.saturating_sub(inner.height.saturating_sub(2) as usize)
    };

    if start_row == 0 && y < inner.bottom() {
        if sel == 0 && focused {
            buf.set_style(
                Rect::new(inner.x, y, inner.width, 1),
                props.palette.row_highlight_style(),
            );
        }
        let line = Line::from(vec![
            cursor_span(0),
            Span::styled(
                format!("{} Display     ", props.icons.display),
                label_style(0),
            ),
            Span::styled(
                format!("{}%", disp_pct),
                Style::default()
                    .fg(props.palette.primary)
                    .add_modifier(Modifier::BOLD),
            ),
        ]);
        buf.set_line(inner.x, y, &line, inner.width);
        y += 1;
        if show_bars && y < inner.bottom() && inner.width > 6 {
            draw_smooth_bar(
                buf,
                Rect::new(inner.x + 3, y, inner.width.saturating_sub(5), 1),
                (props.display_bright_anim / 100.0).clamp(0.0, 1.0),
                props.palette.primary,
                props.palette.accent,
                props.palette.text_dim,
                panel_bg,
                None,
            );
            y += 1;
        }
    }

    if start_row <= 1 && y < inner.bottom() {
        if sel == 1 && focused {
            buf.set_style(
                Rect::new(inner.x, y, inner.width, 1),
                props.palette.row_highlight_style(),
            );
        }
        let line = Line::from(vec![
            cursor_span(1),
            Span::styled(
                format!("{} Keyboard    ", props.icons.keyboard),
                label_style(1),
            ),
            Span::styled(
                format!("{} ({}/{})", kbd_label_txt, kbd_lvl, kbd_max),
                Style::default()
                    .fg(props.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ),
        ]);
        buf.set_line(inner.x, y, &line, inner.width);
        y += 1;
        if show_bars && y < inner.bottom() && inner.width > 6 {
            draw_smooth_bar(
                buf,
                Rect::new(inner.x + 3, y, inner.width.saturating_sub(5), 1),
                (props.kbd_bright_anim / kbd_max as f32).clamp(0.0, 1.0),
                props.palette.secondary,
                props.palette.accent,
                props.palette.text_dim,
                panel_bg,
                None,
            );
            y += 1;
        }
    }

    if inner.height >= 10 && y < inner.bottom() {
        draw_divider(buf, inner, y, props.palette);
        y += 1;
    }

    if start_row <= 2 && y < inner.bottom() {
        if sel == 2 && focused {
            buf.set_style(
                Rect::new(inner.x, y, inner.width, 1),
                props.palette.row_highlight_style(),
            );
        }
        let swatch_col = ratatui::style::Color::Rgb(aura.color1.0, aura.color1.1, aura.color1.2);
        let aura_spans = if aura.supported {
            vec![
                cursor_span(2),
                Span::styled("Aura RGB    ", label_style(2)),
                Span::styled("██ ", Style::default().fg(swatch_col)),
                Span::styled(
                    format!("{} · {} ", aura.mode.label(), aura.speed.as_cli()),
                    Style::default().fg(props.palette.primary),
                ),
                Span::styled(
                    format!(" {} ", aura.link_mode.label()),
                    props.palette.badge_style(props.palette.secondary),
                ),
                Span::styled(
                    format!(" #{}", format_rgb_hex(aura.color1)),
                    props.palette.dim_style(),
                ),
            ]
        } else {
            vec![
                cursor_span(2),
                Span::styled("Aura RGB    ", label_style(2)),
                Span::styled("N/A (asusd Aura unavailable)", props.palette.dim_style()),
            ]
        };
        buf.set_line(inner.x, y, &Line::from(aura_spans), inner.width);
        y += 1;
    }

    if start_row <= 3 && y < inner.bottom() {
        if sel == 3 && focused {
            buf.set_style(
                Rect::new(inner.x, y, inner.width, 1),
                props.palette.row_highlight_style(),
            );
        }
        let tdp_txt = match (arm.ppt_pl1_spl, arm.ppt_pl2_sppt) {
            (Some(s1), Some(s2)) => format!("SPL {}W / SPPT {}W", s1, s2),
            (Some(s1), None) => format!("SPL {}W", s1),
            _ => "Armoury TDP N/A".into(),
        };
        let line = Line::from(vec![
            cursor_span(3),
            Span::styled("Armoury TDP ", label_style(3)),
            Span::styled(
                tdp_txt,
                if arm.ppt_pl1_spl.is_some() {
                    Style::default()
                        .fg(props.palette.accent)
                        .add_modifier(Modifier::BOLD)
                } else {
                    props.palette.dim_style()
                },
            ),
        ]);
        buf.set_line(inner.x, y, &line, inner.width);
        y += 1;
    }

    if start_row <= 4 && y < inner.bottom() {
        if sel == 4 && focused {
            buf.set_style(
                Rect::new(inner.x, y, inner.width, 1),
                props.palette.row_highlight_style(),
            );
        }
        let od = match arm.panel_overdrive {
            Some(true) => "OD:ON",
            Some(false) => "OD:OFF",
            None => "OD:N/A",
        };
        let mini = match arm.mini_led_mode {
            Some(true) => "MiniLED:ON",
            Some(false) => "MiniLED:OFF",
            None => "MiniLED:N/A",
        };
        let line = Line::from(vec![
            cursor_span(4),
            Span::styled("Panel/Optics", label_style(4)),
            Span::styled(format!(" {} · {}", od, mini), props.palette.text_style()),
        ]);
        buf.set_line(inner.x, y, &line, inner.width);
        y += 1;
    }

    if start_row <= 5 && y < inner.bottom() {
        if sel == 5 && focused {
            buf.set_style(
                Rect::new(inner.x, y, inner.width, 1),
                props.palette.row_highlight_style(),
            );
        }
        let slash_txt = if arm.slash_supported {
            format!(
                "{} · {} ({})",
                if arm.slash_enabled { "ON" } else { "OFF" },
                if arm.slash_mode.is_empty() {
                    "Static"
                } else {
                    &arm.slash_mode
                },
                arm.slash_brightness
            )
        } else {
            "Unavailable on board".into()
        };
        let line = Line::from(vec![
            cursor_span(5),
            Span::styled("Slash LED   ", label_style(5)),
            Span::styled(
                slash_txt,
                if arm.slash_enabled {
                    Style::default().fg(props.palette.success)
                } else {
                    props.palette.dim_style()
                },
            ),
        ]);
        buf.set_line(inner.x, y, &line, inner.width);
    }
}

fn render_gpu_panel(area: Rect, buf: &mut Buffer, props: &HardwareViewProps<'_>, focused: bool) {
    let hint = focused.then(|| {
        hint_spans(
            &[("Enter", "Mode/Inspect"), ("k/K", "Kill Culprit")],
            props.palette,
        )
    });

    let title = format!("² {} GPU & dGPU Wake Killer", props.icons.gpu);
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
    let mut y = inner.y;

    let l0 = Line::from(vec![
        Span::styled(" Adapter  ", props.palette.dim_style()),
        Span::styled(
            truncate_chars(&props.telemetry.gpu_name, max_w.saturating_sub(10)),
            props.palette.text_style().add_modifier(Modifier::BOLD),
        ),
    ]);
    buf.set_line(inner.x, y, &l0, inner.width);
    y += 1;

    if y < inner.bottom() {
        let l1 = Line::from(vec![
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
        ]);
        buf.set_line(inner.x, y, &l1, inner.width);
        y += 1;
    }

    if gpu.dgpu.present && y < inner.bottom() {
        let t_s = gpu
            .dgpu
            .temp_c
            .map(|t| format!("{:.0}°C", t))
            .unwrap_or_else(|| "--".into());
        let u_s = gpu
            .dgpu
            .util_pct
            .map(|u| format!("{}%", u))
            .unwrap_or_else(|| "--".into());
        let p_s = gpu
            .dgpu
            .power_w
            .map(|w| format!("{:.1}W", w))
            .unwrap_or_else(|| "--".into());
        let vram_s = if gpu.dgpu.vram_total_mb > 0 {
            format!("{}/{}M", gpu.dgpu.vram_used_mb, gpu.dgpu.vram_total_mb)
        } else {
            "VRAM --".into()
        };
        let d_line = Line::from(vec![
            Span::styled(" dGPU     ", props.palette.dim_style()),
            Span::styled(
                truncate_chars(
                    &format!("{} · {} · {} · {}", t_s, u_s, p_s, vram_s),
                    max_w.saturating_sub(10),
                ),
                Style::default().fg(props.palette.secondary),
            ),
        ]);
        buf.set_line(inner.x, y, &d_line, inner.width);
        y += 1;
    }

    if inner.height >= 7 && y < inner.bottom() {
        draw_divider(buf, inner, y, props.palette);
        y += 1;
    }

    let modes_len = gpu.supported_modes.len();
    let culprits_len = gpu.dgpu.wake_culprits.len();
    let total_items = modes_len + culprits_len;
    let sel = props.gpu_idx.min(total_items.saturating_sub(1));

    if y < inner.bottom() {
        buf.set_line(
            inner.x,
            y,
            &Line::from(Span::styled(" Supported Modes:", props.palette.dim_style())),
            inner.width,
        );
        y += 1;
    }

    if modes_len == 0 && y < inner.bottom() {
        buf.set_string(
            inner.x + 2,
            y,
            "No switchable modes reported",
            props.palette.dim_style(),
        );
        y += 1;
    } else {
        for (i, mode) in gpu.supported_modes.iter().enumerate() {
            if y >= inner.bottom() {
                break;
            }
            let is_active = mode.eq_ignore_ascii_case(&gpu.current_mode);
            let is_sel = i == sel;
            if is_sel && focused {
                buf.set_style(
                    Rect::new(inner.x, y, inner.width, 1),
                    props.palette.row_highlight_style(),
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
            y += 1;
        }
    }

    if y < inner.bottom() && (gpu.dgpu.present || !gpu.dgpu.wake_culprits.is_empty()) {
        buf.set_line(
            inner.x,
            y,
            &Line::from(vec![
                Span::styled(" Who Woke dGPU? ", props.palette.dim_style()),
                Span::styled(
                    format!("({})", culprits_len),
                    Style::default().fg(if culprits_len > 0 {
                        props.palette.warning
                    } else {
                        props.palette.success
                    }),
                ),
            ]),
            inner.width,
        );
        y += 1;

        if culprits_len == 0 && y < inner.bottom() {
            buf.set_string(
                inner.x + 3,
                y,
                "None — dGPU runtime suspended",
                props.palette.dim_style(),
            );
        } else {
            for (i, proc_item) in gpu.dgpu.wake_culprits.iter().enumerate() {
                if y >= inner.bottom() {
                    break;
                }
                let abs_idx = modes_len + i;
                let is_sel = abs_idx == sel;
                if is_sel && focused {
                    buf.set_style(
                        Rect::new(inner.x, y, inner.width, 1),
                        props.palette.row_highlight_style(),
                    );
                }
                let txt = format!(
                    "PID {} {} ({}M · {})",
                    proc_item.pid, proc_item.name, proc_item.vram_mb, proc_item.reason
                );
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
                        truncate_chars(&txt, max_w.saturating_sub(4)),
                        if is_sel {
                            Style::default()
                                .fg(props.palette.warning)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            props.palette.text_style()
                        },
                    ),
                ]);
                buf.set_line(inner.x, y, &line, inner.width);
                y += 1;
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
                    props.palette.row_highlight_style(),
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
    sensor_mode_chip: &mut Rect,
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
        bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
        bottom_spans.push(Span::styled(" Chassis ", props.palette.dim_style()));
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

    let list_area = if inner.height >= 4 {
        let chip_txt = " v Chassis ";
        let chip_w = chip_txt.chars().count() as u16;
        if inner.width > chip_w + 14 {
            let chip_x = inner.right().saturating_sub(chip_w + 1);
            buf.set_string(chip_x, inner.y, chip_txt, props.palette.muted_badge_style());
            *sensor_mode_chip = Rect::new(chip_x, inner.y, chip_w, 1);
        }
        buf.set_string(
            inner.x + 1,
            inner.y,
            format!(
                "{} Live hwmon channels ({})",
                rotor,
                props.telemetry.temps.len()
            ),
            props.palette.dim_style(),
        );
        Rect::new(
            inner.x,
            inner.y + 1,
            inner.width,
            inner.height.saturating_sub(1),
        )
    } else {
        inner
    };

    let temps = &props.telemetry.temps;
    if temps.is_empty() {
        buf.set_string(
            list_area.x + 2,
            list_area.y,
            "No hwmon temperature sensors detected",
            props.palette.dim_style(),
        );
        return;
    }

    let panel_bg = props.palette.panel_bg(focused, false);
    let max_rows = list_area.height as usize;
    let max_scroll = temps.len().saturating_sub(max_rows);
    let scroll = props.sensor_scroll.min(max_scroll);
    let has_sb = temps.len() > max_rows;
    let content_right = list_area.right().saturating_sub(if has_sb { 1 } else { 0 });

    for (row_idx, sensor) in temps.iter().skip(scroll).take(max_rows).enumerate() {
        let y = list_area.y + row_idx as u16;
        let t_col = props.palette.temp_color(sensor.celsius);
        let label = format!("{}/{}", sensor.source, sensor.label);
        let label_w = (list_area.width / 2).min(24) as usize;

        let name_str = format!(" {:<w$}", truncate_chars(&label, label_w), w = label_w);
        let val_str = format!("{:>5.1}°C ", sensor.celsius);
        buf.set_string(list_area.x, y, &name_str, props.palette.text_style());

        let val_x = list_area.x + label_w as u16 + 2;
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
        draw_scrollbar(buf, list_area, temps.len(), max_rows, scroll, props.palette);
    }
}
