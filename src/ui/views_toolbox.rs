use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::telemetry::{mount_source_to_block_dev, TelemetryHistory, TelemetrySnapshot};
use crate::toolbox::{NetDiagState, PingResult, ToolboxState};
use crate::ui::animation::{
    draw_divider, draw_scrollbar, format_bytes_compact, format_rate_compact, pulse_color,
    truncate_chars,
};
use crate::ui::icons::{GlyphMode, IconSet};
use crate::ui::storage_graph::{
    draw_storage_capacity_bar, format_iops_compact, render_storage_visualizer, sorted_disk_indices,
    StorageBarProps, StorageScopeMode, StorageSortMode, StorageVizProps,
};
use crate::ui::theme::ThemePalette;
use crate::ui::widgets::{hint_spans, render_panel_block};

/// Clickable hitboxes exposed by Tab 6 (Toolbox).
#[derive(Debug, Clone, Default)]
pub struct ToolboxHitboxes {
    pub storage_mode_chip_rect: Rect,
    pub storage_sub_chip_rect: Rect,
    pub storage_dev_chip_rect: Rect,
    pub storage_sort_chip_rect: Rect,
    pub storage_refresh_chip_rect: Rect,
    pub storage_row_rects: Vec<(Rect, usize)>,
}

pub struct ToolboxViewProps<'a> {
    pub state: &'a ToolboxState,
    pub telemetry: &'a TelemetrySnapshot,
    pub history: &'a TelemetryHistory,
    pub focused_panel: usize,
    pub scroll: [usize; 4],
    pub zoomed_panel: Option<usize>,
    pub updates_checking: bool,
    pub ping_running: bool,
    pub disk_read_anim: f32,
    pub disk_write_anim: f32,
    pub telemetry_pulse_age: f32,
    pub scrub_offset: Option<usize>,
    pub storage_mode: StorageScopeMode,
    pub storage_log_scale: bool,
    pub storage_sort: StorageSortMode,
    pub storage_session_read_bytes: u64,
    pub storage_session_write_bytes: u64,
    pub storage_peak_read_kbs: f32,
    pub storage_peak_write_kbs: f32,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub glyph_mode: GlyphMode,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
}

/// Render Tab 6 (Toolbox) as a 2x2 diagnostics grid (or zoomed panel) and return panel Rects.
pub fn render_toolbox_view(
    area: Rect,
    buf: &mut Buffer,
    props: &ToolboxViewProps<'_>,
    hitboxes: &mut ToolboxHitboxes,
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
            0 => render_sysinfo_panel(area, buf, props, true),
            1 => render_storage_panel(area, buf, props, true, hitboxes),
            2 => render_health_panel(area, buf, props, true),
            3 => render_net_panel(area, buf, props, true),
            _ => {}
        }
        return rects;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .spacing(if area.height >= 16 { 1 } else { 0 })
        .split(area);

    let col_gap = if area.width >= 60 { 1 } else { 0 };
    let top_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .spacing(col_gap)
        .split(rows[0]);

    let bot_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .spacing(col_gap)
        .split(rows[1]);

    render_sysinfo_panel(top_cols[0], buf, props, props.focused_panel == 0);
    render_storage_panel(top_cols[1], buf, props, props.focused_panel == 1, hitboxes);
    render_health_panel(bot_cols[0], buf, props, props.focused_panel == 2);
    render_net_panel(bot_cols[1], buf, props, props.focused_panel == 3);

    vec![top_cols[0], top_cols[1], bot_cols[0], bot_cols[1]]
}

fn render_sysinfo_panel(area: Rect, buf: &mut Buffer, props: &ToolboxViewProps<'_>, focused: bool) {
    let hint = focused.then(|| hint_spans(&[("Enter", "Re-run"), ("u", "Updates")], props.palette));

    let title = if props.state.sysinfo.source == "fallback" {
        format!(
            "¹ {} System Info · fastfetch (fallback)",
            props.icons.toolbox
        )
    } else {
        format!("¹ {} System Info · fastfetch", props.icons.toolbox)
    };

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
    if inner.height < 3 || inner.width < 16 {
        return;
    }

    let show_div = inner.height >= 5;
    let footer_h: u16 = if show_div { 2 } else { 1 };
    let info_area = Rect::new(
        inner.x,
        inner.y,
        inner.width,
        inner.height.saturating_sub(footer_h),
    );
    let updates_y = inner.bottom().saturating_sub(1);

    let sys = &props.state.sysinfo;
    let logo_w = sys
        .logo
        .iter()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(0) as u16;

    let rows_area = if !sys.logo.is_empty() && info_area.width >= logo_w + 34 {
        let col_w = logo_w + 2;
        for (i, line) in sys.logo.iter().enumerate() {
            let y = info_area.y + i as u16;
            if y >= info_area.bottom() {
                break;
            }
            buf.set_string(
                info_area.x + 1,
                y,
                truncate_chars(line, logo_w as usize),
                Style::default().fg(props.palette.primary),
            );
        }
        Rect::new(
            info_area.x + col_w,
            info_area.y,
            info_area.width.saturating_sub(col_w),
            info_area.height,
        )
    } else {
        Rect::new(
            info_area.x + 1,
            info_area.y,
            info_area.width.saturating_sub(1),
            info_area.height,
        )
    };

    let mut y = rows_area.y;
    if !sys.title.is_empty() && y < rows_area.bottom() {
        buf.set_string(
            rows_area.x,
            y,
            truncate_chars(&sys.title, rows_area.width as usize),
            Style::default()
                .fg(props.palette.accent)
                .add_modifier(Modifier::BOLD),
        );
        y += 1;
    }

    if sys.rows.is_empty() && y < rows_area.bottom() {
        buf.set_string(
            rows_area.x,
            y,
            truncate_chars("Waiting for fastfetch…", rows_area.width as usize),
            props.palette.dim_style(),
        );
    } else if y < rows_area.bottom() {
        let avail_rows = rows_area.bottom().saturating_sub(y) as usize;
        let start = props.scroll[0].min(sys.rows.len().saturating_sub(1));
        let has_sb = sys.rows.len() > avail_rows;
        let sb_rect = Rect::new(rows_area.x, y, rows_area.width, avail_rows as u16);
        let row_w = rows_area.width.saturating_sub(if has_sb { 1 } else { 0 });

        for (k, v) in sys.rows.iter().skip(start).take(avail_rows) {
            if y >= rows_area.bottom() {
                break;
            }
            let key_txt = format!("{:<14} ", truncate_chars(k, 14));
            let val_w = row_w.saturating_sub(15) as usize;
            let line = Line::from(vec![
                Span::styled(key_txt, Style::default().fg(props.palette.primary)),
                Span::styled(truncate_chars(v, val_w), props.palette.text_style()),
            ]);
            buf.set_line(rows_area.x, y, &line, row_w);
            y += 1;
        }
        if has_sb {
            draw_scrollbar(
                buf,
                sb_rect,
                sys.rows.len(),
                avail_rows,
                start,
                props.palette,
            );
        }
    }

    if show_div && updates_y > inner.y {
        draw_divider(buf, inner, updates_y - 1, props.palette);
    }
    if updates_y >= inner.y && updates_y < inner.bottom() {
        let line = build_updates_line(props, inner.width.saturating_sub(1) as usize);
        buf.set_line(inner.x + 1, updates_y, &line, inner.width.saturating_sub(1));
    }
}

fn build_updates_line(props: &ToolboxViewProps<'_>, max_width: usize) -> Line<'static> {
    let label = Span::styled(format!("{:<14} ", "Updates"), props.palette.dim_style());
    let val_w = max_width.saturating_sub(15);

    if props.updates_checking {
        let col = if props.reduced_motion {
            props.palette.warning
        } else {
            pulse_color(
                props.palette.warning,
                props.palette.primary,
                props.phase_secs,
                1.2,
            )
        };
        return Line::from(vec![
            label,
            Span::styled(truncate_chars("checking…", val_w), Style::default().fg(col)),
        ]);
    }

    let Some(checked_at) = props.state.updates.checked_at else {
        return Line::from(vec![
            label,
            Span::styled(
                truncate_chars("press [u] to check", val_w),
                props.palette.dim_style(),
            ),
        ]);
    };

    let elapsed_secs = checked_at.elapsed().as_secs();
    let ago = if elapsed_secs < 60 {
        "<1m ago".to_string()
    } else if elapsed_secs < 3600 {
        format!("{}m ago", elapsed_secs / 60)
    } else {
        format!("{}h ago", elapsed_secs / 3600)
    };

    let sources = &props.state.updates.sources;
    let total: usize = sources.iter().map(|s| s.count).sum();
    let errors = sources.iter().filter(|s| s.error.is_some()).count();

    let (text, color) = if total > 0 {
        let detail = sources
            .iter()
            .filter(|s| s.count > 0)
            .map(|s| format!("{} {}", s.manager, s.count))
            .collect::<Vec<_>>()
            .join(" · ");
        (format!("{} · {}", detail, ago), props.palette.warning)
    } else if errors > 0 {
        (format!("check error · {}", ago), props.palette.danger)
    } else {
        (format!("up to date · {}", ago), props.palette.success)
    };

    Line::from(vec![
        label,
        Span::styled(truncate_chars(&text, val_w), Style::default().fg(color)),
    ])
}

fn render_storage_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &ToolboxViewProps<'_>,
    focused: bool,
    hitboxes: &mut ToolboxHitboxes,
) {
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let swatch = if ascii { "-" } else { "━" };
    let mut bottom_spans = vec![Span::raw(" ")];

    if focused {
        if props.scrub_offset.is_some() {
            bottom_spans.push(Span::styled("←/→", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scrub ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("Enter/0", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Live ", props.palette.dim_style()));
        } else if area.width >= 68 {
            bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scope ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("b", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scale ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("i", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Drive ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("o", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Sort ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("←/→", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scrub ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("R", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" df ", props.palette.dim_style()));
        } else if area.width >= 44 {
            bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scp ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("i", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Drv ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("o", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Sort ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("j/k", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Sel ", props.palette.dim_style()));
        } else {
            bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scp ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("j/k", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Sel ", props.palette.dim_style()));
        }
    } else {
        bottom_spans.push(Span::styled(
            format!("{swatch} "),
            Style::default()
                .fg(props.palette.primary)
                .add_modifier(Modifier::BOLD),
        ));
        bottom_spans.push(Span::styled(
            if ascii { "R" } else { "↓R" },
            props.palette.dim_style(),
        ));
        bottom_spans.push(Span::styled(
            format!(" {swatch} "),
            Style::default()
                .fg(props.palette.secondary)
                .add_modifier(Modifier::BOLD),
        ));
        bottom_spans.push(Span::styled(
            if ascii { "W" } else { "↑W" },
            props.palette.dim_style(),
        ));
        bottom_spans.push(Span::raw(" "));
    }

    let media_tag = if props.telemetry.disk_io.media_type.is_empty() {
        "df"
    } else {
        props.telemetry.disk_io.media_type.as_str()
    };
    let title = format!("² {} Storage · {}", props.icons.storage, media_tag);
    let inner = render_panel_block(
        buf,
        area,
        &title,
        Some(Line::from(bottom_spans)),
        focused,
        props.scrub_offset.is_some(),
        props.phase_secs,
        props.reduced_motion,
        props.palette,
    );
    if inner.height < 3 || inner.width < 16 {
        return;
    }

    let io = &props.telemetry.disk_io;
    let scrub_frame = props
        .scrub_offset
        .and_then(|off| props.history.sample_from_end(off));
    let (read_kbs, write_kbs, busy_pct, total_iops) = match scrub_frame {
        Some(sf) => (sf.disk_read, sf.disk_write, sf.disk_busy, sf.disk_iops),
        None => (
            props.disk_read_anim,
            props.disk_write_anim,
            io.busy_pct,
            io.read_iops + io.write_iops,
        ),
    };

    let zoomed = props.zoomed_panel == Some(1);
    let viz_h = if zoomed && inner.height >= 24 {
        9
    } else if inner.height >= 16 {
        6
    } else if inner.height >= 11 {
        4
    } else if inner.height >= 7 {
        3
    } else {
        0
    };
    let show_diag = inner.height >= 10;
    let show_spec = zoomed && inner.height >= 24;

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),     // 0: Live R/W LED + Speeds + Mode/Sub/Dev chips
            Constraint::Length(viz_h), // 1: 60Hz Multi-Mode Braille Visualizer
            Constraint::Length(if show_diag { 1 } else { 0 }), // 2: IOPS / Busy% / QD / Latency / Session
            Constraint::Length(if show_spec { 1 } else { 0 }), // 3: Zoomed NVMe Model / Scheduler / PSI Spec
            Constraint::Min(1), // 4: Mounts Toolbar + Scrollable Segmented Bars
        ])
        .split(inner);

    // Row 0: Dual R/W Activity Beacon + Speeds + Chips
    let r0 = chunks[0];
    let mode_lbl = format!("[{}]", props.storage_mode.short_label());
    let sub_lbl = match props.storage_mode {
        StorageScopeMode::CapacityMap => format!("[{}]", props.storage_sort.short_label()),
        _ => format!(
            "[{}]",
            if props.storage_log_scale {
                "LOG"
            } else {
                "LIN"
            }
        ),
    };
    let dev_name = if io.device.is_empty() {
        "ALL"
    } else {
        io.device.as_str()
    };
    let dev_lbl = format!("[{}]", truncate_chars(dev_name, 7));

    let mode_w = mode_lbl.chars().count() as u16;
    let sub_w = sub_lbl.chars().count() as u16;
    let dev_w = dev_lbl.chars().count() as u16;
    let mode_sub_w = mode_w + 1 + sub_w;
    let all_chips_w = mode_sub_w + 1 + dev_w;
    let show_mode_sub = r0.width >= mode_sub_w + 10;
    let show_dev = r0.width >= all_chips_w + 12;

    let mut left_max = r0.right();
    if show_mode_sub {
        let mut cursor_x = r0.right().saturating_sub(1);
        if show_dev {
            let dx = cursor_x.saturating_sub(dev_w);
            hitboxes.storage_dev_chip_rect = Rect::new(dx, r0.y, dev_w, 1);
            buf.set_string(
                dx,
                r0.y,
                &dev_lbl,
                props.palette.badge_style(props.palette.accent),
            );
            cursor_x = dx.saturating_sub(1);
        }
        let sx = cursor_x.saturating_sub(sub_w);
        let mx = sx.saturating_sub(mode_w + 1);
        hitboxes.storage_mode_chip_rect = Rect::new(mx, r0.y, mode_w, 1);
        hitboxes.storage_sub_chip_rect = Rect::new(sx, r0.y, sub_w, 1);
        buf.set_string(
            mx,
            r0.y,
            &mode_lbl,
            props.palette.badge_style(props.palette.primary),
        );
        buf.set_string(
            sx,
            r0.y,
            &sub_lbl,
            props.palette.badge_style(props.palette.secondary),
        );
        left_max = mx.saturating_sub(1);
    }

    let io_active = read_kbs + write_kbs > 25.0;
    let led_sym = if ascii {
        if io_active {
            "*"
        } else {
            "o"
        }
    } else if scrub_frame.is_some() {
        "◈"
    } else if io_active {
        "◉"
    } else {
        "○"
    };
    let led_col = if scrub_frame.is_some() {
        props.palette.accent
    } else if io_active && !props.reduced_motion {
        pulse_color(
            props.palette.primary,
            props.palette.secondary,
            props.phase_secs,
            2.4,
        )
    } else if io_active {
        props.palette.success
    } else {
        props.palette.text_dim
    };

    let mut left_spans = vec![
        Span::raw(" "),
        Span::styled(
            format!("{led_sym} "),
            Style::default().fg(led_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            if ascii { "R" } else { "↓" },
            Style::default()
                .fg(props.palette.primary)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format_rate_compact(read_kbs),
            props.palette.text_style().add_modifier(Modifier::BOLD),
        ),
        Span::styled(" ", props.palette.dim_style()),
        Span::styled(
            if ascii { "W" } else { "↑" },
            Style::default()
                .fg(props.palette.secondary)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format_rate_compact(write_kbs),
            props.palette.text_style().add_modifier(Modifier::BOLD),
        ),
    ];
    if let Some(temp_c) = props.telemetry.nvme_temp_c {
        if left_max.saturating_sub(r0.x) >= 24 {
            let tcol = if temp_c >= 70.0 {
                props.palette.danger
            } else if temp_c >= 55.0 {
                props.palette.warning
            } else {
                props.palette.text_dim
            };
            left_spans.push(Span::styled(
                format!(" {:.0}°C", temp_c),
                Style::default().fg(tcol),
            ));
        }
    }
    buf.set_line(
        r0.x,
        r0.y,
        &Line::from(left_spans),
        left_max.saturating_sub(r0.x),
    );

    let disks = &props.state.disks;
    let sorted_order = sorted_disk_indices(disks, props.storage_sort);
    let selected_vis_idx = if sorted_order.is_empty() {
        0
    } else {
        props.scroll[1].min(sorted_order.len().saturating_sub(1))
    };

    // Row 1: 60Hz Multi-Mode Braille Visualizer
    if viz_h > 0 {
        render_storage_visualizer(
            chunks[1],
            buf,
            &StorageVizProps {
                read_history: &props.history.disk_read,
                write_history: &props.history.disk_write,
                iops_history: &props.history.disk_iops,
                busy_history: &props.history.disk_busy,
                disks,
                selected_disk_vis_idx: selected_vis_idx,
                read_live: props.telemetry.disk_io.read_kbs,
                write_live: props.telemetry.disk_io.write_kbs,
                iops_live: total_iops,
                busy_live: busy_pct,
                queue_depth: io.queue_depth,
                avg_await_ms: io.avg_await_ms,
                mode: props.storage_mode,
                log_scale: props.storage_log_scale,
                sort: props.storage_sort,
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

    // Row 2: I/O Diagnostics & Session Strip
    if show_diag && chunks[2].height >= 1 {
        let d_area = chunks[2];
        if let Some(sf) = scrub_frame {
            let msg = format!(
                " SCRUB -{}s · R:{} W:{} · Busy {:.0}% · {} IOPS",
                sf.secs_ago,
                format_rate_compact(sf.disk_read),
                format_rate_compact(sf.disk_write),
                sf.disk_busy,
                format_iops_compact(sf.disk_iops),
            );
            buf.set_string(
                d_area.x,
                d_area.y,
                truncate_chars(&msg, d_area.width as usize),
                Style::default()
                    .fg(props.palette.accent)
                    .add_modifier(Modifier::BOLD),
            );
        } else {
            let sess_txt = format!(
                "Σ {}/{}",
                format_bytes_compact(props.storage_session_read_bytes),
                format_bytes_compact(props.storage_session_write_bytes),
            );
            let sw = sess_txt.chars().count() as u16;
            if d_area.width >= sw + 18 {
                buf.set_string(
                    d_area.right().saturating_sub(sw + 1),
                    d_area.y,
                    &sess_txt,
                    props.palette.dim_style(),
                );
            }
            let busy_col = if busy_pct >= 80.0 {
                props.palette.danger
            } else if busy_pct >= 50.0 {
                props.palette.warning
            } else {
                props.palette.success
            };
            let diag_line = Line::from(vec![
                Span::styled(" IOPS ", props.palette.dim_style()),
                Span::styled(
                    format_iops_compact(total_iops),
                    props.palette.text_style().add_modifier(Modifier::BOLD),
                ),
                Span::styled(" · Busy ", props.palette.dim_style()),
                Span::styled(
                    format!("{:.0}%", busy_pct),
                    Style::default().fg(busy_col).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" · QD{} · {:.1}ms", io.queue_depth, io.avg_await_ms),
                    props.palette.dim_style(),
                ),
            ]);
            buf.set_line(
                d_area.x,
                d_area.y,
                &diag_line,
                d_area
                    .width
                    .saturating_sub(if d_area.width >= sw + 18 { sw + 2 } else { 0 }),
            );
        }
    }

    // Row 3 (zoomed only): Drive Hardware Specs Strip
    if show_spec && chunks[3].height >= 1 {
        let model = if io.model.is_empty() {
            "Block Device"
        } else {
            io.model.as_str()
        };
        let sched = if io.scheduler.is_empty() {
            "auto"
        } else {
            io.scheduler.as_str()
        };
        let psi = io
            .psi_some_avg10
            .map(|p| format!(" · PSI {:.2}", p))
            .unwrap_or_default();
        let spec_str = format!(
            " {} · sched:{} · Peak ↓{} ↑{}{}",
            model,
            sched,
            format_rate_compact(props.storage_peak_read_kbs),
            format_rate_compact(props.storage_peak_write_kbs),
            psi
        );
        buf.set_string(
            chunks[3].x,
            chunks[3].y,
            truncate_chars(&spec_str, chunks[3].width as usize),
            props.palette.dim_style(),
        );
    }

    // Row 4: Filesystems (df) Toolbar + Segmented Mount Rows
    let mount_chunk = chunks[4];
    if mount_chunk.height == 0 {
        return;
    }

    let hdr_y = mount_chunk.y;
    let hdr_w = mount_chunk.width;
    let sort_lbl = format!(
        "[{}]",
        if ascii {
            props.storage_sort.short_label_ascii()
        } else {
            props.storage_sort.short_label()
        }
    );
    let ref_lbl = if ascii { "[df]" } else { "[↻df]" };
    let sort_w = sort_lbl.chars().count() as u16;
    let ref_w = ref_lbl.chars().count() as u16;
    let hdr_chips_w = sort_w + 1 + ref_w;

    draw_divider(buf, mount_chunk, hdr_y, props.palette);
    let left_hdr = format!(" Mounts ({}) ", disks.len());
    let left_hdr_w = left_hdr.chars().count() as u16;
    if hdr_w >= left_hdr_w + 4 {
        buf.set_string(
            mount_chunk.x,
            hdr_y,
            &left_hdr,
            props.palette.dim_style().add_modifier(Modifier::BOLD),
        );
    }
    if hdr_w >= left_hdr_w + hdr_chips_w + 3 {
        let rx = mount_chunk.right().saturating_sub(ref_w + 1);
        let sx = rx.saturating_sub(sort_w + 1);
        hitboxes.storage_sort_chip_rect = Rect::new(sx, hdr_y, sort_w, 1);
        hitboxes.storage_refresh_chip_rect = Rect::new(rx, hdr_y, ref_w, 1);
        buf.set_string(
            sx,
            hdr_y,
            &sort_lbl,
            props.palette.badge_style(props.palette.secondary),
        );
        buf.set_string(
            rx,
            hdr_y,
            ref_lbl,
            props.palette.badge_style(props.palette.primary),
        );
    }

    let list_area = Rect::new(
        mount_chunk.x,
        mount_chunk.y + 1,
        mount_chunk.width,
        mount_chunk.height.saturating_sub(1),
    );
    if list_area.height == 0 {
        return;
    }

    if disks.is_empty() {
        buf.set_string(
            list_area.x + 1,
            list_area.y,
            truncate_chars(
                "No filesystems (df unavailable)",
                list_area.width.saturating_sub(2) as usize,
            ),
            props.palette.dim_style(),
        );
        return;
    }

    let panel_bg = props.palette.panel_bg(focused, false);
    let visible_disks = (list_area.height as usize / 2).max(1);
    let has_sb = sorted_order.len() > visible_disks;
    let content_w = list_area.width.saturating_sub(if has_sb { 1 } else { 0 });
    let start = if selected_vis_idx >= visible_disks {
        selected_vis_idx + 1 - visible_disks
    } else {
        0
    }
    .min(sorted_order.len().saturating_sub(1));

    let active_dev = if io.device.is_empty() || io.device == "ALL" {
        None
    } else {
        Some(io.device.as_str())
    };
    let total_io = read_kbs + write_kbs;
    let write_dominant = write_kbs > read_kbs * 1.15;

    let mut y = list_area.y;
    for (rel_i, &orig_idx) in sorted_order.iter().skip(start).enumerate() {
        if y >= list_area.bottom() {
            break;
        }
        let vis_idx = start + rel_i;
        let is_sel = vis_idx == selected_vis_idx;
        let disk = &disks[orig_idx];

        let color = if disk.pct >= 90 {
            props.palette.danger
        } else if disk.pct >= 70 {
            props.palette.warning
        } else {
            props.palette.success
        };

        let row0_rect = Rect::new(list_area.x, y, content_w, 1);
        if is_sel && focused {
            buf.set_style(row0_rect, props.palette.row_highlight_style());
        }

        let used_gib = disk.used as f64 / (1024.0 * 1024.0 * 1024.0);
        let size_gib = disk.size as f64 / (1024.0 * 1024.0 * 1024.0);
        let stats = if content_w >= 46 {
            format!(
                "{:.1}/{:.1}G ({} free) {:>3}% ",
                used_gib,
                size_gib,
                format_bytes_compact(disk.avail),
                disk.pct
            )
        } else {
            format!("{:.1}/{:.1}G {:>3}% ", used_gib, size_gib, disk.pct)
        };
        let stats_w = stats.chars().count();
        let fstype_str = format!(" ({})", disk.fstype);
        let prefix_w = 3usize;
        let left_avail = (content_w as usize).saturating_sub(stats_w + prefix_w);
        let targets = disk.targets.join(" · ");
        let fs_w = fstype_str.chars().count();
        let show_fs = left_avail > fs_w + 5;
        let target_w = if show_fs {
            left_avail.saturating_sub(fs_w)
        } else {
            left_avail
        };
        let left_target = truncate_chars(&targets, target_w.max(3));
        let left_used = prefix_w + left_target.chars().count() + if show_fs { fs_w } else { 0 };
        let gap = (content_w as usize).saturating_sub(left_used + stats_w);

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
                left_target,
                props.palette.text_style().add_modifier(Modifier::BOLD),
            ),
        ];
        if show_fs {
            spans.push(Span::styled(fstype_str, props.palette.dim_style()));
        }
        if gap > 0 {
            spans.push(Span::raw(" ".repeat(gap)));
        }
        spans.push(Span::styled(
            stats,
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ));
        buf.set_line(list_area.x, y, &Line::from(spans), content_w);

        let block_h = if y + 1 < list_area.bottom() { 2 } else { 1 };
        hitboxes
            .storage_row_rects
            .push((Rect::new(list_area.x, y, content_w, block_h), vis_idx));

        if y + 1 < list_area.bottom() && content_w > 5 {
            let disk_blk = mount_source_to_block_dev(&disk.source);
            let matches_active = match (active_dev, disk_blk.as_deref()) {
                (Some(ad), Some(db)) => ad == db,
                (None, Some(_)) => true,
                _ => false,
            };
            let io_intensity = if matches_active && scrub_frame.is_none() {
                (total_io / 20_000.0).clamp(0.0, 1.0)
            } else {
                0.0
            };

            draw_storage_capacity_bar(
                buf,
                Rect::new(list_area.x + 2, y + 1, content_w.saturating_sub(3), 1),
                &StorageBarProps {
                    used_ratio: (disk.pct as f32 / 100.0).clamp(0.0, 1.0),
                    selected: is_sel && focused,
                    active_io_intensity: io_intensity,
                    write_dominant,
                    bg_color: panel_bg,
                    phase_secs: props.phase_secs,
                    reduced_motion: props.reduced_motion,
                    glyph_mode: props.glyph_mode,
                    palette: props.palette,
                },
            );
        }
        y += 2;
    }

    if has_sb {
        draw_scrollbar(
            buf,
            list_area,
            sorted_order.len(),
            visible_disks,
            start,
            props.palette,
        );
    }
}

fn render_health_panel(area: Rect, buf: &mut Buffer, props: &ToolboxViewProps<'_>, focused: bool) {
    let hint = focused.then(|| hint_spans(&[("e", "Err/Warn"), ("j/k", "Scroll")], props.palette));

    let title = format!("³ {} Health · systemd + journal", props.icons.health);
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
    if inner.height < 3 || inner.width < 16 {
        return;
    }

    let health = &props.state.health;
    let mut y = inner.y;

    let failed_line = if health.failed.is_empty() {
        Line::from(Span::styled(
            " Failed units: 0 ✓",
            Style::default().fg(props.palette.success),
        ))
    } else {
        Line::from(Span::styled(
            format!(" Failed units: {}", health.failed.len()),
            Style::default()
                .fg(props.palette.danger)
                .add_modifier(Modifier::BOLD),
        ))
    };
    buf.set_line(inner.x, y, &failed_line, inner.width);
    y += 1;

    for unit in &health.failed {
        if y >= inner.bottom() {
            return;
        }
        let scope = if unit.user_unit { "user" } else { "sys" };
        let txt = format!("  ✗ {} [{}]", unit.name, scope);
        buf.set_string(
            inner.x,
            y,
            truncate_chars(&txt, inner.width as usize),
            Style::default().fg(props.palette.danger),
        );
        y += 1;
    }

    if inner.height >= 6 && y < inner.bottom().saturating_sub(2) {
        draw_divider(buf, inner, y, props.palette);
        y += 1;
    }

    if y >= inner.bottom() {
        return;
    }

    let mode_lbl = if health.include_warnings {
        "warnings+errors"
    } else {
        "errors"
    };
    let j_hdr = format!(
        " Journal · this boot · {} ({})",
        mode_lbl,
        health.journal.len()
    );
    buf.set_string(
        inner.x,
        y,
        truncate_chars(&j_hdr, inner.width as usize),
        props.palette.dim_style(),
    );
    y += 1;

    if y >= inner.bottom() {
        return;
    }

    if health.journal.is_empty() {
        if let Some(ref err) = health.journal_error {
            buf.set_string(
                inner.x + 1,
                y,
                truncate_chars(err, inner.width.saturating_sub(1) as usize),
                props.palette.dim_style(),
            );
        } else {
            buf.set_string(
                inner.x + 1,
                y,
                truncate_chars(
                    "No journal entries ✓",
                    inner.width.saturating_sub(1) as usize,
                ),
                Style::default().fg(props.palette.success),
            );
        }
        return;
    }

    let msg_color = if health.include_warnings {
        props.palette.warning
    } else {
        props.palette.danger
    };
    let avail_rows = inner.bottom().saturating_sub(y) as usize;
    let start = props.scroll[2].min(health.journal.len().saturating_sub(1));
    let has_sb = health.journal.len() > avail_rows;
    let sb_rect = Rect::new(inner.x, y, inner.width, avail_rows as u16);
    let row_w = inner.width.saturating_sub(if has_sb { 1 } else { 0 });

    for entry in health.journal.iter().skip(start).take(avail_rows) {
        if y >= inner.bottom() {
            break;
        }
        let time_s = format!(" {} ", entry.time);
        let ident_s = if entry.ident.is_empty() {
            String::new()
        } else {
            format!("{}: ", truncate_chars(&entry.ident, 18))
        };
        let used_w = time_s.chars().count() + ident_s.chars().count();
        let msg_w = (row_w as usize).saturating_sub(used_w);

        let mut spans = vec![Span::styled(time_s, props.palette.dim_style())];
        if !ident_s.is_empty() {
            spans.push(Span::styled(
                ident_s,
                Style::default().fg(props.palette.secondary),
            ));
        }
        spans.push(Span::styled(
            truncate_chars(&entry.message, msg_w),
            Style::default().fg(msg_color),
        ));
        buf.set_line(inner.x, y, &Line::from(spans), row_w);
        y += 1;
    }

    if has_sb {
        draw_scrollbar(
            buf,
            sb_rect,
            health.journal.len(),
            avail_rows,
            start,
            props.palette,
        );
    }
}

fn render_net_panel(area: Rect, buf: &mut Buffer, props: &ToolboxViewProps<'_>, focused: bool) {
    let hint = focused.then(|| {
        hint_spans(
            &[
                ("p", "Ping"),
                ("k/K", "Kill"),
                ("Enter", "Inspect"),
                ("y", "Copy"),
            ],
            props.palette,
        )
    });

    let title = format!(
        "⁴ {} Network & Socket Manager (portop)",
        props.icons.network
    );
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

    let net = &props.state.net;
    let mut y = inner.y;

    // Gateway row
    let gw_line = match (&net.gateway, &net.gateway_dev) {
        (Some(gw), Some(dev)) => Line::from(vec![
            Span::styled(" Gateway ", props.palette.dim_style()),
            Span::styled(
                truncate_chars(
                    &format!("{} via {}", gw, dev),
                    inner.width.saturating_sub(9) as usize,
                ),
                props.palette.text_style(),
            ),
        ]),
        (Some(gw), None) => Line::from(vec![
            Span::styled(" Gateway ", props.palette.dim_style()),
            Span::styled(
                truncate_chars(gw, inner.width.saturating_sub(9) as usize),
                props.palette.text_style(),
            ),
        ]),
        _ => Line::from(vec![
            Span::styled(" Gateway ", props.palette.dim_style()),
            Span::styled("none", props.palette.dim_style()),
        ]),
    };
    buf.set_line(inner.x, y, &gw_line, inner.width);
    y += 1;

    // Interface rows
    for iface in &net.ifaces {
        if y >= inner.bottom() {
            return;
        }
        let state_col = if iface.state == "UP" {
            props.palette.success
        } else if iface.state == "DOWN" {
            props.palette.warning
        } else {
            props.palette.text_dim
        };
        let name_col = format!(" {:<7} ", truncate_chars(&iface.name, 7));
        let state_col_s = format!("{:<4} ", truncate_chars(&iface.state, 4));
        let addrs_w = (inner.width as usize).saturating_sub(14);
        let addrs_str = if iface.addrs.is_empty() {
            "-".to_string()
        } else {
            iface.addrs.join(" ")
        };
        let line = Line::from(vec![
            Span::styled(name_col, Style::default().fg(props.palette.primary)),
            Span::styled(state_col_s, Style::default().fg(state_col)),
            Span::styled(
                truncate_chars(&addrs_str, addrs_w),
                props.palette.text_style(),
            ),
        ]);
        buf.set_line(inner.x, y, &line, inner.width);
        y += 1;
    }

    if y >= inner.bottom() {
        return;
    }

    // Ping row
    let ping_line = build_ping_line(net, props, inner.width as usize);
    buf.set_line(inner.x, y, &ping_line, inner.width);
    y += 1;

    if inner.height >= 8 && y < inner.bottom().saturating_sub(2) {
        draw_divider(buf, inner, y, props.palette);
        y += 1;
    }

    if y >= inner.bottom() {
        return;
    }

    // Listening sockets header + rows
    let hdr_txt = format!(" Listening (ss -tulnp) · {}", net.sockets.len());
    buf.set_string(
        inner.x,
        y,
        truncate_chars(&hdr_txt, inner.width as usize),
        props.palette.dim_style(),
    );
    y += 1;

    if y >= inner.bottom() {
        return;
    }

    if net.sockets.is_empty() {
        buf.set_string(
            inner.x + 1,
            y,
            truncate_chars(
                "No listening sockets",
                inner.width.saturating_sub(1) as usize,
            ),
            props.palette.dim_style(),
        );
        return;
    }

    let avail_rows = inner.bottom().saturating_sub(y) as usize;
    let has_sb = net.sockets.len() > avail_rows;
    let sb_rect = Rect::new(inner.x, y, inner.width, avail_rows as u16);
    let row_w = inner.width.saturating_sub(if has_sb { 1 } else { 0 });

    let addr_col_w = if row_w >= 44 { 22 } else { 14 };
    let sel = props.scroll[3].min(net.sockets.len().saturating_sub(1));
    let start = sel.saturating_sub(avail_rows.saturating_sub(1));
    for (rel_idx, sock) in net.sockets.iter().skip(start).take(avail_rows).enumerate() {
        if y >= inner.bottom() {
            break;
        }
        let abs_idx = start + rel_idx;
        let is_sel = abs_idx == sel;
        if is_sel && focused {
            buf.set_style(
                Rect::new(inner.x, y, row_w, 1),
                props.palette.row_highlight_style(),
            );
        }
        let proto_col = format!("{:<4} ", truncate_chars(&sock.proto, 4));
        let addr_port = format!("{}:{}", sock.addr, sock.port);
        let addr_col = format!(
            "{:<w$} ",
            truncate_chars(&addr_port, addr_col_w),
            w = addr_col_w
        );
        let proc_str = match (&sock.process, sock.pid) {
            (Some(p), Some(pid)) => format!("{}({})", p, pid),
            (Some(p), None) => p.clone(),
            _ => "-".to_string(),
        };
        let proc_w = (row_w as usize).saturating_sub(8 + addr_col_w + 1);
        let line = Line::from(vec![
            Span::styled(
                if is_sel && focused {
                    format!("{} ", props.icons.cursor)
                } else {
                    "  ".into()
                },
                props.palette.highlight_style(),
            ),
            Span::styled(
                proto_col,
                Style::default().fg(if sock.proto == "tcp" {
                    props.palette.primary
                } else {
                    props.palette.secondary
                }),
            ),
            Span::styled(addr_col, props.palette.text_style()),
            Span::styled(truncate_chars(&proc_str, proc_w), props.palette.dim_style()),
        ]);
        buf.set_line(inner.x, y, &line, row_w);
        y += 1;
    }

    if has_sb {
        draw_scrollbar(
            buf,
            sb_rect,
            net.sockets.len(),
            avail_rows,
            sel,
            props.palette,
        );
    }
}

fn fmt_ping_rtt(p: &Option<PingResult>) -> String {
    match p {
        Some(r) => r
            .avg_ms
            .map(|ms| format!("{:.1}ms", ms))
            .unwrap_or_else(|| "timeout".into()),
        None => "n/a".into(),
    }
}

fn build_ping_line(
    net: &NetDiagState,
    props: &ToolboxViewProps<'_>,
    max_width: usize,
) -> Line<'static> {
    let label = Span::styled(" Ping    ", props.palette.dim_style());
    let val_w = max_width.saturating_sub(9);

    if props.ping_running {
        let col = if props.reduced_motion {
            props.palette.warning
        } else {
            pulse_color(
                props.palette.warning,
                props.palette.primary,
                props.phase_secs,
                1.2,
            )
        };
        return Line::from(vec![
            label,
            Span::styled(truncate_chars("pinging…", val_w), Style::default().fg(col)),
        ]);
    }

    if net.ping_lan.is_none() && net.ping_wan.is_none() {
        return Line::from(vec![
            label,
            Span::styled(
                truncate_chars("press [p]", val_w),
                props.palette.dim_style(),
            ),
        ]);
    }

    let loss = net
        .ping_wan
        .as_ref()
        .or(net.ping_lan.as_ref())
        .map(|r| r.loss_pct)
        .unwrap_or(100.0);
    let col = if loss == 0.0 {
        props.palette.success
    } else if loss < 100.0 {
        props.palette.warning
    } else {
        props.palette.danger
    };
    let text = format!(
        "LAN {} · WAN {} · loss {:.0}%",
        fmt_ping_rtt(&net.ping_lan),
        fmt_ping_rtt(&net.ping_wan),
        loss
    );
    Line::from(vec![
        label,
        Span::styled(truncate_chars(&text, val_w), Style::default().fg(col)),
    ])
}
