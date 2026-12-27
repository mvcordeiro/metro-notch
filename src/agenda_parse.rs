//! Pure, unit-tested iCalendar (RFC 5545) reader: line unfolding, VEVENT, VTODO, VTIMEZONE and a practical RRULE subset
//! (DAILY / WEEKLY+BYDAY / MONTHLY / YEARLY with INTERVAL, COUNT, UNTIL, EXDATE, RECURRENCE-ID overrides).
use super::time::{civil_from_days, days_from_civil, weekday};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Event {
    pub id: String,
    pub title: String,
    /// Unix seconds. For all-day events: day number * 86400 (timezone-naive).
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub place: String,
    pub link: String,
    #[serde(default)]
    pub is_task: bool,
}

/// Day number for an event's list grouping (all-day events are timezone-naive).
pub fn event_day(e: &Event, offset: i64) -> i64 {
    if e.all_day {
        e.start.div_euclid(86400)
    } else {
        (e.start + offset).div_euclid(86400)
    }
}

// ---------- content lines ----------

/// Undo RFC 5545 line folding (CRLF or LF followed by a space/tab) and split into lines.
fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for raw in text.trim_start_matches('\u{feff}').split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = line.strip_prefix([' ', '\t']) {
            if let Some(last) = out.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        if !line.is_empty() {
            out.push(line.to_string());
        }
    }
    out
}

struct Prop {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

impl Prop {
    fn param(&self, k: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }
}

/// Split on `sep` outside double quotes.
fn split_unquoted(s: &str, sep: char) -> Vec<&str> {
    let (mut out, mut q, mut from) = (vec![], false, 0);
    for (i, c) in s.char_indices() {
        if c == '"' {
            q = !q;
        } else if c == sep && !q {
            out.push(&s[from..i]);
            from = i + 1;
        }
    }
    out.push(&s[from..]);
    out
}

fn parse_prop(line: &str) -> Option<Prop> {
    let mut q = false;
    let colon = line.char_indices().find(|&(_, c)| {
        if c == '"' {
            q = !q;
        }
        c == ':' && !q
    })?;
    let (head, value) = (&line[..colon.0], &line[colon.0 + 1..]);
    let mut parts = split_unquoted(head, ';').into_iter();
    let name = parts.next()?.trim().to_ascii_uppercase();
    let params = parts
        .filter_map(|p| {
            p.split_once('=').map(|(k, v)| {
                (
                    k.trim().to_ascii_uppercase(),
                    v.trim().trim_matches('"').to_string(),
                )
            })
        })
        .collect();
    Some(Prop {
        name,
        params,
        value: value.to_string(),
    })
}

/// TEXT value: `\n` -> space (single-line UI), `\,` `\;` `\\` -> literal.
fn unescape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('n') | Some('N') => o.push(' '),
            Some(x) => o.push(x),
            None => {}
        }
    }
    o.trim().to_string()
}

// ---------- date-times ----------

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Date,
    Utc,
    Floating,
    Tz(String),
}

/// A parsed DTSTART/DTEND/EXDATE value. `secs` is the wall-clock reading as if it were UTC (day*86400 + time of day).
#[derive(Clone, Debug, PartialEq)]
struct Dt {
    secs: i64,
    kind: Kind,
}

fn digits(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn parse_dt(p: &Prop) -> Option<Dt> {
    let v = p.value.trim();
    let day = |s: &str| -> Option<i64> {
        let (y, m, d) = (
            digits(s.get(0..4)?)?,
            digits(s.get(4..6)?)?,
            digits(s.get(6..8)?)?,
        );
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        Some(days_from_civil(y, m, d))
    };
    if v.len() == 8 {
        return Some(Dt {
            secs: day(v)? * 86400,
            kind: Kind::Date,
        });
    }
    if v.len() < 15 || v.as_bytes()[8] != b'T' {
        return None;
    }
    let (h, mi, s) = (digits(&v[9..11])?, digits(&v[11..13])?, digits(&v[13..15])?);
    let secs = day(v)? * 86400 + h * 3600 + mi * 60 + s;
    let kind = if v.ends_with('Z') {
        Kind::Utc
    } else {
        match p.param("TZID") {
            Some(t) if t.eq_ignore_ascii_case("UTC") || t.eq_ignore_ascii_case("GMT") => Kind::Utc,
            Some(t) => Kind::Tz(t.trim_start_matches('/').to_string()),
            None => Kind::Floating,
        }
    };
    Some(Dt { secs, kind })
}

fn parse_offset(s: &str) -> Option<i64> {
    let s = s.trim();
    let sign = match s.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let d = &s[1..];
    let (h, m) = (digits(d.get(0..2)?)?, digits(d.get(2..4)?)?);
    let sec = d.get(4..6).and_then(digits).unwrap_or(0);
    Some(sign * (h * 3600 + m * 60 + sec))
}

/// ISO-8601 duration ("PT1H30M", "P1D", "P1W") in seconds.
fn parse_duration(s: &str) -> Option<i64> {
    let s = s.trim();
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let s = s.strip_prefix('P')?;
    let (mut total, mut num, mut time) = (0i64, String::new(), false);
    for c in s.chars() {
        match c {
            'T' => time = true,
            '0'..='9' => num.push(c),
            _ => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                total += n * match (c, time) {
                    ('W', _) => 7 * 86400,
                    ('D', _) => 86400,
                    ('H', true) => 3600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
            }
        }
    }
    Some(if neg { -total } else { total })
}

// ---------- recurrence rules ----------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Debug)]
struct Rule {
    freq: Freq,
    interval: i64,
    count: Option<i64>,
    until: Option<Dt>,
    /// (ordinal, weekday 0 = Monday); ordinal 0 = every such weekday.
    byday: Vec<(i64, usize)>,
    bymonth: Vec<i64>,
    bymonthday: Vec<i64>,
}

fn parse_rule(v: &str, tz_ctx: Option<&str>) -> Option<Rule> {
    let mut r = Rule {
        freq: Freq::Daily,
        interval: 1,
        count: None,
        until: None,
        byday: vec![],
        bymonth: vec![],
        bymonthday: vec![],
    };
    let mut have_freq = false;
    for part in v.split(';') {
        let Some((k, val)) = part.split_once('=') else {
            continue;
        };
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                have_freq = true;
                r.freq = match val.trim().to_ascii_uppercase().as_str() {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => return None,
                };
            }
            "INTERVAL" => r.interval = digits(val)?.max(1),
            "COUNT" => r.count = Some(digits(val)?),
            "UNTIL" => {
                let p = Prop {
                    name: "UNTIL".into(),
                    params: tz_ctx
                        .map(|t| vec![("TZID".to_string(), t.to_string())])
                        .unwrap_or_default(),
                    value: val.into(),
                };
                r.until = parse_dt(&p);
            }
            "BYDAY" => {
                for d in val.split(',') {
                    let d = d.trim();
                    if d.len() < 2 {
                        continue;
                    }
                    let (ord, wd) = d.split_at(d.len() - 2);
                    let w = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
                        .iter()
                        .position(|x| x.eq_ignore_ascii_case(wd))?;
                    let ord = if ord.is_empty() {
                        0
                    } else {
                        ord.trim_start_matches('+').parse().ok()?
                    };
                    r.byday.push((ord, w));
                }
            }
            "BYMONTH" => {
                r.bymonth = val
                    .split(',')
                    .filter_map(|x| x.trim().parse().ok())
                    .collect()
            }
            "BYMONTHDAY" => {
                r.bymonthday = val
                    .split(',')
                    .filter_map(|x| x.trim().parse().ok())
                    .collect()
            }
            _ => {}
        }
    }
    have_freq.then_some(r)
}

fn days_in_month(y: i64, m: i64) -> i64 {
    days_from_civil(
        if m == 12 { y + 1 } else { y },
        if m == 12 { 1 } else { m + 1 },
        1,
    ) - days_from_civil(y, m, 1)
}

/// Day numbers of month `m` of year `y` selected by the rule (BYMONTHDAY / BYDAY / the start's day of month).
fn month_days(y: i64, m: i64, r: &Rule, dom0: i64) -> Vec<i64> {
    let (first, dim) = (days_from_civil(y, m, 1), days_in_month(y, m));
    let mut out = vec![];
    if !r.bymonthday.is_empty() {
        for &d in &r.bymonthday {
            let dd = if d > 0 { d } else { dim + 1 + d };
            if (1..=dim).contains(&dd) {
                out.push(first + dd - 1);
            }
        }
        if !r.byday.is_empty() {
            out.retain(|&dn| r.byday.iter().any(|&(_, w)| w == weekday(dn)));
        }
    } else if !r.byday.is_empty() {
        for &(ord, wd) in &r.byday {
            let days: Vec<i64> = (first..first + dim)
                .filter(|&dn| weekday(dn) == wd)
                .collect();
            if ord == 0 {
                out.extend(days);
            } else {
                let idx = if ord > 0 {
                    ord - 1
                } else {
                    days.len() as i64 + ord
                };
                if idx >= 0 && (idx as usize) < days.len() {
                    out.push(days[idx as usize]);
                }
            }
        }
    } else if dom0 <= dim {
        out.push(first + dom0 - 1);
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Walk the rule's day numbers in ascending order from `d0` (the start day) until `emit` returns false or `limit`
/// (inclusive) is passed. `skip_to` is a day before which nothing is of interest (lets long-running rules start near the
/// window); it is ignored when COUNT is set, since COUNT needs every earlier occurrence.
fn rule_days(r: &Rule, d0: i64, skip_to: i64, limit: i64, mut emit: impl FnMut(i64) -> bool) {
    let mut n = 0i64;
    let mut take = |dn: i64, emit: &mut dyn FnMut(i64) -> bool| -> bool {
        if dn < d0 {
            return true;
        }
        n += 1;
        if r.count.is_some_and(|c| n > c) {
            return false;
        }
        emit(dn)
    };
    let jump = |per: i64| {
        if r.count.is_some() {
            0
        } else {
            ((skip_to - d0) / per - 1).max(0)
        }
    };
    let (y0, m0, dom0) = civil_from_days(d0);
    match r.freq {
        Freq::Daily => {
            let mut k = jump(r.interval);
            loop {
                let dn = d0 + k * r.interval;
                if dn > limit || !take(dn, &mut emit) {
                    return;
                }
                k += 1;
            }
        }
        Freq::Weekly => {
            let base = d0 - weekday(d0) as i64;
            let mut wds: Vec<usize> = r.byday.iter().map(|&(_, w)| w).collect();
            if wds.is_empty() {
                wds.push(weekday(d0));
            }
            wds.sort_unstable();
            wds.dedup();
            let mut k = jump(7 * r.interval);
            loop {
                let wk = base + k * 7 * r.interval;
                if wk > limit {
                    return;
                }
                for &w in &wds {
                    let dn = wk + w as i64;
                    if dn > limit || !take(dn, &mut emit) {
                        return;
                    }
                }
                k += 1;
            }
        }
        Freq::Monthly | Freq::Yearly => {
            let monthly = r.freq == Freq::Monthly;
            let mut k = 0i64;
            loop {
                let (y, months): (i64, Vec<i64>) = if monthly {
                    let idx = y0 * 12 + (m0 - 1) + k * r.interval;
                    let m = idx.rem_euclid(12) + 1;
                    if !r.bymonth.is_empty() && !r.bymonth.contains(&m) {
                        k += 1;
                        if days_from_civil(idx.div_euclid(12), m, 1) > limit {
                            return;
                        }
                        continue;
                    }
                    (idx.div_euclid(12), vec![m])
                } else {
                    (
                        y0 + k * r.interval,
                        if r.bymonth.is_empty() {
                            vec![m0]
                        } else {
                            let mut b = r.bymonth.clone();
                            b.sort_unstable();
                            b
                        },
                    )
                };
                if days_from_civil(y, months[0].clamp(1, 12), 1) > limit {
                    return;
                }
                for m in months {
                    if !(1..=12).contains(&m) {
                        continue;
                    }
                    for dn in month_days(y, m, r, dom0) {
                        if dn > limit || !take(dn, &mut emit) {
                            return;
                        }
                    }
                }
                k += 1;
                if k > 20000 {
                    return;
                }
            }
        }
    }
}

// ---------- time zones ----------

#[derive(Debug, Clone)]
struct Observance {
    offset: i64,
    /// Local wall-clock reading of the first transition (as if UTC).
    start: i64,
    rule: Option<Rule>,
}

#[derive(Debug, Clone, Default)]
struct Tz {
    obs: Vec<Observance>,
}

impl Tz {
    /// UTC offset in effect at the given local wall-clock reading.
    fn offset_at_local(&self, local: i64) -> i64 {
        let year = civil_from_days(local.div_euclid(86400)).0;
        let mut best: Option<(i64, i64)> = None; // (transition, offset)
        for o in &self.obs {
            let mut cands = vec![];
            match &o.rule {
                None => cands.push(o.start),
                Some(r) => {
                    let (sy, sm, sd) = civil_from_days(o.start.div_euclid(86400));
                    let tod = o.start.rem_euclid(86400);
                    for y in [year - 1, year] {
                        if y < sy {
                            continue;
                        }
                        let ms: Vec<i64> = if r.bymonth.is_empty() {
                            vec![sm]
                        } else {
                            r.bymonth.clone()
                        };
                        for m in ms.into_iter().filter(|m| (1..=12).contains(m)) {
                            if let Some(&dn) = month_days(y, m, r, sd).first() {
                                cands.push(dn * 86400 + tod);
                            }
                        }
                    }
                }
            }
            for c in cands.into_iter().filter(|&c| c <= local && c >= o.start) {
                if best.is_none_or(|(t, _)| c > t) {
                    best = Some((c, o.offset));
                }
            }
        }
        best.map(|b| b.1)
            .or_else(|| self.obs.iter().min_by_key(|o| o.start).map(|o| o.offset))
            .unwrap_or(0)
    }
}

// ---------- calendar ----------

#[derive(Debug, Clone)]
struct VEvent {
    uid: String,
    title: String,
    place: String,
    link: String,
    start: Dt,
    /// Length of one occurrence in seconds (timed) or whole days * 86400 (all-day).
    dur: i64,
    rule: Option<Rule>,
    exdates: Vec<Dt>,
    recurrence_id: Option<Dt>,
    is_task: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Calendar {
    /// X-WR-CALNAME, if the feed has one.
    pub name: String,
    events: Vec<VEvent>,
    tzs: HashMap<String, Tz>,
}

#[derive(Default)]
struct EvBuilder {
    uid: String,
    title: String,
    place: String,
    link: String,
    start: Option<Dt>,
    end: Option<Dt>,
    due: Option<Dt>,
    duration: Option<i64>,
    rrule: Option<String>,
    exdates: Vec<Dt>,
    rid: Option<Dt>,
    cancelled: bool,
    completed: bool,
    is_todo: bool,
}

#[derive(Default)]
struct ObsBuilder {
    offset: Option<i64>,
    start: Option<Dt>,
    rrule: Option<String>,
}

pub fn parse_ics(text: &str) -> Calendar {
    let mut cal = Calendar::default();
    let mut stack: Vec<String> = vec![];
    let (mut ev, mut obs, mut tzid, mut tz) = (
        EvBuilder::default(),
        ObsBuilder::default(),
        String::new(),
        Tz::default(),
    );
    for line in unfold(text) {
        let Some(p) = parse_prop(&line) else { continue };
        match p.name.as_str() {
            "BEGIN" => {
                let n = p.value.trim().to_ascii_uppercase();
                match n.as_str() {
                    "VEVENT" => ev = EvBuilder::default(),
                    "VTODO" => {
                        ev = EvBuilder {
                            is_todo: true,
                            ..Default::default()
                        }
                    }
                    "VTIMEZONE" => (tzid, tz) = (String::new(), Tz::default()),
                    "STANDARD" | "DAYLIGHT" => obs = ObsBuilder::default(),
                    _ => {}
                }
                stack.push(n);
                continue;
            }
            "END" => {
                let n = p.value.trim().to_ascii_uppercase();
                if stack.last() == Some(&n) {
                    stack.pop();
                }
                match n.as_str() {
                    "VEVENT" | "VTODO" => finish_event(&mut cal, std::mem::take(&mut ev)),
                    "STANDARD" | "DAYLIGHT" => {
                        let o = std::mem::take(&mut obs);
                        if let (Some(offset), Some(s)) = (o.offset, o.start) {
                            tz.obs.push(Observance {
                                offset,
                                start: s.secs,
                                rule: o.rrule.and_then(|r| parse_rule(&r, None)),
                            });
                        }
                    }
                    "VTIMEZONE" => {
                        if !tzid.is_empty() {
                            cal.tzs.insert(
                                tzid.trim_start_matches('/').to_string(),
                                std::mem::take(&mut tz),
                            );
                        }
                    }
                    _ => {}
                }
                continue;
            }
            _ => {}
        }
        match stack.last().map(|s| s.as_str()) {
            Some("VCALENDAR") if p.name == "X-WR-CALNAME" => cal.name = unescape(&p.value),
            Some("VEVENT") | Some("VTODO") => match p.name.as_str() {
                "UID" => ev.uid = p.value.trim().to_string(),
                "SUMMARY" => ev.title = unescape(&p.value),
                "LOCATION" => {
                    ev.place = unescape(&p.value);
                    if ev.link.is_empty() {
                        ev.link = crate::meeting::invite_url(&ev.place)
                            .unwrap_or_default()
                            .to_string();
                    }
                }
                "URL" | "CONFERENCE" | "DESCRIPTION" | "X-GOOGLE-CONFERENCE"
                    if ev.link.is_empty() =>
                {
                    let value = unescape(&p.value);
                    ev.link = crate::meeting::invite_url(&value)
                        .unwrap_or_default()
                        .to_string();
                }
                "DTSTART" => ev.start = parse_dt(&p),
                "DTEND" => ev.end = parse_dt(&p),
                "DUE" => ev.due = parse_dt(&p),
                "DURATION" => ev.duration = parse_duration(&p.value),
                "RRULE" => ev.rrule = Some(p.value.clone()),
                "EXDATE" => ev.exdates.extend(p.value.split(',').filter_map(|v| {
                    parse_dt(&Prop {
                        name: p.name.clone(),
                        params: p.params.clone(),
                        value: v.into(),
                    })
                })),
                "RECURRENCE-ID" => ev.rid = parse_dt(&p),
                "STATUS" => {
                    let st = p.value.trim();
                    if st.eq_ignore_ascii_case("CANCELLED") {
                        ev.cancelled = true;
                    } else if st.eq_ignore_ascii_case("COMPLETED") {
                        ev.completed = true;
                    }
                }
                "PERCENT-COMPLETE" => {
                    if p.value.trim() == "100" {
                        ev.completed = true;
                    }
                }
                _ => {}
            },
            Some("VTIMEZONE") if p.name == "TZID" => tzid = p.value.trim().to_string(),
            Some("STANDARD") | Some("DAYLIGHT") => match p.name.as_str() {
                "TZOFFSETTO" => obs.offset = parse_offset(&p.value),
                "DTSTART" => obs.start = parse_dt(&p),
                "RRULE" => obs.rrule = Some(p.value.clone()),
                _ => {}
            },
            _ => {}
        }
    }
    cal
}

fn finish_event(cal: &mut Calendar, b: EvBuilder) {
    if b.cancelled || b.completed {
        return;
    }
    let (start, end) = if b.is_todo {
        match (b.start, b.due) {
            (Some(s), Some(d))
                if s.kind != Kind::Date
                    && d.kind != Kind::Date
                    && s.secs.div_euclid(86400) == d.secs.div_euclid(86400)
                    && d.secs > s.secs =>
            {
                (s, Some(d))
            }
            (_, Some(d)) => (d, None),
            (Some(s), None) => (s, None),
            (None, None) => return,
        }
    } else {
        let Some(s) = b.start else { return };
        (s, b.end)
    };
    let all_day = start.kind == Kind::Date;
    let dur = match (&end, b.duration) {
        (Some(e), _) if all_day => (e.secs - start.secs).max(86400),
        (Some(e), _) => (e.secs - start.secs).max(0), // same-zone wall-clock difference
        (None, Some(d)) => d.max(0),
        (None, None) => {
            if all_day {
                86400
            } else if b.is_todo {
                1800
            } else {
                0
            }
        }
    };
    let tz = if let Kind::Tz(t) = &start.kind {
        Some(t.as_str())
    } else {
        None
    };
    let rule = b.rrule.and_then(|r| parse_rule(&r, tz));
    let uid = if b.uid.is_empty() {
        format!("ev{}", cal.events.len())
    } else {
        b.uid
    };
    let title = if b.title.is_empty() {
        "(No title)".to_string()
    } else {
        b.title
    };
    cal.events.push(VEvent {
        uid,
        title,
        place: b.place.lines().next().unwrap_or("").to_string(),
        link: b.link,
        start,
        dur,
        rule,
        exdates: b.exdates,
        recurrence_id: b.rid,
        is_task: b.is_todo,
    });
}

impl Calendar {
    /// Real unix seconds for a wall-clock reading of the given kind.
    fn to_utc(&self, kind: &Kind, local: i64, floating: &dyn Fn(i64) -> i64) -> i64 {
        match kind {
            Kind::Utc => local,
            Kind::Tz(n) => match self.tzs.get(n) {
                Some(tz) => local - tz.offset_at_local(local),
                None => floating(local),
            },
            Kind::Floating | Kind::Date => floating(local),
        }
    }

    /// Expand into concrete events overlapping `[from, to)` (unix seconds). `floating` converts a local wall-clock reading
    /// (as if UTC) to real unix seconds in the user's zone; it is used for floating times and unknown TZIDs.
    pub fn expand(&self, from: i64, to: i64, floating: &dyn Fn(i64) -> i64) -> Vec<Event> {
        let mut out = vec![];
        // original start (utc or day) of overridden occurrences, by uid
        let mut overridden: HashMap<&str, Vec<i64>> = HashMap::new();
        for e in &self.events {
            let Some(r) = e.recurrence_id.as_ref() else {
                continue;
            };
            let key = if r.kind == Kind::Date {
                r.secs.div_euclid(86400)
            } else {
                self.to_utc(&r.kind, r.secs, floating)
            };
            overridden.entry(e.uid.as_str()).or_default().push(key);
        }
        for e in &self.events {
            let all_day = e.start.kind == Kind::Date;
            let key_of = |kind: &Kind, local: i64| {
                if all_day {
                    local.div_euclid(86400)
                } else {
                    self.to_utc(kind, local, floating)
                }
            };
            let push = |local: i64, out: &mut Vec<Event>| {
                let (start, end) = if all_day {
                    let d = local.div_euclid(86400);
                    (d * 86400, d * 86400 + e.dur)
                } else {
                    let s = self.to_utc(&e.start.kind, local, floating);
                    (s, s + e.dur)
                };
                let hit = if e.dur == 0 && !all_day {
                    start >= from && start < to
                } else {
                    end > from && start < to
                };
                // all-day events are naive: compare by day with one day of slack
                let hit = if all_day {
                    end > from - 86400 && start < to + 86400
                } else {
                    hit
                };
                if hit {
                    out.push(Event {
                        id: format!("{}@{}", e.uid, start),
                        title: e.title.clone(),
                        start,
                        end,
                        all_day,
                        place: e.place.clone(),
                        link: e.link.clone(),
                        is_task: e.is_task,
                    });
                }
            };
            match &e.rule {
                None => push(e.start.secs, &mut out),
                Some(r) => {
                    let d0 = e.start.secs.div_euclid(86400);
                    let tod = e.start.secs.rem_euclid(86400);
                    let slack = e.dur.div_euclid(86400) + 2;
                    let (skip_to, limit) =
                        (from.div_euclid(86400) - slack - 1, to.div_euclid(86400) + 1);
                    let until_key = r.until.as_ref().map(|u| {
                        if u.kind == Kind::Date || all_day {
                            u.secs.div_euclid(86400) * 86400 + 86399
                        } else {
                            self.to_utc(&u.kind, u.secs, floating)
                        }
                    });
                    let skips: Vec<i64> = e
                        .exdates
                        .iter()
                        .map(|x| key_of(&x.kind, x.secs))
                        .chain(
                            overridden
                                .get(e.uid.as_str())
                                .into_iter()
                                .flatten()
                                .copied(),
                        )
                        .collect();
                    let mut guard = 0;
                    rule_days(r, d0, skip_to, limit, |dn| {
                        guard += 1;
                        let local = dn * 86400 + tod;
                        let utc_or_day = if all_day {
                            dn
                        } else {
                            self.to_utc(&e.start.kind, local, floating)
                        };
                        if guard > 5000
                            || until_key.is_some_and(|u| {
                                if all_day {
                                    dn * 86400 > u
                                } else {
                                    utc_or_day > u
                                }
                            })
                        {
                            return false;
                        }
                        if !(e.recurrence_id.is_none() && skips.contains(&utc_or_day)) {
                            push(local, &mut out);
                        }
                        true
                    });
                }
            }
        }
        out.sort_by_key(|e| (e.start, e.end));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BRT: i64 = -3 * 3600;
    fn brt(local: i64) -> i64 {
        local - BRT
    }
    fn day(y: i64, m: i64, d: i64) -> i64 {
        days_from_civil(y, m, d)
    }
    fn ev(ics: &str, from: i64, to: i64) -> Vec<Event> {
        parse_ics(ics).expand(from * 86400, to * 86400, &brt)
    }
    fn wrap(body: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Work\r\n{body}END:VCALENDAR\r\n")
    }

    #[test]
    fn unfolding_and_escapes() {
        let ics = wrap("BEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261210T100000Z\r\nDTEND:20261210T110000Z\r\nSUMMARY:Plan\\, review\r\n  and more\r\nLOCATION:Room 3\\nFloor 2\r\nEND:VEVENT\r\n");
        let cal = parse_ics(&ics);
        assert_eq!(cal.name, "Work");
        let e = cal.expand(day(2026, 12, 10) * 86400, day(2026, 12, 11) * 86400, &brt);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].title, "Plan, review and more");
        assert_eq!(e[0].place, "Room 3 Floor 2");
        assert_eq!(e[0].end - e[0].start, 3600);
        assert!(!e[0].all_day);
    }

    #[test]
    fn recurring_events_keep_the_join_link_from_the_description() {
        let ics = wrap(concat!(
            "BEGIN:VEVENT\r\nUID:m\r\nDTSTART:20261210T100000Z\r\n",
            "RRULE:FREQ=DAILY;COUNT=2\r\n",
            "DESCRIPTION:Join https://meet.google.com/abc-defg-hij\r\nEND:VEVENT\r\n",
        ));
        let meetings = ev(&ics, day(2026, 12, 10), day(2026, 12, 12));
        assert_eq!(meetings.len(), 2);
        assert!(meetings
            .iter()
            .all(|event| event.link == "https://meet.google.com/abc-defg-hij"));
    }

    #[test]
    fn utc_floating_and_all_day() {
        let ics = wrap(
            "BEGIN:VEVENT\r\nUID:u\r\nDTSTART:20261210T150000Z\r\nDTEND:20261210T160000Z\r\nSUMMARY:Utc\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:f\r\nDTSTART:20261210T090000\r\nDTEND:20261210T100000\r\nSUMMARY:Floating\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:d\r\nDTSTART;VALUE=DATE:20261211\r\nDTEND;VALUE=DATE:20261213\r\nSUMMARY:Trip\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:o\r\nDTSTART;VALUE=DATE:20261212\r\nSUMMARY:One day\r\nEND:VEVENT\r\n",
        );
        let d = day(2026, 12, 10);
        let e = ev(&ics, d, d + 5);
        assert_eq!(e.len(), 4);
        let by = |t: &str| e.iter().find(|x| x.title == t).unwrap();
        assert_eq!(by("Utc").start, d * 86400 + 15 * 3600);
        assert_eq!(
            by("Floating").start,
            d * 86400 + 12 * 3600,
            "09:00 in UTC-3 is 12:00Z"
        );
        let trip = by("Trip");
        assert!(trip.all_day);
        assert_eq!(
            (trip.start, trip.end),
            (day(2026, 12, 11) * 86400, day(2026, 12, 13) * 86400)
        );
        assert_eq!(by("One day").end - by("One day").start, 86400);
    }

    const NY: &str = "BEGIN:VTIMEZONE\r\nTZID:America/New_York\r\n\
        BEGIN:DAYLIGHT\r\nTZOFFSETFROM:-0500\r\nTZOFFSETTO:-0400\r\nDTSTART:19700308T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU\r\nEND:DAYLIGHT\r\n\
        BEGIN:STANDARD\r\nTZOFFSETFROM:-0400\r\nTZOFFSETTO:-0500\r\nDTSTART:19701101T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n";

    #[test]
    fn tzid_uses_vtimezone_with_dst() {
        let ics = wrap(&format!(
            "{NY}BEGIN:VEVENT\r\nUID:w\r\nDTSTART;TZID=America/New_York:20260105T090000\r\nDTEND;TZID=America/New_York:20260105T100000\r\nRRULE:FREQ=WEEKLY;BYDAY=MO\r\nSUMMARY:NY\r\nEND:VEVENT\r\n"
        ));
        let e = ev(&ics, day(2026, 1, 1), day(2026, 11, 30));
        let at = |y, m, d| {
            e.iter()
                .find(|x| x.start.div_euclid(86400) == day(y, m, d))
                .unwrap()
                .start
                .rem_euclid(86400)
                / 3600
        };
        assert_eq!(at(2026, 1, 12), 14, "winter: 09:00 EST = 14:00Z");
        assert_eq!(at(2026, 3, 2), 14, "before DST starts on Mar 8");
        assert_eq!(at(2026, 3, 9), 13, "after DST: 09:00 EDT = 13:00Z");
        assert_eq!(at(2026, 10, 26), 13);
        assert_eq!(at(2026, 11, 2), 14, "DST ended Nov 1");
    }

    #[test]
    fn rrule_daily_count_interval_exdate() {
        let ics = wrap("BEGIN:VEVENT\r\nUID:r\r\nDTSTART:20261201T120000Z\r\nDTEND:20261201T123000Z\r\nRRULE:FREQ=DAILY;INTERVAL=2;COUNT=5\r\nEXDATE:20261205T120000Z\r\nSUMMARY:R\r\nEND:VEVENT\r\n");
        let e = ev(&ics, day(2026, 12, 1), day(2026, 12, 31));
        let days: Vec<i64> = e
            .iter()
            .map(|x| x.start.div_euclid(86400) - day(2026, 12, 1))
            .collect();
        assert_eq!(days, vec![0, 2, 6, 8], "1,3,5,7,9 minus the excluded 5th");
    }

    #[test]
    fn rrule_weekly_byday_until() {
        let ics = wrap("BEGIN:VEVENT\r\nUID:w\r\nDTSTART:20261207T130000Z\r\nDTEND:20261207T140000Z\r\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR;UNTIL=20261216T235959Z\r\nSUMMARY:W\r\nEND:VEVENT\r\n");
        let e = ev(&ics, day(2026, 12, 1), day(2027, 1, 31));
        let days: Vec<i64> = e
            .iter()
            .map(|x| x.start.div_euclid(86400) - day(2026, 12, 7))
            .collect();
        assert_eq!(
            days,
            vec![0, 2, 4, 7, 9],
            "Mon 7, Wed 9, Fri 11, Mon 14, Wed 16"
        );
    }

    #[test]
    fn rrule_weekly_interval_far_start() {
        // started years ago: window jump must keep the 2-week phase
        let ics = wrap("BEGIN:VEVENT\r\nUID:b\r\nDTSTART:20200106T090000Z\r\nDTEND:20200106T093000Z\r\nRRULE:FREQ=WEEKLY;INTERVAL=2\r\nSUMMARY:B\r\nEND:VEVENT\r\n");
        let e = ev(&ics, day(2026, 12, 1), day(2026, 12, 31));
        assert!(!e.is_empty());
        for x in &e {
            let w = (x.start.div_euclid(86400) - day(2020, 1, 6)) / 7;
            assert_eq!(w % 2, 0);
            assert_eq!(weekday(x.start.div_euclid(86400)), 0);
        }
    }

    #[test]
    fn rrule_monthly_and_yearly() {
        let ics = wrap(
            "BEGIN:VEVENT\r\nUID:m1\r\nDTSTART;VALUE=DATE:20260115\r\nRRULE:FREQ=MONTHLY\r\nSUMMARY:Rent\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:m2\r\nDTSTART:20260106T100000Z\r\nDTEND:20260106T110000Z\r\nRRULE:FREQ=MONTHLY;BYDAY=1TU\r\nSUMMARY:FirstTue\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:m3\r\nDTSTART:20260131T100000Z\r\nDTEND:20260131T110000Z\r\nRRULE:FREQ=MONTHLY\r\nSUMMARY:Day31\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:y\r\nDTSTART;VALUE=DATE:20200229\r\nRRULE:FREQ=YEARLY\r\nSUMMARY:Leap\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:b\r\nDTSTART;VALUE=DATE:19900312\r\nRRULE:FREQ=YEARLY\r\nSUMMARY:Bday\r\nEND:VEVENT\r\n",
        );
        let e = ev(&ics, day(2026, 12, 1), day(2027, 4, 1));
        let dates = |t: &str| -> Vec<(i64, i64, i64)> {
            e.iter()
                .filter(|x| x.title == t)
                .map(|x| civil_from_days(x.start.div_euclid(86400)))
                .collect()
        };
        assert_eq!(
            dates("Rent"),
            vec![(2026, 12, 15), (2027, 1, 15), (2027, 2, 15), (2027, 3, 15)]
        );
        assert_eq!(
            dates("FirstTue"),
            vec![(2026, 12, 1), (2027, 1, 5), (2027, 2, 2), (2027, 3, 2)]
        );
        assert_eq!(
            dates("Day31"),
            vec![(2026, 12, 31), (2027, 1, 31), (2027, 3, 31)],
            "months without a 31st are skipped"
        );
        assert_eq!(dates("Leap"), vec![]);
        assert_eq!(dates("Bday"), vec![(2027, 3, 12)]);
    }

    #[test]
    fn recurrence_override_and_cancelled() {
        let ics = wrap(
            "BEGIN:VEVENT\r\nUID:s\r\nDTSTART:20261201T100000Z\r\nDTEND:20261201T110000Z\r\nRRULE:FREQ=DAILY;COUNT=3\r\nSUMMARY:Series\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID:20261202T100000Z\r\nDTSTART:20261202T150000Z\r\nDTEND:20261202T160000Z\r\nSUMMARY:Moved\r\nEND:VEVENT\r\n\
             BEGIN:VEVENT\r\nUID:x\r\nSTATUS:CANCELLED\r\nDTSTART:20261201T100000Z\r\nSUMMARY:Gone\r\nEND:VEVENT\r\n",
        );
        let e = ev(&ics, day(2026, 12, 1), day(2026, 12, 10));
        let titles: Vec<&str> = e.iter().map(|x| x.title.as_str()).collect();
        assert_eq!(titles, vec!["Series", "Moved", "Series"]);
        assert_eq!(e[1].start.rem_euclid(86400), 15 * 3600);
    }

    #[test]
    fn multi_day_all_day_visible_mid_span_and_alarm_ignored() {
        let ics = wrap("BEGIN:VEVENT\r\nUID:t\r\nDTSTART;VALUE=DATE:20261208\r\nDTEND;VALUE=DATE:20261212\r\nSUMMARY:Conf\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nSUMMARY:alarm text\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\nEND:VEVENT\r\n");
        let e = ev(&ics, day(2026, 12, 10), day(2026, 12, 11));
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].title, "Conf");
    }

    #[test]
    fn duration_and_garbage() {
        assert_eq!(parse_duration("PT1H30M"), Some(5400));
        assert_eq!(parse_duration("P1DT2H"), Some(93600));
        assert_eq!(parse_duration("P1W"), Some(604800));
        assert_eq!(parse_duration("1H"), None);
        assert!(parse_ics("not a calendar at all\n\n:::").events.is_empty());
        let ics = wrap("BEGIN:VEVENT\r\nUID:g\r\nDTSTART:20261210T100000Z\r\nDURATION:PT45M\r\nSUMMARY:D\r\nEND:VEVENT\r\n");
        assert_eq!(
            ev(&ics, day(2026, 12, 10), day(2026, 12, 11))[0].end
                - ev(&ics, day(2026, 12, 10), day(2026, 12, 11))[0].start,
            2700
        );
    }

    #[test]
    fn vtodo_due_dtstart_and_completed_ignored() {
        let ics = wrap(
            "BEGIN:VTODO\r\nUID:t1\r\nDUE:20261210T140000Z\r\nSUMMARY:Pay invoice\r\nSTATUS:NEEDS-ACTION\r\nEND:VTODO\r\n\
             BEGIN:VTODO\r\nUID:t2\r\nDUE;VALUE=DATE:20261211\r\nSUMMARY:Submit report\r\nEND:VTODO\r\n\
             BEGIN:VTODO\r\nUID:t3\r\nDTSTART:20261210T160000Z\r\nSUMMARY:Review PR\r\nSTATUS:IN-PROCESS\r\nEND:VTODO\r\n\
             BEGIN:VTODO\r\nUID:t4\r\nDUE:20261210T180000Z\r\nSUMMARY:Already done\r\nSTATUS:COMPLETED\r\nEND:VTODO\r\n\
             BEGIN:VTODO\r\nUID:t5\r\nDUE:20261210T190000Z\r\nSUMMARY:Cancelled task\r\nSTATUS:CANCELLED\r\nEND:VTODO\r\n",
        );
        let d = day(2026, 12, 10);
        let items = ev(&ics, d, d + 3);
        assert_eq!(
            items.len(),
            3,
            "completed and cancelled VTODOs must be ignored"
        );
        let by = |t: &str| items.iter().find(|x| x.title == t).expect(t);
        let t1 = by("Pay invoice");
        assert!(t1.is_task);
        assert!(!t1.all_day);
        assert_eq!(t1.start, d * 86400 + 14 * 3600);
        assert_eq!(t1.end - t1.start, 1800);
        let t2 = by("Submit report");
        assert!(t2.is_task);
        assert!(t2.all_day);
        assert_eq!(t2.start, (d + 1) * 86400);
        let t3 = by("Review PR");
        assert!(t3.is_task);
        assert!(!t3.all_day);
        assert_eq!(t3.start, d * 86400 + 16 * 3600);
    }
}
