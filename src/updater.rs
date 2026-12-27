//! Automatic update checker and installer using GitHub Releases.
//! Respects docs/PRIVACY-AND-BATTERY.md: no background polling while closed,
//! HTTPS only, skipped on Battery Saver, short-lived worker thread per request.
use std::cell::RefCell;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, Weak};

use crate::settings::{data_dir, t};
use crate::win::NO_WINDOW;
use crate::{MainWindow, Settings};

const RELEASE_API: &str = "https://api.github.com/repos/mvcordeiro/metro-notch/releases/latest";
const DOWNLOAD_PREFIX: &str = "https://github.com/mvcordeiro/metro-notch/releases/download/";
const ASSET_NAME: &str = "MetroNotch-Setup.exe";
const USER_AGENT: &str = concat!("Notch/", env!("CARGO_PKG_VERSION"));
const CHECK_INTERVAL_SECS: u64 = 12 * 3600;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub url: String,
    pub sha256: Option<String>,
}

thread_local! {
    static AVAILABLE: RefCell<Option<UpdateInfo>> = const { RefCell::new(None) };
    static BUSY: RefCell<bool> = const { RefCell::new(false) };
}

fn stamp_path() -> PathBuf {
    data_dir().join("update-check.txt")
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn checked_recently() -> bool {
    let Ok(raw) = std::fs::read_to_string(stamp_path()) else {
        return false;
    };
    let Ok(ts) = raw.trim().parse::<u64>() else {
        return false;
    };
    now_secs().saturating_sub(ts) < CHECK_INTERVAL_SECS
}

fn record_check() {
    let _ = std::fs::write(stamp_path(), now_secs().to_string());
}

fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let s = s.split(['-', '+']).next()?;
    let mut parts = s.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

fn fetch_latest() -> Result<Option<UpdateInfo>, String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .new_agent();
    let mut resp = agent
        .get(RELEASE_API)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|_| {
            t(
                "Could not check for updates",
                "Não foi possível buscar atualizações",
            )
            .to_string()
        })?;
    let val: serde_json::Value = resp
        .body_mut()
        .read_json()
        .map_err(|_| t("Invalid release data", "Dados de versão inválidos").to_string())?;
    let tag = val.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
    if !is_newer(tag, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let assets = val
        .get("assets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "no assets".to_string())?;
    for a in assets {
        let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let url = a
            .get("browser_download_url")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if name.eq_ignore_ascii_case(ASSET_NAME) && url.starts_with(DOWNLOAD_PREFIX) {
            let sha256 = a
                .get("digest")
                .and_then(|v| v.as_str())
                .and_then(|d| d.strip_prefix("sha256:"))
                .map(|h| h.to_ascii_lowercase());
            return Ok(Some(UpdateInfo {
                version: tag.trim_start_matches(['v', 'V']).to_string(),
                url: url.to_string(),
                sha256,
            }));
        }
    }
    Ok(None)
}

fn set_status(ui: &MainWindow, status: &str, version: &str, busy: bool) {
    let s = ui.global::<Settings>();
    s.set_update_status(status.into());
    s.set_update_version(version.into());
    s.set_update_busy(busy);
}

pub fn check(ui: Weak<MainWindow>, manual: bool) {
    if BUSY.with(|b| *b.borrow()) {
        return;
    }
    if !manual && (crate::weather::battery_saver() || checked_recently()) {
        return;
    }
    BUSY.with(|b| *b.borrow_mut() = true);
    if manual {
        if let Some(w) = ui.upgrade() {
            set_status(&w, t("Checking...", "Verificando..."), "", true);
        }
    }
    std::thread::spawn(move || {
        let res = fetch_latest();
        record_check();
        let _ = slint::invoke_from_event_loop(move || {
            BUSY.with(|b| *b.borrow_mut() = false);
            let Some(w) = ui.upgrade() else { return };
            match res {
                Ok(Some(info)) => {
                    let ver = info.version.clone();
                    AVAILABLE.with(|a| *a.borrow_mut() = Some(info));
                    let msg = if crate::settings::is_pt() {
                        format!("v{ver} disponível")
                    } else {
                        format!("v{ver} available")
                    };
                    set_status(&w, &msg, &ver, false);
                }
                Ok(None) => {
                    AVAILABLE.with(|a| *a.borrow_mut() = None);
                    if manual {
                        set_status(&w, t("Up to date", "Atualizado"), "", false);
                    } else {
                        set_status(&w, "", "", false);
                    }
                }
                Err(e) => {
                    if manual {
                        set_status(&w, &e, "", false);
                    } else {
                        set_status(&w, "", "", false);
                    }
                }
            }
        });
    });
}

fn download_and_launch(info: &UpdateInfo) -> Result<(), String> {
    if !info.url.starts_with(DOWNLOAD_PREFIX) {
        return Err("Untrusted download URL".into());
    }
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .new_agent();
    let mut resp = agent
        .get(&info.url)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|_| t("Download failed", "Falha ao baixar").to_string())?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|_| t("Download failed", "Falha ao baixar").to_string())?;
    if let Some(expected) = &info.sha256 {
        let actual = sha256_hex(&bytes);
        if &actual != expected {
            return Err(t("Checksum mismatch", "Verificação de integridade falhou").to_string());
        }
    }
    let safe_ver: String = info
        .version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.')
        .collect();
    let tmp = std::env::temp_dir().join(format!("MetroNotch-Setup-{safe_ver}.exe"));
    std::fs::write(&tmp, &bytes).map_err(|_| {
        t(
            "Could not save installer",
            "Não foi possível salvar o instalador",
        )
        .to_string()
    })?;
    Command::new(&tmp)
        .args(["--install", "--quiet"])
        .creation_flags(NO_WINDOW)
        .spawn()
        .map_err(|_| {
            t(
                "Could not start installer",
                "Não foi possível iniciar o instalador",
            )
            .to_string()
        })?;
    Ok(())
}

pub fn install_available(ui: Weak<MainWindow>) {
    if BUSY.with(|b| *b.borrow()) {
        return;
    }
    let Some(info) = AVAILABLE.with(|a| a.borrow().clone()) else {
        check(ui, true);
        return;
    };
    BUSY.with(|b| *b.borrow_mut() = true);
    if let Some(w) = ui.upgrade() {
        set_status(
            &w,
            t("Downloading update...", "Baixando atualização..."),
            &info.version,
            true,
        );
    }
    std::thread::spawn(move || {
        let res = download_and_launch(&info);
        let _ = slint::invoke_from_event_loop(move || {
            BUSY.with(|b| *b.borrow_mut() = false);
            let Some(w) = ui.upgrade() else { return };
            match res {
                Ok(()) => set_status(&w, t("Installing...", "Instalando..."), &info.version, true),
                Err(e) => set_status(&w, &e, &info.version, false),
            }
        });
    });
}

pub fn init(ui: &MainWindow) {
    let s = ui.global::<Settings>();
    {
        let w = ui.as_weak();
        s.on_check_update(move || check(w.clone(), true));
    }
    {
        let w = ui.as_weak();
        s.on_install_update(move || install_available(w.clone()));
    }
    // One-shot startup check (skipped on Battery Saver or if checked in the last 12h).
    check(ui.as_weak(), false);
}

/// Minimal FIPS 180-4 SHA-256 for verifying downloaded release assets without extra crates.
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut buf = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    buf.extend_from_slice(data);
    buf.push(0x80);
    while (buf.len() % 64) != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in buf.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison() {
        assert!(is_newer("v0.7.0", "0.6.0"));
        assert!(is_newer("0.6.1", "0.6.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("v0.6.0", "0.6.0"));
        assert!(!is_newer("v0.5.9", "0.6.0"));
        assert!(!is_newer("invalid", "0.6.0"));
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
