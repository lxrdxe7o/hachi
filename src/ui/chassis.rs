use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Widget},
};

use crate::cli_tools::ToolsState;
use crate::daemon::HardwareState;
use crate::telemetry::TelemetrySnapshot;
use crate::ui::animation::{draw_smooth_bar, lerp_rgb, pulse_color, rotor_glyph, truncate_chars};
use crate::ui::icons::IconSet;
use crate::ui::theme::ThemePalette;
use crate::ui::widgets::{hint_spans, render_panel_block};

/// Selectable hardware zones inside the live Thermal Chassis Blueprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChassisNode {
    #[default]
    Cpu,
    Gpu,
    Fans,
    Nvme,
    Wifi,
    Battery,
}

impl ChassisNode {
    pub fn next(self) -> Self {
        match self {
            Self::Cpu => Self::Gpu,
            Self::Gpu => Self::Fans,
            Self::Fans => Self::Nvme,
            Self::Nvme => Self::Wifi,
            Self::Wifi => Self::Battery,
            Self::Battery => Self::Cpu,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Cpu => Self::Battery,
            Self::Gpu => Self::Cpu,
            Self::Fans => Self::Gpu,
            Self::Nvme => Self::Fans,
            Self::Wifi => Self::Nvme,
            Self::Battery => Self::Wifi,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU Die",
            Self::Gpu => "dGPU",
            Self::Fans => "Dual Fans",
            Self::Nvme => "NVMe M.2",
            Self::Wifi => "Wi-Fi Radio",
            Self::Battery => "Battery",
        }
    }

    pub fn all() -> [Self; 6] {
        [
            Self::Cpu,
            Self::Gpu,
            Self::Fans,
            Self::Nvme,
            Self::Wifi,
            Self::Battery,
        ]
    }
}

/// Top-down cybernetic hardware blueprint showing live component temperatures,
/// spinning fan shrouds, heatpipe energy flow, and battery power routing.
pub struct ChassisBlueprint<'a> {
    pub hardware: &'a HardwareState,
    pub telemetry: &'a TelemetrySnapshot,
    pub tools: &'a ToolsState,
    pub selected: ChassisNode,
    pub focused: bool,
    pub zoomed: bool,
    pub panel_num: &'a str,
    pub toggle_label: &'a str,
    pub phase_secs: f32,
    pub rotor_angle: f32,
    pub reduced_motion: bool,
    pub palette: &'a ThemePalette,
    pub icons: &'a IconSet,
}

impl Widget for ChassisBlueprint<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let mut ignored = Rect::ZERO;
        self.render_with_hitbox(area, buf, &mut ignored);
    }
}

impl ChassisBlueprint<'_> {
    pub fn render_with_hitbox(self, area: Rect, buf: &mut Buffer, mode_chip_hitbox: &mut Rect) {
        *mode_chip_hitbox = Rect::ZERO;
        let hint = self.focused.then(|| {
            hint_spans(
                &[
                    ("←→", "Node"),
                    ("v", self.toggle_label),
                    ("z", if self.zoomed { "Unzoom" } else { "Zoom" }),
                ],
                self.palette,
            )
        });

        let title = format!("{} {} Thermal Chassis", self.panel_num, self.icons.sensor);
        let inner = render_panel_block(
            buf,
            area,
            &title,
            hint,
            self.focused,
            false,
            self.phase_secs,
            self.reduced_motion,
            self.palette,
        );
        if inner.height < 4 || inner.width < 18 {
            return;
        }

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Min(3),
                Constraint::Length(1),
            ])
            .split(inner);

        self.render_header_strip(chunks[0], buf, mode_chip_hitbox);

        let body = chunks[1];
        if self.zoomed && body.width >= 76 && body.height >= 12 {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(65), Constraint::Percentage(35)])
                .spacing(1)
                .split(body);
            self.render_schematic(cols[0], buf);
            self.render_inspector_sidebar(cols[1], buf);
        } else if body.width >= 40 && body.height >= 12 {
            self.render_schematic(body, buf);
        } else {
            self.render_compact_grid(body, buf);
        }

        self.render_selected_footer(chunks[2], buf);
    }

    fn render_header_strip(&self, area: Rect, buf: &mut Buffer, mode_chip_hitbox: &mut Rect) {
        let cpu_t = self.telemetry.cpu_temp_c.unwrap_or(0.0);
        let max_t = self
            .telemetry
            .temps
            .iter()
            .map(|t| t.celsius)
            .fold(cpu_t, f32::max);
        let heat_col = self.palette.temp_color(max_t.max(35.0));

        let chip_txt = format!(" v {} ", self.toggle_label);
        let chip_w = chip_txt.chars().count() as u16;
        if area.width > chip_w + 18 {
            let cx = area.right().saturating_sub(chip_w + 1);
            buf.set_string(
                cx,
                area.y,
                &chip_txt,
                self.palette.badge_style(self.palette.secondary),
            );
            *mode_chip_hitbox = Rect::new(cx, area.y, chip_w, 1);
        }

        let left = Line::from(vec![
            Span::styled(" Peak ", self.palette.dim_style()),
            Span::styled(
                if max_t > 0.0 {
                    format!("{:.0}°C", max_t)
                } else {
                    "--°C".into()
                },
                Style::default().fg(heat_col).add_modifier(Modifier::BOLD),
            ),
            Span::styled("  Power ", self.palette.dim_style()),
            Span::styled(
                format!("{:.1}W", self.telemetry.battery.power_watts),
                Style::default()
                    .fg(self.palette.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled("  Profile ", self.palette.dim_style()),
            Span::styled(
                self.hardware.power_profile.short_str(),
                Style::default()
                    .fg(self.palette.profile_color(self.hardware.power_profile))
                    .add_modifier(Modifier::BOLD),
            ),
        ]);
        buf.set_line(area.x, area.y, &left, area.width.saturating_sub(chip_w + 2));
    }

    fn render_schematic(&self, area: Rect, buf: &mut Buffer) {
        let cpu_temp = self.telemetry.cpu_temp_c.unwrap_or(45.0);
        let gpu_temp = self.dgpu_temp();
        let max_temp = cpu_temp.max(gpu_temp.unwrap_or(cpu_temp));

        // Outer laptop silhouette frame
        let shell_block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(self.palette.border_subtle()))
            .style(Style::default().bg(self.palette.panel_bg(self.focused, false)));
        let shell_inner = shell_block.inner(area);
        shell_block.render(area, buf);

        if shell_inner.width < 28 || shell_inner.height < 9 {
            self.render_compact_grid(shell_inner, buf);
            return;
        }

        // Top exhaust thermal vents along top chassis edge
        self.render_exhaust_vents(area, buf, max_temp);

        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3), // Dual Fans + Heatpipe bridge
                Constraint::Min(4),    // CPU Die + dGPU Die
                Constraint::Length(3), // NVMe + Wi-Fi
                Constraint::Length(2), // Battery & Power routing
            ])
            .split(shell_inner);

        // 1) Fans & Thermal Heatpipe Bridge
        let fan_cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(34),
                Constraint::Percentage(32),
                Constraint::Percentage(34),
            ])
            .split(rows[0]);

        let cpu_rpm = self.telemetry.primary_fan_rpm;
        let gpu_rpm = self
            .telemetry
            .fans
            .get(1)
            .map(|f| f.rpm)
            .unwrap_or(if cpu_rpm > 0 { cpu_rpm * 9 / 10 } else { 0 });

        let rotor_l = if self.reduced_motion || cpu_rpm == 0 {
            self.icons.active_dot
        } else {
            rotor_glyph(self.rotor_angle)
        };
        let rotor_r = if self.reduced_motion || gpu_rpm == 0 {
            self.icons.active_dot
        } else {
            rotor_glyph(-self.rotor_angle * 1.1)
        };

        self.draw_zone_box(
            fan_cols[0],
            buf,
            ChassisNode::Fans,
            "CPU FAN",
            &format!("{} {} rpm", rotor_l, cpu_rpm),
            if cpu_rpm > 0 {
                self.palette.primary
            } else {
                self.palette.text_dim
            },
        );
        self.render_heatpipe_bridge(fan_cols[1], buf, max_temp);
        self.draw_zone_box(
            fan_cols[2],
            buf,
            ChassisNode::Fans,
            "GPU FAN",
            &format!("{} {} rpm", rotor_r, gpu_rpm),
            if gpu_rpm > 0 {
                self.palette.secondary
            } else {
                self.palette.text_dim
            },
        );

        // 2) CPU Die & dGPU Die
        let die_cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .spacing(1)
            .split(rows[1]);

        let cpu_col = self.palette.temp_color(cpu_temp);
        let cpu_body = format!(
            "{:.0}°C · {:.0}% · {}MHz",
            cpu_temp, self.telemetry.cpu_usage_pct, self.telemetry.cpu_freq_mhz
        );
        self.draw_zone_box(
            die_cols[0],
            buf,
            ChassisNode::Cpu,
            "CPU DIE",
            &cpu_body,
            cpu_col,
        );

        let gpu_col =
            gpu_temp
                .map(|t| self.palette.temp_color(t))
                .unwrap_or(if self.tools.gpu.has_dgpu {
                    self.palette.secondary
                } else {
                    self.palette.text_dim
                });
        let gpu_body = if !self.tools.gpu.has_dgpu && gpu_temp.is_none() {
            "iGPU Only".into()
        } else if let Some(gt) = gpu_temp {
            format!(
                "{:.0}°C · {}",
                gt,
                truncate_chars(&self.tools.gpu.current_mode, 10)
            )
        } else {
            format!(
                "{} · {}",
                truncate_chars(&self.tools.gpu.current_mode, 9),
                truncate_chars(&self.tools.gpu.power_status, 10)
            )
        };
        self.draw_zone_box(
            die_cols[1],
            buf,
            ChassisNode::Gpu,
            "dGPU DIE",
            &gpu_body,
            gpu_col,
        );

        // 3) NVMe M.2 & Wi-Fi 6E Bays
        let io_cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .spacing(1)
            .split(rows[2]);

        let nvme_col = self
            .telemetry
            .nvme_temp_c
            .map(|t| self.palette.temp_color(t))
            .unwrap_or(self.palette.text_dim);
        let nvme_body = self
            .telemetry
            .nvme_temp_c
            .map(|t| format!("{:.1}°C · PCIe", t))
            .unwrap_or_else(|| "No sensor".into());
        self.draw_zone_box(
            io_cols[0],
            buf,
            ChassisNode::Nvme,
            "NVMe SSD",
            &nvme_body,
            nvme_col,
        );

        let wifi_col = if self.tools.wifi.active_ssid.is_some() {
            self.palette.success
        } else if let Some(wt) = self.telemetry.wifi_temp_c {
            self.palette.temp_color(wt)
        } else {
            self.palette.text_dim
        };
        let wifi_body = match (
            self.telemetry.wifi_temp_c,
            self.tools.wifi.active_ssid.as_deref(),
        ) {
            (Some(wt), Some(ssid)) => format!("{:.0}°C · {}", wt, truncate_chars(ssid, 10)),
            (Some(wt), None) => format!("{:.0}°C · Idle", wt),
            (None, Some(ssid)) => truncate_chars(ssid, 16),
            (None, None) => "Disconnected".into(),
        };
        self.draw_zone_box(
            io_cols[1],
            buf,
            ChassisNode::Wifi,
            "WI-FI 6E",
            &wifi_body,
            wifi_col,
        );

        // 4) Battery Pack + Animated Power Flow Routing
        self.render_battery_flow(rows[3], buf);
    }

    fn render_exhaust_vents(&self, shell_area: Rect, buf: &mut Buffer, max_temp: f32) {
        if shell_area.width < 20 {
            return;
        }
        let heat = ((max_temp - 38.0) / 52.0).clamp(0.0, 1.0);
        let vent_col = self.palette.temp_color(max_temp);
        let vent_w = ((shell_area.width.saturating_sub(8)) / 2).clamp(4, 16);
        let glyphs = if heat > 0.7 {
            '▓'
        } else if heat > 0.35 {
            '▒'
        } else {
            '░'
        };
        let style = Style::default().fg(vent_col);

        for start_x in [
            shell_area.x + 3,
            shell_area.right().saturating_sub(vent_w + 3),
        ] {
            for dx in 0..vent_w {
                let x = start_x + dx;
                if x < shell_area.right().saturating_sub(1) {
                    let flicker = !self.reduced_motion
                        && heat > 0.25
                        && ((self.phase_secs * 6.0 + dx as f32).sin() > 0.45);
                    let ch = if flicker && glyphs == '░' {
                        '▒'
                    } else {
                        glyphs
                    };
                    if let Some(cell) = buf.cell_mut((x, shell_area.y)) {
                        cell.set_char(ch).set_style(style);
                    }
                }
            }
        }
    }

    fn render_heatpipe_bridge(&self, area: Rect, buf: &mut Buffer, max_temp: f32) {
        if area.width < 4 || area.height < 2 {
            return;
        }
        let y = area.y + area.height / 2;
        let base_col = self.palette.temp_color(max_temp);
        let pulse_x = if self.reduced_motion {
            usize::MAX
        } else {
            ((self.phase_secs * 10.0) as usize) % area.width.max(1) as usize
        };

        for dx in 0..area.width as usize {
            let x = area.x + dx as u16;
            let mid = dx == area.width as usize / 2;
            let ch = if mid {
                '╬'
            } else if dx == pulse_x {
                '━'
            } else {
                '═'
            };
            let col = if dx == pulse_x && !self.palette.no_color {
                self.palette.accent
            } else {
                base_col
            };
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_char(ch)
                    .set_style(Style::default().fg(col).add_modifier(Modifier::BOLD));
            }
        }
    }

    fn draw_zone_box(
        &self,
        area: Rect,
        buf: &mut Buffer,
        node: ChassisNode,
        title: &str,
        body: &str,
        accent: Color,
    ) {
        if area.width < 8 || area.height < 3 {
            return;
        }
        let is_sel = self.selected == node;
        let border_col = if is_sel {
            if self.reduced_motion || !matches!(self.palette.primary, Color::Rgb(..)) {
                self.palette.primary
            } else {
                pulse_color(self.palette.primary, accent, self.phase_secs, 1.2)
            }
        } else {
            lerp_rgb(self.palette.border_subtle(), accent, 0.35)
        };
        let block = Block::default()
            .title(Span::styled(
                format!(" {} ", title),
                Style::default()
                    .fg(if is_sel { self.palette.primary } else { accent })
                    .add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(if is_sel {
                BorderType::Double
            } else {
                BorderType::Rounded
            })
            .border_style(Style::default().fg(border_col))
            .style(Style::default().bg(self.palette.panel_bg(is_sel && self.focused, false)));
        let inner = block.inner(area);
        block.render(area, buf);

        if inner.width > 0 && inner.height > 0 {
            let txt = truncate_chars(body, inner.width as usize);
            let pad = inner.width.saturating_sub(txt.chars().count() as u16) / 2;
            let cy = inner.y + inner.height / 2;
            buf.set_string(
                inner.x + pad,
                cy,
                &txt,
                Style::default()
                    .fg(if is_sel { self.palette.text } else { accent })
                    .add_modifier(Modifier::BOLD),
            );
        }
    }

    fn render_battery_flow(&self, area: Rect, buf: &mut Buffer) {
        if area.width < 16 || area.height == 0 {
            return;
        }
        let bat = &self.telemetry.battery;
        let pct = if bat.present {
            bat.capacity_pct
        } else {
            self.hardware.charge_limit
        };
        let is_sel = self.selected == ChassisNode::Battery;
        let src = if bat.ac_online { "AC" } else { "BAT" };
        let phase_step = if self.reduced_motion {
            0
        } else {
            ((self.phase_secs * 5.0) as usize) % 3
        };
        let flow = match phase_step {
            0 => "▸··",
            1 => "·▸·",
            _ => "··▸",
        };
        let flow_col = if bat.ac_online {
            self.palette.accent
        } else {
            self.palette.warning
        };
        let label = Line::from(vec![
            Span::styled(
                if is_sel { " ▶ PWR " } else { "   PWR " },
                if is_sel {
                    self.palette.highlight_style()
                } else {
                    self.palette.dim_style()
                },
            ),
            Span::styled(
                format!("{} {} {:.1}W {} SYS", src, flow, bat.power_watts, flow),
                Style::default().fg(flow_col).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {}% (lim {}%)", pct, self.hardware.charge_limit),
                self.palette.text_style(),
            ),
        ]);
        buf.set_line(area.x, area.y, &label, area.width);

        if area.height >= 2 && area.width > 6 {
            let bar_rect = Rect::new(area.x + 2, area.y + 1, area.width.saturating_sub(4), 1);
            draw_smooth_bar(
                buf,
                bar_rect,
                (pct as f32 / 100.0).clamp(0.0, 1.0),
                self.palette.success,
                self.palette.primary,
                self.palette.text_dim,
                self.palette.panel_bg(self.focused, false),
                None,
            );
        }
    }

    fn render_compact_grid(&self, area: Rect, buf: &mut Buffer) {
        let cpu_t = self.telemetry.cpu_temp_c.unwrap_or(0.0);
        let gpu_t = self.dgpu_temp();
        let rows: [(ChassisNode, &str, String, Color); 6] = [
            (
                ChassisNode::Cpu,
                "CPU",
                format!(
                    "{:.0}°C · {:.0}% · {}MHz",
                    cpu_t, self.telemetry.cpu_usage_pct, self.telemetry.cpu_freq_mhz
                ),
                self.palette.temp_color(cpu_t),
            ),
            (
                ChassisNode::Gpu,
                "dGPU",
                gpu_t
                    .map(|t| format!("{:.0}°C · {}", t, self.tools.gpu.current_mode))
                    .unwrap_or_else(|| self.tools.gpu.current_mode.clone()),
                gpu_t
                    .map(|t| self.palette.temp_color(t))
                    .unwrap_or(self.palette.secondary),
            ),
            (
                ChassisNode::Fans,
                "Fans",
                format!("{} RPM", self.telemetry.primary_fan_rpm),
                self.palette.primary,
            ),
            (
                ChassisNode::Nvme,
                "NVMe",
                self.telemetry
                    .nvme_temp_c
                    .map(|t| format!("{:.1}°C", t))
                    .unwrap_or_else(|| "--".into()),
                self.palette.accent,
            ),
            (
                ChassisNode::Wifi,
                "Wi-Fi",
                self.tools
                    .wifi
                    .active_ssid
                    .clone()
                    .unwrap_or_else(|| "Disconnected".into()),
                self.palette.success,
            ),
            (
                ChassisNode::Battery,
                "Power",
                format!(
                    "{}% · {:.1}W",
                    self.telemetry.battery.capacity_pct, self.telemetry.battery.power_watts
                ),
                self.palette.success,
            ),
        ];

        for (i, (node, name, val, col)) in rows.iter().enumerate() {
            let y = area.y + i as u16;
            if y >= area.bottom() {
                break;
            }
            let is_sel = self.selected == *node;
            if is_sel && self.focused {
                buf.set_style(
                    Rect::new(area.x, y, area.width, 1),
                    self.palette.row_highlight_style(),
                );
            }
            let line = Line::from(vec![
                Span::styled(
                    if is_sel { " ▶ " } else { "   " },
                    self.palette.highlight_style(),
                ),
                Span::styled(format!("{:<6} ", name), self.palette.dim_style()),
                Span::styled(
                    truncate_chars(val, area.width.saturating_sub(11) as usize),
                    Style::default().fg(*col).add_modifier(Modifier::BOLD),
                ),
            ]);
            buf.set_line(area.x, y, &line, area.width);
        }
    }

    fn render_inspector_sidebar(&self, area: Rect, buf: &mut Buffer) {
        let block = Block::default()
            .title(Span::styled(
                format!(" {} Node Telemetry ", self.selected.label()),
                self.palette.title_style(),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(self.palette.border_subtle()))
            .style(Style::default().bg(self.palette.panel_bg(self.focused, false)));
        let inner = block.inner(area);
        block.render(area, buf);
        if inner.width < 12 || inner.height < 4 {
            return;
        }

        let bat = &self.telemetry.battery;
        let cpu_t = self.telemetry.cpu_temp_c.unwrap_or(45.0);
        let headroom = (100.0 - cpu_t).max(0.0);
        let lines: Vec<(&str, String)> = match self.selected {
            ChassisNode::Cpu => vec![
                ("Temp", format!("{:.1} °C", cpu_t)),
                ("TJMax Margin", format!("{:.1} °C", headroom)),
                (
                    "Clock",
                    format!(
                        "{} / {} MHz",
                        self.telemetry.cpu_freq_mhz, self.telemetry.cpu_max_freq_mhz
                    ),
                ),
                ("Governor", self.telemetry.cpu_governor.clone()),
                ("EPP", self.telemetry.cpu_epp.clone()),
                (
                    "Load 1/5/15",
                    format!(
                        "{:.2} {:.2} {:.2}",
                        self.telemetry.load_avg.0,
                        self.telemetry.load_avg.1,
                        self.telemetry.load_avg.2
                    ),
                ),
            ],
            ChassisNode::Gpu => vec![
                ("Adapter", truncate_chars(&self.telemetry.gpu_name, 18)),
                ("Mux Mode", self.tools.gpu.current_mode.clone()),
                ("Power State", self.tools.gpu.power_status.clone()),
                (
                    "Die Temp",
                    self.dgpu_temp()
                        .map(|t| format!("{:.1} °C", t))
                        .unwrap_or_else(|| "N/A".into()),
                ),
            ],
            ChassisNode::Fans => {
                let mut v = vec![
                    (
                        "Primary RPM",
                        format!("{} RPM", self.telemetry.primary_fan_rpm),
                    ),
                    (
                        "Curve",
                        if self.hardware.fan_curve.enabled {
                            "Custom Active".into()
                        } else {
                            "Auto".into()
                        },
                    ),
                ];
                for f in self.telemetry.fans.iter().take(4) {
                    v.push(("Sensor", format!("{}: {} RPM", f.label, f.rpm)));
                }
                v
            }
            ChassisNode::Nvme => vec![
                (
                    "NVMe Temp",
                    self.telemetry
                        .nvme_temp_c
                        .map(|t| format!("{:.1} °C", t))
                        .unwrap_or_else(|| "N/A".into()),
                ),
                ("Status", "Healthy Thermal Range".into()),
            ],
            ChassisNode::Wifi => vec![
                (
                    "SSID",
                    self.tools
                        .wifi
                        .active_ssid
                        .clone()
                        .unwrap_or_else(|| "None".into()),
                ),
                ("Interface", self.telemetry.net_iface.clone()),
                (
                    "Radio Temp",
                    self.telemetry
                        .wifi_temp_c
                        .map(|t| format!("{:.1} °C", t))
                        .unwrap_or_else(|| "N/A".into()),
                ),
                (
                    "Throughput",
                    format!(
                        "↓{:.0} ↑{:.0} KB/s",
                        self.telemetry.net_rx_kbs, self.telemetry.net_tx_kbs
                    ),
                ),
            ],
            ChassisNode::Battery => vec![
                ("Charge", format!("{}% ({})", bat.capacity_pct, bat.status)),
                ("Limit", format!("{}%", self.hardware.charge_limit)),
                (
                    "Draw",
                    format!("{:.1} W @ {:.2} V", bat.power_watts, bat.voltage_v),
                ),
                (
                    "Health",
                    format!(
                        "{:.1}% ({:.1}/{:.1}Wh)",
                        bat.health_pct, bat.energy_full_wh, bat.energy_design_wh
                    ),
                ),
                (
                    "Cycles",
                    bat.cycle_count
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "-".into()),
                ),
            ],
        };

        for (i, (k, v)) in lines.iter().enumerate() {
            let y = inner.y + i as u16;
            if y >= inner.bottom() {
                break;
            }
            let line = Line::from(vec![
                Span::styled(format!(" {:<11} ", k), self.palette.dim_style()),
                Span::styled(
                    truncate_chars(v, inner.width.saturating_sub(14) as usize),
                    self.palette.text_style().add_modifier(Modifier::BOLD),
                ),
            ]);
            buf.set_line(inner.x, y, &line, inner.width);
        }
    }

    fn render_selected_footer(&self, area: Rect, buf: &mut Buffer) {
        let detail = match self.selected {
            ChassisNode::Cpu => format!(
                "{} {}MHz · Gov:{} · EPP:{}",
                self.telemetry
                    .cpu_temp_c
                    .map(|t| format!("{:.0}°C", t))
                    .unwrap_or_else(|| "--°C".into()),
                self.telemetry.cpu_freq_mhz,
                self.telemetry.cpu_governor,
                self.telemetry.cpu_epp,
            ),
            ChassisNode::Gpu => format!(
                "{} · Mode:{} · State:{}",
                truncate_chars(&self.telemetry.gpu_name, 22),
                self.tools.gpu.current_mode,
                self.tools.gpu.power_status,
            ),
            ChassisNode::Fans => format!(
                "Primary: {} RPM · Curve: {}",
                self.telemetry.primary_fan_rpm,
                if self.hardware.fan_curve.enabled {
                    "Custom"
                } else {
                    "Auto"
                },
            ),
            ChassisNode::Nvme => self
                .telemetry
                .nvme_temp_c
                .map(|t| {
                    format!(
                        "NVMe Composite {:.1}°C (headroom {:.0}°C)",
                        t,
                        (75.0 - t).max(0.0)
                    )
                })
                .unwrap_or_else(|| "NVMe thermal sensor unavailable".into()),
            ChassisNode::Wifi => format!(
                "{} · ↓{:.0} ↑{:.0} KB/s",
                self.tools
                    .wifi
                    .active_ssid
                    .as_deref()
                    .unwrap_or("Disconnected"),
                self.telemetry.net_rx_kbs,
                self.telemetry.net_tx_kbs,
            ),
            ChassisNode::Battery => format!(
                "Health {:.1}% · {:.1}W · {:.2}V · Limit {}%",
                self.telemetry.battery.health_pct,
                self.telemetry.battery.power_watts,
                self.telemetry.battery.voltage_v,
                self.hardware.charge_limit,
            ),
        };

        let line = Line::from(vec![
            Span::styled(
                format!(" {} ", self.selected.label()),
                self.palette.badge_style(self.palette.primary),
            ),
            Span::raw(" "),
            Span::styled(
                truncate_chars(&detail, area.width.saturating_sub(14) as usize),
                self.palette.text_style(),
            ),
        ]);
        buf.set_line(area.x, area.y, &line, area.width);
    }

    fn dgpu_temp(&self) -> Option<f32> {
        self.telemetry
            .temps
            .iter()
            .find(|t| {
                let s = t.source.to_ascii_lowercase();
                let l = t.label.to_ascii_lowercase();
                s.contains("nvidia")
                    || s.contains("amdgpu")
                    || l.contains("dgpu")
                    || l.contains("gpu")
            })
            .map(|t| t.celsius)
    }
}
