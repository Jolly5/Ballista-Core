# Ballista Core

Official all-in-one core actions pack for **[Ballista](https://github.com/oparada1988/Ballista)** (`com_oparada_BallistaCore`).

## Included Actions (14)

- **Calendar** — Desktop Online Accounts & ICS agenda on keys and dials
- **Clock** — Digital & analog clock with 12/24h, date, and timezone support
- **Deck Control** — Page switching, profiles, brightness steps, and deck sleep/wake
- **Folder** — Nested folders with automatic Back navigation
- **Hotkey & Text** — Keyboard shortcuts, text typing, and 3-way rotary jog dials
- **Key Lights** — Multi-light Elgato Key Light control over LAN IP (power, brightness, Kelvin/RGB, presets, keys & dials)
- **Launcher** — Desktop app, URL, and file/folder launcher
- **Media** — Native MPRIS2 media playback & album art controls
- **Multi-Action** — Ordered action sequences & 2-state toggles
- **Run Command** — Shell/terminal execution with optional live stdout feedback
- **Soundboard** — Multi-format audio clip playback with fades & PipeWire routing
- **System Metrics** — Live CPU, RAM, Disk, Temp, GPU, and Uptime widgets
- **Timer & Pomodoro** — Dial countdown timer & Pomodoro widget
- **Volume Control** — PipeWire output/input/app volume, live VU meters, and 1×2 key sliders

## How It Works

All 14 actions are compiled directly into Ballista as a built-in fallback so every Stream Deck works immediately out of the box and offline. When a newer **Ballista Core** release is published to **Ballista Market**, clicking **Update** in **Ballista Store** downloads and hot-reloads this pack live — delivering new core actions and fixes without requiring a full Ballista app update.

## Building Locally

```bash
cargo test
./build-package.sh
```

## License

GPL-3.0-or-later — see [LICENSE](LICENSE).
