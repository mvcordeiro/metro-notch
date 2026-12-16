# Code Signing Policy

Free code signing is provided by [SignPath.io](https://signpath.io/), using a certificate by the [SignPath Foundation](https://signpath.org/).

## Team roles

- **Committers and reviewers**: Maintainers of `mvcordeiro/metro-notch` (`@mvcordeiro`).
- **Approvers**: `@mvcordeiro`.

## Signing process

- Only release artifacts built directly from tagged commits (`v*`) by GitHub Actions ([`.github/workflows/release.yml`](../.github/workflows/release.yml)) are submitted for signing.
- Signed artifacts (`notch.exe` and `MetroNotch-Setup.exe`) are published alongside `SHA256SUMS.txt` on [GitHub Releases](https://github.com/mvcordeiro/metro-notch/releases).

## Privacy policy

Metro Notch does not collect telemetry, analytics, or personal data. See [`docs/PRIVACY-AND-BATTERY.md`](PRIVACY-AND-BATTERY.md) for the complete list of network endpoints and local storage behavior.

## Setup checklist (repository maintainer)

1. Apply for free OSS code signing at https://signpath.org/ with this repository (`https://github.com/mvcordeiro/metro-notch`) and link to this policy file.
2. In SignPath, create project `metro-notch` and signing policy `release-signing` linked to `.github/workflows/release.yml`.
3. In GitHub repository **Settings → Secrets and variables → Actions**:
   - Secret: `SIGNPATH_API_TOKEN`
   - Variable: `SIGNPATH_ORGANIZATION_ID`
   - Optional variables (defaults shown): `SIGNPATH_PROJECT_SLUG` (`metro-notch`), `SIGNPATH_SIGNING_POLICY_SLUG` (`release-signing`).
4. Push a tag (`git tag v0.6.1 && git push origin v0.6.1`) to trigger a signed GitHub Release.
