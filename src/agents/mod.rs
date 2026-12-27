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

/// Numbers younger than this are fresh enough when you point at an agent or the next sync comes round.
const CACHE_TTL: Duration = Duration::from_secs(60);
/// How often the background sync runs on battery with Battery Saver on.
const SAVER_EVERY: Duration = Duration::from_secs(600);
/// How long the last known quota stays when an agent stops answering.
const KEEP: Duration = Duration::from_secs(30 * 60);

struct AgentsCtx {
    last_fetch: Cell<Option<Instant>>,
    in_flight: Cell<bool>,
    generation: Cell<u64>,
    cached: RefCell<Vec<ProviderSnapshot>>,
}

thread_local! {
    static CTX: RefCell<Option<Rc<AgentsCtx>>> = const { RefCell::new(None) };
}

pub fn init(ui: &MainWindow) {
    let ctx = Rc::new(AgentsCtx {
        last_fetch: Cell::new(None),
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
            trigger_refresh(&u, true);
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
        });
    }
    {
        let weak = ui.as_weak();
        g.on_refresh_now(move || {
            if let Some(u) = weak.upgrade() {
                trigger_refresh(&u, true);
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
    trigger_refresh(ui, true);
}

/// The background sync. It slows down on battery with Battery Saver on, and never stops: Windows also reports the saver
/// as on while plugged in, where it says nothing about saving a battery.
pub fn background_sync(ui: &MainWindow) {
    let age = CTX.with(|c| {
        let ctx = c.borrow();
        ctx.as_ref()
            .and_then(|x| x.last_fetch.get())
            .map(|t| t.elapsed())
    });
    if sync_due(
        age,
        crate::weather::battery_saver() && !crate::win::plugged_in(),
    ) {
        refresh_if_stale(ui);
    }
}

fn sync_due(age: Option<Duration>, saving: bool) -> bool {
    age.is_none_or(|a| !saving || a >= SAVER_EVERY)
}

pub fn refresh_if_stale(ui: &MainWindow) {
    trigger_refresh(ui, false);
}

fn trigger_refresh(ui: &MainWindow, force: bool) {
    let gen_opt = CTX.with(|c| {
        let b = c.borrow();
        let Some(ctx) = b.as_ref() else { return None };
        if ctx.in_flight.get() {
            return None;
        }
        let stale = ctx
            .last_fetch
            .get()
            .map(|t| t.elapsed() >= CACHE_TTL)
            .unwrap_or(true);
        if force || stale {
            ctx.in_flight.set(true);
            let next_gen = ctx.generation.get().wrapping_add(1);
            ctx.generation.set(next_gen);
            Some(next_gen)
        } else {
            None
        }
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
            .filter(|p| p.is_installed())
            .collect();
        // Every agent has its place from the start; the answers only fill in the numbers.
        let mut snaps = seated(&installed, known);
        show_partial(&weak, gen, &snaps);

        let (tx, rx) = mpsc::channel::<(&str, Vec<ProviderSnapshot>)>();
        for provider in installed {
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
                Some(new) => snaps[at] = newest(&snaps[at], new),
                None => {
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
        ctx.last_fetch.set(Some(Instant::now()));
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
    fn the_background_sync_slows_down_but_never_stops() {
        let min = |m: u64| Some(Duration::from_secs(m * 60));
        assert!(sync_due(None, true) && sync_due(min(2), false));
        assert!(!sync_due(min(2), true) && sync_due(min(10), true));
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
