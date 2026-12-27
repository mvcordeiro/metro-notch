//! Weather via Open-Meteo (forecast + geocoding), fetched on a background thread.
//! No IP lookup: the user types a city. Last response cached in data_dir()/weather.json.
use crate::settings::data_dir;
use crate::shell::Shell;
use crate::{ForecastDay, MainWindow, WeatherState};
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::System::SystemInformation::GetLocalTime;

const STALE_SECS: u64 = 30 * 60;

#[derive(Serialize, Deserialize, Clone, Default)]
struct Cache {
    city: String,
    lat: f64,
    lon: f64,
    fahrenheit: bool,
    fetched: u64,
    updated: String, // "14:20" local
    has_data: bool,
    temp_c: f64,
    hi_c: f64,
    lo_c: f64,
    code: i32,
    is_day: bool,
    days: Vec<Day>, // next days (after today), for the tall tile
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Day {
    date: String, // "2026-12-11"
    code: i32,
    hi_c: f64,
    lo_c: f64,
}

/// Weekday (0 = Monday) of a "YYYY-MM-DD" date.
fn weekday_of(date: &str) -> Option<usize> {
    let mut it = date.split('-').map(|x| x.parse::<i32>().ok());
    let (y, m, d) = (it.next()??, it.next()??, it.next()??);
    let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    let sun0 = (y + y / 4 - y / 100 + y / 400 + t[(m - 1).clamp(0, 11) as usize] + d).rem_euclid(7);
    Some(((sun0 + 6) % 7) as usize)
}

thread_local! { static ST: RefCell<Cache> = RefCell::new(Cache::default()); }
pub fn coords() -> Option<(f64, f64)> {
    ST.with(|state| {
        let cache = state.borrow();
        (!cache.city.is_empty() && cache.lat.is_finite() && cache.lon.is_finite())
            .then_some((cache.lat, cache.lon))
    })
}

static BUSY: AtomicBool = AtomicBool::new(false);

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn path() -> std::path::PathBuf {
    data_dir().join("weather.json")
}

fn save(c: &Cache) {
    if let Ok(s) = serde_json::to_string(c) {
        let _ = std::fs::write(path(), s);
    }
}

fn describe(code: i32, day: bool) -> (&'static str, &'static str) {
    let (l, g) = describe_en(code, day);
    if !crate::settings::is_pt() {
        return (l, g);
    }
    let p = match l {
        "Clear sky" => "Céu limpo",
        "Mainly clear" => "Predomínio de sol",
        "Partly cloudy" => "Parcialmente nublado",
        "Overcast" => "Nublado",
        "Fog" => "Neblina",
        "Drizzle" => "Garoa",
        "Rain" => "Chuva",
        "Snow" => "Neve",
        "Showers" => "Pancadas de chuva",
        "Snow showers" => "Pancadas de neve",
        "Thunderstorm" => "Tempestade",
        _ => "Clima",
    };
    (p, g)
}

/// Re-render cached weather text after a language change.
pub fn rerender(ui: &MainWindow) {
    ST.with(|s| render(ui, &s.borrow()));
}

fn describe_en(code: i32, day: bool) -> (&'static str, &'static str) {
    match code {
        0 => ("Clear sky", if day { "☀" } else { "☾" }),
        1 => ("Mainly clear", if day { "☀" } else { "☾" }),
        2 => ("Partly cloudy", if day { "☀" } else { "☁" }),
        3 => ("Overcast", "☁"),
        45 | 48 => ("Fog", "≋"),
        51..=57 => ("Drizzle", "☂"),
        61..=67 => ("Rain", "☂"),
        71..=77 => ("Snow", "❄"),
        80..=82 => ("Showers", "☂"),
        85 | 86 => ("Snow showers", "❄"),
        95..=99 => ("Thunderstorm", "⚡"),
        _ => ("Weather", "☁"),
    }
}

fn fmt_temp(c: f64, f: bool) -> i32 {
    (if f { c * 9.0 / 5.0 + 32.0 } else { c }).round() as i32
}

fn render(ui: &MainWindow, c: &Cache) {
    let w = ui.global::<WeatherState>();
    w.set_city(c.city.clone().into());
    w.set_fahrenheit(c.fahrenheit);
    w.set_has_data(c.has_data);
    if c.has_data {
        let (label, glyph) = describe(c.code, c.is_day);
        w.set_temp_text(format!("{}°", fmt_temp(c.temp_c, c.fahrenheit)).into());
        w.set_label(label.into());
        w.set_glyph(glyph.into());
        w.set_code(c.code);
        w.set_is_day(c.is_day);
        w.set_hi_lo(
            format!(
                "{} {}°  {} {}°",
                crate::settings::t("H", "Máx"),
                fmt_temp(c.hi_c, c.fahrenheit),
                crate::settings::t("L", "Mín"),
                fmt_temp(c.lo_c, c.fahrenheit)
            )
            .into(),
        );
        w.set_updated_hint(
            format!(
                "{} {}",
                crate::settings::t("updated", "atualizado"),
                c.updated
            )
            .into(),
        );
        const EN: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        const PT: [&str; 7] = ["seg", "ter", "qua", "qui", "sex", "sáb", "dom"];
        let fc: Vec<ForecastDay> = c
            .days
            .iter()
            .take(5)
            .map(|d| ForecastDay {
                label: weekday_of(&d.date)
                    .map(|i| {
                        if crate::settings::is_pt() {
                            PT[i]
                        } else {
                            EN[i]
                        }
                    })
                    .unwrap_or("")
                    .into(),
                glyph: describe(d.code, true).1.into(),
                code: d.code,
                hi: format!("{}°", fmt_temp(d.hi_c, c.fahrenheit)).into(),
                lo: format!("{}°", fmt_temp(d.lo_c, c.fahrenheit)).into(),
            })
            .collect();
        w.set_forecast(slint::ModelRc::new(slint::VecModel::from(fc)));
    }
}

/// True when Windows Battery Saver is on: automatic refreshes are skipped.
pub(crate) fn battery_saver() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut p = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut p).is_ok() && p.SystemStatusFlag == 1 }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

fn get_json(a: &ureq::Agent, url: &str) -> Option<serde_json::Value> {
    a.get(url)
        .header("User-Agent", concat!("Notch/", env!("CARGO_PKG_VERSION")))
        .call()
        .ok()?
        .body_mut()
        .read_json()
        .ok()
}

fn fetch_forecast(lat: f64, lon: f64) -> Option<(f64, f64, f64, i32, bool, Vec<Day>)> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,weather_code,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=6"
    );
    let v = get_json(&agent(), &url)?;
    let cur = &v["current"];
    let d = &v["daily"];
    let days: Vec<Day> = (1..6)
        .filter_map(|i| {
            Some(Day {
                date: d["time"][i].as_str()?.to_string(),
                code: d["weather_code"][i].as_i64()? as i32,
                hi_c: d["temperature_2m_max"][i].as_f64()?,
                lo_c: d["temperature_2m_min"][i].as_f64()?,
            })
        })
        .collect();
    Some((
        cur["temperature_2m"].as_f64()?,
        v["daily"]["temperature_2m_max"][0].as_f64()?,
        v["daily"]["temperature_2m_min"][0].as_f64()?,
        cur["weather_code"].as_i64()? as i32,
        cur["is_day"].as_i64().unwrap_or(1) == 1,
        days,
    ))
}

fn url_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// Background fetch. `geocode` = Some(query) to resolve a new city first.
fn spawn(ui: &MainWindow, geocode: Option<String>) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let weak = ui.as_weak();
    if geocode.is_some() {
        let w = ui.global::<WeatherState>();
        w.set_searching(true);
        w.set_error("".into());
    }
    let base = ST.with(|s| s.borrow().clone());
    std::thread::spawn(move || {
        let mut c = base;
        let mut err = String::new();
        if let Some(q) = geocode {
            let url = format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=en&format=json", url_encode(q.trim()));
            match get_json(&agent(), &url) {
                None => err = crate::settings::t("Offline?", "Sem conexão?").into(),
                Some(v) => match v["results"][0].as_object() {
                    None => {
                        err = crate::settings::t("City not found", "Cidade não encontrada").into()
                    }
                    Some(r) => {
                        c.city = r
                            .get("name")
                            .and_then(|x| x.as_str())
                            .unwrap_or(&q)
                            .to_string();
                        c.lat = r.get("latitude").and_then(|x| x.as_f64()).unwrap_or(0.0);
                        c.lon = r.get("longitude").and_then(|x| x.as_f64()).unwrap_or(0.0);
                        c.has_data = false;
                    }
                },
            }
        }
        if err.is_empty() {
            match fetch_forecast(c.lat, c.lon) {
                Some((t, hi, lo, code, day, days)) => {
                    let lt = unsafe { GetLocalTime() };
                    c.temp_c = t;
                    c.hi_c = hi;
                    c.lo_c = lo;
                    c.code = code;
                    c.is_day = day;
                    c.days = days;
                    c.has_data = true;
                    c.fetched = now();
                    c.updated = format!("{:02}:{:02}", lt.wHour, lt.wMinute);
                    save(&c);
                }
                None => err = crate::settings::t("Offline", "Sem conexão").into(),
            }
        }
        BUSY.store(false, Ordering::SeqCst);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            let w = ui.global::<WeatherState>();
            w.set_searching(false);
            if err.is_empty() {
                // keep the user's unit choice made while fetching
                c.fahrenheit = ST.with(|s| s.borrow().fahrenheit);
                let previous_coords = coords();
                ST.with(|s| *s.borrow_mut() = c.clone());
                if coords() != previous_coords {
                    crate::appearance::reschedule_auto_theme();
                }
                w.set_error("".into());
                render(&ui, &c);
            } else if ST.with(|s| s.borrow().city.is_empty())
                || c.city != ST.with(|s| s.borrow().city.clone())
            {
                w.set_error(err.into());
            }
        });
    });
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let c: Cache = std::fs::read_to_string(path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    ST.with(|s| *s.borrow_mut() = c.clone());
    crate::appearance::reschedule_auto_theme();
    render(ui, &c);
    let w = ui.global::<WeatherState>();

    let weak = ui.as_weak();
    w.on_search_city(move |q| {
        if q.trim().is_empty() {
            return;
        }
        if let Some(ui) = weak.upgrade() {
            spawn(&ui, Some(q.to_string()));
        }
    });

    let weak = ui.as_weak();
    w.on_set_fahrenheit(move |f| {
        let Some(ui) = weak.upgrade() else { return };
        let c = ST.with(|s| {
            s.borrow_mut().fahrenheit = f;
            s.borrow().clone()
        });
        save(&c);
        render(&ui, &c);
    });

    let weak = ui.as_weak();
    w.on_refresh(move || {
        let Some(ui) = weak.upgrade() else { return };
        let (has_city, fetched) = ST.with(|s| (!s.borrow().city.is_empty(), s.borrow().fetched));
        if has_city && now().saturating_sub(fetched) >= STALE_SECS && !battery_saver() {
            spawn(&ui, None);
        }
    });

    let shell = shell.clone();
    w.on_focus_input(move |on| shell.set_text_focus(on));

    // startup refresh
    if !c.city.is_empty()
        && (now().saturating_sub(c.fetched) >= STALE_SECS || c.days.is_empty())
        && !battery_saver()
    {
        spawn(ui, None);
    }
}
