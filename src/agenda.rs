//! Agenda page: Google Calendar (list/create/edit/delete) + unread Gmail inbox (read, mark read, open).
//! Network only while the island is open on this page or on explicit refresh; last result cached on disk.
#[path = "agenda_api.rs"]
mod api;
#[path = "agenda_parse.rs"]
mod parse;
#[path = "agenda_time.rs"]
mod time;

use crate::settings::{data_dir, is_pt, t};
use crate::shell::Shell;
use crate::{AgendaRow, AgendaState, DayEv, MailRow, MainWindow, Nav};
use api::{ApiErr, EventInput};
use parse::{event_day, Event, Mail};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use time::*;

const STALE_OPEN_SECS: i64 = 60;
const STALE_LIVE_SECS: i64 = 300;
static CANCEL: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Deserialize, Default, Clone)]
struct Cache {
    events: Vec<Event>,
    mails: Vec<Mail>,
    fetched: i64,
}

#[derive(Default)]
struct St {
    stage: i32, // 0 setup, 1 waiting for browser, 2 connected
    cache: Cache,
    inflight: u32,
    err: String,
    seq: u64,
    applied: u64,
    was_active: bool,
    last_pt: bool,
    last_render: i64,
    demo: bool,
    next_demo_id: u32,
    timer: Timer,
}

thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

fn st<R>(f: impl FnOnce(&mut St) -> R) -> R {
    ST.with(|s| f(&mut s.borrow_mut()))
}

fn cache_path() -> std::path::PathBuf {
    data_dir().join("agenda-cache.json")
}

fn save_cache(c: &Cache) {
    if let Ok(j) = serde_json::to_string(c) {
        let _ = std::fs::write(cache_path(), j);
    }
}

// ---------- rendering ----------

const DAYS_EN: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const DAYS_PT: [&str; 7] = ["seg", "ter", "qua", "qui", "sex", "sáb", "dom"];
const MON_EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MON_PT: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];

fn short_date(day: i64) -> String {
    let (_, m, d) = civil_from_days(day);
    let mi = (m - 1) as usize;
    if is_pt() { format!("{} {}", d, MON_PT[mi]) } else { format!("{} {}", d, MON_EN[mi]) }
}

fn day_label(day: i64, today: i64) -> String {
    match day - today {
        0 => t("Today", "Hoje").into(),
        1 => t("Tomorrow", "Amanhã").into(),
        _ => {
            let wd = weekday(day);
            if is_pt() { format!("{}, {}", DAYS_PT[wd], short_date(day)) } else { format!("{} {}", DAYS_EN[wd], short_date(day)) }
        }
    }
}

fn build_rows(events: &[Event], now: i64, off: i64) -> Vec<AgendaRow> {
    let today = (now + off).div_euclid(86400);
    let mut evs: Vec<(i64, &Event)> = events.iter().map(|e| (event_day(e, off).max(today), e)).collect();
    evs.sort_by_key(|(d, e)| (*d, !e.all_day, e.start));
    let mut rows = vec![];
    let hdr = |day: i64| AgendaRow { kind: 0, title: day_label(day, today).into(), live: day == today, ..Default::default() };
    if !evs.iter().any(|(d, _)| *d == today) {
        rows.push(hdr(today));
        rows.push(AgendaRow { kind: 2, title: t("Nothing scheduled", "Nada agendado").into(), ..Default::default() });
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
            let (a, b) = ((e.start + off).rem_euclid(86400) / 60, (e.end + off).rem_euclid(86400) / 60);
            if e.end > e.start { format!("{} – {}", fmt_hm(a), fmt_hm(b)) } else { fmt_hm(a) }
        };
        rows.push(AgendaRow {
            kind: 1,
            id: e.id.as_str().into(),
            title: e.title.as_str().into(),
            time: time.into(),
            place: e.place.as_str().into(),
            live: !e.all_day && e.start <= now && now < e.end,
            past: !e.all_day && e.end <= now,
        });
    }
    rows
}

/// Today's events for the Home agenda widget: all-day ones first, timed ones with side-by-side column slots for overlaps.
fn build_day(events: &[Event], now: i64, off: i64) -> Vec<DayEv> {
    let today = (now + off).div_euclid(86400);
    let mut out: Vec<DayEv> = vec![];
    for e in events.iter().filter(|e| e.all_day && e.start.div_euclid(86400) <= today && (e.end - 1).div_euclid(86400).max(e.start.div_euclid(86400)) >= today) {
        out.push(DayEv { title: e.title.as_str().into(), place: e.place.as_str().into(), time: t("All day", "Dia todo").into(), all_day: true, ncols: 1, ..Default::default() });
    }
    let mut timed: Vec<&Event> = events.iter().filter(|e| !e.all_day && event_day(e, off) == today).collect();
    timed.sort_by_key(|e| (e.start, e.end));
    let first = out.len();
    let (mut cluster, mut ends): (usize, Vec<i32>) = (first, vec![]);
    for e in timed {
        let a = (((e.start + off) - today * 86400) / 60).clamp(0, 1439) as i32;
        let b = (((e.end + off) - today * 86400) / 60).clamp(0, 1440).max(a as i64 + 15) as i32;
        let label = if e.end > e.start { format!("{} – {}", fmt_hm(a as i64), fmt_hm((b % 1440) as i64)) } else { fmt_hm(a as i64) };
        if !ends.is_empty() && ends.iter().all(|&x| x <= a) {
            for d in &mut out[cluster..] { d.ncols = ends.len() as i32; }
            cluster = out.len();
            ends.clear();
        }
        let col = match ends.iter().position(|&x| x <= a) { Some(c) => { ends[c] = b; c } None => { ends.push(b); ends.len() - 1 } };
        out.push(DayEv {
            title: e.title.as_str().into(), place: e.place.as_str().into(), time: label.into(), all_day: false, start: a, end: b,
            live: e.start <= now && now < e.end, past: e.end <= now, col: col as i32, ncols: 1,
        });
    }
    for d in &mut out[cluster..] { d.ncols = ends.len().max(1) as i32; }
    out
}

fn build_mails(mails: &[Mail], now: i64, off: i64) -> Vec<MailRow> {
    let today = (now + off).div_euclid(86400);
    mails
        .iter()
        .map(|m| {
            let day = (m.ts + off).div_euclid(86400);
            let when = if day == today { fmt_hm((m.ts + off).rem_euclid(86400) / 60) } else { short_date(day) };
            MailRow { id: m.id.as_str().into(), from: m.from.as_str().into(), subject: m.subject.as_str().into(), snippet: m.snippet.as_str().into(), when: when.into() }
        })
        .collect()
}

fn render(ui: &MainWindow) {
    let (stage, busy, err, cache) = st(|s| {
        s.last_pt = is_pt();
        s.last_render = api::now();
        (s.stage, s.inflight > 0, s.err.clone(), s.cache.clone())
    });
    let g = ui.global::<AgendaState>();
    let n = api::now();
    let off = api::offset_at(n);
    g.set_stage(stage);
    g.set_busy(busy);
    g.set_error(err.into());
    g.set_rows(ModelRc::new(VecModel::from(build_rows(&cache.events, n, off))));
    g.set_day_events(ModelRc::new(VecModel::from(build_day(&cache.events, n, off))));
    g.set_day_allday(build_day(&cache.events, n, off).iter().filter(|d| d.all_day).count() as i32);
    g.set_now_min(((n + off).rem_euclid(86400) / 60) as i32);
    g.set_mails(ModelRc::new(VecModel::from(build_mails(&cache.mails, n, off))));
    g.set_unread(cache.mails.len() as i32);
    g.set_updated_hint(if cache.fetched > 0 { format!("{} {}", t("updated", "atualizado"), fmt_hm((cache.fetched + off).rem_euclid(86400) / 60)) } else { String::new() }.into());
}

// ---------- jobs ----------

#[derive(Clone)]
enum Job {
    Fetch,
    Create(EventInput),
    Update(String, EventInput),
    Delete(String),
    MarkRead(String),
}

struct Outcome {
    events: Option<Vec<Event>>,
    mails: Option<Vec<Mail>>,
    err: Option<ApiErr>,
}

fn run_job(job: Job) -> Outcome {
    let mut err = None;
    let r = match &job {
        Job::Fetch => Ok(()),
        Job::Create(e) => api::create_event(e),
        Job::Update(id, e) => api::update_event(id, e),
        Job::Delete(id) => api::delete_event(id),
        Job::MarkRead(id) => api::mark_read(id),
    };
    if let Err(e) = r {
        err = Some(e);
    }
    let (want_events, want_mail) = match job {
        Job::Fetch => (true, true),
        Job::MarkRead(_) => (false, true),
        _ => (true, false),
    };
    let keep = |e: ApiErr, err: &mut Option<ApiErr>| {
        if !matches!(err, Some(ApiErr::Auth(_))) {
            *err = Some(e);
        }
    };
    let events = if want_events && !matches!(err, Some(ApiErr::Auth(_))) {
        api::fetch_events().map_err(|e| keep(e, &mut err)).ok()
    } else {
        None
    };
    let mails = if want_mail && !matches!(err, Some(ApiErr::Auth(_))) {
        api::fetch_mail().map_err(|e| keep(e, &mut err)).ok()
    } else {
        None
    };
    Outcome { events, mails, err }
}

fn input_to_event(id: String, i: &EventInput, old: Option<&Event>) -> Event {
    let (start, end) = if i.all_day { (i.start * 86400, (i.end + 1) * 86400) } else { (i.start, i.end) };
    Event { id, title: i.title.clone(), start, end, all_day: i.all_day, place: old.map(|e| e.place.clone()).unwrap_or_default(), link: old.map(|e| e.link.clone()).unwrap_or_default() }
}

fn demo_job(job: Job) {
    st(|s| {
        match job {
            Job::Fetch => {}
            Job::Create(i) => {
                s.next_demo_id += 1;
                let e = input_to_event(format!("new{}", s.next_demo_id), &i, None);
                s.cache.events.push(e);
            }
            Job::Update(id, i) => {
                if let Some(e) = s.cache.events.iter_mut().find(|e| e.id == id) {
                    *e = input_to_event(id, &i, Some(e));
                }
            }
            Job::Delete(id) => s.cache.events.retain(|e| e.id != id),
            Job::MarkRead(id) => s.cache.mails.retain(|m| m.id != id),
        }
        s.cache.fetched = api::now();
    });
}

fn spawn(ui: &MainWindow, job: Job) {
    if st(|s| s.demo) {
        demo_job(job);
        render(ui);
        return;
    }
    let seq = st(|s| {
        s.inflight += 1;
        s.seq += 1;
        s.err.clear();
        s.seq
    });
    render(ui);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let out = run_job(job);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            apply(&ui, seq, out);
        });
    });
}

fn apply(ui: &MainWindow, seq: u64, out: Outcome) {
    let auth_lost = matches!(out.err, Some(ApiErr::Auth(_)));
    st(|s| {
        s.inflight = s.inflight.saturating_sub(1);
        if seq >= s.applied {
            s.applied = seq;
            let mut touched = false;
            if let Some(e) = out.events {
                s.cache.events = e;
                touched = true;
            }
            if let Some(m) = out.mails {
                s.cache.mails = m;
                touched = true;
            }
            if touched {
                s.cache.fetched = api::now();
                save_cache(&s.cache);
            }
        }
        match &out.err {
            Some(ApiErr::Auth(m)) => {
                s.stage = 0;
                s.err = format!("{} ({m})", t("Google session expired. Connect again.", "Sessão do Google expirou. Conecte novamente."));
            }
            Some(ApiErr::Net(m)) => s.err = m.clone(),
            None => {}
        }
    });
    if auth_lost {
        api::disconnect();
    }
    render(ui);
}

fn maybe_fetch(ui: &MainWindow, max_age: i64) {
    let go = st(|s| s.stage == 2 && !s.demo && s.inflight == 0 && api::now() - s.cache.fetched >= max_age);
    if go {
        spawn(ui, Job::Fetch);
    }
}

// ---------- form helpers ----------

/// Validate the event form. `to_utc` converts local wall-clock seconds to unix seconds.
fn parse_form(title: &str, date: &str, start: &str, end: &str, to_utc: impl Fn(i64) -> i64) -> Result<EventInput, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err(t("Add a title", "Adicione um título").into());
    }
    let Some(day) = parse_date(date) else { return Err(t("Date must be YYYY-MM-DD", "Data deve ser AAAA-MM-DD").into()) };
    let (start, end) = (start.trim(), end.trim());
    if start.is_empty() && end.is_empty() {
        return Ok(EventInput { title: title.into(), all_day: true, start: day, end: day });
    }
    let bad_time = || -> String { t("Time must be HH:MM", "Hora deve ser HH:MM").into() };
    let Some(sm) = parse_hm(start) else { return Err(bad_time()) };
    let em = if end.is_empty() { sm + 60 } else { parse_hm(end).ok_or_else(bad_time)? };
    if em <= sm {
        return Err(t("End must be after start", "O fim deve ser depois do início").into());
    }
    Ok(EventInput { title: title.into(), all_day: false, start: to_utc(day * 86400 + sm * 60), end: to_utc(day * 86400 + em * 60) })
}

fn set_form(ui: &MainWindow, id: &str, title: &str, date: &str, start: &str, end: &str) {
    let g = ui.global::<AgendaState>();
    g.set_form_id(id.into());
    g.set_form_title(title.into());
    g.set_form_date(date.into());
    g.set_form_start(start.into());
    g.set_form_end(end.into());
    g.set_form_error("".into());
    g.set_form_open(true);
}

// ---------- demo ----------

fn demo_cache() -> Cache {
    let n = api::now();
    let off = api::offset_at(n);
    let today = (n + off).div_euclid(86400);
    let at = |day: i64, h: i64, m: i64| api::local_to_utc(day * 86400 + h * 3600 + m * 60);
    let ev = |id: &str, title: &str, a: i64, b: i64, place: &str| Event { id: id.into(), title: title.into(), start: a, end: b, all_day: false, place: place.into(), link: String::new() };
    let allday = |id: &str, title: &str, day: i64| Event { id: id.into(), title: title.into(), start: day * 86400, end: (day + 1) * 86400, all_day: true, ..Default::default() };
    let r5 = n - n.rem_euclid(300);
    let events = vec![
        ev("d1", t("Standup", "Daily"), r5 - 3 * 3600, r5 - 3 * 3600 + 1200, ""),
        ev("d2", t("Design review", "Revisão de design"), r5 - 1200, r5 + 2400, t("Meet", "Meet")),
        ev("d3", t("Lunch with Ana", "Almoço com a Ana"), r5 + 2 * 3600, r5 + 3 * 3600, "Café Central"),
        allday("d4", t("Ana's birthday", "Aniversário da Ana"), today + 1),
        ev("d5", t("Sprint planning", "Planejamento da sprint"), at(today + 1, 10, 0), at(today + 1, 11, 30), t("Room 3", "Sala 3")),
        ev("d8", t("Sync with Bruno", "Sync com o Bruno"), r5 - 600, r5 + 1800, "Meet"),
        ev("d9", t("Code review", "Revisão de código"), r5 + 4 * 3600, r5 + 5 * 3600, ""),
        allday("d7", t("Home office", "Home office"), today),
        ev("d6", t("Dentist", "Dentista"), at(today + 3, 15, 30), at(today + 3, 16, 15), "Rua Augusta 120"),
    ];
    let m = |id: &str, from: &str, subj: &str, snip: &str, ago: i64| Mail { id: id.into(), from: from.into(), subject: subj.into(), snippet: snip.into(), ts: n - ago };
    let mails = vec![
        m("m1", "Ada Lovelace", t("Notes from today's call", "Notas da call de hoje"), t("Hi! Attaching the summary and the three open questions we left for Friday.", "Oi! Segue o resumo e as três dúvidas que ficaram para sexta."), 600),
        m("m2", "GitHub", t("[notch] Pull request merged", "[notch] Pull request mesclado"), t("Your pull request #42 was merged into main by a maintainer.", "Seu pull request #42 foi mesclado na main por um mantenedor."), 3 * 3600),
        m("m3", "Bruno Costa", t("Invoice for December", "Fatura de dezembro"), t("Hello, the invoice is attached. Let me know if anything looks off.", "Olá, a fatura está em anexo. Me avise se algo estiver errado."), 26 * 3600),
        m("m4", "Cafe Newsletter", t("Your weekly roast", "Seu café da semana"), t("This week: a washed Ethiopian and a few brewing tips.", "Nesta semana: um etíope lavado e algumas dicas de preparo."), 50 * 3600),
    ];
    Cache { events, mails, fetched: n }
}

// ---------- init ----------

pub fn init(ui: &MainWindow, shell: &Shell) {
    let demo = std::env::var("NOTCH_DEMO").is_ok_and(|v| v == "1");
    let cached: Cache = std::fs::read_to_string(cache_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let connected = api::has_token();
    st(|s| {
        s.demo = demo;
        s.cache = if demo { demo_cache() } else if connected { cached } else { Cache::default() };
        s.stage = if demo || connected { 2 } else { 0 };
    });
    let creds = api::load_creds();
    let g = ui.global::<AgendaState>();
    g.set_client_id(creds.client_id.into());
    g.set_client_secret(creds.client_secret.into());
    render(ui);

    let w = ui.as_weak();
    g.on_opened(move || {
        if let Some(ui) = w.upgrade() {
            render(&ui);
            maybe_fetch(&ui, STALE_OPEN_SECS);
        }
    });
    let w = ui.as_weak();
    g.on_refresh(move || {
        if let Some(ui) = w.upgrade() {
            if st(|s| s.stage == 2 && s.inflight == 0) {
                spawn(&ui, Job::Fetch);
            }
        }
    });

    let w = ui.as_weak();
    g.on_connect(move |id, secret| {
        let Some(ui) = w.upgrade() else { return };
        if id.trim().is_empty() {
            st(|s| s.err = t("Enter your client ID", "Informe o ID do cliente").into());
            render(&ui);
            return;
        }
        CANCEL.store(false, Ordering::SeqCst);
        st(|s| {
            s.stage = 1;
            s.err.clear();
        });
        render(&ui);
        let (id, secret, w2) = (id.to_string(), secret.to_string(), ui.as_weak());
        std::thread::spawn(move || {
            let r = api::connect(&id, &secret, &CANCEL);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = w2.upgrade() else { return };
                match r {
                    Ok(()) => {
                        st(|s| s.stage = 2);
                        spawn(&ui, Job::Fetch);
                    }
                    Err(e) => {
                        st(|s| {
                            s.stage = 0;
                            s.err = e.msg().to_string();
                        });
                        render(&ui);
                    }
                }
            });
        });
    });
    let w = ui.as_weak();
    g.on_cancel_connect(move || {
        CANCEL.store(true, Ordering::SeqCst);
        if let Some(ui) = w.upgrade() {
            st(|s| s.stage = 0);
            render(&ui);
        }
    });
    let w = ui.as_weak();
    g.on_disconnect(move || {
        let Some(ui) = w.upgrade() else { return };
        api::disconnect();
        let _ = std::fs::remove_file(cache_path());
        st(|s| {
            s.cache = Cache::default();
            s.stage = 0;
            s.err.clear();
            s.demo = false;
        });
        ui.global::<AgendaState>().set_form_open(false);
        render(&ui);
    });

    let w = ui.as_weak();
    g.on_begin_new(move || {
        let Some(ui) = w.upgrade() else { return };
        let n = api::now();
        let local = n + api::offset_at(n);
        let (day, h) = (local.div_euclid(86400), local.rem_euclid(86400) / 3600);
        let (a, b) = if h >= 22 { (22 * 60, 23 * 60) } else { ((h + 1) * 60, (h + 2) * 60) };
        set_form(&ui, "", "", &fmt_date(day), &fmt_hm(a), &fmt_hm(b));
    });
    let w = ui.as_weak();
    g.on_begin_edit(move |id| {
        let Some(ui) = w.upgrade() else { return };
        let Some(e) = st(|s| s.cache.events.iter().find(|e| e.id == id.as_str()).cloned()) else { return };
        let off = api::offset_at(e.start);
        if e.all_day {
            set_form(&ui, &e.id, &e.title, &fmt_date(e.start.div_euclid(86400)), "", "");
        } else {
            let l = e.start + off;
            let end_m = (e.end + api::offset_at(e.end)).rem_euclid(86400) / 60;
            set_form(&ui, &e.id, &e.title, &fmt_date(l.div_euclid(86400)), &fmt_hm(l.rem_euclid(86400) / 60), &fmt_hm(end_m));
        }
    });
    let w = ui.as_weak();
    g.on_save_event(move |id, title, date, start, end| {
        let Some(ui) = w.upgrade() else { return };
        match parse_form(&title, &date, &start, &end, api::local_to_utc) {
            Err(m) => ui.global::<AgendaState>().set_form_error(m.into()),
            Ok(input) => {
                ui.global::<AgendaState>().set_form_open(false);
                spawn(&ui, if id.is_empty() { Job::Create(input) } else { Job::Update(id.to_string(), input) });
            }
        }
    });
    let w = ui.as_weak();
    g.on_delete_event(move |id| {
        let Some(ui) = w.upgrade() else { return };
        ui.global::<AgendaState>().set_form_open(false);
        st(|s| s.cache.events.retain(|e| e.id != id.as_str()));
        spawn(&ui, Job::Delete(id.to_string()));
    });
    g.on_open_event(move |id| {
        if let Some(l) = st(|s| s.cache.events.iter().find(|e| e.id == id.as_str()).map(|e| e.link.clone())) {
            api::open_url(&l);
        }
    });
    let w = ui.as_weak();
    g.on_mark_read(move |id| {
        let Some(ui) = w.upgrade() else { return };
        st(|s| s.cache.mails.retain(|m| m.id != id.as_str()));
        spawn(&ui, Job::MarkRead(id.to_string()));
    });
    g.on_open_mail(move |id| {
        let safe: String = id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        if !safe.is_empty() && !st(|s| s.demo) {
            api::open_url(&format!("https://mail.google.com/mail/u/0/#inbox/{safe}"));
        }
    });
    let sh = shell.clone();
    g.on_focus_input(move |on| sh.set_text_focus(on));

    // Network gate: the 2 s ticker exists only while the island is open on this page (it also keeps
    // relative text fresh). Closed or on another page it is stopped, so nothing wakes the event loop.
    let w = ui.as_weak();
    st(|s| s.timer = Timer::default());
    shell.on_view_change(move |ui| {
        let nav = ui.global::<Nav>();
        let active = nav.get_open() && nav.get_page() == 6;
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
            let was = st(|s| std::mem::replace(&mut s.was_active, true));
            maybe_fetch(&ui, if was { STALE_LIVE_SECS } else { STALE_OPEN_SECS });
            if st(|s| s.last_pt != is_pt() || api::now() - s.last_render >= 30) {
                render(&ui);
            }
        };
        tick();
        let t = tick.clone();
        st(|s| s.timer.start(TimerMode::Repeated, Duration::from_secs(2), t));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_validation() {
        let id = |x: i64| x;
        let e = parse_form(" Lunch ", "2026-12-09", "12:00", "13:30", id).unwrap();
        assert_eq!((e.title.as_str(), e.all_day, e.end - e.start), ("Lunch", false, 5400));
        let e = parse_form("Trip", "2026-12-09", "", "", id).unwrap();
        assert!(e.all_day);
        let e = parse_form("Call", "2026-12-09", "9:00", "", id).unwrap();
        assert_eq!(e.end - e.start, 3600);
        assert!(parse_form("", "2026-12-09", "", "", id).is_err());
        assert!(parse_form("x", "09/12/2026", "", "", id).is_err());
        assert!(parse_form("x", "2026-12-09", "25:00", "", id).is_err());
        assert!(parse_form("x", "2026-12-09", "10:00", "09:00", id).is_err());
        assert!(parse_form("x", "2026-12-09", "", "09:00", id).is_err());
    }

    #[test]
    fn rows_group_by_day() {
        let day = days_from_civil(2026, 12, 9);
        let now = day * 86400 + 12 * 3600;
        let mk = |id: &str, s: i64, e: i64, all: bool| Event { id: id.into(), title: id.into(), start: s, end: e, all_day: all, ..Default::default() };
        let evs = vec![mk("later", now + 7200, now + 9000, false), mk("live", now - 600, now + 600, false), mk("tom", now + 86400, now + 90000, false), mk("ad", (day + 1) * 86400, (day + 2) * 86400, true)];
        let rows = build_rows(&evs, now, 0);
        let kinds: Vec<(i32, String)> = rows.iter().map(|r| (r.kind, r.id.to_string())).collect();
        assert_eq!(kinds.iter().map(|k| k.0).collect::<Vec<_>>(), vec![0, 1, 1, 0, 1, 1]);
        assert_eq!(kinds[1].1, "live");
        assert!(rows[1].live);
        assert_eq!(kinds[4].1, "ad"); // all-day first within its day
        assert_eq!(rows[2].time.as_str(), "14:00 – 14:30");
        // empty today still gets a header + placeholder
        assert_eq!(build_rows(&[], now, 0).iter().map(|r| r.kind).collect::<Vec<_>>(), vec![0, 2]);
    }
}
