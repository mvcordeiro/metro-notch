//! Instant Calculator & Unit / Currency / Timezone Converter widget.
//! Evaluates expressions live as the user types; Enter copies the result to the clipboard.
//! Currency rates use a built-in fallback table refreshed lazily (12h cache TTL) over HTTPS only when queried.
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Timer, TimerMode};

use crate::shell::Shell;
use crate::{CalcState, MainWindow};

const FX_TTL_SECS: u64 = 12 * 3600;

#[derive(Clone, Debug, PartialEq)]
pub enum CalcKind {
    Math,
    Unit,
    Currency,
    Timezone,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalcResult {
    pub value: String,
    pub detail: String,
    pub kind: CalcKind,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CurrencyRates {
    pub updated_at: u64,
    /// Units of currency per 1 USD.
    pub rates: HashMap<String, f64>,
}

impl Default for CurrencyRates {
    fn default() -> Self {
        let pairs: [(&str, f64); 16] = [
            ("USD", 1.0),
            ("BRL", 5.80),
            ("EUR", 0.92),
            ("GBP", 0.79),
            ("JPY", 154.0),
            ("CAD", 1.39),
            ("AUD", 1.54),
            ("CHF", 0.88),
            ("CNY", 7.24),
            ("MXN", 20.10),
            ("ARS", 1010.0),
            ("CLP", 970.0),
            ("INR", 84.5),
            ("KRW", 1400.0),
            ("BTC", 0.000011),
            ("ETH", 0.00031),
        ];
        Self {
            updated_at: 0,
            rates: pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        }
    }
}

impl CurrencyRates {
    fn is_stale(&self) -> bool {
        let now = now_unix();
        self.updated_at == 0 || now.saturating_sub(self.updated_at) > FX_TTL_SECS
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn fx_cache_path() -> std::path::PathBuf {
    crate::settings::data_dir().join("fx_cache.json")
}

fn load_rates() -> CurrencyRates {
    let mut base = CurrencyRates::default();
    if let Ok(raw) = std::fs::read_to_string(fx_cache_path()) {
        if let Ok(saved) = serde_json::from_str::<CurrencyRates>(&raw) {
            base.updated_at = saved.updated_at;
            for (k, v) in saved.rates {
                if v.is_finite() && v > 0.0 {
                    base.rates.insert(k, v);
                }
            }
        }
    }
    base
}

fn save_rates(r: &CurrencyRates) {
    if let Ok(json) = serde_json::to_string(r) {
        let _ = std::fs::write(fx_cache_path(), json);
    }
}

fn fetch_rates_online() -> Option<CurrencyRates> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .user_agent(concat!("Notch/", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent();
    let mut resp = agent
        .get("https://open.er-api.com/v6/latest/USD")
        .call()
        .ok()?;
    let val: serde_json::Value = resp.body_mut().read_json().ok()?;
    let map = val.get("rates")?.as_object()?;
    let mut rates = CurrencyRates::default().rates;
    for (k, v) in map {
        if let Some(n) = v.as_f64() {
            if n.is_finite() && n > 0.0 {
                rates.insert(k.to_uppercase(), n);
            }
        }
    }
    Some(CurrencyRates {
        updated_at: now_unix(),
        rates,
    })
}

/// Local UTC offset in minutes (e.g. BRT = -180, CET = +60).
pub fn local_utc_offset_minutes() -> i32 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut tzi = TIME_ZONE_INFORMATION::default();
    let mode = unsafe { GetTimeZoneInformation(&mut tzi) };
    // Windows Bias is UTC = local + bias, so local offset = -(Bias + extraBias)
    let extra = match mode {
        2 => tzi.DaylightBias,
        1 => tzi.StandardBias,
        _ => 0,
    };
    -(tzi.Bias + extra)
}

pub fn format_number(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        return format!("{}", v.round() as i64);
    }
    let s = if v.abs() >= 100.0 {
        format!("{:.2}", v)
    } else if v.abs() >= 1.0 {
        format!("{:.4}", v)
    } else {
        format!("{:.6}", v)
    };
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

// ---- Main dispatcher ------------------------------------------------------------------------

pub fn eval(input: &str, rates: &CurrencyRates, local_offset_min: i32) -> Option<CalcResult> {
    let q = input.trim();
    if q.is_empty() {
        return None;
    }
    if let Some(tz) = try_timezone(q, local_offset_min) {
        return Some(tz);
    }
    if let Some(cur) = try_currency(q, rates) {
        return Some(cur);
    }
    if let Some(u) = try_unit(q) {
        return Some(u);
    }
    try_math(q)
}

// ---- Timezone converter ---------------------------------------------------------------------

fn tz_offset_minutes(code: &str, local_offset_min: i32) -> Option<(i32, String)> {
    let up = code.trim().to_uppercase();
    if up == "LOCAL" || up == "HERE" || up == "AQUI" {
        return Some((local_offset_min, format_utc_label(local_offset_min)));
    }
    if let Some(rest) = up.strip_prefix("UTC").or_else(|| up.strip_prefix("GMT")) {
        if rest.is_empty() {
            return Some((0, up));
        }
        let sign = if rest.starts_with('+') {
            1
        } else if rest.starts_with('-') {
            -1
        } else {
            return None;
        };
        let body = &rest[1..];
        let (h, m) = if let Some((hs, ms)) = body.split_once(':') {
            (hs.parse::<i32>().ok()?, ms.parse::<i32>().ok()?)
        } else {
            (body.parse::<i32>().ok()?, 0)
        };
        if h > 14 || m >= 60 {
            return None;
        }
        return Some((sign * (h * 60 + m), up));
    }
    let off = match up.as_str() {
        "BRT" | "ART" | "UYT" => -180,
        "BRST" => -120,
        "EST" | "COT" | "PET" => -300,
        "EDT" | "AST" | "CLT" => -240,
        "CST" => -360,
        "CDT" => -300,
        "MST" => -420,
        "MDT" => -360,
        "PST" => -480,
        "PDT" => -420,
        "AKST" => -540,
        "HST" => -600,
        "WET" => 0,
        "WEST" | "BST" | "IST_IE" => 60,
        "CET" => 60,
        "CEST" => 120,
        "EET" => 120,
        "EEST" | "MSK" | "TRT" => 180,
        "GST" => 240,
        "IST" => 330,
        "SGT" | "HKT" | "AWST" | "PHT" => 480,
        "JST" | "KST" => 540,
        "AEST" => 600,
        "AEDT" => 660,
        "NZST" => 720,
        "NZDT" => 780,
        _ => return None,
    };
    Some((off, up))
}

fn format_utc_label(off_min: i32) -> String {
    if off_min == 0 {
        return "UTC".into();
    }
    let sign = if off_min >= 0 { '+' } else { '-' };
    let abs = off_min.abs();
    let h = abs / 60;
    let m = abs % 60;
    if m == 0 {
        format!("UTC{sign}{h}")
    } else {
        format!("UTC{sign}{h}:{m:02}")
    }
}

fn parse_clock_token(tok: &str) -> Option<(i32, i32)> {
    let t = tok.trim().to_lowercase();
    let (body, ampm) = if let Some(b) = t.strip_suffix("am") {
        (b, Some(false))
    } else if let Some(b) = t.strip_suffix("pm") {
        (b, Some(true))
    } else {
        (t.as_str(), None)
    };
    let (mut h, m) = if let Some((hs, ms)) = body.split_once(':') {
        (hs.parse::<i32>().ok()?, ms.parse::<i32>().ok()?)
    } else if ampm.is_some() {
        (body.parse::<i32>().ok()?, 0)
    } else {
        return None;
    };
    if m < 0 || m >= 60 {
        return None;
    }
    match ampm {
        Some(false) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            if h == 12 {
                h = 0;
            }
        }
        Some(true) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            if h != 12 {
                h += 12;
            }
        }
        None => {
            if !(0..=23).contains(&h) {
                return None;
            }
        }
    }
    Some((h, m))
}

fn try_timezone(q: &str, local_offset_min: i32) -> Option<CalcResult> {
    let parts: Vec<&str> = q.split_whitespace().collect();
    if parts.len() < 2 || parts.len() > 5 {
        return None;
    }
    // Support "14:00 PST", "3 pm PST", "09:30 UTC to BRT", "3pm EST in CET"
    let (h, m, next_idx) = if let Some((h, m)) = parse_clock_token(parts[0]) {
        (h, m, 1)
    } else if parts.len() >= 3
        && (parts[1].eq_ignore_ascii_case("am") || parts[1].eq_ignore_ascii_case("pm"))
    {
        let joined = format!("{}{}", parts[0], parts[1]);
        let (h, m) = parse_clock_token(&joined)?;
        (h, m, 2)
    } else {
        return None;
    };

    let src_tok = *parts.get(next_idx)?;
    let (src_off, src_label) = tz_offset_minutes(src_tok, local_offset_min)?;

    let (dst_off, dst_label) = if next_idx + 1 == parts.len() {
        (local_offset_min, format_utc_label(local_offset_min))
    } else if next_idx + 3 == parts.len() && is_conv_sep(parts[next_idx + 1]) {
        tz_offset_minutes(parts[next_idx + 2], local_offset_min)?
    } else if next_idx + 2 == parts.len() && parts[next_idx + 1].starts_with("->") {
        let rest = parts[next_idx + 1].trim_start_matches("->");
        tz_offset_minutes(rest, local_offset_min)?
    } else {
        return None;
    };

    let total = h * 60 + m - src_off + dst_off;
    let day_shift = total.div_euclid(1440);
    let mod_min = total.rem_euclid(1440);
    let dh = mod_min / 60;
    let dm = mod_min % 60;
    let suffix = match day_shift {
        1 => " (+1d)",
        -1 => " (-1d)",
        _ => "",
    };
    let value = format!("{dh:02}:{dm:02} {dst_label}{suffix}");
    let detail = format!("{h:02}:{m:02} {src_label} → {dst_label}");
    Some(CalcResult {
        value,
        detail,
        kind: CalcKind::Timezone,
    })
}

fn is_conv_sep(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "to" | "in" | "->" | "=>" | "em" | "para"
    )
}

// ---- Currency converter ---------------------------------------------------------------------

fn normalize_currency(tok: &str) -> Option<&'static str> {
    match tok.trim().to_uppercase().as_str() {
        "USD" | "$" | "US$" | "DOLLAR" | "DOLLARS" | "DOLAR" | "DOLARES" => Some("USD"),
        "BRL" | "R$" | "REAL" | "REAIS" => Some("BRL"),
        "EUR" | "€" | "EURO" | "EUROS" => Some("EUR"),
        "GBP" | "£" | "POUND" | "POUNDS" => Some("GBP"),
        "JPY" | "¥" | "YEN" => Some("JPY"),
        "CAD" => Some("CAD"),
        "AUD" => Some("AUD"),
        "CHF" => Some("CHF"),
        "CNY" | "RMB" => Some("CNY"),
        "MXN" => Some("MXN"),
        "ARS" => Some("ARS"),
        "CLP" => Some("CLP"),
        "INR" | "₹" => Some("INR"),
        "KRW" | "₩" => Some("KRW"),
        "BTC" => Some("BTC"),
        "ETH" => Some("ETH"),
        _ => None,
    }
}

fn split_num_and_unit(tok: &str) -> Option<(f64, String)> {
    let t = tok.trim();
    if t.is_empty() {
        return None;
    }
    // Prefix currency symbols: $120, R$200, €50, £30, ¥1000
    for pref in ["R$", "US$", "$", "€", "£", "¥", "₹", "₩"] {
        if let Some(rest) = t.strip_prefix(pref) {
            if let Ok(n) = rest.replace(',', ".").parse::<f64>() {
                return Some((n, pref.to_string()));
            }
        }
    }
    // Suffix unit: 24px, 10km, 30c, 120usd
    let mut split_at = 0;
    for (idx, ch) in t.char_indices() {
        if ch.is_ascii_digit() || ch == '.' || ch == ',' || (idx == 0 && (ch == '-' || ch == '+')) {
            split_at = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if split_at == 0 || split_at == t.len() {
        return None;
    }
    let num = t[..split_at].replace(',', ".").parse::<f64>().ok()?;
    let unit = t[split_at..].trim().to_string();
    Some((num, unit))
}

fn parse_conversion_triple(q: &str) -> Option<(f64, String, String)> {
    let parts: Vec<&str> = q.split_whitespace().collect();
    if parts.len() == 3 && is_conv_sep(parts[1]) {
        // e.g. "24px to rem", "$120 to brl", "30c to f"
        let (val, src) = split_num_and_unit(parts[0])?;
        return Some((val, src, parts[2].to_string()));
    }
    if parts.len() == 4 && is_conv_sep(parts[2]) {
        // e.g. "120 usd to brl", "24 px to rem", "R$ 200 to usd"
        if let Ok(val) = parts[0].replace(',', ".").parse::<f64>() {
            return Some((val, parts[1].to_string(), parts[3].to_string()));
        }
        if let Ok(val) = parts[1].replace(',', ".").parse::<f64>() {
            return Some((val, parts[0].to_string(), parts[3].to_string()));
        }
    }
    None
}

fn try_currency(q: &str, rates: &CurrencyRates) -> Option<CalcResult> {
    let (amount, src_raw, dst_raw) = parse_conversion_triple(q)?;
    let src = normalize_currency(&src_raw)?;
    let dst = normalize_currency(&dst_raw)?;
    let r_src = *rates.rates.get(src)?;
    let r_dst = *rates.rates.get(dst)?;
    if r_src <= 0.0 || r_dst <= 0.0 {
        return None;
    }
    let out = amount / r_src * r_dst;
    let formatted = if dst == "BTC" || dst == "ETH" {
        format!("{:.6} {dst}", out)
    } else if dst == "JPY" || dst == "KRW" {
        format!("{:.0} {dst}", out)
    } else {
        format!("{:.2} {dst}", out)
    };
    let detail = format!("{} {src} → {dst}", format_number(amount));
    Some(CalcResult {
        value: formatted,
        detail,
        kind: CalcKind::Currency,
    })
}

// ---- Unit converter -------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Dim {
    Length,
    Mass,
    Css,
    Volume,
    Data,
    Speed,
    Time,
    Angle,
}

fn unit_info(u: &str) -> Option<(Dim, f64, &'static str)> {
    match u.trim().to_ascii_lowercase().as_str() {
        // Length (base: meter)
        "mm" | "millimeter" | "millimeters" => Some((Dim::Length, 0.001, "mm")),
        "cm" | "centimeter" | "centimeters" => Some((Dim::Length, 0.01, "cm")),
        "m" | "meter" | "meters" | "metro" | "metros" => Some((Dim::Length, 1.0, "m")),
        "km" | "kilometer" | "kilometers" => Some((Dim::Length, 1000.0, "km")),
        "in" | "inch" | "inches" | "pol" => Some((Dim::Length, 0.0254, "in")),
        "ft" | "foot" | "feet" => Some((Dim::Length, 0.3048, "ft")),
        "yd" | "yard" | "yards" => Some((Dim::Length, 0.9144, "yd")),
        "mi" | "mile" | "miles" | "milha" | "milhas" => Some((Dim::Length, 1609.344, "mi")),
        // Mass (base: gram)
        "mg" => Some((Dim::Mass, 0.001, "mg")),
        "g" | "gram" | "grams" => Some((Dim::Mass, 1.0, "g")),
        "kg" | "kilogram" | "kilograms" | "kilo" | "kilos" => Some((Dim::Mass, 1000.0, "kg")),
        "oz" | "ounce" | "ounces" => Some((Dim::Mass, 28.349_523_125, "oz")),
        "lb" | "lbs" | "pound" | "pounds" => Some((Dim::Mass, 453.592_37, "lb")),
        "t" | "ton" | "tons" | "tonne" => Some((Dim::Mass, 1_000_000.0, "t")),
        // CSS (base: px)
        "px" => Some((Dim::Css, 1.0, "px")),
        "rem" => Some((Dim::Css, 16.0, "rem")),
        "em" => Some((Dim::Css, 16.0, "em")),
        "pt" => Some((Dim::Css, 4.0 / 3.0, "pt")),
        // Volume (base: ml)
        "ml" => Some((Dim::Volume, 1.0, "mL")),
        "l" | "liter" | "liters" | "litro" | "litros" => Some((Dim::Volume, 1000.0, "L")),
        "cup" | "cups" => Some((Dim::Volume, 236.588_236_5, "cup")),
        "floz" => Some((Dim::Volume, 29.573_529_562_5, "fl oz")),
        "gal" | "gallon" | "gallons" => Some((Dim::Volume, 3785.411_784, "gal")),
        // Data (base: byte, IEC 1024)
        "b" | "byte" | "bytes" => Some((Dim::Data, 1.0, "B")),
        "kb" => Some((Dim::Data, 1024.0, "KB")),
        "mb" => Some((Dim::Data, 1024.0 * 1024.0, "MB")),
        "gb" => Some((Dim::Data, 1024.0 * 1024.0 * 1024.0, "GB")),
        "tb" => Some((Dim::Data, 1024.0 * 1024.0 * 1024.0 * 1024.0, "TB")),
        // Speed (base: m/s)
        "ms" | "m/s" => Some((Dim::Speed, 1.0, "m/s")),
        "kmh" | "kph" | "km/h" => Some((Dim::Speed, 1.0 / 3.6, "km/h")),
        "mph" => Some((Dim::Speed, 0.447_04, "mph")),
        "kn" | "kt" | "knots" => Some((Dim::Speed, 0.514_444, "kn")),
        // Time (base: second)
        "s" | "sec" | "secs" => Some((Dim::Time, 1.0, "s")),
        "min" | "mins" => Some((Dim::Time, 60.0, "min")),
        "h" | "hr" | "hrs" | "hour" | "hours" => Some((Dim::Time, 3600.0, "h")),
        "d" | "day" | "days" | "dia" | "dias" => Some((Dim::Time, 86400.0, "d")),
        // Angle (base: radian)
        "rad" => Some((Dim::Angle, 1.0, "rad")),
        "deg" | "°" => Some((Dim::Angle, std::f64::consts::PI / 180.0, "°")),
        _ => None,
    }
}

fn temp_unit(u: &str) -> Option<char> {
    match u.trim().to_ascii_lowercase().as_str() {
        "c" | "°c" | "celsius" => Some('C'),
        "f" | "°f" | "fahrenheit" => Some('F'),
        "k" | "kelvin" => Some('K'),
        _ => None,
    }
}

fn try_unit(q: &str) -> Option<CalcResult> {
    let (val, src_raw, dst_raw) = parse_conversion_triple(q)?;
    // Temperature special case
    if let (Some(sc), Some(dc)) = (temp_unit(&src_raw), temp_unit(&dst_raw)) {
        let c = match sc {
            'C' => val,
            'F' => (val - 32.0) * 5.0 / 9.0,
            'K' => val - 273.15,
            _ => return None,
        };
        let out = match dc {
            'C' => c,
            'F' => c * 9.0 / 5.0 + 32.0,
            'K' => c + 273.15,
            _ => return None,
        };
        let sym = |ch| match ch {
            'C' => "°C",
            'F' => "°F",
            _ => "K",
        };
        return Some(CalcResult {
            value: format!("{} {}", format_number(out), sym(dc)),
            detail: format!("{} {} → {}", format_number(val), sym(sc), sym(dc)),
            kind: CalcKind::Unit,
        });
    }

    let (sd, sf, sl) = unit_info(&src_raw)?;
    let (dd, df, dl) = unit_info(&dst_raw)?;
    if sd != dd {
        return None;
    }
    let out = val * sf / df;
    Some(CalcResult {
        value: format!("{} {dl}", format_number(out)),
        detail: format!("{} {sl} → {dl}", format_number(val)),
        kind: CalcKind::Unit,
    })
}

// ---- Math expression parser -----------------------------------------------------------------

fn try_math(q: &str) -> Option<CalcResult> {
    // Handle natural "X% of Y" / "X% de Y"
    let low = q.to_ascii_lowercase();
    for sep in ["% of ", "% de "] {
        if let Some((lhs, rhs)) = low.split_once(sep) {
            let a = eval_expr(lhs.trim())?;
            let b = eval_expr(rhs.trim())?;
            let res = (a / 100.0) * b;
            return Some(CalcResult {
                value: format_number(res),
                detail: format!("{}% × {}", format_number(a), format_number(b)),
                kind: CalcKind::Math,
            });
        }
    }

    // Handle "Y + X%" and "Y - X%"
    if q.ends_with('%') {
        let without_pct = q[..q.len() - 1].trim();
        for op in ['+', '-'] {
            if let Some(pos) = without_pct.rfind(op) {
                if pos > 0 {
                    let lhs = without_pct[..pos].trim();
                    let rhs = without_pct[pos + 1..].trim();
                    if let (Some(base), Some(pct)) = (eval_expr(lhs), eval_expr(rhs)) {
                        let res = if op == '+' {
                            base * (1.0 + pct / 100.0)
                        } else {
                            base * (1.0 - pct / 100.0)
                        };
                        return Some(CalcResult {
                            value: format_number(res),
                            detail: format!(
                                "{} {} {}%",
                                format_number(base),
                                op,
                                format_number(pct)
                            ),
                            kind: CalcKind::Math,
                        });
                    }
                }
            }
        }
    }

    let res = eval_expr(q)?;
    if !res.is_finite() {
        return None;
    }
    Some(CalcResult {
        value: format_number(res),
        detail: q.to_string(),
        kind: CalcKind::Math,
    })
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Plus,
    Minus,
    Mul,
    Div,
    Mod,
    Pow,
    LParen,
    RParen,
}

fn tokenize(s: &str) -> Option<Vec<Tok>> {
    let norm = s.replace('×', "*").replace('÷', "/").replace("**", "^");
    let bytes = norm.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || c == '.' {
            let start = i;
            let mut seen_dot = c == '.';
            i += 1;
            while i < bytes.len() {
                let ch = bytes[i] as char;
                if ch.is_ascii_digit() {
                    i += 1;
                } else if (ch == '.' || ch == ',') && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            let raw = norm[start..i].replace(',', ".");
            let mut v = raw.parse::<f64>().ok()?;
            if i < bytes.len() && bytes[i] == b'%' {
                v /= 100.0;
                i += 1;
            }
            out.push(Tok::Num(v));
            continue;
        }
        if c.is_ascii_alphabetic() {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i] as char).is_ascii_alphanumeric() {
                i += 1;
            }
            let id = norm[start..i].to_ascii_lowercase();
            if id == "x" && matches!(out.last(), Some(Tok::Num(_) | Tok::RParen)) {
                out.push(Tok::Mul);
            } else {
                out.push(Tok::Ident(id));
            }
            continue;
        }
        let tok = match c {
            '+' => Tok::Plus,
            '-' => Tok::Minus,
            '*' => Tok::Mul,
            '/' => Tok::Div,
            '%' => Tok::Mod,
            '^' => Tok::Pow,
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            _ => return None,
        };
        out.push(tok);
        i += 1;
    }
    if out.is_empty() {
        return None;
    }
    Some(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos)?.clone();
        self.pos += 1;
        Some(t)
    }

    fn parse_add(&mut self) -> Option<f64> {
        let mut lhs = self.parse_mul()?;
        while let Some(t) = self.peek() {
            match t {
                Tok::Plus => {
                    self.next();
                    lhs += self.parse_mul()?;
                }
                Tok::Minus => {
                    self.next();
                    lhs -= self.parse_mul()?;
                }
                _ => break,
            }
        }
        Some(lhs)
    }

    fn parse_mul(&mut self) -> Option<f64> {
        let mut lhs = self.parse_pow()?;
        while let Some(t) = self.peek() {
            match t {
                Tok::Mul => {
                    self.next();
                    lhs *= self.parse_pow()?;
                }
                Tok::Div => {
                    self.next();
                    let rhs = self.parse_pow()?;
                    if rhs == 0.0 {
                        return None;
                    }
                    lhs /= rhs;
                }
                Tok::Mod => {
                    self.next();
                    let rhs = self.parse_pow()?;
                    if rhs == 0.0 {
                        return None;
                    }
                    lhs %= rhs;
                }
                Tok::LParen => {
                    // Implicit multiplication: 2(3+4)
                    lhs *= self.parse_pow()?;
                }
                _ => break,
            }
        }
        Some(lhs)
    }

    fn parse_pow(&mut self) -> Option<f64> {
        let base = self.parse_unary()?;
        if matches!(self.peek(), Some(Tok::Pow)) {
            self.next();
            let exp = self.parse_pow()?;
            let r = base.powf(exp);
            if r.is_finite() {
                Some(r)
            } else {
                None
            }
        } else {
            Some(base)
        }
    }

    fn parse_unary(&mut self) -> Option<f64> {
        match self.peek() {
            Some(Tok::Plus) => {
                self.next();
                self.parse_unary()
            }
            Some(Tok::Minus) => {
                self.next();
                Some(-self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<f64> {
        match self.next()? {
            Tok::Num(n) => Some(n),
            Tok::LParen => {
                let v = self.parse_add()?;
                if !matches!(self.next(), Some(Tok::RParen)) {
                    return None;
                }
                Some(v)
            }
            Tok::Ident(name) => match name.as_str() {
                "pi" => Some(std::f64::consts::PI),
                "e" => Some(std::f64::consts::E),
                "sqrt" | "abs" | "round" | "floor" | "ceil" | "sin" | "cos" | "tan" | "ln"
                | "log" => {
                    if !matches!(self.next(), Some(Tok::LParen)) {
                        return None;
                    }
                    let arg = self.parse_add()?;
                    if !matches!(self.next(), Some(Tok::RParen)) {
                        return None;
                    }
                    let v = match name.as_str() {
                        "sqrt" => {
                            if arg >= 0.0 {
                                arg.sqrt()
                            } else {
                                return None;
                            }
                        }
                        "abs" => arg.abs(),
                        "round" => arg.round(),
                        "floor" => arg.floor(),
                        "ceil" => arg.ceil(),
                        "sin" => arg.sin(),
                        "cos" => arg.cos(),
                        "tan" => arg.tan(),
                        "ln" => {
                            if arg > 0.0 {
                                arg.ln()
                            } else {
                                return None;
                            }
                        }
                        "log" => {
                            if arg > 0.0 {
                                arg.log10()
                            } else {
                                return None;
                            }
                        }
                        _ => return None,
                    };
                    if v.is_finite() {
                        Some(v)
                    } else {
                        None
                    }
                }
                _ => None,
            },
            _ => None,
        }
    }
}

fn eval_expr(s: &str) -> Option<f64> {
    let toks = tokenize(s)?;
    let mut p = Parser { toks, pos: 0 };
    let v = p.parse_add()?;
    if p.pos != p.toks.len() {
        return None;
    }
    Some(v)
}

// ---- Slint integration ----------------------------------------------------------------------

struct Ctx {
    rates: CurrencyRates,
    fetching: bool,
    last_result: String,
    copied_timer: Timer,
}

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let rates = load_rates();
    CTX.with(|c| {
        *c.borrow_mut() = Some(Ctx {
            rates,
            fetching: false,
            last_result: String::new(),
            copied_timer: Timer::default(),
        });
    });

    let g = ui.global::<CalcState>();
    {
        let sh = shell.clone();
        g.on_focus_input(move |on| sh.set_text_focus(on));
    }
    {
        let weak = ui.as_weak();
        g.on_evaluate(move |q| {
            let query = q.to_string();
            let mut need_fx_fetch = false;
            let res = CTX.with(|c| {
                let mut b = c.borrow_mut();
                let Some(ctx) = b.as_mut() else { return None };
                let out = eval(&query, &ctx.rates, local_utc_offset_minutes());
                if let Some(ref r) = out {
                    ctx.last_result = r.value.clone();
                    if r.kind == CalcKind::Currency && ctx.rates.is_stale() && !ctx.fetching {
                        ctx.fetching = true;
                        need_fx_fetch = true;
                    }
                } else {
                    ctx.last_result.clear();
                }
                out
            });
            if let Some(ui) = weak.upgrade() {
                let g = ui.global::<CalcState>();
                match res {
                    Some(r) => {
                        g.set_result(r.value.into());
                        g.set_detail(r.detail.into());
                    }
                    None => {
                        g.set_result(Default::default());
                        g.set_detail(Default::default());
                    }
                }
            }
            if need_fx_fetch {
                let w = weak.clone();
                std::thread::spawn(move || {
                    let fetched = fetch_rates_online();
                    let _ = slint::invoke_from_event_loop(move || {
                        let current_q = w
                            .upgrade()
                            .map(|u| u.global::<CalcState>().get_query().to_string())
                            .unwrap_or_default();
                        let updated = CTX.with(|c| {
                            let mut b = c.borrow_mut();
                            let Some(ctx) = b.as_mut() else { return None };
                            ctx.fetching = false;
                            if let Some(r) = fetched {
                                save_rates(&r);
                                ctx.rates = r;
                                let out = eval(&current_q, &ctx.rates, local_utc_offset_minutes());
                                if let Some(ref res) = out {
                                    ctx.last_result = res.value.clone();
                                }
                                return out;
                            }
                            None
                        });
                        if let (Some(u), Some(r)) = (w.upgrade(), updated) {
                            let g = u.global::<CalcState>();
                            g.set_result(r.value.into());
                            g.set_detail(r.detail.into());
                        }
                    });
                });
            }
        });
    }
    {
        let weak = ui.as_weak();
        g.on_copy_result(move || {
            let text = CTX.with(|c| {
                c.borrow()
                    .as_ref()
                    .map(|ctx| ctx.last_result.clone())
                    .unwrap_or_default()
            });
            if text.is_empty() {
                return;
            }
            let toast = format!("{}: {text}", crate::settings::t("Copied", "Copiado"));
            if crate::shelf::copy_text_with_feedback(&text, Some(&toast)) {
                if let Some(ui) = weak.upgrade() {
                    ui.global::<CalcState>().set_copied(true);
                    let w = weak.clone();
                    CTX.with(|c| {
                        if let Some(ctx) = c.borrow().as_ref() {
                            ctx.copied_timer.start(
                                TimerMode::SingleShot,
                                Duration::from_millis(1400),
                                move || {
                                    if let Some(u) = w.upgrade() {
                                        u.global::<CalcState>().set_copied(false);
                                    }
                                },
                            );
                        }
                    });
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_expressions_and_percentages() {
        let r = CurrencyRates::default();
        assert_eq!(eval("15% of 840", &r, -180).unwrap().value, "126");
        assert_eq!(eval("15% de 840", &r, -180).unwrap().value, "126");
        assert_eq!(eval("(120 + 45) * 2", &r, -180).unwrap().value, "330");
        assert_eq!(eval("840 + 15%", &r, -180).unwrap().value, "966");
        assert_eq!(eval("840 - 10%", &r, -180).unwrap().value, "756");
        assert_eq!(eval("2^10", &r, -180).unwrap().value, "1024");
        assert_eq!(eval("sqrt(144) + 3", &r, -180).unwrap().value, "15");
        assert!(eval("10 / 0", &r, -180).is_none());
    }

    #[test]
    fn unit_conversions_work_in_en_and_pt() {
        let r = CurrencyRates::default();
        assert_eq!(eval("24px to rem", &r, -180).unwrap().value, "1.5 rem");
        assert_eq!(eval("2 rem to px", &r, -180).unwrap().value, "32 px");
        assert_eq!(eval("30c to f", &r, -180).unwrap().value, "86 °F");
        assert_eq!(eval("212f em c", &r, -180).unwrap().value, "100 °C");
        let km = eval("10km to mi", &r, -180).unwrap();
        assert!(km.value.starts_with("6.213"), "got {}", km.value);
        let kg = eval("2kg to lb", &r, -180).unwrap();
        assert!(kg.value.starts_with("4.409"), "got {}", kg.value);
        assert_eq!(eval("1024mb para gb", &r, -180).unwrap().value, "1 GB");
    }

    #[test]
    fn currency_conversions_use_rates() {
        let r = CurrencyRates::default();
        let res = eval("120 usd to brl", &r, -180).unwrap();
        assert_eq!(res.kind, CalcKind::Currency);
        assert_eq!(res.value, "696.00 BRL");
        let sym = eval("$50 to usd", &r, -180).unwrap();
        assert_eq!(sym.value, "50.00 USD");
    }

    #[test]
    fn timezone_conversions_and_day_wrap() {
        let r = CurrencyRates::default();
        // 14:00 PST (-8) -> local BRT (-3) = 19:00 UTC-3
        let local = eval("14:00 PST", &r, -180).unwrap();
        assert_eq!(local.kind, CalcKind::Timezone);
        assert_eq!(local.value, "19:00 UTC-3");

        let explicit = eval("09:30 UTC to BRT", &r, -180).unwrap();
        assert_eq!(explicit.value, "06:30 BRT");

        let wrap = eval("20:00 BRT to JST", &r, -180).unwrap();
        assert_eq!(wrap.value, "08:00 JST (+1d)");

        let ampm = eval("3pm EST to UTC", &r, -180).unwrap();
        assert_eq!(ampm.value, "20:00 UTC");
    }
}
