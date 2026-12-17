use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, Terminal};

use crate::app::{update_fan_point_monotonic, App, DragTarget, EditMode};
use crate::audio_fft::{
    compute_fft_bands, extract_triggered_waveform, pcm_s16le_to_f32, SpectrumState, FFT_SIZE,
    SPECTRUM_BANDS, WATERFALL_HISTORY, WAVEFORM_SAMPLES,
};
use crate::cli::{
    format_status_json, format_status_plain, format_status_tmux, format_status_waybar,
    generate_completions, json_escape, parse_args, CliAction, FanCliAction, LaunchOverrides,
    ProfileCliArg, ShellKind, StatusFormat,
};
use crate::cli_tools::{
    parse_bluetoothctl_devices, parse_bluetoothctl_show, parse_lsof_gpu_users, parse_nmcli_active,
    parse_nmcli_dev_ip, parse_nmcli_saved_wifi, parse_nmcli_wifi_aps, parse_nmcli_wifi_list,
    parse_nvidia_smi_apps, parse_nvidia_smi_query, parse_pactl_sink_inputs, parse_rfkill_list,
    parse_supergfx_modes, parse_tuned_list, parse_upower_info, parse_wpctl_sinks,
    parse_wpctl_sources, parse_wpctl_volume, split_nmcli_terse_fields, AudioSink, AudioSource,
    AudioStream, ToolAvailability, WifiBand, WifiNetwork, WifiState,
};
use crate::config::{parse_config, serialize_config, HachiConfig};
use crate::daemon::{
    aura_cli_args, format_fan_curve_data, format_rgb_hex, parse_asusctl_armoury_list,
    parse_asusctl_fan_curve, parse_powerprofilesctl_get, thermal_rgb_for_temp, AuraLinkMode,
    AuraMode, AuraSpeed, FanCurve, FanPoint, HardwareBackend, PowerProfile,
};
use crate::demo::DemoSim;
use crate::diagnostics::{
    base64_encode, build_diagnostic_json, build_diagnostic_markdown, evaluate_diagnostics,
    format_osc52_copy, format_osc8_link, AlertSeverity,
};
use crate::fonts::{
    build_font_entries, parse_alacritty_font, parse_fc_list_families, parse_foot_font,
    parse_ghostty_font, parse_gsettings_font, parse_kitty_font, update_alacritty_toml,
    update_foot_ini, update_ghostty_config, update_kitty_config, update_wezterm_lua,
    write_config_preserving_symlink, FontTarget,
};
use crate::processes::{
    build_visible_rows, format_bytes, format_cpu_time, parse_etc_passwd, parse_pid_io,
    parse_pid_stat, parse_pid_status, IoNiceClass, ProcessInfo, ProcessSnapshot, ProcessSortBy,
    ProcessSummary, ProcessViewOptions,
};
use crate::telemetry::{
    is_whole_physical_disk, mount_source_to_block_dev, parse_active_scheduler,
    parse_all_proc_net_dev, parse_proc_diskstats, parse_proc_meminfo, parse_proc_meminfo_detailed,
    parse_proc_net_dev, parse_proc_pressure, parse_proc_stat, BatteryTelemetry, DiskIoTelemetry,
    MemoryDetail, PowerSource, TelemetryHistory, TelemetrySnapshot,
};
use crate::toolbox::{
    fetch_disks, fetch_health, fetch_net, fetch_sysinfo, parse_apt_upgradable, parse_checkupdates,
    parse_df, parse_dnf_check_update, parse_failed_units, parse_fastfetch_logo,
    parse_fastfetch_pipe, parse_flatpak_updates, parse_ip_br_addr, parse_ip_route_default,
    parse_journal, parse_ping, parse_ss_listen, DiskUsage, ListenSocket,
};
use crate::ui::animation::{
    format_bytes_compact, format_rate_compact, format_rate_kbs, format_uptime, lerp_rgb,
    rotor_glyph, truncate_chars, SpringValue,
};
use crate::ui::audio_viz::{
    format_db_compact, infer_audio_device_glyph, map_pos_to_audio_volume, map_pos_to_mpris_secs,
    track_waveform_envelope, volume_pct_to_db,
};
use crate::ui::chassis::{ChassisBlueprint, ChassisNode};
use crate::ui::font_modal::{filter_font_entries, FontFilterTab};
use crate::ui::mem_net_graph::{
    invert_rate_norm, map_rate_norm, nice_power_ceiling, nice_rate_ceiling, MemNetGraphMode,
};
use crate::ui::storage_graph::{
    format_iops_compact, nice_disk_rate_ceiling, nice_iops_ceiling, sorted_disk_indices,
};
use crate::ui::telemetry_graph::{compute_ema, MonotoneSpline};
use crate::ui::theme::{parse_theme_toml, ThemePalette, ThemePreset};
use crate::ui::views_processes::ProcessModal;
use crate::ui::widgets::{filter_commands, ActiveTab};
use crate::ui::wifi_graph::{
    ap_azimuth_rad, filtered_wifi_indices, rf_channel_envelope, signal_to_dbm,
};
use crate::ui::{
    AmbientMode, AudioVizMode, GlyphMode, HeaderLogoStyle, IconSet, StorageScopeMode,
    StorageSortMode, UiDensity, WifiFilterMode, WifiRfBandView, WifiScopeMode, WifiSortMode,
};

#[test]
fn test_power_profile_cycle() {
    let mut profile = PowerProfile::Quiet;

    profile = profile.cycle_next();
    assert_eq!(profile, PowerProfile::Balanced);

    profile = profile.cycle_next();
    assert_eq!(profile, PowerProfile::Performance);

    profile = profile.cycle_next();
    assert_eq!(profile, PowerProfile::Quiet);
}

#[test]
fn test_power_profile_conversion() {
    assert_eq!(PowerProfile::from_u32(0), PowerProfile::Balanced);
    assert_eq!(PowerProfile::from_u32(1), PowerProfile::Performance);
    assert_eq!(PowerProfile::from_u32(2), PowerProfile::Quiet);
    assert_eq!(PowerProfile::from_u32(3), PowerProfile::Quiet);
    assert_eq!(PowerProfile::from_u32(99), PowerProfile::Balanced); // Fallback

    assert_eq!(PowerProfile::Balanced.to_u32(), 0);
    assert_eq!(PowerProfile::Performance.to_u32(), 1);
    assert_eq!(PowerProfile::Quiet.to_u32(), 3);
}

#[test]
fn test_fan_curve_default() {
    let curve = FanCurve::default_curve();
    assert!(!curve.enabled);
    assert_eq!(curve.cpu_curve.len(), 8);
    assert_eq!(curve.gpu_curve.len(), 8);

    assert_eq!(curve.cpu_curve[0], FanPoint { temp: 30, speed: 0 });
    assert_eq!(
        curve.cpu_curve[7],
        FanPoint {
            temp: 100,
            speed: 100
        }
    );
}

#[test]
fn test_fan_point_validity() {
    let point = FanPoint { temp: 30, speed: 0 };
    assert_eq!(point.temp, 30);
    assert_eq!(point.speed, 0);
}

#[test]
fn test_wpctl_parsers() {
    assert_eq!(parse_wpctl_volume("Volume: 0.88\n"), Some((88, false)));
    assert_eq!(
        parse_wpctl_volume("Volume: 1.00 [MUTED]\n"),
        Some((100, true))
    );
    assert_eq!(parse_wpctl_volume("Volume: 1.75"), Some((150, false)));
    assert_eq!(parse_wpctl_volume("invalid"), None);

    let status_sample = r#"
Audio
 ├─ Devices:
 │      44. Built-in Audio                      [alsa]
 ├─ Sinks:
 │  *   54. Built-in Audio Analog Stereo        [vol: 0.88]
 │      62. HDMI / DisplayPort Output           [vol: 1.00]
 ├─ Sources:
 │  *   55. Built-in Audio Analog Stereo        [vol: 1.00 MUTED]
Video
"#;
    let sinks = parse_wpctl_sinks(status_sample);
    assert_eq!(
        sinks,
        vec![
            AudioSink {
                id: 54,
                name: "Built-in Audio Analog Stereo".into(),
                is_default: true
            },
            AudioSink {
                id: 62,
                name: "HDMI / DisplayPort Output".into(),
                is_default: false
            }
        ]
    );
}

#[test]
fn test_nmcli_parsers() {
    let active = "xero-5:802-11-wireless:wlo1:activated\nlo:loopback:lo:activated\n";
    assert_eq!(
        parse_nmcli_active(active),
        (Some("xero-5".into()), Some("wlo1".into()))
    );

    let list = "\
*:xero-5:55:WPA1 WPA2
 :ZTE_2.4G_NJZZme:52:WPA2
 ::39:WPA2
 :xero-5:48:WPA2
 :CafeFree:80:--
";
    let nets = parse_nmcli_wifi_list(list);
    assert_eq!(nets.len(), 3);
    assert!(nets[0].in_use);
    assert_eq!(nets[0].ssid, "xero-5");
    assert_eq!(nets[0].signal, 55);
    assert_eq!(nets[1].ssid, "CafeFree");
    assert_eq!(nets[1].signal, 80);
}

#[test]
fn test_bluetooth_parsers() {
    let show = "\
Controller F4:26:79:2D:66:07 (public)
\tName: xe7o-dev
\tAlias: xe7o-dev
\tPowered: yes
";
    assert_eq!(parse_bluetoothctl_show(show), ("xe7o-dev".into(), true));

    let all = "\
Device 92:61:0C:27:04:AA HOCO EQ34 Plus ANC
Device 30:21:D4:55:52:BB A8
";
    let conn = "Device 30:21:D4:55:52:BB A8\n";
    let devs = parse_bluetoothctl_devices(all, conn);
    assert_eq!(devs.len(), 2);
    assert_eq!(devs[0].name, "A8");
    assert!(devs[0].connected);
    assert_eq!(devs[1].name, "HOCO EQ34 Plus ANC");
    assert!(!devs[1].connected);
}

#[test]
fn test_supergfx_tuned_rfkill_upower_parsers() {
    assert_eq!(
        parse_supergfx_modes("[Integrated, Hybrid]\n"),
        vec!["Integrated", "Hybrid"]
    );

    let tuned_list = "\
Available profiles:
- balanced                    - General non-specialized tuned profile
- throughput-performance      - Broadly applicable tuning
";
    let tuned = parse_tuned_list(
        tuned_list,
        "Current active profile: throughput-performance\n",
    );
    assert_eq!(tuned.active_profile, "throughput-performance");
    assert_eq!(
        tuned.available_profiles,
        vec!["balanced", "throughput-performance"]
    );

    let rf = "\
0: hci0: Bluetooth
\tSoft blocked: no
\tHard blocked: no
1: asus-wlan: Wireless LAN
\tSoft blocked: yes
\tHard blocked: no
";
    let rf_devs = parse_rfkill_list(rf);
    assert_eq!(rf_devs.len(), 2);
    assert!(!rf_devs[0].soft_blocked);
    assert!(rf_devs[1].soft_blocked);

    let up = "\
  battery
    model: ASUS Battery
    state: discharging
    time to empty: 4.2 hours
    technology: lithium-ion
";
    let info = parse_upower_info(up).unwrap();
    assert_eq!(info.model, "ASUS Battery");
    assert_eq!(info.technology, "lithium-ion");
    assert_eq!(info.time_to_empty.as_deref(), Some("4.2 hours"));
}

#[test]
fn test_asusctl_fan_curve_roundtrip() {
    let pts = vec![
        FanPoint { temp: 30, speed: 5 },
        FanPoint {
            temp: 60,
            speed: 40,
        },
        FanPoint {
            temp: 90,
            speed: 90,
        },
    ];
    let formatted = format_fan_curve_data(&pts);
    assert_eq!(formatted, "30c:5%,60c:40%,90c:90%");

    let sample = format!(
        "enabled: true\nfan: cpu\n{}\nfan: gpu\n30c:10%,90c:100%\n",
        formatted
    );
    let (enabled, cpu, gpu) = parse_asusctl_fan_curve(&sample).unwrap();
    assert!(enabled);
    assert_eq!(cpu, pts);
    assert_eq!(gpu.len(), 2);
    assert!(parse_asusctl_fan_curve("Error: UnknownInterface").is_none());
}

#[test]
fn test_telemetry_parsers_and_history() {
    let stat_a = "cpu  100 0 50 850 0 0 0 0\ncpu0 50 0 25 425 0 0 0 0\n";
    let stat_b = "cpu  150 0 75 875 0 0 0 0\ncpu0 80 0 35 435 0 0 0 0\n";
    let (agg_a, cores_a) = parse_proc_stat(stat_a);
    let (agg_b, cores_b) = parse_proc_stat(stat_b);
    let usage = agg_b.usage_since(&agg_a);
    assert!((usage - 75.0).abs() < 0.1);
    assert!((cores_b[0].usage_since(&cores_a[0]) - 80.0).abs() < 0.1);

    let meminfo = "\
MemTotal:       16384000 kB
MemFree:          500000 kB
MemAvailable:    8192000 kB
SwapTotal:       4096000 kB
SwapFree:        3072000 kB
";
    let (used, total, pct, swap_used, swap_total) = parse_proc_meminfo(meminfo);
    assert_eq!(total, 16000);
    assert_eq!(used, 8000);
    assert!((pct - 50.0).abs() < 0.1);
    assert_eq!(swap_total, 4000);
    assert_eq!(swap_used, 1000);

    let netdev = "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 9999999 100 0 0 0 0 0 0 9999999 100 0 0 0 0 0 0
  wlo1: 123456 100 0 0 0 0 0 0 654321 100 0 0 0 0 0 0
";
    let net = parse_proc_net_dev(netdev).unwrap();
    assert_eq!(net.iface, "wlo1");
    assert_eq!(net.rx_bytes, 123456);
    assert_eq!(net.tx_bytes, 654321);

    let mut hist = TelemetryHistory::new();
    let snap = TelemetrySnapshot {
        cpu_usage_pct: 42.0,
        cpu_temp_c: Some(61.0),
        ..Default::default()
    };
    for _ in 0..120 {
        hist.push_snapshot(&snap);
    }
    assert_eq!(hist.cpu.len(), 90);
    assert_eq!(hist.temp.len(), 90);
}

#[test]
fn test_animation_and_utf8_helpers() {
    let mut spring = SpringValue::standard(0.0);
    spring.set_target(100.0);
    for _ in 0..120 {
        spring.update(0.016);
    }
    assert!((spring.value() - 100.0).abs() < 0.5);

    spring.set_target(25.0);
    spring.update_or_snap(0.016, true);
    assert_eq!(spring.value(), 25.0);

    assert_eq!(
        lerp_rgb(
            ratatui::style::Color::Rgb(0, 100, 200),
            ratatui::style::Color::Rgb(100, 200, 100),
            0.5
        ),
        ratatui::style::Color::Rgb(50, 150, 150)
    );

    assert_eq!(truncate_chars("蜂 HACHI ❀ °C", 6), "蜂 HAC…");
    assert_eq!(format_uptime(2 * 86400 + 3 * 3600 + 5 * 60), "2d 3h 5m");
    assert_eq!(format_rate_kbs(2048.0), "2.0 MB/s");
    assert!(!rotor_glyph(1.23).is_empty());

    assert!(!filter_commands("quiet").is_empty());
    assert!(!filter_commands("bt").is_empty());
    assert!(filter_commands("zzzz_nonexistent_cmd").is_empty());
}

#[test]
fn test_render_all_tabs_modals_themes_and_sizes() {
    let mut app = App::new_detached();
    let sizes = [(140, 42), (100, 30), (80, 24), (40, 12)];

    for (w, h) in sizes {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        app.resize(w, h);

        for tab in ActiveTab::all() {
            app.active_tab = tab;
            for mode in AmbientMode::all() {
                if let Some(ref mut amb) = app.ambient {
                    amb.set_mode(mode);
                }
                app.tick(Duration::from_millis(16));
                terminal
                    .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                    .unwrap();
            }
        }

        // Theme cycling & modals at this size
        for preset in ThemePreset::all() {
            app.theme = ThemePalette::from_preset(preset);
            app.show_help = true;
            terminal
                .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                .unwrap();
            app.show_help = false;

            app.palette_modal.open = true;
            app.palette_modal.query = "wifi".into();
            terminal
                .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                .unwrap();
            app.palette_modal.open = false;
        }
    }
}

#[test]
fn test_app_interactions_and_shader_completion() {
    let mut app = App::new_detached();
    let backend = TestBackend::new(120, 36);
    let mut terminal = Terminal::new(backend).unwrap();

    // Initial render triggers boot cascade
    terminal
        .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();

    // Tab switching via keys
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    assert_eq!(app.active_tab, ActiveTab::Hardware);
    app.handle_key(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE));
    assert_eq!(app.active_tab, ActiveTab::MediaNet);
    app.handle_key(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE));
    assert_eq!(app.active_tab, ActiveTab::System);
    app.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    assert_eq!(app.active_tab, ActiveTab::Overview);

    // Battery edit flow
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)); // Focus battery
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.edit_mode, EditMode::Battery);
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.edit_mode, EditMode::None);

    // Command palette open, type, execute theme_cycle
    let initial_theme = app.theme.preset;
    app.handle_key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE));
    assert!(app.palette_modal.open);
    for ch in "theme".chars() {
        app.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!app.palette_modal.open);
    assert_ne!(app.theme.preset, initial_theme);

    // Run 40 frames to let active TachyonFX shaders advance and settle cleanly
    for _ in 0..40 {
        app.tick(Duration::from_millis(16));
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
    }

    // Mouse click on tab 3 hitbox
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 30,
        row: 5,
        modifiers: KeyModifiers::NONE,
    });
}

#[test]
fn test_proc_stat_parser_with_spaces_and_parens() {
    let line = "4201 (Web Content (foo)) R 1638 1638 1638 0 -1 4194304 120 0 0 0 150 45 0 0 15 -5 12 0 987654 1073741824 25600 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 3 0 0 0 0 0\n";
    let parsed = parse_pid_stat(line).unwrap();
    assert_eq!(parsed.pid, 4201);
    assert_eq!(parsed.comm, "Web Content (foo)");
    assert_eq!(parsed.state, 'R');
    assert_eq!(parsed.ppid, 1638);
    assert_eq!(parsed.utime, 150);
    assert_eq!(parsed.stime, 45);
    assert_eq!(parsed.priority, 15);
    assert_eq!(parsed.nice, -5);
    assert_eq!(parsed.threads, 12);
    assert_eq!(parsed.starttime, 987654);
    assert_eq!(parsed.vsize_bytes, 1073741824);
    assert_eq!(parsed.rss_pages, 25600);
}

#[test]
fn test_proc_status_io_passwd_parsers() {
    let status = "\
Name:\tfirefox
State:\tS (sleeping)
Uid:\t1000\t1000\t1000\t1000
VmRSS:\t204800 kB
VmSwap:\t1024 kB
RssAnon:\t150000 kB
RssFile:\t50000 kB
RssShmem:\t4800 kB
voluntary_ctxt_switches:\t512
nonvoluntary_ctxt_switches:\t34
";
    let st = parse_pid_status(status);
    assert_eq!(st.uid, 1000);
    assert_eq!(st.vm_rss_bytes, Some(204800 * 1024));
    assert_eq!(st.vm_swap_bytes, 1024 * 1024);
    assert_eq!(st.rss_anon_bytes, 150000 * 1024);
    assert_eq!(st.rss_file_bytes, 50000 * 1024);
    assert_eq!(st.rss_shmem_bytes, 4800 * 1024);
    assert_eq!(st.voluntary_ctxt_switches, 512);
    assert_eq!(st.nonvoluntary_ctxt_switches, 34);

    let io_txt = "rchar: 1000\nwchar: 500\nread_bytes: 8192\nwrite_bytes: 4096\n";
    assert_eq!(parse_pid_io(io_txt), (8192, 4096));

    let passwd = "root:x:0:0:root:/root:/bin/bash\nlxrdxe7o:x:1000:1000::/home/lxrdxe7o:/bin/zsh\n";
    let uids = parse_etc_passwd(passwd);
    assert_eq!(uids.get(&0).map(String::as_str), Some("root"));
    assert_eq!(uids.get(&1000).map(String::as_str), Some("lxrdxe7o"));
}

#[test]
fn test_process_filter_sort_and_tree_aggregation() {
    let snapshot = ProcessSnapshot {
        processes: vec![
            ProcessInfo {
                pid: 1,
                ppid: 0,
                name: "init".into(),
                cmdline: "/sbin/init".into(),
                user: "root".into(),
                threads: 1,
                cpu_pct_total: 1.0,
                mem_rss_bytes: 10 * 1024 * 1024,
                mem_pct: 1.0,
                ..Default::default()
            },
            ProcessInfo {
                pid: 100,
                ppid: 1,
                name: "browser".into(),
                cmdline: "/usr/bin/browser".into(),
                user: "alice".into(),
                threads: 8,
                cpu_pct_total: 5.0,
                mem_rss_bytes: 200 * 1024 * 1024,
                mem_pct: 20.0,
                ..Default::default()
            },
            ProcessInfo {
                pid: 101,
                ppid: 100,
                name: "tab-worker".into(),
                cmdline: "/usr/bin/browser --type=tab".into(),
                user: "alice".into(),
                threads: 4,
                cpu_pct_total: 20.0,
                mem_rss_bytes: 300 * 1024 * 1024,
                mem_pct: 30.0,
                ..Default::default()
            },
            ProcessInfo {
                pid: 102,
                ppid: 100,
                name: "gpu-helper".into(),
                cmdline: "/usr/bin/browser --type=gpu".into(),
                user: "alice".into(),
                threads: 2,
                cpu_pct_total: 3.0,
                mem_rss_bytes: 50 * 1024 * 1024,
                mem_pct: 5.0,
                ..Default::default()
            },
        ],
        summary: ProcessSummary {
            total: 4,
            num_cores: 4,
            mem_total_bytes: 1000 * 1024 * 1024,
            current_user: "alice".into(),
            ..Default::default()
        },
        detail: None,
    };

    // Filter with positive + !negated term
    let mut opts = ProcessViewOptions {
        filter: "browser !gpu".into(),
        ..Default::default()
    };
    let rows = build_visible_rows(&snapshot, &opts);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].info.pid, 101); // Highest CPU first

    // Reverse sort + per-core scaling
    opts.filter.clear();
    opts.user_only = true;
    opts.per_core_cpu = true;
    opts.sort_by = ProcessSortBy::Pid;
    opts.reverse = true;
    let rows = build_visible_rows(&snapshot, &opts);
    assert_eq!(
        rows.iter().map(|r| r.info.pid).collect::<Vec<_>>(),
        vec![102, 101, 100]
    );
    assert!((rows[1].display_cpu - 80.0).abs() < 0.01); // 20% * 4 cores = 80%

    // Tree mode with subtree aggregation and branch collapse
    let mut tree_opts = ProcessViewOptions {
        tree_mode: true,
        tree_aggregate: true,
        sort_by: ProcessSortBy::Cpu,
        ..Default::default()
    };
    let tree_rows = build_visible_rows(&snapshot, &tree_opts);
    assert_eq!(tree_rows.len(), 4);
    assert_eq!(tree_rows[1].info.pid, 100);
    assert!((tree_rows[1].display_cpu - 28.0).abs() < 0.01); // 5 + 20 + 3
    assert!(tree_rows[2].tree_prefix.contains("├─") || tree_rows[2].tree_prefix.contains("└─"));

    // Collapse pid 100 hides 101 & 102
    tree_opts.collapsed_pids.insert(100);
    let collapsed = build_visible_rows(&snapshot, &tree_opts);
    assert_eq!(collapsed.len(), 2);
    assert!(collapsed[1].is_collapsed);
}

#[test]
fn test_process_formatting_helpers() {
    assert_eq!(format_bytes(512), "512B");
    assert_eq!(format_bytes(4096), "4K");
    assert_eq!(format_bytes(15 * 1024 * 1024), "15.0M");
    assert_eq!(format_bytes(256 * 1024 * 1024), "256M");
    assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.0G");

    assert_eq!(format_cpu_time(75.0), "01:15");
    assert_eq!(format_cpu_time(3725.0), "1h02m");
}

#[test]
fn test_processes_tab_renders_all_modes_modals_and_interactions() {
    let mut app = App::new_detached();
    let sizes = [(140, 42), (100, 30), (80, 24), (40, 12)];

    // Render Tab 5 in flat, tree, filter, inspected, and all 3 modals across all terminal sizes
    app.handle_key(KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE));
    assert_eq!(app.active_tab, ActiveTab::Processes);

    for (w, h) in sizes {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        app.resize(w, h);

        // Flat + Inspected PID 4200
        app.proc_tab.options.tree_mode = false;
        app.proc_tab.inspected_pid = Some(4200);
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();

        // Tree + Filter Editing
        app.proc_tab.options.tree_mode = true;
        app.proc_tab.filter_editing = true;
        app.proc_tab.options.filter = "rust".into();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        app.proc_tab.filter_editing = false;
        app.proc_tab.options.filter.clear();

        // All 3 Modals
        for modal in [
            ProcessModal::ConfirmSignal {
                pid: 4200,
                name: "rust-analyzer".into(),
                signal: 15,
                signal_name: "SIGTERM",
            },
            ProcessModal::SignalPicker {
                pid: 4200,
                name: "rust-analyzer".into(),
                selected: 1,
                custom_input: "15".into(),
            },
            ProcessModal::PriorityEditor {
                pid: 4200,
                name: "rust-analyzer".into(),
                nice: -5,
                ionice_class: IoNiceClass::BestEffort,
                ionice_level: 3,
                active_row: 0,
            },
        ] {
            app.proc_tab.modal = modal;
            terminal
                .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                .unwrap();
        }
        app.proc_tab.modal = ProcessModal::None;
    }

    // Interactive key flow on Tab 5
    app.proc_tab.inspected_pid = None;
    app.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    assert!(app.proc_tab.filter_editing);
    app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!app.proc_tab.filter_editing);
    assert_eq!(app.proc_tab.options.filter, "h");

    app.handle_key(KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE));
    assert!(app.proc_tab.options.filter.is_empty());

    app.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE));
    assert!(!app.proc_tab.options.tree_mode);
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
    assert!(app.proc_tab.options.per_core_cpu);
    app.handle_key(KeyEvent::new(KeyCode::Char('M'), KeyModifiers::SHIFT));
    assert!(app.proc_tab.options.mem_as_percent);
    app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
    assert!(app.proc_tab.paused);
    app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
    assert!(!app.proc_tab.paused);

    // Open and close signal picker & priority editor via keys
    app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
    assert!(matches!(
        app.proc_tab.modal,
        ProcessModal::SignalPicker { .. }
    ));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.proc_tab.modal, ProcessModal::None);

    app.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
    assert!(matches!(
        app.proc_tab.modal,
        ProcessModal::PriorityEditor { .. }
    ));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.proc_tab.modal, ProcessModal::None);
}

#[test]
fn test_toolbox_parsers() {
    let ff_out = "\
lxrdxe7o@xe7o-dev
OS\tFedora Linux 44 (Workstation Edition) x86_64
Disk (/)\t251.84 GiB / 474.31 GiB (53%) - btrfs
Empty\t
";
    let (title, rows) = parse_fastfetch_pipe(ff_out);
    assert_eq!(title, "lxrdxe7o@xe7o-dev");
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[1],
        (
            "Disk (/)".into(),
            "251.84 GiB / 474.31 GiB (53%) - btrfs".into()
        )
    );

    let small_logo = "   ,'''''.  \n  |  ,.  |  \n   '''''    \n\n";
    assert_eq!(parse_fastfetch_logo(small_logo).len(), 3);
    let wide_logo = "x".repeat(33);
    assert!(parse_fastfetch_logo(&wide_logo).is_empty());

    let df_out = "\
Filesystem     Type     1B-blocks         Used        Avail Use% Mounted on
/dev/nvme0n1p3 btrfs 509291642880 270410133504 235349659648  54% /
/dev/nvme0n1p3 btrfs 509291642880 270410133504 235349659648  54% /home
/dev/nvme0n1p2 ext4    2073219072    556208128   1391185920  29% /boot
/dev/nvme0n1p1 vfat     602763264     21053440    581709824   4% /boot/efi
";
    let disks = parse_df(df_out);
    assert_eq!(disks.len(), 3);
    assert_eq!(disks[0].targets, vec!["/", "/home"]);
    assert_eq!(disks[0].pct, 54);

    let failed_out = "● foo.service loaded failed failed Foo Service\n  bar.service loaded failed failed Bar Daemon\n";
    let failed = parse_failed_units(failed_out, false);
    assert_eq!(failed.len(), 2);
    assert_eq!(failed[0].name, "foo.service");
    assert_eq!(failed[0].description, "Foo Service");
    assert!(!failed[1].user_unit);

    let journal_out = "\
-- Boot abc123 --
2026-12-04T18:40:45+06:00 xe7o-dev systemd-coredump[1798]: Process 1793 (anydesk) of user 0 dumped core.
                                                 #3  0x00007f50ed4f0466 ppoll (libc.so.6 + 0xe9466)
2026-12-04T18:40:44+06:00 xe7o-dev dbus-broker-launch[1560]: Ignoring duplicate name
";
    let entries = parse_journal(journal_out);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].time, "18:40:45");
    assert_eq!(entries[0].ident, "systemd-coredump");
    assert_eq!(
        entries[0].message,
        "Process 1793 (anydesk) of user 0 dumped core."
    );

    let ss_out = "\
udp UNCONN 0 0 127.0.0.53%lo:53 0.0.0.0:*
tcp LISTEN 0 4096 127.0.0.1:35445 0.0.0.0:* users:((\"agy\",pid=13700,fd=14))
udp UNCONN 0 0 [::]:5353 [::]:*
";
    let socks = parse_ss_listen(ss_out);
    assert_eq!(socks.len(), 3);
    assert_eq!(socks[0].proto, "tcp");
    assert_eq!(socks[0].port, 35445);
    assert_eq!(socks[0].process.as_deref(), Some("agy"));
    assert_eq!(socks[0].pid, Some(13700));
    let dns = socks.iter().find(|s| s.port == 53).unwrap();
    assert_eq!(dns.addr, "127.0.0.53");
    let mdns = socks.iter().find(|s| s.port == 5353).unwrap();
    assert_eq!(mdns.addr, "::");

    let route_out = "default via 192.168.0.1 dev wlo1 proto dhcp src 192.168.0.107 metric 600\n";
    assert_eq!(
        parse_ip_route_default(route_out),
        (Some("192.168.0.1".into()), Some("wlo1".into()))
    );
    let addr_out = "\
lo               UNKNOWN        127.0.0.1/8
wlo1             UP             192.168.0.107/24
";
    let ifaces = parse_ip_br_addr(addr_out);
    assert_eq!(ifaces.len(), 1);
    assert_eq!(ifaces[0].name, "wlo1");
    assert_eq!(ifaces[0].state, "UP");

    let ping_ok = "\
PING 1.1.1.1 (1.1.1.1) 56(84) bytes of data.

--- 1.1.1.1 ping statistics ---
3 packets transmitted, 3 received, 0% packet loss, time 602ms
rtt min/avg/max/mdev = 4.080/4.956/6.671/1.212 ms
";
    let p_ok = parse_ping(ping_ok, "1.1.1.1").unwrap();
    assert_eq!(p_ok.loss_pct, 0.0);
    assert!((p_ok.avg_ms.unwrap() - 4.956).abs() < 0.001);

    let ping_loss = "\
--- 1.1.1.1 ping statistics ---
4 packets transmitted, 0 received, 100% packet loss, time 3050ms
";
    let p_loss = parse_ping(ping_loss, "1.1.1.1").unwrap();
    assert_eq!(p_loss.loss_pct, 100.0);
    assert!(p_loss.avg_ms.is_none());

    let dnf_out = "\
kernel.x86_64                  7.3.7-200.fc44   updates
mesa-dri-drivers.x86_64        26.0.1-1.fc44    updates
Obsoleting Packages
old-pkg.x86_64                 1.0-1.fc44       @System
";
    assert_eq!(
        parse_dnf_check_update(dnf_out),
        vec!["kernel", "mesa-dri-drivers"]
    );

    assert_eq!(
        parse_checkupdates("linux 6.12.1-1 -> 6.12.2-1\nmesa 1:24.3-1 -> 1:24.3-2\n"),
        vec!["linux", "mesa"]
    );

    let apt_out = "\
Listing... Done
curl/noble-updates 8.5.0-2ubuntu10.6 amd64 [upgradable from: 8.5.0-2ubuntu10.5]
git/noble-security 1:2.43.0-1ubuntu7.2 amd64 [upgradable from: 1:2.43.0-1ubuntu7.1]
";
    assert_eq!(parse_apt_upgradable(apt_out), vec!["curl", "git"]);

    let flatpak_out = "Application ID\norg.mozilla.firefox\ncom.valvesoftware.Steam\n";
    assert_eq!(
        parse_flatpak_updates(flatpak_out),
        vec!["org.mozilla.firefox", "com.valvesoftware.Steam"]
    );
}

#[test]
fn test_toolbox_tab_interactions_and_palette() {
    let mut app = App::new_detached();
    let backend = TestBackend::new(120, 36);
    let mut terminal = Terminal::new(backend).unwrap();

    app.handle_key(KeyEvent::new(KeyCode::Char('6'), KeyModifiers::NONE));
    assert_eq!(app.active_tab, ActiveTab::Toolbox);

    // Tab wrapping across all 6 tabs
    app.handle_key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE));
    assert_eq!(app.active_tab, ActiveTab::Overview);
    app.handle_key(KeyEvent::new(KeyCode::Char('['), KeyModifiers::NONE));
    assert_eq!(app.active_tab, ActiveTab::Toolbox);

    // Focus Panel 2 (Health) with Tab x 2 and scroll down
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
    assert_eq!(app.tb_scroll[2], 1);

    // Trigger updates check and ensure repeated trigger is a safe no-op
    app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE));
    assert!(app.tb_updates_checking);
    app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE));
    assert!(app.tb_updates_checking);

    terminal
        .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();

    // Command palette lookup
    let matches = filter_commands("fastfetch");
    assert!(matches.iter().any(|c| c.id == "fastfetch_refresh"));

    // Refined theme highlight differs cleanly from panel surface across all 7 presets
    for preset in ThemePreset::all() {
        let pal = ThemePalette::from_preset(preset);
        assert_ne!(pal.row_highlight_bg(), pal.surface_elevated);
    }

    // Let boot cascade and focus glint settle cleanly first
    for _ in 0..20 {
        app.tick(Duration::from_millis(16));
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
    }
    assert!(!app.effects.has_active_effects());

    // Tab transition shader settles quickly (within 6 frames / ~96ms)
    app.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    for _ in 0..6 {
        app.tick(Duration::from_millis(16));
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
    }
    assert!(!app.effects.has_active_effects());
}

#[test]
fn test_config_roundtrip() {
    let cfg = HachiConfig {
        theme: ThemePreset::TokyoNight,
        custom_theme: None,
        transparent: true,
        ambient: AmbientMode::CyberRain,
        glyph_mode: GlyphMode::Unicode,
        header_style: HeaderLogoStyle::Katana,
        density: UiDensity::Compact,
        reduced_motion: true,
        font_target: FontTarget::Kitty,
    };
    let serialized = serialize_config(&cfg);
    let parsed = parse_config(&serialized);
    assert_eq!(parsed, cfg);

    let custom_cfg = HachiConfig {
        theme: ThemePreset::Ronin,
        custom_theme: Some("gruvbox".into()),
        transparent: false,
        ..cfg.clone()
    };
    let parsed_custom = parse_config(&serialize_config(&custom_cfg));
    assert_eq!(parsed_custom, custom_cfg);

    // Invalid keys and malformed lines fall back safely to defaults
    let messy = "# comment\nunknown_key = foo\ntheme = nonexistent\nreduced_motion = not_a_bool\ndensity = compact\n";
    let parsed_messy = parse_config(messy);
    assert_eq!(parsed_messy.theme, ThemePreset::Ronin);
    assert_eq!(parsed_messy.custom_theme, None);
    assert!(!parsed_messy.transparent);
    assert_eq!(parsed_messy.density, UiDensity::Compact);
    assert!(!parsed_messy.reduced_motion);
}

#[test]
fn test_font_parsers_and_config_updaters() {
    let fc_out =
        "MesloLGS NF\nJetBrainsMono Nerd Font,JetBrainsMono NF\nJetBrainsMono NF ExtraBold\nJetBrainsMonoNL NF\nSource Code Pro\nSource Code Pro Semibold\nNoto Color Emoji\nAdwaita Mono\nMesloLGS NF\n";
    let all_fams = parse_fc_list_families(fc_out);
    assert!(all_fams.contains(&"MesloLGS NF".to_string()));
    assert!(all_fams.contains(&"JetBrainsMono NF".to_string()));
    assert_eq!(
        all_fams
            .iter()
            .filter(|f| f.as_str() == "MesloLGS NF")
            .count(),
        1
    );

    let mono_fams = vec![
        "MesloLGS NF".into(),
        "JetBrainsMono Nerd Font".into(),
        "JetBrainsMono NF ExtraBold".into(),
        "JetBrainsMonoNL NF".into(),
        "Source Code Pro".into(),
        "Source Code Pro Semibold".into(),
        "Noto Color Emoji".into(),
        "Adwaita Mono".into(),
    ];
    let entries = build_font_entries(&all_fams, &mono_fams);
    let meslo = entries.iter().find(|e| e.id == "meslo").unwrap();
    assert!(meslo.installed);
    assert_eq!(meslo.family_name, "MesloLGS NF");
    let fira = entries.iter().find(|e| e.id == "fira_code").unwrap();
    assert!(!fira.installed);
    assert_eq!(fira.archive_name.as_deref(), Some("FiraCode"));
    let adwaita_plain = entries
        .iter()
        .find(|e| e.family_name == "Adwaita Mono")
        .unwrap();
    assert!(adwaita_plain.installed);
    assert!(!adwaita_plain.is_nerd_font);
    assert!(entries.iter().any(|e| e.family_name == "Source Code Pro"));
    assert!(entries
        .iter()
        .any(|e| e.family_name == "JetBrainsMono Nerd Font"));
    assert!(!entries
        .iter()
        .any(|e| e.family_name == "JetBrainsMono NF ExtraBold"));
    assert!(!entries
        .iter()
        .any(|e| e.family_name == "Source Code Pro Semibold"));
    assert!(!entries
        .iter()
        .any(|e| e.family_name == "JetBrainsMonoNL NF"));
    assert!(!entries.iter().any(|e| e.family_name == "Noto Color Emoji"));

    // Ghostty updater preserves comments and other directives
    let ghostty_in = "## Theme\ntheme = Cutie Pro\nfont-family = MesloLGS Nerd Font\nfont-size = 12\nbackground = #000000\n";
    let ghostty_out = update_ghostty_config(ghostty_in, "JetBrainsMono Nerd Font", Some(13.5));
    assert!(ghostty_out.contains("## Theme"));
    assert!(ghostty_out.contains("theme = Cutie Pro"));
    assert_eq!(
        parse_ghostty_font(&ghostty_out),
        (Some("JetBrainsMono Nerd Font".into()), Some(13.5))
    );
    let ghostty_fresh =
        update_ghostty_config("background = #000000\n", "Hack Nerd Font", Some(11.0));
    assert_eq!(
        parse_ghostty_font(&ghostty_fresh),
        (Some("Hack Nerd Font".into()), Some(11.0))
    );

    // Kitty updater preserves bold_font and theme include
    let kitty_in = "include ./kitty-themes/Monokai.conf\nfont_family             MesloLGS Nerd Font\nfont_size               12.0\nbold_font               auto\n";
    let kitty_out = update_kitty_config(kitty_in, "FiraCode Nerd Font", Some(12.5));
    assert!(kitty_out.contains("bold_font               auto"));
    assert_eq!(
        parse_kitty_font(&kitty_out),
        (Some("FiraCode Nerd Font".into()), Some(12.5))
    );

    // Alacritty TOML updater
    let alac_in =
        "[window]\nopacity = 0.9\n\n[font]\nsize = 11\n\n[font.normal]\nfamily = \"Hack\"\n";
    let alac_out = update_alacritty_toml(alac_in, "CaskaydiaCove Nerd Font", Some(12.0));
    assert_eq!(
        parse_alacritty_font(&alac_out),
        (Some("CaskaydiaCove Nerd Font".into()), Some(12.0))
    );
    let alac_fresh =
        update_alacritty_toml("[window]\nopacity = 1.0\n", "ZedMono Nerd Font", Some(11.5));
    assert_eq!(
        parse_alacritty_font(&alac_fresh),
        (Some("ZedMono Nerd Font".into()), Some(11.5))
    );

    // Foot INI updater
    let foot_in = "[main]\nfont=Hack:size=10\npad=4x4\n";
    let foot_out = update_foot_ini(foot_in, "IosevkaTerm Nerd Font", Some(11.5));
    assert!(foot_out.contains("pad=4x4"));
    assert_eq!(
        parse_foot_font(&foot_out),
        (Some("IosevkaTerm Nerd Font".into()), Some(11.5))
    );

    // WezTerm Lua updater
    let wez_in = "local wezterm = require 'wezterm'\nreturn {\n  font = wezterm.font(\"Hack\"),\n  font_size = 11,\n}\n";
    let wez_out = update_wezterm_lua(wez_in, "GeistMono Nerd Font", Some(12.5)).unwrap();
    assert!(wez_out.contains("wezterm.font(\"GeistMono Nerd Font\")"));
    assert!(wez_out.contains("12.5"));
    assert!(update_wezterm_lua("return {}\n", "Hack", None).is_none());

    // GSettings parser
    assert_eq!(
        parse_gsettings_font("'Adwaita Mono 11'\n"),
        (Some("Adwaita Mono".into()), Some(11.0))
    );

    // Symlink-preserving config writer
    let dir = std::env::temp_dir().join(format!("hachi-symlink-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let real_path = dir.join("real.conf");
    let link_path = dir.join("link.conf");
    std::fs::write(&real_path, "font-family = Old\n").unwrap();
    std::os::unix::fs::symlink(&real_path, &link_path).unwrap();

    write_config_preserving_symlink(&link_path, "font-family = JetBrainsMono Nerd Font\n").unwrap();
    assert!(std::fs::symlink_metadata(&link_path)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        std::fs::read_to_string(&real_path).unwrap(),
        "font-family = JetBrainsMono Nerd Font\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_font_studio_modal_and_appearance_controls() {
    let mut app = App::new_detached();

    // Open Nerd Font Studio via 'f' on Overview tab
    app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
    assert!(app.font_modal.open);

    // Render across all test viewport sizes cleanly
    for (w, h) in [(140, 42), (100, 30), (80, 24), (40, 12)] {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
    }

    // Search '/' -> "fira" -> Esc exits search focus without closing modal
    app.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    assert!(app.font_modal.search_focused);
    for ch in "fira".chars() {
        app.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    let filtered = filter_font_entries(
        &app.fonts.entries,
        app.font_modal.filter_tab,
        &app.font_modal.query,
    );
    assert!(filtered.iter().any(|e| e.id == "fira_code"));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.font_modal.search_focused);
    assert!(app.font_modal.open);

    // Tab cycles filter pills (All -> Installed -> Downloadable)
    assert_eq!(app.font_modal.filter_tab, FontFilterTab::All);
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(app.font_modal.filter_tab, FontFilterTab::Installed);
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(app.font_modal.filter_tab, FontFilterTab::Downloadable);
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(app.font_modal.filter_tab, FontFilterTab::All);

    // Size adjustment (+/-)
    let start_size = app.fonts.active_size;
    app.handle_key(KeyEvent::new(KeyCode::Char('+'), KeyModifiers::NONE));
    assert!((app.fonts.active_size - (start_size + 0.5)).abs() < 0.01);
    app.handle_key(KeyEvent::new(KeyCode::Char('-'), KeyModifiers::NONE));
    assert!((app.fonts.active_size - start_size).abs() < 0.01);

    // In-modal appearance hotkeys (g, L, d, c, t)
    let g0 = app.glyph_mode;
    app.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
    assert_ne!(app.glyph_mode, g0);

    let l0 = app.header_style;
    app.handle_key(KeyEvent::new(KeyCode::Char('L'), KeyModifiers::SHIFT));
    assert_ne!(app.header_style, l0);

    let d0 = app.density;
    app.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
    assert_ne!(app.density, d0);

    let c0 = app.theme.preset;
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
    assert_ne!(app.theme.preset, c0);

    let t0 = app.fonts.target;
    app.handle_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
    assert_ne!(app.fonts.target, t0);

    // Esc closes modal cleanly
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.font_modal.open);
}

#[test]
fn test_all_themes_densities_glyphs_and_logos_render() {
    for preset in ThemePreset::all() {
        let pal = ThemePalette::from_preset(preset);
        assert_ne!(pal.row_highlight_bg(), pal.surface_elevated);
    }

    let mut app = App::new_detached();
    for (w, h) in [(120, 36), (76, 22)] {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        for glyph in GlyphMode::all() {
            app.glyph_mode = glyph;
            for logo in HeaderLogoStyle::all() {
                app.header_style = logo;
                for density in [UiDensity::Spacious, UiDensity::Compact] {
                    app.density = density;
                    for tab in ActiveTab::all() {
                        app.active_tab = tab;
                        terminal
                            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                            .unwrap();
                    }
                }
            }
        }
    }

    // Global 'd' toggles density
    app.active_tab = ActiveTab::Overview;
    let d0 = app.density;
    app.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
    assert_ne!(app.density, d0);

    // System tab Panel 4 inline cycling with Left/Right
    app.handle_key(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(app.panel_focus[ActiveTab::System.index()], 3);

    // Row 0 = font_studio -> Right increases font size
    let sz0 = app.fonts.active_size;
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert!((app.fonts.active_size - (sz0 + 0.5)).abs() < 0.01);

    // Row 1 = theme_cycle -> Right switches theme
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let th0 = app.theme.preset;
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_ne!(app.theme.preset, th0);

    // Row 2 = glyph_cycle -> Right switches glyph mode
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let gm0 = app.glyph_mode;
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_ne!(app.glyph_mode, gm0);

    // Row 3 = header_style_cycle -> Right switches logo style
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let hs0 = app.header_style;
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_ne!(app.header_style, hs0);

    // Tab 5 'f' STILL opens process filter, NOT Font Studio
    app.handle_key(KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
    assert!(app.proc_tab.filter_editing);
    assert!(!app.font_modal.open);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

    // Command palette ':theme' + Enter STILL cycles theme
    let prev_theme = app.theme.preset;
    app.handle_key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE));
    for ch in "theme".chars() {
        app.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_ne!(app.theme.preset, prev_theme);
}

#[test]
fn test_process_row_cache_invalidation() {
    let mut app = App::new_detached();
    let initial_len = app.proc_tab.cached_visible_rows().len();
    assert_eq!(initial_len, app.proc_tab.visible_rows().len());

    // Repeated call reuses cached slice with identical PIDs
    let pids_first: Vec<u32> = app
        .proc_tab
        .cached_visible_rows()
        .iter()
        .map(|r| r.info.pid)
        .collect();
    let pids_second: Vec<u32> = app
        .proc_tab
        .cached_visible_rows()
        .iter()
        .map(|r| r.info.pid)
        .collect();
    assert_eq!(pids_first, pids_second);

    // Filter change invalidates cache immediately
    app.proc_tab.options.filter = "rust".into();
    let filtered_len = app.proc_tab.cached_visible_rows().len();
    assert_eq!(filtered_len, 1);
    assert_eq!(
        app.proc_tab.cached_visible_rows()[0].info.name,
        "rust-analyzer"
    );

    // Clearing filter + toggling tree mode invalidates cache cleanly
    app.proc_tab.options.filter.clear();
    app.proc_tab.options.tree_mode = true;
    let tree_rows = app.proc_tab.cached_visible_rows().to_vec();
    assert_eq!(tree_rows.len(), app.proc_tab.visible_rows().len());
    assert!(tree_rows.iter().any(|r| r.depth > 0));
}

#[tokio::test]
#[ignore]
async fn toolbox_live() {
    let avail = ToolAvailability::detect();
    let (sysinfo, disks, health, net) = tokio::join!(
        fetch_sysinfo(&avail),
        fetch_disks(&avail),
        fetch_health(&avail, false),
        fetch_net(&avail),
    );
    println!(
        "toolbox_live: sysinfo={} ({}), disks={}, failed_units={}, journal={}, ifaces={}, sockets={}, gw={:?}",
        sysinfo.rows.len(),
        sysinfo.source,
        disks.len(),
        health.failed.len(),
        health.journal.len(),
        net.ifaces.len(),
        net.sockets.len(),
        net.gateway
    );
    assert_eq!(sysinfo.source, "fastfetch");
    assert!(sysinfo.rows.len() >= 10);
    assert!(!disks.is_empty());
    assert!(!net.sockets.is_empty());
    assert!(net.gateway.is_some());
}

#[test]
fn test_cli_parser() {
    // Default TUI launch + NO_COLOR env propagation
    assert_eq!(
        parse_args::<[&str; 0], &str>([], false).unwrap(),
        CliAction::RunTui(LaunchOverrides::default())
    );
    assert_eq!(
        parse_args(
            [
                "--demo",
                "--tab",
                "processes",
                "--theme=kanagawa",
                "--transparent",
                "--no-fx",
                "--reduced-motion",
                "--compact",
                "--perf"
            ],
            true
        )
        .unwrap(),
        CliAction::RunTui(LaunchOverrides {
            demo: true,
            tab: Some(ActiveTab::Processes),
            theme: Some("kanagawa".into()),
            transparent: Some(true),
            no_fx: true,
            reduced_motion: true,
            density: Some(UiDensity::Compact),
            no_color: true,
            perf_hud: true,
        })
    );
    assert_eq!(
        parse_args(
            ["--no-transparent", "--spacious", "--no-color", "--tab=2"],
            false
        )
        .unwrap(),
        CliAction::RunTui(LaunchOverrides {
            transparent: Some(false),
            density: Some(UiDensity::Spacious),
            no_color: true,
            tab: Some(ActiveTab::Hardware),
            ..Default::default()
        })
    );

    assert_eq!(parse_args(["--help"], false).unwrap(), CliAction::Help);
    assert_eq!(parse_args(["-V"], false).unwrap(), CliAction::Version);
    assert_eq!(
        parse_args(["status", "--waybar", "--demo"], false).unwrap(),
        CliAction::Status {
            format: StatusFormat::Waybar,
            demo: true,
            no_color: false,
        }
    );
    assert_eq!(
        parse_args(["status", "--json"], true).unwrap(),
        CliAction::Status {
            format: StatusFormat::Json,
            demo: false,
            no_color: true,
        }
    );
    assert_eq!(
        parse_args(
            [
                "watch",
                "--interval",
                "0.5",
                "--count",
                "3",
                "--tmux",
                "--demo"
            ],
            false
        )
        .unwrap(),
        CliAction::Watch {
            format: StatusFormat::Tmux,
            interval_ms: 500,
            count: Some(3),
            demo: true,
            no_color: false,
        }
    );
    assert_eq!(
        parse_args(["profile", "quiet"], false).unwrap(),
        CliAction::Profile(ProfileCliArg::Set(PowerProfile::Quiet))
    );
    assert_eq!(
        parse_args(["profile", "next"], false).unwrap(),
        CliAction::Profile(ProfileCliArg::Next)
    );
    assert_eq!(
        parse_args(["limit", "80"], false).unwrap(),
        CliAction::Limit(80)
    );
    assert!(parse_args(["limit", "19"], false).is_err());
    assert!(parse_args(["limit", "101"], false).is_err());

    assert_eq!(
        parse_args(["fan", "silent"], false).unwrap(),
        CliAction::Fan(FanCliAction::Preset(crate::daemon::FanPreset::Silent))
    );
    assert_eq!(
        parse_args(["fan", "auto"], false).unwrap(),
        CliAction::Fan(FanCliAction::Enabled(false))
    );
    assert_eq!(
        parse_args(["gpu"], false).unwrap(),
        CliAction::Gpu("status".into())
    );
    assert_eq!(
        parse_args(["gpu", "hybrid"], false).unwrap(),
        CliAction::Gpu("Hybrid".into())
    );
    assert_eq!(parse_args(["themes"], false).unwrap(), CliAction::Themes);
    assert_eq!(
        parse_args(["completions", "fish"], false).unwrap(),
        CliAction::Completions(ShellKind::Fish)
    );
    assert!(generate_completions(ShellKind::Bash).contains("_hachi_completions"));
    assert!(generate_completions(ShellKind::Zsh).contains("#compdef hachi"));
    assert!(generate_completions(ShellKind::Fish).contains("complete -c hachi"));

    // Error paths
    assert!(parse_args(["--unknown-flag"], false).is_err());
    assert!(parse_args(["bogus-subcommand"], false).is_err());
    assert!(parse_args(["--tab", "nonexistent"], false).is_err());
}

#[test]
fn test_cli_status_formatters() {
    assert_eq!(
        json_escape("a\"b\\c\nd\te\x07"),
        "a\\\"b\\\\c\\nd\\te\\u0007"
    );

    let (hw, mut snap) = crate::demo::DemoSim::snapshot_once();
    snap.hostname = "ronin\"host".into();
    snap.cpu_temp_c = None;
    snap.nvme_temp_c = None;

    let json = format_status_json(&hw, &snap);
    assert!(json.contains("\"backend\":\"demo\""));
    assert!(json.contains("\"demo\":true"));
    assert!(json.contains("\"cpu_temp_c\":null"));
    assert!(json.contains("\"nvme_temp_c\":null"));
    assert!(json.contains("\"hostname\":\"ronin\\\"host\""));

    snap.cpu_temp_c = Some(81.0);
    let waybar_hot = format_status_waybar(&hw, &snap);
    assert!(waybar_hot.contains("\"text\":"));
    assert!(waybar_hot.contains("\"tooltip\":"));
    assert!(waybar_hot.contains("\"class\":\"balanced hot demo\""));
    assert!(waybar_hot.contains("\"percentage\":"));

    snap.cpu_temp_c = Some(93.0);
    let waybar_crit = format_status_waybar(&hw, &snap);
    assert!(waybar_crit.contains("\"class\":\"balanced critical demo\""));

    let tmux_colored = format_status_tmux(&hw, &snap, false);
    assert!(tmux_colored.contains("#[fg="));
    let tmux_plain = format_status_tmux(&hw, &snap, true);
    assert!(!tmux_plain.contains("#[fg="));
    assert!(tmux_plain.contains("93°C"));

    let plain_nocolor = format_status_plain(&hw, &snap, false);
    assert!(!plain_nocolor.contains('\x1b'));
    assert!(plain_nocolor.contains("HACHI [DEMO]"));
}

#[test]
fn test_themes_ansi_transparent_monochrome_and_toml() {
    use ratatui::style::Color;

    let native = ThemePalette::from_preset(ThemePreset::NativeAnsi);
    assert!(native.transparent);
    assert_eq!(native.bg, Color::Reset);
    assert_eq!(native.surface_elevated, Color::Reset);
    assert_ne!(native.row_highlight_bg(), native.surface_elevated);

    let trn = ThemePalette::from_preset(ThemePreset::Kanagawa).with_transparent(true);
    assert!(trn.transparent);
    assert_eq!(trn.bg, Color::Reset);
    assert_eq!(trn.surface, Color::Reset);
    assert_eq!(trn.surface_elevated, Color::Reset);
    assert_ne!(trn.primary, Color::Reset);

    let mono = ThemePalette::from_preset(ThemePreset::Ronin).into_monochrome();
    assert!(mono.no_color);
    assert!(mono.transparent);
    assert_eq!(mono.bg, Color::Reset);
    assert_eq!(mono.primary, Color::Reset);
    assert_eq!(mono.secondary, Color::Reset);
    assert_eq!(mono.text, Color::Reset);

    let parsed = parse_theme_toml(
        "gruvbox",
        r##"
        # Gruvbox dark user theme
        name = "Gruvbox Dark"
        [colors]
        bg = "#282828"
        primary = "#fe8019"
        secondary = "#fabd2f"
        text = "#ebdbb2"
        accent = "#8ec"
        danger = "red"
        transparent = false
        "##,
    )
    .unwrap();
    assert_eq!(parsed.key, "gruvbox");
    assert_eq!(parsed.name, "Gruvbox Dark");
    assert_eq!(parsed.palette.bg, Color::Rgb(0x28, 0x28, 0x28));
    assert_eq!(parsed.palette.primary, Color::Rgb(0xfe, 0x80, 0x19));
    assert_eq!(parsed.palette.accent, Color::Rgb(0x88, 0xee, 0xcc));
    assert_eq!(parsed.palette.danger, Color::Red);

    let override_only =
        parse_theme_toml("glass", "base = \"tokyo_night\"\ntransparent = true\n").unwrap();
    assert!(override_only.palette.transparent);
    assert_eq!(override_only.palette.bg, Color::Reset);
    assert_eq!(
        override_only.palette.primary,
        ThemePalette::from_preset(ThemePreset::TokyoNight).primary
    );

    assert!(parse_theme_toml("empty", "# just a comment\n").is_err());
}

#[test]
fn test_daemon_generic_parsers() {
    assert_eq!(
        parse_powerprofilesctl_get("power-saver\n"),
        Some(PowerProfile::Quiet)
    );
    assert_eq!(
        parse_powerprofilesctl_get("balanced\n"),
        Some(PowerProfile::Balanced)
    );
    assert_eq!(
        parse_powerprofilesctl_get("performance\n"),
        Some(PowerProfile::Performance)
    );
    assert_eq!(parse_powerprofilesctl_get("unknown"), None);

    assert_eq!(HardwareBackend::AsusDbus.badge_label(), "asusd");
    assert_eq!(HardwareBackend::GenericLinux.badge_label(), "linux");
    assert_eq!(HardwareBackend::Demo.badge_label(), "DEMO");
    assert_eq!(HardwareBackend::Offline.badge_label(), "offline");
}

#[test]
fn test_demo_sandbox_and_adaptive_pacing() {
    let mut app = App::new_demo(
        HachiConfig::default(),
        LaunchOverrides {
            demo: true,
            perf_hud: true,
            ..Default::default()
        },
    );
    assert!(app.demo.is_some());
    assert_eq!(app.state.backend, HardwareBackend::Demo);

    // Render all 6 tabs under NativeAnsi, transparent, and no_color
    let backend = TestBackend::new(120, 36);
    let mut terminal = Terminal::new(backend).unwrap();
    for theme_key in ["native", "kanagawa"] {
        assert!(app.apply_theme_by_key(theme_key));
        for tab in ActiveTab::all() {
            app.active_tab = tab;
            terminal
                .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                .unwrap();
        }
    }
    app.no_color = true;
    app.rebuild_theme_palette();
    for tab in ActiveTab::all() {
        app.active_tab = tab;
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
    }
    app.no_color = false;
    app.rebuild_theme_palette();

    // T toggles transparent mode
    app.active_tab = ActiveTab::Overview;
    let t0 = app.transparent;
    app.handle_key(KeyEvent::new(KeyCode::Char('T'), KeyModifiers::NONE));
    assert_ne!(app.transparent, t0);

    // X triggers demo thermal stress ramp raising CPU & temp
    let temp_before = app.telemetry.cpu_temp_c.unwrap_or(50.0);
    app.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::NONE));
    for _ in 0..15 {
        app.tick(Duration::from_millis(100));
    }
    let temp_after = app.telemetry.cpu_temp_c.unwrap_or(0.0);
    assert!(temp_after > temp_before + 3.0);

    // Adaptive pacing transitions cleanly across 60Hz -> 10Hz -> IDLE
    assert_eq!(app.pacing_mode().0, "60Hz");

    let mut calm_app = App::new_detached();
    if let Some(ref mut amb) = calm_app.ambient {
        amb.set_mode(AmbientMode::Off);
    }
    calm_app.effects.clear();
    calm_app.springs.battery_charge.snap(79.0);
    calm_app.springs.battery_limit.snap(80.0);
    calm_app.springs.display_brightness.snap(75.0);
    calm_app.springs.kbd_brightness.snap(0.0);
    calm_app.springs.audio_sink_vol.snap(0.0);
    calm_app.springs.audio_source_vol.snap(0.0);
    calm_app.springs.cpu_pct.snap(24.0);
    calm_app.springs.mem_pct.snap(50.0);
    calm_app.springs.cpu_temp.snap(58.0);
    calm_app.springs.cpu_freq.snap(1500.0);
    calm_app.springs.fan_rpm.snap(2400.0);
    calm_app.proc_tab.detail_cpu_spring.snap(0.0);
    calm_app.proc_tab.detail_mem_spring.snap(0.0);
    assert_eq!(calm_app.pacing_mode().0, "10Hz");
    assert_eq!(calm_app.target_frame_interval(), Duration::from_millis(100));

    calm_app.reduced_motion = true;
    assert_eq!(calm_app.pacing_mode().0, "IDLE");
    assert_eq!(calm_app.target_frame_interval(), Duration::from_millis(500));
}

#[test]
fn test_audio_fft_and_spectrum_ballistics() {
    // 1. PCM s16le conversion accuracy
    let bytes: Vec<u8> = [0i16, 16384, -16384, i16::MAX]
        .iter()
        .flat_map(|s| s.to_le_bytes())
        .collect();
    let samples = pcm_s16le_to_f32(&bytes);
    assert_eq!(samples.len(), 4);
    assert!(samples[0].abs() < 1e-6);
    assert!((samples[1] - 0.5).abs() < 0.001);
    assert!((samples[2] + 0.5).abs() < 0.001);
    assert!(samples[3] > 0.99);

    // 2. Silence produces zeroed bands; 440Hz + 3kHz signal produces distinct spectrum energy
    let silence = vec![0.0f32; FFT_SIZE];
    let silent_bands = compute_fft_bands(&silence, SPECTRUM_BANDS);
    assert_eq!(silent_bands.len(), SPECTRUM_BANDS);
    assert!(silent_bands.iter().all(|&b| b < 0.02));

    let sample_rate = 16_000.0f32;
    let tone: Vec<f32> = (0..FFT_SIZE)
        .map(|i| {
            let t = i as f32 / sample_rate;
            0.6 * (std::f32::consts::TAU * 440.0 * t).sin()
                + 0.4 * (std::f32::consts::TAU * 3000.0 * t).sin()
        })
        .collect();
    let tone_bands = compute_fft_bands(&tone, SPECTRUM_BANDS);
    assert!(tone_bands.iter().any(|&b| b > 0.35));

    // 3. SpectrumState attack + gravity peak-hold decay
    let mut spec = SpectrumState::default();
    let target = [0.9f32; SPECTRUM_BANDS];
    spec.update_from_target(&target, 0.02, false, true);
    assert!(spec.active_signal);
    assert_eq!(spec.source_label, "LIVE FFT");
    let after_attack = spec.bands[4];
    assert!(after_attack > 0.4);
    assert!((spec.peaks[4] - after_attack).abs() < 0.02);

    // Next frame drops target to 0: bar decays fast while peak-hold lags higher
    spec.update_from_target(&[0.0; SPECTRUM_BANDS], 0.04, false, true);
    assert!(spec.peaks[4] >= spec.bands[4]);

    // Demo step mute vs active
    spec.step_demo(0.7, 0.8, false, 0.016, false);
    assert_eq!(spec.source_label, "DEMO FFT");
    spec.step_demo(0.7, 0.8, true, 0.05, true);
    assert_eq!(spec.source_label, "MUTED");
    assert!(spec.bands.iter().all(|&b| b == 0.0));

    // 4. pactl sink-inputs per-app stream parser
    let pactl_sample = "\
Sink Input #42
\tMute: no
\tVolume: front-left: 55704 /  85% / -4.23 dB,   front-right: 55704 /  85% / -4.23 dB
\tProperties:
\t\tapplication.name = \"Spotify\"
\t\tmedia.name = \"Neon Horizon\"

Sink Input #57
\tMute: yes
\tVolume: front-left: 45875 /  70% / -9.29 dB
\tProperties:
\t\tapplication.name = \"Firefox\"
";
    let parsed = parse_pactl_sink_inputs(pactl_sample);
    assert_eq!(
        parsed,
        vec![
            AudioStream {
                id: 42,
                app_name: "Spotify".into(),
                volume: 85,
                muted: false,
            },
            AudioStream {
                id: 57,
                app_name: "Firefox".into(),
                volume: 70,
                muted: true,
            },
        ]
    );
}

#[test]
fn test_braille_fan_curve_and_monotonic_mouse_drag() {
    // 1. Monotonic fan point update invariants
    let mut curve = FanCurve::default_curve();
    update_fan_point_monotonic(&mut curve.cpu_curve, 2, 10, 95);
    assert!(curve.cpu_curve[2].temp >= curve.cpu_curve[1].temp + 2);
    assert!(curve.cpu_curve[2].temp <= curve.cpu_curve[3].temp - 2);
    for w in curve.cpu_curve.windows(2) {
        assert!(w[0].temp < w[1].temp);
        assert!(w[0].speed <= w[1].speed);
    }

    // 2. Render Overview at 110x34 and confirm Braille characters appear inside fan_graph_rect
    let mut app = App::new_detached();
    app.overview_show_chassis = false;
    let backend = TestBackend::new(110, 34);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();

    let fan_rect = app.hitboxes.fan_graph_rect;
    let bat_rect = app.hitboxes.battery_blade_rect;
    assert!(fan_rect.width >= 10 && fan_rect.height >= 3);
    assert!(bat_rect.width >= 6);
    assert!(app.hitboxes.overview_mode_chip_rect.width >= 6);

    let buf = terminal.backend().buffer();
    let mut braille_count = 0usize;
    for y in fan_rect.y..fan_rect.bottom() {
        for x in fan_rect.x..fan_rect.right() {
            let sym = buf[(x, y)].symbol();
            if sym
                .chars()
                .next()
                .is_some_and(|c| ('\u{2800}'..='\u{28FF}').contains(&c))
            {
                braille_count += 1;
            }
        }
    }
    assert!(
        braille_count > 10,
        "Expected sub-pixel Braille curve/fill inside fan graph"
    );

    // 3. Mouse Down -> Drag -> Up on FanCurveGraph updates active curve monotonically & commits
    let drag_start_x = fan_rect.x + fan_rect.width / 2;
    let drag_start_y = fan_rect.y + fan_rect.height / 2;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: drag_start_x,
        row: drag_start_y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(matches!(app.drag_target, DragTarget::FanNode { .. }));
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: fan_rect.x + fan_rect.width.saturating_sub(3),
        row: fan_rect.y + 1,
        modifiers: KeyModifiers::NONE,
    });
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: fan_rect.x + fan_rect.width.saturating_sub(3),
        row: fan_rect.y + 1,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.drag_target, DragTarget::None);
    assert_eq!(app.edit_mode, EditMode::None);
    for w in app.state.fan_curve.cpu_curve.windows(2) {
        assert!(w[0].temp < w[1].temp);
        assert!(w[0].speed <= w[1].speed);
    }

    // 4. Mouse Down -> Drag -> Up on BatteryKatana blade adjusts charge limit cleanly
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: bat_rect.x + bat_rect.width / 2,
        row: bat_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.drag_target, DragTarget::BatteryGuard);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: bat_rect.right().saturating_sub(1),
        row: bat_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: bat_rect.right().saturating_sub(1),
        row: bat_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.state.charge_limit, 100);
    assert_eq!(app.drag_target, DragTarget::None);
}

#[test]
fn test_chassis_blueprint_and_toggles() {
    let mut app = App::new_detached();
    assert!(app.hardware_show_chassis);
    assert!(!app.overview_show_chassis);

    // Direct ChassisBlueprint render across full and compact areas
    let icons = IconSet::nerd();
    let palette = ThemePalette::from_preset(ThemePreset::GoldenHachi);
    for (w, h) in [(70u16, 22u16), (34, 12)] {
        let mut buf = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, w, h));
        let mut chip = ratatui::layout::Rect::ZERO;
        ChassisBlueprint {
            hardware: &app.state,
            telemetry: &app.telemetry,
            tools: &app.tools,
            selected: ChassisNode::Gpu,
            focused: true,
            zoomed: false,
            panel_num: "⁴",
            toggle_label: "Sensors",
            phase_secs: 0.4,
            rotor_angle: 1.2,
            reduced_motion: false,
            palette: &palette,
            icons: &icons,
        }
        .render_with_hitbox(ratatui::layout::Rect::new(0, 0, w, h), &mut buf, &mut chip);
        if w >= 40 {
            assert!(chip.width >= 6);
        }
    }

    // Overview Panel 2 'v' toggle & chassis node cycling
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(app.panel_focus[0], 2);
    app.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
    assert!(app.overview_show_chassis);
    let node0 = app.chassis_node;
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_ne!(app.chassis_node, node0);

    // Render Overview with Chassis active and verify clicking chip toggles back
    let backend = TestBackend::new(110, 34);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();
    let ov_chip = app.hitboxes.overview_mode_chip_rect;
    assert!(ov_chip.width >= 6);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: ov_chip.x + 1,
        row: ov_chip.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(!app.overview_show_chassis);

    // Hardware Tab Panel 3 command & toggle
    app.execute_command("open_chassis");
    assert_eq!(app.active_tab, ActiveTab::Hardware);
    assert_eq!(app.panel_focus[ActiveTab::Hardware.index()], 3);
    assert!(app.hardware_show_chassis);
    app.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE));
    assert!(!app.hardware_show_chassis);
    terminal
        .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();
    let hw_chip = app.hitboxes.hw_sensor_mode_chip_rect;
    assert!(hw_chip.width >= 6);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: hw_chip.x + 1,
        row: hw_chip.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.hardware_show_chassis);
}

#[test]
fn test_panel_zoom_and_zen_mode() {
    let mut app = App::new_detached();
    let backend = TestBackend::new(110, 34);
    let mut terminal = Terminal::new(backend).unwrap();

    // Zoom across Overview, Hardware, MediaNet, System, Toolbox
    for tab in [
        ActiveTab::Overview,
        ActiveTab::Hardware,
        ActiveTab::MediaNet,
        ActiveTab::System,
        ActiveTab::Toolbox,
    ] {
        app.execute_command(match tab {
            ActiveTab::Overview => "profile_balanced",
            ActiveTab::Hardware => "open_chassis",
            ActiveTab::MediaNet => "refresh_all",
            ActiveTab::System => "theme_golden_hachi",
            ActiveTab::Toolbox => "tab_toolbox",
            ActiveTab::Processes => "tab_processes",
        });
        if app.active_tab != tab {
            app.handle_key(KeyEvent::new(
                KeyCode::Char(char::from_digit((tab.index() + 1) as u32, 10).unwrap()),
                KeyModifiers::NONE,
            ));
        }
        assert_eq!(app.active_tab, tab);
        assert_eq!(app.zoomed_panel, None);

        app.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE));
        assert!(app.zoomed_panel.is_some());
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();

        // System Tab Panel 0 zoomed renders Min/Avg/Max strip
        if tab == ActiveTab::System && app.zoomed_panel == Some(0) {
            let line_str: String = (0..110)
                .map(|x| terminal.backend().buffer()[(x, 5)].symbol().to_string())
                .collect::<Vec<_>>()
                .join("");
            assert!(
                line_str.contains("Min/Avg/Max") || app.hitboxes.panel_rects[0].height > 20,
                "Expected enlarged zoomed System CPU panel"
            );
        }

        // Esc cleanly unzooms
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.zoomed_panel, None);
    }

    // Double-click panel 0 on Overview zooms, double-click again unzooms
    app.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    terminal
        .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();
    let p0 = app.hitboxes.panel_rects[0];
    let click_ev = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: p0.x + 2,
        row: p0.y + 2,
        modifiers: KeyModifiers::NONE,
    };
    app.handle_mouse(click_ev);
    app.handle_mouse(click_ev);
    assert_eq!(app.zoomed_panel, Some(0));

    // Switching tab clears zoom
    app.handle_key(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE));
    assert_eq!(app.zoomed_panel, None);

    // Zen mode collapses HeaderBar to 1 row and keeps clickable tabs + badges
    assert!(!app.zen_mode);
    app.handle_key(KeyEvent::new(KeyCode::Char('Z'), KeyModifiers::SHIFT));
    assert!(app.zen_mode);
    terminal
        .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();
    assert_eq!(app.hitboxes.header_area.height, 1);
    let tab2_rect = app.hitboxes.tab_rects[1];
    assert!(tab2_rect.width > 0);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: tab2_rect.x + 1,
        row: tab2_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.active_tab, ActiveTab::Hardware);

    // Check ZEN badge present on StatusBar bottom row
    let status_row: String = (0..110)
        .map(|x| terminal.backend().buffer()[(x, 33)].symbol().to_string())
        .collect::<Vec<_>>()
        .join("");
    assert!(status_row.contains("ZEN"));
}

#[test]
fn test_aura_armoury_parsers_and_theme_thermal_sync() {
    assert_eq!(format_rgb_hex((255, 0, 128)), "ff0080");

    let cold = thermal_rgb_for_temp(30.0);
    let hot = thermal_rgb_for_temp(95.0);
    assert_ne!(cold, hot);
    assert!(hot.0 > cold.0);

    let static_args = aura_cli_args(AuraMode::Static, (1, 2, 3), (0, 0, 0), AuraSpeed::Med);
    assert_eq!(
        static_args,
        vec!["aura", "effect", "static", "-c", "010203"]
    );

    let breathe_args = aura_cli_args(
        AuraMode::Breathe,
        (10, 20, 30),
        (40, 50, 60),
        AuraSpeed::Med,
    );
    assert!(breathe_args.iter().any(|a| a == "--colour2"));
    assert!(breathe_args.iter().any(|a| a == "med"));

    let rainbow_args = aura_cli_args(AuraMode::RainbowCycle, (0, 0, 0), (0, 0, 0), AuraSpeed::Med);
    assert_eq!(&rainbow_args[3..], &["--speed", "med"]);

    let sample = "ppt_pl1_spl:\n  current: 45\n  min: 15\n  max: 80\nppt_pl2_sppt:\n  current: 65\npanel_overdrive:\n  current: 1\n";
    let armoury = parse_asusctl_armoury_list(sample);
    assert!(armoury.supported);
    assert_eq!(armoury.ppt_pl1_spl, Some(45));
    assert_eq!(armoury.ppt_pl1_range, (15, 80));
    assert_eq!(armoury.ppt_pl2_sppt, Some(65));
    assert_eq!(armoury.panel_overdrive, Some(true));

    let mut app = App::new_detached();
    app.state.aura.supported = true;
    app.execute_command("aura_link_cycle");
    assert_eq!(app.state.aura.link_mode, AuraLinkMode::ThemeSync);

    app.execute_command("aura_link_cycle");
    assert_eq!(app.state.aura.link_mode, AuraLinkMode::ThermalAura);
    app.telemetry.cpu_temp_c = Some(92.0);
    for _ in 0..40 {
        app.tick(Duration::from_millis(50));
    }
    assert_eq!(app.state.aura.color1, thermal_rgb_for_temp(92.0));
}

#[test]
fn test_dgpu_parsers_and_wake_culprit_killer() {
    let q =
        parse_nvidia_smi_query("NVIDIA GeForce RTX 4070 Laptop GPU, 55, 23, 18.40, 1500, 8188\n")
            .expect("should parse nvidia-smi query");
    assert!(q.present);
    assert_eq!(q.temp_c, Some(55.0));
    assert_eq!(q.util_pct, Some(23));
    assert_eq!(q.vram_used_mb, 1500);
    assert_eq!(q.vram_total_mb, 8188);
    assert!(parse_nvidia_smi_query("").is_none());

    let apps = parse_nvidia_smi_apps("1842, /usr/lib/firefox/firefox, 420\n2210, Discord, 185\n");
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].name, "firefox");
    assert_eq!(apps[0].vram_mb, 420);

    let lsof_out = "\
COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME
firefox 900 alice mem CHR 195,0 0t0 123 /dev/nvidia0
firefox 900 alice 12u CHR 195,0 0t0 124 /dev/nvidiactl
mpv     901 alice 8u CHR 226,129 0t0 456 /dev/dri/renderD129
";
    let lsof_users = parse_lsof_gpu_users(lsof_out);
    assert_eq!(lsof_users.len(), 2);
    assert_eq!(lsof_users[0].pid, 900);
    assert_eq!(lsof_users[1].pid, 901);

    let mut app = App::new_demo(HachiConfig::default(), LaunchOverrides::default());
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    app.panel_focus[ActiveTab::Hardware.index()] = 1;
    app.gpu_idx = app.tools.gpu.supported_modes.len();

    let backend = TestBackend::new(120, 36);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();

    let before = app.tools.gpu.dgpu.wake_culprits.len();
    assert!(before >= 2);
    app.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
    assert_eq!(app.tools.gpu.dgpu.wake_culprits.len(), before - 1);

    if !app.tools.gpu.dgpu.wake_culprits.is_empty() {
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.active_tab, ActiveTab::Processes);
    }
}

#[test]
fn test_ronin_diagnostics_and_one_key_remediation() {
    let app = App::new_detached();
    let mut st = app.state.clone();
    let mut tel = app.telemetry.clone();
    let tools = app.tools.clone();
    let mut tb = app.toolbox.clone();

    tel.cpu_temp_c = Some(92.0);
    st.power_profile = PowerProfile::Performance;
    let therm = evaluate_diagnostics(&st, &tel, &tools, &tb);
    assert!(therm.iter().any(|a| a.id == "thermal_high"));
    assert_eq!(therm[0].severity, AlertSeverity::Critical);

    tel.battery.present = true;
    tel.battery.ac_online = false;
    tel.battery.power_watts = 35.0;
    let drain = evaluate_diagnostics(&st, &tel, &tools, &tb);
    assert!(drain.iter().any(|a| a.id == "bat_perf_drain"));

    tel.battery.ac_online = true;
    st.charge_limit = 100;
    tel.battery.health_pct = 70.0;
    let ceil = evaluate_diagnostics(&st, &tel, &tools, &tb);
    assert!(ceil.iter().any(|a| a.id == "bat_guard_100"));

    assert!(ceil.iter().any(|a| a.id == "systemd_failed"));
    assert!(ceil.iter().any(|a| a.id == "disk_full"));

    tb.health.failed.clear();
    tb.disks.clear();
    tel.cpu_temp_c = Some(50.0);
    st.charge_limit = 80;
    let clean = evaluate_diagnostics(&st, &tel, &tools, &tb);
    assert!(clean.is_empty());

    let (d_hw, mut d_tel, d_tools, d_tb) = DemoSim::snapshot_full_demo();
    d_tel.battery.ac_online = false;
    let dgpu_alerts = evaluate_diagnostics(&d_hw, &d_tel, &d_tools, &d_tb);
    assert!(dgpu_alerts.iter().any(|a| a.id == "dgpu_awake_battery"));

    let mut live_app = App::new_detached();
    let backend = TestBackend::new(120, 36);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| live_app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();
    assert!(live_app.hitboxes.diag_fix_rect.width > 0);

    live_app.handle_key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE));
    assert_eq!(live_app.active_tab, ActiveTab::Toolbox);
    assert_eq!(live_app.panel_focus[ActiveTab::Toolbox.index()], 2);

    live_app.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    terminal
        .draw(|f| live_app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();
    let dismiss = live_app.hitboxes.diag_dismiss_rect;
    live_app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: dismiss.x,
        row: dismiss.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(live_app.diag_dismissed);

    live_app.execute_command("diag_reset");
    assert!(!live_app.diag_dismissed);
}

#[test]
fn test_time_machine_scrubber_and_power_flight_recorder() {
    let mut hist = TelemetryHistory::new();
    assert!(hist.avg_power_watts().is_none());

    for i in 0..10 {
        let snap = TelemetrySnapshot {
            cpu_usage_pct: (i * 10) as f32,
            cpu_temp_c: Some((40 + i) as f32),
            battery: BatteryTelemetry {
                power_watts: (10 + i) as f32,
                ..Default::default()
            },
            ..Default::default()
        };
        hist.push_snapshot(&snap);
    }

    let f0 = hist.sample_from_end(0).unwrap();
    assert!((f0.cpu - 90.0).abs() < 0.01);
    assert!((f0.power_w - 19.0).abs() < 0.01);

    let f3 = hist.sample_from_end(3).unwrap();
    assert!((f3.cpu - 60.0).abs() < 0.01);
    assert_eq!(f3.secs_ago, 3);

    let fmax = hist.sample_from_end(500).unwrap();
    assert_eq!(fmax.secs_ago, 9);
    assert!((fmax.cpu - 0.0).abs() < 0.01);

    let avg = hist.avg_power_watts().unwrap();
    assert!((avg - 14.5).abs() < 0.01);

    let mut app = App::new_detached();
    app.history = hist;
    app.handle_key(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE));
    app.panel_focus[ActiveTab::System.index()] = 0;

    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(app.scrub_offset, Some(2));
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(app.scrub_offset, Some(1));
    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(app.scrub_offset, None);

    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.scrub_offset, None);

    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.scrub_offset, None);

    app.scrub_offset = Some(3);
    let backend = TestBackend::new(120, 36);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();

    let buf = terminal.backend().buffer();
    let full_text: String = (0..36)
        .map(|y| {
            (0..120)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<Vec<_>>()
                .join("")
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(full_text.contains("T-3s"));
    assert!(full_text.contains("PWR"));
}

#[test]
fn test_portop_sockets_which_key_osc52_and_export() {
    assert_eq!(base64_encode(b"hachi"), "aGFjaGk=");
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"ab"), "YWI=");
    assert_eq!(format_osc52_copy("hi"), "\x1b]52;c;aGk=\x07");
    assert!(format_osc8_link("file:///tmp/x", "x").starts_with("\x1b]8;;file:///tmp/x"));

    let mut demo = App::new_demo(HachiConfig::default(), LaunchOverrides::default());
    demo.toolbox.net.sockets = vec![
        ListenSocket {
            proto: "tcp".into(),
            addr: "127.0.0.1".into(),
            port: 8080,
            process: Some("python".into()),
            pid: Some(4242),
        },
        ListenSocket {
            proto: "tcp".into(),
            addr: "127.0.0.1".into(),
            port: 9090,
            process: Some("node".into()),
            pid: Some(4343),
        },
    ];
    demo.handle_key(KeyEvent::new(KeyCode::Char('6'), KeyModifiers::NONE));
    demo.panel_focus[ActiveTab::Toolbox.index()] = 3;
    demo.tb_scroll[3] = 0;

    demo.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
    let oscs = demo.take_pending_osc();
    assert_eq!(oscs.len(), 1);
    assert!(oscs[0].starts_with("\x1b]52;c;"));
    assert!(demo.take_pending_osc().is_empty());

    demo.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
    assert_eq!(demo.toolbox.net.sockets.len(), 1);

    demo.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(demo.active_tab, ActiveTab::Processes);

    let mut app = App::new_detached();
    app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
    assert!(app.which_key_open);

    let backend = TestBackend::new(120, 36);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();

    app.handle_key(KeyEvent::new(KeyCode::Char('Z'), KeyModifiers::SHIFT));
    assert!(!app.which_key_open && app.zen_mode);

    app.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
    assert!(app.which_key_open);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.which_key_open);

    let (hw, snap, tools, tb) = DemoSim::snapshot_full_demo();
    let alerts = evaluate_diagnostics(&hw, &snap, &tools, &tb);
    let md = build_diagnostic_markdown(&hw, &snap, &tools, &tb, &alerts);
    assert!(md.starts_with("# Hachi Diagnostic Snapshot"));
    assert!(md.contains("## GPU & Wake Culprits"));

    let js = build_diagnostic_json(&hw, &snap, &tools, &tb, &alerts);
    assert!(js.starts_with('{') && js.ends_with('}'));
    assert!(js.contains("\"dgpu_culprits\""));
    assert!(js.contains("\"version\""));

    assert_eq!(
        parse_args(["export", "--demo", "--json"], false),
        Ok(CliAction::Export {
            json: true,
            demo: true,
            out_path: None
        })
    );
    assert_eq!(
        parse_args(["export", "--out", "r.md"], false),
        Ok(CliAction::Export {
            json: false,
            demo: false,
            out_path: Some("r.md".into())
        })
    );
}

#[test]
fn test_telemetry_scope_spline_ema_and_render_modes() {
    // 1. MonotoneSpline knot accuracy, zero overshoot, and edge cases
    let empty_spline = MonotoneSpline::new(&[]);
    assert_eq!(empty_spline.eval(0.0), 0.0);
    let single_spline = MonotoneSpline::new(&[42.5]);
    assert_eq!(single_spline.eval(0.0), 42.5);

    let spike = [5.0f32, 5.0, 95.0, 12.0, 10.0];
    let spline = MonotoneSpline::new(&spike);
    for (idx, &expected) in spike.iter().enumerate() {
        assert!(
            (spline.eval(idx as f32) - expected).abs() < 1e-4,
            "knot {idx} mismatch"
        );
    }

    let mut prev_up = spline.eval(1.0);
    for step in 1..=100 {
        let t = 1.0 + step as f32 / 100.0;
        let v = spline.eval(t);
        assert!(
            (5.0 - 1e-4..=95.0 + 1e-4).contains(&v),
            "overshoot on rise: {v}"
        );
        assert!(
            v >= prev_up - 1e-4,
            "non-monotonic rise at t={t}: {v} < {prev_up}"
        );
        prev_up = v;
    }

    let mut prev_down = spline.eval(2.0);
    for step in 1..=100 {
        let t = 2.0 + step as f32 / 100.0;
        let v = spline.eval(t);
        assert!(
            (12.0 - 1e-4..=95.0 + 1e-4).contains(&v),
            "overshoot on fall: {v}"
        );
        assert!(
            v <= prev_down + 1e-4,
            "non-monotonic fall at t={t}: {v} > {prev_down}"
        );
        prev_down = v;
    }

    // 2. EMA computation accuracy
    assert!(compute_ema(&[], 0.25).is_empty());
    let ema = compute_ema(&[10.0, 30.0, 50.0], 0.5);
    assert_eq!(ema.len(), 3);
    assert!((ema[0] - 10.0).abs() < 1e-4);
    assert!((ema[1] - 20.0).abs() < 1e-4);
    assert!((ema[2] - 35.0).abs() < 1e-4);

    // 3. Render System tab across sizes, themes, transparency, no_color, reduced_motion, Ascii, partial/full history, zoomed, scrub
    let make_history = |count: usize| -> TelemetryHistory {
        let mut h = TelemetryHistory::new();
        for i in 0..count {
            let t = i as f32 * 0.25;
            let cpu = if i == count / 2 {
                92.0
            } else {
                (22.0 + (t * 0.8).sin() * 14.0).clamp(4.0, 96.0)
            };
            let temp = (48.0 + (t * 0.5).cos() * 8.0 + cpu * 0.2).clamp(36.0, 92.0);
            let snap = TelemetrySnapshot {
                cpu_usage_pct: cpu,
                cpu_temp_c: Some(temp),
                primary_fan_rpm: 2400,
                ..Default::default()
            };
            h.push_snapshot(&snap);
        }
        h
    };

    let mut app = App::new_detached();
    app.telemetry.per_core_pct = (0..16).map(|i| 15.0 + (i as f32 * 4.5)).collect();
    app.telemetry.cpu_freq_mhz = 3850;
    app.active_tab = ActiveTab::System;
    app.panel_focus[ActiveTab::System.index()] = 0;

    for count in [15usize, 90usize] {
        app.history = make_history(count);
        for (w, h) in [(140, 42), (82, 24), (40, 12)] {
            app.resize(w, h);
            for (preset, transparent, no_color, reduced, glyph) in [
                (ThemePreset::Ronin, false, false, false, GlyphMode::Nerd),
                (
                    ThemePreset::NativeAnsi,
                    true,
                    false,
                    false,
                    GlyphMode::Unicode,
                ),
                (ThemePreset::Ronin, true, false, false, GlyphMode::Ascii),
                (ThemePreset::Ronin, false, true, true, GlyphMode::Ascii),
            ] {
                app.theme = if no_color {
                    ThemePalette::from_preset(preset).into_monochrome()
                } else {
                    ThemePalette::from_preset(preset).with_transparent(transparent)
                };
                app.transparent = transparent;
                app.no_color = no_color;
                app.reduced_motion = reduced;
                app.glyph_mode = glyph;

                let backend = TestBackend::new(w, h);
                let mut terminal = Terminal::new(backend).unwrap();

                app.zoomed_panel = None;
                app.scrub_offset = None;
                terminal
                    .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                    .unwrap();

                app.zoomed_panel = Some(0);
                terminal
                    .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                    .unwrap();

                app.zoomed_panel = None;
                app.scrub_offset = Some(4);
                terminal
                    .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                    .unwrap();
            }
        }
    }

    // 4. Verify live animation produces distinct buffer frames & legend colors are distinct
    let mut anim_app = App::new_detached();
    if let Some(ref mut amb) = anim_app.ambient {
        amb.set_mode(AmbientMode::Off);
    }
    anim_app.effects.clear();
    anim_app.theme = ThemePalette::from_preset(ThemePreset::Ronin);
    anim_app.history = make_history(45);
    anim_app.telemetry.per_core_pct = vec![35.0; 8];
    anim_app.telemetry.cpu_usage_pct = 35.0;
    anim_app.telemetry.cpu_temp_c = Some(62.0);
    anim_app.springs.cpu_pct.snap(35.0);
    anim_app.springs.cpu_temp.snap(62.0);
    anim_app.active_tab = ActiveTab::System;
    anim_app.panel_focus[ActiveTab::System.index()] = 0;

    // Pacing check: 60Hz on ActiveTab::System when !reduced_motion, IDLE when reduced_motion
    assert_eq!(anim_app.pacing_mode().0, "60Hz");
    anim_app.reduced_motion = true;
    assert_eq!(anim_app.pacing_mode().0, "IDLE");
    anim_app.reduced_motion = false;

    // Prime one render and clear boot cascade so only oscilloscope shaders run
    {
        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| anim_app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        anim_app.effects.clear();
    }

    let capture_frame = |a: &mut App,
                         phase: f32|
     -> (
        Vec<(String, ratatui::style::Color, ratatui::style::Color)>,
        ratatui::layout::Rect,
    ) {
        a.phase_secs = phase;
        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| a.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        let p0 = a.hitboxes.panel_rects[0];
        let buf = terminal.backend().buffer();
        let mut cells = Vec::new();
        for y in p0.y..p0.bottom() {
            for x in p0.x..p0.right() {
                let c = &buf[(x, y)];
                cells.push((c.symbol().to_string(), c.fg, c.bg));
            }
        }
        (cells, p0)
    };

    let (frame_a, p0) = capture_frame(&mut anim_app, 0.25);
    let (frame_b, _) = capture_frame(&mut anim_app, 1.35);
    assert_ne!(
        frame_a, frame_b,
        "Expected live oscilloscope animation to evolve across phases"
    );

    // Verify bottom legend swatches have distinct CPU (primary) and Temp (secondary) colors
    let backend = TestBackend::new(120, 36);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| anim_app.render_with_delta(f, Duration::from_millis(16)))
        .unwrap();
    let buf = terminal.backend().buffer();
    let bottom_y = p0.bottom() - 1;
    let bottom_row: String = (p0.x..p0.right())
        .map(|x| buf[(x, bottom_y)].symbol().to_string())
        .collect::<Vec<_>>()
        .join("");
    let cpu_pos = bottom_row.find("CPU%").expect("CPU% legend missing");
    let temp_pos = bottom_row.find("Temp°C").expect("Temp°C legend missing");
    let cpu_swatch_x = p0.x + bottom_row[..cpu_pos].chars().count() as u16 - 2;
    let temp_swatch_x = p0.x + bottom_row[..temp_pos].chars().count() as u16 - 2;
    assert_eq!(buf[(cpu_swatch_x, bottom_y)].symbol(), "━");
    assert_eq!(buf[(temp_swatch_x, bottom_y)].symbol(), "━");
    assert_eq!(buf[(cpu_swatch_x, bottom_y)].fg, anim_app.theme.primary);
    assert_eq!(buf[(temp_swatch_x, bottom_y)].fg, anim_app.theme.secondary);
    assert_ne!(
        buf[(cpu_swatch_x, bottom_y)].fg,
        buf[(temp_swatch_x, bottom_y)].fg
    );
}

#[test]
fn test_meminfo_detailed_psi_and_all_net_parsers() {
    let meminfo = "\
MemTotal:       16384000 kB
MemFree:         1024000 kB
MemAvailable:    9216000 kB
Buffers:          262144 kB
Cached:          7168000 kB
SwapCached:        16384 kB
Active:          4096000 kB
Shmem:            524288 kB
Dirty:             32768 kB
SReclaimable:    1048576 kB
SwapTotal:       8388608 kB
SwapFree:        6291456 kB
";
    let d = parse_proc_meminfo_detailed(meminfo);
    assert_eq!(d.total_mb, 16000);
    assert_eq!(d.available_mb, 9000);
    assert_eq!(d.used_mb, 7000);
    assert_eq!(d.free_mb, 1000);
    assert_eq!(d.buffers_mb, 256);
    assert_eq!(d.cached_mb, 7000);
    assert_eq!(d.sreclaimable_mb, 1024);
    assert_eq!(d.shmem_mb, 512);
    assert_eq!(d.dirty_mb, 32);
    assert_eq!(d.active_mb, 4000);
    assert_eq!(d.swap_total_mb, 8192);
    assert_eq!(d.swap_used_mb, 2048);
    assert_eq!(d.swap_cached_mb, 16);
    assert_eq!(d.cache_reclaimable_mb(), 8000);
    assert!((d.cache_reclaimable_pct() - 50.0).abs() < 0.01);
    assert!(d.used_mb + d.cache_reclaimable_mb() + d.free_mb <= d.total_mb);

    // Fallback when MemAvailable is absent
    let fallback_mem = "MemTotal: 4096000 kB\nMemFree: 1024000 kB\n";
    let df = parse_proc_meminfo_detailed(fallback_mem);
    assert_eq!(df.available_mb, 1000);
    assert_eq!(df.used_mb, 3000);
    assert_eq!(df.cache_reclaimable_mb(), 0);
    assert_eq!(parse_proc_meminfo_detailed(""), MemoryDetail::default());

    let psi = "\
some avg10=0.07 avg60=0.04 avg300=0.00 total=11173393
full avg10=0.03 avg60=0.02 avg300=0.00 total=10649740
";
    assert_eq!(parse_proc_pressure(psi), (Some(0.07), Some(0.03)));
    assert_eq!(parse_proc_pressure("invalid\n"), (None, None));

    let netdev = "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 99999999 1000 0 0 0 0 0 0 99999999 1000 0 0 0 0 0 0
docker0: 50000000 4000 1 2 0 0 0 0 40000000 3000 0 1 0 0 0 0
  wlo1: 12000000 10000 2 5 0 0 0 0 3000000 4000 1 3 0 0 0 0
enp3s0: 25000000 20000 0 0 0 0 0 0 8000000 6000 0 0 0 0 0 0
";
    let ifaces = parse_all_proc_net_dev(netdev);
    assert_eq!(ifaces.len(), 3);
    assert_eq!(ifaces[0].iface, "enp3s0");
    assert_eq!(ifaces[1].iface, "wlo1");
    assert_eq!(ifaces[1].rx_packets, 10000);
    assert_eq!(ifaces[1].rx_errs, 2);
    assert_eq!(ifaces[1].rx_drop, 5);
    assert_eq!(ifaces[1].tx_packets, 4000);
    assert_eq!(ifaces[1].tx_errs, 1);
    assert_eq!(ifaces[1].tx_drop, 3);
    assert_eq!(ifaces[2].iface, "docker0");
}

#[test]
fn test_mem_net_scaling_math_compact_formatters_and_spline_bounds() {
    assert_eq!(nice_rate_ceiling(0.0), 4.0);
    assert_eq!(nice_rate_ceiling(f32::NAN), 4.0);
    assert_eq!(nice_rate_ceiling(1.0), 4.0);
    assert_eq!(nice_rate_ceiling(1000.0), 2048.0);
    assert_eq!(nice_rate_ceiling(1840.0), 5120.0);

    assert_eq!(nice_power_ceiling(0.0), 15.0);
    assert_eq!(nice_power_ceiling(f32::INFINITY), 15.0);
    assert_eq!(nice_power_ceiling(12.0), 15.0);
    assert_eq!(nice_power_ceiling(18.4), 25.0);
    assert_eq!(nice_power_ceiling(45.0), 65.0);

    for log_scale in [true, false] {
        for ceil in [64.0f32, 2048.0, 102400.0] {
            assert_eq!(map_rate_norm(0.0, ceil, log_scale), 0.0);
            assert!((map_rate_norm(ceil, ceil, log_scale) - 1.0).abs() < 1e-5);
            let mut prev = -1.0f32;
            for &v in &[0.5f32, 2.5, 16.0, 48.0, 512.0, 4096.0] {
                if v <= ceil {
                    let norm = map_rate_norm(v, ceil, log_scale);
                    assert!(norm >= prev && norm <= 1.0);
                    prev = norm;
                    let back = invert_rate_norm(norm, ceil, log_scale);
                    assert!(
                        (back - v).abs() < 0.05,
                        "round-trip mismatch log={log_scale} ceil={ceil} v={v} back={back}"
                    );
                }
            }
        }
    }

    for (kbs, expected) in [
        (0.0, "0K"),
        (0.8, "0.8K"),
        (24.0, "24K"),
        (1843.2, "1.8M"),
        (122_880.0, "120M"),
        (1_258_291.2, "1.2G"),
    ] {
        let s = format_rate_compact(kbs);
        assert_eq!(s, expected);
        assert!(s.chars().count() <= 5);
    }

    assert_eq!(format_bytes_compact(0), "0B");
    assert_eq!(format_bytes_compact(512), "512B");
    assert_eq!(format_bytes_compact(42 * 1024), "42K");
    assert_eq!(format_bytes_compact(14_890_000), "14.2M");
    assert_eq!(format_bytes_compact(1_932_735_283), "1.8G");

    let neg_spline = MonotoneSpline::with_bounds(&[-5.0, 12.0, 2.5], -10.0, 20.0);
    assert!((neg_spline.eval(0.0) - (-5.0)).abs() < 1e-4);
    assert!((neg_spline.eval(1.0) - 12.0).abs() < 1e-4);
    assert!((neg_spline.eval(2.0) - 2.5).abs() < 1e-4);
    for step in 0..=20 {
        let v = neg_spline.eval(step as f32 * 0.1);
        assert!((-10.0..=20.0).contains(&v));
    }
}

#[test]
fn test_mem_net_panel_render_matrix_ac_guard_and_animation() {
    let make_history = |count: usize, power_val: f32| -> TelemetryHistory {
        let mut h = TelemetryHistory::new();
        for i in 0..count {
            let t = i as f32 * 0.25;
            let mem = (36.0 + (t * 0.4).sin() * 6.0).clamp(10.0, 92.0);
            let swap = (18.0 + (t * 0.25).cos() * 4.0).clamp(0.0, 80.0);
            let rx = (400.0 + (t * 1.1).sin().abs() * 2400.0).max(10.0);
            let tx = (60.0 + (t * 0.9).cos().abs() * 480.0).max(4.0);
            let snap = TelemetrySnapshot {
                cpu_usage_pct: 32.0,
                mem_pct: mem,
                swap_pct: swap,
                cpu_temp_c: Some(55.0),
                net_rx_kbs: rx,
                net_tx_kbs: tx,
                battery: BatteryTelemetry {
                    power_watts: power_val,
                    ..Default::default()
                },
                ..Default::default()
            };
            h.push_snapshot(&snap);
        }
        h
    };

    // 1. Verify AC Guard bug-fix: status="Not charging" & power=0 must show "Guard", never "Charging"
    let mut app = App::new_detached();
    app.active_tab = ActiveTab::System;
    app.panel_focus[ActiveTab::System.index()] = 1;
    app.telemetry.mem_used_mb = 6144;
    app.telemetry.mem_total_mb = 16384;
    app.telemetry.mem_pct = 37.5;
    app.telemetry.mem_detail = MemoryDetail {
        used_mb: 6144,
        total_mb: 16384,
        available_mb: 10240,
        free_mb: 1024,
        cached_mb: 8500,
        sreclaimable_mb: 716,
        buffers_mb: 128,
        shmem_mb: 480,
        dirty_mb: 16,
        swap_used_mb: 2662,
        swap_total_mb: 8192,
        psi_some_avg10: Some(0.07),
        psi_full_avg10: Some(0.03),
        ..Default::default()
    };
    app.telemetry.swap_used_mb = 2662;
    app.telemetry.swap_total_mb = 8192;
    app.telemetry.swap_pct = 32.5;
    app.telemetry.battery = BatteryTelemetry {
        present: true,
        capacity_pct: 79,
        status: "Not charging".into(),
        ac_online: true,
        power_watts: 0.0,
        voltage_v: 12.2,
        energy_wh: 38.2,
        energy_full_wh: 48.1,
        energy_design_wh: 56.0,
        health_pct: 85.9,
        cycle_count: Some(64),
        charge_limit_sysfs: Some(80),
    };
    app.telemetry.power_source = PowerSource::AcBypass;
    app.telemetry.net_iface = "wlo1".into();
    app.telemetry.net_ifaces = vec!["wlo1".into(), "enp3s0".into()];
    app.history = make_history(45, 0.0);
    app.springs.mem_pct.snap(37.5);
    app.springs.swap_pct.snap(32.5);
    app.springs.mem_cache_pct.snap(56.25);

    {
        let backend = TestBackend::new(130, 40);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        app.effects.clear();
    }

    {
        let backend = TestBackend::new(130, 40);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        let p1 = app.hitboxes.panel_rects[1];
        let buf = terminal.backend().buffer();
        let mut p1_text = String::new();
        for y in p1.y..p1.bottom() {
            for x in p1.x..p1.right() {
                p1_text.push_str(buf[(x, y)].symbol());
            }
            p1_text.push('\n');
        }
        assert!(
            p1_text.contains("Guard"),
            "Expected AC Guard label in Panel 2, got:\n{p1_text}"
        );
        assert!(
            !p1_text.contains("Charging"),
            "Did not expect false Charging status in AC Guard mode:\n{p1_text}"
        );
    }

    // Check Discharging and Charging labels render accurately
    app.telemetry.battery.ac_online = false;
    app.telemetry.battery.status = "Discharging".into();
    app.telemetry.battery.power_watts = 16.5;
    app.telemetry.power_source = PowerSource::BatteryDischarge;
    app.springs.power_watts.snap(16.5);
    {
        let backend = TestBackend::new(130, 40);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        let p1 = app.hitboxes.panel_rects[1];
        let buf = terminal.backend().buffer();
        let text: String = (p1.y..p1.bottom())
            .flat_map(|y| (p1.x..p1.right()).map(move |x| buf[(x, y)].symbol()))
            .collect();
        assert!(text.contains("-16.5W"), "Expected discharge wattage");
    }

    app.telemetry.battery.ac_online = true;
    app.telemetry.battery.status = "Charging".into();
    app.telemetry.battery.power_watts = 22.0;
    app.telemetry.power_source = PowerSource::BatteryCharge;
    app.springs.power_watts.snap(22.0);
    {
        let backend = TestBackend::new(130, 40);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        let p1 = app.hitboxes.panel_rects[1];
        let buf = terminal.backend().buffer();
        let text: String = (p1.y..p1.bottom())
            .flat_map(|y| (p1.x..p1.right()).map(move |x| buf[(x, y)].symbol()))
            .collect();
        assert!(text.contains("+22.0W"), "Expected charging wattage");
    }

    // 2. Full render matrix across modes, scales, sizes, themes, and scrub/zoom states
    for count in [15usize, 90usize] {
        app.history = make_history(count, 18.4);
        for mode in [
            MemNetGraphMode::NetMirror,
            MemNetGraphMode::PowerRam,
            MemNetGraphMode::TriSync,
        ] {
            app.mem_net_mode = mode;
            for log_scale in [true, false] {
                app.mem_net_log_scale = log_scale;
                for (w, h) in [(140, 42), (82, 24), (40, 12)] {
                    app.resize(w, h);
                    for (preset, transparent, no_color, reduced, glyph) in [
                        (ThemePreset::Ronin, false, false, false, GlyphMode::Nerd),
                        (
                            ThemePreset::NativeAnsi,
                            true,
                            false,
                            false,
                            GlyphMode::Unicode,
                        ),
                        (ThemePreset::Ronin, true, false, false, GlyphMode::Ascii),
                        (ThemePreset::Ronin, false, true, true, GlyphMode::Ascii),
                    ] {
                        app.theme = if no_color {
                            ThemePalette::from_preset(preset).into_monochrome()
                        } else {
                            ThemePalette::from_preset(preset).with_transparent(transparent)
                        };
                        app.transparent = transparent;
                        app.no_color = no_color;
                        app.reduced_motion = reduced;
                        app.glyph_mode = glyph;

                        let backend = TestBackend::new(w, h);
                        let mut terminal = Terminal::new(backend).unwrap();
                        app.zoomed_panel = None;
                        app.scrub_offset = None;
                        terminal
                            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                            .unwrap();

                        app.zoomed_panel = Some(1);
                        terminal
                            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                            .unwrap();

                        app.zoomed_panel = None;
                        app.scrub_offset = Some(4);
                        terminal
                            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                            .unwrap();
                    }
                }
            }
        }
    }

    // 3. Live animation evolution on Panel 2 + reduced_motion freezes animation
    let mut anim_app = App::new_detached();
    if let Some(ref mut amb) = anim_app.ambient {
        amb.set_mode(AmbientMode::Off);
    }
    anim_app.effects.clear();
    anim_app.theme = ThemePalette::from_preset(ThemePreset::Ronin);
    anim_app.history = make_history(50, 21.0);
    anim_app.telemetry.mem_pct = 48.0;
    anim_app.telemetry.swap_pct = 15.0;
    anim_app.telemetry.net_rx_kbs = 1800.0;
    anim_app.telemetry.net_tx_kbs = 320.0;
    anim_app.telemetry.battery.power_watts = 21.0;
    anim_app.springs.mem_pct.snap(48.0);
    anim_app.springs.swap_pct.snap(15.0);
    anim_app.springs.net_rx_kbs.snap(1800.0);
    anim_app.springs.net_tx_kbs.snap(320.0);
    anim_app.springs.power_watts.snap(21.0);
    anim_app.active_tab = ActiveTab::System;
    anim_app.panel_focus[ActiveTab::System.index()] = 1;
    anim_app.mem_net_mode = MemNetGraphMode::TriSync;

    {
        let backend = TestBackend::new(120, 38);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| anim_app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        anim_app.effects.clear();
    }

    let capture_p1 = |a: &mut App, phase: f32| {
        a.phase_secs = phase;
        let backend = TestBackend::new(120, 38);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| a.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        let p1 = a.hitboxes.panel_rects[1];
        let buf = terminal.backend().buffer();
        let mut cells = Vec::new();
        for y in p1.y..p1.bottom() {
            for x in p1.x..p1.right() {
                let c = &buf[(x, y)];
                cells.push((c.symbol().to_string(), c.fg, c.bg));
            }
        }
        cells
    };

    let f_a = capture_p1(&mut anim_app, 0.25);
    let f_b = capture_p1(&mut anim_app, 1.35);
    assert_ne!(f_a, f_b, "Expected Panel 2 animations to evolve over time");

    anim_app.reduced_motion = true;
    assert_eq!(anim_app.pacing_mode().0, "IDLE");
    let r_a = capture_p1(&mut anim_app, 0.25);
    let r_b = capture_p1(&mut anim_app, 1.35);
    assert_eq!(
        r_a, r_b,
        "Expected reduced_motion to keep Panel 2 frames deterministic"
    );
}

#[test]
fn test_mem_net_panel_keys_and_mouse_hitboxes() {
    let mut app = App::new_demo(HachiConfig::default(), LaunchOverrides::default());
    app.active_tab = ActiveTab::System;
    app.panel_focus[ActiveTab::System.index()] = 1;

    assert_eq!(app.mem_net_mode, MemNetGraphMode::NetMirror);
    assert!(app.mem_net_log_scale);

    let send_key = |a: &mut App, code: KeyCode| {
        a.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    };

    send_key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.mem_net_mode, MemNetGraphMode::PowerRam);
    send_key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.mem_net_mode, MemNetGraphMode::TriSync);
    send_key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.mem_net_mode, MemNetGraphMode::NetMirror);

    send_key(&mut app, KeyCode::Char('g'));
    assert!(!app.mem_net_log_scale);

    send_key(&mut app, KeyCode::Char('i'));
    assert_eq!(app.selected_net_iface.as_deref(), Some("wlo1"));
    send_key(&mut app, KeyCode::Char('i'));
    assert_eq!(app.selected_net_iface.as_deref(), Some("enp3s0"));
    assert_eq!(app.telemetry.net_iface, "enp3s0");
    send_key(&mut app, KeyCode::Char('i'));
    assert!(app.selected_net_iface.is_none());

    app.net_session_rx_bytes = 50_000;
    app.net_session_peak_rx = 900.0;
    send_key(&mut app, KeyCode::Char('c'));
    assert_eq!(app.net_session_rx_bytes, 0);
    assert_eq!(app.net_session_peak_rx, 0.0);

    send_key(&mut app, KeyCode::Left);
    assert_eq!(app.scrub_offset, Some(1));
    send_key(&mut app, KeyCode::Left);
    assert_eq!(app.scrub_offset, Some(2));
    send_key(&mut app, KeyCode::Right);
    assert_eq!(app.scrub_offset, Some(1));
    send_key(&mut app, KeyCode::Enter);
    assert_eq!(app.scrub_offset, None);

    // Render to populate mouse hitboxes and verify click interaction
    {
        let backend = TestBackend::new(130, 40);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
    }

    let mode_rect = app.hitboxes.sys_mem_mode_chip_rect;
    let scale_rect = app.hitboxes.sys_mem_scale_chip_rect;
    let iface_rect = app.hitboxes.sys_net_iface_chip_rect;
    assert!(mode_rect.width >= 5 && scale_rect.width >= 5 && iface_rect.width >= 6);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: mode_rect.x,
        row: mode_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.mem_net_mode, MemNetGraphMode::PowerRam);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: scale_rect.x,
        row: scale_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.mem_net_log_scale);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: iface_rect.x,
        row: iface_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.selected_net_iface.as_deref(), Some("wlo1"));
}

#[test]
fn test_nmcli_extended_parsers_and_terse_unescaping() {
    let fields = split_nmcli_terse_fields(
        r" *:My\:Wifi:72:WPA2:6:2437 MHz:270 Mbit/s:6C\:5A\:B0\:46\:28\:70",
    );
    assert_eq!(fields.len(), 8);
    assert_eq!(fields[1], "My:Wifi");
    assert_eq!(fields[7], "6C:5A:B0:46:28:70");

    let list_ext = "\
 :xero-2.4:72:WPA1 WPA2:2:2417 MHz:270 Mbit/s:6C\\:5A\\:B0\\:46\\:28\\:70
*:xero-5:50:WPA1 WPA2:149:5745 MHz:1170 Mbit/s:6C\\:5A\\:B0\\:46\\:28\\:72
 :xero-5:38:WPA2:153:5765 MHz:866 Mbit/s:6C\\:5A\\:B0\\:46\\:28\\:74
 :Sumon_5G:37:WPA2:36:5180 MHz:1170 Mbit/s:3C\\:64\\:CF\\:21\\:A1\\:EB
 ::40:WPA2:149:5745 MHz:1170 Mbit/s:3E\\:64\\:CF\\:71\\:A1\\:EB
";
    let nets = parse_nmcli_wifi_list(list_ext);
    assert_eq!(nets.len(), 3);
    assert!(nets[0].in_use);
    assert_eq!(nets[0].ssid, "xero-5");
    assert_eq!(nets[0].signal, 50);
    assert_eq!(nets[0].channel, Some(149));
    assert_eq!(nets[0].freq_mhz, Some(5745));
    assert_eq!(nets[0].rate_mbps, Some(1170));
    assert_eq!(nets[0].bssid, "6C:5A:B0:46:28:72");
    assert_eq!(nets[0].ap_count, 2);
    assert_eq!(nets[0].band(), WifiBand::Band5);
    assert_eq!(nets[0].security_short(), "WPA2");
    assert_eq!(nets[1].ssid, "xero-2.4");
    assert_eq!(nets[1].band(), WifiBand::Band24);

    let aps = parse_nmcli_wifi_aps(list_ext);
    assert_eq!(aps.len(), 5);
    assert_eq!(aps[4].ssid, "<hidden>");
    assert_eq!(aps[4].freq_mhz, 5745);

    let saved = parse_nmcli_saved_wifi(
        "xero-5:802-11-wireless\nHomeNet:wifi\nlo:loopback\nWired 1:802-3-ethernet\n",
    );
    assert_eq!(saved, vec!["xero-5", "HomeNet"]);

    let dev_ip = "GENERAL.DEVICE:wlo1\nIP4.ADDRESS[1]:192.168.0.104/24\nIP4.GATEWAY:192.168.0.1\n";
    assert_eq!(
        parse_nmcli_dev_ip(dev_ip),
        (Some("192.168.0.104/24".into()), Some("192.168.0.1".into()))
    );
    assert_eq!(
        parse_nmcli_dev_ip("IP4.ADDRESS:\nIP4.GATEWAY:--\n"),
        (None, None)
    );
}

#[test]
fn test_wifi_rf_math_and_filter_sort() {
    assert_eq!(signal_to_dbm(0), -100);
    assert_eq!(signal_to_dbm(50), -70);
    assert_eq!(signal_to_dbm(100), -40);

    let peak = rf_channel_envelope(2437.0, 2437.0, 11.0, 0.8);
    assert!((peak - 0.8).abs() < 1e-5);
    assert_eq!(rf_channel_envelope(2448.0, 2437.0, 11.0, 0.8), 0.0);
    assert_eq!(rf_channel_envelope(2462.0, 2437.0, 11.0, 0.8), 0.0);
    let left = rf_channel_envelope(2432.0, 2437.0, 11.0, 0.8);
    let right = rf_channel_envelope(2442.0, 2437.0, 11.0, 0.8);
    assert!((left - right).abs() < 1e-5 && left > 0.0 && left < peak);

    let a1 = ap_azimuth_rad("6C:5A:B0:46:28:72");
    let a2 = ap_azimuth_rad("6C:5A:B0:46:28:72");
    let b = ap_azimuth_rad("3C:64:CF:21:A1:EB");
    assert_eq!(a1, a2);
    assert_ne!(a1, b);
    assert!((0.0..=std::f32::consts::TAU).contains(&a1));

    let wifi = WifiState {
        radio_enabled: true,
        networks: vec![
            WifiNetwork {
                in_use: false,
                ssid: "Alpha_2G".into(),
                signal: 45,
                channel: Some(11),
                freq_mhz: Some(2462),
                rate_mbps: Some(144),
                saved: false,
                ..Default::default()
            },
            WifiNetwork {
                in_use: true,
                ssid: "Zebra_5G".into(),
                signal: 70,
                channel: Some(149),
                freq_mhz: Some(5745),
                rate_mbps: Some(1200),
                saved: true,
                ..Default::default()
            },
            WifiNetwork {
                in_use: false,
                ssid: "Beta_6G".into(),
                signal: 85,
                channel: Some(37),
                freq_mhz: Some(6135),
                rate_mbps: Some(2400),
                saved: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    assert_eq!(
        filtered_wifi_indices(&wifi, WifiFilterMode::All, WifiSortMode::SignalDesc),
        vec![1, 2, 0]
    );
    assert_eq!(
        filtered_wifi_indices(&wifi, WifiFilterMode::All, WifiSortMode::ChannelAsc),
        vec![0, 2, 1]
    );
    assert_eq!(
        filtered_wifi_indices(&wifi, WifiFilterMode::All, WifiSortMode::RateDesc),
        vec![2, 1, 0]
    );
    assert_eq!(
        filtered_wifi_indices(&wifi, WifiFilterMode::All, WifiSortMode::NameAsc),
        vec![0, 2, 1]
    );
    assert_eq!(
        filtered_wifi_indices(&wifi, WifiFilterMode::Band24, WifiSortMode::SignalDesc),
        vec![0]
    );
    assert_eq!(
        filtered_wifi_indices(&wifi, WifiFilterMode::Band56, WifiSortMode::SignalDesc),
        vec![1, 2]
    );
    assert_eq!(
        filtered_wifi_indices(&wifi, WifiFilterMode::Saved, WifiSortMode::SignalDesc),
        vec![1, 2]
    );
}

#[test]
fn test_wifi_panel_render_matrix_and_animations() {
    let mut app = App::new_demo(HachiConfig::default(), LaunchOverrides::default());
    app.active_tab = ActiveTab::MediaNet;
    app.panel_focus[ActiveTab::MediaNet.index()] = 1;

    // Prime once and clear boot cascade
    {
        let backend = TestBackend::new(110, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        app.effects.clear();
    }

    // 1. Inline passphrase prompt must mask characters and NEVER reveal plaintext
    app.wifi_pass_prompt = Some(("NeonLab_5G".into(), "supersecret".into()));
    {
        let backend = TestBackend::new(110, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        let p1 = app.hitboxes.panel_rects[1];
        let buf = terminal.backend().buffer();
        let p1_text: String = (p1.y..p1.bottom())
            .flat_map(|y| (p1.x..p1.right()).map(move |x| buf[(x, y)].symbol()))
            .collect();
        assert!(
            p1_text.contains("***********_"),
            "Expected masked passphrase dots in Panel 2: {p1_text}"
        );
        assert!(
            !p1_text.contains("supersecret"),
            "Plaintext Wi-Fi passphrase leaked in buffer!"
        );
    }
    app.wifi_pass_prompt = None;

    // 2. Render matrix across scope modes, RF bands, filters, radio on/off, scan, sizes, themes, zoomed & scrub
    for mode in [
        WifiScopeMode::RfSpectrum,
        WifiScopeMode::NetScope,
        WifiScopeMode::SignalRadar,
    ] {
        app.wifi_scope_mode = mode;
        for band in [
            WifiRfBandView::All,
            WifiRfBandView::Band24,
            WifiRfBandView::Band56,
        ] {
            app.wifi_rf_band = band;
            for radio_on in [true, false] {
                app.tools.wifi.radio_enabled = radio_on;
                app.wifi_scan_age = if radio_on { 0.4 } else { 10.0 };
                for (w, h) in [(140, 42), (110, 34), (82, 24), (40, 12)] {
                    app.resize(w, h);
                    for (preset, transparent, no_color, reduced, glyph) in [
                        (ThemePreset::Ronin, false, false, false, GlyphMode::Nerd),
                        (
                            ThemePreset::NativeAnsi,
                            true,
                            false,
                            false,
                            GlyphMode::Unicode,
                        ),
                        (ThemePreset::Ronin, true, false, false, GlyphMode::Ascii),
                        (ThemePreset::Ronin, false, true, true, GlyphMode::Ascii),
                    ] {
                        app.theme = if no_color {
                            ThemePalette::from_preset(preset).into_monochrome()
                        } else {
                            ThemePalette::from_preset(preset).with_transparent(transparent)
                        };
                        app.transparent = transparent;
                        app.no_color = no_color;
                        app.reduced_motion = reduced;
                        app.glyph_mode = glyph;

                        let backend = TestBackend::new(w, h);
                        let mut terminal = Terminal::new(backend).unwrap();
                        app.zoomed_panel = None;
                        app.scrub_offset = None;
                        terminal
                            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                            .unwrap();

                        app.zoomed_panel = Some(1);
                        terminal
                            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                            .unwrap();

                        app.zoomed_panel = None;
                        if mode == WifiScopeMode::NetScope {
                            app.scrub_offset = Some(4);
                            terminal
                                .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                                .unwrap();
                        }
                    }
                }
            }
        }
    }

    // 3. Verify 60Hz animation evolution across all 3 scope modes & deterministic reduced_motion
    let mut anim_app = App::new_detached();
    DemoSim::seed_app(
        &mut anim_app.state,
        &mut anim_app.telemetry,
        &mut anim_app.history,
        &mut anim_app.tools,
        &mut anim_app.proc_tab.snapshot,
        &mut anim_app.toolbox,
    );
    if let Some(ref mut amb) = anim_app.ambient {
        amb.set_mode(AmbientMode::Off);
    }
    anim_app.effects.clear();
    anim_app.active_tab = ActiveTab::MediaNet;
    anim_app.panel_focus[ActiveTab::MediaNet.index()] = 1;
    anim_app.wifi_idx = 2;
    anim_app.springs.net_rx_kbs.snap(1840.0);
    anim_app.springs.net_tx_kbs.snap(245.0);

    {
        let backend = TestBackend::new(110, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| anim_app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        anim_app.effects.clear();
    }

    let capture_p1 = |a: &mut App, phase: f32| {
        a.phase_secs = phase;
        let backend = TestBackend::new(110, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| a.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        let p1 = a.hitboxes.panel_rects[1];
        let buf = terminal.backend().buffer();
        let mut cells = Vec::new();
        for y in p1.y..p1.bottom() {
            for x in p1.x..p1.right() {
                let c = &buf[(x, y)];
                cells.push((c.symbol().to_string(), c.fg, c.bg));
            }
        }
        cells
    };

    assert_eq!(anim_app.pacing_mode().0, "60Hz");
    for mode in [
        WifiScopeMode::RfSpectrum,
        WifiScopeMode::NetScope,
        WifiScopeMode::SignalRadar,
    ] {
        anim_app.wifi_scope_mode = mode;
        let fa = capture_p1(&mut anim_app, 0.25);
        let fb = capture_p1(&mut anim_app, 1.35);
        assert_ne!(
            fa, fb,
            "Expected live animation evolution in Wi-Fi mode {:?}",
            mode
        );
    }

    anim_app.reduced_motion = true;
    assert_eq!(anim_app.pacing_mode().0, "IDLE");
    anim_app.wifi_scope_mode = WifiScopeMode::SignalRadar;
    let ra = capture_p1(&mut anim_app, 0.25);
    let rb = capture_p1(&mut anim_app, 1.35);
    assert_eq!(ra, rb, "Expected reduced_motion to keep radar frame static");
}

#[test]
fn test_wifi_panel_keys_passphrase_and_mouse_hitboxes() {
    let mut app = App::new_demo(HachiConfig::default(), LaunchOverrides::default());
    app.active_tab = ActiveTab::MediaNet;
    app.panel_focus[ActiveTab::MediaNet.index()] = 1;

    let send_key = |a: &mut App, code: KeyCode| {
        a.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    };

    assert_eq!(app.wifi_scope_mode, WifiScopeMode::RfSpectrum);
    send_key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.wifi_scope_mode, WifiScopeMode::NetScope);
    send_key(&mut app, KeyCode::Char('g'));
    assert!(!app.wifi_net_log_scale);
    send_key(&mut app, KeyCode::Left);
    assert_eq!(app.scrub_offset, Some(1));
    send_key(&mut app, KeyCode::Char('0'));
    assert_eq!(app.scrub_offset, None);

    send_key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.wifi_scope_mode, WifiScopeMode::SignalRadar);
    send_key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.wifi_scope_mode, WifiScopeMode::RfSpectrum);

    send_key(&mut app, KeyCode::Right);
    assert_eq!(app.wifi_rf_band, WifiRfBandView::Band24);

    send_key(&mut app, KeyCode::Char('b'));
    assert_eq!(app.wifi_filter, WifiFilterMode::Band56);
    send_key(&mut app, KeyCode::Char('o'));
    assert_eq!(app.wifi_sort, WifiSortMode::ChannelAsc);
    send_key(&mut app, KeyCode::Char('b'));
    send_key(&mut app, KeyCode::Char('b'));
    send_key(&mut app, KeyCode::Char('b'));
    assert_eq!(app.wifi_filter, WifiFilterMode::All);

    app.wifi_scan_age = 9.0;
    send_key(&mut app, KeyCode::Char('R'));
    assert_eq!(app.wifi_scan_age, 0.0);

    // Disconnect active Wi-Fi in demo
    assert!(app.tools.wifi.active_ssid.is_some());
    send_key(&mut app, KeyCode::Char('x'));
    assert!(app.tools.wifi.active_ssid.is_none());

    // Forget saved profile in demo
    app.wifi_sort = WifiSortMode::SignalDesc;
    app.wifi_idx = 2; // RoninMesh_6E (saved)
    assert!(app.tools.wifi.networks[1].saved);
    send_key(&mut app, KeyCode::Char('D'));
    assert!(!app.tools.wifi.networks[1].saved);

    // Live-mode inline passphrase prompt (on unsaved secured AP)
    app.demo = None;
    app.wifi_idx = 4; // NeonLab_5G (unsaved WPA2)
    send_key(&mut app, KeyCode::Enter);
    assert_eq!(
        app.wifi_pass_prompt,
        Some(("NeonLab_5G".into(), String::new()))
    );
    send_key(&mut app, KeyCode::Char('q')); // must NOT quit app while prompt open!
    send_key(&mut app, KeyCode::Char('9'));
    assert!(!app.should_quit);
    assert_eq!(
        app.wifi_pass_prompt,
        Some(("NeonLab_5G".into(), "q9".into()))
    );
    send_key(&mut app, KeyCode::Backspace);
    assert_eq!(
        app.wifi_pass_prompt,
        Some(("NeonLab_5G".into(), "q".into()))
    );
    send_key(&mut app, KeyCode::Esc);
    assert!(app.wifi_pass_prompt.is_none());

    // Render and test mouse hitboxes
    {
        let backend = TestBackend::new(110, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
    }

    let mode_rect = app.hitboxes.wifi_mode_chip_rect;
    let sub_rect = app.hitboxes.wifi_sub_chip_rect;
    let flt_rect = app.hitboxes.wifi_filter_chip_rect;
    let sort_rect = app.hitboxes.wifi_sort_chip_rect;
    let scan_rect = app.hitboxes.wifi_scan_chip_rect;
    assert!(
        mode_rect.width >= 5
            && sub_rect.width >= 4
            && flt_rect.width >= 4
            && sort_rect.width >= 4
            && scan_rect.width >= 5
    );
    assert!(!app.hitboxes.wifi_row_rects.is_empty());

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: sub_rect.x,
        row: sub_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.wifi_rf_band, WifiRfBandView::Band56);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: mode_rect.x,
        row: mode_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.wifi_scope_mode, WifiScopeMode::NetScope);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: flt_rect.x,
        row: flt_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.wifi_filter, WifiFilterMode::Band56);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: sort_rect.x,
        row: sort_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.wifi_sort, WifiSortMode::ChannelAsc);

    app.wifi_scan_age = 8.0;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: scan_rect.x,
        row: scan_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.wifi_scan_age, 0.0);

    let (row_rect, target_idx) = app.hitboxes.wifi_row_rects[0];
    app.wifi_idx = 0;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: row_rect.x,
        row: row_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.wifi_idx, target_idx);
}

#[test]
fn test_wpctl_sources_and_audio_dsp_waveform() {
    let wpctl_out = "\
Audio
 ├─ Sinks:
 │  *   54. Built-in Audio Analog Stereo        [vol: 0.64]
 │      62. Sony WH-1000XM5 (LDAC)              [vol: 0.80]
 ├─ Sources:
 │  *   55. Built-in Dual-Array Mic             [vol: 0.75]
 │      71. Shure MV7 USB Podcast Mic           [vol: 0.90 MUTED]
 └─ Streams:
";
    let sources = parse_wpctl_sources(wpctl_out);
    assert_eq!(
        sources,
        vec![
            AudioSource {
                id: 55,
                name: "Built-in Dual-Array Mic".into(),
                is_default: true,
            },
            AudioSource {
                id: 71,
                name: "Shure MV7 USB Podcast Mic".into(),
                is_default: false,
            },
        ]
    );

    // Rising zero-crossing triggered waveform extraction
    let (empty_wf, empty_rms, empty_peak) = extract_triggered_waveform(&[]);
    assert_eq!(empty_wf, [0.0; WAVEFORM_SAMPLES]);
    assert_eq!(empty_rms, 0.0);
    assert_eq!(empty_peak, 0.0);

    let mut samples = vec![0.0f32; 256];
    for (i, s) in samples.iter_mut().enumerate() {
        *s = 0.8 * (i as f32 / 256.0 * std::f32::consts::TAU * 4.0).sin();
    }
    let (wf, rms, peak) = extract_triggered_waveform(&samples);
    assert!(wf[0] >= 0.0);
    assert!(wf.iter().all(|&v| (-1.0..=1.0).contains(&v)));
    assert!(rms > 0.45 && rms < 0.70);
    assert!(peak > 0.75);

    // SpectrumState DSP beat_pulse, energy bands, VU & waterfall ring buffer
    let mut spec = SpectrumState::default();
    let mut low_heavy = [0.1f32; SPECTRUM_BANDS];
    low_heavy[0..4].fill(0.85);
    spec.update_from_target(&low_heavy, 0.05, false, true);
    assert!(spec.bass_energy > spec.mid_energy);
    assert!(spec.beat_pulse > 0.0);
    assert!(!spec.waterfall.is_empty());

    for _ in 0..(WATERFALL_HISTORY + 6) {
        spec.update_from_target(&low_heavy, 0.05, false, true);
    }
    assert_eq!(spec.waterfall.len(), WATERFALL_HISTORY);

    spec.update_pcm_telemetry(&wf, rms, peak, 0.02, false, false);
    assert!(spec.rms_db > -20.0 && spec.rms_db <= 0.0);
    assert!(spec.peak_db >= spec.rms_db);
    assert!(spec.vu_level > 0.2);

    spec.update_pcm_telemetry(&wf, rms, peak, 0.02, false, true);
    assert_eq!(spec.rms_db, -60.0);
    assert_eq!(spec.vu_level, 0.0);
}

#[test]
fn test_audio_bar_math_and_db_conversions() {
    assert_eq!(volume_pct_to_db(0), None);
    assert_eq!(format_db_compact(volume_pct_to_db(0)), "-∞dB");

    let unity = volume_pct_to_db(100).unwrap();
    assert!(unity.abs() < 1e-4);
    assert_eq!(format_db_compact(Some(unity)), "0.0dB");

    let boost = volume_pct_to_db(150).unwrap();
    assert!(boost > 10.0 && boost < 11.0);
    assert!(format_db_compact(Some(boost)).starts_with('+'));

    let bar = ratatui::layout::Rect::new(10, 4, 30, 1);
    assert_eq!(map_pos_to_audio_volume(bar, 11, 150), 0);
    assert_eq!(map_pos_to_audio_volume(bar, 38, 150), 150);
    let mid_v = map_pos_to_audio_volume(bar, 24, 150);
    assert!((65..=85).contains(&mid_v));

    let tl = ratatui::layout::Rect::new(4, 2, 21, 1);
    assert_eq!(map_pos_to_mpris_secs(tl, 4, 200), 0);
    assert_eq!(map_pos_to_mpris_secs(tl, 14, 200), 100);
    assert_eq!(map_pos_to_mpris_secs(tl, 24, 200), 200);

    let e0 = track_waveform_envelope(12345, 7, 40);
    let e1 = track_waveform_envelope(12345, 7, 40);
    assert_eq!(e0, e1);
    assert!((0.18..=1.0).contains(&e0));

    assert_eq!(
        infer_audio_device_glyph("Sony WH-1000XM5 (LDAC)", false, false),
        "☊"
    );
    assert_eq!(
        infer_audio_device_glyph("Sony WH-1000XM5 (LDAC)", false, true),
        "[H]"
    );
    assert_eq!(
        infer_audio_device_glyph("HDMI / DisplayPort 2 Audio", false, false),
        "▣"
    );
    assert_eq!(
        infer_audio_device_glyph("Shure MV7 USB Podcast Mic", true, false),
        "◈"
    );
}

#[test]
fn test_audio_panel_render_matrix_and_animations() {
    let mut app = App::new_demo(HachiConfig::default(), LaunchOverrides::default());
    app.active_tab = ActiveTab::MediaNet;
    app.panel_focus[ActiveTab::MediaNet.index()] = 0;

    {
        let backend = TestBackend::new(110, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        app.effects.clear();
    }

    let modes = [
        AudioVizMode::HarmonicSpectrum,
        AudioVizMode::Oscilloscope,
        AudioVizMode::Waterfall,
    ];
    for &mode in &modes {
        for &alt in &[false, true] {
            for &zoom in &[None, Some(0)] {
                app.audio_viz_mode = mode;
                app.audio_viz_alt = alt;
                app.zoomed_panel = zoom;
                app.phase_secs = if alt { 2.4 } else { 1.1 };
                app.spectrum
                    .step_demo(app.phase_secs, 0.9, false, 0.05, false);

                let backend = TestBackend::new(110, 34);
                let mut terminal = Terminal::new(backend).unwrap();
                terminal
                    .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                    .unwrap();
                let rendered: String = terminal
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .map(|c| c.symbol())
                    .collect();
                assert!(rendered.contains("PipeWire Audio & Media"));
                assert!(rendered.contains(mode.short_label()));
            }
        }
    }

    // Muted + overdrive + ASCII + NativeAnsi + no_color + tiny terminal guard
    app.zoomed_panel = None;
    app.audio_viz_mode = AudioVizMode::HarmonicSpectrum;
    app.audio_viz_alt = false;
    app.tools.audio.sink_volume = 135;
    app.tools.audio.sink_muted = false;
    for &(no_color, transparent, glyph_mode, w, h) in &[
        (false, false, GlyphMode::Ascii, 110u16, 34u16),
        (true, true, GlyphMode::Unicode, 100, 30),
        (false, false, GlyphMode::Nerd, 40, 12),
    ] {
        app.no_color = no_color;
        app.transparent = transparent;
        app.glyph_mode = glyph_mode;
        let base_theme =
            ThemePalette::from_preset(ThemePreset::NativeAnsi).with_transparent(transparent);
        app.theme = if no_color {
            base_theme.into_monochrome()
        } else {
            base_theme
        };
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
    }

    // Animation advancement vs reduced_motion determinism
    app.no_color = false;
    app.transparent = false;
    app.glyph_mode = GlyphMode::Nerd;
    app.theme = ThemePalette::from_preset(ThemePreset::Ronin);
    app.tools.audio.sink_muted = false;
    app.reduced_motion = false;

    let draw_panel_text = |app_ref: &mut App| -> String {
        let backend = TestBackend::new(110, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app_ref.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    };

    app.phase_secs = 0.2;
    app.spectrum.step_demo(0.2, 0.85, false, 0.05, false);
    let f0 = draw_panel_text(&mut app);
    app.phase_secs = 1.9;
    app.spectrum.step_demo(1.9, 0.85, false, 0.05, false);
    let f1 = draw_panel_text(&mut app);
    assert_ne!(f0, f1);

    app.reduced_motion = true;
    app.effects.clear();
    app.spectrum.step_demo(1.9, 0.85, false, 0.05, true);
    let r0 = draw_panel_text(&mut app);
    let r1 = draw_panel_text(&mut app);
    assert_eq!(r0, r1);
}

#[test]
fn test_audio_panel_keys_drag_seek_and_mouse_hitboxes() {
    let mut app = App::new_demo(HachiConfig::default(), LaunchOverrides::default());
    app.active_tab = ActiveTab::MediaNet;
    app.panel_focus[ActiveTab::MediaNet.index()] = 0;

    let press = |app_ref: &mut App, code: KeyCode| {
        app_ref.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    };

    // Visualizer & device mode cycling keys
    assert_eq!(app.audio_viz_mode, AudioVizMode::HarmonicSpectrum);
    press(&mut app, KeyCode::Char('v'));
    assert_eq!(app.audio_viz_mode, AudioVizMode::Oscilloscope);
    press(&mut app, KeyCode::Char('b'));
    assert!(app.audio_viz_alt);
    press(&mut app, KeyCode::Char('i'));
    assert!(app.audio_show_sources);

    // MPRIS controls: play/pause, cycle player, seek +/- 10s, track next
    let orig_status = app.mpris.status.clone();
    press(&mut app, KeyCode::Char('p'));
    assert_ne!(app.mpris.status, orig_status);
    let orig_player = app.mpris.player_name.clone();
    press(&mut app, KeyCode::Char('P'));
    assert_ne!(app.mpris.player_name, orig_player);

    app.mpris.position_secs = 50;
    press(&mut app, KeyCode::Char('}'));
    assert_eq!(app.mpris.position_secs, 60);
    press(&mut app, KeyCode::Char('{'));
    assert_eq!(app.mpris.position_secs, 50);

    // Volume fine/coarse/unity & quick mutes
    app.audio_idx = 0;
    app.tools.audio.sink_volume = 64;
    press(&mut app, KeyCode::Right);
    assert_eq!(app.tools.audio.sink_volume, 69);
    press(&mut app, KeyCode::Char('-'));
    assert_eq!(app.tools.audio.sink_volume, 68);
    press(&mut app, KeyCode::Char('='));
    assert_eq!(app.tools.audio.sink_volume, 69);
    press(&mut app, KeyCode::Char('0'));
    assert_eq!(app.tools.audio.sink_volume, 100);
    press(&mut app, KeyCode::Char('M'));
    assert!(app.tools.audio.sink_muted);
    press(&mut app, KeyCode::Char('M'));
    assert!(!app.tools.audio.sink_muted);
    press(&mut app, KeyCode::Char('u'));
    assert!(app.tools.audio.source_muted);
    press(&mut app, KeyCode::Char('u'));
    assert!(!app.tools.audio.source_muted);

    // Reset back for hitbox render check
    app.audio_viz_mode = AudioVizMode::HarmonicSpectrum;
    app.audio_viz_alt = false;
    app.audio_show_sources = false;
    {
        let backend = TestBackend::new(110, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
    }

    let mode_r = app.hitboxes.audio_mode_chip_rect;
    let sub_r = app.hitboxes.audio_sub_chip_rect;
    let prev_r = app.hitboxes.audio_mpris_prev_rect;
    let play_r = app.hitboxes.audio_mpris_play_rect;
    let next_r = app.hitboxes.audio_mpris_next_rect;
    let player_r = app.hitboxes.audio_mpris_player_rect;
    let mpris_bar = app.hitboxes.audio_mpris_bar_rect;
    let sink_mute = app.hitboxes.audio_sink_mute_rect;
    let sink_bar = app.hitboxes.audio_sink_bar_rect;
    let src_mute = app.hitboxes.audio_source_mute_rect;
    let src_bar = app.hitboxes.audio_source_bar_rect;
    let dev_toggle = app.hitboxes.audio_dev_toggle_rect;

    assert!(mode_r.width >= 5 && sub_r.width >= 5);
    assert!(prev_r.width >= 2 && play_r.width >= 2 && next_r.width >= 2 && player_r.width >= 4);
    assert!(mpris_bar.width >= 6 && sink_bar.width >= 10 && src_bar.width >= 10);
    assert!(sink_mute.width >= 2 && src_mute.width >= 2 && dev_toggle.width >= 5);
    assert!(!app.hitboxes.audio_stream_rects.is_empty());
    assert!(!app.hitboxes.audio_device_rects.is_empty());

    // Click mode, sub, dev toggle, and mute hitboxes
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: mode_r.x,
        row: mode_r.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.audio_viz_mode, AudioVizMode::Oscilloscope);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: sub_r.x,
        row: sub_r.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.audio_viz_alt);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: dev_toggle.x,
        row: dev_toggle.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.audio_show_sources);

    // Drag Master Output fader near right endcap -> near 150%
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: sink_bar.x + 2,
        row: sink_bar.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.drag_target, DragTarget::AudioSinkFader);
    let low_vol = app.tools.audio.sink_volume;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: sink_bar.right() - 2,
        row: sink_bar.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.tools.audio.sink_volume > low_vol);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: sink_bar.right() - 2,
        row: sink_bar.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.drag_target, DragTarget::None);

    // Drag Mic fader & MPRIS waveform seek bar
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: src_bar.x + src_bar.width / 2,
        row: src_bar.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.drag_target, DragTarget::AudioSourceFader);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: src_bar.x + 3,
        row: src_bar.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.tools.audio.source_volume < 50);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: mpris_bar.x + mpris_bar.width / 2,
        row: mpris_bar.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.drag_target, DragTarget::MprisSeekBar);
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: mpris_bar.right() - 1,
        row: mpris_bar.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.drag_target, DragTarget::None);
    assert_eq!(app.mpris.position_secs, app.mpris.length_secs);

    // Drag inline app stream micro-fader
    let (_, sbar, sidx) = app.hitboxes.audio_stream_rects[0];
    if sbar.width >= 4 {
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: sbar.x + 1,
            row: sbar.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(
            app.drag_target,
            DragTarget::AudioStreamFader { index: sidx }
        );
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: sbar.right() - 2,
            row: sbar.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.drag_target, DragTarget::None);
        assert!(app.tools.audio.streams[sidx].volume >= 100);
    }

    // Scroll wheel up/down adjusts selected channel in demo mode
    app.audio_idx = 0;
    app.tools.audio.sink_volume = 50;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: sink_bar.x + 4,
        row: sink_bar.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.tools.audio.sink_volume, 55);
}

#[test]
fn test_diskstats_block_dev_and_scheduler_parsers() {
    assert!(is_whole_physical_disk("nvme0n1"));
    assert!(is_whole_physical_disk("nvme1n2"));
    assert!(is_whole_physical_disk("sda"));
    assert!(is_whole_physical_disk("vdb"));
    assert!(is_whole_physical_disk("mmcblk0"));
    assert!(!is_whole_physical_disk("nvme0n1p3"));
    assert!(!is_whole_physical_disk("sda1"));
    assert!(!is_whole_physical_disk("mmcblk0p2"));
    assert!(!is_whole_physical_disk("loop0"));
    assert!(!is_whole_physical_disk("zram0"));
    assert!(!is_whole_physical_disk("dm-0"));

    assert_eq!(
        mount_source_to_block_dev("/dev/nvme0n1p3"),
        Some("nvme0n1".into())
    );
    assert_eq!(mount_source_to_block_dev("/dev/sda2"), Some("sda".into()));
    assert_eq!(
        mount_source_to_block_dev("/dev/mmcblk0p1"),
        Some("mmcblk0".into())
    );
    assert_eq!(
        mount_source_to_block_dev("/dev/nvme1n1"),
        Some("nvme1n1".into())
    );
    assert_eq!(mount_source_to_block_dev("/dev/mapper/vg-root"), None);
    assert_eq!(mount_source_to_block_dev("tmpfs"), None);

    assert_eq!(
        parse_active_scheduler("mq-deadline [kyber] none\n"),
        "kyber"
    );
    assert_eq!(parse_active_scheduler("[none]\n"), "none");

    let diskstats_sample = "\
 259       0 nvme0n1 12400 180 842000 3200 9800 410 410000 1900 2 2450 5100 0 0 0 0
 259       1 nvme0n1p3 12000 180 800000 3000 9600 400 400000 1850 2 2300 4900
 253       0 zram0 500000 0 4000000 100 500000 0 4000000 100 0 200 200
   8       0 sda 400 10 12000 150 120 5 4000 80 0 120 230 0 0 0 0
";
    let counters = parse_proc_diskstats(diskstats_sample);
    assert_eq!(counters.len(), 2);
    assert_eq!(counters[0].dev, "nvme0n1");
    assert_eq!(counters[0].sectors_read, 842000);
    assert_eq!(counters[0].sectors_written, 410000);
    assert_eq!(counters[0].io_in_progress, 2);
    assert_eq!(counters[1].dev, "sda");

    let mut hist = TelemetryHistory::new();
    let snap = TelemetrySnapshot {
        cpu_usage_pct: 25.0,
        disk_io: DiskIoTelemetry {
            device: "nvme0n1".into(),
            read_kbs: 51_200.0,
            write_kbs: 12_800.0,
            read_iops: 1100.0,
            write_iops: 400.0,
            busy_pct: 22.5,
            ..Default::default()
        },
        ..Default::default()
    };
    hist.push_snapshot(&snap);
    assert_eq!(hist.disk_read.len(), 1);
    let hf = hist.sample_from_end(0).unwrap();
    assert_eq!(hf.disk_read, 51_200.0);
    assert_eq!(hf.disk_write, 12_800.0);
    assert_eq!(hf.disk_busy, 22.5);
    assert_eq!(hf.disk_iops, 1500.0);

    hist.clear_disk();
    assert!(hist.disk_read.is_empty());
    assert!(hist.disk_write.is_empty());
}

#[test]
fn test_storage_graph_math_and_sorting() {
    assert_eq!(nice_disk_rate_ceiling(0.0), 16.0);
    assert_eq!(nice_disk_rate_ceiling(500_000.0), 1048576.0);
    assert_eq!(nice_disk_rate_ceiling(3_500_000.0), 4194304.0);

    assert_eq!(nice_iops_ceiling(0.0), 100.0);
    assert_eq!(nice_iops_ceiling(900.0), 2_500.0);
    assert_eq!(nice_iops_ceiling(40_000.0), 50_000.0);

    assert_eq!(format_iops_compact(0.0), "0");
    assert_eq!(format_iops_compact(420.0), "420");
    assert_eq!(format_iops_compact(2450.0), "2.5k");
    assert_eq!(format_iops_compact(142_000.0), "142k");

    let disks = vec![
        DiskUsage {
            source: "/dev/nvme0n1p2".into(),
            fstype: "ext4".into(),
            size: 2_000,
            used: 1_800,
            avail: 200,
            pct: 90,
            targets: vec!["/boot".into()],
        },
        DiskUsage {
            source: "/dev/nvme0n1p3".into(),
            fstype: "btrfs".into(),
            size: 1_000_000,
            used: 450_000,
            avail: 550_000,
            pct: 45,
            targets: vec!["/".into(), "/home".into()],
        },
        DiskUsage {
            source: "/dev/nvme0n1p1".into(),
            fstype: "vfat".into(),
            size: 600,
            used: 60,
            avail: 540,
            pct: 10,
            targets: vec!["/boot/efi".into()],
        },
    ];

    assert_eq!(
        sorted_disk_indices(&disks, StorageSortMode::MountAsc),
        vec![1, 0, 2]
    );
    assert_eq!(
        sorted_disk_indices(&disks, StorageSortMode::UsedPctDesc),
        vec![0, 1, 2]
    );
    assert_eq!(
        sorted_disk_indices(&disks, StorageSortMode::SizeDesc),
        vec![1, 0, 2]
    );
    assert_eq!(
        sorted_disk_indices(&disks, StorageSortMode::FreeDesc),
        vec![1, 2, 0]
    );
}

#[test]
fn test_storage_panel_render_matrix_and_animations() {
    let mut app = App::new_demo(HachiConfig::default(), LaunchOverrides::default());
    app.active_tab = ActiveTab::Toolbox;
    app.panel_focus[ActiveTab::Toolbox.index()] = 1;

    {
        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        app.effects.clear();
    }

    for &mode in &[
        StorageScopeMode::IoMirror,
        StorageScopeMode::IopsLatency,
        StorageScopeMode::CapacityMap,
    ] {
        for &log_scale in &[true, false] {
            for &zoom in &[None, Some(1)] {
                app.storage_mode = mode;
                app.storage_log_scale = log_scale;
                app.zoomed_panel = zoom;
                app.phase_secs = if log_scale { 1.4 } else { 2.8 };

                let backend = TestBackend::new(120, 36);
                let mut terminal = Terminal::new(backend).unwrap();
                terminal
                    .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
                    .unwrap();
                let rendered: String = terminal
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .map(|c| c.symbol())
                    .collect();
                assert!(rendered.contains("Storage"));
                assert!(rendered.contains(mode.short_label()));
            }
        }
    }

    // Time-Machine scrub + empty disks fallback + NativeAnsi + no_color + ASCII + tiny 40x12
    app.zoomed_panel = None;
    app.storage_mode = StorageScopeMode::IoMirror;
    app.scrub_offset = Some(4);
    {
        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        let rendered: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(rendered.contains("SCRUB"));
    }
    app.scrub_offset = None;

    let saved_disks = app.toolbox.disks.clone();
    app.toolbox.disks.clear();
    for &(no_color, transparent, glyph_mode, w, h) in &[
        (false, false, GlyphMode::Ascii, 120u16, 36u16),
        (true, true, GlyphMode::Unicode, 100, 30),
        (false, false, GlyphMode::Nerd, 40, 12),
    ] {
        app.no_color = no_color;
        app.transparent = transparent;
        app.glyph_mode = glyph_mode;
        let base = ThemePalette::from_preset(ThemePreset::NativeAnsi).with_transparent(transparent);
        app.theme = if no_color {
            base.into_monochrome()
        } else {
            base
        };
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
    }

    // Animation advancement vs reduced_motion determinism
    app.toolbox.disks = saved_disks;
    app.no_color = false;
    app.transparent = false;
    app.glyph_mode = GlyphMode::Nerd;
    app.theme = ThemePalette::from_preset(ThemePreset::Ronin);
    app.reduced_motion = false;
    app.effects.clear();

    let draw_panel_text = |app_ref: &mut App| -> String {
        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app_ref.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    };

    app.phase_secs = 0.2;
    let f0 = draw_panel_text(&mut app);
    app.phase_secs = 2.1;
    let f1 = draw_panel_text(&mut app);
    assert_ne!(f0, f1);

    app.reduced_motion = true;
    app.effects.clear();
    let r0 = draw_panel_text(&mut app);
    let r1 = draw_panel_text(&mut app);
    assert_eq!(r0, r1);
}

#[test]
fn test_storage_panel_keys_scrub_and_mouse_hitboxes() {
    let mut app = App::new_demo(HachiConfig::default(), LaunchOverrides::default());
    app.active_tab = ActiveTab::Toolbox;
    app.panel_focus[ActiveTab::Toolbox.index()] = 1;

    let press = |app_ref: &mut App, code: KeyCode| {
        app_ref.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    };

    assert_eq!(app.storage_mode, StorageScopeMode::IoMirror);
    press(&mut app, KeyCode::Char('v'));
    assert_eq!(app.storage_mode, StorageScopeMode::IopsLatency);
    press(&mut app, KeyCode::Char('b'));
    assert!(!app.storage_log_scale);

    // Time-Machine history scrub across seeded disk I/O history
    assert_eq!(app.scrub_offset, None);
    press(&mut app, KeyCode::Left);
    assert!(app.scrub_offset.is_some());
    press(&mut app, KeyCode::Char('0'));
    assert_eq!(app.scrub_offset, None);

    press(&mut app, KeyCode::Char('i'));
    assert_eq!(app.telemetry.disk_io.device, "nvme0n1");
    press(&mut app, KeyCode::Char('o'));
    assert_eq!(app.storage_sort, StorageSortMode::UsedPctDesc);

    app.storage_session_read_bytes = 99_999;
    press(&mut app, KeyCode::Char('c'));
    assert_eq!(app.storage_session_read_bytes, 0);

    // Mount selection & OSC 52 copy
    press(&mut app, KeyCode::Char('j'));
    assert_eq!(app.tb_scroll[1], 1);
    press(&mut app, KeyCode::Char('y'));
    assert!(app
        .take_pending_osc()
        .iter()
        .any(|s| s.starts_with("\x1b]52;c;")));

    // Reset mode & render at 120x36 to verify all 5 chips + mount row hitboxes
    app.storage_mode = StorageScopeMode::IoMirror;
    app.storage_log_scale = true;
    app.selected_disk_dev = None;
    app.telemetry.disk_io.device = "ALL".into();
    app.tb_scroll[1] = 0;
    {
        let backend = TestBackend::new(120, 36);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| app.render_with_delta(f, Duration::from_millis(16)))
            .unwrap();
    }

    let mode_r = app.hitboxes.storage_mode_chip_rect;
    let sub_r = app.hitboxes.storage_sub_chip_rect;
    let dev_r = app.hitboxes.storage_dev_chip_rect;
    let sort_r = app.hitboxes.storage_sort_chip_rect;
    let ref_r = app.hitboxes.storage_refresh_chip_rect;

    assert!(mode_r.width >= 4 && sub_r.width >= 4 && dev_r.width >= 4);
    assert!(sort_r.width >= 4 && ref_r.width >= 4);
    assert!(!app.hitboxes.storage_row_rects.is_empty());

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: mode_r.x,
        row: mode_r.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.storage_mode, StorageScopeMode::IopsLatency);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: sub_r.x,
        row: sub_r.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(!app.storage_log_scale);

    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: dev_r.x,
        row: dev_r.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.telemetry.disk_io.device, "nvme0n1");

    let prev_sort = app.storage_sort;
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: sort_r.x,
        row: sort_r.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.storage_sort, prev_sort.next());

    let (row_r, target_vis) = *app.hitboxes.storage_row_rects.last().unwrap();
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: row_r.x,
        row: row_r.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.tb_scroll[1], target_vis);
}
