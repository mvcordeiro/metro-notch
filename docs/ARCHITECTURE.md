# Architecture

Notch is a single Rust binary: [Slint](https://slint.dev) (winit backend, femtovg GL renderer) for the UI and `windows-rs` for everything OS-related. No async runtime, no database, no webview.

## Layout

```
build.rs            compiles ui/main.slint with the bundled gettext translations from lang/
ui/*.slint          UI. One file per page, shared components in widgets*.slint, tokens in globals.slint
src/main.rs         creates the window, waits for its HWND, then calls every module's init()
src/shell.rs        island state machine: hover, open, close, pin, page navigation, window sizing
src/win.rs          Win32 helpers: styles, positioning, tray, hotkey, mouse tracking, fullscreen detection
src/settings.rs     settings.toml <-> Slint Settings/Theme/Nav globals, language helper t(en, pt)
src/appearance.rs   themes, display mode, placement geometry, fonts
src/prefs.rs        customisation persisted to prefs.json (tiles, presets, clipboard columns)
src/<page>.rs       one module per page: home, home_layout, music, timer, zones, reminders, shelf,
                    files, agenda (+ agenda_api, agenda_parse, agenda_time), controls, onboarding
src/hud.rs          closed-island live activities (volume, charging, now playing)
src/events.rs       closed-island system events (Bluetooth, Wi-Fi, USB)
src/weather.rs, lyrics.rs, sysinfo.rs   network and system data sources
```

Each page owns a Slint global (`*State`) holding its data and callbacks; the matching Rust module fills the global and implements the callbacks. Modules reach the shell only through `Shell` (`open`, `on_view_change`, `set_text_focus`).

## Threads and timers

- The UI thread runs the Slint event loop and sleeps when nothing animates.
- Worker threads exist only for work that blocks: the media-session worker (waits on a channel), and short-lived threads for weather, lyrics and calendar link downloads.
- Every repeating `slint::Timer` is started and stopped from `Shell::on_view_change`, so nothing repeats while the island is closed. Single-shot timers drive hover delays, the close delay and the next due reminder.

## Window

One borderless, per-pixel-alpha, topmost tool window with `WS_EX_NOACTIVATE`. The same window shows the closed line, the open island and the closed-island pills; the shell resizes and repositions it. It is hidden while another app is fullscreen. Focus is requested only while a text field is being edited, and the island does not close during that time.

## Data

Everything lives in `%APPDATA%\Notch` (or `NOTCH_DATA_DIR`): `settings.toml`, `prefs.json`, reminders, weather cache, the DPAPI-encrypted clipboard shelf, `calendars.json` (saved calendar links) and `ical-cache.json` (last downloaded ICS). See [PRIVACY-AND-BATTERY.md](PRIVACY-AND-BATTERY.md).

## Developer environment variables

| Variable | Effect |
| --- | --- |
| `NOTCH_DATA_DIR` | use another data directory |
| `NOTCH_ALLOW_MULTI=1` | skip the single-instance check |
| `NOTCH_PAGE=<n>` | open the island on page `n` at startup |
| `NOTCH_PIN=1` | keep the island open |
| `NOTCH_DEMO=1` | show a demo agenda (no calendar link or network needed) |

