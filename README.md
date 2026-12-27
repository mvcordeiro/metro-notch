# Notch

A small rail for Windows 11 that sits on any edge of your screen. Each ring is something you check often: AI agent quotas, music, time, weather, battery. Point at one for the details, click it for the full page, or press `Win+Alt+N`. Native Rust + Slint: no Chromium, no WebView, no accounts.

![The rail on all four edges, each with a bubble open](docs/img/rail.png)

| Home | Home, light |
|---|---|
| ![Home page](docs/img/home.png) | ![Home page in light mode](docs/img/home-light.png) |

| Agents | Agenda |
|---|---|
| ![Agents page](docs/img/agents.png) | ![Agenda page](docs/img/agenda.png) |

| Controls | Themes |
|---|---|
| ![Controls page](docs/img/controls.png) | ![Theme settings](docs/img/themes.png) |

## Highlights

- **Any edge:** Top, right, bottom or left. Pick it in Settings or drag the rail there. Choose its items, their order, size and labels, and whether it stays, shrinks to a line or hides.
- **Home (24 widgets, unlimited rows):** 4-column expandable grid (drag to move, resize, and tint) featuring Clock, Weather, Music with synced lyrics, Next up, **App Folders**, **Instant Calculator & Converter**, **Color Picker & Quick Snippets**, **GitHub PR / CI Pulse**, **Bluetooth Battery**, AI Agents, Agenda, Mini Calendar, World Clock, Reminders, Clipboard, System stats, and Notes.
- **Controls (Windows 11 style):** Quick toggles with inline **Wi-Fi** (networks & passwords) and **Bluetooth** (paired devices & battery) sub-panels, Night light, Live captions, Do not disturb, Airplane mode, **Keep awake**, **Always on top** (Win32 window pin), **Camera mirror**, native **Windows OCR** (copy text from screen), Screen record, Lock PC, Volume/Brightness sliders, Battery + Energy saver, live CPU/RAM/GPU/Disk/Network cards, and up to 6 custom actions.
- **AI Agents:** Tracks real-time 5h/7d quotas and local usage for **Antigravity**, **Codex**, **GitHub Copilot**, **Claude**, **OpenCode**, and **Gemini CLI**, plus detection for Aider, Cursor, and Windsurf. Claude's limits are read with the sign-in Claude Code saved on your PC; "Claude API" on the Agents page turns that off. Every installed one gets a ring on the rail: its quota when it has one, else its tokens or just its name.
- **Multi-day Agenda & Meetings:** 1d / 3d / 5d / 7d calendar view powered by up to 3 private read-only iCal links (Google, Outlook, iCloud) with recurring events, **VTODO** tasks, offline caching, and a **Meeting HUD** with one-click mic mute.
- **Music, Timer, Reminders & Clipboard:** Windows media session with LRCLIB synced lyrics; Pomodoro timer with synthesized WASAPI ambient sound (**Brown Noise & Soft Rain**); quick reminders with due chimes; masonry clipboard & file-drop shelf.
- **10 themes, light and dark:** Notch (built on Meta's Astryx design system), Windows 95 to 11, iOS 26 and iOS 6. Light and dark can follow Windows, the sun or fixed hours, and take the desktop wallpaper along: the pair that ships with Windows, or your own two images. English and Português (Brasil).
- **Private and light:** Event-driven native binary. Only cells on screen refresh, the busiest being a running timer. Clipboard history is encrypted at rest with **Windows DPAPI** and automatically skips passwords/secrets; Camera mirror and OCR run strictly on-demand in memory.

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
