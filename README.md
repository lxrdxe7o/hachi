<div align="center">

<img src="assets/header.svg" width="800" alt="Hachi">

[Features](#features) • [Installation](#installation) • [Usage](#usage) • [Tabs](#tabs) • [Keybindings](#keybindings) • [Development](#development)

</div>

## Overview

**Hachi** is a 60 FPS terminal control center for ASUS laptops on Linux. It combines
direct D-Bus hardware integration, native `/proc` and `/sys` telemetry, and optional
system CLI tools in an animated six-tab Ratatui interface.

Hachi uses `asusd` and `UPower` for ASUS hardware state, `/proc` and `/sys` for live
system telemetry, and Tokio actors for non-blocking CLI operations. Optional tools are
detected at startup and missing integrations are reported instead of blocking the TUI.

## Features

- **ASUS hardware control** — power profiles, AC/battery auto-profile cycling, battery
  charge limits, one-shot 100% charging, CPU/GPU fan curves, display and keyboard
  backlight, and GPU mode selection.
- **Live system telemetry** — CPU, per-core usage, temperature, frequency, memory,
  swap, network throughput, fan RPM, battery, and hardware sensors.
- **Media and networking** — PipeWire or PulseAudio volume controls, Wi-Fi scanning
  and connection, Bluetooth power/device controls, and `rfkill` device management.
- **Process monitoring** — `/proc` process table, tree view, filtering, sorting,
  per-core CPU/memory columns, process inspection, signal selection, and nice/ionice
  editing.
- **System toolbox** — system information, disk usage, failed system services,
  journal errors/warnings, package updates, listening sockets, and LAN/WAN ping tests.
- **Animated terminal UI** — 60 FPS springs, smooth gauges, ambient particle modes,
  tachyonfx transitions, seven themes (`Ronin`, `Golden Hachi`, `Sakura Dusk`,
  `Emerald Matrix`, `Tokyo Night`, `Catppuccin Mocha`, `Kanagawa`), Nerd Font Studio
  with live terminal font switching & one-click installation from `ryanoasis/nerd-fonts`,
  Nerd/Unicode/ASCII glyph packs, header logo styles (`Cyber`, `Katana`, `Minimal`),
  Compact/Spacious density, reduced-motion mode, mouse support, and a fuzzy command
  palette.

## Installation

### Prerequisites

- Linux
- Stable Rust
- `asusd` / `asusctl` for ASUS hardware controls
- `supergfxctl` for GPU mode controls
- Terminal support for mouse input and alternate screen mode

The following tools are optional and detected automatically on `PATH`:

`pactl`, `wpctl`, `nmcli`, `bluetoothctl`, `tuned-adm`, `rfkill`, `upower`,
`systemctl`, `brightnessctl`, `fastfetch`, `df`, `journalctl`, `ss`, `ip`, `ping`,
`dnf`, `checkupdates`, `apt`, and `flatpak`.

Install Rust with [rustup](https://rustup.rs/) and ASUS Linux support from
[asus-linux.org](https://asus-linux.org/) before building.

### Build from Source

```bash
git clone https://github.com/lxrdxe7o/hachi.git
cd hachi
cargo build --release
./target/release/hachi
```

For a debug build:

```bash
cargo run
```

Hachi continues to run when optional integrations are unavailable. Some actions also
require the relevant daemon, D-Bus permission, or system service to be installed and
running.

## Usage

Launch Hachi from a terminal:

```bash
hachi
```

If you build without installing it, run `./target/release/hachi` or `cargo run`.

Press `?` for the in-app help popup, `:` or `Ctrl+P` for the command palette, and
`q` or `Ctrl+C` to quit.

## Tabs

| Tab | Key | Capabilities |
| --- | --- | --- |
| **Overview** | `1` | Power profiles, AC/battery auto-profiles, battery charge limiter and one-shot 100%, editable CPU/GPU fan curves, and live fan telemetry |
| **Hardware** | `2` | Display and keyboard backlight, GPU mode, CPU scaling, tuned profiles, and an `hwmon` sensor/fan matrix |
| **Media & Net** | `3` | PipeWire/PulseAudio deck, sink selection and mute, Wi-Fi radio and network manager, Bluetooth, and RFKill |
| **System** | `4` | Braille CPU/temperature plots, up to 24 per-core bars, memory/swap and network sparklines, systemd service monitor, CLI backend matrix, and inline Appearance & quick actions |
| **Processes** | `5` | Process table and tree, live filtering, sorting, CPU/memory modes, pause/follow controls, inspection graphs, signals, nice and ionice |
| **Toolbox** | `6` | Fastfetch/system information, disk usage, systemd health and journal filtering, package update sources, network routes, ping tests, and listening sockets |

## Keybindings

| Key | Action |
| --- | --- |
| `1`–`6` / `[` / `]` | Switch tabs |
| `Tab` / `Shift+Tab` / `H` / `L` | Cycle panels |
| `j` / `k` / `↑` / `↓` | Navigate or scroll |
| `←` / `→` / `h` / `l` | Adjust sliders or edit controls |
| `Enter` / `Space` | Confirm, toggle, or edit |
| `:` / `Ctrl+P` | Open command palette |
| `Ctrl+P` / `Ctrl+N` | Previous/next command-palette result |
| `f` | Open Nerd Font Studio (Tabs 1–4, 6) |
| `s` | Cycle ambient effect |
| `t` | Cycle color theme |
| `d` | Toggle Compact / Spacious layout density |
| `m` | Toggle reduced motion |
| `r` | Refresh hardware and CLI backends |
| `+` / `-` / `i` / `t` (Font Studio) | Adjust font size, install missing Nerd Font, or cycle terminal backend |
| `g` / `L` / `d` / `c` (Font Studio) | Cycle glyph pack, header logo style, density, or theme |
| `a` / `b` | Cycle AC/battery auto-profiles on Overview |
| `o` | Enable one-shot 100% charge on Overview |
| `c` / `p` / `e` | Switch fan curve target, cycle preset, or toggle fan curves |
| `R` | Rescan Wi-Fi networks |
| `/` or `f` | Filter processes |
| `Delete` | Clear process filter |
| `e` / `Space` / `A` | Toggle process tree, collapse a branch, or toggle subtree aggregation |
| `r` / `c` / `M` / `u` | Reverse sort, per-core CPU, memory percent, or mine-only filter |
| `p` / `F` / `Enter` | Pause sampling, follow PID, or inspect the selected process |
| `t` / `K` / `s` / `n` | Send SIGTERM, SIGKILL, open signal picker, or edit priority |
| `u` / `p` / `e` | Check updates, ping LAN/WAN, or toggle Toolbox health filtering |
| `?` / `Esc` | Toggle help or close/cancel the current modal |
| `q` / `Ctrl+C` | Quit |

## Architecture

```text
src/
├── main.rs              # Tokio event loop and terminal lifecycle
├── app.rs               # Application state, input handling, and rendering state
├── config.rs            # Persistent appearance preferences (~/.config/hachi/config.conf)
├── fonts.rs             # Nerd Font catalog, Fontconfig discovery, terminal config & installer actor
├── daemon.rs            # ASUS D-Bus and UPower hardware actor
├── telemetry.rs         # Async /proc and /sys telemetry poller
├── processes.rs         # /proc scanner, tree/filter/sort engine, signals and priority
├── cli_tools.rs         # Async CLI integration actor and tool availability
├── toolbox.rs           # System information and diagnostics actor
├── error.rs             # Typed application errors
├── tests.rs             # Unit, parser, and Ratatui TestBackend tests
└── ui/
    ├── animation.rs     # Springs and smooth rendering primitives
    ├── theme.rs         # 7 theme palettes, density modes, keycap/badge styles & backdrop dimming
    ├── icons.rs         # Unified Nerd / Unicode / ASCII glyph pack
    ├── effects.rs       # TachyonFX transitions and ambient particles
    ├── header_art.rs    # Animated Cyber / Katana / Minimal header artwork
    ├── font_modal.rs    # Interactive Nerd Font Studio & typography preview modal
    ├── widgets.rs       # Shared widgets, modals, header, tabs, and command palette
    ├── views_hardware.rs
    ├── views_media_net.rs
    ├── views_system.rs
    ├── views_processes.rs
    └── views_toolbox.rs
```

## Development

Run the test suite:

```bash
cargo test
```

Format and lint the project:

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
```

Contributions should preserve the actor-based architecture and keep CLI integrations
non-blocking. External commands should have a timeout and degrade cleanly when a tool
is absent or inaccessible.

<div align="center">

<img src="assets/footer.svg" width="800" alt="Made for ASUS ROG Linux users">

</div>

## License

Licensed under the MIT License. See [LICENSE](LICENSE).
