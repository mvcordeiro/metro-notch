# Architecture

Notch is a single Rust binary: [Slint](https://slint.dev) (winit backend, software renderer) for the UI and `windows-rs` for everything OS-related. No async runtime, no database, no webview.

## Layout

```
build.rs            compiles ui/main.slint with the bundled gettext translations from lang/
ui/*.slint          UI. One file per page, shared components in widgets*.slint, tokens in globals.slint
src/main.rs         creates the window, waits for its HWND, then calls every module's init()
src/dock.rs         pure geometry: where the rail, cells, bubble, panel and message go for any edge (unit tested)
src/rail.rs         the cells: catalog, rings, hover bubbles, quick actions, and the timers behind visible cells
src/shell.rs        window state machine: hover, open, close, pin, dragging the rail, window region
src/win.rs          Win32 helpers: styles, positioning, tray, hotkey, mouse tracking, fullscreen detection
src/settings.rs     settings.toml <-> Slint Settings/Theme/Nav globals, language helper t(en, pt)
src/appearance.rs   themes, light and dark, accent, fonts
src/auto_theme.rs   light / dark by Windows, the sun or fixed hours
src/wallpaper.rs    desktop wallpaper that follows light and dark
src/prefs.rs        customisation persisted to prefs.json (tiles, presets, clipboard columns)
src/<page>.rs       one module per page: home, home_layout, music, timer, zones, reminders, shelf,
                    files, agenda (+ agenda_api, agenda_parse, agenda_time), controls, onboarding
src/hud.rs          messages beside the rail (volume, brightness, charging)
src/events.rs       messages for devices (Bluetooth, Wi-Fi, USB)
src/weather.rs, lyrics.rs, sysinfo.rs   network and system data sources
```

Each page owns a Slint global (`*State`) holding its data and callbacks; the matching Rust module fills the global and implements the callbacks. Modules reach the shell only through `Shell` (`open`, `on_view_change`, `set_text_focus`).

## How it is organised

The rail is the navigation. Each cell is one thing worth checking (music, time, an agent's quota). Pointing at a cell shows a bubble with its details, clicking it opens its page in a panel beside the rail, and clicking it again closes the panel. `RailView`, `GlanceView`, `Panel` and `ToastView` in `ui/main.slint` are the only things drawn in the window.

`dock.rs` takes the window size, the edge and the cell count, and returns rectangles. Every edge uses the same code along two axes, so nothing else has to know which edge is in use.

## Threads and timers

- The UI thread runs the Slint event loop and sleeps when nothing animates.
- Worker threads exist only for work that blocks: the media-session worker (waits on a channel), and short-lived threads for weather, lyrics and calendar link downloads.
- Every repeating `slint::Timer` is started and stopped from `Shell::on_view_change`, so pages repeat nothing while closed. The rail has its own timers in `rail::sync_timers`, which run only while the matching cell is on screen (see PRIVACY-AND-BATTERY.md). Single-shot timers drive hover delays, the close delay and the next due reminder.

## Window

One borderless, per-pixel-alpha, topmost tool window with `WS_EX_NOACTIVATE`. It spans the length of the docked edge and keeps its size. A window region limits it to the rail, bubble, panel and message that are showing, so clicks anywhere else reach the app underneath. The region grows at once and shrinks after the closing animation. The window is hidden while another app is fullscreen. Focus is requested only while a text field is being edited, and the panel does not close during that time.

## Data

Everything lives in `%APPDATA%\Notch` (or `NOTCH_DATA_DIR`): `settings.toml`, `wallpaper.toml` (the wallpaper to give back) and `wallpapers/` (copies of picked images), `prefs.json`, reminders, weather cache, the DPAPI-encrypted clipboard shelf, `calendars.json` (saved calendar links) and `ical-cache.json` (last downloaded ICS). See [PRIVACY-AND-BATTERY.md](PRIVACY-AND-BATTERY.md).

## Developer environment variables

| Variable | Effect |
| --- | --- |
| `NOTCH_DATA_DIR` | use another data directory |
| `NOTCH_ALLOW_MULTI=1` | skip the single-instance check |
| `NOTCH_PAGE=<n>` | open page `n` at startup |
| `NOTCH_PIN=1` | keep the panel open |
| `NOTCH_DEMO=1` | show a demo agenda (no calendar link or network needed) |
| `NOTCH_SHOTS=<file>` | debug builds: save a PNG of every state listed in the file, then quit (see `src/shots.rs`) |
