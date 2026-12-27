use std::time::Duration;

use slint::{Timer, TimerMode};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM, WPARAM};
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

use crate::appearance::{Cfg, SCHEME_FIXED, SCHEME_SUN, SCHEME_SYSTEM};

thread_local! {
    static SWITCH: Timer = Timer::default();
}

const PERSONALIZE: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

fn sync_windows(light: bool) {
    let value = u32::from(light).to_le_bytes();
    let mut changed = false;
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PERSONALIZE,
            None,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return;
        }
        for name in [w!("AppsUseLightTheme"), w!("SystemUsesLightTheme")] {
            let mut saved = [0u8; 4];
            let mut len = saved.len() as u32;
            let result = RegGetValueW(
                key,
                None,
                name,
                RRF_RT_REG_DWORD,
                None,
                Some(saved.as_mut_ptr().cast()),
                Some(&mut len),
            );
            if (result != ERROR_SUCCESS || saved != value)
                && RegSetValueExW(key, name, None, REG_DWORD, Some(&value)) == ERROR_SUCCESS
            {
                changed = true;
            }
        }
        let _ = RegCloseKey(key);
        if changed {
            let _ = SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(w!("ImmersiveColorSet").as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                200,
                None,
            );
        }
    }
}

fn days_in_year(year: u16) -> i32 {
    if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
        366
    } else {
        365
    }
}

fn solar_minutes(
    day: i32,
    year_days: i32,
    lat: f64,
    lon: f64,
    utc_offset: i32,
) -> Option<(i32, i32)> {
    let phase = std::f64::consts::TAU * f64::from(day - 1) / f64::from(year_days);
    let (sin, cos) = phase.sin_cos();
    let (sin2, cos2) = (phase * 2.0).sin_cos();
    let (sin3, cos3) = (phase * 3.0).sin_cos();
    let equation =
        229.18 * (0.000075 + 0.001868 * cos - 0.032077 * sin - 0.014615 * cos2 - 0.040849 * sin2);
    let declination = 0.006918 - 0.399912 * cos + 0.070257 * sin - 0.006758 * cos2
        + 0.000907 * sin2
        - 0.002697 * cos3
        + 0.00148 * sin3;
    let latitude = lat.to_radians();
    let hour_cosine = (90.833_f64.to_radians().cos() - latitude.sin() * declination.sin())
        / (latitude.cos() * declination.cos());
    if !(-1.0..=1.0).contains(&hour_cosine) {
        return None;
    }
    let noon = 720.0 - 4.0 * lon - equation + f64::from(utc_offset);
    let daylight_half = 4.0 * hour_cosine.acos().to_degrees();
    let minute = |value: f64| (value.round() as i32).rem_euclid(1440);
    Some((minute(noon - daylight_half), minute(noon + daylight_half)))
}

pub fn mode(cfg: &Cfg) -> Option<(bool, Duration)> {
    if !matches!(cfg.scheme, SCHEME_SUN | SCHEME_FIXED) {
        return None;
    }
    let now = unsafe { GetLocalTime() };
    let minute = i32::from(now.wHour) * 60 + i32::from(now.wMinute);
    let mut year_days = days_in_year(now.wYear);
    let months = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let day = months[usize::from(now.wMonth.clamp(1, 12)) - 1]
        + i32::from(now.wDay)
        + i32::from(now.wMonth > 2 && year_days == 366);
    let mut zone = TIME_ZONE_INFORMATION::default();
    let zone_id = unsafe { GetTimeZoneInformation(&mut zone) };
    let offset = -(zone.Bias
        + match zone_id {
            1 => zone.StandardBias,
            2 => zone.DaylightBias,
            _ => 0,
        });
    let (lat, lon) = crate::weather::coords().unwrap_or((0.0, f64::from(offset) / 4.0));
    let schedule = |day, year_days| {
        if cfg.scheme == SCHEME_FIXED {
            let light = cfg.auto_light_min.clamp(0, 1439);
            let dark = cfg.auto_dark_min.clamp(0, 1439);
            (
                light,
                if light == dark {
                    (light + 720) % 1440
                } else {
                    dark
                },
            )
        } else {
            solar_minutes(day, year_days, lat, lon, offset).unwrap_or((390, 1110))
        }
    };
    let (light, dark) = schedule(day, year_days);
    let is_light = if light < dark {
        (light..dark).contains(&minute)
    } else {
        minute >= light || minute < dark
    };
    let target = if is_light { dark } else { light };
    let next = if target > minute {
        target
    } else {
        let tomorrow = if day == year_days {
            year_days = days_in_year(now.wYear + 1);
            1
        } else {
            day + 1
        };
        let (light, dark) = schedule(tomorrow, year_days);
        1440 + if is_light { dark } else { light }
    };
    let elapsed_ms = u64::from(now.wSecond) * 1000 + u64::from(now.wMilliseconds);
    Some((
        is_light,
        Duration::from_millis((next - minute) as u64 * 60_000 - elapsed_ms),
    ))
}

/// Schedule the next switch, and bring Windows along when asked to.
pub fn arm(cfg: &Cfg) {
    SWITCH.with(|timer| {
        timer.stop();
        if let Some((_, delay)) = mode(cfg) {
            timer.start(
                TimerMode::SingleShot,
                delay,
                crate::appearance::reschedule_auto_theme,
            );
        }
    });
    if cfg.sync_windows && !crate::wallpaper::is_sandbox() && cfg.scheme != SCHEME_SYSTEM {
        sync_windows(cfg.is_light());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sunrise_and_sunset_follow_location_and_timezone() {
        let (sunrise, sunset) = solar_minutes(80, 365, 0.0, 0.0, 0).unwrap();
        assert!((350..=380).contains(&sunrise));
        assert!((1070..=1100).contains(&sunset));
        assert_eq!(
            solar_minutes(80, 365, 0.0, -45.0, -180),
            Some((sunrise, sunset))
        );
        assert!(solar_minutes(172, 365, 89.0, 0.0, 0).is_none());
    }
}
