use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use crate::audio_fft::{MprisState, SpectrumState, SPECTRUM_BANDS};
use crate::cli_tools::{ToolsState, WifiBand};
use crate::telemetry::{TelemetryHistory, TelemetrySnapshot};
use crate::ui::animation::{
    draw_divider, draw_scrollbar, draw_smooth_bar, format_bytes_compact, format_rate_kbs, lerp_rgb,
    pulse_color, truncate_chars,
};
use crate::ui::icons::{GlyphMode, IconSet};
use crate::ui::theme::ThemePalette;
use crate::ui::widgets::{hint_spans, render_panel_block};
use crate::ui::wifi_graph::{
    filtered_wifi_indices, render_wifi_visualizer, signal_to_dbm, WifiFilterMode, WifiRfBandView,
    WifiScopeMode, WifiSortMode, WifiVisualizerProps,
};

/// Clickable hitboxes exposed by Tab 3 (Media & Net).
#[derive(Debug, Clone, Default)]
pub struct MediaNetHitboxes {
    pub wifi_mode_chip_rect: Rect,
    pub wifi_sub_chip_rect: Rect,
    pub wifi_filter_chip_rect: Rect,
    pub wifi_sort_chip_rect: Rect,
    pub wifi_scan_chip_rect: Rect,
    pub wifi_radio_rect: Rect,
    pub wifi_row_rects: Vec<(Rect, usize)>,
}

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
    pub net_rx_anim: f32,
    pub net_tx_anim: f32,
    pub telemetry_pulse_age: f32,
    pub wifi_scan_age: f32,
    pub scrub_offset: Option<usize>,
    pub wifi_scope_mode: WifiScopeMode,
    pub wifi_rf_band: WifiRfBandView,
    pub wifi_net_log_scale: bool,
    pub wifi_filter: WifiFilterMode,
    pub wifi_sort: WifiSortMode,
    pub wifi_pass_prompt: Option<(&'a str, usize)>,
    pub net_session_rx_bytes: u64,
    pub net_session_tx_bytes: u64,
    pub phase_secs: f32,
    pub reduced_motion: bool,
    pub glyph_mode: GlyphMode,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
}

/// Render Tab 3 (Media & Net) as a 3-column interactive deck (or zoomed panel) and return panel Rects.
pub fn render_media_net_view(
    area: Rect,
    buf: &mut Buffer,
    props: &MediaNetViewProps<'_>,
    hitboxes: &mut MediaNetHitboxes,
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
            1 => render_wifi_panel(area, buf, props, true, hitboxes),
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
    render_wifi_panel(cols[1], buf, props, props.focused_panel == 1, hitboxes);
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

fn render_wifi_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &MediaNetViewProps<'_>,
    focused: bool,
    hitboxes: &mut MediaNetHitboxes,
) {
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let swatch_line = if ascii { "-" } else { "━" };
    let mut bottom_spans = vec![Span::raw(" ")];

    if focused {
        if props.wifi_pass_prompt.is_some() {
            bottom_spans.push(Span::styled("Enter", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Auth ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("Esc", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Cancel ", props.palette.dim_style()));
        } else if props.scrub_offset.is_some() && props.wifi_scope_mode == WifiScopeMode::NetScope {
            bottom_spans.push(Span::styled("←/→", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scrub ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("Enter/0", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Live ", props.palette.dim_style()));
        } else if area.width >= 60 {
            bottom_spans.push(Span::styled("Enter", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Conn ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("R", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scan ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" View ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("b", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Flt ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("o", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Sort ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("x", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Disc ", props.palette.dim_style()));
        } else if area.width >= 42 {
            bottom_spans.push(Span::styled("Enter", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Conn ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("R", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scan ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" View ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("b", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Flt ", props.palette.dim_style()));
        } else {
            bottom_spans.push(Span::styled("Enter", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Conn ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("R", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scan ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" View ", props.palette.dim_style()));
        }
    }

    if !focused || area.width >= 76 {
        match props.wifi_scope_mode {
            WifiScopeMode::RfSpectrum => {
                bottom_spans.push(Span::styled(
                    format!("{swatch_line} "),
                    Style::default()
                        .fg(props.palette.success)
                        .add_modifier(Modifier::BOLD),
                ));
                bottom_spans.push(Span::styled("Active", props.palette.dim_style()));
                bottom_spans.push(Span::styled(
                    format!(" {swatch_line} "),
                    Style::default()
                        .fg(props.palette.accent)
                        .add_modifier(Modifier::BOLD),
                ));
                bottom_spans.push(Span::styled("Lock", props.palette.dim_style()));
            }
            WifiScopeMode::NetScope => {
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
            }
            WifiScopeMode::SignalRadar => {
                bottom_spans.push(Span::styled(
                    format!("{} ", if ascii { "o" } else { "◉" }),
                    Style::default().fg(props.palette.success),
                ));
                bottom_spans.push(Span::styled("Active", props.palette.dim_style()));
                bottom_spans.push(Span::styled(
                    format!(" {} ", if ascii { "*" } else { "◈" }),
                    Style::default().fg(props.palette.accent),
                ));
                bottom_spans.push(Span::styled("Lock", props.palette.dim_style()));
            }
        }
        bottom_spans.push(Span::raw(" "));
    }

    let title = format!("² {} Wi-Fi & RF Scope (nmcli)", props.icons.wifi);
    let inner = render_panel_block(
        buf,
        area,
        &title,
        Some(Line::from(bottom_spans)),
        focused,
        props.wifi_pass_prompt.is_some(),
        props.phase_secs,
        props.reduced_motion,
        props.palette,
    );
    if inner.height < 4 || inner.width < 18 {
        return;
    }

    let wifi = &props.tools.wifi;
    let zoomed = props.zoomed_panel == Some(1);
    let scanning = props.wifi_scan_age < 4.0;
    let viz_h: u16 = if props.wifi_pass_prompt.is_some() && inner.height < 10 {
        0
    } else if zoomed && inner.height >= 20 {
        10
    } else if inner.height >= 18 {
        8
    } else if inner.height >= 13 {
        5
    } else if inner.height >= 8 {
        3
    } else {
        0
    };
    let show_inspector = props.wifi_pass_prompt.is_some() || inner.height >= 14;
    let show_toolbar = inner.height >= 12;

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),     // 0: Radio toggle + active AP
            Constraint::Length(1),     // 1: Link diag + Mode/Sub chips
            Constraint::Length(viz_h), // 2: Braille RF/Net/Radar Scope
            Constraint::Length(if show_inspector { 1 } else { 0 }), // 3: RF Inspector / Passphrase
            Constraint::Length(if show_toolbar { 1 } else { 0 }), // 4: Filter/Sort/Scan toolbar
            Constraint::Min(1),        // 5: Rich Multi-Column AP List
        ])
        .split(inner);

    // Row 0: Radio Toggle + Active SSID + Active Band/Ch/Sig Badge
    hitboxes.wifi_radio_rect = chunks[0];
    let sel_radio = props.wifi_idx == 0;
    if sel_radio && focused {
        buf.set_style(chunks[0], props.palette.row_highlight_style());
    }

    let beacon_sym = if ascii {
        if scanning || wifi.radio_enabled {
            "*"
        } else {
            "o"
        }
    } else if scanning {
        "◌"
    } else if wifi.radio_enabled {
        "◉"
    } else {
        "○"
    };
    let beacon_col = if props.palette.no_color {
        Color::Reset
    } else if scanning && !props.reduced_motion {
        pulse_color(
            props.palette.accent,
            props.palette.primary,
            props.phase_secs,
            2.4,
        )
    } else if wifi.radio_enabled {
        if props.reduced_motion {
            props.palette.success
        } else {
            pulse_color(
                props.palette.success,
                props.palette.primary,
                props.phase_secs,
                0.85,
            )
        }
    } else {
        props.palette.danger
    };
    let radio_badge = if scanning {
        Span::styled(
            format!("{beacon_sym} SCAN"),
            Style::default().fg(beacon_col).add_modifier(Modifier::BOLD),
        )
    } else if wifi.radio_enabled {
        Span::styled(
            format!("{beacon_sym} ON"),
            Style::default().fg(beacon_col).add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            format!("{beacon_sym} OFF"),
            Style::default().fg(beacon_col).add_modifier(Modifier::BOLD),
        )
    };

    let active_net = wifi.networks.iter().find(|n| n.in_use);
    let active_ssid = wifi.active_ssid.as_deref().unwrap_or("Disconnected");
    let active_meta = active_net
        .map(|n| {
            let band = n.band().short_label();
            if let Some(ch) = n.channel {
                format!(" {band}·{ch} {}%", n.signal)
            } else {
                format!(" {}%", n.signal)
            }
        })
        .unwrap_or_default();
    let meta_w = active_meta.chars().count();
    let ssid_max = (chunks[0].width as usize).saturating_sub(21 + meta_w);

    let mut row0_spans = vec![
        Span::styled(
            if sel_radio && focused {
                format!(" {} ", props.icons.cursor)
            } else {
                "   ".into()
            },
            props.palette.highlight_style(),
        ),
        Span::styled("Wi-Fi ", props.palette.text_style()),
        radio_badge,
        Span::styled(" · ", props.palette.dim_style()),
        Span::styled(
            truncate_chars(active_ssid, ssid_max.max(4)),
            Style::default()
                .fg(if wifi.active_ssid.is_some() {
                    props.palette.primary
                } else {
                    props.palette.text_dim
                })
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if !active_meta.is_empty() && chunks[0].width >= 30 {
        let sig_col = active_net
            .map(|n| props.palette.signal_color(n.signal))
            .unwrap_or(props.palette.primary);
        row0_spans.push(Span::styled(active_meta, Style::default().fg(sig_col)));
    }
    buf.set_line(
        chunks[0].x,
        chunks[0].y,
        &Line::from(row0_spans),
        chunks[0].width,
    );

    // Row 1: Link Diagnostics (iface, RX/TX LEDs, IPv4/Session) + Mode/Sub Control Chips
    let r1_y = chunks[1].y;
    let r1_w = chunks[1].width;
    let mode_lbl = format!("[{}]", props.wifi_scope_mode.short_label());
    let sub_lbl = match props.wifi_scope_mode {
        WifiScopeMode::RfSpectrum => format!("[{}]", props.wifi_rf_band.short_label()),
        WifiScopeMode::NetScope => {
            format!(
                "[{}]",
                if props.wifi_net_log_scale {
                    "LOG"
                } else {
                    "LIN"
                }
            )
        }
        WifiScopeMode::SignalRadar => {
            if ascii {
                "[SCAN]".into()
            } else {
                "[↻SCAN]".into()
            }
        }
    };
    let mode_w = mode_lbl.chars().count() as u16;
    let sub_w = sub_lbl.chars().count() as u16;
    let chips_w = mode_w + 1 + sub_w;
    let show_chips = r1_w >= chips_w + 8;

    if show_chips {
        let mode_x = chunks[1].right().saturating_sub(chips_w + 1);
        let sub_x = mode_x + mode_w + 1;
        hitboxes.wifi_mode_chip_rect = Rect::new(mode_x, r1_y, mode_w, 1);
        hitboxes.wifi_sub_chip_rect = Rect::new(sub_x, r1_y, sub_w, 1);
        buf.set_string(
            mode_x,
            r1_y,
            &mode_lbl,
            props.palette.badge_style(if focused {
                props.palette.primary
            } else {
                props.palette.accent
            }),
        );
        buf.set_string(
            sub_x,
            r1_y,
            &sub_lbl,
            props.palette.badge_style(match props.wifi_scope_mode {
                WifiScopeMode::RfSpectrum => props.palette.balanced,
                WifiScopeMode::NetScope if props.wifi_net_log_scale => props.palette.primary,
                WifiScopeMode::NetScope => props.palette.secondary,
                WifiScopeMode::SignalRadar => props.palette.accent,
            }),
        );
    }

    let left_avail = r1_w.saturating_sub(if show_chips { chips_w + 2 } else { 0 });
    let iface = wifi
        .active_device
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| (!props.telemetry.net_iface.is_empty()).then_some(&props.telemetry.net_iface))
        .unwrap_or("net");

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
    let mut r1_spans = vec![
        Span::styled(format!(" {iface} "), props.palette.dim_style()),
        Span::styled(
            format!("{rx_led} "),
            Style::default().fg(rx_led_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(rx_str.clone(), props.palette.text_style()),
        Span::raw(" "),
        Span::styled(
            format!("{tx_led} "),
            Style::default().fg(tx_led_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(tx_str.clone(), props.palette.text_style()),
    ];
    let used_r1 =
        1 + iface.chars().count() + 1 + 2 + rx_str.chars().count() + 1 + 2 + tx_str.chars().count();
    if let Some(ref ip) = wifi.ip4_address {
        let short_ip = if (left_avail as usize) >= used_r1 + ip.chars().count() + 4 {
            ip.as_str()
        } else {
            ip.split('/').next().unwrap_or(ip.as_str())
        };
        let tag = format!(" · {short_ip}");
        if used_r1 + tag.chars().count() <= left_avail as usize {
            r1_spans.push(Span::styled(tag, props.palette.dim_style()));
        }
    } else if props.net_session_rx_bytes > 0 || props.net_session_tx_bytes > 0 {
        let tag = if ascii {
            format!(
                " · v{} ^{}",
                format_bytes_compact(props.net_session_rx_bytes),
                format_bytes_compact(props.net_session_tx_bytes)
            )
        } else {
            format!(
                " · Σ↓{} ↑{}",
                format_bytes_compact(props.net_session_rx_bytes),
                format_bytes_compact(props.net_session_tx_bytes)
            )
        };
        if used_r1 + tag.chars().count() <= left_avail as usize {
            r1_spans.push(Span::styled(tag, props.palette.dim_style()));
        }
    }
    buf.set_line(chunks[1].x, r1_y, &Line::from(r1_spans), left_avail);

    // Filtered + Sorted AP list (shared across visualizer selection, inspector, toolbar & rows)
    let vis_indices = filtered_wifi_indices(wifi, props.wifi_filter, props.wifi_sort);
    let selected_net = props
        .wifi_idx
        .checked_sub(1)
        .and_then(|pos| vis_indices.get(pos))
        .and_then(|&idx| wifi.networks.get(idx));

    // Row 2: Multi-Mode Cybernetic RF / Net / Radar Visualizer
    if viz_h >= 2 && chunks[2].width >= 10 {
        let scrub_frame = props
            .scrub_offset
            .and_then(|k| props.history.sample_from_end(k));
        render_wifi_visualizer(
            chunks[2],
            buf,
            &WifiVisualizerProps {
                wifi,
                selected_ssid: selected_net.map(|n| n.ssid.as_str()),
                selected_channel: selected_net.and_then(|n| n.channel),
                selected_freq_mhz: selected_net.and_then(|n| n.freq_mhz),
                history: props.history,
                net_rx_live: props.net_rx_anim,
                net_tx_live: props.net_tx_anim,
                sample_pulse_age: props.telemetry_pulse_age,
                scan_age: props.wifi_scan_age,
                scrub_frame,
                mode: props.wifi_scope_mode,
                rf_band: props.wifi_rf_band,
                log_scale: props.wifi_net_log_scale,
                focused,
                zoomed,
                phase_secs: props.phase_secs,
                reduced_motion: props.reduced_motion,
                glyph_mode: props.glyph_mode,
                palette: props.palette,
            },
        );
    }

    // Row 3: Selected AP RF Inspector OR Inline Passphrase Entry Bar
    if show_inspector && chunks[3].height >= 1 {
        let insp_line = if let Some((ssid, pass_len)) = props.wifi_pass_prompt {
            let dots = "*".repeat(pass_len.min(20));
            let lock = if ascii { "KEY" } else { props.icons.lock };
            Line::from(vec![
                Span::styled(
                    format!(" {lock} Pass({}): ", truncate_chars(ssid, 14)),
                    props.palette.badge_style(props.palette.secondary),
                ),
                Span::styled(
                    format!("{dots}_"),
                    Style::default()
                        .fg(props.palette.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled("  Enter/Esc", props.palette.dim_style()),
            ])
        } else if props.wifi_idx == 0 {
            if wifi.active_ssid.is_some() {
                let mut parts = Vec::new();
                if let Some(ref ip) = wifi.ip4_address {
                    parts.push(ip.clone());
                }
                if let Some(ref gw) = wifi.gateway {
                    parts.push(format!("gw {gw}"));
                }
                if let Some(rate) = active_net.and_then(|n| n.rate_mbps) {
                    parts.push(format!("{rate}M"));
                }
                parts.push(format!("{} APs", wifi.aps.len().max(wifi.networks.len())));
                Line::from(vec![
                    Span::styled(" Link ", props.palette.badge_style(props.palette.primary)),
                    Span::styled(format!(" {}", parts.join(" · ")), props.palette.dim_style()),
                ])
            } else {
                Line::from(vec![
                    Span::styled(" Link ", props.palette.dim_style()),
                    Span::styled(
                        format!(
                            "Disconnected · {} APs · {} saved",
                            wifi.networks.len(),
                            wifi.saved_profiles.len()
                        ),
                        props.palette.dim_style(),
                    ),
                ])
            }
        } else if let Some(net) = selected_net {
            let band = net.band().short_label();
            let ch_part = net
                .channel
                .map(|c| format!("Ch{c}"))
                .unwrap_or_else(|| "Ch?".into());
            let freq_part = net
                .freq_mhz
                .map(|f| format!(" ({f}MHz)"))
                .unwrap_or_default();
            let dbm = signal_to_dbm(net.signal);
            let rate_part = net
                .rate_mbps
                .map(|r| format!(" · {r}M"))
                .unwrap_or_default();
            let saved_part = if net.saved {
                if ascii {
                    " · *Saved"
                } else {
                    " · ★Saved"
                }
            } else {
                ""
            };
            let bssid_part = if chunks[3].width >= 66 && !net.bssid.is_empty() {
                format!(" · {}", net.bssid)
            } else {
                String::new()
            };
            Line::from(vec![
                Span::styled(
                    format!(" {band} {ch_part}{freq_part}"),
                    Style::default()
                        .fg(props.palette.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(
                        " · {dbm}dBm{rate_part} · {}{saved_part}{bssid_part}",
                        net.security_short()
                    ),
                    props.palette.dim_style(),
                ),
            ])
        } else {
            Line::from(Span::styled(" No AP selected", props.palette.dim_style()))
        };
        buf.set_line(chunks[3].x, chunks[3].y, &insp_line, chunks[3].width);
    }

    // Row 4: AP Deck Toolbar (Count + Filter Chip + Sort Chip + Scan Chip)
    if show_toolbar && chunks[4].height >= 1 {
        let ty = chunks[4].y;
        let tw = chunks[4].width;
        let scan_lbl = if scanning {
            if ascii {
                "[SCAN..]"
            } else {
                "[◌SCAN]"
            }
        } else if ascii {
            "[Scan]"
        } else {
            "[↻Scan]"
        };
        let scan_w = scan_lbl.chars().count() as u16;
        if tw >= scan_w + 16 {
            let sx = chunks[4].right().saturating_sub(scan_w + 1);
            hitboxes.wifi_scan_chip_rect = Rect::new(sx, ty, scan_w, 1);
            let scan_col = if scanning {
                props.palette.accent
            } else {
                props.palette.primary
            };
            buf.set_string(sx, ty, scan_lbl, props.palette.badge_style(scan_col));
        }

        let left_max = chunks[4].right().saturating_sub(scan_w + 2);
        let mut cur_x = chunks[4].x + 1;
        let count_txt = if tw >= 40 {
            format!("APs ({}/{}) ", vis_indices.len(), wifi.networks.len())
        } else {
            format!("{}/{} ", vis_indices.len(), wifi.networks.len())
        };
        let cw = count_txt.chars().count() as u16;
        if cur_x + cw + 14 <= left_max {
            buf.set_string(cur_x, ty, &count_txt, props.palette.dim_style());
            cur_x += cw;
        }

        let flt_lbl = format!("[{}]", props.wifi_filter.short_label());
        let fw = flt_lbl.chars().count() as u16;
        if cur_x + fw <= left_max {
            hitboxes.wifi_filter_chip_rect = Rect::new(cur_x, ty, fw, 1);
            buf.set_string(
                cur_x,
                ty,
                &flt_lbl,
                props
                    .palette
                    .badge_style(if props.wifi_filter == WifiFilterMode::All {
                        props.palette.balanced
                    } else {
                        props.palette.accent
                    }),
            );
            cur_x += fw + 1;
        }

        let sort_txt = if ascii {
            props.wifi_sort.short_label_ascii()
        } else {
            props.wifi_sort.short_label()
        };
        let sort_lbl = format!("[{sort_txt}]");
        let sw = sort_lbl.chars().count() as u16;
        if cur_x + sw <= left_max {
            hitboxes.wifi_sort_chip_rect = Rect::new(cur_x, ty, sw, 1);
            buf.set_string(
                cur_x,
                ty,
                &sort_lbl,
                props.palette.badge_style(props.palette.secondary),
            );
        }
    }

    // Row 5: Rich Multi-Column AP List
    let list_area = chunks[5];
    if list_area.height == 0 {
        return;
    }
    if vis_indices.is_empty() {
        let msg = if !wifi.radio_enabled {
            "Wi-Fi radio disabled"
        } else if !wifi.networks.is_empty() {
            "No APs match filter (press b)"
        } else {
            "No networks cached (press R to scan)"
        };
        buf.set_string(list_area.x + 2, list_area.y, msg, props.palette.dim_style());
        return;
    }

    let max_rows = list_area.height as usize;
    let sel_pos = props.wifi_idx.saturating_sub(1).min(vis_indices.len() - 1);
    let scroll = sel_pos.saturating_sub(max_rows.saturating_sub(1));
    let has_sb = vis_indices.len() > max_rows;
    let row_w = list_area.width.saturating_sub(if has_sb { 1 } else { 0 });

    for (row_idx, &net_idx) in vis_indices.iter().skip(scroll).take(max_rows).enumerate() {
        let net = &wifi.networks[net_idx];
        let abs_pos = scroll + row_idx;
        let item_wifi_idx = abs_pos + 1;
        let is_sel = props.wifi_idx == item_wifi_idx;
        let y = list_area.y + row_idx as u16;
        let row_rect = Rect::new(list_area.x, y, row_w, 1);
        hitboxes.wifi_row_rects.push((row_rect, item_wifi_idx));

        if is_sel && focused {
            buf.set_style(row_rect, props.palette.row_highlight_style());
        }

        let sig_bars = if ascii {
            match net.signal {
                75..=100 => "####",
                50..=74 => "### ",
                25..=49 => "##  ",
                _ => "#   ",
            }
        } else {
            match net.signal {
                75..=100 => "▂▄▆█",
                50..=74 => "▂▄▆ ",
                25..=49 => "▂▄  ",
                _ => "▂   ",
            }
        };
        let lock = if net.security.is_empty() || net.security == "--" {
            " "
        } else {
            props.icons.lock
        };
        let saved_sym = if net.saved {
            if ascii {
                "*"
            } else {
                "★"
            }
        } else {
            " "
        };
        let active_dot_col = if net.in_use && !props.reduced_motion && !props.palette.no_color {
            pulse_color(
                props.palette.success,
                props.palette.primary,
                props.phase_secs,
                1.0,
            )
        } else {
            props.palette.success
        };

        let band = net.band();
        let band_col = match band {
            WifiBand::Band6 => props.palette.accent,
            WifiBand::Band5 => props.palette.primary,
            WifiBand::Band24 => props.palette.warning,
            WifiBand::Unknown => props.palette.text_dim,
        };
        let ch_tag = match (band, net.channel) {
            (WifiBand::Unknown, None) => String::new(),
            (_, Some(ch)) => format!("{}·{}", band.short_label(), ch),
            (b, None) => b.short_label().into(),
        };
        let extra_right = if row_w >= 64 {
            let rate = net
                .rate_mbps
                .map(|r| format!("{r:>4}M"))
                .unwrap_or_else(|| "   --".into());
            let dbm = format!("{:>4}dBm", signal_to_dbm(net.signal));
            let bssid = if zoomed && row_w >= 82 && !net.bssid.is_empty() {
                format!("  {}", net.bssid)
            } else {
                String::new()
            };
            format!(
                "  {ch_tag:<6} {rate} {dbm} {:<4}{bssid}",
                net.security_short()
            )
        } else if row_w >= 34 && !ch_tag.is_empty() {
            format!(" {ch_tag}")
        } else {
            String::new()
        };

        let right_w = extra_right.chars().count();
        let show_pct = row_w >= 30;
        let prefix_w = 3 + 2 + 4 + if show_pct { 4 } else { 0 } + 2 + 2;
        let ssid_max = (row_w as usize)
            .saturating_sub(prefix_w + right_w + 1)
            .max(4);
        let ssid_trunc = truncate_chars(&net.ssid, ssid_max);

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
                if net.in_use {
                    format!("{} ", props.icons.active_dot)
                } else {
                    "  ".into()
                },
                Style::default().fg(active_dot_col),
            ),
            Span::styled(
                sig_bars,
                Style::default().fg(props.palette.signal_color(net.signal)),
            ),
        ];
        if show_pct {
            spans.push(Span::styled(
                format!(" {:>2}%", net.signal.min(99)),
                props.palette.dim_style(),
            ));
        }
        spans.push(Span::styled(
            format!(" {saved_sym}"),
            Style::default().fg(if net.saved {
                props.palette.accent
            } else {
                props.palette.text_dim
            }),
        ));
        spans.push(Span::styled(format!("{lock} "), props.palette.dim_style()));
        spans.push(Span::styled(
            ssid_trunc.clone(),
            if net.in_use || is_sel {
                props.palette.text_style().add_modifier(Modifier::BOLD)
            } else {
                props.palette.text_style()
            },
        ));

        if right_w > 0 {
            let used = prefix_w + ssid_trunc.chars().count();
            let gap = (row_w as usize).saturating_sub(used + right_w + 1);
            if gap >= 1 {
                spans.push(Span::raw(" ".repeat(gap)));
                spans.push(Span::styled(extra_right, Style::default().fg(band_col)));
            }
        }
        buf.set_line(list_area.x, y, &Line::from(spans), row_w);
    }

    if has_sb {
        draw_scrollbar(
            buf,
            list_area,
            vis_indices.len(),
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
