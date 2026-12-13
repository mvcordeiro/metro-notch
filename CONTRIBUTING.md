# Contributing to Notch

Thank you for helping improve Notch. Please keep changes focused and follow the existing Rust, Slint, design, privacy, and battery conventions.

## Prerequisites

- Windows 11
- Stable Rust from [rustup.rs](https://rustup.rs)
- Visual Studio Build Tools with the **Desktop development with C++** workload

## Run locally

```powershell
cargo run
```

For a build-and-run loop that watches source changes:

```powershell
.\scripts\dev.ps1
```

Useful developer environment variables are documented in `docs/ARCHITECTURE.md`.

## Project structure

- `src/`: Rust application modules, system integration, and state/callback logic.
- `ui/`: Slint layouts, themes, globals, pages, and shared components.
- `lang/`: English and Portuguese (Brasil) translations.
- `docs/`: architecture, design system, and privacy/battery documentation.

## Design and behavior rules

- Use the shared tokens and components in `ui/globals.slint` and `ui/widgets*.slint`; do not hard-code ad hoc spacing, colors, font sizes, radii, durations, or easing in pages.
- Do not introduce truncation in tabs or tab labels. Layout tabs with `fit-content` where appropriate and preserve complete text.
- Keep the closed/resting UI idle: do not add polling, repeating timers, or event-loop wakeups while the island is closed.
- Start repeating timers only for active open views or work that is genuinely running, and stop them when the view closes or the work ends.
- Match existing motion and reduced-motion behavior.

Before opening a pull request:

```powershell
cargo fmt --check
cargo check --all-targets
cargo test
```

## Pull requests

1. Create a focused branch and keep unrelated changes out.
2. Add or update tests for behavior changes.
3. Include screenshots or recordings for user-interface changes.
4. Verify both English and Portuguese (Brasil) text.
5. Review `docs/PRIVACY-AND-BATTERY.md`; update it if a change affects stored data, network traffic, polling, or battery use.
6. Open the PR against `main` and complete the pull request checklist.
