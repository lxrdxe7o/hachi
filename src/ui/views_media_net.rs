use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Sparkline, Widget},
};

use crate::audio_fft::{MprisState, SpectrumState, SPECTRUM_BANDS};
use crate::cli_tools::ToolsState;
use crate::telemetry::{TelemetryHistory, TelemetrySnapshot};
use crate::ui::animation::{
    draw_divider, draw_scrollbar, draw_smooth_bar, format_rate_kbs, lerp_rgb, truncate_chars,
};
use crate::ui::icons::IconSet;
use crate::ui::theme::ThemePalette;
use crate::ui::widgets::{hint_spans, render_panel_block};

pub struct MediaNetViewProps<'a> {
    pub tools: &'a ToolsState,
    pub telemetry: &'a TelemetrySnapshot,
    pub history: &'a TelemetryHistory,
    pub spectrum: &'a SpectrumState,
    pub mpris: &'a MprisState,
    pub focused_panel: usize,
    pub audio_idx: usize,
    pub wifi_idx: usize,
    pub bt_idx: usize,
    pub zoomed_panel: Option<usize>,
    pub sink_vol_anim: f32,
    pub source_vol_anim: f32,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
}

/// Render Tab 3 (Media & Net) as a 3-column interactive deck (or zoomed panel) and return panel Rects.
pub fn render_media_net_view(
    area: Rect,
    buf: &mut Buffer,
    props: &MediaNetViewProps<'_>,
) -> Vec<Rect> {
    if area.width < 18 || area.height < 6 {
        return Vec::new();
    }

    if let Some(zoomed) = props.zoomed_panel {
        let mut rects = vec![Rect::ZERO; 3];
        if zoomed < 3 {
            rects[zoomed] = area;
        }
        match zoomed {
            0 => render_audio_panel(area, buf, props, true),
            1 => render_wifi_panel(area, buf, props, true),
            2 => render_bluetooth_panel(area, buf, props, true),
            _ => {}
        }
        return rects;
    }

    let cols = if area.width >= 90 {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(33),
                Constraint::Percentage(35),
                Constraint::Percentage(32),
            ])
            .spacing(1)
            .split(area)
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Percentage(34),
                Constraint::Percentage(33),
                Constraint::Percentage(33),
            ])
            .spacing(if area.height >= 18 { 1 } else { 0 })
            .split(area)
    };

    render_audio_panel(cols[0], buf, props, props.focused_panel == 0);
    render_wifi_panel(cols[1], buf, props, props.focused_panel == 1);
    render_bluetooth_panel(cols[2], buf, props, props.focused_panel == 2);

    vec![cols[0], cols[1], cols[2]]
}

fn render_audio_panel(area: Rect, buf: &mut Buffer, props: &MediaNetViewProps<'_>, focused: bool) {
    let hint = focused.then(|| {
        if props.mpris.active {
            hint_spans(
                &[
                    ("p", "Play"),
                    ("< >", "Trk"),
                    ("←/→", "Vol"),
                    ("Enter", "Mute"),
                ],
                props.palette,
            )
        } else {
            hint_spans(&[("←/→", "Vol"), ("Enter", "Mute/Sink")], props.palette)
        }
    });

    let title = format!("¹ {} PipeWire Audio & Media", props.icons.audio);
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
    if inner.height < 6 || inner.width < 18 {
        return;
    }

    let audio = &props.tools.audio;
    let zoomed = props.zoomed_panel == Some(0);
    let spec_h = if zoomed && inner.height >= 18 {
        7
    } else if inner.height >= 14 {
        4
    } else {
        3
    };
    let mpris_h = if props.mpris.active && inner.height >= 10 {
        3
    } else {
        0
    };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(spec_h),  // Live FFT spectrum visualizer
            Constraint::Length(mpris_h), // MPRIS2 Now Playing strip
            Constraint::Length(2),       // Speaker slider
            Constraint::Length(2),       // Mic slider
            Constraint::Min(0),          // Per-app streams + Output sinks list
        ])
        .split(inner);

    // 1) Live FFT spectrum visualizer with peak-hold caps
    render_fft_spectrum(
        chunks[0],
        buf,
        props.spectrum,
        audio.sink_muted,
        props.palette,
    );

    // 2) MPRIS2 Now Playing card
    if mpris_h > 0 {
        render_mpris_strip(chunks[1], buf, props.mpris, props.palette);
    }

    // 3) Speaker output volume
    let spk_chunk = chunks[2];
    let mic_chunk = chunks[3];
    let sink_area = chunks[4];

    let panel_bg = props.palette.panel_bg(focused, false);
    let sel_spk = props.audio_idx == 0;
    if sel_spk && focused && spk_chunk.height >= 1 {
        buf.set_style(
            Rect::new(spk_chunk.x, spk_chunk.y, spk_chunk.width, 1),
            props.palette.row_highlight_style(),
        );
    }
    let spk_status = if audio.sink_muted {
        Span::styled(
            "MUTED",
            Style::default()
                .fg(props.palette.danger)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            format!("{}%", audio.sink_volume),
            Style::default()
                .fg(props.palette.primary)
                .add_modifier(Modifier::BOLD),
        )
    };
    let spk_line = Line::from(vec![
        Span::styled(
            if sel_spk && focused {
                format!(" {} ", props.icons.cursor)
            } else {
                "   ".into()
            },
            props.palette.highlight_style(),
        ),
        Span::styled(
            format!("{} Output  ", props.icons.audio),
            if sel_spk {
                props.palette.text_style().add_modifier(Modifier::BOLD)
            } else {
                props.palette.dim_style()
            },
        ),
        spk_status,
    ]);
    buf.set_line(spk_chunk.x, spk_chunk.y, &spk_line, spk_chunk.width);
    if spk_chunk.height >= 2 && spk_chunk.width > 5 {
        let bar = Rect::new(
            spk_chunk.x + 3,
            spk_chunk.y + 1,
            spk_chunk.width.saturating_sub(5),
            1,
        );
        draw_smooth_bar(
            buf,
            bar,
            if audio.sink_muted {
                0.0
            } else {
                (props.sink_vol_anim / 100.0).clamp(0.0, 1.0)
            },
            props.palette.primary,
            props.palette.secondary,
            props.palette.text_dim,
            panel_bg,
            None,
        );
    }

    // 4) Mic input volume
    let sel_mic = props.audio_idx == 1;
    if sel_mic && focused && mic_chunk.height >= 1 {
        buf.set_style(
            Rect::new(mic_chunk.x, mic_chunk.y, mic_chunk.width, 1),
            props.palette.row_highlight_style(),
        );
    }
    let mic_status = if audio.source_muted {
        Span::styled(
            "MUTED",
            Style::default()
                .fg(props.palette.warning)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            format!("{}%", audio.source_volume),
            Style::default()
                .fg(props.palette.success)
                .add_modifier(Modifier::BOLD),
        )
    };
    let mic_line = Line::from(vec![
        Span::styled(
            if sel_mic && focused {
                format!(" {} ", props.icons.cursor)
            } else {
                "   ".into()
            },
            props.palette.highlight_style(),
        ),
        Span::styled(
            format!("{} Mic     ", props.icons.mic),
            if sel_mic {
                props.palette.text_style().add_modifier(Modifier::BOLD)
            } else {
                props.palette.dim_style()
            },
        ),
        mic_status,
    ]);
    buf.set_line(mic_chunk.x, mic_chunk.y, &mic_line, mic_chunk.width);
    if mic_chunk.height >= 2 && mic_chunk.width > 5 {
        let bar = Rect::new(
            mic_chunk.x + 3,
            mic_chunk.y + 1,
            mic_chunk.width.saturating_sub(5),
            1,
        );
        draw_smooth_bar(
            buf,
            bar,
            if audio.source_muted {
                0.0
            } else {
                (props.source_vol_anim / 100.0).clamp(0.0, 1.0)
            },
            props.palette.success,
            props.palette.primary,
            props.palette.text_dim,
            panel_bg,
            None,
        );
    }

    // 5) Per-app audio streams + Output devices
    if sink_area.height >= 2 {
        draw_divider(buf, sink_area, sink_area.y, props.palette);
        let mut y = sink_area.y + 1;
        let streams_len = audio.streams.len();

        if streams_len > 0 && y < sink_area.bottom() {
            buf.set_string(
                sink_area.x + 1,
                y,
                "App Streams:",
                props.palette.dim_style(),
            );
            y += 1;
            for (i, stream) in audio.streams.iter().enumerate() {
                if y >= sink_area.bottom() {
                    break;
                }
                let idx = 2 + i;
                let is_sel = props.audio_idx == idx;
                if is_sel && focused {
                    buf.set_style(
                        Rect::new(sink_area.x, y, sink_area.width, 1),
                        props.palette.row_highlight_style(),
                    );
                }
                let vol_badge = if stream.muted {
                    Span::styled(
                        "MUTE",
                        Style::default()
                            .fg(props.palette.danger)
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    Span::styled(
                        format!("{:>3}%", stream.volume),
                        Style::default().fg(props.palette.accent),
                    )
                };
                let max_name = sink_area.width.saturating_sub(14) as usize;
                let row = Line::from(vec![
                    Span::styled(
                        if is_sel && focused {
                            format!(" {} ", props.icons.cursor)
                        } else {
                            "   ".into()
                        },
                        props.palette.highlight_style(),
                    ),
                    Span::styled("♫ ", Style::default().fg(props.palette.secondary)),
                    Span::styled(
                        format!(
                            "{:<w$} ",
                            truncate_chars(&stream.app_name, max_name),
                            w = max_name.max(6)
                        ),
                        if is_sel {
                            props.palette.text_style().add_modifier(Modifier::BOLD)
                        } else {
                            props.palette.text_style()
                        },
                    ),
                    vol_badge,
                ]);
                buf.set_line(sink_area.x, y, &row, sink_area.width);
                y += 1;
            }
        }

        if y < sink_area.bottom() {
            buf.set_string(
                sink_area.x + 1,
                y,
                "Output Devices:",
                props.palette.dim_style(),
            );
            y += 1;
            for (i, sink) in audio.sinks.iter().enumerate() {
                if y >= sink_area.bottom() {
                    break;
                }
                let is_sel = props.audio_idx == 2 + streams_len + i;
                if is_sel && focused {
                    buf.set_style(
                        Rect::new(sink_area.x, y, sink_area.width, 1),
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
                            if sink.is_default {
                                props.icons.active_dot
                            } else {
                                props.icons.inactive_dot
                            }
                        ),
                        Style::default().fg(if sink.is_default {
                            props.palette.success
                        } else {
                            props.palette.text_dim
                        }),
                    ),
                    Span::styled(
                        truncate_chars(&sink.name, sink_area.width.saturating_sub(7) as usize),
                        if sink.is_default || is_sel {
                            props.palette.text_style().add_modifier(Modifier::BOLD)
                        } else {
                            props.palette.dim_style()
                        },
                    ),
                ]);
                buf.set_line(sink_area.x, y, &line, sink_area.width);
                y += 1;
            }
        }
    }
}

fn fmt_mm_ss(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{:02}:{:02}", mins, rem)
}

fn render_mpris_strip(area: Rect, buf: &mut Buffer, mpris: &MprisState, palette: &ThemePalette) {
    if area.height < 2 || area.width < 16 {
        return;
    }
    let playing = mpris.status == "Playing";
    let icon = if playing { "▶" } else { "⏸" };
    let icon_col = if playing {
        palette.success
    } else {
        palette.accent
    };
    let track_label = if mpris.artist.is_empty() {
        mpris.title.clone()
    } else {
        format!("{} — {}", mpris.title, mpris.artist)
    };
    let max_title = area.width.saturating_sub(14) as usize;
    let player_tag = truncate_chars(&mpris.player_name, 10);
    let line0 = Line::from(vec![
        Span::styled(
            format!(" {} ", icon),
            Style::default().fg(icon_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            truncate_chars(&track_label, max_title),
            palette.text_style().add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" ({})", player_tag), palette.dim_style()),
    ]);
    buf.set_line(area.x, area.y, &line0, area.width);

    if area.height >= 2 {
        let pos = mpris.position_secs;
        let len = mpris.length_secs.max(1);
        let ratio = (pos as f32 / len as f32).clamp(0.0, 1.0);
        let time_str = format!(" {} / {} ", fmt_mm_ss(pos), fmt_mm_ss(mpris.length_secs));
        let bar_x = area.x + 1;
        let bar_w = area
            .width
            .saturating_sub(time_str.chars().count() as u16 + 3);
        if bar_w >= 6 {
            draw_smooth_bar(
                buf,
                Rect::new(bar_x, area.y + 1, bar_w, 1),
                ratio,
                palette.secondary,
                palette.primary,
                palette.text_dim,
                palette.surface,
                None,
            );
            buf.set_string(
                bar_x + bar_w + 1,
                area.y + 1,
                &time_str,
                palette.dim_style(),
            );
        } else {
            buf.set_string(area.x + 1, area.y + 1, &time_str, palette.dim_style());
        }
    }
    if area.height >= 3 {
        draw_divider(buf, area, area.y + 2, palette);
    }
}

fn render_fft_spectrum(
    area: Rect,
    buf: &mut Buffer,
    spectrum: &SpectrumState,
    muted: bool,
    palette: &ThemePalette,
) {
    if area.width < 8 || area.height < 2 {
        return;
    }
    const BARS: [&str; 8] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let cols = ((area.width.saturating_sub(2)) / 2).clamp(4, SPECTRUM_BANDS as u16) as usize;
    let rows = area.height as usize;

    for i in 0..cols {
        let band_idx = (i * SPECTRUM_BANDS) / cols.max(1);
        let u = i as f32 / cols.max(1) as f32;
        let level = if muted {
            0.0
        } else {
            spectrum.bands[band_idx].clamp(0.0, 1.0)
        };
        let peak = if muted {
            0.0
        } else {
            spectrum.peaks[band_idx].clamp(level, 1.0)
        };

        let col_color = if muted {
            palette.text_dim
        } else {
            lerp_rgb(palette.primary, palette.secondary, u)
        };

        let total_units = (level * rows as f32 * 8.0).round() as usize;
        let peak_row_from_bottom =
            ((peak * rows as f32).floor() as usize).min(rows.saturating_sub(1));
        let x = area.x + 1 + (i as u16) * 2;
        for r in 0..rows {
            let row_from_bottom = rows - 1 - r;
            let row_base = row_from_bottom * 8;
            let y = area.y + r as u16;
            let (sym, style) = if total_units >= row_base + 8 {
                ("█", Style::default().fg(col_color))
            } else if total_units > row_base {
                (
                    BARS[(total_units - row_base).saturating_sub(1).min(7)],
                    Style::default().fg(col_color),
                )
            } else if !muted && peak > 0.08 && row_from_bottom == peak_row_from_bottom {
                ("▔", Style::default().fg(palette.accent))
            } else {
                (" ", Style::default().fg(col_color))
            };
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(sym).set_style(style);
            }
            if r + 1 == rows && x + 1 < area.right() {
                if let Some(gap_cell) = buf.cell_mut((x + 1, y)) {
                    gap_cell.set_symbol("─").set_style(palette.divider_style());
                }
            }
        }
    }

    let tag = if muted {
        "MUTED"
    } else {
        spectrum.source_label
    };
    let tag_w = tag.chars().count() as u16 + 2;
    if area.width >= tag_w + 10 {
        let tx = area.right().saturating_sub(tag_w);
        let tag_col = if muted {
            palette.danger
        } else if spectrum.active_signal {
            palette.accent
        } else {
            palette.text_dim
        };
        buf.set_string(
            tx,
            area.y,
            format!(" {} ", tag),
            Style::default().fg(tag_col),
        );
    }
}

fn render_wifi_panel(area: Rect, buf: &mut Buffer, props: &MediaNetViewProps<'_>, focused: bool) {
    let hint =
        focused.then(|| hint_spans(&[("Enter", "Connect/Toggle"), ("R", "Scan")], props.palette));

    let title = format!("² {} Wi-Fi & Network (nmcli)", props.icons.wifi);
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

    let wifi = &props.tools.wifi;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // Radio toggle row (idx 0)
            Constraint::Length(1), // Live throughput
            Constraint::Length(2), // Net sparkline
            Constraint::Min(1),    // SSID list (idx 1+)
        ])
        .split(inner);

    // Row 0: Radio toggle + active SSID
    let sel_radio = props.wifi_idx == 0;
    if sel_radio && focused {
        buf.set_style(chunks[0], props.palette.row_highlight_style());
    }
    let radio_badge = if wifi.radio_enabled {
        Span::styled(
            "● ON",
            Style::default()
                .fg(props.palette.success)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            "○ OFF",
            Style::default()
                .fg(props.palette.danger)
                .add_modifier(Modifier::BOLD),
        )
    };
    let active_ssid = wifi.active_ssid.as_deref().unwrap_or("Disconnected");
    let row0 = Line::from(vec![
        Span::styled(
            if sel_radio && focused { " ▶ " } else { "   " },
            props.palette.highlight_style(),
        ),
        Span::styled("Wi-Fi Radio ", props.palette.text_style()),
        radio_badge,
        Span::styled(" · ", props.palette.dim_style()),
        Span::styled(
            truncate_chars(active_ssid, chunks[0].width.saturating_sub(24) as usize),
            Style::default().fg(props.palette.primary),
        ),
    ]);
    buf.set_line(chunks[0].x, chunks[0].y, &row0, chunks[0].width);

    // Row 1: RX / TX live throughput
    let net_line = Line::from(vec![
        Span::styled(
            format!(
                "   {} ",
                if props.telemetry.net_iface.is_empty() {
                    "net"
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
    buf.set_line(chunks[1].x, chunks[1].y, &net_line, chunks[1].width);

    // Row 2: Live RX sparkline
    if chunks[2].height >= 1 {
        let rx_data = TelemetryHistory::as_u64_sparkline(&props.history.net_rx, 1.0);
        Sparkline::default()
            .data(&rx_data)
            .style(Style::default().fg(props.palette.primary))
            .render(chunks[2], buf);
    }

    // Row 3: Networks list
    let list_area = chunks[3];
    if wifi.networks.is_empty() {
        buf.set_string(
            list_area.x + 2,
            list_area.y,
            if wifi.radio_enabled {
                "No networks cached (press R to scan)"
            } else {
                "Wi-Fi radio disabled"
            },
            props.palette.dim_style(),
        );
        return;
    }

    let max_rows = list_area.height as usize;
    let sel_net = props.wifi_idx.saturating_sub(1);
    let scroll = sel_net.saturating_sub(max_rows.saturating_sub(1));
    let has_sb = wifi.networks.len() > max_rows;
    let row_w = list_area.width.saturating_sub(if has_sb { 1 } else { 0 });

    for (row_idx, net) in wifi.networks.iter().skip(scroll).take(max_rows).enumerate() {
        let abs = scroll + row_idx;
        let is_sel = props.wifi_idx == abs + 1;
        let y = list_area.y + row_idx as u16;
        if is_sel && focused {
            buf.set_style(
                Rect::new(list_area.x, y, row_w, 1),
                props.palette.row_highlight_style(),
            );
        }

        let sig_bars = match net.signal {
            75..=100 => "▂▄▆█",
            50..=74 => "▂▄▆ ",
            25..=49 => "▂▄  ",
            _ => "▂   ",
        };
        let lock = if net.security.is_empty() || net.security == "--" {
            " "
        } else {
            props.icons.lock
        };
        let ssid_w = row_w.saturating_sub(16) as usize;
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
                if net.in_use {
                    format!("{} ", props.icons.active_dot)
                } else {
                    "  ".into()
                },
                Style::default().fg(props.palette.success),
            ),
            Span::styled(
                sig_bars,
                Style::default().fg(props.palette.signal_color(net.signal)),
            ),
            Span::styled(format!(" {} ", lock), props.palette.dim_style()),
            Span::styled(
                truncate_chars(&net.ssid, ssid_w),
                if net.in_use || is_sel {
                    props.palette.text_style().add_modifier(Modifier::BOLD)
                } else {
                    props.palette.text_style()
                },
            ),
        ]);
        buf.set_line(list_area.x, y, &line, row_w);
    }
    if has_sb {
        draw_scrollbar(
            buf,
            list_area,
            wifi.networks.len(),
            max_rows,
            scroll,
            props.palette,
        );
    }
}

fn render_bluetooth_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &MediaNetViewProps<'_>,
    focused: bool,
) {
    let hint = focused.then(|| hint_spans(&[("Enter", "Toggle Power/Conn")], props.palette));

    let title = format!("³ {} Bluetooth & RFKill", props.icons.bluetooth);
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

    let bt = &props.tools.bluetooth;
    let rfkill_rows = props.tools.rfkill.len().min(4) as u16;
    let rfkill_block_h = if inner.height >= rfkill_rows + 5 {
        rfkill_rows + 2
    } else {
        rfkill_rows + 1
    };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(rfkill_block_h),
        ])
        .split(inner);

    // Row 0: Adapter power toggle (idx 0)
    let sel_power = props.bt_idx == 0;
    if sel_power && focused {
        buf.set_style(chunks[0], props.palette.row_highlight_style());
    }
    let pwr_badge = if bt.powered {
        Span::styled(
            "● Powered ON",
            Style::default()
                .fg(props.palette.success)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            "○ Powered OFF",
            Style::default()
                .fg(props.palette.danger)
                .add_modifier(Modifier::BOLD),
        )
    };
    let hdr = Line::from(vec![
        Span::styled(
            if sel_power && focused { " ▶ " } else { "   " },
            props.palette.highlight_style(),
        ),
        Span::styled(
            truncate_chars(&bt.controller_name, 14),
            props.palette.text_style(),
        ),
        Span::raw(" "),
        pwr_badge,
    ]);
    buf.set_line(chunks[0].x, chunks[0].y, &hdr, chunks[0].width);

    // Row 1: Paired devices (idx 1+)
    let dev_area = chunks[1];
    if bt.devices.is_empty() {
        buf.set_string(
            dev_area.x + 2,
            dev_area.y,
            "No paired Bluetooth devices",
            props.palette.dim_style(),
        );
    } else {
        let max_rows = dev_area.height as usize;
        let sel_dev = props.bt_idx.saturating_sub(1);
        let scroll = sel_dev.saturating_sub(max_rows.saturating_sub(1));

        for (row_idx, dev) in bt.devices.iter().skip(scroll).take(max_rows).enumerate() {
            let abs = scroll + row_idx;
            let is_sel = props.bt_idx == abs + 1;
            let y = dev_area.y + row_idx as u16;
            if is_sel && focused {
                buf.set_style(
                    Rect::new(dev_area.x, y, dev_area.width, 1),
                    props.palette.row_highlight_style(),
                );
            }
            let name_w = dev_area.width.saturating_sub(10) as usize;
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
                        if dev.connected {
                            props.icons.bluetooth_conn
                        } else {
                            props.icons.bluetooth
                        }
                    ),
                    Style::default().fg(if dev.connected {
                        props.palette.primary
                    } else {
                        props.palette.text_dim
                    }),
                ),
                Span::styled(
                    truncate_chars(&dev.name, name_w),
                    if dev.connected || is_sel {
                        props.palette.text_style().add_modifier(Modifier::BOLD)
                    } else {
                        props.palette.dim_style()
                    },
                ),
            ]);
            buf.set_line(dev_area.x, y, &line, dev_area.width);
        }
    }

    // Row 2: RFKill Radio Switch Summary
    let rf_area = chunks[2];
    if rf_area.height >= 2 {
        let (hdr_y, list_start) = if rf_area.height >= rfkill_rows + 2 {
            draw_divider(buf, rf_area, rf_area.y, props.palette);
            (rf_area.y + 1, rf_area.y + 2)
        } else {
            (rf_area.y, rf_area.y + 1)
        };
        buf.set_string(
            rf_area.x + 1,
            hdr_y,
            "RFKill Radios:",
            props.palette.dim_style(),
        );
        for (i, dev) in props
            .tools
            .rfkill
            .iter()
            .take(rfkill_rows as usize)
            .enumerate()
        {
            let y = list_start + i as u16;
            if y >= rf_area.bottom() {
                break;
            }
            let blocked = dev.soft_blocked || dev.hard_blocked;
            let status_txt = if dev.hard_blocked {
                "HARD BLOCKED"
            } else if dev.soft_blocked {
                "SOFT BLOCKED"
            } else {
                "CLEAR"
            };
            let line = Line::from(vec![
                Span::styled(
                    format!("   {:<10} ", truncate_chars(&dev.name, 10)),
                    props.palette.dim_style(),
                ),
                Span::styled(
                    status_txt,
                    Style::default().fg(if blocked {
                        props.palette.danger
                    } else {
                        props.palette.success
                    }),
                ),
            ]);
            buf.set_line(rf_area.x, y, &line, rf_area.width);
        }
    }
}
