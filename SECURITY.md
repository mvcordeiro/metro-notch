# Security Policy

## Reporting a vulnerability

Please do not report security vulnerabilities in public issues. Report them privately through a GitHub security advisory:

https://github.com/mvcordeiro/metro-notch/security/advisories/new

Include affected versions, reproduction steps, impact, and any relevant logs or screenshots. Remove credentials and personal data before sharing evidence.

We aim to acknowledge reports promptly, coordinate a fix, and credit reporters who wish to be acknowledged.

## Supported versions

Security fixes are provided for the latest release. Install updates from the official Notch releases and repository.

## Privacy guarantees

Notch is designed to keep app data and routine operation local:

- It uses no account, webview, cookies, telemetry, or hidden telemetry service.
- Clipboard capture can be paused and clears pinned-state appropriately; clipboard images are memory-only, and text that looks credential-like or is marked private by Windows is ignored.
- The clipboard shelf is protected with DPAPI for the current Windows user.
- Network requests are limited to explicit features such as weather, lyrics, and user-pasted calendar links. Notch does not upload clipboard contents or settings.
- Local settings and caches remain in `%APPDATA%\Notch` or `NOTCH_DATA_DIR`.
- The app writes no application log file and does not print clipboard text, city names, or track names.

These guarantees and their current limitations are documented in `docs/PRIVACY-AND-BATTERY.md`.
