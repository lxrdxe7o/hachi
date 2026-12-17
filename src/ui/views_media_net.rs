use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use crate::audio_fft::{MprisState, SpectrumState};
use crate::cli_tools::{ToolsState, WifiBand};
use crate::telemetry::{TelemetryHistory, TelemetrySnapshot};
use crate::ui::animation::{
    draw_divider, draw_scrollbar, format_bytes_compact, format_rate_kbs, lerp_rgb, pulse_color,
    truncate_chars,
};
use crate::ui::audio_viz::{
    draw_media_timeline_bar, draw_stream_meter_bar, draw_studio_fader_bar, format_db_compact,
    infer_audio_device_glyph, render_audio_visualizer, volume_pct_to_db, AudioVizMode,
    AudioVizProps, MediaTimelineProps, StreamMeterProps, StudioFaderProps,
};
use crate::ui::icons::{GlyphMode, IconSet};
use crate::ui::telemetry_graph::can_rgb_blend;
use crate::ui::theme::ThemePalette;
use crate::ui::widgets::{hint_spans, render_panel_block};
use crate::ui::wifi_graph::{
    filtered_wifi_indices, render_wifi_visualizer, signal_to_dbm, WifiFilterMode, WifiRfBandView,
    WifiScopeMode, WifiSortMode, WifiVisualizerProps,
};

/// Clickable hitboxes exposed by Tab 3 (Media & Net).
#[derive(Debug, Clone, Default)]
pub struct MediaNetHitboxes {
    // Panel 1: PipeWire Audio & Media
    pub audio_mode_chip_rect: Rect,
    pub audio_sub_chip_rect: Rect,
    pub audio_mpris_prev_rect: Rect,
    pub audio_mpris_play_rect: Rect,
    pub audio_mpris_next_rect: Rect,
    pub audio_mpris_player_rect: Rect,
    pub audio_mpris_bar_rect: Rect,
    pub audio_sink_mute_rect: Rect,
    pub audio_sink_bar_rect: Rect,
    pub audio_source_mute_rect: Rect,
    pub audio_source_bar_rect: Rect,
    pub audio_dev_toggle_rect: Rect,
    /// `(full_row_rect, inline_bar_rect, stream_index)`
    pub audio_stream_rects: Vec<(Rect, Rect, usize)>,
    /// `(full_row_rect, audio_idx)` for currently displayed Output/Input devices
    pub audio_device_rects: Vec<(Rect, usize)>,

    // Panel 2: Wi-Fi & Network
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
    pub audio_viz_mode: AudioVizMode,
    pub audio_viz_alt: bool,
    pub audio_show_sources: bool,
    pub audio_dragging_sink: bool,
    pub audio_dragging_source: bool,
    pub audio_dragging_stream: Option<usize>,
    pub mpris_dragging_seek: bool,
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
            0 => render_audio_panel(area, buf, props, true, hitboxes),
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

    render_audio_panel(cols[0], buf, props, props.focused_panel == 0, hitboxes);
    render_wifi_panel(cols[1], buf, props, props.focused_panel == 1, hitboxes);
    render_bluetooth_panel(cols[2], buf, props, props.focused_panel == 2);

    vec![cols[0], cols[1], cols[2]]
}

fn render_audio_panel(
    area: Rect,
    buf: &mut Buffer,
    props: &MediaNetViewProps<'_>,
    focused: bool,
    hitboxes: &mut MediaNetHitboxes,
) {
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let swatch = if ascii { "-" } else { "━" };
    let mut bottom_spans = vec![Span::raw(" ")];

    if focused {
        if area.width >= 58 {
            bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scope ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("b", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Style ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("←/→", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Vol ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("0", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Unity ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("i", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Out/In ", props.palette.dim_style()));
            if props.mpris.active {
                bottom_spans.push(Span::styled("p", props.palette.keycap_style()));
                bottom_spans.push(Span::styled(" Play ", props.palette.dim_style()));
            }
        } else if area.width >= 38 {
            bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scope ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("←/→", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Vol ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("i", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Dev ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("Enter", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Mute ", props.palette.dim_style()));
        } else {
            bottom_spans.push(Span::styled("v", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Scp ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("←/→", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Vol ", props.palette.dim_style()));
            bottom_spans.push(Span::styled("Enter", props.palette.keycap_style()));
            bottom_spans.push(Span::styled(" Mute ", props.palette.dim_style()));
        }
    } else {
        bottom_spans.push(Span::styled(
            format!("{swatch} "),
            Style::default()
                .fg(props.palette.primary)
                .add_modifier(Modifier::BOLD),
        ));
        bottom_spans.push(Span::styled("Audio", props.palette.dim_style()));
        bottom_spans.push(Span::styled(
            format!(" {swatch} "),
            Style::default()
                .fg(props.palette.secondary)
                .add_modifier(Modifier::BOLD),
        ));
        bottom_spans.push(Span::styled(
            props.audio_viz_mode.short_label(),
            props.palette.dim_style(),
        ));
        bottom_spans.push(Span::raw(" "));
    }

    let title = format!("¹ {} PipeWire Audio & Media", props.icons.audio);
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
    if inner.height < 6 || inner.width < 18 {
        return;
    }

    let audio = &props.tools.audio;
    let zoomed = props.zoomed_panel == Some(0);
    let spec_h = if zoomed && inner.height >= 20 {
        9
    } else if inner.height >= 21 {
        6
    } else if inner.height >= 15 {
        4
    } else if inner.height >= 9 {
        3
    } else {
        2
    };
    let mpris_h = if !props.mpris.active || inner.height < 9 {
        0
    } else if inner.height >= 12 {
        3
    } else {
        2
    };
    let out_h = if zoomed && inner.height >= 26 { 3 } else { 2 };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),       // 0: Live DSP beacon + Mode/Sub chips
            Constraint::Length(spec_h),  // 1: 60Hz Multi-Mode Braille Audio Scope
            Constraint::Length(mpris_h), // 2: MPRIS2 Deck + Acoustic Waveform Timeline
            Constraint::Length(out_h),   // 3: Studio Master Output Fader (0..150%)
            Constraint::Length(2),       // 4: Studio Mic Input Fader (0..100%)
            Constraint::Min(0),          // 5: Streams & Output/Input Routing Matrix
        ])
        .split(inner);

    // Row 0: DSP Telemetry Beacon + Mode/Sub Chips
    let r0 = chunks[0];
    let mode_lbl = format!("[{}]", props.audio_viz_mode.short_label());
    let sub_lbl = format!("[{}]", props.audio_viz_mode.sub_label(props.audio_viz_alt));
    let mode_w = mode_lbl.chars().count() as u16;
    let sub_w = sub_lbl.chars().count() as u16;
    let chips_w = mode_w + 1 + sub_w;
    let show_chips = r0.width >= chips_w + 8;

    let mut left_max = r0.right();
    if show_chips {
        let sub_x = r0.right().saturating_sub(sub_w + 1);
        let mode_x = sub_x.saturating_sub(mode_w + 1);
        hitboxes.audio_mode_chip_rect = Rect::new(mode_x, r0.y, mode_w, 1);
        hitboxes.audio_sub_chip_rect = Rect::new(sub_x, r0.y, sub_w, 1);
        buf.set_string(
            mode_x,
            r0.y,
            &mode_lbl,
            props.palette.badge_style(props.palette.primary),
        );
        buf.set_string(
            sub_x,
            r0.y,
            &sub_lbl,
            props.palette.badge_style(props.palette.secondary),
        );
        left_max = mode_x.saturating_sub(1);
    }

    let live_sig = props.spectrum.active_signal && !audio.sink_muted;
    let beacon_sym = if ascii {
        if audio.sink_muted {
            "x"
        } else if live_sig {
            "*"
        } else {
            "o"
        }
    } else if audio.sink_muted {
        "×"
    } else if live_sig {
        "◉"
    } else {
        "◌"
    };
    let beacon_col = if audio.sink_muted {
        props.palette.danger
    } else if live_sig {
        if props.reduced_motion {
            props.palette.success
        } else {
            pulse_color(
                props.palette.success,
                props.palette.accent,
                props.phase_secs,
                2.0,
            )
        }
    } else {
        props.palette.text_dim
    };
    let src_tag = if audio.sink_muted {
        "MUTE"
    } else if props.spectrum.source_label == "LIVE FFT" {
        "LIVE"
    } else if props.spectrum.source_label == "DEMO FFT" {
        "DEMO"
    } else if props.spectrum.source_label == "SILENT" {
        "STBY"
    } else {
        "IDLE"
    };
    let avail_left = left_max.saturating_sub(r0.x + 1) as usize;
    let db_tag = if avail_left >= 15 && !audio.sink_muted {
        format!(" {:>3.0}dB", props.spectrum.peak_db)
    } else {
        String::new()
    };
    let left_line = Line::from(vec![
        Span::raw(" "),
        Span::styled(
            format!("{beacon_sym} "),
            Style::default().fg(beacon_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            src_tag,
            Style::default().fg(beacon_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(db_tag, props.palette.dim_style()),
    ]);
    buf.set_line(r0.x, r0.y, &left_line, left_max.saturating_sub(r0.x));

    // Row 1: 60Hz Multi-Mode Braille Visualizer
    render_audio_visualizer(
        chunks[1],
        buf,
        &AudioVizProps {
            spectrum: props.spectrum,
            mode: props.audio_viz_mode,
            alt_style: props.audio_viz_alt,
            muted: audio.sink_muted,
            focused,
            zoomed,
            phase_secs: props.phase_secs,
            reduced_motion: props.reduced_motion,
            glyph_mode: props.glyph_mode,
            palette: props.palette,
        },
    );

    // Row 2: MPRIS2 Now Playing Deck + Waveform Scrub Timeline
    if mpris_h > 0 {
        render_mpris_deck(chunks[2], buf, props, hitboxes);
    }

    // Row 3: Master Output Studio Fader (0..150% + 100% Unity Detent)
    let panel_bg = props.palette.panel_bg(focused, false);
    render_master_output_strip(chunks[3], buf, props, focused, panel_bg, hitboxes);

    // Row 4: Mic Input Studio Fader (0..100%)
    render_mic_input_strip(chunks[4], buf, props, focused, panel_bg, hitboxes);

    // Row 5: Per-App Streams + Switchable Output/Input Devices Routing Matrix
    render_audio_routing_matrix(chunks[5], buf, props, focused, panel_bg, hitboxes);
}

fn fmt_mm_ss(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{:02}:{:02}", mins, rem)
}

fn render_mpris_deck(
    area: Rect,
    buf: &mut Buffer,
    props: &MediaNetViewProps<'_>,
    hitboxes: &mut MediaNetHitboxes,
) {
    if area.height < 2 || area.width < 16 {
        return;
    }
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let mpris = props.mpris;
    let playing = mpris.status == "Playing";
    let icon = if ascii {
        if playing {
            ">"
        } else {
            "||"
        }
    } else if playing {
        "▶"
    } else {
        "⏸"
    };
    let icon_col = if playing {
        if props.reduced_motion {
            props.palette.success
        } else {
            pulse_color(
                props.palette.success,
                props.palette.accent,
                props.phase_secs,
                1.6,
            )
        }
    } else {
        props.palette.accent
    };

    // Right-aligned transport pills: [«][▶][»] (2+2+2 = 6 cols)
    let trans_w = 6u16;
    let rx = area.right().saturating_sub(trans_w + 1);
    if area.width >= trans_w + 12 {
        let prev_sym = if ascii { "< " } else { "« " };
        let play_sym = if ascii {
            if playing {
                "| "
            } else {
                "> "
            }
        } else if playing {
            "⏸ "
        } else {
            "▶ "
        };
        let next_sym = if ascii { "> " } else { "» " };

        hitboxes.audio_mpris_prev_rect = Rect::new(rx, area.y, 2, 1);
        hitboxes.audio_mpris_play_rect = Rect::new(rx + 2, area.y, 2, 1);
        hitboxes.audio_mpris_next_rect = Rect::new(rx + 4, area.y, 2, 1);

        buf.set_string(rx, area.y, prev_sym, props.palette.dim_style());
        buf.set_string(
            rx + 2,
            area.y,
            play_sym,
            Style::default().fg(icon_col).add_modifier(Modifier::BOLD),
        );
        buf.set_string(rx + 4, area.y, next_sym, props.palette.dim_style());
    }

    let player_txt = if mpris.player_count > 1 {
        format!(
            "({}×{})",
            truncate_chars(&mpris.player_name, 5),
            mpris.player_count
        )
    } else {
        format!("({})", truncate_chars(&mpris.player_name, 7))
    };
    let pw = player_txt.chars().count() as u16;
    let right_limit = if area.width >= trans_w + 12 {
        rx.saturating_sub(1)
    } else {
        area.right().saturating_sub(1)
    };
    let show_player = right_limit > area.x + pw + 9;
    let player_x = right_limit.saturating_sub(pw);
    if show_player {
        hitboxes.audio_mpris_player_rect = Rect::new(player_x, area.y, pw, 1);
        buf.set_string(
            player_x,
            area.y,
            &player_txt,
            Style::default().fg(if mpris.player_count > 1 {
                props.palette.secondary
            } else {
                props.palette.text_dim
            }),
        );
    }

    let track_label = if mpris.artist.is_empty() {
        mpris.title.clone()
    } else {
        format!("{} — {}", mpris.title, mpris.artist)
    };
    let title_limit = if show_player {
        player_x.saturating_sub(area.x + 5) as usize
    } else {
        right_limit.saturating_sub(area.x + 4) as usize
    };
    let line0 = Line::from(vec![
        Span::styled(
            format!(" {icon} "),
            Style::default().fg(icon_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            truncate_chars(&track_label, title_limit),
            props.palette.text_style().add_modifier(Modifier::BOLD),
        ),
    ]);
    buf.set_line(
        area.x,
        area.y,
        &line0,
        if show_player {
            player_x.saturating_sub(area.x)
        } else {
            right_limit.saturating_sub(area.x)
        },
    );

    // Row 1: Symmetrical Braille Acoustic Waveform Scrub Bar + mm:ss
    let pos = mpris.position_secs;
    let len = mpris.length_secs.max(1);
    let ratio = (pos as f32 / len as f32).clamp(0.0, 1.0);
    let time_str = if area.width >= 36 {
        format!(" {}/{} ", fmt_mm_ss(pos), fmt_mm_ss(mpris.length_secs))
    } else {
        format!(" {}/{}", fmt_mm_ss(pos), fmt_mm_ss(mpris.length_secs))
    };
    let tw = time_str.chars().count() as u16;
    let bar_x = area.x + 1;
    let bar_w = area.width.saturating_sub(tw + 2);
    if bar_w >= 6 {
        let bar_rect = Rect::new(bar_x, area.y + 1, bar_w, 1);
        hitboxes.audio_mpris_bar_rect = bar_rect;

        let mut hasher = DefaultHasher::new();
        mpris.title.hash(&mut hasher);
        mpris.artist.hash(&mut hasher);
        mpris.length_secs.hash(&mut hasher);
        let seed = hasher.finish();

        draw_media_timeline_bar(
            buf,
            bar_rect,
            &MediaTimelineProps {
                seed,
                progress: ratio,
                playing,
                vu_level: props.spectrum.vu_level,
                beat_pulse: props.spectrum.beat_pulse,
                dragging: props.mpris_dragging_seek,
                phase_secs: props.phase_secs,
                reduced_motion: props.reduced_motion,
                glyph_mode: props.glyph_mode,
                palette: props.palette,
            },
        );
        buf.set_string(
            bar_x + bar_w + 1,
            area.y + 1,
            &time_str,
            props.palette.dim_style(),
        );
    } else {
        buf.set_string(area.x + 1, area.y + 1, &time_str, props.palette.dim_style());
    }

    if area.height >= 3 {
        draw_divider(buf, area, area.y + 2, props.palette);
    }
}

fn render_master_output_strip(
    area: Rect,
    buf: &mut Buffer,
    props: &MediaNetViewProps<'_>,
    focused: bool,
    panel_bg: Color,
    hitboxes: &mut MediaNetHitboxes,
) {
    if area.height == 0 || area.width < 12 {
        return;
    }
    let audio = &props.tools.audio;
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let sel_spk = props.audio_idx == 0;
    let header_rect = Rect::new(area.x, area.y, area.width, 1);
    if sel_spk && focused {
        buf.set_style(header_rect, props.palette.row_highlight_style());
    }

    let mute_icon = if audio.sink_muted {
        props.icons.cross
    } else {
        props.icons.audio
    };
    hitboxes.audio_sink_mute_rect = Rect::new(area.x + 2, area.y, 3, 1);

    let pct_val = if props.audio_dragging_sink {
        audio.sink_volume
    } else {
        props.sink_vol_anim.round().clamp(0.0, 150.0) as u8
    };
    let db_str = if audio.sink_muted {
        "MUTED".to_string()
    } else if area.width >= 28 {
        format!(
            "{}% {}",
            audio.sink_volume,
            format_db_compact(volume_pct_to_db(pct_val))
        )
    } else {
        format!("{}%", audio.sink_volume)
    };
    let status_col = if audio.sink_muted {
        props.palette.danger
    } else if audio.sink_volume > 100 {
        props.palette.warning
    } else {
        props.palette.primary
    };

    let line = Line::from(vec![
        Span::styled(
            if sel_spk && focused {
                format!(" {}", props.icons.cursor)
            } else {
                "  ".into()
            },
            props.palette.highlight_style(),
        ),
        Span::styled(
            format!(" {mute_icon} "),
            Style::default()
                .fg(if audio.sink_muted {
                    props.palette.danger
                } else {
                    props.palette.primary
                })
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "Output ",
            if sel_spk {
                props.palette.text_style().add_modifier(Modifier::BOLD)
            } else {
                props.palette.dim_style()
            },
        ),
        Span::styled(
            db_str,
            Style::default().fg(status_col).add_modifier(Modifier::BOLD),
        ),
    ]);
    buf.set_line(area.x, area.y, &line, area.width);

    // Live micro-VU burst on right of header row when wide
    if area.width >= 28 && !audio.sink_muted && !ascii {
        const PIPS: [&str; 4] = ["·", "▁", "▃", "▆"];
        let vu = props.spectrum.vu_level.clamp(0.0, 1.0);
        let vx = area.right().saturating_sub(4);
        for k in 0..3usize {
            let thr = (k as f32 + 0.5) / 3.0;
            let idx = if vu >= thr {
                3
            } else if vu >= thr - 0.25 {
                2
            } else if vu >= thr - 0.45 {
                1
            } else {
                0
            };
            let pcol = if idx == 0 {
                props.palette.border
            } else if k == 2 {
                props.palette.accent
            } else {
                props.palette.primary
            };
            buf.set_string(vx + k as u16, area.y, PIPS[idx], Style::default().fg(pcol));
        }
    }

    if area.height >= 2 && area.width > 5 {
        let bar = Rect::new(area.x + 2, area.y + 1, area.width.saturating_sub(3), 1);
        hitboxes.audio_sink_bar_rect = bar;
        draw_studio_fader_bar(
            buf,
            bar,
            &StudioFaderProps {
                value: if props.audio_dragging_sink {
                    audio.sink_volume as f32
                } else {
                    props.sink_vol_anim
                },
                max_val: 150.0,
                unity_pct: Some(100.0),
                muted: audio.sink_muted,
                focused: sel_spk && focused,
                dragging: props.audio_dragging_sink,
                vu_level: props.spectrum.vu_level,
                beat_pulse: props.spectrum.beat_pulse,
                start_color: props.palette.primary,
                mid_color: props.palette.secondary,
                end_color: props.palette.accent,
                bg_color: panel_bg,
                phase_secs: props.phase_secs,
                reduced_motion: props.reduced_motion,
                glyph_mode: props.glyph_mode,
                palette: props.palette,
            },
        );
    }

    if area.height >= 3 && area.width >= 26 {
        let ry = area.y + 2;
        let bx = area.x + 3;
        let bw = area.width.saturating_sub(5);
        buf.set_string(bx, ry, "0%", props.palette.dim_style());
        let u_pos = bx + ((bw as f32 * (100.0 / 150.0)).round() as u16).saturating_sub(2);
        if u_pos > bx + 3 && u_pos + 5 < bx + bw {
            buf.set_string(
                u_pos,
                ry,
                "100%┆",
                Style::default().fg(props.palette.warning),
            );
        }
        buf.set_string(
            bx + bw.saturating_sub(4),
            ry,
            "150%",
            Style::default().fg(props.palette.danger),
        );
    }
}

fn render_mic_input_strip(
    area: Rect,
    buf: &mut Buffer,
    props: &MediaNetViewProps<'_>,
    focused: bool,
    panel_bg: Color,
    hitboxes: &mut MediaNetHitboxes,
) {
    if area.height == 0 || area.width < 12 {
        return;
    }
    let audio = &props.tools.audio;
    let sel_mic = props.audio_idx == 1;
    if sel_mic && focused {
        buf.set_style(
            Rect::new(area.x, area.y, area.width, 1),
            props.palette.row_highlight_style(),
        );
    }

    let mute_icon = if audio.source_muted {
        props.icons.cross
    } else {
        props.icons.mic
    };
    hitboxes.audio_source_mute_rect = Rect::new(area.x + 2, area.y, 3, 1);

    let db_str = if audio.source_muted {
        "MUTED".to_string()
    } else if area.width >= 28 {
        format!(
            "{}% {}",
            audio.source_volume,
            format_db_compact(volume_pct_to_db(audio.source_volume))
        )
    } else {
        format!("{}%", audio.source_volume)
    };
    let status_col = if audio.source_muted {
        props.palette.warning
    } else {
        props.palette.success
    };

    let mut spans = vec![
        Span::styled(
            if sel_mic && focused {
                format!(" {}", props.icons.cursor)
            } else {
                "  ".into()
            },
            props.palette.highlight_style(),
        ),
        Span::styled(
            format!(" {mute_icon} "),
            Style::default().fg(status_col).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "Mic    ",
            if sel_mic {
                props.palette.text_style().add_modifier(Modifier::BOLD)
            } else {
                props.palette.dim_style()
            },
        ),
        Span::styled(
            db_str,
            Style::default().fg(status_col).add_modifier(Modifier::BOLD),
        ),
    ];

    if area.width >= 44 && !audio.source_name.is_empty() {
        spans.push(Span::styled(
            format!(
                " · {}",
                truncate_chars(&audio.source_name, area.width.saturating_sub(30) as usize)
            ),
            props.palette.dim_style(),
        ));
    }

    buf.set_line(area.x, area.y, &Line::from(spans), area.width);

    if area.height >= 2 && area.width > 5 {
        let bar = Rect::new(area.x + 2, area.y + 1, area.width.saturating_sub(3), 1);
        hitboxes.audio_source_bar_rect = bar;
        draw_studio_fader_bar(
            buf,
            bar,
            &StudioFaderProps {
                value: if props.audio_dragging_source {
                    audio.source_volume as f32
                } else {
                    props.source_vol_anim
                },
                max_val: 100.0,
                unity_pct: None,
                muted: audio.source_muted,
                focused: sel_mic && focused,
                dragging: props.audio_dragging_source,
                vu_level: if audio.source_muted {
                    0.0
                } else {
                    (props.source_vol_anim / 100.0) * 0.35
                },
                beat_pulse: 0.0,
                start_color: props.palette.success,
                mid_color: props.palette.primary,
                end_color: props.palette.accent,
                bg_color: panel_bg,
                phase_secs: props.phase_secs,
                reduced_motion: props.reduced_motion,
                glyph_mode: props.glyph_mode,
                palette: props.palette,
            },
        );
    }
}

enum AudioMatrixRow {
    StreamsHeader,
    Stream(usize),
    DevicesHeader,
    Device(usize),
}

fn render_audio_routing_matrix(
    area: Rect,
    buf: &mut Buffer,
    props: &MediaNetViewProps<'_>,
    focused: bool,
    panel_bg: Color,
    hitboxes: &mut MediaNetHitboxes,
) {
    if area.height < 2 {
        return;
    }
    draw_divider(buf, area, area.y, props.palette);
    let list_area = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(1),
    );
    if list_area.height == 0 {
        return;
    }

    let audio = &props.tools.audio;
    let ascii = props.glyph_mode == GlyphMode::Ascii;
    let rgb = can_rgb_blend(props.palette, panel_bg);
    let streams_len = audio.streams.len();
    let dev_count = if props.audio_show_sources {
        audio.sources.len()
    } else {
        audio.sinks.len()
    };

    let mut rows: Vec<AudioMatrixRow> = Vec::new();
    let mut selected_row_pos: Option<usize> = None;

    if streams_len > 0 {
        rows.push(AudioMatrixRow::StreamsHeader);
        for i in 0..streams_len {
            if props.audio_idx == 2 + i {
                selected_row_pos = Some(rows.len());
            }
            rows.push(AudioMatrixRow::Stream(i));
        }
    }
    rows.push(AudioMatrixRow::DevicesHeader);
    for d in 0..dev_count {
        let idx = 2 + streams_len + d;
        if props.audio_idx == idx {
            selected_row_pos = Some(rows.len());
        }
        rows.push(AudioMatrixRow::Device(d));
    }

    let visible = list_area.height as usize;
    let total_rows = rows.len();
    let mut scroll = 0usize;
    if let Some(sel_pos) = selected_row_pos {
        if sel_pos >= visible {
            scroll = sel_pos + 1 - visible;
        }
    }
    let has_scroll = total_rows > visible;
    let row_w = if has_scroll {
        list_area.width.saturating_sub(1)
    } else {
        list_area.width
    };
    let toggle_lbl = if props.audio_show_sources {
        format!("[In:{}]", audio.sources.len())
    } else {
        format!("[Out:{}]", audio.sinks.len())
    };
    let toggle_w = toggle_lbl.chars().count() as u16;
    let toggle_on_streams_header = streams_len > 0 && scroll == 0;

    for (vis_idx, row_item) in rows.iter().skip(scroll).take(visible).enumerate() {
        let y = list_area.y + vis_idx as u16;
        match row_item {
            AudioMatrixRow::StreamsHeader => {
                buf.set_string(
                    list_area.x + 1,
                    y,
                    format!("Streams ({})", streams_len),
                    props.palette.dim_style(),
                );
                if toggle_on_streams_header && row_w >= toggle_w + 13 {
                    let tx = list_area.x + row_w.saturating_sub(toggle_w + 1);
                    hitboxes.audio_dev_toggle_rect = Rect::new(tx, y, toggle_w, 1);
                    buf.set_string(
                        tx,
                        y,
                        &toggle_lbl,
                        props.palette.badge_style(if props.audio_show_sources {
                            props.palette.success
                        } else {
                            props.palette.primary
                        }),
                    );
                }
            }
            AudioMatrixRow::Stream(i) => {
                let Some(stream) = audio.streams.get(*i) else {
                    continue;
                };
                let idx = 2 + *i;
                let is_sel = props.audio_idx == idx;
                let is_drag = props.audio_dragging_stream == Some(*i);
                let row_rect = Rect::new(list_area.x, y, row_w, 1);
                if (is_sel && focused) || is_drag {
                    buf.set_style(row_rect, props.palette.row_highlight_style());
                }

                let active_stream = !stream.muted && !audio.sink_muted;
                let eq_sym = if ascii {
                    if active_stream {
                        "~"
                    } else {
                        "x"
                    }
                } else if !active_stream {
                    "×"
                } else if props.reduced_motion {
                    "♫"
                } else {
                    const BARS: [&str; 4] = ["▁", "▃", "▆", "▄"];
                    let ph = ((props.phase_secs * 9.0 + *i as f32 * 1.3) as usize) % 4;
                    BARS[ph]
                };
                let eq_col = if stream.muted {
                    props.palette.danger
                } else if active_stream {
                    props.palette.secondary
                } else {
                    props.palette.text_dim
                };

                let badge_txt = if stream.muted {
                    "MUTE".to_string()
                } else {
                    format!("{:>3}%", stream.volume)
                };
                let badge_col = if stream.muted {
                    props.palette.danger
                } else if stream.volume > 100 {
                    props.palette.warning
                } else {
                    props.palette.accent
                };

                let inline_bar_w: u16 = if row_w >= 34 {
                    8
                } else if row_w >= 26 {
                    6
                } else {
                    0
                };
                let fixed_left = 5u16; // " c eq "
                let fixed_right = 1 + badge_txt.len() as u16 + 1;
                let name_w = row_w
                    .saturating_sub(fixed_left + inline_bar_w + fixed_right + 1)
                    .max(5) as usize;

                let row_line = Line::from(vec![
                    Span::styled(
                        if is_sel && focused {
                            format!(" {} ", props.icons.cursor)
                        } else {
                            "   ".into()
                        },
                        props.palette.highlight_style(),
                    ),
                    Span::styled(format!("{eq_sym} "), Style::default().fg(eq_col)),
                    Span::styled(
                        format!(
                            "{:<w$} ",
                            truncate_chars(&stream.app_name, name_w),
                            w = name_w
                        ),
                        if is_sel {
                            props.palette.text_style().add_modifier(Modifier::BOLD)
                        } else {
                            props.palette.text_style()
                        },
                    ),
                ]);
                buf.set_line(list_area.x, y, &row_line, row_w);

                let bar_rect = if inline_bar_w >= 4 {
                    let bx = list_area.x + fixed_left + name_w as u16 + 1;
                    let r = Rect::new(bx, y, inline_bar_w, 1);
                    let act = if active_stream && !props.reduced_motion {
                        props.spectrum.vu_level * 0.7 + props.spectrum.beat_pulse * 0.3
                    } else {
                        0.0
                    };
                    draw_stream_meter_bar(
                        buf,
                        r,
                        &StreamMeterProps {
                            value: stream.volume as f32,
                            max_val: 150.0,
                            muted: stream.muted,
                            selected: is_sel && focused,
                            dragging: is_drag,
                            activity_pulse: act,
                            bg_color: if is_sel && focused && rgb {
                                lerp_rgb(panel_bg, props.palette.primary, 0.14)
                            } else {
                                panel_bg
                            },
                            glyph_mode: props.glyph_mode,
                            palette: props.palette,
                        },
                    );
                    r
                } else {
                    Rect::ZERO
                };

                let bx = list_area.x + row_w.saturating_sub(badge_txt.len() as u16 + 1);
                buf.set_string(
                    bx,
                    y,
                    &badge_txt,
                    Style::default().fg(badge_col).add_modifier(Modifier::BOLD),
                );
                hitboxes.audio_stream_rects.push((row_rect, bar_rect, *i));
            }
            AudioMatrixRow::DevicesHeader => {
                let hdr = if props.audio_show_sources {
                    "Input Devices"
                } else {
                    "Output Devices"
                };
                buf.set_string(list_area.x + 1, y, hdr, props.palette.dim_style());
                if (!toggle_on_streams_header || hitboxes.audio_dev_toggle_rect.width == 0)
                    && row_w >= toggle_w + 15
                {
                    let tx = list_area.x + row_w.saturating_sub(toggle_w + 1);
                    hitboxes.audio_dev_toggle_rect = Rect::new(tx, y, toggle_w, 1);
                    buf.set_string(
                        tx,
                        y,
                        &toggle_lbl,
                        props.palette.badge_style(if props.audio_show_sources {
                            props.palette.success
                        } else {
                            props.palette.primary
                        }),
                    );
                }
            }
            AudioMatrixRow::Device(d) => {
                let (name, is_default) = if props.audio_show_sources {
                    match audio.sources.get(*d) {
                        Some(s) => (s.name.as_str(), s.is_default),
                        None => continue,
                    }
                } else {
                    match audio.sinks.get(*d) {
                        Some(s) => (s.name.as_str(), s.is_default),
                        None => continue,
                    }
                };
                let item_idx = 2 + streams_len + *d;
                let is_sel = props.audio_idx == item_idx;
                let row_rect = Rect::new(list_area.x, y, row_w, 1);
                if is_sel && focused {
                    buf.set_style(row_rect, props.palette.row_highlight_style());
                }
                let hw_glyph = infer_audio_device_glyph(name, props.audio_show_sources, ascii);
                let dot_sym = if ascii {
                    if is_default {
                        "*"
                    } else {
                        "-"
                    }
                } else if is_default {
                    "◉"
                } else {
                    "○"
                };
                let dot_col = if is_default {
                    if !props.reduced_motion {
                        pulse_color(
                            props.palette.success,
                            props.palette.accent,
                            props.phase_secs,
                            1.5,
                        )
                    } else {
                        props.palette.success
                    }
                } else {
                    props.palette.text_dim
                };
                let max_name = row_w.saturating_sub(10) as usize;
                let line = Line::from(vec![
                    Span::styled(
                        if is_sel && focused {
                            format!(" {} ", props.icons.cursor)
                        } else {
                            "   ".into()
                        },
                        props.palette.highlight_style(),
                    ),
                    Span::styled(format!("{dot_sym} "), Style::default().fg(dot_col)),
                    Span::styled(
                        format!("{hw_glyph} "),
                        Style::default().fg(if is_default {
                            props.palette.primary
                        } else {
                            props.palette.text_dim
                        }),
                    ),
                    Span::styled(
                        truncate_chars(name, max_name),
                        if is_default || is_sel {
                            props.palette.text_style().add_modifier(Modifier::BOLD)
                        } else {
                            props.palette.dim_style()
                        },
                    ),
                ]);
                buf.set_line(list_area.x, y, &line, row_w);
                hitboxes.audio_device_rects.push((row_rect, item_idx));
            }
        }
    }

    if has_scroll {
        let sb_rect = Rect::new(
            list_area.right().saturating_sub(1),
            list_area.y,
            1,
            list_area.height,
        );
        draw_scrollbar(buf, sb_rect, total_rows, visible, scroll, props.palette);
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
