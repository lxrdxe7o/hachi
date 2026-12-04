<p align="center">
  <a href="#features">Features</a> •
  <a href="#tabs--utilities">Tabs & Utilities</a> •
  <a href="#installation">Installation</a> •
  <a href="#keybindings">Keybindings</a> •
  <a href="#architecture">Architecture</a>
</p>

---
## Overview

**Hachi** (八 / 蜂, Japanese for "eight" and "bee") is a 60 FPS Ronin Cyberpunk Terminal User Interface (TUI) control center for ASUS laptops on Linux. Built in Rust with `ratatui`, `tachyonfx`, `tokio`, and `zbus`, it combines direct D-Bus hardware integration (`asusd` + `UPower`), native `/proc` & `/sys` telemetry, and non-blocking system CLI utilities (`asusctl`, `supergfxctl`, `wpctl`, `nmcli`, `bluetoothctl`, `tuned-adm`, `rfkill`, `upower`, `systemctl`, `fastfetch`, `df`, `journalctl`, `ss`, `ip`, `ping`, `dnf` / `checkupdates` / `apt` / `flatpak`) into a fluid multi-tab dashboard.

## Features

- **Smooth 60 FPS Animation Engine** — Critically-damped spring physics (`SpringValue`) driving sub-character `▏▎▍▌▋▊▉█` gauges, spinning fan rotors synced to live RPM, holographic header logo sheen, and a live 16-bar audio harmonic visualizer.
- **TachyonFX GPU-like Terminal Shaders** — Boot cascade sweep & coalesce, directional tab transitions, profile power surges, border focus glints, and modal reveal shaders (with `[m]` Reduced Motion support).
- **Multi-Mode Ambient Particle FX** — Switchable background shaders (`[s]`): **Sakura Wind** (3 depth layers + gust impulses), **CyberRain**, **Thermal Embers** (temperature-reactive), or **Off**.
- **4 Curated Theme Presets** — Cycle on the fly (`[t]`): **Ronin**, **Golden Hachi**, **Sakura Dusk**, and **Emerald Matrix**.
- **Fuzzy Command Palette (`:` or `Ctrl+P`)** — Instant keyboard access to power profiles, battery one-shot charge, brightness, audio mute, Wi-Fi scans, themes, and FX.
- **Mouse Support** — Click tabs or panels to focus, and scroll to adjust sliders or sensor lists.

## Tabs & Utilities

| Tab | Key | Capabilities |
| --- | --- | --- |
| **Overview** | `1` | Power Profile (`Quiet` / `Balanced` / `Performance`) + AC/Battery auto-profiles (`a` / `b`), Forged **Battery Katana** charge limiter + One-Shot 100% (`o`), interactive **Catmull-Rom Fan Curve** (`c` CPU/GPU, `p` Presets, `e` Toggle) with live operating point crosshair (`◎`) & Temp/CPU sparklines |
| **Hardware** | `2` | **Display & Keyboard Backlight** sliders (`asusd` / `UPower` / `brightnessctl`), **GPU Mode** switcher (`supergfxctl`), **CPU Scaling & `tuned-adm`** profile selector, and scrollable **`hwmon` Thermal & Fan Sensor Matrix** |
| **Media & Net** | `3` | **PipeWire Audio Deck** (`wpctl`) with animated spectrum bars, output/mic volume, mute & default sink switching; **Wi-Fi Manager** (`nmcli`) with live RX sparkline, signal bars, rescan (`R`), and connect; **Bluetooth & RFKill** (`bluetoothctl` / `rfkill`) power & device connection toggle |
| **System** | `4` | High-res Braille `Canvas` **CPU% + Temp°C** live plot, per-core bars, **Memory/Swap & Net RX/TX** sparklines, **Systemd Service Monitor** (`systemctl`), **CLI Backend Matrix**, and Quick Actions |
| **Processes** | `5` | Full `btop`-grade live `/proc` process monitor: flat & hierarchical **Tree View** (`e`) with subtree rollup (`A`), live substring/`!negation` filter (`/` or `f`), clickable 7-column sorting, **Per-Core CPU% & Memory%** toggles (`c` / `M`), **Process Inspector** (`Enter`) with 60-sample Braille CPU/Mem graph, disk I/O, FDs, OOM & context switches, plus interactive **POSIX Signal Picker** (`t` / `K` / `s`) and **Nice / IONice Editor** (`n`) |
| **Toolbox** | `6` | **`fastfetch` System Info** with small distro logo & `/proc` fallback + on-demand **Package Update Checker** (`u` via `dnf` / `checkupdates` / `apt` / `flatpak`), **Storage Usage** bars (`df` deduplicated across subvolumes), **System Health** (`systemctl --failed` + `journalctl` errors/warnings toggle `e`), and **Network Diagnostics** (default gateway, `ip -br addr`, LAN+WAN `ping` test `p`, and `ss -tulnp` listening sockets) |

## Installation

### Prerequisites

- **Rust** (1.75+) — Install via [rustup](https://rustup.rs/)
- **asusd** (`asusctl`) — ASUS Linux daemon ([asus-linux.org](https://asus-linux.org/))
- Optional CLI utilities detected automatically on `PATH`: `supergfxctl`, `wpctl`, `nmcli`, `bluetoothctl`, `tuned-adm`, `rfkill`, `upower`, `systemctl`, `brightnessctl`, `fastfetch`, `df`, `journalctl`, `ss`, `ip`, `ping`, `dnf`, `checkupdates`, `apt`, `flatpak`

### Build from Source

```bash
git clone https://github.com/lxrdxe7o/hachi.git
cd hachi

# Build release binary
cargo build --release

# Run
./target/release/hachi
```

## Keybindings

| Key | Action |
| --- | --- |
| `1` – `6` / `[` `]` | Switch tabs (Overview / Hardware / Media & Net / System / Processes / Toolbox) |
| `Tab` / `Shift+Tab` / `H` / `L` | Cycle panels within the current tab |
| `j` / `k` / `↑` / `↓` | Navigate options or scroll lists |
| `←` / `→` / `h` / `l` | Adjust sliders, volume, brightness, or curve points |
| `Enter` / `Space` | Confirm / Toggle / Edit |
| `:` or `Ctrl+P` | Open fuzzy Command Palette |
| `s` | Cycle Ambient FX (`Sakura` / `CyberRain` / `Embers` / `Off`) |
| `t` | Cycle Theme (`Ronin` / `Golden Hachi` / `Sakura Dusk` / `Emerald Matrix`) |
| `m` | Toggle Reduced Motion |
| `r` | Refresh all hardware & CLI backends |
| `a` / `b` (Overview Power) | Cycle AC / Battery auto-profiles |
| `o` (Overview Battery) | Enable One-Shot 100% charge |
| `c` / `p` / `e` (Overview Fan) | Switch CPU/GPU curve / Cycle preset / Toggle fan curves |
| `R` (Media & Net Wi-Fi) | Rescan Wi-Fi networks |
| `/` or `f` / `Del` (Processes) | Live filter (`!term` negates) / clear filter |
| `e` / `Space` / `A` (Processes) | Toggle Tree view / collapse branch / toggle subtree aggregation |
| `←` `→` / `r` / `c` / `M` / `u` (Processes) | Sort column / reverse / Per-Core CPU% / Mem% / Mine-only |
| `Enter` / `p` / `F` (Processes) | Toggle Detailed Inspector / Pause sampling / Follow PID |
| `t` / `K` / `s` / `n` (Processes) | Send SIGTERM / SIGKILL / Signal Picker / Nice & IONice editor |
| `Enter` / `u` / `p` (Toolbox) | Re-run `fastfetch` (Info panel) / Check package updates / LAN + WAN ping test |
| `e` (Toolbox Health) | Toggle journal filter (`errors` ↔ `warnings+errors`) |
| `j` / `k` / `PgUp` / `PgDn` / `g` / `G` (Toolbox) | Scroll focused panel list |
| `?` / `Esc` | Toggle Help / Cancel edit or close modal |
| `q` / `Ctrl+C` | Quit |

## Architecture

```
src/
├── main.rs              # 60 FPS tokio event loop, crossterm EventStream & panic-safe cleanup
├── app.rs               # Multi-tab state, spring animations, command palette & mouse/key handling
├── daemon.rs            # Pure-Rust D-Bus actor (xyz.ljones.Platform/Backlight & UPower KbdBacklight)
├── telemetry.rs         # Async /proc & /sys poller (CPU, per-core, mem, hwmon, battery, net)
├── processes.rs         # Pure-Rust /proc process scanner, tree/sort/filter engine & kill/renice/ionice actor
├── cli_tools.rs         # Async CLI integration actor (supergfxctl, wpctl, nmcli, bluetoothctl, tuned-adm, rfkill, systemctl)
├── toolbox.rs           # Async Toolbox diagnostics actor (fastfetch, df, journalctl, ss, ip, ping, dnf/pacman/apt/flatpak)
├── error.rs             # Typed application error definitions
├── tests.rs             # Unit, parser, and ratatui TestBackend render tests
└── ui/
    ├── mod.rs           # UI module exports
    ├── animation.rs     # Critically-damped springs, color interpolation & smooth fractional bars
    ├── theme.rs         # 4 switchable themes + thermal/profile semantic ramps
    ├── effects.rs       # TachyonFX shader pipeline & multi-mode ambient particle engine
    ├── header_art.rs    # Animated holographic HACHI banner & bee wing-flutter emblem
    ├── widgets.rs       # HeaderBar, PowerProfileSelector, BatteryKatana, FanCurveGraph, StatusBar, Toasts & Modals
    ├── views_hardware.rs    # Tab 2: Backlight, GPU, CPU/Tuned & Sensor Matrix
    ├── views_media_net.rs   # Tab 3: PipeWire Audio + EQ, Wi-Fi & Bluetooth/RFKill
    ├── views_system.rs      # Tab 4: Braille Telemetry Canvas, Sparklines, Services & CLI Matrix
    ├── views_processes.rs   # Tab 5: btop-grade Process Table, Tree, Inspector & Signal/Priority Modals
    └── views_toolbox.rs     # Tab 6: fastfetch System Info, Storage, systemd+journal Health & Net Diagnostics
```

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.

---
