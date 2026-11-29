use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, Terminal};

use crate::app::{App, EditMode};
use crate::cli_tools::{
    parse_bluetoothctl_devices, parse_bluetoothctl_show, parse_nmcli_active, parse_nmcli_wifi_list,
    parse_rfkill_list, parse_supergfx_modes, parse_tuned_list, parse_upower_info,
    parse_wpctl_sinks, parse_wpctl_volume, AudioSink,
};
use crate::daemon::{
    format_fan_curve_data, parse_asusctl_fan_curve, FanCurve, FanPoint, PowerProfile,
};
use crate::telemetry::{
    parse_proc_meminfo, parse_proc_net_dev, parse_proc_stat, TelemetryHistory, TelemetrySnapshot,
};
use crate::ui::animation::{
    format_rate_kbs, format_uptime, lerp_rgb, rotor_glyph, truncate_chars, SpringValue,
};
use crate::ui::theme::{ThemePalette, ThemePreset};
use crate::ui::widgets::{filter_commands, ActiveTab};
use crate::ui::AmbientMode;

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
