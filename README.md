# Notch

A minimalist dynamic notch for Windows 11. A thin line sits flush on the top edge of your screen; hover it and an island springs open with your clock, music, timers, reminders, clipboard history, calendar and PC controls. Native Rust + Slint: no Chromium, no WebView, no account required, and nothing running while it is closed.

![Home](docs/img/home.png)

## Pages

### Home

A customisable widget grid (4 columns, up to 3 rows, as many widgets as fit): clock, weather, next-up, music with synced lyrics, next event, timer, reminders, latest clip, battery, volume and brightness sliders, CPU/RAM, mini calendar, world clock, quick actions, unread mail and a free note. Tap the pencil at the top-right of the island to edit: drag tiles to move them, drag a corner to resize (every widget adapts to its size), pick a colour, remove, add from the catalogue, or reset to the default layout.

<p align="center"><img src="docs/img/home.png" alt="Home" width="720"></p>

<br>

### Music

Any app that talks to Windows media controls (Spotify, YouTube Music, browsers…): art, controls, seek, synced lyrics via LRCLIB.

<p align="center"><img src="docs/img/music.png" alt="Music" width="720"></p>

<br>

### Timer

Pomodoro with 25/5, 30/5 and custom presets you can save. The timer runs quietly in the background while the island is closed.

<p align="center"><img src="docs/img/timer.png" alt="Timer" width="720"></p>

<br>

### Reminders

Quick notes and to-dos. The bell opens the remind-in options right inside the field; toast + chime when due.

<p align="center"><img src="docs/img/reminders.png" alt="Reminders" width="720"></p>

<br>

### Clipboard

Masonry history of text, links, colours and images; pin, copy again. A Files tab holds files dropped on the island.

<p align="center"><img src="docs/img/clipboard.png" alt="Clipboard" width="720"></p>

<br>

### Agenda

Google Calendar (create, edit, delete) and an unread Gmail inbox. Bring your own Google OAuth client; tokens are encrypted with Windows DPAPI.

<p align="center"><img src="docs/img/agenda.png" alt="Agenda" width="720"></p>

<br>

### Controls

Volume, brightness (laptops), battery, live CPU / RAM / GPU / disk / network stats, dark mode, keep awake, Bluetooth and Wi-Fi toggles, screenshot, screen record, lock, Task Manager, empty bin, and up to six custom action buttons (any command or URL).

<p align="center"><img src="docs/img/controls.png" alt="Controls" width="720"></p>

<br>

### Settings

Behaviour, appearance (themes, display mode, position, size, radius, animation, font) and extras.

<p align="center"><img src="docs/img/settings.png" alt="Settings" width="720"></p>

<br>

### Onboarding

A short animated first-run tour.

<p align="center"><img src="docs/img/onboarding.png" alt="Onboarding" width="720"></p>

<br>

## Make it yours

- Themes: Dark, Light, Follow Windows, Midnight, Graphite, Sakura, Terminal and Custom (your own background and text colours), plus any accent colour (hex).
- Display mode: edge line, notch, floating island or hidden; left / centre / right placement, offset, top margin, width, corner radius, animation (spring, smooth, snappy, none) and speed, any installed font.
- Pages: turn any page on or off; Home tiles, clipboard columns, timer and reminder presets are all yours to change.
- Live activities in the closed notch: volume / brightness popup (optionally replacing the Windows one), charging and low-battery popup, now-playing bars, Bluetooth / Wi-Fi / USB events; scroll wheel switches pages.
- Languages: English and Português (Brasil).
- Hotkey: `Win+Alt+N` toggles the island. Tray icon: Settings, Welcome tour, Keep open (pins the island open), Pause, Quit.

## Install and build

Notch is Windows 11 only (x86_64). There are no prebuilt releases yet, so build it from source.

Requirements: [Rust](https://rustup.rs) (stable) and the Visual Studio Build Tools ("Desktop development with C++" workload).

```powershell
git clone https://github.com/OWNER/notch
cd notch
cargo build --release    # the first build is slow: Slint and the Windows crates are large
.\target\release\notch.exe
```

Run `cargo test` for the unit tests. For development `cargo run` builds faster and keeps a console window.

Data lives in `%APPDATA%\Notch` (settings, reminders, caches); clipboard history and the Google token are encrypted with DPAPI. Developer variables (`NOTCH_DATA_DIR`, `NOTCH_PAGE`, `NOTCH_PIN`, `NOTCH_DEMO`, `NOTCH_ALLOW_MULTI`) are listed in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Known limitations

- The binary is not code-signed, so SmartScreen may warn on first run.
- Settings fits each tab, up to about 700 px tall; on very short screens the bottom may be cut off.
- Brightness control works on laptop panels only; the battery widgets hide themselves on desktops.
- Music uses the Windows media session: apps that do not publish one do not show up. Lyrics come from LRCLIB.
- Google Calendar and Gmail need your own Google OAuth client (Desktop app type); Notch ships none.
- Memory is around 40 MB while closed (software renderer); see [docs/PRIVACY-AND-BATTERY.md](docs/PRIVACY-AND-BATTERY.md).
- Languages: English and Portuguese (Brazil). Only the primary monitor is used.

## Docs

- [Architecture](docs/ARCHITECTURE.md): modules, threads, window behaviour, developer variables.
- [Design system](docs/DESIGN-SYSTEM.md): tokens and shared components.
- [Privacy and battery](docs/PRIVACY-AND-BATTERY.md): what leaves your PC and what runs while closed.

## License

[MIT](LICENSE)

## Principles

1. Event-driven, never polling. Closed means asleep.
2. No Chromium. Small native binary.
3. No accounts by default; anything needing sign-in (Google) is opt-in.
4. Local-first. Only weather, lyrics lookups and (opt-in) Google calls touch the network. No telemetry.
