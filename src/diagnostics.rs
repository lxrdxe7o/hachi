use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::cli::json_escape;
use crate::cli_tools::ToolsState;
use crate::daemon::{HardwareState, PowerProfile};
use crate::telemetry::TelemetrySnapshot;
use crate::toolbox::ToolboxState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AlertSeverity {
    Info,
    Warning,
    Critical,
}

impl AlertSeverity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warning => "WARN",
            Self::Critical => "CRIT",
        }
    }
}

/// Plain-English hardware/system diagnostic finding with one-key remediation command ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticAlert {
    pub id: &'static str,
    pub severity: AlertSeverity,
    pub title: String,
    pub detail: String,
    pub fix_label: &'static str,
    pub fix_command: &'static str,
}

/// Evaluate live telemetry, hardware settings, GPU state, and toolbox health into prioritized alerts.
pub fn evaluate_diagnostics(
    state: &HardwareState,
    telemetry: &TelemetrySnapshot,
    tools: &ToolsState,
    toolbox: &ToolboxState,
) -> Vec<DiagnosticAlert> {
    let mut alerts = Vec::new();
    let bat = &telemetry.battery;

    if let Some(temp) = telemetry.cpu_temp_c {
        if temp >= 88.0
            && (state.power_profile == PowerProfile::Performance || !state.fan_curve.enabled)
        {
            alerts.push(DiagnosticAlert {
                id: "thermal_high",
                severity: AlertSeverity::Critical,
                title: format!("CPU thermal ceiling reached ({:.0}°C)", temp),
                detail: "Thermal throttling risk detected. Drop to Balanced + enable fan curve."
                    .into(),
                fix_label: "Cool Down",
                fix_command: "diag_cool_down",
            });
        }
    }

    if bat.present
        && !bat.ac_online
        && (state.power_profile == PowerProfile::Performance || bat.power_watts >= 28.0)
    {
        alerts.push(DiagnosticAlert {
            id: "bat_perf_drain",
            severity: AlertSeverity::Warning,
            title: format!(
                "High battery drain ({:.1}W in {})",
                bat.power_watts, state.power_profile
            ),
            detail: "Switch to Quiet mode to slash idle draw and extend battery runtime.".into(),
            fix_label: "Quiet Mode",
            fix_command: "profile_quiet",
        });
    }

    if bat.present
        && !bat.ac_online
        && tools.gpu.dgpu.present
        && !tools.gpu.dgpu.wake_culprits.is_empty()
    {
        let top = &tools.gpu.dgpu.wake_culprits[0];
        alerts.push(DiagnosticAlert {
            id: "dgpu_awake_battery",
            severity: AlertSeverity::Warning,
            title: format!("dGPU awake on battery ({} PID {})", top.name, top.pid),
            detail: format!(
                "{} app(s) keeping dGPU active. Inspect or terminate offender in Tab 2.",
                tools.gpu.dgpu.wake_culprits.len()
            ),
            fix_label: "Inspect dGPU",
            fix_command: "diag_open_dgpu",
        });
    }

    if bat.present
        && bat.ac_online
        && state.charge_limit >= 95
        && bat.health_pct > 0.0
        && bat.health_pct < 85.0
    {
        alerts.push(DiagnosticAlert {
            id: "bat_guard_100",
            severity: AlertSeverity::Info,
            title: format!(
                "Battery wear ({:.0}% health) at {}% charge ceiling",
                bat.health_pct, state.charge_limit
            ),
            detail: "Cap daily AC charging to 80% to preserve remaining lithium cell life.".into(),
            fix_label: "Set 80% Limit",
            fix_command: "diag_guard_80",
        });
    }

    if !toolbox.health.failed.is_empty() {
        let first = &toolbox.health.failed[0];
        alerts.push(DiagnosticAlert {
            id: "systemd_failed",
            severity: AlertSeverity::Warning,
            title: format!(
                "{} failed systemd unit(s) ({})",
                toolbox.health.failed.len(),
                first.name
            ),
            detail: "Open Toolbox Health panel to review failing services and journal logs.".into(),
            fix_label: "Open Health",
            fix_command: "diag_open_health",
        });
    }

    if let Some(full_disk) = toolbox.disks.iter().find(|d| d.pct >= 90) {
        let mount = full_disk
            .targets
            .first()
            .map(String::as_str)
            .unwrap_or(&full_disk.source);
        alerts.push(DiagnosticAlert {
            id: "disk_full",
            severity: AlertSeverity::Warning,
            title: format!("Filesystem {} is {}% full", mount, full_disk.pct),
            detail: "Low free disk space can stall updates, journals, and swap allocations.".into(),
            fix_label: "Open Disks",
            fix_command: "diag_open_storage",
        });
    }

    alerts.sort_by(|a, b| b.severity.cmp(&a.severity));
    alerts
}

/// Pure-Rust RFC 4648 standard Base64 encoder (for OSC 52 clipboard transfers).
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Wrap plain UTF-8 text in an OSC 52 clipboard escape sequence (clipboard `'c'`).
pub fn format_osc52_copy(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64_encode(text.as_bytes()))
}

/// Format an OSC 8 clickable terminal hyperlink escape sequence.
pub fn format_osc8_link(url: &str, label: &str) -> String {
    format!("\x1b]8;;{}\x1b\\{}\x1b]8;;\x1b\\", url, label)
}

/// Build a structured Markdown hardware + diagnostics report ready to paste into issues or gists.
pub fn build_diagnostic_markdown(
    state: &HardwareState,
    telemetry: &TelemetrySnapshot,
    tools: &ToolsState,
    toolbox: &ToolboxState,
    alerts: &[DiagnosticAlert],
) -> String {
    let cpu_t = telemetry
        .cpu_temp_c
        .map(|t| format!("{:.1}°C", t))
        .unwrap_or_else(|| "N/A".into());
    let mut out = String::new();
    out.push_str(&format!(
        "# Hachi Diagnostic Snapshot (v{})\n\n",
        env!("CARGO_PKG_VERSION")
    ));
    out.push_str("## Host & Hardware\n");
    out.push_str(&format!(
        "- Host: `{}` ({})\n",
        telemetry.hostname, telemetry.product_name
    ));
    out.push_str(&format!("- Kernel: `{}`\n", telemetry.kernel));
    out.push_str(&format!(
        "- Backend: `{}` (connected={})\n",
        state.backend.as_key(),
        state.connected
    ));
    out.push_str(&format!(
        "- Power Profile: `{}` (AC={}, Bat={}, ChargeLimit={}%) \n",
        state.power_profile, state.ac_profile, state.battery_profile, state.charge_limit
    ));
    out.push_str(&format!(
        "- CPU: `{:.1}%` @ `{}` MHz (`{}`) · Temp `{}` · Fan `{} RPM`\n",
        telemetry.cpu_usage_pct,
        telemetry.cpu_freq_mhz,
        telemetry.cpu_governor,
        cpu_t,
        telemetry.primary_fan_rpm
    ));
    out.push_str(&format!(
        "- Memory: `{}/{} MiB` ({:.1}%)\n",
        telemetry.mem_used_mb, telemetry.mem_total_mb, telemetry.mem_pct
    ));
    if telemetry.battery.present {
        out.push_str(&format!(
            "- Battery: `{}%` ({}, AC={}, {:.1}W, Health {:.0}%)\n",
            telemetry.battery.capacity_pct,
            telemetry.battery.status,
            telemetry.battery.ac_online,
            telemetry.battery.power_watts,
            telemetry.battery.health_pct
        ));
    }
    if state.armoury.supported {
        out.push_str(&format!(
            "- Armoury: SPL={:?}W, SPPT={:?}W, PanelOD={:?}, MiniLED={:?}\n",
            state.armoury.ppt_pl1_spl,
            state.armoury.ppt_pl2_sppt,
            state.armoury.panel_overdrive,
            state.armoury.mini_led_mode
        ));
    }
    out.push('\n');

    out.push_str("## GPU & Wake Culprits\n");
    out.push_str(&format!(
        "- Mode: `{}` (`{}`)\n",
        tools.gpu.current_mode, tools.gpu.power_status
    ));
    if tools.gpu.dgpu.present {
        out.push_str(&format!(
            "- dGPU: `{}` (Temp={:?}°C, Util={:?}%, Power={:?}W, VRAM={}/{} MiB)\n",
            tools.gpu.dgpu.name,
            tools.gpu.dgpu.temp_c,
            tools.gpu.dgpu.util_pct,
            tools.gpu.dgpu.power_w,
            tools.gpu.dgpu.vram_used_mb,
            tools.gpu.dgpu.vram_total_mb
        ));
        for proc_info in &tools.gpu.dgpu.wake_culprits {
            out.push_str(&format!(
                "  - Culprit: `{}` (PID {}, {} MiB — {})\n",
                proc_info.name, proc_info.pid, proc_info.vram_mb, proc_info.reason
            ));
        }
    }
    out.push('\n');

    out.push_str(&format!("## Ronin Diagnostics ({})\n", alerts.len()));
    if alerts.is_empty() {
        out.push_str("- No anomalies detected.\n");
    } else {
        for alert in alerts {
            out.push_str(&format!(
                "- **[{}]** {} — {}\n",
                alert.severity.label(),
                alert.title,
                alert.detail
            ));
        }
    }
    out.push('\n');

    out.push_str(&format!(
        "## Listening Sockets ({})\n",
        toolbox.net.sockets.len()
    ));
    for sock in toolbox.net.sockets.iter().take(15) {
        out.push_str(&format!(
            "- `{}` `{}:{}` (`{}` pid={:?})\n",
            sock.proto,
            sock.addr,
            sock.port,
            sock.process.as_deref().unwrap_or("-"),
            sock.pid
        ));
    }
    out
}

/// Build a valid JSON diagnostic export payload.
pub fn build_diagnostic_json(
    state: &HardwareState,
    telemetry: &TelemetrySnapshot,
    tools: &ToolsState,
    toolbox: &ToolboxState,
    alerts: &[DiagnosticAlert],
) -> String {
    let alerts_json = alerts
        .iter()
        .map(|a| {
            format!(
                "    {{\"id\":\"{}\",\"severity\":\"{}\",\"title\":\"{}\",\"fix\":\"{}\"}}",
                json_escape(a.id),
                a.severity.label(),
                json_escape(&a.title),
                json_escape(a.fix_command)
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");
    let culprits_json = tools
        .gpu
        .dgpu
        .wake_culprits
        .iter()
        .map(|c| {
            format!(
                "    {{\"pid\":{},\"name\":\"{}\",\"vram_mb\":{},\"reason\":\"{}\"}}",
                c.pid,
                json_escape(&c.name),
                c.vram_mb,
                json_escape(&c.reason)
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");

    let cpu_temp_json = telemetry
        .cpu_temp_c
        .map(|v| format!("{:.1}", v))
        .unwrap_or_else(|| "null".into());
    format!(
        "{{\n  \"version\": \"{}\",\n  \"hostname\": \"{}\",\n  \"backend\": \"{}\",\n  \"profile\": \"{}\",\n  \"charge_limit\": {},\n  \"cpu_pct\": {:.1},\n  \"cpu_temp_c\": {},\n  \"fan_rpm\": {},\n  \"power_watts\": {:.1},\n  \"gpu_mode\": \"{}\",\n  \"dgpu_present\": {},\n  \"failed_units\": {},\n  \"sockets_count\": {},\n  \"alerts\": [\n{}\n  ],\n  \"dgpu_culprits\": [\n{}\n  ]\n}}",
        json_escape(env!("CARGO_PKG_VERSION")),
        json_escape(&telemetry.hostname),
        json_escape(state.backend.as_key()),
        json_escape(state.power_profile.as_str()),
        state.charge_limit,
        telemetry.cpu_usage_pct,
        cpu_temp_json,
        telemetry.primary_fan_rpm,
        telemetry.battery.power_watts,
        json_escape(&tools.gpu.current_mode),
        tools.gpu.dgpu.present,
        toolbox.health.failed.len(),
        toolbox.net.sockets.len(),
        alerts_json,
        culprits_json
    )
}

/// Write a timestamped diagnostic report to `$XDG_STATE_HOME/hachi/` (fallback `~/.local/state/hachi/` or `/tmp`).
pub fn write_diagnostic_snapshot(ext: &str, content: &str) -> std::io::Result<PathBuf> {
    let dir = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .map(|h| h.join(".local/state"))
        })
        .map(|base| base.join("hachi"))
        .unwrap_or_else(|| PathBuf::from("/tmp"));

    if fs::create_dir_all(&dir).is_err() {
        let fallback = PathBuf::from(format!("/tmp/hachi-diag-{}.{}", unix_timestamp_secs(), ext));
        fs::write(&fallback, content)?;
        return Ok(fallback);
    }

    let path = dir.join(format!("hachi-diag-{}.{}", unix_timestamp_secs(), ext));
    fs::write(&path, content)?;
    Ok(path)
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
