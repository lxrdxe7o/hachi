use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::toolbox::{NetDiagState, PingResult, ToolboxState};
use crate::ui::animation::{
    draw_divider, draw_scrollbar, draw_smooth_bar, pulse_color, truncate_chars,
};
use crate::ui::icons::IconSet;
use crate::ui::theme::ThemePalette;
use crate::ui::widgets::{hint_spans, render_panel_block};

pub struct ToolboxViewProps<'a> {
    pub state: &'a ToolboxState,
    pub focused_panel: usize,
    pub scroll: [usize; 4],
    pub zoomed_panel: Option<usize>,
    pub updates_checking: bool,
    pub ping_running: bool,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
}

/// Render Tab 6 (Toolbox) as a 2x2 diagnostics grid (or zoomed panel) and return panel Rects.
pub fn render_toolbox_view(
    area: Rect,
    buf: &mut Buffer,
    props: &ToolboxViewProps<'_>,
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
            1 => render_storage_panel(area, buf, props, true),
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
    render_storage_panel(top_cols[1], buf, props, props.focused_panel == 1);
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

fn render_storage_panel(area: Rect, buf: &mut Buffer, props: &ToolboxViewProps<'_>, focused: bool) {
    let hint = focused.then(|| hint_spans(&[("j/k", "Scroll")], props.palette));

    let title = format!("² {} Storage · df", props.icons.storage);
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
    if inner.height < 2 || inner.width < 16 {
        return;
    }

    let disks = &props.state.disks;
    if disks.is_empty() {
        buf.set_string(
            inner.x + 1,
            inner.y,
            truncate_chars(
                "No filesystems (df unavailable)",
                inner.width.saturating_sub(2) as usize,
            ),
            props.palette.dim_style(),
        );
        return;
    }

    let panel_bg = props.palette.panel_bg(focused, false);
    let visible_disks = (inner.height as usize / 2).max(1);
    let has_sb = disks.len() > visible_disks;
    let content_w = inner.width.saturating_sub(if has_sb { 1 } else { 0 });
    let start = props.scroll[1].min(disks.len().saturating_sub(1));
    let mut y = inner.y;

    for disk in disks.iter().skip(start) {
        if y >= inner.bottom() {
            break;
        }
        let color = if disk.pct >= 90 {
            props.palette.danger
        } else if disk.pct >= 70 {
            props.palette.warning
        } else {
            props.palette.success
        };

        let used_gib = disk.used as f64 / (1024.0 * 1024.0 * 1024.0);
        let size_gib = disk.size as f64 / (1024.0 * 1024.0 * 1024.0);
        let stats = format!("{:.1}/{:.1}G {:>3}% ", used_gib, size_gib, disk.pct);
        let stats_w = stats.chars().count();
        let fstype_str = format!(" ({})", disk.fstype);
        let left_avail = (content_w as usize).saturating_sub(stats_w + 2);
        let targets = disk.targets.join(" · ");
        let fs_w = fstype_str.chars().count();
        let show_fs = left_avail > fs_w + 6;
        let target_w = if show_fs {
            left_avail.saturating_sub(fs_w)
        } else {
            left_avail
        };
        let left_target = truncate_chars(&targets, target_w.max(3));
        let left_used = 1 + left_target.chars().count() + if show_fs { fs_w } else { 0 };
        let gap = (content_w as usize).saturating_sub(left_used + stats_w);

        let mut spans = vec![Span::styled(
            format!(" {}", left_target),
            props.palette.text_style().add_modifier(Modifier::BOLD),
        )];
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
        buf.set_line(inner.x, y, &Line::from(spans), content_w);

        if y + 1 < inner.bottom() && content_w > 4 {
            draw_smooth_bar(
                buf,
                Rect::new(inner.x + 1, y + 1, content_w.saturating_sub(2), 1),
                (disk.pct as f32 / 100.0).clamp(0.0, 1.0),
                color,
                color,
                props.palette.text_dim,
                panel_bg,
                None,
            );
        }
        y += 2;
    }

    if has_sb {
        draw_scrollbar(buf, inner, disks.len(), visible_disks, start, props.palette);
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
