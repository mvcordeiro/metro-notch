pub mod providers;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::{AgentItem, AgentsState, MainWindow};
use providers::{all_providers, LimitMode, ProviderSnapshot};

const CACHE_TTL: Duration = Duration::from_secs(240);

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

    // Initial fetch on startup
    trigger_refresh(ui, true);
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
    std::thread::spawn(move || {
        let installed: Vec<_> = all_providers()
            .into_iter()
            .filter(|p| p.is_installed())
            .collect();

        if installed.is_empty() {
            let _ = slint::invoke_from_event_loop(move || {
                finish_refresh(&weak, gen, Vec::new());
            });
            return;
        }

        let (tx, rx) = mpsc::channel::<ProviderSnapshot>();
        let total = installed.len();
        for provider in installed {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for snap in provider.fetch_all() {
                    let _ = tx.send(snap);
                }
            });
        }
        drop(tx);

        let mut snaps: Vec<ProviderSnapshot> = Vec::with_capacity(total);
        while let Ok(snap) = rx.recv() {
            if let Some(existing) = snaps.iter_mut().find(|s| s.id == snap.id) {
                *existing = snap;
            } else {
                snaps.push(snap);
            }
            snaps.sort_by(|a, b| (a.mode, a.name).cmp(&(b.mode, b.name)));
            let partial = snaps.clone();
            let w = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                apply_partial(&w, gen, partial);
            });
        }

        let final_snaps = snaps;
        let _ = slint::invoke_from_event_loop(move || {
            finish_refresh(&weak, gen, final_snaps);
        });
    });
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
}
