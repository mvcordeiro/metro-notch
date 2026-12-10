//! Google OAuth (installed-app + PKCE + loopback), DPAPI token storage, Calendar and Gmail calls.
//! Everything here blocks: call from background threads only.
use super::parse::*;
use super::time::*;
use crate::settings::data_dir;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HLOCAL, LocalFree, SYSTEMTIME};
use windows::Win32::Security::Cryptography::{
    BCryptGenRandom, CryptProtectData, CryptUnprotectData, BCRYPT_USE_SYSTEM_PREFERRED_RNG, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};
use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const SCOPES: &str = "https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/gmail.modify";
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const CAL: &str = "https://www.googleapis.com/calendar/v3/calendars/primary/events";
const GMAIL: &str = "https://gmail.googleapis.com/gmail/v1/users/me/messages";

#[derive(Debug)]
pub enum ApiErr {
    /// Credentials/token rejected: user must connect again.
    Auth(String),
    /// Offline or any other failure; cached data stays valid.
    Net(String),
}

impl ApiErr {
    pub fn msg(&self) -> &str {
        match self {
            ApiErr::Auth(m) | ApiErr::Net(m) => m,
        }
    }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

// ---------- local time zone ----------

/// UTC offset in seconds that applies at the given instant.
pub fn offset_at(utc: i64) -> i64 {
    let (days, rem) = (utc.div_euclid(86400), utc.rem_euclid(86400));
    let (y, m, d) = civil_from_days(days);
    let st = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDayOfWeek: 0, wDay: d as u16, wHour: (rem / 3600) as u16, wMinute: (rem % 3600 / 60) as u16, wSecond: (rem % 60) as u16, wMilliseconds: 0 };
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

// ---------- credentials + token storage ----------

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Creds {
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub client_secret: String,
}

pub fn load_creds() -> Creds {
    std::fs::read_to_string(data_dir().join("google.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_creds(c: &Creds) {
    if let Ok(j) = serde_json::to_string_pretty(c) {
        let _ = std::fs::write(data_dir().join("google.json"), j);
    }
}

fn token_path() -> std::path::PathBuf {
    data_dir().join("google-token.bin")
}

fn blob(d: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: d.len() as u32, pbData: d.as_ptr() as *mut u8 }
}

fn take_blob(b: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    unsafe {
        let v = std::slice::from_raw_parts(b.pbData, b.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(b.pbData as *mut _)));
        v
    }
}

/// Encrypt for the current Windows user (DPAPI).
fn protect(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptProtectData(&blob(data), w!("Notch Google token"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.ok()?;
    Some(take_blob(out))
}

fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe { CryptUnprotectData(&blob(data), None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.ok()?;
    Some(take_blob(out))
}

fn load_refresh() -> Option<String> {
    let raw = std::fs::read(token_path()).ok()?;
    String::from_utf8(unprotect(&raw)?).ok().filter(|s| !s.is_empty())
}

fn save_refresh(t: &str) -> bool {
    protect(t.as_bytes()).is_some_and(|p| std::fs::write(token_path(), p).is_ok())
}

pub fn has_token() -> bool {
    load_refresh().is_some()
}

pub fn disconnect() {
    let _ = std::fs::remove_file(token_path());
    *TOKEN.lock().unwrap() = None;
}

// ---------- HTTP ----------

static TOKEN: Mutex<Option<(String, i64)>> = Mutex::new(None);

fn agent() -> &'static ureq::Agent {
    static A: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    A.get_or_init(|| ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).http_status_as_error(false).build().into())
}

fn net(e: ureq::Error) -> ApiErr {
    ApiErr::Net(match e {
        ureq::Error::Timeout(_) | ureq::Error::Io(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => crate::settings::t("Offline", "Sem conexão").to_string(),
        other => other.to_string(),
    })
}

fn read(mut r: ureq::http::Response<ureq::Body>) -> (u16, Value) {
    let status = r.status().as_u16();
    let text = r.body_mut().read_to_string().unwrap_or_default();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn send(method: &str, url: &str, token: Option<&str>, body: Option<&Value>) -> Result<(u16, Value), ApiErr> {
    let auth = token.map(|t| format!("Bearer {t}"));
    let a = agent();
    let r = match method {
        "GET" | "DELETE" => {
            let mut rq = if method == "GET" { a.get(url) } else { a.delete(url) };
            if let Some(h) = &auth {
                rq = rq.header("Authorization", h.as_str());
            }
            rq.call()
        }
        _ => {
            let mut rq = if method == "PATCH" { a.patch(url) } else { a.post(url) };
            if let Some(h) = &auth {
                rq = rq.header("Authorization", h.as_str());
            }
            rq.send_json(body.cloned().unwrap_or(json!({})))
        }
    };
    r.map(read).map_err(net)
}

fn form_post(url: &str, fields: &[(&str, &str)]) -> Result<(u16, Value), ApiErr> {
    agent().post(url).send_form(fields.iter().copied()).map(read).map_err(net)
}

fn store_access(v: &Value) -> Option<String> {
    let t = v["access_token"].as_str()?.to_string();
    *TOKEN.lock().unwrap() = Some((t.clone(), now() + v["expires_in"].as_i64().unwrap_or(3000)));
    Some(t)
}

fn access_token() -> Result<String, ApiErr> {
    if let Some((t, exp)) = TOKEN.lock().unwrap().clone() {
        if exp > now() + 60 {
            return Ok(t);
        }
    }
    let Some(rt) = load_refresh() else { return Err(ApiErr::Auth(crate::settings::t("Not connected", "Não conectado").into())) };
    let c = load_creds();
    let mut f = vec![("client_id", c.client_id.as_str()), ("refresh_token", rt.as_str()), ("grant_type", "refresh_token")];
    if !c.client_secret.is_empty() {
        f.push(("client_secret", c.client_secret.as_str()));
    }
    let (st, v) = form_post(TOKEN_URL, &f)?;
    if st == 200 {
        return store_access(&v).ok_or_else(|| ApiErr::Net("bad token response".into()));
    }
    let m = api_error(&v);
    if st == 400 || st == 401 {
        Err(ApiErr::Auth(m))
    } else {
        Err(ApiErr::Net(m))
    }
}

fn authed(method: &str, url: &str, body: Option<&Value>) -> Result<Value, ApiErr> {
    for attempt in 0..2 {
        let t = access_token()?;
        let (st, v) = send(method, url, Some(&t), body)?;
        if st == 401 && attempt == 0 {
            *TOKEN.lock().unwrap() = None;
            continue;
        }
        return match st {
            200..=299 => Ok(v),
            401 => Err(ApiErr::Auth(api_error(&v))),
            _ => Err(ApiErr::Net(api_error(&v))),
        };
    }
    unreachable!()
}

// ---------- Calendar ----------

#[derive(Clone, Debug)]
pub struct EventInput {
    pub title: String,
    pub all_day: bool,
    /// all_day: first day number; timed: unix seconds.
    pub start: i64,
    /// all_day: last day number (inclusive); timed: unix seconds.
    pub end: i64,
}

fn event_body(e: &EventInput) -> Value {
    if e.all_day {
        json!({"summary": e.title, "start": {"date": fmt_date(e.start), "dateTime": null}, "end": {"date": fmt_date(e.end + 1), "dateTime": null}})
    } else {
        let off = offset_at(e.start);
        json!({"summary": e.title, "start": {"dateTime": fmt_rfc3339(e.start, off), "date": null}, "end": {"dateTime": fmt_rfc3339(e.end, offset_at(e.end)), "date": null}})
    }
}

pub fn fetch_events() -> Result<Vec<Event>, ApiErr> {
    let n = now();
    let today = (n + offset_at(n)).div_euclid(86400);
    let (a, b) = (local_to_utc(today * 86400), local_to_utc((today + 8) * 86400));
    let url = format!(
        "{CAL}?singleEvents=true&orderBy=startTime&maxResults=40&timeMin={}&timeMax={}",
        url_encode(&fmt_rfc3339(a, 0)),
        url_encode(&fmt_rfc3339(b, 0))
    );
    Ok(parse_events(&authed("GET", &url, None)?))
}

pub fn create_event(e: &EventInput) -> Result<(), ApiErr> {
    authed("POST", CAL, Some(&event_body(e))).map(|_| ())
}

pub fn update_event(id: &str, e: &EventInput) -> Result<(), ApiErr> {
    authed("PATCH", &format!("{CAL}/{}", url_encode(id)), Some(&event_body(e))).map(|_| ())
}

pub fn delete_event(id: &str) -> Result<(), ApiErr> {
    authed("DELETE", &format!("{CAL}/{}", url_encode(id)), None).map(|_| ())
}

// ---------- Gmail ----------

pub fn fetch_mail() -> Result<Vec<Mail>, ApiErr> {
    let v = authed("GET", &format!("{GMAIL}?q={}&maxResults=10", url_encode("is:unread in:inbox")), None)?;
    let ids = parse_message_ids(&v);
    access_token()?; // refresh once before fanning out
    let results: Vec<Result<Option<Mail>, ApiErr>> = std::thread::scope(|sc| {
        let hs: Vec<_> = ids
            .iter()
            .map(|id| {
                sc.spawn(move || {
                    let url = format!("{GMAIL}/{}?format=metadata&metadataHeaders=From&metadataHeaders=Subject", url_encode(id));
                    authed("GET", &url, None).map(|v| parse_message(&v))
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap_or(Ok(None))).collect()
    });
    let mut out = vec![];
    for r in results {
        if let Some(m) = r? {
            out.push(m);
        }
    }
    out.sort_by(|a, b| b.ts.cmp(&a.ts));
    Ok(out)
}

pub fn mark_read(id: &str) -> Result<(), ApiErr> {
    authed("POST", &format!("{GMAIL}/{}/modify", url_encode(id)), Some(&json!({"removeLabelIds": ["UNREAD"]}))).map(|_| ())
}

// ---------- browser + OAuth ----------

/// Open an https URL with the default browser (no shell involved, so no quoting issues).
pub fn open_url(url: &str) {
    if !url.starts_with("https://") {
        return;
    }
    let wide: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut b = [0u8; N];
    unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_ok().then_some(b)
}

fn page(ok: bool) -> String {
    let (h, p) = if ok {
        (crate::settings::t("Notch is connected", "Notch conectado"), crate::settings::t("You can close this tab and return to the island.", "Você pode fechar esta aba e voltar à ilha."))
    } else {
        (crate::settings::t("Connection failed", "Falha na conexão"), crate::settings::t("Return to Notch and try again.", "Volte ao Notch e tente novamente."))
    };
    format!("<!doctype html><meta charset=utf-8><title>Notch</title><body style=\"margin:0;height:100vh;display:grid;place-items:center;background:#000;color:#fff;font-family:Segoe UI,sans-serif\"><div style=\"text-align:center\"><h2 style=\"font-weight:400\">{h}</h2><p style=\"opacity:.7\">{p}</p></div>")
}

fn respond(s: &mut std::net::TcpStream, ok: bool) {
    let body = page(ok);
    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
}

/// Full interactive sign-in. Stores the refresh token on success.
pub fn connect(client_id: &str, client_secret: &str, cancel: &AtomicBool) -> Result<(), ApiErr> {
    let (client_id, client_secret) = (client_id.trim(), client_secret.trim());
    if client_id.is_empty() {
        return Err(ApiErr::Net(crate::settings::t("Enter your client ID", "Informe o ID do cliente").into()));
    }
    save_creds(&Creds { client_id: client_id.into(), client_secret: client_secret.into() });
    let rnd = |e| ApiErr::Net(format!("random: {e}"));
    let verifier = b64url(&random_bytes::<64>().ok_or_else(|| rnd("rng"))?);
    let state = b64url(&random_bytes::<16>().ok_or_else(|| rnd("rng"))?);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| ApiErr::Net(e.to_string()))?;
    let port = listener.local_addr().map_err(|e| ApiErr::Net(e.to_string()))?.port();
    listener.set_nonblocking(true).map_err(|e| ApiErr::Net(e.to_string()))?;
    let redirect = format!("http://127.0.0.1:{port}");
    let url = format!(
        "{AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={}&code_challenge_method=S256&state={}&access_type=offline&prompt=consent",
        url_encode(client_id),
        url_encode(&redirect),
        url_encode(SCOPES),
        pkce_challenge(&verifier),
        state
    );
    open_url(&url);

    let deadline = now() + 180;
    let code = loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(ApiErr::Net(String::new()));
        }
        if now() > deadline {
            return Err(ApiErr::Net(crate::settings::t("Sign-in timed out", "Tempo de login esgotado").into()));
        }
        let mut s = match listener.accept() {
            Ok((s, _)) => s,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(120));
                continue;
            }
        };
        let _ = s.set_nonblocking(false);
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
        let mut buf = [0u8; 4096];
        let n = s.read(&mut buf).unwrap_or(0);
        let text = String::from_utf8_lossy(&buf[..n]);
        match parse_callback(text.lines().next().unwrap_or("")) {
            Callback::Code { code, state: st } if st == state => {
                respond(&mut s, true);
                break code;
            }
            Callback::Denied(e) => {
                respond(&mut s, false);
                return Err(ApiErr::Net(e));
            }
            _ => {
                let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        }
    };

    let mut f = vec![
        ("code", code.as_str()),
        ("client_id", client_id),
        ("redirect_uri", redirect.as_str()),
        ("grant_type", "authorization_code"),
        ("code_verifier", verifier.as_str()),
    ];
    if !client_secret.is_empty() {
        f.push(("client_secret", client_secret));
    }
    let (st, v) = form_post(TOKEN_URL, &f)?;
    if st != 200 {
        return Err(ApiErr::Net(api_error(&v)));
    }
    let Some(rt) = v["refresh_token"].as_str() else {
        return Err(ApiErr::Net(crate::settings::t("Google returned no refresh token", "O Google não retornou token de atualização").into()));
    };
    if !save_refresh(rt) {
        return Err(ApiErr::Net(crate::settings::t("Could not store the token securely", "Não foi possível guardar o token com segurança").into()));
    }
    store_access(&v);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip() {
        let p = protect(b"refresh-token-123").unwrap();
        assert_ne!(p, b"refresh-token-123");
        assert_eq!(unprotect(&p).unwrap(), b"refresh-token-123");
    }

    #[test]
    fn timezone_helpers_are_consistent() {
        let n = 1_800_000_000;
        let off = offset_at(n);
        assert!(off.abs() <= 14 * 3600);
        assert_eq!(local_to_utc(n + off), n);
    }

    #[test]
    fn event_bodies() {
        let b = event_body(&EventInput { title: "X".into(), all_day: true, start: days_from_civil(2026, 12, 9), end: days_from_civil(2026, 12, 9) });
        assert_eq!(b["start"]["date"], "2026-12-09");
        assert_eq!(b["end"]["date"], "2026-12-10");
        assert!(b["start"]["dateTime"].is_null());
    }
}
