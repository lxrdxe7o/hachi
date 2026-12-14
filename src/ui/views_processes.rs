use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    symbols::Marker,
    text::{Line, Span},
    widgets::{
        canvas::{Canvas, Line as CanvasLine},
        Block, BorderType, Borders, Clear, Paragraph, Widget,
    },
};

use crate::processes::{
    format_bytes, format_cpu_time, IoNiceClass, ProcessDetail, ProcessInfo, ProcessSnapshot,
    ProcessSortBy, ProcessViewOptions, VisibleProcessRow, COMMON_SIGNALS,
};
use crate::telemetry::TelemetrySnapshot;
use crate::ui::animation::{draw_smooth_bar, lerp_rgb, pulse_color, truncate_chars};
use crate::ui::icons::IconSet;
use crate::ui::theme::{dim_backdrop, ThemePalette};
use crate::ui::widgets::{hint_spans, render_panel_block};

/// Modal state local to the Processes tab
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ProcessModal {
    #[default]
    None,
    ConfirmSignal {
        pid: u32,
        name: String,
        signal: u8,
        signal_name: &'static str,
    },
    SignalPicker {
        pid: u32,
        name: String,
        selected: usize,
        custom_input: String,
    },
    PriorityEditor {
        pid: u32,
        name: String,
        nice: i32,
        ionice_class: IoNiceClass,
        ionice_level: u8,
        active_row: usize,
    },
}

/// Clickable hitboxes captured during Processes view rendering
#[derive(Debug, Clone, Default)]
pub struct ProcessHitboxes {
    pub col_rects: Vec<(ProcessSortBy, Rect)>,
    pub row_pids: Vec<(Rect, u32)>,
    pub table_area: Rect,
    pub detail_area: Rect,
    pub panel_rects: Vec<Rect>,
    pub visible_data_rows: usize,
}

pub struct ProcessesViewProps<'a> {
    pub snapshot: &'a ProcessSnapshot,
    pub visible_rows: &'a [VisibleProcessRow],
    pub options: &'a ProcessViewOptions,
    pub telemetry: &'a TelemetrySnapshot,
    pub selected_idx: usize,
    pub scroll_offset: usize,
    pub inspected_pid: Option<u32>,
    pub filter_editing: bool,
    pub paused: bool,
    pub follow_pid: bool,
    pub modal: &'a ProcessModal,
    pub cpu_anim: f32,
    pub mem_anim: f32,
    pub detail_cpu_anim: f32,
    pub detail_mem_anim: f32,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
}

/// Render the full btop-style Processes tab + any active process modal.
pub fn render_processes_view(
    area: Rect,
    buf: &mut Buffer,
    props: &ProcessesViewProps<'_>,
) -> ProcessHitboxes {
    let mut hitboxes = ProcessHitboxes::default();
    if area.width < 20 || area.height < 6 {
        return hitboxes;
    }

    let show_detail = props.inspected_pid.is_some()
        && props.snapshot.detail.as_ref().map(|d| d.pid) == props.inspected_pid
        && area.height >= 20;

    let ribbon_h = if area.height >= 10 { 3 } else { 2 };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(if show_detail {
            vec![
                Constraint::Length(ribbon_h),
                Constraint::Length(10),
                Constraint::Min(6),
            ]
        } else {
            vec![
                Constraint::Length(ribbon_h),
                Constraint::Length(0),
                Constraint::Min(5),
            ]
        })
        .split(area);

    render_ribbon(chunks[0], buf, props);

    if show_detail {
        hitboxes.detail_area = chunks[1];
        render_detail_inspector(chunks[1], buf, props);
        hitboxes.panel_rects.push(chunks[1]);
    }

    hitboxes.table_area = chunks[2];
    hitboxes.panel_rects.push(chunks[2]);
    render_process_table(chunks[2], buf, props, &mut hitboxes);

    // Render active modal on top of table/inspector
    match props.modal {
        ProcessModal::None => {}
        ProcessModal::ConfirmSignal {
            pid,
            name,
            signal,
            signal_name,
        } => render_confirm_signal_modal(
            area,
            buf,
            *pid,
            name,
            *signal,
            signal_name,
            props.palette,
            props.icons,
        ),
        ProcessModal::SignalPicker {
            pid,
            name,
            selected,
            custom_input,
        } => render_signal_picker_modal(
            area,
            buf,
            *pid,
            name,
            *selected,
            custom_input,
            props.phase_secs,
            props.reduced_motion,
            props.palette,
            props.icons,
        ),
        ProcessModal::PriorityEditor {
            pid,
            name,
            nice,
            ionice_class,
            ionice_level,
            active_row,
        } => render_priority_modal(
            area,
            buf,
            *pid,
            name,
            *nice,
            *ionice_class,
            *ionice_level,
            *active_row,
            props.palette,
            props.icons,
        ),
    }

    hitboxes
}

fn render_ribbon(area: Rect, buf: &mut Buffer, props: &ProcessesViewProps<'_>) {
    if area.height < 2 || area.width < 20 {
        return;
    }
    buf.set_style(area, Style::default().bg(props.palette.surface));

    let s = &props.snapshot.summary;
    let run_col = if props.reduced_motion {
        props.palette.success
    } else {
        pulse_color(
            props.palette.success,
            props.palette.primary,
            props.phase_secs,
            0.9,
        )
    };

    // Row 0: Process state counts + Pause/Follow/Filter status
    let mut left_spans = vec![
        Span::styled(
            format!(" {} Tasks ", props.icons.process),
            props.palette.title_style(),
        ),
        Span::styled(
            format!("{} ", s.total),
            props.palette.text_style().add_modifier(Modifier::BOLD),
        ),
        Span::styled("│ ", props.palette.dim_style()),
        Span::styled(
            format!("{} {} run ", props.icons.active_dot, s.running),
            Style::default().fg(run_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("{} {} slp ", props.icons.inactive_dot, s.sleeping),
            props.palette.dim_style(),
        ),
        Span::styled(format!("{} idl ", s.idle), props.palette.dim_style()),
    ];
    if s.zombie > 0 {
        left_spans.push(Span::styled(
            format!("☠ {} zmb ", s.zombie),
            Style::default()
                .fg(props.palette.danger)
                .add_modifier(Modifier::BOLD),
        ));
    }
    left_spans.push(Span::styled(
        format!(
            "│ Thr {} │ Load {:.2}",
            s.total_threads, props.telemetry.load_avg.0
        ),
        props.palette.dim_style(),
    ));
    buf.set_line(area.x, area.y, &Line::from(left_spans), area.width);

    // Right-aligned live badges: Filter + Follow + Pause
    let mut right_spans: Vec<Span<'_>> = Vec::new();
    if props.filter_editing || !props.options.filter.is_empty() {
        let cursor = if props.filter_editing
            && (props.reduced_motion || ((props.phase_secs * 2.5) as u32).is_multiple_of(2))
        {
            "▌"
        } else {
            ""
        };
        let f_bg = if props.filter_editing {
            props.palette.surface_elevated
        } else {
            props.palette.bg
        };
        let f_fg = if props.filter_editing {
            props.palette.secondary
        } else {
            props.palette.primary
        };
        right_spans.push(Span::styled(
            format!(
                " Filter: {}{} ({}) ",
                truncate_chars(&props.options.filter, 18),
                cursor,
                props.visible_rows.len()
            ),
            Style::default()
                .fg(f_fg)
                .bg(f_bg)
                .add_modifier(Modifier::BOLD),
        ));
        right_spans.push(Span::raw(" "));
    }
    if props.follow_pid {
        right_spans.push(Span::styled(
            format!(" {} FOLLOW ", props.icons.active_dot),
            props.palette.badge_style(props.palette.primary),
        ));
        right_spans.push(Span::raw(" "));
    }
    if props.paused {
        right_spans.push(Span::styled(
            " ⏸ PAUSED ",
            props.palette.badge_style(props.palette.warning),
        ));
    }

    if !right_spans.is_empty() {
        let rline = Line::from(right_spans);
        let rw = rline.width() as u16;
        if area.width > rw + 36 {
            let rx = area.right().saturating_sub(rw + 1);
            buf.set_line(rx, area.y, &rline, rw);
        }
    }

    // Row 1: Mini spring-animated CPU & RAM pressure bars + toggle pills
    if area.height >= 2 {
        let y = area.y + 1;
        let cpu_txt = format!(" CPU {:>4.1}% ", props.cpu_anim);
        buf.set_string(
            area.x,
            y,
            &cpu_txt,
            Style::default()
                .fg(props.palette.primary)
                .add_modifier(Modifier::BOLD),
        );
        let bar_w = 12u16.min(area.width / 8);
        if bar_w >= 4 {
            draw_smooth_bar(
                buf,
                Rect::new(area.x + cpu_txt.chars().count() as u16, y, bar_w, 1),
                (props.cpu_anim / 100.0).clamp(0.0, 1.0),
                props.palette.primary,
                props.palette.warning,
                props.palette.text_dim,
                props.palette.surface,
                None,
            );
        }

        let ram_x = area.x + cpu_txt.chars().count() as u16 + bar_w + 1;
        let mem_txt = format!(" RAM {:>4.1}% ", props.mem_anim);
        if ram_x + mem_txt.chars().count() as u16 + bar_w < area.right() {
            buf.set_string(
                ram_x,
                y,
                &mem_txt,
                Style::default()
                    .fg(props.palette.secondary)
                    .add_modifier(Modifier::BOLD),
            );
            if bar_w >= 4 {
                draw_smooth_bar(
                    buf,
                    Rect::new(ram_x + mem_txt.chars().count() as u16, y, bar_w, 1),
                    (props.mem_anim / 100.0).clamp(0.0, 1.0),
                    props.palette.balanced,
                    props.palette.secondary,
                    props.palette.text_dim,
                    props.palette.surface,
                    None,
                );
            }
        }

        let pills = Line::from(vec![
            pill_span("Tree", props.options.tree_mode, props.palette),
            Span::raw(" "),
            pill_span("Core", props.options.per_core_cpu, props.palette),
            Span::raw(" "),
            pill_span("Mem%", props.options.mem_as_percent, props.palette),
            Span::raw(" "),
            pill_span("Mine", props.options.user_only, props.palette),
            Span::raw(" "),
            Span::styled(
                format!(
                    "Sort:{}{}",
                    props.options.sort_by.label(),
                    if is_descending(props.options.sort_by, props.options.reverse) {
                        "▼"
                    } else {
                        "▲"
                    }
                ),
                Style::default()
                    .fg(props.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ),
        ]);
        let pw = pills.width() as u16;
        let min_x = ram_x + mem_txt.chars().count() as u16 + bar_w + 2;
        if area.right() > min_x + pw {
            let px = area.right().saturating_sub(pw + 1);
            buf.set_line(px, y, &pills, pw);
        }
    }

    // Row 2: Subtle divider rule
    if area.height >= 3 {
        let sep = "─".repeat(area.width as usize);
        buf.set_string(
            area.x,
            area.y + 2,
            sep,
            Style::default().fg(props.palette.border),
        );
    }
}

fn pill_span<'a>(label: &'a str, active: bool, palette: &ThemePalette) -> Span<'a> {
    if active {
        Span::styled(
            format!(" {} ", label),
            palette.inverted_pill_style(palette.primary),
        )
    } else {
        Span::styled(format!(" {} ", label), palette.dim_style())
    }
}

fn render_detail_inspector(area: Rect, buf: &mut Buffer, props: &ProcessesViewProps<'_>) {
    let Some(detail) = &props.snapshot.detail else {
        return;
    };
    let Some(proc_info) = props
        .snapshot
        .processes
        .iter()
        .find(|p| p.pid == detail.pid)
    else {
        return;
    };

    let title = format!(
        "{} Process Inspector · PID {} ({})",
        props.icons.inspector,
        proc_info.pid,
        truncate_chars(&proc_info.name, 22)
    );
    let bottom = hint_spans(
        &[
            ("t", "TERM"),
            ("K", "KILL"),
            ("s", "Signal"),
            ("n", "Nice/IO"),
            ("Enter/Esc", "Close"),
        ],
        props.palette,
    );

    let inner = render_panel_block(
        buf,
        area,
        &title,
        Some(bottom),
        true,
        false,
        props.phase_secs,
        props.reduced_motion,
        props.palette,
    );
    if inner.height < 4 || inner.width < 30 {
        return;
    }

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(44), Constraint::Percentage(56)])
        .split(inner);

    render_detail_charts(cols[0], buf, proc_info, detail, props);
    render_detail_metadata(cols[1], buf, proc_info, detail, props);
}

fn render_detail_charts(
    area: Rect,
    buf: &mut Buffer,
    proc_info: &ProcessInfo,
    detail: &ProcessDetail,
    props: &ProcessesViewProps<'_>,
) {
    if area.height < 4 || area.width < 12 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(2),
        ])
        .split(area);

    // Row 0: Spring-animated CPU gauge
    let cpu_lbl = format!(" CPU {:>5.1}% ", props.detail_cpu_anim);
    buf.set_string(
        chunks[0].x,
        chunks[0].y,
        &cpu_lbl,
        Style::default()
            .fg(props.palette.primary)
            .add_modifier(Modifier::BOLD),
    );
    let lw = cpu_lbl.chars().count() as u16;
    if chunks[0].width > lw + 4 {
        draw_smooth_bar(
            buf,
            Rect::new(chunks[0].x + lw, chunks[0].y, chunks[0].width - lw - 1, 1),
            (props.detail_cpu_anim / 100.0).clamp(0.0, 1.0),
            props.palette.primary,
            props.palette.danger,
            props.palette.text_dim,
            props.palette.surface_elevated,
            None,
        );
    }

    // Row 1: Spring-animated RSS gauge
    let mem_lbl = format!(" RSS {:>6} ", format_bytes(proc_info.mem_rss_bytes));
    buf.set_string(
        chunks[1].x,
        chunks[1].y,
        &mem_lbl,
        Style::default()
            .fg(props.palette.secondary)
            .add_modifier(Modifier::BOLD),
    );
    let mw = mem_lbl.chars().count() as u16;
    if chunks[1].width > mw + 4 {
        let mem_ratio = (props.detail_mem_anim / 100.0).clamp(0.0, 1.0);
        draw_smooth_bar(
            buf,
            Rect::new(chunks[1].x + mw, chunks[1].y, chunks[1].width - mw - 1, 1),
            mem_ratio,
            props.palette.balanced,
            props.palette.secondary,
            props.palette.text_dim,
            props.palette.surface_elevated,
            None,
        );
    }

    // Row 2: 60-sample Braille Canvas plotting Per-PID CPU% + Memory MB
    let canvas_area = chunks[2];
    if canvas_area.height >= 2 && canvas_area.width >= 10 {
        let cpu_pts: Vec<f32> = detail.cpu_history.iter().copied().collect();
        let mem_pts: Vec<f32> = detail.mem_mb_history.iter().copied().collect();
        let cpu_max = cpu_pts.iter().copied().fold(100.0f32, f32::max).max(10.0);
        let mem_max = mem_pts.iter().copied().fold(64.0f32, f32::max).max(1.0);

        let cpu_col = props.palette.primary;
        let mem_col = props.palette.secondary;
        let bg = props.palette.surface_elevated;

        Canvas::default()
            .background_color(bg)
            .marker(Marker::Braille)
            .x_bounds([0.0, 60.0])
            .y_bounds([0.0, 100.0])
            .paint(move |ctx| {
                if cpu_pts.len() >= 2 {
                    let offset = 60.0 - cpu_pts.len() as f64;
                    for (i, w) in cpu_pts.windows(2).enumerate() {
                        ctx.draw(&CanvasLine {
                            x1: offset + i as f64,
                            y1: ((w[0] / cpu_max) * 100.0).clamp(0.0, 100.0) as f64,
                            x2: offset + (i + 1) as f64,
                            y2: ((w[1] / cpu_max) * 100.0).clamp(0.0, 100.0) as f64,
                            color: cpu_col,
                        });
                    }
                }
                if mem_pts.len() >= 2 {
                    let offset = 60.0 - mem_pts.len() as f64;
                    for (i, w) in mem_pts.windows(2).enumerate() {
                        ctx.draw(&CanvasLine {
                            x1: offset + i as f64,
                            y1: ((w[0] / mem_max) * 95.0).clamp(0.0, 100.0) as f64,
                            x2: offset + (i + 1) as f64,
                            y2: ((w[1] / mem_max) * 95.0).clamp(0.0, 100.0) as f64,
                            color: mem_col,
                        });
                    }
                }
            })
            .render(canvas_area, buf);
    }
}

fn render_detail_metadata(
    area: Rect,
    buf: &mut Buffer,
    proc_info: &ProcessInfo,
    detail: &ProcessDetail,
    props: &ProcessesViewProps<'_>,
) {
    let (st_glyph, st_name, st_col) = state_meta(proc_info.state, props.palette);
    let fd_str = detail
        .fd_count
        .map(|n| n.to_string())
        .unwrap_or_else(|| "-".into());
    let oom_str = detail
        .oom_score
        .map(|n| n.to_string())
        .unwrap_or_else(|| "-".into());

    let io_line = match (
        proc_info.io_read_bps,
        proc_info.io_write_bps,
        proc_info.io_read_total,
        proc_info.io_write_total,
    ) {
        (Some(rb), Some(wb), Some(rt), Some(wt)) => Line::from(vec![
            Span::styled(" I/O   ", props.palette.dim_style()),
            Span::styled(
                format!("↓{}/s ({})  ", format_bytes(rb as u64), format_bytes(rt)),
                Style::default().fg(props.palette.primary),
            ),
            Span::styled(
                format!("↑{}/s ({})", format_bytes(wb as u64), format_bytes(wt)),
                Style::default().fg(props.palette.secondary),
            ),
        ]),
        _ => Line::from(vec![
            Span::styled(" I/O   ", props.palette.dim_style()),
            Span::styled("Restricted (/proc/<pid>/io)", props.palette.dim_style()),
        ]),
    };

    let lines = [
        Line::from(vec![
            Span::styled(" State ", props.palette.dim_style()),
            Span::styled(
                format!("{} {} ", st_glyph, st_name),
                Style::default().fg(st_col).add_modifier(Modifier::BOLD),
            ),
            Span::styled(" User ", props.palette.dim_style()),
            Span::styled(&proc_info.user, props.palette.text_style()),
            Span::styled("  Parent ", props.palette.dim_style()),
            Span::styled(
                format!("{} ({})", detail.parent_name, proc_info.ppid),
                props.palette.text_style(),
            ),
        ]),
        Line::from(vec![
            Span::styled(" Sched ", props.palette.dim_style()),
            Span::styled(
                format!("Nice {:+}  ", proc_info.nice),
                props.palette.text_style(),
            ),
            Span::styled(
                format!("Pri {}  ", proc_info.priority),
                props.palette.dim_style(),
            ),
            Span::styled(
                format!("Thr {}  ", proc_info.threads),
                props.palette.text_style(),
            ),
            Span::styled(format!("FDs {}  ", fd_str), props.palette.text_style()),
            Span::styled(
                format!("OOM {}", oom_str),
                Style::default().fg(props.palette.accent),
            ),
        ]),
        Line::from(vec![
            Span::styled(" Mem   ", props.palette.dim_style()),
            Span::styled(
                format!(
                    "RSS {} ({:.1}%)  ",
                    format_bytes(proc_info.mem_rss_bytes),
                    proc_info.mem_pct
                ),
                Style::default().fg(props.palette.secondary),
            ),
            Span::styled(
                format!(
                    "Anon {} File {} Shm {} Swap {} Virt {}",
                    format_bytes(detail.rss_anon_bytes),
                    format_bytes(detail.rss_file_bytes),
                    format_bytes(detail.rss_shmem_bytes),
                    format_bytes(proc_info.mem_swap_bytes),
                    format_bytes(proc_info.mem_vsize_bytes),
                ),
                props.palette.dim_style(),
            ),
        ]),
        io_line,
        Line::from(vec![
            Span::styled(" Time  ", props.palette.dim_style()),
            Span::styled(
                format!("{} CPU  ", format_cpu_time(proc_info.cpu_time_secs)),
                props.palette.text_style(),
            ),
            Span::styled(
                format!(
                    "CtxSw: {} vol / {} invol",
                    detail.voluntary_ctxt_switches, detail.nonvoluntary_ctxt_switches
                ),
                props.palette.dim_style(),
            ),
        ]),
        Line::from(vec![
            Span::styled(" CWD   ", props.palette.dim_style()),
            Span::styled(
                truncate_chars(&detail.cwd, area.width.saturating_sub(8) as usize),
                props.palette.text_style(),
            ),
        ]),
        Line::from(vec![
            Span::styled(" CMD   ", props.palette.dim_style()),
            Span::styled(
                truncate_chars(&proc_info.cmdline, area.width.saturating_sub(8) as usize),
                Style::default().fg(props.palette.primary),
            ),
        ]),
    ];

    for (idx, line) in lines.iter().enumerate() {
        let y = area.y + idx as u16;
        if y >= area.bottom() {
            break;
        }
        buf.set_line(area.x, y, line, area.width);
    }
}

fn render_process_table(
    area: Rect,
    buf: &mut Buffer,
    props: &ProcessesViewProps<'_>,
    hitboxes: &mut ProcessHitboxes,
) {
    let total_rows = props.visible_rows.len();
    let range_txt = if total_rows == 0 {
        "0 / 0".to_string()
    } else {
        let sel_display = props.selected_idx.min(total_rows - 1) + 1;
        format!("{}/{}", sel_display, total_rows)
    };

    let bottom_hints = Line::from(vec![
        Span::styled(
            format!(" {} ·", range_txt),
            Style::default().fg(props.palette.accent),
        ),
        Span::raw(" "),
        Span::styled("/", props.palette.keycap_style()),
        Span::styled(" Filter ", props.palette.dim_style()),
        Span::styled("e", props.palette.keycap_style()),
        Span::styled(" Tree ", props.palette.dim_style()),
        Span::styled("Enter", props.palette.keycap_style()),
        Span::styled(" Inspect ", props.palette.dim_style()),
        Span::styled("t/K/s", props.palette.keycap_style()),
        Span::styled(" Sig ", props.palette.dim_style()),
        Span::styled("n", props.palette.keycap_style()),
        Span::styled(" Nice ", props.palette.dim_style()),
        Span::styled("p", props.palette.keycap_style()),
        Span::styled(" Pause ", props.palette.dim_style()),
    ]);

    let title = if props.options.tree_mode {
        "⁵ Processes · Tree View"
    } else {
        "⁵ Processes · Live Table"
    };

    let inner = render_panel_block(
        buf,
        area,
        title,
        Some(bottom_hints),
        true,
        props.filter_editing,
        props.phase_secs,
        props.reduced_motion,
        props.palette,
    );

    if inner.height < 2 || inner.width < 24 {
        return;
    }

    let table_w = inner.width.saturating_sub(1); // Reserve 1 col for scrollbar track
    let show_cmd = table_w >= 86;
    let show_thr = table_w >= 68;
    let show_user = table_w >= 56;

    let pid_w = 7u16;
    let cpu_w = 16u16;
    let mem_w = 13u16;
    let thr_w = if show_thr { 5u16 } else { 0 };
    let user_w = if show_user { 9u16 } else { 0 };
    let fixed_w = 2 + pid_w + mem_w + cpu_w + thr_w + user_w;
    let rem_w = table_w.saturating_sub(fixed_w);

    let (prog_w, cmd_w) = if show_cmd {
        let p = (rem_w * 38 / 100).clamp(16, 28);
        let c = rem_w.saturating_sub(p);
        (p, c)
    } else {
        (rem_w.max(10), 0)
    };

    // 1) Column Headers
    let hdr_y = inner.y;
    let mut cx = inner.x + 2;
    let columns = [
        (ProcessSortBy::Pid, pid_w, "PID"),
        (ProcessSortBy::Program, prog_w, "Program"),
        (ProcessSortBy::Command, cmd_w, "Command"),
        (ProcessSortBy::Threads, thr_w, "Thr"),
        (ProcessSortBy::User, user_w, "User"),
        (ProcessSortBy::Memory, mem_w, "Mem"),
        (ProcessSortBy::Cpu, cpu_w, "CPU%"),
    ];

    for (sort_col, w, label) in columns {
        if w == 0 {
            continue;
        }
        let rect = Rect::new(cx, hdr_y, w, 1);
        hitboxes.col_rects.push((sort_col, rect));

        let is_active = props.options.sort_by == sort_col;
        let arrow = if is_active {
            if is_descending(sort_col, props.options.reverse) {
                "▼"
            } else {
                "▲"
            }
        } else {
            ""
        };

        let text = format!("{}{}", label, arrow);
        let style = if is_active {
            Style::default()
                .fg(props.palette.primary)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default()
                .fg(props.palette.text_dim)
                .add_modifier(Modifier::BOLD)
        };
        buf.set_string(cx, hdr_y, truncate_chars(&text, w as usize), style);
        cx += w;
    }

    // 2) Visible Rows
    let data_y = inner.y + 1;
    let data_rows = inner.height.saturating_sub(1) as usize;
    hitboxes.visible_data_rows = data_rows;
    if data_rows == 0 {
        return;
    }

    if total_rows == 0 {
        let msg = if props.options.filter.is_empty() {
            "Scanning /proc..."
        } else {
            "No processes match active filter (press [Del] or [f] to clear)"
        };
        buf.set_string(
            inner.x + 2,
            data_y,
            truncate_chars(msg, table_w.saturating_sub(2) as usize),
            props.palette.dim_style(),
        );
        return;
    }

    let scroll = props
        .scroll_offset
        .min(total_rows.saturating_sub(data_rows));

    for (row_offset, row) in props
        .visible_rows
        .iter()
        .skip(scroll)
        .take(data_rows)
        .enumerate()
    {
        let abs_idx = scroll + row_offset;
        let is_selected = abs_idx == props.selected_idx;
        let is_inspected = props.inspected_pid == Some(row.info.pid);
        let y = data_y + row_offset as u16;
        let row_rect = Rect::new(inner.x, y, table_w, 1);
        hitboxes.row_pids.push((row_rect, row.info.pid));

        let row_bg = if is_selected {
            props.palette.row_highlight_bg()
        } else if is_inspected && matches!(props.palette.surface, Color::Rgb(..)) {
            lerp_rgb(props.palette.surface, props.palette.primary, 0.14)
        } else if abs_idx % 2 == 1 && matches!(props.palette.surface, Color::Rgb(..)) {
            lerp_rgb(props.palette.surface, props.palette.bg, 0.25)
        } else {
            props.palette.surface
        };
        buf.set_style(row_rect, Style::default().bg(row_bg));

        // Cursor & state dot
        let (st_glyph, _, st_col) = state_meta(row.info.state, props.palette);
        let cursor_glyph = if is_selected {
            if props.follow_pid {
                "◉"
            } else {
                "▶"
            }
        } else {
            " "
        };
        buf.set_string(
            inner.x,
            y,
            cursor_glyph,
            Style::default()
                .fg(props.palette.primary)
                .bg(row_bg)
                .add_modifier(Modifier::BOLD),
        );
        buf.set_string(
            inner.x + 1,
            y,
            st_glyph,
            Style::default().fg(st_col).bg(row_bg),
        );

        let mut x = inner.x + 2;

        // PID
        let pid_str = format!("{:<w$}", row.info.pid, w = pid_w as usize);
        buf.set_string(
            x,
            y,
            truncate_chars(&pid_str, pid_w as usize),
            Style::default()
                .fg(if is_selected {
                    props.palette.primary
                } else {
                    props.palette.text_dim
                })
                .bg(row_bg),
        );
        x += pid_w;

        // Program (with tree prefix + collapse chevron)
        let collapse_glyph = if row.has_children {
            if row.is_collapsed {
                "▸ "
            } else {
                "▾ "
            }
        } else {
            ""
        };
        let prog_display = format!("{}{}{}", row.tree_prefix, collapse_glyph, row.info.name);
        let prog_clipped = truncate_chars(&prog_display, prog_w.saturating_sub(1) as usize);
        buf.set_string(
            x,
            y,
            prog_clipped,
            Style::default()
                .fg(if is_selected {
                    props.palette.primary
                } else {
                    props.palette.text
                })
                .bg(row_bg)
                .add_modifier(if is_selected || row.has_children {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        );
        x += prog_w;

        // Command
        if cmd_w > 0 {
            let cmd_clipped = truncate_chars(&row.info.cmdline, cmd_w.saturating_sub(1) as usize);
            buf.set_string(
                x,
                y,
                cmd_clipped,
                Style::default().fg(props.palette.text_dim).bg(row_bg),
            );
            x += cmd_w;
        }

        // Threads
        if thr_w > 0 {
            let thr_str = format!("{:>3}  ", row.info.threads.min(999));
            buf.set_string(
                x,
                y,
                &thr_str,
                Style::default().fg(props.palette.text_dim).bg(row_bg),
            );
            x += thr_w;
        }

        // User
        if user_w > 0 {
            let u_str = truncate_chars(&row.info.user, user_w.saturating_sub(1) as usize);
            let u_col = if row.info.user == "root" {
                props.palette.warning
            } else if row.info.user == props.snapshot.summary.current_user {
                props.palette.primary
            } else {
                props.palette.text_dim
            };
            buf.set_string(x, y, u_str, Style::default().fg(u_col).bg(row_bg));
            x += user_w;
        }

        // Memory (micro-bar + formatted value)
        let mem_val = if props.options.mem_as_percent {
            format!("{:>5.1}%", row.display_mem_pct)
        } else {
            format!("{:>6}", format_bytes(row.display_mem_bytes))
        };
        let mem_bar_w = mem_w.saturating_sub(7);
        if mem_bar_w >= 3 {
            let m_ratio = (row.display_mem_pct / 40.0).clamp(0.0, 1.0);
            draw_smooth_bar(
                buf,
                Rect::new(x, y, mem_bar_w, 1),
                m_ratio,
                props.palette.balanced,
                props.palette.secondary,
                props.palette.text_dim,
                row_bg,
                None,
            );
            buf.set_string(
                x + mem_bar_w,
                y,
                format!(" {}", mem_val),
                Style::default().fg(props.palette.text).bg(row_bg),
            );
        } else {
            buf.set_string(
                x,
                y,
                &mem_val,
                Style::default().fg(props.palette.text).bg(row_bg),
            );
        }
        x += mem_w;

        // CPU% (smooth heat-colored fractional bar + numeric %)
        let cpu_txt = format!("{:>5.1}%", row.display_cpu.min(9999.9));
        let cpu_heat = (row.display_cpu / 100.0).clamp(0.0, 1.0);
        let cpu_col = heat_color(cpu_heat, props.palette);
        let cpu_bar_w = cpu_w.saturating_sub(7);
        if cpu_bar_w >= 3 {
            draw_smooth_bar(
                buf,
                Rect::new(x, y, cpu_bar_w, 1),
                cpu_heat,
                props.palette.primary,
                cpu_col,
                props.palette.text_dim,
                row_bg,
                None,
            );
            buf.set_string(
                x + cpu_bar_w,
                y,
                format!(" {}", cpu_txt),
                Style::default()
                    .fg(cpu_col)
                    .bg(row_bg)
                    .add_modifier(if row.display_cpu >= 15.0 {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            );
        } else {
            buf.set_string(x, y, &cpu_txt, Style::default().fg(cpu_col).bg(row_bg));
        }
        if is_selected && props.palette.no_color {
            buf.set_style(row_rect, props.palette.row_highlight_style());
        }
    }

    // 3) Right-edge vertical scrollbar
    let sb_x = inner.right().saturating_sub(1);
    let thumb_h = ((data_rows * data_rows) / total_rows.max(1))
        .max(1)
        .min(data_rows);
    let max_scroll = total_rows.saturating_sub(data_rows).max(1);
    let thumb_start = (scroll * data_rows.saturating_sub(thumb_h)) / max_scroll;
    for r in 0..data_rows {
        let y = data_y + r as u16;
        let is_thumb = r >= thumb_start && r < thumb_start + thumb_h;
        let (sym, col) = if is_thumb {
            ("┃", props.palette.primary)
        } else {
            ("│", props.palette.border)
        };
        if let Some(cell) = buf.cell_mut((sb_x, y)) {
            cell.set_symbol(sym).set_style(Style::default().fg(col));
        }
    }
}

fn is_descending(sort_by: ProcessSortBy, reverse: bool) -> bool {
    if reverse {
        !sort_by.default_descending()
    } else {
        sort_by.default_descending()
    }
}

fn state_meta(state: char, palette: &ThemePalette) -> (&'static str, &'static str, Color) {
    match state {
        'R' => ("●", "Running", palette.success),
        'D' => ("◆", "DiskSleep", palette.warning),
        'T' | 't' => ("■", "Stopped", palette.secondary),
        'Z' => ("☠", "Zombie", palette.danger),
        'I' => ("·", "Idle", palette.text_dim),
        _ => ("○", "Sleeping", palette.text_dim),
    }
}

fn heat_color(ratio: f32, palette: &ThemePalette) -> Color {
    let t = ratio.clamp(0.0, 1.0);
    if t < 0.35 {
        lerp_rgb(palette.primary, palette.accent, t / 0.35)
    } else if t < 0.70 {
        lerp_rgb(palette.accent, palette.warning, (t - 0.35) / 0.35)
    } else {
        lerp_rgb(palette.warning, palette.danger, (t - 0.70) / 0.30)
    }
}

// =============================================================================
// Process Action Modals (Confirm Signal / Signal Picker / Priority Editor)
// =============================================================================

fn centered_modal_rect(w_pct: u16, h_pct: u16, min_w: u16, min_h: u16, area: Rect) -> Rect {
    let target_w = ((area.width as u32 * w_pct as u32) / 100) as u16;
    let target_h = ((area.height as u32 * h_pct as u32) / 100) as u16;
    let w = target_w.max(min_w).min(area.width);
    let h = target_h.max(min_h).min(area.height);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

#[allow(clippy::too_many_arguments)]
fn render_confirm_signal_modal(
    screen: Rect,
    buf: &mut Buffer,
    pid: u32,
    name: &str,
    signal: u8,
    signal_name: &'static str,
    palette: &ThemePalette,
    icons: &IconSet,
) {
    let area = centered_modal_rect(48, 30, 34, 8, screen);
    if area.width < 20 || area.height < 6 {
        return;
    }
    dim_backdrop(buf, *buf.area(), palette);
    Clear.render(area, buf);
    buf.set_style(area, Style::default().bg(palette.surface_elevated));

    let border_col = if signal == 9 {
        palette.danger
    } else {
        palette.warning
    };
    let block = Block::default()
        .title(Span::styled(
            format!(" {} Confirm {} ({}) ", icons.warn, signal_name, signal),
            Style::default().fg(border_col).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_col))
        .style(Style::default().bg(palette.surface_elevated));
    let inner = block.inner(area);
    block.render(area, buf);

    let lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("  Target PID: ", palette.dim_style()),
            Span::styled(
                format!("{} ({})", pid, truncate_chars(name, 22)),
                palette.text_style().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("  Signal:     ", palette.dim_style()),
            Span::styled(
                format!("{} (-{})", signal_name, signal),
                Style::default().fg(border_col).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("  [Enter / y]", palette.highlight_style()),
            Span::styled(" Send Signal   ", palette.text_style()),
            Span::styled("[Esc / n]", Style::default().fg(palette.danger)),
            Span::styled(" Cancel", palette.dim_style()),
        ]),
    ];

    Paragraph::new(lines)
        .alignment(Alignment::Left)
        .render(inner, buf);
}

#[allow(clippy::too_many_arguments)]
fn render_signal_picker_modal(
    screen: Rect,
    buf: &mut Buffer,
    pid: u32,
    name: &str,
    selected: usize,
    custom_input: &str,
    phase_secs: f32,
    reduced_motion: bool,
    palette: &ThemePalette,
    icons: &IconSet,
) {
    let area = centered_modal_rect(58, 64, 38, 13, screen);
    if area.width < 26 || area.height < 8 {
        return;
    }
    dim_backdrop(buf, *buf.area(), palette);
    Clear.render(area, buf);
    buf.set_style(area, Style::default().bg(palette.surface_elevated));

    let block = Block::default()
        .title(Span::styled(
            format!(
                " {} Send Signal · PID {} ({}) ",
                icons.signal,
                pid,
                truncate_chars(name, 16)
            ),
            palette.title_style(),
        ))
        .title_bottom(
            hint_spans(
                &[
                    ("↑↓", "Pick"),
                    ("0-9", "Custom#"),
                    ("Enter", "Send"),
                    ("Esc", "Cancel"),
                ],
                palette,
            )
            .right_aligned(),
        )
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(palette.secondary))
        .style(Style::default().bg(palette.surface_elevated));
    let inner = block.inner(area);
    block.render(area, buf);

    if inner.height < 4 || inner.width < 20 {
        return;
    }

    let cursor = if reduced_motion || ((phase_secs * 2.0) as u32).is_multiple_of(2) {
        "▌"
    } else {
        " "
    };
    let custom_line = Line::from(vec![
        Span::styled(" Custom signal #: ", palette.dim_style()),
        Span::styled(
            if custom_input.is_empty() {
                format!("(type 1-64){}", cursor)
            } else {
                format!("{}{}", custom_input, cursor)
            },
            Style::default()
                .fg(palette.accent)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    buf.set_line(inner.x, inner.y, &custom_line, inner.width);
    buf.set_string(
        inner.x,
        inner.y + 1,
        "─".repeat(inner.width as usize),
        palette.divider_style(),
    );

    let list_y = inner.y + 2;
    let max_rows = inner.bottom().saturating_sub(list_y) as usize;
    let sel = selected.min(COMMON_SIGNALS.len().saturating_sub(1));
    let scroll = sel.saturating_sub(max_rows.saturating_sub(1));

    for (row_idx, sig) in COMMON_SIGNALS
        .iter()
        .skip(scroll)
        .take(max_rows)
        .enumerate()
    {
        let abs = scroll + row_idx;
        let is_sel = abs == sel && custom_input.is_empty();
        let y = list_y + row_idx as u16;
        if is_sel {
            buf.set_style(
                Rect::new(inner.x, y, inner.width, 1),
                palette.row_highlight_style(),
            );
        }
        let sev_col = match sig.num {
            9 | 6 | 3 => palette.danger,
            15 | 2 => palette.warning,
            19 | 18 => palette.secondary,
            _ => palette.primary,
        };
        let line = Line::from(vec![
            Span::styled(
                if is_sel { " ▶ " } else { "   " },
                palette.highlight_style(),
            ),
            Span::styled(
                format!("{:>2} ", sig.num),
                Style::default()
                    .fg(palette.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{:<8}", sig.name),
                Style::default().fg(sev_col).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {:<8} ", sig.severity),
                Style::default().fg(sev_col),
            ),
            Span::styled(sig.desc, palette.dim_style()),
        ]);
        buf.set_line(inner.x, y, &line, inner.width);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_priority_modal(
    screen: Rect,
    buf: &mut Buffer,
    pid: u32,
    name: &str,
    nice: i32,
    ionice_class: IoNiceClass,
    ionice_level: u8,
    active_row: usize,
    palette: &ThemePalette,
    icons: &IconSet,
) {
    let area = centered_modal_rect(56, 42, 38, 11, screen);
    if area.width < 26 || area.height < 8 {
        return;
    }
    dim_backdrop(buf, *buf.area(), palette);
    Clear.render(area, buf);
    buf.set_style(area, Style::default().bg(palette.surface_elevated));

    let block = Block::default()
        .title(Span::styled(
            format!(
                " {} Priority & I/O · PID {} ({}) ",
                icons.power,
                pid,
                truncate_chars(name, 16)
            ),
            palette.title_style(),
        ))
        .title_bottom(
            hint_spans(
                &[
                    ("↑↓", "Row"),
                    ("←→", "Adjust"),
                    ("Enter", "Apply"),
                    ("Esc", "Close"),
                ],
                palette,
            )
            .right_aligned(),
        )
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(palette.primary))
        .style(Style::default().bg(palette.surface_elevated));
    let inner = block.inner(area);
    block.render(area, buf);

    if inner.height < 6 || inner.width < 20 {
        return;
    }

    // Row 0: Nice (-20..=19)
    let nice_sel = active_row == 0;
    let nice_line = Line::from(vec![
        Span::styled(
            if nice_sel { " ▶ " } else { "   " },
            palette.highlight_style(),
        ),
        Span::styled("CPU Nice Value: ", palette.text_style()),
        Span::styled(
            format!("{:+}", nice),
            Style::default()
                .fg(if nice < 0 {
                    palette.warning
                } else if nice > 0 {
                    palette.primary
                } else {
                    palette.success
                })
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("  (-20 high .. +19 low)", palette.dim_style()),
    ]);
    buf.set_line(inner.x, inner.y + 1, &nice_line, inner.width);

    if inner.width > 8 {
        let ratio = ((nice + 20) as f32 / 39.0).clamp(0.0, 1.0);
        draw_smooth_bar(
            buf,
            Rect::new(inner.x + 3, inner.y + 2, inner.width.saturating_sub(6), 1),
            ratio,
            palette.warning,
            palette.primary,
            palette.text_dim,
            palette.surface_elevated,
            None,
        );
    }

    // Row 1: IONice Class
    let cls_sel = active_row == 1;
    let cls_line = Line::from(vec![
        Span::styled(
            if cls_sel { " ▶ " } else { "   " },
            palette.highlight_style(),
        ),
        Span::styled("I/O Class:      ", palette.text_style()),
        Span::styled(
            format!("< {} >", ionice_class.label()),
            Style::default()
                .fg(palette.secondary)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    buf.set_line(inner.x, inner.y + 4, &cls_line, inner.width);

    // Row 2: IONice Priority Level (0..=7)
    let lvl_sel = active_row == 2;
    let lvl_line = Line::from(vec![
        Span::styled(
            if lvl_sel { " ▶ " } else { "   " },
            palette.highlight_style(),
        ),
        Span::styled("I/O Level:      ", palette.text_style()),
        Span::styled(
            if ionice_class == IoNiceClass::Idle {
                "N/A (Idle)".into()
            } else {
                format!("< {} / 7 >", ionice_level)
            },
            Style::default()
                .fg(palette.accent)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    buf.set_line(inner.x, inner.y + 5, &lvl_line, inner.width);
}
