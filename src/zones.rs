//! Extra world clocks on the Timer page (up to three). Zones are Windows time-zone keys, so DST is handled by the OS.
use std::cell::RefCell;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetSystemTime;
use windows::Win32::System::Time::{SystemTimeToTzSpecificLocalTime, TIME_ZONE_INFORMATION};

use crate::{MainWindow, ZoneRow, ZonesState};

const BASE: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones";

thread_local! {
    static KEYS: RefCell<Vec<String>> = RefCell::new(Vec::new());
    static ALL: RefCell<Vec<(String, String)>> = RefCell::new(Vec::new());
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn path() -> std::path::PathBuf {
    crate::settings::data_dir().join("zones.json")
}

fn reg_string(key: HKEY, name: &str) -> Option<String> {
    let n = wide(name);
    let mut buf = [0u16; 256];
    let mut len = (buf.len() * 2) as u32;
    unsafe {
        let r = RegGetValueW(
            key,
            PCWSTR::null(),
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        );
        if r != ERROR_SUCCESS {
            return None;
        }
    }
    let n = (len as usize / 2).saturating_sub(1).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]))
}

/// Decode the registry `TZI` blob: three i32 biases followed by the standard and daylight SYSTEMTIMEs.
fn parse_tzi(raw: &[u8; 44]) -> TIME_ZONE_INFORMATION {
    let i = |o: usize| i32::from_le_bytes([raw[o], raw[o + 1], raw[o + 2], raw[o + 3]]);
    let w = |o: usize| u16::from_le_bytes([raw[o], raw[o + 1]]);
    let st = |o: usize| SYSTEMTIME {
        wYear: w(o),
        wMonth: w(o + 2),
        wDayOfWeek: w(o + 4),
        wDay: w(o + 6),
        wHour: w(o + 8),
        wMinute: w(o + 10),
        wSecond: w(o + 12),
        wMilliseconds: w(o + 14),
    };
    TIME_ZONE_INFORMATION {
        Bias: i(0),
        StandardBias: i(4),
        DaylightBias: i(8),
        StandardDate: st(12),
        DaylightDate: st(28),
        ..Default::default()
    }
}

fn tzi(key: &str) -> Option<(TIME_ZONE_INFORMATION, String)> {
    unsafe {
        let p = wide(&format!(r"{BASE}\{key}"));
        let mut h = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(p.as_ptr()),
            None,
            KEY_READ,
            &mut h,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        let disp = reg_string(h, "Display").unwrap_or_else(|| key.to_string());
        let mut raw = [0u8; 44];
        let mut len = 44u32;
        let n = wide("TZI");
        let r = RegGetValueW(
            h,
            PCWSTR::null(),
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(raw.as_mut_ptr() as *mut _),
            Some(&mut len),
        );
        let _ = RegCloseKey(h);
        if r != ERROR_SUCCESS || len < 44 {
            return None;
        }
        Some((parse_tzi(&raw), disp))
    }
}

fn all_zones() -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let p = wide(BASE);
        let mut h = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(p.as_ptr()),
            None,
            KEY_READ,
            &mut h,
        ) != ERROR_SUCCESS
        {
            return out;
        }
        let mut i = 0;
        loop {
            let mut name = [0u16; 128];
            let mut n = name.len() as u32;
            if RegEnumKeyExW(
                h,
                i,
                Some(windows::core::PWSTR(name.as_mut_ptr())),
                &mut n,
                None,
                None,
                None,
                None,
            ) != ERROR_SUCCESS
            {
                break;
            }
            let key = String::from_utf16_lossy(&name[..n as usize]);
            if let Some((_, disp)) = tzi(&key) {
                out.push((key, disp));
            }
            i += 1;
        }
        let _ = RegCloseKey(h);
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

fn label(disp: &str) -> String {
    // "(UTC-03:00) Brasilia" -> "Brasilia (UTC-03:00)"
    match disp.split_once(") ") {
        Some((o, n)) => format!("{n}  {o})"),
        None => disp.to_string(),
    }
}

fn row(key: &str) -> Option<ZoneRow> {
    let (t, disp) = tzi(key)?;
    let mut local = Default::default();
    unsafe {
        let utc = GetSystemTime();
        SystemTimeToTzSpecificLocalTime(Some(&t), &utc, &mut local).ok()?;
    }
    let name = disp
        .split_once(") ")
        .map(|x| x.1)
        .unwrap_or(&disp)
        .to_string();
    Some(ZoneRow {
        name: name.into(),
        time: crate::home::fmt_clock(local.wHour, local.wMinute).into(),
    })
}

/// Recompute the displayed times (called while the island is open).
pub fn refresh(ui: &MainWindow) {
    let rows: Vec<ZoneRow> = KEYS.with(|k| k.borrow().iter().filter_map(|k| row(k)).collect());
    let g = ui.global::<ZonesState>();
    g.set_items(ModelRc::new(VecModel::from(rows)));
}

fn save() {
    KEYS.with(|k| {
        if let Ok(s) = serde_json::to_string(&*k.borrow()) {
            let _ = std::fs::write(path(), s);
        }
    });
}

pub fn init(ui: &MainWindow) {
    let keys: Vec<String> = std::fs::read_to_string(path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    KEYS.with(|k| *k.borrow_mut() = keys.into_iter().take(3).collect());
    let g = ui.global::<ZonesState>();
    let w = ui.as_weak();
    g.on_open_picker(move || {
        // list is built lazily, only when the user opens the picker
        let all = ALL.with(|a| {
            if a.borrow().is_empty() {
                *a.borrow_mut() = all_zones();
            }
            a.borrow().clone()
        });
        if let Some(ui) = w.upgrade() {
            let names: Vec<SharedString> = all.iter().map(|(_, d)| label(d).into()).collect();
            ui.global::<ZonesState>()
                .set_choices(ModelRc::new(VecModel::from(names)));
        }
    });
    let w = ui.as_weak();
    g.on_add(move |i| {
        let key = ALL.with(|a| a.borrow().get(i as usize).map(|x| x.0.clone()));
        if let Some(key) = key {
            KEYS.with(|k| {
                let mut k = k.borrow_mut();
                if k.len() < 3 && !k.contains(&key) {
                    k.push(key);
                }
            });
            save();
            if let Some(ui) = w.upgrade() {
                refresh(&ui);
            }
        }
    });
    let w = ui.as_weak();
    g.on_remove(move |i| {
        KEYS.with(|k| {
            let mut k = k.borrow_mut();
            if (i as usize) < k.len() {
                k.remove(i as usize);
            }
        });
        save();
        if let Some(ui) = w.upgrade() {
            refresh(&ui);
        }
    });
    refresh(ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(bias: i32, sb: i32, db: i32, std_date: [u16; 8], dst_date: [u16; 8]) -> [u8; 44] {
        let mut b = [0u8; 44];
        b[0..4].copy_from_slice(&bias.to_le_bytes());
        b[4..8].copy_from_slice(&sb.to_le_bytes());
        b[8..12].copy_from_slice(&db.to_le_bytes());
        for (k, v) in std_date.iter().chain(dst_date.iter()).enumerate() {
            b[12 + k * 2..14 + k * 2].copy_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn tzi_decodes_biases_and_transition_dates() {
        // Pacific time: UTC-8 (bias +480), DST -60; November 1st Sunday 02:00, March 2nd Sunday 02:00.
        let t = parse_tzi(&blob(
            480,
            0,
            -60,
            [0, 11, 0, 1, 2, 0, 0, 0],
            [0, 3, 0, 2, 2, 0, 0, 0],
        ));
        assert_eq!((t.Bias, t.StandardBias, t.DaylightBias), (480, 0, -60));
        assert_eq!(
            (
                t.StandardDate.wMonth,
                t.StandardDate.wDay,
                t.StandardDate.wHour
            ),
            (11, 1, 2)
        );
        assert_eq!((t.DaylightDate.wMonth, t.DaylightDate.wDay), (3, 2));
    }

    #[test]
    fn tzi_handles_negative_bias_and_no_dst() {
        // Tokyo: UTC+9 means bias -540, no transitions.
        let t = parse_tzi(&blob(-540, 0, 0, [0; 8], [0; 8]));
        assert_eq!(t.Bias, -540);
        assert_eq!(t.StandardDate.wMonth, 0);
    }
}
