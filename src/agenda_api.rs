//! Calendar link fetch (plain HTTPS GET of the URL the user pasted), local time zone helpers, opening URLs.
//! Everything here blocks: call from background threads only (except `open_url` and the time helpers).
use super::time::*;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------- local time zone ----------

/// UTC offset in seconds that applies at the given instant.
pub fn offset_at(utc: i64) -> i64 {
    let (days, rem) = (utc.div_euclid(86400), utc.rem_euclid(86400));
    let (y, m, d) = civil_from_days(days);
    let st = SYSTEMTIME {
        wYear: y as u16,
        wMonth: m as u16,
        wDayOfWeek: 0,
        wDay: d as u16,
        wHour: (rem / 3600) as u16,
        wMinute: (rem % 3600 / 60) as u16,
        wSecond: (rem % 60) as u16,
        wMilliseconds: 0,
    };
    let mut loc = SYSTEMTIME::default();
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &st, &mut loc) }.is_err() {
        return 0;
    }
    let ld = days_from_civil(loc.wYear as i64, loc.wMonth as i64, loc.wDay as i64);
    ld * 86400 + loc.wHour as i64 * 3600 + loc.wMinute as i64 * 60 + loc.wSecond as i64 - utc
}

/// Local wall-clock seconds (as if UTC) -> real unix seconds.
pub fn local_to_utc(local: i64) -> i64 {
    let guess = local - offset_at(local);
    local - offset_at(guess)
}

// ---------- calendar link ----------

fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// Host part of an http(s) URL (no port, no credentials).
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|x| x.1).unwrap_or(url);
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let auth = auth.rsplit('@').next().unwrap_or("");
    if auth.starts_with('[') {
        auth.split(']')
            .next()
            .map(|h| format!("{h}]"))
            .unwrap_or_default()
    } else {
        auth.split(':').next().unwrap_or("").to_string()
    }
}

/// Accept what people paste: `https://`, `webcal://` / `webcals://` (mapped to https). Plain `http://` only for
/// loopback (local testing). Everything else is rejected.
pub fn normalize_url(input: &str) -> Result<String, &'static str> {
    let s = input.trim();
    if s.is_empty() {
        return Err("empty");
    }
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("invalid");
    }
    let lower = s.to_ascii_lowercase();
    let url = if lower.starts_with("webcal://") {
        format!("https://{}", &s[9..])
    } else if lower.starts_with("webcals://") {
        format!("https://{}", &s[10..])
    } else if lower.starts_with("https://") {
        s.to_string()
    } else if lower.starts_with("http://") && is_loopback(&host_of(s).to_ascii_lowercase()) {
        s.to_string()
    } else {
        return Err("invalid");
    };
    if host_of(&url).is_empty() {
        return Err("invalid");
    }
    Ok(url)
}

fn agent() -> &'static ureq::Agent {
    static A: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    A.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .into()
    })
}

/// Download the ICS text. The error text is user-facing.
pub fn fetch_ics(url: &str) -> Result<String, String> {
    let off = || crate::settings::t("Offline", "Sem conexão").to_string();
    let mut r = agent()
        .get(url)
        .header("User-Agent", concat!("Notch/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "text/calendar, text/plain, */*")
        .call()
        .map_err(|e| match e {
            ureq::Error::Timeout(_)
            | ureq::Error::Io(_)
            | ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed => off(),
            other => other.to_string(),
        })?;
    let status = r.status().as_u16();
    if status != 200 {
        return Err(format!(
            "{} ({status})",
            crate::settings::t("Calendar link not reachable", "Link da agenda inacessível")
        ));
    }
    let text = r.body_mut().read_to_string().map_err(|_| off())?;
    if !text.contains("BEGIN:VCALENDAR") {
        return Err(crate::settings::t(
            "That link is not an iCal calendar",
            "Esse link não é uma agenda iCal",
        )
        .to_string());
    }
    Ok(text)
}

// ---------- browser ----------

/// Open an https URL with the default browser (no shell involved, so no quoting issues).
pub fn open_url(url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    let wide: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_normalisation() {
        assert_eq!(
            normalize_url("  webcal://p01-caldav.icloud.com/x.ics ").unwrap(),
            "https://p01-caldav.icloud.com/x.ics"
        );
        assert_eq!(normalize_url("WEBCALS://a.b/c").unwrap(), "https://a.b/c");
        assert_eq!(
            normalize_url("https://calendar.google.com/calendar/ical/x%40y/private-abc/basic.ics")
                .unwrap(),
            "https://calendar.google.com/calendar/ical/x%40y/private-abc/basic.ics"
        );
        assert_eq!(
            normalize_url("http://127.0.0.1:8000/t.ics").unwrap(),
            "http://127.0.0.1:8000/t.ics"
        );
        assert!(
            normalize_url("http://example.com/t.ics").is_err(),
            "plain http only for loopback"
        );
        assert!(normalize_url("file:///c:/x.ics").is_err());
        assert!(normalize_url("ftp://x").is_err());
        assert!(normalize_url("https://").is_err());
        assert!(normalize_url("https://a b").is_err());
        assert!(normalize_url("").is_err());
        assert_eq!(
            host_of("https://user@Cal.Example.com:8443/p?q"),
            "Cal.Example.com"
        );
    }
}
