//! Agenda: calendar links (iCal / ICS URLs the user pastes) shown on the Agenda page and the Home widgets.
//! Network only for the pasted URLs, only while the island is open on Home/Agenda or on explicit refresh; the last
//! downloaded ICS is cached on disk so everything keeps working offline.
#[path = "agenda_api.rs"]
pub(crate) mod api;
#[path = "agenda_parse.rs"]
mod parse;
#[path = "agenda_time.rs"]
mod time;

use crate::settings::{data_dir, is_pt, t};
use crate::shell::Shell;
use crate::{AgendaRow, AgendaState, DayEv, LinkRow, MainWindow, MultiDayCol, Nav};
use parse::{event_day, Calendar, Event};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::time::Duration;
use time::*;

/// Minimum age of a downloaded calendar before the next automatic refresh.
const REFRESH_SECS: i64 = 15 * 60;
/// Minimum gap between two download attempts (also after a failure).
const RETRY_SECS: i64 = 60;
const MAX_LINKS: usize = 3;
/// How many days ahead occurrences are expanded.
const WINDOW_DAYS: i64 = 30;

#[derive(Serialize, Deserialize, Default, Clone)]
struct Link {
    name: String,
    url: String,
}

/// Last downloaded ICS text of one link (cached on disk).
#[derive(Serialize, Deserialize, Default, Clone)]
struct Raw {
    url: String,
    fetched: i64,
    ics: String,
}

#[derive(Default)]
struct St {
    links: Vec<Link>,
    raw: Vec<Raw>,
    cals: Vec<(String, Calendar)>,
    inflight: u32,
    err: String,
    last_attempt: i64,
    was_active: bool,
    last_pt: bool,
    last_render: i64,
    demo: bool,
    demo_events: Vec<Event>,
    timer: Timer,
    shift: i64,     // day shown by the day view, days after today
    view_days: i32, // 1, 3, 5, or 7
}

thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

fn st<R>(f: impl FnOnce(&mut St) -> R) -> R {
    ST.with(|s| f(&mut s.borrow_mut()))
}

fn links_path() -> std::path::PathBuf {
    data_dir().join("calendars.json")
}

fn cache_path() -> std::path::PathBuf {
    data_dir().join("ical-cache.json")
}

fn save_links(l: &[Link]) {
    if let Ok(j) = serde_json::to_string_pretty(l) {
        let _ = std::fs::write(links_path(), j);
    }
}

fn save_cache(r: &[Raw]) {
    if let Ok(j) = serde_json::to_string(r) {
        let _ = std::fs::write(cache_path(), j);
    }
}

// ---------- rendering ----------

const DAYS_EN: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const DAYS_PT: [&str; 7] = ["seg", "ter", "qua", "qui", "sex", "sáb", "dom"];
const DAYS_PT_CAP: [&str; 7] = ["Seg", "Ter", "Qua", "Qui", "Sex", "Sáb", "Dom"];
const MON_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MON_PT: [&str; 12] = [
    "jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez",
];

fn short_date(day: i64) -> String {
    let (_, m, d) = civil_from_days(day);
    let mi = (m - 1) as usize;
    if is_pt() {
        format!("{} {}", d, MON_PT[mi])
    } else {
        format!("{} {}", d, MON_EN[mi])
    }
}

fn day_label(day: i64, today: i64) -> String {
    match day - today {
        0 => t("Today", "Hoje").into(),
        1 => t("Tomorrow", "Amanhã").into(),
        _ => {
            let wd = weekday(day);
            if is_pt() {
                format!("{}, {}", DAYS_PT[wd], short_date(day))
            } else {
                format!("{} {}", DAYS_EN[wd], short_date(day))
            }
        }
    }
}

fn build_rows(events: &[Event], now: i64, off: i64) -> Vec<AgendaRow> {
    let today = (now + off).div_euclid(86400);
    let mut evs: Vec<(i64, &Event)> = events
        .iter()
        .map(|e| (event_day(e, off).max(today), e))
        .collect();
    evs.sort_by_key(|(d, e)| (*d, !e.all_day, e.start));
    let mut rows = vec![];
    let hdr = |day: i64| AgendaRow {
        kind: 0,
        title: day_label(day, today).into(),
        live: day == today,
        ..Default::default()
    };
    if !evs.iter().any(|(d, _)| *d == today) {
        rows.push(hdr(today));
        rows.push(AgendaRow {
            kind: 2,
            title: t("Nothing scheduled", "Nada agendado").into(),
            ..Default::default()
        });
    }
    let mut cur = None;
    for (d, e) in evs {
        if cur != Some(d) {
            rows.push(hdr(d));
            cur = Some(d);
        }
        let time = if e.all_day {
            t("All day", "Dia todo").to_string()
        } else {
            let (a, b) = (
                (e.start + off).rem_euclid(86400) / 60,
                (e.end + off).rem_euclid(86400) / 60,
            );
            if e.end > e.start {
                format!("{} – {}", fmt_hm(a), fmt_hm(b))
            } else {
                fmt_hm(a)
            }
        };
        let title = if e.is_task {
            format!("☐ {}", e.title)
        } else {
            e.title.clone()
        };
        rows.push(AgendaRow {
            kind: 1,
            title: title.into(),
            time: time.into(),
            place: e.place.as_str().into(),
            live: !e.all_day && e.start <= now && now < e.end,
            past: !e.all_day && e.end <= now,
        });
    }
    rows
}

/// Today's events for the Home agenda widget: all-day ones first, timed ones with side-by-side column slots for overlaps.
fn build_day(events: &[Event], now: i64, off: i64, shift: i64) -> Vec<DayEv> {
    let today = (now + off).div_euclid(86400) + shift;
    let mut out: Vec<DayEv> = vec![];
    for e in events.iter().filter(|e| {
        e.all_day
            && e.start.div_euclid(86400) <= today
            && (e.end - 1).div_euclid(86400).max(e.start.div_euclid(86400)) >= today
    }) {
        out.push(DayEv {
            title: e.title.as_str().into(),
            place: e.place.as_str().into(),
            time: t("All day", "Dia todo").into(),
            all_day: true,
            is_task: e.is_task,
            ncols: 1,
            ..Default::default()
        });
    }
    let mut timed: Vec<&Event> = events
        .iter()
        .filter(|e| !e.all_day && event_day(e, off) == today)
        .collect();
    timed.sort_by_key(|e| (e.start, e.end));
    let first = out.len();
    let (mut cluster, mut ends): (usize, Vec<i32>) = (first, vec![]);
    for e in timed {
        let a = (((e.start + off) - today * 86400) / 60).clamp(0, 1439) as i32;
        let b = (((e.end + off) - today * 86400) / 60)
            .clamp(0, 1440)
            .max(a as i64 + 15) as i32;
        let label = if e.end > e.start {
            format!("{} – {}", fmt_hm(a as i64), fmt_hm((b % 1440) as i64))
        } else {
            fmt_hm(a as i64)
        };
        if !ends.is_empty() && ends.iter().all(|&x| x <= a) {
            for d in &mut out[cluster..] {
                d.ncols = ends.len() as i32;
            }
            cluster = out.len();
            ends.clear();
        }
        let col = match ends.iter().position(|&x| x <= a) {
            Some(c) => {
                ends[c] = b;
                c
            }
            None => {
                ends.push(b);
                ends.len() - 1
            }
        };
        out.push(DayEv {
            title: e.title.as_str().into(),
            place: e.place.as_str().into(),
            time: label.into(),
            all_day: false,
            is_task: e.is_task,
            start: a,
            end: b,
            live: e.start <= now && now < e.end,
            past: e.end <= now,
            col: col as i32,
            ncols: 1,
        });
    }
    for d in &mut out[cluster..] {
        d.ncols = ends.len().max(1) as i32;
    }
    out
}

/// Occurrences from today on for every link, ready for the views.
fn collect_events(s: &St, n: i64, off: i64) -> Vec<Event> {
    if s.demo {
        return s.demo_events.clone();
    }
    let today = (n + off).div_euclid(86400);
    let (from, to) = (
        api::local_to_utc(today * 86400),
        api::local_to_utc((today + WINDOW_DAYS) * 86400),
    );
    let mut v: Vec<Event> = vec![];
    for l in &s.links {
        if let Some((_, c)) = s.cals.iter().find(|(u, _)| *u == l.url) {
            v.extend(c.expand(from, to, &api::local_to_utc));
        }
    }
    v.retain(|e| {
        if e.all_day {
            e.end > today * 86400 && e.start < (today + WINDOW_DAYS) * 86400
        } else {
            (e.end > from || (e.end == e.start && e.start >= from)) && e.start < to
        }
    });
    v.sort_by_key(|e| (e.start, e.end));
    v.truncate(400);
    v
}

fn build_multi_days(
    events: &[Event],
    now: i64,
    off: i64,
    shift: i64,
    count: i32,
) -> (Vec<MultiDayCol>, i32) {
    let today = (now + off).div_euclid(86400);
    let n = count.clamp(1, 7) as i64;
    let mut max_ad = 0i32;
    let cols = (0..n)
        .map(|d| {
            let day = today + shift + d;
            let wd = weekday(day);
            let (_, _, dom) = civil_from_days(day);
            let dow = if is_pt() {
                DAYS_PT_CAP[wd]
            } else {
                DAYS_EN[wd]
            };
            let evs = build_day(events, now, off, shift + d);
            let ad = evs.iter().filter(|e| e.all_day).count() as i32;
            max_ad = max_ad.max(ad);
            MultiDayCol {
                dow: dow.into(),
                day_num: dom.to_string().into(),
                is_today: day == today,
                events: ModelRc::new(VecModel::from(evs)),
            }
        })
        .collect();
    (cols, max_ad)
}

fn render(ui: &MainWindow) {
    let n = api::now();
    let off = api::offset_at(n);
    let (stage, busy, err, events, links, fetched, shift, view_days) = st(|s| {
        s.last_pt = is_pt();
        s.last_render = n;
        let links: Vec<LinkRow> = s
            .links
            .iter()
            .map(|l| {
                let cal_name = s
                    .cals
                    .iter()
                    .find(|(u, _)| *u == l.url)
                    .map(|(_, c)| c.name.clone())
                    .unwrap_or_default();
                let host = api::host_of(&l.url);
                let name = if !l.name.is_empty() {
                    l.name.clone()
                } else if !cal_name.is_empty() {
                    cal_name
                } else {
                    host.clone()
                };
                LinkRow {
                    name: name.into(),
                    host: host.into(),
                }
            })
            .collect();
        let fetched = s
            .raw
            .iter()
            .filter(|r| s.links.iter().any(|l| l.url == r.url))
            .map(|r| r.fetched)
            .max()
            .unwrap_or(0);
        let vd = if matches!(s.view_days, 1 | 3 | 5 | 7) {
            s.view_days
        } else {
            1
        };
        (
            if s.demo || !s.links.is_empty() { 2 } else { 0 },
            s.inflight > 0,
            s.err.clone(),
            collect_events(s, n, off),
            links,
            fetched,
            s.shift,
            vd,
        )
    });
    crate::meeting::update_invites(
        events
            .iter()
            .filter(|event| !event.link.is_empty() && !event.all_day && !event.is_task)
            .map(|event| crate::meeting::Invite {
                start: event.start,
                end: event.end,
                title: event.title.clone(),
                url: event.link.clone(),
            })
            .collect(),
    );
    let g = ui.global::<AgendaState>();
    g.set_stage(stage);
    g.set_busy(busy);
    g.set_error(err.into());
    g.set_rows(ModelRc::new(VecModel::from(build_rows(&events, n, off))));
    let day = build_day(&events, n, off, shift);
    g.set_day_allday(day.iter().filter(|d| d.all_day).count() as i32);
    g.set_day_events(ModelRc::new(VecModel::from(day)));
    g.set_view_days(view_days);
    let (multi_cols, max_ad) = build_multi_days(&events, n, off, shift, view_days);
    g.set_multi_max_allday(max_ad);
    g.set_multi_days(ModelRc::new(VecModel::from(multi_cols)));
    g.set_now_min(if shift == 0 {
        ((n + off).rem_euclid(86400) / 60) as i32
    } else {
        -1
    });
    g.set_day_offset(shift as i32);
    g.set_day_title(
        day_label(
            (n + off).div_euclid(86400) + shift,
            (n + off).div_euclid(86400),
        )
        .into(),
    );
    g.set_links(ModelRc::new(VecModel::from(links)));
    g.set_updated_hint(
        if fetched > 0 {
            format!(
                "{} {}",
                t("updated", "atualizado"),
                fmt_hm((fetched + off).rem_euclid(86400) / 60)
            )
        } else {
            String::new()
        }
        .into(),
    );
}

// ---------- download ----------

fn fetch_all(ui: &MainWindow) {
    let urls: Vec<String> = st(|s| s.links.iter().map(|l| l.url.clone()).collect());
    if urls.is_empty() || st(|s| s.demo) {
        return;
    }
    st(|s| {
        s.inflight += 1;
        s.last_attempt = api::now();
        s.err.clear();
    });
    render(ui);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let results: Vec<(String, Result<String, String>)> = urls
            .into_iter()
            .map(|u| {
                let r = api::fetch_ics(&u);
                (u, r)
            })
            .collect();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            apply(&ui, results);
        });
    });
}

fn apply(ui: &MainWindow, results: Vec<(String, Result<String, String>)>) {
    st(|s| {
        s.inflight = s.inflight.saturating_sub(1);
        let n = api::now();
        for (url, r) in results {
            if !s.links.iter().any(|l| l.url == url) {
                continue; // removed while downloading
            }
            match r {
                Ok(ics) => {
                    let cal = parse::parse_ics(&ics);
                    s.cals.retain(|(u, _)| *u != url);
                    s.cals.push((url.clone(), cal));
                    s.raw.retain(|r| r.url != url);
                    s.raw.push(Raw {
                        url,
                        fetched: n,
                        ics,
                    });
                }
                Err(e) => s.err = e,
            }
        }
        save_cache(&s.raw);
    });
    render(ui);
}

fn maybe_fetch(ui: &MainWindow, max_age: i64) {
    let n = api::now();
    let go = st(|s| {
        !s.demo
            && s.inflight == 0
            && !s.links.is_empty()
            && n - s.last_attempt >= RETRY_SECS
            && s.links.iter().any(|l| {
                s.raw
                    .iter()
                    .find(|r| r.url == l.url)
                    .is_none_or(|r| n - r.fetched >= max_age)
            })
    });
    if go {
        fetch_all(ui);
    }
}

// ---------- demo ----------

fn demo_events() -> Vec<Event> {
    let n = api::now();
    let off = api::offset_at(n);
    let today = (n + off).div_euclid(86400);
    let at = |day: i64, h: i64, m: i64| api::local_to_utc(day * 86400 + h * 3600 + m * 60);
    let ev = |id: &str, title: &str, a: i64, b: i64, place: &str| Event {
        id: id.into(),
        title: title.into(),
        start: a,
        end: b,
        all_day: false,
        place: place.into(),
        link: String::new(),
        is_task: false,
    };
    let allday = |id: &str, title: &str, day: i64| Event {
        id: id.into(),
        title: title.into(),
        start: day * 86400,
        end: (day + 1) * 86400,
        all_day: true,
        ..Default::default()
    };
    let r5 = n - n.rem_euclid(300);
    vec![
        ev(
            "d1",
            t("Standup", "Daily"),
            r5 - 3 * 3600,
            r5 - 3 * 3600 + 1200,
            "",
        ),
        ev(
            "d2",
            t("Design review", "Revisão de design"),
            r5 - 1200,
            r5 + 2400,
            t("Meet", "Meet"),
        ),
        ev(
            "d3",
            t("Lunch with Ana", "Almoço com a Ana"),
            r5 + 2 * 3600,
            r5 + 3 * 3600,
            "Café Central",
        ),
        allday("d4", t("Ana's birthday", "Aniversário da Ana"), today + 1),
        ev(
            "d5",
            t("Sprint planning", "Planejamento da sprint"),
            at(today + 1, 10, 0),
            at(today + 1, 11, 30),
            t("Room 3", "Sala 3"),
        ),
        ev(
            "d8",
            t("Sync with Bruno", "Sync com o Bruno"),
            r5 - 600,
            r5 + 1800,
            "Meet",
        ),
        ev(
            "d9",
            t("Code review", "Revisão de código"),
            r5 + 4 * 3600,
            r5 + 5 * 3600,
            "",
        ),
        allday("d7", t("Home office", "Home office"), today),
        ev(
            "d6",
            t("Dentist", "Dentista"),
            at(today + 3, 15, 30),
            at(today + 3, 16, 15),
            "Rua Augusta 120",
        ),
    ]
}

// ---------- init ----------

pub fn init(ui: &MainWindow, shell: &Shell) {
    let demo = std::env::var("NOTCH_DEMO").is_ok_and(|v| v == "1");
    // files of the old Google sign-in integration are no longer used
    for f in ["google.json", "google-token.bin", "agenda-cache.json"] {
        let _ = std::fs::remove_file(data_dir().join(f));
    }
    let links: Vec<Link> = std::fs::read_to_string(links_path())
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default();
    let raw: Vec<Raw> = std::fs::read_to_string(cache_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    st(|s| {
        s.demo = demo;
        if demo {
            s.demo_events = demo_events();
        }
        s.cals = raw
            .iter()
            .filter(|r| links.iter().any(|l| l.url == r.url))
            .map(|r| (r.url.clone(), parse::parse_ics(&r.ics)))
            .collect();
        s.raw = raw;
        s.links = links;
        s.view_days = crate::prefs::agenda_days();
    });
    let g = ui.global::<AgendaState>();
    render(ui);

    let w = ui.as_weak();
    g.on_opened(move || {
        if let Some(ui) = w.upgrade() {
            render(&ui);
            maybe_fetch(&ui, REFRESH_SECS);
        }
    });
    let w = ui.as_weak();
    g.on_refresh(move || {
        if let Some(ui) = w.upgrade() {
            if st(|s| s.inflight == 0) {
                fetch_all(&ui);
            }
        }
    });

    let w = ui.as_weak();
    g.on_add_link(move |url, name| {
        let Some(ui) = w.upgrade() else { return };
        let g = ui.global::<AgendaState>();
        let fail = |m: &str| g.set_link_error(m.into());
        let url = match api::normalize_url(&url) {
            Ok(u) => u,
            Err(_) => {
                return fail(t(
                    "That does not look like a calendar link",
                    "Isso não parece um link de agenda",
                ))
            }
        };
        if st(|s| s.links.iter().any(|l| l.url == url)) {
            return fail(t(
                "This calendar is already added",
                "Essa agenda já foi adicionada",
            ));
        }
        if st(|s| s.links.len()) >= MAX_LINKS {
            return fail(t(
                "You can add up to 3 calendars",
                "Você pode adicionar até 3 agendas",
            ));
        }
        let name: String = name.trim().chars().take(40).collect();
        st(|s| {
            s.demo = false;
            s.links.push(Link { name, url });
            save_links(&s.links);
            s.last_attempt = 0;
        });
        g.set_link_error("".into());
        fetch_all(&ui);
    });
    let w = ui.as_weak();
    g.on_remove_link(move |i| {
        let Some(ui) = w.upgrade() else { return };
        st(|s| {
            if (i as usize) < s.links.len() {
                let l = s.links.remove(i as usize);
                s.raw.retain(|r| r.url != l.url);
                s.cals.retain(|(u, _)| *u != l.url);
                save_links(&s.links);
                save_cache(&s.raw);
            }
            s.err.clear();
        });
        render(&ui);
    });
    let w = ui.as_weak();
    g.on_shift_day(move |d| {
        let Some(ui) = w.upgrade() else { return };
        st(|s| s.shift = (s.shift + d as i64).clamp(0, WINDOW_DAYS - 1));
        ui.global::<AgendaState>().set_scroll_h(0);
        render(&ui);
    });
    g.on_open_mail(|| api::open_url("https://mail.google.com"));
    g.on_new_event(|| api::open_url("https://calendar.google.com/calendar/render?action=TEMPLATE"));
    {
        let w = ui.as_weak();
        g.on_set_view_days(move |d| {
            let Some(ui) = w.upgrade() else { return };
            let vd = match d {
                1 | 3 | 5 | 7 => d,
                _ => 1,
            };
            st(|s| s.view_days = vd);
            crate::prefs::set_agenda_days(vd, &ui);
            render(&ui);
        });
    }
    let sh = shell.clone();
    g.on_focus_input(move |on| sh.set_text_focus(on));

    // Network gate: the 2 s ticker exists only while the island is open on Home or Agenda (it also keeps the "now" marker
    // fresh and downloads a link again once it is 15 minutes old). Closed or on another page it is stopped, so nothing wakes
    // the event loop.
    let w = ui.as_weak();
    st(|s| s.timer = Timer::default());
    shell.on_view_change(move |ui| {
        let nav = ui.global::<Nav>();
        let active = nav.get_open() && (nav.get_page() == 6 || nav.get_page() == 0);
        if !nav.get_open() {
            // closing the island puts the day view back on today
            ui.global::<AgendaState>().set_scroll_h(0);
            if st(|s| std::mem::replace(&mut s.shift, 0)) != 0 {
                render(ui);
            }
        }
        if !active {
            st(|s| {
                s.timer.stop();
                s.was_active = false;
            });
            return;
        }
        if st(|s| s.timer.running()) {
            return;
        }
        let w = w.clone();
        let tick = move || {
            let Some(ui) = w.upgrade() else { return };
            st(|s| s.was_active = true);
            maybe_fetch(&ui, REFRESH_SECS);
            if st(|s| s.last_pt != is_pt() || api::now() - s.last_render >= 30) {
                render(&ui);
            }
        };
        tick();
        let t = tick.clone();
        st(|s| {
            s.timer
                .start(TimerMode::Repeated, Duration::from_secs(2), t)
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_group_by_day() {
        let day = days_from_civil(2026, 12, 9);
        let now = day * 86400 + 12 * 3600;
        let mk = |id: &str, s: i64, e: i64, all: bool| Event {
            id: id.into(),
            title: id.into(),
            start: s,
            end: e,
            all_day: all,
            ..Default::default()
        };
        let evs = vec![
            mk("later", now + 7200, now + 9000, false),
            mk("live", now - 600, now + 600, false),
            mk("tom", now + 86400, now + 90000, false),
            mk("ad", (day + 1) * 86400, (day + 2) * 86400, true),
        ];
        let rows = build_rows(&evs, now, 0);
        let kinds: Vec<(i32, String)> =
            rows.iter().map(|r| (r.kind, r.title.to_string())).collect();
        assert_eq!(
            kinds.iter().map(|k| k.0).collect::<Vec<_>>(),
            vec![0, 1, 1, 0, 1, 1]
        );
        assert_eq!(kinds[1].1, "live");
        assert!(rows[1].live);
        assert_eq!(kinds[4].1, "ad"); // all-day first within its day
        assert_eq!(rows[2].time.as_str(), "14:00 – 14:30");
        // empty today still gets a header + placeholder
        assert_eq!(
            build_rows(&[], now, 0)
                .iter()
                .map(|r| r.kind)
                .collect::<Vec<_>>(),
            vec![0, 2]
        );
    }

    #[test]
    fn collects_from_cached_calendar() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART;VALUE=DATE:20300101\r\nRRULE:FREQ=DAILY\r\nSUMMARY:Daily all-day\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let url = "https://example.com/a.ics".to_string();
        let s = St {
            links: vec![Link {
                name: String::new(),
                url: url.clone(),
            }],
            cals: vec![(url, parse::parse_ics(ics))],
            ..Default::default()
        };
        // far-future start: nothing today
        assert!(collect_events(&s, 1_800_000_000, 0).is_empty());
        let started = St {
            cals: vec![(
                s.links[0].url.clone(),
                parse::parse_ics(&ics.replace("20300101", "20200101")),
            )],
            links: s.links.clone(),
            ..Default::default()
        };
        let ev = collect_events(&started, 1_800_000_000, 0);
        assert!(ev.len() >= 30 && ev.iter().all(|e| e.all_day));
    }
}
