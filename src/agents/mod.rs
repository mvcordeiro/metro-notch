pub mod claude;
pub mod providers;
mod tokens;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::{AgentItem, AgentsState, MainWindow};
use providers::{all_providers, LimitMode, ProviderSnapshot};

/// Asking most agents means starting their own program, which costs seconds of processor time. So each one is asked every
/// `ACTIVE` while its numbers move, and ever less often, down to `IDLE`, while they do not.
const ACTIVE: Duration = Duration::from_secs(5 * 60);
const IDLE: Duration = Duration::from_secs(15 * 60);
/// Numbers younger than this are fresh enough when you point at an agent.
const FRESH: Duration = Duration::from_secs(60);
/// How long the last known quota stays when an agent stops answering.
const KEEP: Duration = Duration::from_secs(30 * 60);

struct AgentsCtx {
    in_flight: Cell<bool>,
    generation: Cell<u64>,
    cached: RefCell<Vec<ProviderSnapshot>>,
}

thread_local! {
    static CTX: RefCell<Option<Rc<AgentsCtx>>> = const { RefCell::new(None) };
}

pub fn init(ui: &MainWindow) {
    let ctx = Rc::new(AgentsCtx {
        in_flight: Cell::new(false),
        generation: Cell::new(0),
        cached: RefCell::new(Vec::new()),
    });
    CTX.with(|c| *c.borrow_mut() = Some(ctx));

    let g = ui.global::<AgentsState>();
    g.set_claude_quota_opt_in(crate::prefs::claude_quota_opt_in());
    g.set_show_remaining(crate::prefs::agents_show_remaining());
    {
        let weak = ui.as_weak();
        g.on_show_mode_changed(move || {
            let Some(u) = weak.upgrade() else { return };
            let on = u.global::<AgentsState>().get_show_remaining();
            crate::prefs::set_agents_show_remaining(on, &u);
        });
    }
    {
        let weak = ui.as_weak();
        g.on_toggle_claude_quota(move || {
            let Some(u) = weak.upgrade() else { return };
            let next = !crate::prefs::claude_quota_opt_in();
            crate::prefs::set_claude_quota_opt_in(next, &u);
            u.global::<AgentsState>().set_claude_quota_opt_in(next);
            trigger_refresh(&u, Why::Asked);
        });
    }
    {
        let weak = ui.as_weak();
        g.on_hide_agent(move |id| {
            let Some(u) = weak.upgrade() else { return };
            let mut hidden = crate::prefs::hidden_agents();
            let id_s = id.to_string();
            if !hidden.iter().any(|x| x == &id_s) {
                hidden.push(id_s);
                crate::prefs::set_hidden_agents(hidden, &u);
            }
            apply_cached(&u);
        });
    }
    {
        let weak = ui.as_weak();
        g.on_restore_defaults(move || {
            let Some(u) = weak.upgrade() else { return };
            crate::prefs::set_hidden_agents(Vec::new(), &u);
            apply_cached(&u);
            look(&u, None);
        });
    }
    {
        let weak = ui.as_weak();
        g.on_refresh_now(move || {
            if let Some(u) = weak.upgrade() {
                trigger_refresh(&u, Why::Asked);
            }
        });
    }

    // The rail starts with every agent in its place; the numbers follow.
    let demo = std::env::var("NOTCH_DEMO").is_ok_and(|v| v == "1");
    if !demo {
        let installed: Vec<_> = all_providers()
            .into_iter()
            .filter(|p| p.is_installed())
            .collect();
        CTX.with(|c| {
            if let Some(ctx) = c.borrow().as_ref() {
                *ctx.cached.borrow_mut() = seated(&installed, Vec::new());
            }
        });
        apply_cached(ui);
    }

    // Initial fetch on startup
    trigger_refresh(ui, Why::Asked);
}

/// Why agents are being asked.
enum Why<'a> {
    /// The refresh button, or the start of the app.
    Asked,
    /// You are looking at one agent, or at all of them.
    Looking(Option<&'a str>),
    Background,
}

/// When an agent was last asked, and how long to leave it alone.
#[derive(Clone, Copy)]
struct Pace {
    asked: Instant,
    every: Duration,
}

static PACES: Mutex<Vec<(&str, Pace)>> = Mutex::new(Vec::new());

impl Why<'_> {
    fn due(&self, id: &str, age: Option<(Duration, Duration)>, saving: bool) -> bool {
        match self {
            Why::Asked => true,
            Why::Looking(Some(one)) if *one != id => false,
            Why::Looking(_) => age.is_none_or(|(age, _)| age >= FRESH),
            Why::Background => {
                age.is_none_or(|(age, every)| age >= if saving { IDLE } else { every })
            }
        }
    }
}

fn next_pace(before: Option<Duration>, moved: bool) -> Duration {
    match before {
        Some(every) if !moved => (every * 2).min(IDLE),
        _ => ACTIVE,
    }
}

fn set_pace(id: &'static str, moved: bool, installed: bool) {
    let mut paces = PACES.lock().unwrap_or_else(|e| e.into_inner());
    let before = paces.iter().find(|(p, _)| *p == id).map(|(_, p)| p.every);
    paces.retain(|(p, _)| *p != id);
    let every = if installed {
        next_pace(before, moved)
    } else {
        IDLE
    };
    paces.push((
        id,
        Pace {
            asked: Instant::now(),
            every,
        },
    ));
}

/// The background sync. It slows down on battery with Battery Saver on, and never stops: Windows also reports the saver
/// as on while plugged in, where it says nothing about saving a battery.
pub fn background_sync(ui: &MainWindow) {
    trigger_refresh(ui, Why::Background);
}

/// You are looking at an agent (its id), or at all of them.
pub fn look(ui: &MainWindow, id: Option<&str>) {
    trigger_refresh(ui, Why::Looking(id));
}

fn trigger_refresh(ui: &MainWindow, why: Why) {
    let saving = crate::weather::battery_saver() && !crate::win::plugged_in();
    let hidden = crate::prefs::hidden_agents();
    let background = matches!(why, Why::Background);
    let due: Vec<&'static str> = {
        let paces = PACES.lock().unwrap_or_else(|e| e.into_inner());
        all_providers()
            .iter()
            .map(|p| p.id())
            // nobody sees the numbers of an agent that is off the rail until the Agents page opens
            .filter(|id| !hidden.iter().any(|h| h == id))
            .filter(|id| !(background && crate::rail::agent_off(id)))
            .filter(|id| {
                let pace = paces.iter().find(|(p, _)| p == id).map(|(_, p)| *p);
                why.due(id, pace.map(|p| (p.asked.elapsed(), p.every)), saving)
            })
            .collect()
    };
    if due.is_empty() {
        return;
    }
    let gen_opt = CTX.with(|c| {
        let b = c.borrow();
        let ctx = b.as_ref()?;
        if ctx.in_flight.replace(true) {
            return None;
        }
        ctx.generation.set(ctx.generation.get().wrapping_add(1));
        Some(ctx.generation.get())
    });

    let Some(gen) = gen_opt else { return };
    ui.global::<AgentsState>().set_refreshing(true);

    let weak = ui.as_weak();
    if std::env::var("NOTCH_DEMO").is_ok_and(|v| v == "1") {
        let _ = slint::invoke_from_event_loop(move || finish_refresh(&weak, gen, demo()));
        return;
    }
    let known = CTX.with(|c| {
        let b = c.borrow();
        b.as_ref()
            .map(|ctx| ctx.cached.borrow().clone())
            .unwrap_or_default()
    });
    std::thread::spawn(move || {
        let installed: Vec<_> = all_providers()
            .into_iter()
            .filter(|p| {
                if !due.contains(&p.id()) {
                    return known.iter().any(|s| s.id == p.id());
                }
                let here = p.is_installed();
                if !here {
                    set_pace(p.id(), false, false);
                }
                here
            })
            .collect();
        // Every agent has its place from the start; the answers only fill in the numbers.
        let mut snaps = seated(&installed, known);
        show_partial(&weak, gen, &snaps);

        let (tx, rx) = mpsc::channel::<(&str, Vec<ProviderSnapshot>)>();
        for provider in installed.into_iter().filter(|p| due.contains(&p.id())) {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send((provider.id(), provider.fetch_all()));
            });
        }
        drop(tx);
        while let Ok((id, answer)) = rx.recv() {
            let Some(at) = snaps.iter().position(|s| s.id == id) else {
                continue;
            };
            match answer.into_iter().next() {
                Some(new) => {
                    let new = newest(&snaps[at], new);
                    set_pace(id, moved(&snaps[at], &new), true);
                    snaps[at] = new;
                }
                None => {
                    set_pace(id, false, false);
                    snaps.remove(at);
                }
            }
            show_partial(&weak, gen, &snaps);
        }

        let final_snaps = snaps;
        let _ = slint::invoke_from_event_loop(move || {
            finish_refresh(&weak, gen, final_snaps);
        });
    });
}

/// Screenshot aid (NOTCH_DEMO=1): made-up usage instead of the real one. NOTCH_DEMO_AGENTS=all shows every provider.
fn demo() -> Vec<ProviderSnapshot> {
    let all = std::env::var("NOTCH_DEMO_AGENTS").is_ok_and(|v| v == "all");
    let quota = |id: &str| match id {
        "antigravity" => Some((58.0, 24.0, "2h15m", "5d 4h")),
        "claude" if !all => Some((42.0, 18.0, "1h30m", "4d 6h")),
        "codex" => Some((34.0, 61.0, "3h40m", "3d 8h")),
        "copilot" => Some((87.0, 45.0, "1h05m", "6d 2h")),
        _ => None,
    };
    let snaps: Vec<_> = all_providers()
        .iter()
        .filter_map(|p| {
            let q = quota(p.id());
            if q.is_none() && !all {
                return None;
            }
            let (h5_pct, wk_pct, r5, rw) = q.unwrap_or((-1.0, -1.0, "", ""));
            let (u5, uw) = match p.id() {
                "claude" => ("8.4M tok", "61.2M tok"),
                "opencode" => ("310.0k tok", "2.1M tok"),
                "gemini" => ("96.4k tok", "1.2M tok"),
                _ => ("", ""),
            };
            Some(ProviderSnapshot {
                id: p.id(),
                name: p.name(),
                mode: q.map_or(p.mode(), |_| LimitMode::QuotaPct),
                h5_pct,
                wk_pct,
                usage_5h: u5.into(),
                usage_wk: uw.into(),
                reset_5h: r5.into(),
                reset_wk: rw.into(),
                bar1_label: "5h",
                bar2_label: "7d",
                updated_at: "09:41".into(),
                group: if p.id() == "antigravity" {
                    "Gemini"
                } else {
                    ""
                },
                other: (p.id() == "antigravity").then(|| providers::OtherGroup {
                    name: "Claude/GPT",
                    h5_pct: 12.0,
                    wk_pct: 31.0,
                    reset_5h: "4h02m".into(),
                    reset_wk: "5d 4h".into(),
                }),
            })
        })
        .collect();
    snaps
}

/// One entry per installed agent, in the fixed order of `all_providers`: what is already known, or an empty one.
fn seated(
    installed: &[Box<dyn providers::AgentProvider>],
    known: Vec<ProviderSnapshot>,
) -> Vec<ProviderSnapshot> {
    installed
        .iter()
        .map(|p| {
            let old = known.iter().find(|s| s.id == p.id());
            old.cloned().unwrap_or_else(|| p.waiting())
        })
        .collect()
}

/// Whether anything was used in between.
fn moved(old: &ProviderSnapshot, new: &ProviderSnapshot) -> bool {
    let numbers = |s: &ProviderSnapshot| {
        let other = s.other.as_ref().map(|o| (o.h5_pct, o.wk_pct));
        (s.h5_pct, s.wk_pct, s.usage_wk.clone(), other)
    };
    numbers(old) != numbers(new)
}

/// The new answer, or for a while the old quota when the agent did not answer this time.
fn newest(old: &ProviderSnapshot, new: ProviderSnapshot) -> ProviderSnapshot {
    static GOOD: Mutex<Vec<(&str, Instant)>> = Mutex::new(Vec::new());
    let has_quota = |s: &ProviderSnapshot| {
        s.mode == LimitMode::QuotaPct && (s.h5_pct >= 0.0 || s.wk_pct >= 0.0)
    };
    let mut good = GOOD.lock().unwrap_or_else(|e| e.into_inner());
    if has_quota(&new) {
        good.retain(|(id, _)| *id != new.id);
        good.push((new.id, Instant::now()));
        return new;
    }
    let recent = good
        .iter()
        .any(|(id, at)| *id == new.id && at.elapsed() < KEEP);
    let switched_off = new.id == "claude" && !crate::prefs::claude_quota_opt_in();
    if has_quota(old) && recent && !switched_off {
        old.clone()
    } else {
        new
    }
}

fn show_partial(weak: &slint::Weak<MainWindow>, gen: u64, snaps: &[ProviderSnapshot]) {
    let (weak, snaps) = (weak.clone(), snaps.to_vec());
    let _ = slint::invoke_from_event_loop(move || apply_partial(&weak, gen, snaps));
}

fn apply_partial(weak: &slint::Weak<MainWindow>, gen: u64, snaps: Vec<ProviderSnapshot>) {
    let ok = CTX.with(|c| {
        let b = c.borrow();
        let Some(ctx) = b.as_ref() else { return false };
        if ctx.generation.get() != gen {
            return false;
        }
        *ctx.cached.borrow_mut() = snaps;
        true
    });
    if ok {
        if let Some(u) = weak.upgrade() {
            apply_cached(&u);
        }
    }
}

fn finish_refresh(weak: &slint::Weak<MainWindow>, gen: u64, snaps: Vec<ProviderSnapshot>) {
    let ok = CTX.with(|c| {
        let b = c.borrow();
        let Some(ctx) = b.as_ref() else { return false };
        if ctx.generation.get() != gen {
            return false;
        }
        ctx.in_flight.set(false);
        *ctx.cached.borrow_mut() = snaps;
        true
    });
    if ok {
        if let Some(u) = weak.upgrade() {
            u.global::<AgentsState>().set_refreshing(false);
            apply_cached(&u);
        }
    }
}

fn apply_cached(ui: &MainWindow) {
    let hidden = crate::prefs::hidden_agents();
    let snaps = CTX.with(|c| {
        c.borrow()
            .as_ref()
            .map(|ctx| ctx.cached.borrow().clone())
            .unwrap_or_default()
    });

    let mut visible_items = Vec::new();
    let mut hidden_count = 0_i32;
    let mut max_h5: Option<f32> = None;
    let mut max_wk: Option<f32> = None;

    for s in &snaps {
        if hidden.iter().any(|h| h == s.id) {
            hidden_count += 1;
            continue;
        }
        if s.mode == LimitMode::QuotaPct {
            if s.h5_pct >= 0.0 {
                max_h5 = Some(max_h5.map_or(s.h5_pct, |m| m.max(s.h5_pct)));
            }
            if s.wk_pct >= 0.0 {
                max_wk = Some(max_wk.map_or(s.wk_pct, |m| m.max(s.wk_pct)));
            }
        }
        visible_items.push(AgentItem {
            id: s.id.into(),
            name: s.name.into(),
            limit_mode: s.mode as i32,
            h5_pct: s.h5_pct,
            wk_pct: s.wk_pct,
            usage_5h: s.usage_5h.as_str().into(),
            usage_wk: s.usage_wk.as_str().into(),
            reset_5h: s.reset_5h.as_str().into(),
            reset_wk: s.reset_wk.as_str().into(),
            bar1_label: s.bar1_label.into(),
            bar2_label: s.bar2_label.into(),
            updated_at: s.updated_at.as_str().into(),
            group: s.group.into(),
            other_group: s.other.as_ref().map(|o| o.name).unwrap_or_default().into(),
            other_h5_pct: s.other.as_ref().map_or(-1.0, |o| o.h5_pct),
            other_wk_pct: s.other.as_ref().map_or(-1.0, |o| o.wk_pct),
            other_reset_5h: s
                .other
                .as_ref()
                .map(|o| o.reset_5h.as_str())
                .unwrap_or_default()
                .into(),
            other_reset_wk: s
                .other
                .as_ref()
                .map(|o| o.reset_wk.as_str())
                .unwrap_or_default()
                .into(),
        });
    }

    let g = ui.global::<AgentsState>();
    g.set_hidden_count(hidden_count);
    g.set_agents(ModelRc::new(VecModel::from(visible_items)));
    g.set_summary_5h(
        max_h5
            .map(|p| format!("{:.0}%", p))
            .unwrap_or_default()
            .into(),
    );
    g.set_summary_wk(
        max_wk
            .map(|p| format!("{:.0}%", p))
            .unwrap_or_default()
            .into(),
    );
    g.set_last_sync(providers::local_hhmm().into());
    crate::rail::agents_changed();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_are_asked_less_while_nothing_changes() {
        let every = next_pace(None, true);
        assert_eq!(every, ACTIVE);
        let slower = next_pace(Some(every), false);
        assert_eq!(slower, ACTIVE * 2);
        assert_eq!(next_pace(Some(slower), false), IDLE, "never stops");
        assert_eq!(
            next_pace(Some(IDLE), true),
            ACTIVE,
            "back as soon as something moves"
        );
        let age = |m: u64| Some((Duration::from_secs(m * 60), ACTIVE));
        let bg = Why::Background;
        assert!(
            bg.due("a", None, true) && bg.due("a", age(5), false) && !bg.due("a", age(4), false)
        );
        assert!(!bg.due("a", age(14), true) && bg.due("a", age(15), true));
        let look = Why::Looking(Some("a"));
        assert!(look.due("a", age(1), true) && !look.due("a", age(0), false));
        assert!(!look.due("b", age(9), false) && Why::Looking(None).due("b", age(9), false));
    }

    #[test]
    fn agents_keep_their_seats_while_they_refresh() {
        let all = all_providers();
        let first = seated(&all, Vec::new());
        assert_eq!(first.len(), all.len(), "all there before any answer");
        let mut answered = first.clone();
        answered[1].h5_pct = 40.0;
        answered.reverse();
        let next = seated(&all, answered);
        let ids = |v: &[ProviderSnapshot]| v.iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids(&next), ids(&first), "same order");
        assert_eq!(
            next[1].h5_pct, 40.0,
            "old numbers stay until new ones arrive"
        );
        assert!(seated(&all[..1], next).len() == 1, "removed agents go");
    }
}
