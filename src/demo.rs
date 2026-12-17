use std::collections::VecDeque;

use crate::audio_fft::MprisState;
use crate::cli_tools::{
    AudioSink, AudioSource, AudioState, AudioStream, BluetoothState, BtDevice, DgpuProcess,
    DgpuTelemetry, GpuState, RfkillDevice, ServiceStatus, ToolAvailability, ToolsState, TunedState,
    UpowerBatteryInfo, WifiApSample, WifiNetwork, WifiState,
};
use crate::daemon::{
    ArmouryState, AuraLinkMode, AuraMode, AuraSpeed, AuraState, FanCurve, FanPoint,
    HardwareBackend, HardwareState, PowerProfile,
};
use crate::processes::{ProcessDetail, ProcessInfo, ProcessSnapshot, ProcessSummary};
use crate::telemetry::{
    BatteryTelemetry, DiskIoTelemetry, FanSensor, MemoryDetail, PowerSource, TelemetryHistory,
    TelemetrySnapshot, TempSensor,
};
use crate::toolbox::{
    DiskUsage, FailedUnit, HealthState, JournalEntry, ListenSocket, NetDiagState, NetIface,
    PingResult, SysInfo, ToolboxState, UpdateSource, UpdatesState,
};

/// Live interactive hardware simulation engine for `--demo` mode.
#[derive(Debug, Clone)]
pub struct DemoSim {
    pub elapsed_secs: f32,
    pub stress_remaining_secs: f32,
    accum_sample_secs: f32,
    accum_history_secs: f32,
    current_cpu: f32,
    current_temp: f32,
    current_rpm: f32,
}

impl Default for DemoSim {
    fn default() -> Self {
        Self::new()
    }
}

impl DemoSim {
    pub fn new() -> Self {
        Self {
            elapsed_secs: 0.0,
            stress_remaining_secs: 0.0,
            accum_sample_secs: 0.0,
            accum_history_secs: 0.0,
            current_cpu: 28.0,
            current_temp: 54.0,
            current_rpm: 2200.0,
        }
    }

    pub fn trigger_stress(&mut self) {
        self.stress_remaining_secs = 12.0;
    }

    pub fn seed_mpris() -> MprisState {
        MprisState {
            player_name: "spotify".into(),
            bus_name: "org.mpris.MediaPlayer2.spotify".into(),
            title: "Nightcall".into(),
            artist: "Kavinsky · Ronin FM".into(),
            album: "OutRun".into(),
            status: "Playing".into(),
            position_secs: 74,
            length_secs: 258,
            player_count: 2,
            active: true,
        }
    }

    pub fn demo_players() -> [&'static str; 2] {
        ["spotify", "chromium"]
    }

    pub fn demo_tracks() -> [(&'static str, &'static str, u64); 3] {
        [
            ("Nightcall", "Kavinsky · Ronin FM", 258),
            ("Resonance", "HOME · Odyssey", 212),
            ("Cyberpunk 2099", "Synthwave Lab", 244),
        ]
    }

    pub fn snapshot_once() -> (HardwareState, TelemetrySnapshot) {
        let (hw, snap, _, _) = Self::snapshot_full_demo();
        (hw, snap)
    }

    pub fn snapshot_full_demo() -> (HardwareState, TelemetrySnapshot, ToolsState, ToolboxState) {
        let mut hw = HardwareState::default();
        let mut snap = TelemetrySnapshot::default();
        let mut history = TelemetryHistory::new();
        let mut tools = ToolsState::default();
        let mut procs = ProcessSnapshot::default();
        let mut toolbox = ToolboxState::default();
        Self::seed_app(
            &mut hw,
            &mut snap,
            &mut history,
            &mut tools,
            &mut procs,
            &mut toolbox,
        );
        (hw, snap, tools, toolbox)
    }

    pub fn seed_app(
        state: &mut HardwareState,
        telemetry: &mut TelemetrySnapshot,
        history: &mut TelemetryHistory,
        tools: &mut ToolsState,
        proc_snap: &mut ProcessSnapshot,
        toolbox: &mut ToolboxState,
    ) {
        *state = HardwareState {
            power_profile: PowerProfile::Balanced,
            ac_profile: PowerProfile::Performance,
            battery_profile: PowerProfile::Quiet,
            change_profile_on_ac: true,
            change_profile_on_battery: true,
            linked_epp: true,
            charge_limit: 80,
            fan_curve: FanCurve::default_curve(),
            fan_curves_supported: true,
            asusd_version: "6.1.0-demo".into(),
            supported_properties: vec![
                "ChargeControlEndThreshold".into(),
                "PlatformProfile".into(),
                "FanCurves".into(),
            ],
            profile_choices: vec![0, 1, 2],
            display_brightness: Some(78),
            kbd_brightness: 2,
            kbd_max_brightness: 3,
            aura: AuraState {
                mode: AuraMode::Static,
                color1: (212, 168, 83),
                color2: (196, 85, 85),
                speed: AuraSpeed::Med,
                link_mode: AuraLinkMode::Manual,
                supported: true,
            },
            armoury: ArmouryState {
                supported: true,
                ppt_pl1_spl: Some(45),
                ppt_pl1_range: (15, 80),
                ppt_pl2_sppt: Some(65),
                ppt_pl2_range: (25, 115),
                panel_overdrive: Some(true),
                mini_led_mode: Some(false),
                slash_supported: true,
                slash_enabled: true,
                slash_mode: "Flux".into(),
                slash_brightness: 180,
            },
            connected: true,
            backend: HardwareBackend::Demo,
        };

        let per_core = (0..16)
            .map(|i| 14.0 + ((i as f32 * 0.85).sin() * 0.5 + 0.5) * 32.0)
            .collect();

        let mem_detail = MemoryDetail {
            used_mb: 11_264,
            total_mb: 32_768,
            available_mb: 21_504,
            free_mb: 4_096,
            buffers_mb: 256,
            cached_mb: 15_800,
            sreclaimable_mb: 1_352,
            shmem_mb: 640,
            dirty_mb: 24,
            active_mb: 9_840,
            swap_used_mb: 256,
            swap_total_mb: 8_192,
            swap_cached_mb: 18,
            psi_some_avg10: Some(0.08),
            psi_full_avg10: Some(0.02),
        };

        *telemetry = TelemetrySnapshot {
            cpu_usage_pct: 28.4,
            per_core_pct: per_core,
            cpu_freq_mhz: 3650,
            cpu_max_freq_mhz: 5100,
            cpu_governor: "powersave".into(),
            cpu_epp: "balance_performance".into(),
            available_governors: vec!["powersave".into(), "performance".into()],
            mem_used_mb: 11_264,
            mem_total_mb: 32_768,
            mem_pct: 34.4,
            mem_detail,
            swap_used_mb: 256,
            swap_total_mb: 8_192,
            swap_pct: 3.125,
            temps: vec![
                TempSensor {
                    label: "Package id 0".into(),
                    source: "coretemp".into(),
                    celsius: 54.0,
                },
                TempSensor {
                    label: "Core 0".into(),
                    source: "coretemp".into(),
                    celsius: 52.0,
                },
                TempSensor {
                    label: "Core 1".into(),
                    source: "coretemp".into(),
                    celsius: 53.0,
                },
                TempSensor {
                    label: "dGPU Edge".into(),
                    source: "nvidia".into(),
                    celsius: 46.0,
                },
                TempSensor {
                    label: "Composite".into(),
                    source: "nvme".into(),
                    celsius: 41.0,
                },
                TempSensor {
                    label: "iwlwifi_1".into(),
                    source: "iwlwifi".into(),
                    celsius: 38.0,
                },
            ],
            cpu_temp_c: Some(54.0),
            nvme_temp_c: Some(41.0),
            wifi_temp_c: Some(38.0),
            fans: vec![
                FanSensor {
                    label: "cpu_fan".into(),
                    rpm: 2200,
                },
                FanSensor {
                    label: "gpu_fan".into(),
                    rpm: 2050,
                },
            ],
            primary_fan_rpm: 2200,
            battery: BatteryTelemetry {
                present: true,
                capacity_pct: 79,
                status: "Charging".into(),
                ac_online: true,
                power_watts: 18.4,
                voltage_v: 15.84,
                energy_wh: 71.1,
                energy_full_wh: 85.4,
                energy_design_wh: 90.0,
                health_pct: 94.9,
                cycle_count: Some(42),
                charge_limit_sysfs: Some(80),
            },
            cpu_pkg_power_watts: Some(18.4),
            power_source: PowerSource::BatteryCharge,
            backlight_pct: Some(78),
            kbd_backlight_level: Some(2),
            kbd_backlight_max: 3,
            net_iface: "wlo1".into(),
            net_ifaces: vec!["wlo1".into(), "enp3s0".into()],
            net_rx_kbs: 1840.0,
            net_tx_kbs: 245.0,
            net_rx_bytes_total: 1_480_000_000,
            net_tx_bytes_total: 218_000_000,
            net_rx_pps: 1420.0,
            net_tx_pps: 310.0,
            net_rx_errors: 4,
            net_tx_errors: 0,
            net_link_speed_mbps: Some(1200),
            disk_io: DiskIoTelemetry {
                device: "ALL".into(),
                devices: vec!["nvme0n1".into(), "nvme1n1".into()],
                model: "Samsung SSD 990 PRO 1TB".into(),
                media_type: "NVMe".into(),
                scheduler: "none".into(),
                read_kbs: 48_200.0,
                write_kbs: 14_600.0,
                read_iops: 1420.0,
                write_iops: 460.0,
                busy_pct: 18.4,
                queue_depth: 3,
                avg_await_ms: 0.42,
                read_bytes_total: 18_420_000_000,
                write_bytes_total: 6_150_000_000,
                psi_some_avg10: Some(0.14),
                psi_full_avg10: Some(0.02),
            },
            load_avg: (1.42, 1.18, 0.94),
            uptime_secs: 14_820,
            kernel: "6.14.0-zen-demo".into(),
            hostname: "ronin-demo".into(),
            product_name: "ROG Zephyrus G16 GU605MY (Demo)".into(),
            board_name: "GU605MY".into(),
            gpu_name: "NVIDIA GeForce RTX 4080 Laptop GPU".into(),
        };

        *history = TelemetryHistory::new();
        for i in 0..60 {
            let t = i as f32 * 0.25;
            let cpu = (26.0 + (t * 0.7).sin() * 9.0 + (t * 1.9).cos() * 4.0).clamp(6.0, 95.0);
            let temp = (51.0 + (t * 0.45).sin() * 5.0 + cpu * 0.12).clamp(36.0, 92.0);
            let mem = (37.0 + (t * 0.35).sin() * 3.8 + (t * 0.9).cos() * 1.2).clamp(32.0, 42.0);
            let swap = (3.5 + (t * 0.3).cos() * 0.9).clamp(2.5, 4.5);
            let rx = (1200.0 + (t * 0.9).sin() * 900.0 + (t * 2.1).cos() * 400.0).max(40.0);
            let tx = (180.0 + (t * 1.1).cos() * 110.0).max(12.0);
            let mut h_snap = telemetry.clone();
            h_snap.cpu_usage_pct = cpu;
            h_snap.mem_pct = mem;
            h_snap.swap_pct = swap;
            h_snap.cpu_temp_c = Some(temp);
            h_snap.primary_fan_rpm = (1800.0 + (temp - 45.0) * 65.0) as u32;
            h_snap.net_rx_kbs = rx;
            h_snap.net_tx_kbs = tx;
            h_snap.battery.power_watts =
                (14.8 + (t * 0.6).sin() * 4.2 + cpu * 0.08).clamp(8.0, 42.0);
            h_snap.cpu_pkg_power_watts = Some(h_snap.battery.power_watts);
            let dr =
                (32_000.0 + (t * 0.85).sin() * 24_000.0 + (t * 2.2).cos() * 14_000.0).max(400.0);
            let dw = (9_500.0 + (t * 1.15).cos() * 7_500.0 + (t * 2.7).sin() * 4_000.0).max(180.0);
            h_snap.disk_io.read_kbs = dr;
            h_snap.disk_io.write_kbs = dw;
            h_snap.disk_io.read_iops = (dr / 32.0).max(12.0);
            h_snap.disk_io.write_iops = (dw / 28.0).max(8.0);
            h_snap.disk_io.busy_pct = ((dr + dw) / 2800.0).clamp(2.0, 92.0);
            history.push_snapshot(&h_snap);
        }

        *tools = ToolsState {
            available: ToolAvailability {
                asusctl: true,
                supergfxctl: true,
                wpctl: true,
                pactl: true,
                nmcli: true,
                bluetoothctl: true,
                tuned_adm: true,
                rfkill: true,
                upower: true,
                systemctl: true,
                brightnessctl: true,
                fastfetch: true,
                journalctl: true,
                ss: true,
                df: true,
                ip: true,
                ping: true,
                dnf: true,
                checkupdates: false,
                apt: false,
                flatpak: true,
                nvidia_smi: true,
                lsof: true,
            },
            gpu: GpuState {
                current_mode: "Hybrid".into(),
                supported_modes: vec!["Integrated".into(), "Hybrid".into(), "AsusMuxDgpu".into()],
                vendor: "NVIDIA".into(),
                power_status: "active (render offload)".into(),
                pending_action: String::new(),
                pending_mode: String::new(),
                has_dgpu: true,
                dgpu: DgpuTelemetry {
                    present: true,
                    name: "NVIDIA RTX 4070 Laptop".into(),
                    temp_c: Some(52.0),
                    util_pct: Some(18),
                    power_w: Some(22.4),
                    vram_used_mb: 1480,
                    vram_total_mb: 8192,
                    wake_culprits: vec![
                        DgpuProcess {
                            pid: 1842,
                            name: "firefox".into(),
                            vram_mb: 420,
                            reason: "Vulkan /dmabuf".into(),
                        },
                        DgpuProcess {
                            pid: 2210,
                            name: "Discord".into(),
                            vram_mb: 185,
                            reason: "OpenGL compositing".into(),
                        },
                    ],
                },
            },
            audio: AudioState {
                sink_volume: 64,
                sink_muted: false,
                sink_name: "ROG Zephyrus Analog Stereo".into(),
                source_volume: 75,
                source_muted: false,
                source_name: "Built-in Dual-Array Mic".into(),
                sinks: vec![
                    AudioSink {
                        id: 54,
                        name: "ROG Zephyrus Analog Stereo".into(),
                        is_default: true,
                    },
                    AudioSink {
                        id: 62,
                        name: "Sony WH-1000XM5 (LDAC)".into(),
                        is_default: false,
                    },
                    AudioSink {
                        id: 68,
                        name: "HDMI / DisplayPort 2 Audio".into(),
                        is_default: false,
                    },
                ],
                sources: vec![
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
                ],
                streams: vec![
                    AudioStream {
                        id: 101,
                        app_name: "Spotify".into(),
                        volume: 85,
                        muted: false,
                    },
                    AudioStream {
                        id: 102,
                        app_name: "Firefox".into(),
                        volume: 70,
                        muted: false,
                    },
                    AudioStream {
                        id: 103,
                        app_name: "Discord".into(),
                        volume: 95,
                        muted: true,
                    },
                ],
            },
            wifi: WifiState {
                radio_enabled: true,
                active_ssid: Some("CyberCafe_5G".into()),
                active_device: Some("wlo1".into()),
                ip4_address: Some("192.168.1.42/24".into()),
                gateway: Some("192.168.1.1".into()),
                saved_profiles: vec![
                    "CyberCafe_5G".into(),
                    "RoninMesh_6E".into(),
                    "Studio_2G".into(),
                ],
                networks: vec![
                    WifiNetwork {
                        in_use: true,
                        ssid: "CyberCafe_5G".into(),
                        signal: 88,
                        security: "WPA2".into(),
                        channel: Some(149),
                        freq_mhz: Some(5745),
                        rate_mbps: Some(1200),
                        bssid: "6C:5A:B0:46:28:72".into(),
                        saved: true,
                        ap_count: 2,
                    },
                    WifiNetwork {
                        in_use: false,
                        ssid: "RoninMesh_6E".into(),
                        signal: 78,
                        security: "WPA3".into(),
                        channel: Some(37),
                        freq_mhz: Some(6135),
                        rate_mbps: Some(2400),
                        bssid: "7A:12:4C:91:08:B4".into(),
                        saved: true,
                        ap_count: 1,
                    },
                    WifiNetwork {
                        in_use: false,
                        ssid: "Studio_2G".into(),
                        signal: 72,
                        security: "WPA1 WPA2".into(),
                        channel: Some(6),
                        freq_mhz: Some(2437),
                        rate_mbps: Some(270),
                        bssid: "6C:5A:B0:46:28:70".into(),
                        saved: true,
                        ap_count: 1,
                    },
                    WifiNetwork {
                        in_use: false,
                        ssid: "NeonLab_5G".into(),
                        signal: 58,
                        security: "WPA2".into(),
                        channel: Some(44),
                        freq_mhz: Some(5220),
                        rate_mbps: Some(866),
                        bssid: "3C:64:CF:21:A1:EB".into(),
                        saved: false,
                        ap_count: 1,
                    },
                    WifiNetwork {
                        in_use: false,
                        ssid: "Sumon_2.4G".into(),
                        signal: 46,
                        security: "WPA2".into(),
                        channel: Some(1),
                        freq_mhz: Some(2412),
                        rate_mbps: Some(144),
                        bssid: "AC:15:A2:BA:2F:8A".into(),
                        saved: false,
                        ap_count: 1,
                    },
                    WifiNetwork {
                        in_use: false,
                        ssid: "CoffeeSpot".into(),
                        signal: 36,
                        security: "--".into(),
                        channel: Some(11),
                        freq_mhz: Some(2462),
                        rate_mbps: Some(130),
                        bssid: "40:AE:30:F3:AA:C6".into(),
                        saved: false,
                        ap_count: 1,
                    },
                    WifiNetwork {
                        in_use: false,
                        ssid: "ZTE_5G_Mesh".into(),
                        signal: 28,
                        security: "WPA2".into(),
                        channel: Some(64),
                        freq_mhz: Some(5320),
                        rate_mbps: Some(540),
                        bssid: "F4:F6:47:DC:19:FC".into(),
                        saved: false,
                        ap_count: 1,
                    },
                ],
                aps: vec![
                    WifiApSample {
                        ssid: "CyberCafe_5G".into(),
                        in_use: true,
                        signal: 88,
                        channel: 149,
                        freq_mhz: 5745,
                        rate_mbps: 1200,
                        bssid: "6C:5A:B0:46:28:72".into(),
                    },
                    WifiApSample {
                        ssid: "CyberCafe_5G".into(),
                        in_use: false,
                        signal: 52,
                        channel: 153,
                        freq_mhz: 5765,
                        rate_mbps: 866,
                        bssid: "6C:5A:B0:46:28:74".into(),
                    },
                    WifiApSample {
                        ssid: "RoninMesh_6E".into(),
                        in_use: false,
                        signal: 78,
                        channel: 37,
                        freq_mhz: 6135,
                        rate_mbps: 2400,
                        bssid: "7A:12:4C:91:08:B4".into(),
                    },
                    WifiApSample {
                        ssid: "Studio_2G".into(),
                        in_use: false,
                        signal: 72,
                        channel: 6,
                        freq_mhz: 2437,
                        rate_mbps: 270,
                        bssid: "6C:5A:B0:46:28:70".into(),
                    },
                    WifiApSample {
                        ssid: "NeonLab_5G".into(),
                        in_use: false,
                        signal: 58,
                        channel: 44,
                        freq_mhz: 5220,
                        rate_mbps: 866,
                        bssid: "3C:64:CF:21:A1:EB".into(),
                    },
                    WifiApSample {
                        ssid: "Sumon_2.4G".into(),
                        in_use: false,
                        signal: 46,
                        channel: 1,
                        freq_mhz: 2412,
                        rate_mbps: 144,
                        bssid: "AC:15:A2:BA:2F:8A".into(),
                    },
                    WifiApSample {
                        ssid: "CoffeeSpot".into(),
                        in_use: false,
                        signal: 36,
                        channel: 11,
                        freq_mhz: 2462,
                        rate_mbps: 130,
                        bssid: "40:AE:30:F3:AA:C6".into(),
                    },
                    WifiApSample {
                        ssid: "ZTE_5G_Mesh".into(),
                        in_use: false,
                        signal: 28,
                        channel: 64,
                        freq_mhz: 5320,
                        rate_mbps: 540,
                        bssid: "F4:F6:47:DC:19:FC".into(),
                    },
                    WifiApSample {
                        ssid: "<hidden>".into(),
                        in_use: false,
                        signal: 40,
                        channel: 149,
                        freq_mhz: 5745,
                        rate_mbps: 1170,
                        bssid: "3E:64:CF:71:A1:EB".into(),
                    },
                ],
            },
            bluetooth: BluetoothState {
                controller_name: "hci0".into(),
                powered: true,
                devices: vec![
                    BtDevice {
                        mac: "F8:4E:17:9C:21:0A".into(),
                        name: "WH-1000XM5".into(),
                        connected: true,
                    },
                    BtDevice {
                        mac: "DC:2C:26:41:88:1F".into(),
                        name: "Keychron K3 Pro".into(),
                        connected: true,
                    },
                    BtDevice {
                        mac: "A0:AB:51:12:90:4E".into(),
                        name: "DualSense Wireless".into(),
                        connected: false,
                    },
                ],
            },
            rfkill: vec![
                RfkillDevice {
                    name: "phy0".into(),
                    kind: "wlan".into(),
                    soft_blocked: false,
                    hard_blocked: false,
                },
                RfkillDevice {
                    name: "hci0".into(),
                    kind: "bluetooth".into(),
                    soft_blocked: false,
                    hard_blocked: false,
                },
            ],
            tuned: TunedState {
                active_profile: "latency-performance".into(),
                available_profiles: vec![
                    "balanced".into(),
                    "powersave".into(),
                    "latency-performance".into(),
                    "throughput-performance".into(),
                ],
            },
            services: vec![
                ServiceStatus {
                    name: "asusd.service".into(),
                    active: true,
                    state_text: "active".into(),
                    user_unit: false,
                },
                ServiceStatus {
                    name: "supergfxd.service".into(),
                    active: true,
                    state_text: "active".into(),
                    user_unit: false,
                },
                ServiceStatus {
                    name: "NetworkManager.service".into(),
                    active: true,
                    state_text: "active".into(),
                    user_unit: false,
                },
                ServiceStatus {
                    name: "bluetooth.service".into(),
                    active: true,
                    state_text: "active".into(),
                    user_unit: false,
                },
                ServiceStatus {
                    name: "pipewire.service".into(),
                    active: true,
                    state_text: "active".into(),
                    user_unit: true,
                },
                ServiceStatus {
                    name: "tuned.service".into(),
                    active: true,
                    state_text: "active".into(),
                    user_unit: false,
                },
            ],
            upower_extra: Some(UpowerBatteryInfo {
                model: "ASUS C41N2302".into(),
                technology: "lithium-ion".into(),
                state: "charging".into(),
                time_to_empty: None,
                time_to_full: Some("28m".into()),
            }),
        };

        *proc_snap = demo_processes();
        *toolbox = demo_toolbox();
    }

    pub fn step(
        &mut self,
        dt: f32,
        state: &HardwareState,
        telemetry: &mut TelemetrySnapshot,
        history: &mut TelemetryHistory,
        proc_snap: &mut ProcessSnapshot,
    ) -> bool {
        let clamped_dt = dt.clamp(0.0, 0.1);
        self.elapsed_secs += clamped_dt;
        if self.stress_remaining_secs > 0.0 {
            self.stress_remaining_secs = (self.stress_remaining_secs - clamped_dt).max(0.0);
        }
        self.accum_sample_secs += clamped_dt;
        self.accum_history_secs += clamped_dt;

        if self.accum_sample_secs < 0.20 {
            return false;
        }
        let step_dt = self.accum_sample_secs;
        self.accum_sample_secs = 0.0;

        let t = self.elapsed_secs;
        let stress_factor = if self.stress_remaining_secs > 0.0 {
            (self.stress_remaining_secs / 2.0).min(1.0)
        } else {
            0.0
        };

        let (base_cpu, base_temp) = match state.power_profile {
            PowerProfile::Quiet => (14.0, 44.0),
            PowerProfile::Balanced => (28.0, 53.0),
            PowerProfile::Performance => (44.0, 62.0),
        };

        let target_cpu =
            (base_cpu + (t * 1.1).sin() * 8.0 + (t * 2.7).cos() * 4.5 + stress_factor * 58.0)
                .clamp(4.0, 99.0);
        self.current_cpu += (target_cpu - self.current_cpu) * (step_dt * 4.5).clamp(0.0, 1.0);

        let target_temp =
            (base_temp + self.current_cpu * 0.24 + stress_factor * 18.0).clamp(35.0, 95.0);
        self.current_temp += (target_temp - self.current_temp) * (step_dt * 1.8).clamp(0.0, 1.0);

        let curve_pts = &state.fan_curve.cpu_curve;
        let curve_pct = interpolate_points(curve_pts, self.current_temp);
        let target_rpm = if state.fan_curve.enabled {
            58.0 * curve_pct
        } else {
            ((self.current_temp - 36.0).max(0.0) * 85.0 + 1100.0).min(5800.0)
        };
        self.current_rpm += (target_rpm - self.current_rpm) * (step_dt * 2.5).clamp(0.0, 1.0);

        telemetry.cpu_usage_pct = self.current_cpu;
        telemetry.cpu_temp_c = Some(self.current_temp);
        telemetry.nvme_temp_c =
            Some((39.0 + stress_factor * 9.0 + (t * 0.25).sin() * 1.2).clamp(32.0, 68.0));
        telemetry.wifi_temp_c = Some((37.0 + (t * 0.3).cos() * 1.5).clamp(30.0, 58.0));

        for (i, core) in telemetry.per_core_pct.iter_mut().enumerate() {
            let phase = t * (1.4 + (i % 4) as f32 * 0.4) + i as f32 * 0.9;
            *core = (self.current_cpu + phase.sin() * 18.0 + (phase * 1.7).cos() * 9.0)
                .clamp(2.0, 100.0);
        }

        let max_mhz = telemetry.cpu_max_freq_mhz.max(4500) as f32;
        telemetry.cpu_freq_mhz =
            (1600.0 + (self.current_cpu / 100.0) * (max_mhz - 1600.0)).round() as u32;
        telemetry.primary_fan_rpm = self.current_rpm.round() as u32;
        if let Some(cpu_fan) = telemetry.fans.get_mut(0) {
            cpu_fan.rpm = telemetry.primary_fan_rpm;
        }
        if let Some(gpu_fan) = telemetry.fans.get_mut(1) {
            gpu_fan.rpm = (self.current_rpm * 0.92).max(0.0) as u32;
        }
        if let Some(pkg) = telemetry.temps.get_mut(0) {
            pkg.celsius = self.current_temp;
        }
        if let Some(dgpu) = telemetry.temps.get_mut(3) {
            dgpu.celsius = (44.0 + stress_factor * 24.0 + (t * 0.5).sin() * 2.0).clamp(36.0, 84.0);
        }

        let mem_pct = (34.4 + (t * 0.32).sin() * 3.8 + stress_factor * 9.5).clamp(24.0, 88.0);
        let mem_total = telemetry.mem_total_mb.max(32_768);
        let mem_used = ((mem_pct / 100.0) * mem_total as f32).round() as u64;
        let free_mb = (mem_total.saturating_sub(mem_used) / 5).max(512);
        let avail_mb = mem_total.saturating_sub(mem_used);
        let swap_pct = (3.2 + (t * 0.25).cos() * 0.8 + stress_factor * 2.2).clamp(1.0, 25.0);
        let swap_total = telemetry.swap_total_mb.max(8_192);
        let swap_used = ((swap_pct / 100.0) * swap_total as f32).round() as u64;

        telemetry.mem_used_mb = mem_used;
        telemetry.mem_total_mb = mem_total;
        telemetry.mem_pct = mem_pct;
        telemetry.swap_used_mb = swap_used;
        telemetry.swap_total_mb = swap_total;
        telemetry.swap_pct = swap_pct;
        telemetry.mem_detail = MemoryDetail {
            used_mb: mem_used,
            total_mb: mem_total,
            available_mb: avail_mb,
            free_mb,
            buffers_mb: 256,
            cached_mb: avail_mb.saturating_sub(free_mb + 1_352),
            sreclaimable_mb: 1_352,
            shmem_mb: 640,
            dirty_mb: (18.0 + stress_factor * 42.0).round() as u64,
            active_mb: (mem_used as f32 * 0.86).round() as u64,
            swap_used_mb: swap_used,
            swap_total_mb: swap_total,
            swap_cached_mb: 18,
            psi_some_avg10: Some((0.06 + stress_factor * 1.45).max(0.0)),
            psi_full_avg10: Some((0.01 + stress_factor * 0.35).max(0.0)),
        };

        let pwr = match state.power_profile {
            PowerProfile::Quiet => 9.8 + (t * 0.6).sin() * 1.4 + stress_factor * 22.0,
            PowerProfile::Balanced => 16.5 + (t * 0.6).sin() * 2.5 + stress_factor * 28.0,
            PowerProfile::Performance => 26.0 + (t * 0.6).sin() * 3.8 + stress_factor * 34.0,
        };
        telemetry.battery.power_watts = pwr;
        telemetry.cpu_pkg_power_watts = Some(pwr * 0.72);
        telemetry.power_source = if telemetry.battery.ac_online {
            if telemetry.battery.status.eq_ignore_ascii_case("Charging") {
                PowerSource::BatteryCharge
            } else {
                PowerSource::AcBypass
            }
        } else {
            PowerSource::BatteryDischarge
        };

        let is_wired = telemetry.net_iface == "enp3s0";
        if is_wired {
            telemetry.net_rx_kbs = (6400.0
                + (t * 1.1).sin() * 3200.0
                + (t * 2.9).cos() * 1400.0
                + stress_factor * 8000.0)
                .max(120.0);
            telemetry.net_tx_kbs = (980.0 + (t * 1.35).cos() * 440.0).max(48.0);
            telemetry.net_link_speed_mbps = Some(2500);
        } else {
            telemetry.net_rx_kbs = (1600.0
                + (t * 0.85).sin() * 950.0
                + (t * 2.4).cos() * 420.0
                + stress_factor * 2200.0)
                .max(32.0);
            telemetry.net_tx_kbs = (220.0 + (t * 1.15).cos() * 130.0).max(16.0);
            telemetry.net_link_speed_mbps = Some(1200);
        }
        let drx_bytes = (telemetry.net_rx_kbs * 1024.0 * step_dt).max(0.0).round() as u64;
        let dtx_bytes = (telemetry.net_tx_kbs * 1024.0 * step_dt).max(0.0).round() as u64;
        telemetry.net_rx_bytes_total = telemetry.net_rx_bytes_total.saturating_add(drx_bytes);
        telemetry.net_tx_bytes_total = telemetry.net_tx_bytes_total.saturating_add(dtx_bytes);
        telemetry.net_rx_pps = (telemetry.net_rx_kbs * 0.78).max(1.0);
        telemetry.net_tx_pps = (telemetry.net_tx_kbs * 1.15).max(1.0);

        let scale = match telemetry.disk_io.device.as_str() {
            "nvme1n1" => 0.38,
            "nvme0n1" => 0.72,
            _ => 1.0,
        };
        let dr = ((42_000.0
            + (t * 0.95).sin() * 34_000.0
            + (t * 2.6).cos() * 22_000.0
            + stress_factor * 380_000.0)
            * scale)
            .max(320.0);
        let dw = ((12_500.0
            + (t * 1.25).cos() * 9_800.0
            + (t * 3.1).sin() * 6_400.0
            + stress_factor * 195_000.0)
            * scale)
            .max(140.0);
        telemetry.disk_io.read_kbs = dr;
        telemetry.disk_io.write_kbs = dw;
        telemetry.disk_io.read_iops = (dr / 32.0 + (t * 3.7).sin().abs() * 420.0).max(8.0);
        telemetry.disk_io.write_iops = (dw / 24.0 + (t * 2.9).cos().abs() * 210.0).max(4.0);
        telemetry.disk_io.busy_pct =
            (8.0 + (dr + dw) / 4200.0 + stress_factor * 42.0).clamp(1.5, 98.0);
        telemetry.disk_io.queue_depth =
            ((1.0 + telemetry.disk_io.busy_pct / 12.0 + stress_factor * 12.0).round() as u32)
                .clamp(1, 64);
        telemetry.disk_io.avg_await_ms =
            (0.24 + telemetry.disk_io.busy_pct * 0.018 + stress_factor * 1.4).max(0.12);
        telemetry.disk_io.psi_some_avg10 = Some((0.05 + stress_factor * 1.2).clamp(0.0, 15.0));
        let dr_bytes = (dr * 1024.0 * step_dt).max(0.0).round() as u64;
        let dw_bytes = (dw * 1024.0 * step_dt).max(0.0).round() as u64;
        telemetry.disk_io.read_bytes_total =
            telemetry.disk_io.read_bytes_total.saturating_add(dr_bytes);
        telemetry.disk_io.write_bytes_total =
            telemetry.disk_io.write_bytes_total.saturating_add(dw_bytes);

        telemetry.uptime_secs += 1;

        for (i, proc_item) in proc_snap.processes.iter_mut().enumerate() {
            if proc_item.pid > 100 {
                let wave = (t * (1.2 + i as f32 * 0.3) + i as f32).sin() * 3.5;
                if proc_item.name == "cargo" || proc_item.name == "rust-analyzer" {
                    proc_item.cpu_pct_total = (22.0 + stress_factor * 46.0 + wave).clamp(2.0, 96.0);
                } else {
                    proc_item.cpu_pct_total =
                        (proc_item.cpu_pct_total + wave * 0.15).clamp(0.1, 45.0);
                }
            }
        }
        if let Some(detail) = &mut proc_snap.detail {
            let live_cpu = proc_snap
                .processes
                .iter()
                .find(|p| p.pid == detail.pid)
                .map(|p| p.cpu_pct_total)
                .unwrap_or(28.0);
            if detail.cpu_history.len() >= 60 {
                detail.cpu_history.pop_front();
            }
            detail.cpu_history.push_back(live_cpu);
        }

        if self.accum_history_secs >= 0.50 {
            self.accum_history_secs = 0.0;
            history.push_snapshot(telemetry);
        }
        true
    }
}

fn interpolate_points(points: &[FanPoint], temp: f32) -> f32 {
    if points.is_empty() {
        return 35.0;
    }
    if temp <= points[0].temp as f32 {
        return points[0].speed as f32;
    }
    for w in points.windows(2) {
        if temp <= w[1].temp as f32 {
            let span = (w[1].temp as f32 - w[0].temp as f32).max(1.0);
            let t = (temp - w[0].temp as f32) / span;
            return w[0].speed as f32 + (w[1].speed as f32 - w[0].speed as f32) * t;
        }
    }
    points.last().map(|p| p.speed as f32).unwrap_or(100.0)
}

fn demo_processes() -> ProcessSnapshot {
    let procs = vec![
        ProcessInfo {
            pid: 1,
            ppid: 0,
            name: "systemd".into(),
            cmdline: "/usr/lib/systemd/systemd --switched-root".into(),
            user: "root".into(),
            uid: 0,
            state: 'S',
            threads: 1,
            nice: 0,
            priority: 20,
            cpu_pct_total: 0.3,
            cpu_time_secs: 51.0,
            mem_rss_bytes: 18 * 1024 * 1024,
            mem_vsize_bytes: 192 * 1024 * 1024,
            mem_swap_bytes: 0,
            mem_pct: 0.1,
            ..Default::default()
        },
        ProcessInfo {
            pid: 1420,
            ppid: 1,
            name: "Hyprland".into(),
            cmdline: "/usr/bin/Hyprland".into(),
            user: "ronin".into(),
            uid: 1000,
            state: 'R',
            threads: 9,
            nice: -4,
            priority: 16,
            cpu_pct_total: 6.4,
            cpu_time_secs: 420.0,
            mem_rss_bytes: 340 * 1024 * 1024,
            mem_vsize_bytes: 2 * 1024 * 1024 * 1024,
            mem_swap_bytes: 0,
            mem_pct: 1.1,
            io_read_bps: Some(2048.0),
            io_write_bps: Some(512.0),
            io_read_total: Some(84 * 1024 * 1024),
            io_write_total: Some(16 * 1024 * 1024),
        },
        ProcessInfo {
            pid: 2810,
            ppid: 1420,
            name: "ghostty".into(),
            cmdline: "/usr/bin/ghostty".into(),
            user: "ronin".into(),
            uid: 1000,
            state: 'S',
            threads: 12,
            nice: 0,
            priority: 20,
            cpu_pct_total: 3.1,
            cpu_time_secs: 98.0,
            mem_rss_bytes: 220 * 1024 * 1024,
            mem_vsize_bytes: 1400 * 1024 * 1024,
            mem_swap_bytes: 0,
            mem_pct: 0.7,
            ..Default::default()
        },
        ProcessInfo {
            pid: 4120,
            ppid: 2810,
            name: "rust-analyzer".into(),
            cmdline: "rust-analyzer --stdio".into(),
            user: "ronin".into(),
            uid: 1000,
            state: 'R',
            threads: 16,
            nice: 5,
            priority: 25,
            cpu_pct_total: 24.5,
            cpu_time_secs: 380.0,
            mem_rss_bytes: 1580 * 1024 * 1024,
            mem_vsize_bytes: 3 * 1024 * 1024 * 1024,
            mem_swap_bytes: 0,
            mem_pct: 4.8,
            io_read_bps: Some(16_384.0),
            io_write_bps: Some(4_096.0),
            io_read_total: Some(240 * 1024 * 1024),
            io_write_total: Some(28 * 1024 * 1024),
        },
        ProcessInfo {
            pid: 5290,
            ppid: 2810,
            name: "cargo".into(),
            cmdline: "cargo build --release".into(),
            user: "ronin".into(),
            uid: 1000,
            state: 'R',
            threads: 12,
            nice: 0,
            priority: 20,
            cpu_pct_total: 31.2,
            cpu_time_secs: 144.0,
            mem_rss_bytes: 890 * 1024 * 1024,
            mem_vsize_bytes: 2100 * 1024 * 1024,
            mem_swap_bytes: 0,
            mem_pct: 2.7,
            io_read_bps: Some(32_768.0),
            io_write_bps: Some(65_536.0),
            io_read_total: Some(420 * 1024 * 1024),
            io_write_total: Some(310 * 1024 * 1024),
        },
        ProcessInfo {
            pid: 6040,
            ppid: 1420,
            name: "firefox".into(),
            cmdline: "/usr/lib64/firefox/firefox".into(),
            user: "ronin".into(),
            uid: 1000,
            state: 'S',
            threads: 48,
            nice: 0,
            priority: 20,
            cpu_pct_total: 8.6,
            cpu_time_secs: 840.0,
            mem_rss_bytes: 2450 * 1024 * 1024,
            mem_vsize_bytes: 6 * 1024 * 1024 * 1024,
            mem_swap_bytes: 64 * 1024 * 1024,
            mem_pct: 7.5,
            ..Default::default()
        },
        ProcessInfo {
            pid: 7105,
            ppid: 1,
            name: "pipewire".into(),
            cmdline: "/usr/bin/pipewire".into(),
            user: "ronin".into(),
            uid: 1000,
            state: 'S',
            threads: 4,
            nice: -11,
            priority: 9,
            cpu_pct_total: 1.2,
            cpu_time_secs: 64.0,
            mem_rss_bytes: 42 * 1024 * 1024,
            mem_vsize_bytes: 280 * 1024 * 1024,
            mem_swap_bytes: 0,
            mem_pct: 0.1,
            ..Default::default()
        },
        ProcessInfo {
            pid: 9001,
            ppid: 2810,
            name: "hachi".into(),
            cmdline: "hachi --demo".into(),
            user: "ronin".into(),
            uid: 1000,
            state: 'R',
            threads: 4,
            nice: 0,
            priority: 20,
            cpu_pct_total: 0.9,
            cpu_time_secs: 6.2,
            mem_rss_bytes: 22 * 1024 * 1024,
            mem_vsize_bytes: 118 * 1024 * 1024,
            mem_swap_bytes: 0,
            mem_pct: 0.1,
            ..Default::default()
        },
    ];

    ProcessSnapshot {
        processes: procs,
        summary: ProcessSummary {
            total: 8,
            running: 4,
            sleeping: 4,
            idle: 0,
            stopped: 0,
            zombie: 0,
            total_threads: 106,
            num_cores: 16,
            mem_total_bytes: 32 * 1024 * 1024 * 1024,
            current_user: "ronin".into(),
        },
        detail: Some(ProcessDetail {
            pid: 4120,
            parent_name: "ghostty".into(),
            exe_path: "/usr/bin/rust-analyzer".into(),
            cwd: "/home/ronin/src/hachi".into(),
            fd_count: Some(54),
            oom_score: Some(180),
            rss_anon_bytes: 1320 * 1024 * 1024,
            rss_file_bytes: 260 * 1024 * 1024,
            rss_shmem_bytes: 0,
            voluntary_ctxt_switches: 24_800,
            nonvoluntary_ctxt_switches: 940,
            cpu_history: VecDeque::from(vec![14.0, 19.0, 28.0, 35.0, 24.5]),
            mem_mb_history: VecDeque::from(vec![1280.0, 1390.0, 1460.0, 1540.0, 1580.0]),
        }),
    }
}

fn demo_toolbox() -> ToolboxState {
    ToolboxState {
        sysinfo: SysInfo {
            title: "ronin@zephyrus-g16".into(),
            logo: vec![
                "    /\\_/\\   ".into(),
                "   ( o.o )  ".into(),
                "    > ^ <   ".into(),
            ],
            rows: vec![
                ("OS".into(), "Fedora Linux 44 (Demo Sandbox)".into()),
                ("Host".into(), "ROG Zephyrus G16 GU605MY".into()),
                ("Kernel".into(), "Linux 6.14.0-zen-demo".into()),
                ("CPU".into(), "Intel Core Ultra 9 185H (16)".into()),
                ("GPU".into(), "NVIDIA RTX 4080 Laptop GPU".into()),
                ("Memory".into(), "11.00 GiB / 32.00 GiB (34%)".into()),
            ],
            source: "fastfetch",
        },
        disks: vec![
            DiskUsage {
                source: "/dev/nvme0n1p3".into(),
                fstype: "btrfs".into(),
                size: 1000 * 1024 * 1024 * 1024,
                used: 440 * 1024 * 1024 * 1024,
                avail: 560 * 1024 * 1024 * 1024,
                pct: 44,
                targets: vec!["/".into(), "/home".into()],
            },
            DiskUsage {
                source: "/dev/nvme0n1p2".into(),
                fstype: "ext4".into(),
                size: 2 * 1024 * 1024 * 1024,
                used: 680 * 1024 * 1024,
                avail: 1320 * 1024 * 1024,
                pct: 34,
                targets: vec!["/boot".into()],
            },
            DiskUsage {
                source: "/dev/nvme0n1p1".into(),
                fstype: "vfat".into(),
                size: 600 * 1024 * 1024,
                used: 24 * 1024 * 1024,
                avail: 576 * 1024 * 1024,
                pct: 4,
                targets: vec!["/boot/efi".into()],
            },
        ],
        health: HealthState {
            failed: vec![FailedUnit {
                name: "demo-sample.service".into(),
                user_unit: false,
                description: "Simulated unit health check".into(),
            }],
            journal: vec![
                JournalEntry {
                    time: "10:38:12".into(),
                    ident: "asusd".into(),
                    message: "Platform profile switched to Balanced (demo)".into(),
                },
                JournalEntry {
                    time: "10:36:40".into(),
                    ident: "kernel".into(),
                    message: "nvme0n1: SMART thermal margin normal (41C)".into(),
                },
            ],
            include_warnings: false,
            journal_error: None,
        },
        net: NetDiagState {
            gateway: Some("192.168.1.1".into()),
            gateway_dev: Some("wlo1".into()),
            ifaces: vec![NetIface {
                name: "wlo1".into(),
                state: "UP".into(),
                addrs: vec!["192.168.1.42/24".into()],
            }],
            sockets: vec![
                ListenSocket {
                    proto: "tcp".into(),
                    addr: "127.0.0.1".into(),
                    port: 3000,
                    process: Some("vite-dev".into()),
                    pid: Some(5812),
                },
                ListenSocket {
                    proto: "tcp".into(),
                    addr: "127.0.0.1".into(),
                    port: 5432,
                    process: Some("postgres".into()),
                    pid: Some(2210),
                },
                ListenSocket {
                    proto: "udp".into(),
                    addr: "127.0.0.53".into(),
                    port: 53,
                    process: Some("systemd-resolve".into()),
                    pid: Some(912),
                },
            ],
            ping_lan: Some(PingResult {
                target: "192.168.1.1".into(),
                transmitted: 4,
                received: 4,
                loss_pct: 0.0,
                avg_ms: Some(1.4),
                min_ms: Some(1.1),
                max_ms: Some(1.9),
            }),
            ping_wan: Some(PingResult {
                target: "1.1.1.1".into(),
                transmitted: 4,
                received: 4,
                loss_pct: 0.0,
                avg_ms: Some(4.8),
                min_ms: Some(4.1),
                max_ms: Some(6.2),
            }),
        },
        updates: UpdatesState {
            sources: vec![UpdateSource {
                manager: "dnf".into(),
                count: 4,
                sample: vec!["mesa-vulkan-drivers".into(), "kernel".into()],
                error: None,
            }],
            checked_at: None,
        },
    }
}
