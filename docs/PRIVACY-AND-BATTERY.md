# Battery and privacy

Audit of what the app keeps, what it sends, and what runs while the island is closed.

## Battery

Measured on the release build (`opt-level=s`, fat LTO, `panic=abort`, stripped), 30 s windows, `Get-Process` CPU time, `NOTCH_DATA_DIR` temp, nothing playing, no timer.

| State | Result |
| --- | --- |
| Closed (idle line), 150 s, release build | 625 ms CPU in total, 0.42 % of one core (0.03 % of a 16-thread CPU), a few short bursts of about 60 ms |
| Working set, closed (after start-up settles) | about 40 MB (software renderer) |

Measured on a busy dev machine with other builds running; per-thread sampling shows the CPU in sporadic short bursts (foreground-window and device events), none from timers. A quiet-machine run on battery is still needed. Open-island and running-timer samples could not be driven reliably by synthetic cursor moves.

Found and fixed:
- `music.rs`: a 250 ms repeating timer ran for the whole process lifetime, even closed. Now it exists only while the island is open on Home or Music **and** something is playing (stopped on pause, close, page change).
- `agenda.rs`: the 2 s network-gate ticker ran for the whole process lifetime; it is now started and stopped from `on_view_change` like the others.
- `timer.rs` (local clock, 15 s) and `reminders.rs` (relative text, 15 s) kept repeating timers that woke the event loop while closed. Both are now started on open and stopped on close through `Shell::on_view_change`.
- `home.rs` clock is already a single-shot timer re-armed only while open.
- The 1 Hz timer tick runs only while a timer is running (unchanged); reminders arm one single-shot for the earliest due item (capped at 1 h).
- No Slint animation repeats (`iteration-count` / `animation-tick` are not used); all `animate` blocks are one-shot transitions, so a resting window requests no frames.
- Weather: automatic refreshes (startup and on open, at most every 30 min) are skipped while Windows Battery Saver is on. Manual city search still works.
- Threads: the music worker blocks on a channel; lyrics and weather threads are spawned per request and exit. No polling threads.

Memory:
- The clipboard shelf kept every full-size image (up to 16 MP, 64 MB each, 200 items). Now images are capped at 8 MP each and about 48 MB total in RAM; the oldest unpinned images are evicted first. Images are never written to disk.
- Trimming the working set (`SetProcessWorkingSetSize`) was tried and reverted: it dropped the working set to about 5 MB but raised idle CPU (page faults) and coincided with a crash on close. The remaining footprint is mostly the GL context and font data.
- `win.rs`: `SetWindowPos` and `ShowWindow` are skipped when geometry or visibility is unchanged, so foreground and settings broadcasts do not cause redundant window updates.

## Privacy

- **Camera mirror** starts only from the Camera button and stops when you leave the panel. Preview frames are processed in memory and never saved or sent.
- **Screen OCR** captures the chosen monitor in memory after an explicit action. Windows OCR processes the selected region locally. Notch copies the extracted text to the clipboard and marks it excluded from the Notch shelf, Windows clipboard history and cloud clipboard.
- **Wi-Fi** passes passwords for new networks to Windows WLAN in a temporary profile. Notch creates no profile file or password log.
- **Meetings** use foreground window titles and already-cached Agenda data. The active-call clock runs only while a meeting window is detected. The microphone action changes the default communications input mute state without recording audio.

- **Clipboard shelf at rest**: `shelf.json` is now a DPAPI blob (`CryptProtectData`, current Windows user only, no key stored by the app). A legacy plaintext file is read once and rewritten encrypted. If encryption fails nothing is written.
- **Secrets are not stored**: text that looks like a credential (private key blocks, `sk-`, `ghp_`, `AKIA`, JWT `eyJ`, `xox`, long single-token strings mixing digits and letters) is ignored on capture and dropped on load. Content flagged by password managers (`ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory=0`) was already ignored.
- **Pause** stops capture entirely (checked before the clipboard is opened). **Clear** removes all unpinned items; whenever the list becomes empty the file is deleted. Images are never persisted.
- **Network**, all HTTPS, no cookies, no telemetry, `User-Agent: Notch/<version>` everywhere:
  - GitHub Releases (`api.github.com/repos/mvcordeiro/metro-notch/releases/latest`): checked at most once every 12 hours on startup (skipped while Battery Saver is on) or when you click "Check for updates" in Settings. Downloads `MetroNotch-Setup.exe` from `github.com/mvcordeiro/metro-notch/releases/download/` only when you click Install, and verifies its SHA-256 digest when provided.
  - Open-Meteo geocoding: only the city text the user typed. Open-Meteo forecast: latitude and longitude, only when a city is set and data is older than 30 min.
  - LRCLIB: track title, artist and duration of the current media session, only when the track changes.
  - Calendar link: a plain GET of exactly the URL the user pasted (https; `webcal://` is mapped to https), only while the island is open on Home or Agenda and the last copy is older than 15 minutes, or on the Refresh button. No account, token or cookie; the link itself is stored in `calendars.json` and the last ICS in `ical-cache.json` (plaintext; Google's secret address works as a password, so treat that folder as private).
  - The Gmail tile only opens https://mail.google.com in the default browser; Notch makes no request to Gmail.
  - Nothing else leaves the machine.
- **Logging**: the app writes no log files. The only `eprintln!` (language selection error) was removed; no city, clipboard text or track name is printed anywhere.
- Local files in `%APPDATA%\Notch` (or `NOTCH_DATA_DIR`): `settings.toml`, weather cache (city, coordinates, temperatures) and reminders are plaintext JSON/TOML by design; they contain only what the user typed into those pages.

## Not done / follow-ups

- Working set is far above the 25 MB budget; needs a renderer-level fix (software renderer or releasing the GL surface while closed).
- Measure open-island and timer states on battery with WPR per section 5.
- Lyrics lookup cannot yet be switched off in Settings.
- Per-app clipboard ignore list is not implemented.
