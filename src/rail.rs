//! What the rail shows: which cells exist, and the content of the glance bubble for each.
//! Cells bind to the live globals in ui/rail.slint; a glance is a snapshot built here, so its height is known before it is
//! drawn. Timers run only for cells that are on screen (see docs/PRIVACY-AND-BATTERY.md).
use std::cell::{Cell, RefCell};
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};

use crate::dock::Rect;
use crate::settings::t;
use crate::shell::Shell;
use crate::{
    AgendaState, AgentItem, AgentsState, ControlsState, GlanceAction, GlanceRow, HomeData,
    HomeState, MainWindow, MusicState, Rail, RailAgent, RailCell, RailItem, RemindersState,
    ShelfState, TimerState, WeatherState, ZonesState,
};

pub const CLOCK: i32 = 20;
const WEATHER: i32 = 21;
const BATTERY: i32 = 22;
const AGENTS: i32 = 9;
const SETTINGS: i32 = 5;

/// Every cell the user can put on the rail: saved id and kind (the page number, or one of the constants above).
const CATALOG: [(&str, i32); 11] = [
    ("home", 0),
    ("clock", CLOCK),
    ("weather", WEATHER),
    ("agents", AGENTS),
    ("music", 1),
    ("timer", 2),
    ("agenda", 6),
    ("reminders", 3),
    ("clipboard", 4),
    ("controls", 7),
    ("battery", BATTERY),
];
/// How often to see whether an agent is due for its background sync (`agents::background_sync` decides), whether the rail
/// is showing or not, so it never comes out with old numbers.
const AGENTS_EVERY: Duration = Duration::from_secs(60);

thread_local! {
    static ITEMS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static AGENTS_OFF: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    static CLOCK_T: Timer = Timer::default();
    static AGENTS_T: Timer = Timer::default();
    static LAST_LEN: Cell<usize> = const { Cell::new(0) };
}

pub fn agent_off(id: &str) -> bool {
    AGENTS_OFF.with(|o| o.borrow().iter().any(|a| a == id))
}

fn kind_of(id: &str) -> Option<i32> {
    CATALOG.iter().find(|(i, _)| *i == id).map(|(_, k)| *k)
}

/// Known ids only, each once, in the saved order.
fn clean(items: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in items {
        if kind_of(id).is_some() && !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

/// Turn a cell on (at the end) or off.
fn toggled(mut items: Vec<String>, id: &str) -> Vec<String> {
    match items.iter().position(|i| i == id) {
        Some(p) => {
            items.remove(p);
        }
        None => items.push(id.to_string()),
    }
    items
}

fn moved(mut items: Vec<String>, id: &str, by: i32) -> Vec<String> {
    if let Some(p) = items.iter().position(|i| i == id) {
        let to = (p as i32 + by).clamp(0, items.len() as i32 - 1) as usize;
        let it = items.remove(p);
        items.insert(to, it);
    }
    items
}

pub fn items() -> Vec<String> {
    ITEMS.with(|i| i.borrow().clone())
}

pub fn set_items(ui: &MainWindow, items: &[String]) {
    let on = clean(items);
    let row = |id: &str, on: bool| RailItem {
        id: id.into(),
        kind: kind_of(id).unwrap_or(0),
        on,
    };
    let rows: Vec<RailItem> = on
        .iter()
        .map(|id| row(id, true))
        .chain(
            CATALOG
                .iter()
                .filter(|(id, _)| !on.iter().any(|o| o == id))
                .map(|(id, _)| row(id, false)),
        )
        .collect();
    ui.global::<Rail>()
        .set_items(ModelRc::new(VecModel::from(rows)));
    ITEMS.with(|i| *i.borrow_mut() = on);
}

/// Short enough to sit under a ring.
fn short_name(name: &str) -> &str {
    let name = name.strip_prefix("GitHub ").unwrap_or(name);
    name.strip_suffix(" CLI")
        .or_else(|| name.strip_suffix(" Code"))
        .unwrap_or(name)
}

/// What an agent's ring shows: the used share of the session (or of the week when that is all there is),
/// else the tokens used, else its name.
fn agent_reading(a: &AgentItem) -> (f32, String) {
    let pct = if a.limit_mode != 0 {
        -1.0
    } else if a.h5_pct >= 0.0 {
        a.h5_pct
    } else {
        a.wk_pct
    };
    if pct >= 0.0 {
        return (pct.min(100.0), String::new());
    }
    let note = match a.usage_5h.strip_suffix(" tok") {
        Some(n) if a.limit_mode == 1 && n != "0" => n,
        _ => short_name(&a.name),
    };
    (-1.0, note.to_string())
}

/// The cells to draw, without their place; the shell adds that. The settings button is always last.
pub fn cells(ui: &MainWindow) -> Vec<RailCell> {
    let cell = |id: &str, kind: i32, name: &str, pct: f32| RailCell {
        id: id.into(),
        kind,
        name: name.into(),
        pct,
        ..Default::default()
    };
    let mut out = Vec::new();
    for id in items() {
        let Some(kind) = kind_of(&id) else { continue };
        let agents: Vec<AgentItem> = if kind == AGENTS {
            AGENTS_OFF.with(|off| {
                let off = off.borrow();
                let shown = |a: &AgentItem| !off.iter().any(|o| *o == a.id.as_str());
                let all = ui.global::<AgentsState>().get_agents();
                all.iter().filter(shown).collect()
            })
        } else {
            Vec::new()
        };
        if agents.is_empty() {
            out.push(cell(&id, kind, "", -1.0));
        }
        out.extend(agents.iter().map(|a| {
            let (pct, note) = agent_reading(a);
            RailCell {
                note: note.into(),
                ..cell(&a.id, AGENTS, &a.name, pct)
            }
        }));
    }
    out.push(cell("settings", SETTINGS, "", -1.0));
    out
}

/// `scale`: physical pixels per logical one. Cells land on whole pixels and have an even width and height, so what is
/// centred in them really is.
pub fn place(cells: &mut [RailCell], rects: &[Rect], scale: f32) {
    let snap = |at: f32, len: f32| {
        let l = 2.0 * (len * scale / 2.0).round();
        let a = ((at + len / 2.0) * scale - l / 2.0).round();
        (a / scale, l / scale)
    };
    for (c, r) in cells.iter_mut().zip(rects) {
        (c.x, c.w) = snap(r.x, r.w);
        (c.y, c.h) = snap(r.y, r.h);
    }
}

/// Page a cell opens.
pub fn page_of(kind: i32) -> usize {
    match kind {
        CLOCK => 2,
        WEATHER => 0,
        BATTERY => 7,
        k => k as usize,
    }
}

/// The switches under "Agents" in Settings.
fn sync_agent_rows(ui: &MainWindow) {
    let off = AGENTS_OFF.with(|o| o.borrow().clone());
    let rows: Vec<RailAgent> = ui
        .global::<AgentsState>()
        .get_agents()
        .iter()
        .map(|a| RailAgent {
            on: !off.iter().any(|o| *o == a.id.as_str()),
            id: a.id,
            name: a.name,
        })
        .collect();
    ui.global::<Rail>()
        .set_agents(ModelRc::new(VecModel::from(rows)));
}

/// The agents list changed: the rail may need more or fewer rings.
pub fn agents_changed() {
    if let Some(ui) = SHELL.with(|s| s.borrow().as_ref().and_then(|s| s.ui_handle())) {
        sync_agent_rows(&ui);
    }
    if let Some(sh) = SHELL.with(|s| s.borrow().clone()) {
        sh.sync_rail();
    }
}

// ---------- glance ----------

#[derive(Default)]
pub struct Glance {
    title: String,
    meta: String,
    art: bool,
    launcher: bool,
    rows: Vec<GlanceRow>,
    actions: Vec<GlanceAction>,
}

impl Glance {
    /// Same numbers as `GlanceView` in ui/rail.slint.
    pub fn height(&self) -> f32 {
        const GAP: f32 = 12.0;
        let rows: f32 = self
            .rows
            .iter()
            .map(|r| GAP + if r.pct < 0.0 { 20.0 } else { 44.0 })
            .sum();
        let block = |on: bool, h: f32| if on { GAP + h } else { 0.0 };
        32.0 + 20.0
            + block(self.art, 48.0)
            + block(self.launcher, 116.0)
            + rows
            + block(!self.actions.is_empty(), 32.0)
    }

    pub fn push(self, ui: &MainWindow) {
        let r = ui.global::<Rail>();
        r.set_title(self.title.into());
        r.set_meta(self.meta.into());
        r.set_art(self.art);
        r.set_launcher(self.launcher);
        r.set_rows(ModelRc::new(VecModel::from(self.rows)));
        r.set_actions(ModelRc::new(VecModel::from(self.actions)));
    }
}

fn row(label: impl Into<slint::SharedString>, note: impl Into<slint::SharedString>) -> GlanceRow {
    GlanceRow {
        label: label.into(),
        note: note.into(),
        value: Default::default(),
        pct: -1.0,
        tone: 0,
    }
}

fn bar(label: &str, note: &str, pct: f32, tone: i32) -> GlanceRow {
    GlanceRow {
        label: label.into(),
        note: note.into(),
        value: format!("{:.0}%", pct).into(),
        pct,
        tone,
    }
}

fn action(id: &str, glyph: &str, label: &str, primary: bool) -> GlanceAction {
    GlanceAction {
        id: id.into(),
        glyph: glyph.into(),
        label: label.into(),
        primary,
    }
}

fn usage_tone(pct: f32) -> i32 {
    if pct < 60.0 {
        1
    } else if pct < 85.0 {
        2
    } else {
        3
    }
}

/// One line of clipboard text: no line breaks, nothing longer than the bubble can show.
fn one_line(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(60)
        .collect()
}

/// Says why Claude's limits are missing or old, instead of quietly showing something else.
fn claude_note(a: &AgentItem) -> Option<GlanceRow> {
    use crate::agents::claude::Trouble;
    if a.id != "claude" || !crate::prefs::claude_quota_opt_in() {
        return None;
    }
    let text = match crate::agents::claude::trouble()? {
        Trouble::SignedOut => t("Sign in to Claude Code", "Entre no Claude Code"),
        Trouble::Expired => t("Open Claude Code to sync", "Abra o Claude Code"),
        Trouble::Busy => t("Claude asked to wait", "O Claude pediu para esperar"),
        Trouble::Offline => t("No answer from Claude", "O Claude não respondeu"),
    };
    Some(row(text, ""))
}

fn agent_glance(a: &AgentItem, remaining: bool) -> Glance {
    let mut g = Glance {
        title: if crate::settings::is_pt() {
            format!("Uso do {}", a.name)
        } else {
            format!("{} usage", a.name)
        },
        ..Default::default()
    };
    let mut quota = |label: &str, fallback: &str, pct: f32, reset: &str| {
        if pct >= 0.0 {
            let note = if reset.is_empty() {
                String::new()
            } else {
                format!("{} {reset}", t("Resets in", "Renova em"))
            };
            let label = if matches!(label, "" | "5h" | "7d") {
                fallback
            } else {
                label
            };
            let (shown, word) = if remaining {
                (100.0 - pct, t("left", "restante"))
            } else {
                (pct, t("used", "usado"))
            };
            // the colour always warns about what is used up
            let mut r = bar(label, &note, shown, usage_tone(pct));
            r.value = format!("{shown:.0}% {word}").into();
            g.rows.push(r);
        }
    };
    let (now, week) = (
        t("Current session", "Sessão atual"),
        t("This week", "Esta semana"),
    );
    if a.other_group.is_empty() {
        quota(&a.bar1_label, now, a.h5_pct, &a.reset_5h);
        quota(&a.bar2_label, week, a.wk_pct, &a.reset_wk);
    } else {
        let (session, week) = (t("session", "sessão"), t("week", "semana"));
        for (name, h5, wk, r5, rwk) in [
            (&a.group, a.h5_pct, a.wk_pct, &a.reset_5h, &a.reset_wk),
            (
                &a.other_group,
                a.other_h5_pct,
                a.other_wk_pct,
                &a.other_reset_5h,
                &a.other_reset_wk,
            ),
        ] {
            quota("", &format!("{name}, {session}"), h5, r5);
            quota("", &format!("{name}, {week}"), wk, rwk);
        }
    }
    if !g.rows.is_empty() {
        g.rows.extend(claude_note(a));
        return g;
    }
    if a.updated_at.is_empty() {
        g.rows = vec![row(t("Updating", "Atualizando"), "")];
        return g;
    }
    if a.limit_mode == 1 && a.usage_5h.ends_with(" tok") {
        let tokens = |s: &str| s.replace(" tok", " tokens");
        g.rows = vec![
            row(t("Last 5 hours", "Últimas 5 horas"), tokens(&a.usage_5h)),
            row(t("Last 7 days", "Últimos 7 dias"), tokens(&a.usage_wk)),
        ];
    } else {
        g.rows = vec![row(
            t(
                "No usage data from this agent",
                "Este agente não informa o uso",
            ),
            "",
        )];
    }
    g.rows.extend(claude_note(a));
    if a.id == "claude" && !crate::prefs::claude_quota_opt_in() {
        // Same switch as "Claude API" on the Agents page.
        let label = t("Turn on Claude API", "Ligar API do Claude");
        g.actions = vec![action("claude:quota", "", label, true)];
    }
    g
}

pub fn glance(ui: &MainWindow, cell: &RailCell) -> Glance {
    let named = |title: &str| Glance {
        title: title.into(),
        ..Default::default()
    };
    match cell.kind {
        0 => {
            let h = ui.global::<HomeState>();
            Glance {
                title: h.get_greeting().into(),
                launcher: true,
                ..Default::default()
            }
        }
        1 => {
            let m = ui.global::<MusicState>();
            let mut g = named(&if m.get_app_name().is_empty() {
                t("Music", "Música").to_string()
            } else {
                m.get_app_name().to_string()
            });
            if !m.get_has_session() {
                g.rows.push(row(t("Nothing playing", "Nada tocando"), ""));
                return g;
            }
            g.art = true;
            let (elapsed, left) = (m.get_elapsed_text(), m.get_remaining_text());
            let mut r = bar(&elapsed, &left, m.get_progress() * 100.0, 0);
            r.value = m.get_lyrics().cur;
            g.rows.push(r);
            let play = if m.get_playing() {
                ("\u{E769}", t("Pause", "Pausar"))
            } else {
                ("\u{E768}", t("Play", "Tocar"))
            };
            g.actions = vec![
                action("music:prev", "\u{E892}", t("Previous", "Anterior"), false),
                action("music:play", play.0, play.1, true),
                action("music:next", "\u{E893}", t("Next", "Próxima"), false),
            ];
            g
        }
        2 => {
            let s = ui.global::<TimerState>();
            let mut g = named(t("Timer", "Timer"));
            let phase = if !s.get_active() {
                t("Ready", "Pronto")
            } else if s.get_on_break() {
                t("Break", "Pausa")
            } else {
                t("Focus", "Foco")
            };
            let mut r = bar(phase, "", s.get_progress() * 100.0, 0);
            r.value = s.get_time_text();
            g.rows.push(r);
            let label = if s.get_running() {
                t("Pause", "Pausar")
            } else if s.get_active() {
                t("Resume", "Continuar")
            } else {
                t("Start", "Iniciar")
            };
            g.actions.push(action("timer:toggle", "", label, true));
            if s.get_active() {
                g.actions
                    .push(action("timer:reset", "", t("Reset", "Zerar"), false));
            }
            g
        }
        3 => {
            let s = ui.global::<RemindersState>();
            let mut g = named(t("Reminders", "Lembretes"));
            g.rows = s
                .get_items()
                .iter()
                .filter(|i| !i.done)
                .take(4)
                .map(|i| row(i.text, i.due_text))
                .collect();
            if g.rows.is_empty() {
                g.rows.push(row(t("Nothing to do", "Nada para fazer"), ""));
            }
            g.actions.push(action(
                "page:3",
                "",
                t("Add reminder", "Novo lembrete"),
                false,
            ));
            g
        }
        4 => {
            let clips = ui.global::<ShelfState>().get_clips();
            let mut g = named(t("Clipboard", "Clipboard"));
            g.rows = clips
                .iter()
                .take(4)
                .map(|c| match c.kind.as_str() {
                    "image" => row(t("Image", "Imagem"), ""),
                    _ => row(one_line(&c.text), ""),
                })
                .collect();
            if g.rows.is_empty() {
                g.rows.push(row(
                    t("Copy something to see it here", "Copie algo para ver aqui"),
                    "",
                ));
            }
            g
        }
        SETTINGS => named(t("Settings", "Ajustes")),
        6 => {
            let s = ui.global::<AgendaState>();
            let mut g = named(t("Today", "Hoje"));
            g.meta = ui.global::<HomeData>().get_date_short().into();
            if s.get_stage() == 0 {
                g.rows
                    .push(row(t("No calendar yet", "Sem calendário ainda"), ""));
                g.actions.push(action(
                    "calendar",
                    "",
                    t("Add calendar", "Adicionar calendário"),
                    false,
                ));
                return g;
            }
            g.rows = s
                .get_rows()
                .iter()
                .filter(|r| r.kind != 0 && !r.past)
                .take(4)
                .map(|r| row(r.title, r.time))
                .collect();
            if g.rows.is_empty() {
                g.rows
                    .push(row(t("Nothing else today", "Nada mais hoje"), ""));
            }
            g
        }
        7 | BATTERY => {
            let s = ui.global::<ControlsState>();
            let mut g = named(if cell.kind == 7 {
                t("Controls", "Controles")
            } else {
                t("Battery", "Bateria")
            });
            if cell.kind == 7 {
                if s.get_has_volume() {
                    g.rows.push(bar(
                        t("Volume", "Volume"),
                        if s.get_muted() {
                            t("Muted", "Mudo")
                        } else {
                            ""
                        },
                        s.get_volume() * 100.0,
                        0,
                    ));
                }
                if s.get_has_brightness() {
                    g.rows.push(bar(
                        t("Brightness", "Brilho"),
                        "",
                        s.get_brightness() * 100.0,
                        0,
                    ));
                }
            }
            if s.get_has_battery() {
                let p = s.get_battery_pct();
                let note = if s.get_charging() {
                    t("Charging", "Carregando")
                } else {
                    ""
                };
                g.rows.push(bar(
                    t("Battery", "Bateria"),
                    note,
                    p as f32,
                    if p <= 20 && !s.get_charging() { 3 } else { 0 },
                ));
            } else if cell.kind == BATTERY {
                g.rows.push(row(
                    t("This PC has no battery", "Este PC não tem bateria"),
                    "",
                ));
            }
            g
        }
        AGENTS => {
            let s = ui.global::<AgentsState>();
            if let Some(a) = s.get_agents().iter().find(|a| a.id == cell.id) {
                return agent_glance(&a, ui.global::<AgentsState>().get_show_remaining());
            }
            let mut g = named(t("Agents", "Agentes"));
            g.rows = s
                .get_agents()
                .iter()
                .take(5)
                .map(|a| row(a.name, a.usage_5h))
                .collect();
            if g.rows.is_empty() {
                g.rows.push(row(
                    t("No agents found on this PC", "Nenhum agente neste PC"),
                    "",
                ));
            }
            g
        }
        CLOCK => {
            let h = ui.global::<HomeState>();
            let mut g = Glance {
                title: h.get_clock_text().into(),
                meta: h.get_date_text().into(),
                ..Default::default()
            };
            g.rows = ui
                .global::<ZonesState>()
                .get_items()
                .iter()
                .map(|z| row(z.name, z.time))
                .collect();
            let r = ui.global::<RemindersState>();
            if r.get_has_next_up() {
                g.rows.push(row(r.get_next_up_text(), r.get_next_up_when()));
            }
            g
        }
        _ => {
            let w = ui.global::<WeatherState>();
            if !w.get_has_data() {
                let mut g = named(t("Weather", "Clima"));
                g.rows.push(row(
                    t("Pick a city on Home", "Escolha uma cidade em Início"),
                    "",
                ));
                return g;
            }
            let mut g = Glance {
                title: format!("{} {}", w.get_temp_text(), w.get_label()),
                meta: w.get_city().into(),
                ..Default::default()
            };
            g.rows = w
                .get_forecast()
                .iter()
                .take(4)
                .map(|d| row(d.label, format!("{} / {}", d.hi, d.lo)))
                .collect();
            g
        }
    }
}

/// Values that are only read on demand: fetch them when their glance opens.
pub fn prepare(ui: &MainWindow, cell: &RailCell) {
    match cell.kind {
        7 | BATTERY => ui.global::<ControlsState>().invoke_refresh(),
        AGENTS => crate::agents::look(ui, Some(cell.id.as_str()).filter(|id| *id != "agents")),
        6 => ui.global::<AgendaState>().invoke_opened(),
        WEATHER => ui.global::<WeatherState>().invoke_refresh(),
        CLOCK | 0 => {
            crate::home::refresh_clock(ui);
        }
        _ => {}
    }
}

fn act(ui: &MainWindow, shell: &Shell, id: &str) {
    let (music, timer) = (ui.global::<MusicState>(), ui.global::<TimerState>());
    match id {
        "music:prev" => music.invoke_previous(),
        "music:play" => music.invoke_play_pause(),
        "music:next" => music.invoke_next(),
        "claude:quota" => ui.global::<AgentsState>().invoke_toggle_claude_quota(),
        "timer:toggle" => timer.invoke_toggle(),
        "timer:reset" => timer.invoke_reset(),
        "calendar" => {
            ui.global::<crate::Settings>().set_sub_tab(5);
            shell.navigate(SETTINGS as usize);
        }
        _ => {
            if let Some(p) = id.strip_prefix("page:").and_then(|p| p.parse().ok()) {
                shell.navigate(p);
            }
        }
    }
    shell.refresh_glance();
}

/// True while a cell of this kind is on the rail.
fn has(kind: i32) -> bool {
    ITEMS.with(|i| i.borrow().iter().any(|id| kind_of(id) == Some(kind)))
}

/// The music ring moves only when somebody can see it.
pub fn wants_music(ui: &MainWindow) -> bool {
    has(1) && ui.global::<Rail>().get_shown()
}

/// Start or stop the slow timers behind the visible cells.
pub fn sync_timers(ui: &MainWindow) {
    let shown = ui.global::<Rail>().get_shown();
    CLOCK_T.with(|tm| {
        if !(shown && has(CLOCK)) {
            tm.stop();
        } else if !tm.running() {
            tick_clock(ui.as_weak());
        }
    });
    AGENTS_T.with(|tm| {
        if !has(AGENTS) {
            tm.stop();
        } else if !tm.running() {
            let w = ui.as_weak();
            tm.start(TimerMode::Repeated, AGENTS_EVERY, move || {
                if let Some(ui) = w.upgrade() {
                    crate::agents::background_sync(&ui);
                }
            });
        }
    });
    crate::music::sync_tick(ui);
}

/// One wake-up per minute, on the minute.
fn tick_clock(w: slint::Weak<MainWindow>) {
    let Some(ui) = w.upgrade() else { return };
    let secs = crate::home::refresh_clock(&ui);
    CLOCK_T.with(|tm| {
        tm.start(
            TimerMode::SingleShot,
            Duration::from_millis(secs * 1000 + 50),
            move || tick_clock(w.clone()),
        )
    });
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    SHELL.with(|s| *s.borrow_mut() = Some(shell.clone()));
    let r = ui.global::<Rail>();
    let change = |f: fn(Vec<String>, &str, i32) -> Vec<String>| {
        let w = ui.as_weak();
        move |id: slint::SharedString, by: i32| {
            let Some(ui) = w.upgrade() else { return };
            set_items(&ui, &f(items(), &id, by));
            ui.global::<crate::Settings>().invoke_changed();
        }
    };
    let toggle = change(|i, id, _| toggled(i, id));
    r.on_toggle_item(move |id| toggle(id, 0));
    {
        let w = ui.as_weak();
        r.on_toggle_agent(move |id| {
            let Some(ui) = w.upgrade() else { return };
            AGENTS_OFF.with(|o| {
                let next = toggled(o.take(), &id);
                *o.borrow_mut() = next;
            });
            sync_agent_rows(&ui);
            ui.global::<crate::Settings>().invoke_changed();
        });
    }
    r.on_move_item(change(|i, id, by| moved(i, id, by)));
    {
        let w = ui.as_weak();
        r.on_reset(move || {
            let Some(ui) = w.upgrade() else { return };
            push(&ui, &crate::dock::Cfg::default());
            ui.global::<crate::Settings>().invoke_changed();
        });
    }
    {
        let (w, sh) = (ui.as_weak(), shell.clone());
        r.on_act(move |id| {
            if let Some(ui) = w.upgrade() {
                act(&ui, &sh, &id);
            }
        });
    }
    let sh = shell.clone();
    r.on_activate(move |i| sh.activate(i as usize));
    ui.global::<ControlsState>().invoke_refresh();
    shell.on_view_change(sync_timers);
    sync_timers(ui);
    agents_changed();
}

pub fn push(ui: &MainWindow, c: &crate::dock::Cfg) {
    let r = ui.global::<Rail>();
    r.set_edge(c.edge.index());
    r.set_pos(c.pos.clamp(0.0, 1.0));
    r.set_size(c.size.clamp(70, 140));
    r.set_presence(c.presence as i32);
    r.set_floating(c.floating);
    r.set_labels(c.labels);
    AGENTS_OFF.with(|o| *o.borrow_mut() = c.agents_off.clone());
    sync_agent_rows(ui);
    set_items(ui, &c.items);
}

pub fn read(ui: &MainWindow) -> crate::dock::Cfg {
    let r = ui.global::<Rail>();
    crate::dock::Cfg {
        edge: crate::dock::Edge::from_index(r.get_edge()),
        pos: r.get_pos(),
        size: r.get_size(),
        presence: crate::dock::Presence::from_index(r.get_presence()),
        floating: r.get_floating(),
        labels: r.get_labels(),
        items: items(),
        agents_off: AGENTS_OFF.with(|o| o.borrow().clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn unknown_and_repeated_cells_are_dropped() {
        assert_eq!(
            clean(&v(&["music", "nope", "home", "music"])),
            v(&["music", "home"])
        );
    }

    #[test]
    fn cells_toggle_and_move() {
        let i = toggled(v(&["home", "music"]), "timer");
        assert_eq!(i, v(&["home", "music", "timer"]));
        assert_eq!(
            moved(i.clone(), "timer", -2),
            v(&["timer", "home", "music"])
        );
        assert_eq!(moved(i.clone(), "home", -1), i, "already first");
        assert_eq!(toggled(i, "home"), v(&["music", "timer"]));
    }

    #[test]
    fn default_cells_exist() {
        let d = crate::dock::Cfg::default().items;
        assert_eq!(clean(&d), d);
    }

    #[test]
    fn bubble_height_follows_its_content() {
        let mut g = Glance {
            title: "Claude".into(),
            ..Default::default()
        };
        assert_eq!(g.height(), 52.0);
        g.rows = vec![bar("Current session", "", 73.0, 2), row("Next", "")];
        g.actions = vec![action("timer:toggle", "", "Start", true)];
        assert_eq!(g.height(), 52.0 + 56.0 + 32.0 + 44.0);
    }

    #[test]
    fn every_provider_gets_a_reading() {
        let read = |name: &str, limit_mode, h5_pct, wk_pct, usage: &str| {
            agent_reading(&AgentItem {
                name: name.into(),
                limit_mode,
                h5_pct,
                wk_pct,
                usage_5h: usage.into(),
                ..Default::default()
            })
        };
        assert_eq!(read("Codex", 0, 34.0, 61.0, ""), (34.0, "".into()));
        assert_eq!(read("Codex", 0, -1.0, 61.0, ""), (61.0, "".into()));
        assert_eq!(read("GitHub Copilot", 0, -1.0, -1.0, "").1, "Copilot");
        assert_eq!(read("Claude Code", 1, -1.0, -1.0, "1.2M tok").1, "1.2M");
        assert_eq!(read("Claude Code", 1, -1.0, -1.0, "0 tok").1, "Claude");
        assert_eq!(read("OpenCode", 1, -1.0, -1.0, "Local").1, "OpenCode");
        for p in crate::agents::providers::all_providers() {
            let (pct, note) = read(p.name(), p.mode() as i32, -1.0, -1.0, "");
            assert!(
                pct < 0.0 && !note.is_empty() && note.len() <= 11,
                "{}",
                p.id()
            );
        }
    }

    #[test]
    fn clipboard_text_fits_on_a_line() {
        assert_eq!(one_line("a\r\n  b\tc"), "a b c");
        assert_eq!(one_line(&"x".repeat(200)).len(), 60);
    }
}
