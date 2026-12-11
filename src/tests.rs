use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, Terminal};

use crate::app::{App, EditMode};
use crate::cli_tools::{
    parse_bluetoothctl_devices, parse_bluetoothctl_show, parse_nmcli_active, parse_nmcli_wifi_list,
    parse_rfkill_list, parse_supergfx_modes, parse_tuned_list, parse_upower_info,
    parse_wpctl_sinks, parse_wpctl_volume, AudioSink, ToolAvailability,
};
use crate::config::{parse_config, serialize_config, HachiConfig};
use crate::daemon::{
    format_fan_curve_data, parse_asusctl_fan_curve, FanCurve, FanPoint, PowerProfile,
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
    parse_proc_meminfo, parse_proc_net_dev, parse_proc_stat, TelemetryHistory, TelemetrySnapshot,
};
use crate::toolbox::{
    fetch_disks, fetch_health, fetch_net, fetch_sysinfo, parse_apt_upgradable, parse_checkupdates,
    parse_df, parse_dnf_check_update, parse_failed_units, parse_fastfetch_logo,
    parse_fastfetch_pipe, parse_flatpak_updates, parse_ip_br_addr, parse_ip_route_default,
    parse_journal, parse_ping, parse_ss_listen,
};
use crate::ui::animation::{
    format_rate_kbs, format_uptime, lerp_rgb, rotor_glyph, truncate_chars, SpringValue,
};
use crate::ui::font_modal::{filter_font_entries, FontFilterTab};
use crate::ui::theme::{ThemePalette, ThemePreset};
use crate::ui::views_processes::ProcessModal;
use crate::ui::widgets::{filter_commands, ActiveTab};
use crate::ui::{AmbientMode, GlyphMode, HeaderLogoStyle, UiDensity};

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

    // Invalid keys and malformed lines fall back safely to defaults
    let messy = "# comment\nunknown_key = foo\ntheme = nonexistent\nreduced_motion = not_a_bool\ndensity = compact\n";
    let parsed_messy = parse_config(messy);
    assert_eq!(parsed_messy.theme, ThemePreset::Ronin);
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
