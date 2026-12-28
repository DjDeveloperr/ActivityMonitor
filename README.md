# Activity Monitor

A native macOS-style **Activity Monitor** for Linux written in Rust, built on [cupertino-kit](https://github.com/DjDeveloperr/cupertino-kit), [Rune](https://github.com/anomalyco/rune), and [libglass](https://github.com/DjDeveloperr/libglass).

## Features

- **Full-Height Liquid Glass Sidebar** — Unified macOS Sequoia/Tahoe navigation rail with live inline telemetry badges across **Monitor** (`Overview`, `Processes`, `Power & Thermals`) and **Performance** (every detected hardware device).
- **Overview** — Circular Apple-style gauge rings for **Processor** (stacked User + System arcs), **Memory**, and **Graphics**, paired with a unified live telemetry strip (Storage I/O, Network, Power Draw, Thermals) and an **Active Applications** list.
- **Processes** — Classic Activity Monitor process table with 5-tab view (**CPU**, **Memory**, **Energy**, **Disk**, **Network**), live filtering, scope toggle, 3-panel bottom telemetry dock with smooth vector oscilloscope graphs, **Process Inspector** (`Ctrl+I` / `Enter`), and safe **Quit / Force Quit** confirmation.
- **Performance (Per-Device Panes)** — Dedicated full-width oscilloscope panes for **CPU** (`Overall` and `Logical Cores` per-core matrix), **Memory**, **GPUs** (NVIDIA via `nvidia-smi` + AMD/Intel DRM via `/sys/class/drm`), **NVMe / SATA Storage**, and **Network Interfaces** (Ethernet, Wi-Fi, VPN/Tailscale).
- **Power & Thermals** — Subsystem power breakdown bar (RAPL CPU/DRAM, NVIDIA/AMD GPU power, hwmon rails, and laptop battery details), dual live power & thermal trend graphs, inset-grouped **Thermal Sensors** table, and **Cooling & Fan Control** for kernel-exposed PWM fan channels (direct sysfs write when writable, with `pkexec` escalation on explicit click).
- **240 Hz Hyprland Liquid Glass + Clean Fallback** — Publishes the full-height sidebar glass region directly to `libglass_hypr.so` on Hyprland and seamlessly adapts to sculpted opaque chrome elsewhere.

## Quick Start

```bash
./packaging/install.sh
```

Run with demo hardware & process telemetry:

```bash
activity-monitor --mock
```

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+1` … `Ctrl+4` | Switch between Overview, Processes, Performance, Power & Thermals |
| `Alt+1` … `Alt+5` | Switch Processes tabs (CPU, Memory, Energy, Disk, Network) |
| `Ctrl+F` or `/` | Focus process filter |
| `↑` / `↓` | Select process |
| `Ctrl+I` or `Enter` | Inspect selected process |
| `Ctrl+Backspace` / `Ctrl+Delete` | Quit / Force Quit selected process |
| `Ctrl+R` | Refresh telemetry now |
| `Esc` | Close sheet or clear filter |

## License

MIT — see [LICENSE](LICENSE).
