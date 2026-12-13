# Notch

A minimalist dynamic notch for Windows 11. A thin line sits flush on the top edge of your screen; hover it (or press `Win+Alt+N`) and an island springs open with your widgets, controls, AI agent quotas, calendar, music, timer, reminders, and encrypted clipboard. Native Rust + Slint: no Chromium, no WebView, no accounts, and zero polling while closed.

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/img/home.png" alt="Home (Dark)" width="100%">
      <sub><b>Home (Dark)</b> — Expandable widget grid &amp; AI Agents</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/img/home-light.png" alt="Home (Light Mode)" width="100%">
      <sub><b>Light Mode</b> — Luminous tiles &amp; solar auto-theme</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/img/controls.png" alt="Controls (Windows 11 style)" width="100%">
      <sub><b>Controls</b> — Win11 toggles, Wi-Fi/BT panels, OCR &amp; live stats</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/img/agents.png" alt="AI Agents" width="100%">
      <sub><b>AI Agents</b> — Real-time 5h / 7d quotas &amp; local usage</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/img/agenda.png" alt="Multi-day Agenda" width="100%">
      <sub><b>Agenda</b> — Multi-day iCal schedule, recurring events &amp; VTODO</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/img/themes.png" alt="Themes (Catppuccin Mocha)" width="100%">
      <sub><b>24 Themes</b> — Catppuccin Mocha, macOS Aqua, Nothing OS, Chameleon &amp; more</sub>
    </td>
  </tr>
</table>

## Highlights

- **Home (24 widgets, unlimited rows):** 4-column expandable grid (drag to move, resize, and tint) featuring Clock, Weather, Music with synced lyrics, Next up, **App Folders**, **Instant Calculator & Converter**, **Color Picker & Quick Snippets**, **GitHub PR / CI Pulse**, **Bluetooth Battery**, AI Agents, Agenda, Mini Calendar, World Clock, Reminders, Clipboard, System stats, and Notes.
- **Controls (Windows 11 style):** Quick toggles with inline **Wi-Fi** (networks & passwords) and **Bluetooth** (paired devices & battery) sub-panels, Night light, Live captions, Do not disturb, Airplane mode, **Keep awake**, **Always on top** (Win32 window pin), **Camera mirror**, native **Windows OCR** (copy text from screen), Screen record, Lock PC, Volume/Brightness sliders, Battery + Energy saver, live CPU/RAM/GPU/Disk/Network cards, and up to 6 custom actions.
- **AI Agents:** Tracks real-time 5h/7d quotas and local usage for **Antigravity**, **Codex CLI**, **GitHub Copilot**, **Claude**, **OpenCode**, and **Aider**, plus CLI detection for Gemini CLI, Cursor, and Windsurf.
- **Multi-day Agenda & Meetings:** 1d / 3d / 5d / 7d calendar view powered by up to 3 private read-only iCal links (Google, Outlook, iCloud) with recurring events, **VTODO** tasks, offline caching, and a **Meeting HUD** with one-click mic mute.
- **Music, Timer, Reminders & Clipboard:** Windows media session with LRCLIB synced lyrics; Pomodoro timer with synthesized WASAPI ambient sound (**Brown Noise & Soft Rain**); quick reminders with due chimes; masonry clipboard & file-drop shelf.
- **24 Themes & Solar Auto Light/Dark:** Dark, Light, Follow Windows, Midnight, Graphite, Sakura, Terminal, Custom, Windows 95–11 eras, Liquid Glass, Nothing OS, macOS Aqua, **Chameleon (OKLCH)**, Y2K Chrome, iOS 6 Skeuo, Frutiger Metro, Catppuccin Mocha, and Tokyo Night — plus sunrise/sunset or scheduled **Auto Light/Dark Mode** (optionally synced with Windows) and English / Português (Brasil) UI.
- **Privacy & Zero Idle Polling:** Event-driven native binary (~40 MB RAM closed, no background polling). Clipboard history is encrypted at rest with **Windows DPAPI** and automatically skips passwords/secrets; Camera mirror and OCR run strictly on-demand in memory.

## Install & Develop

Windows 11 (x86_64) only.

- **Release installer:** Download `MetroNotch-Setup.exe` from Releases (per-user install into `%LOCALAPPDATA%\Programs\Metro Notch`, no admin required; `--install --quiet` for unattended install) or run the portable `notch.exe`.
- **Build & run from source:** Requires [Rust](https://rustup.rs) (stable) and Visual Studio Build Tools (*Desktop development with C++*).

```powershell
git clone https://github.com/OWNER/notch
cd notch
.\scripts\dev.ps1        # dev build & run (or: cargo run)
cargo build --release    # optimized release binary -> .\target\release\notch.exe
cargo test               # unit tests
```

User data lives in `%APPDATA%\Notch`. Note: unsigned release binaries may trigger SmartScreen on first run; brightness controls require a laptop panel; only the primary monitor is used.

## Docs & License

- [Architecture](docs/ARCHITECTURE.md) · [Design System](docs/DESIGN-SYSTEM.md) · [Privacy & Battery](docs/PRIVACY-AND-BATTERY.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [MIT License](LICENSE)
