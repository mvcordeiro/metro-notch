//! Reminders + to-do list. JSON persisted; one single-shot timer armed for the earliest due item.
use crate::shell::Shell;
use crate::{MainWindow, RemindersState, TodoItem};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize, Clone)]
struct Item {
    id: i32,
    text: String,
    done: bool,
    /// Unix seconds when the reminder fires; None = plain to-do.
    due: Option<i64>,
    #[serde(default)]
    fired: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    next_id: i32,
    items: Vec<Item>,
}

struct State {
    store: Store,
    fire_t: Timer,
    tick_t: Timer,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn path() -> std::path::PathBuf {
    crate::settings::data_dir().join("reminders.json")
}

fn save(s: &Store) {
    if let Ok(j) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(path(), j);
    }
}

fn pending(i: &Item) -> bool {
    i.due.is_some() && !i.done && !i.fired
}

fn when_text(due: i64) -> String {
    let d = due - now();
    if d <= 0 {
        return crate::settings::t("now", "agora").into();
    }
    let m = (d + 59) / 60;
    if m < 60 {
        if crate::settings::is_pt() {
            format!("em {} min", m)
        } else {
            format!("in {} min", m)
        }
    } else if m < 24 * 60 {
        let (h, r) = (m / 60, m % 60);
        let pt = crate::settings::is_pt();
        let p = if pt { "em" } else { "in" };
        if r == 0 {
            format!("{} {} h", p, h)
        } else {
            format!("{} {} h {} min", p, h, r)
        }
    } else {
        format!("{} {} d", crate::settings::t("in", "em"), m / (24 * 60))
    }
}

fn refresh(ui: &MainWindow, st: &State) {
    let g = ui.global::<RemindersState>();
    let items: Vec<TodoItem> = st
        .store
        .items
        .iter()
        .map(|i| TodoItem {
            id: i.id,
            text: SharedString::from(i.text.as_str()),
            done: i.done,
            due_text: match i.due {
                Some(d) if pending(i) => when_text(d).into(),
                Some(_) if i.fired => crate::settings::t("fired", "disparado").into(),
                _ => "".into(),
            },
        })
        .collect();
    g.set_items(ModelRc::new(VecModel::from(items)));
    match st
        .store
        .items
        .iter()
        .filter_map(|i| pending(i).then(|| i.due.map(|d| (i, d))).flatten())
        .min_by_key(|(_, d)| *d)
    {
        Some((i, due)) => {
            g.set_has_next_up(true);
            g.set_next_up_text(i.text.as_str().into());
            g.set_next_up_when(when_text(due).into());
        }
        None => {
            g.set_has_next_up(false);
            g.set_next_up_text("".into());
            g.set_next_up_when("".into());
        }
    }
}

/// Fire everything due, then arm the timer for the next one.
fn schedule(ui: &MainWindow, shell: &Shell, state: &Rc<RefCell<State>>) {
    let mut fired: Vec<String> = vec![];
    {
        let mut st = state.borrow_mut();
        let n = now();
        for i in st.store.items.iter_mut() {
            if pending(i) && i.due.is_some_and(|d| d <= n) {
                i.fired = true;
                i.done = true;
                fired.push(i.text.clone());
            }
        }
        if !fired.is_empty() {
            save(&st.store);
        }
    }
    if !fired.is_empty() {
        crate::win::chime();
        for t in &fired {
            crate::win::balloon(shell.hwnd(), crate::settings::t("Reminder", "Lembrete"), t);
        }
    }
    let st = state.borrow_mut();
    refresh(ui, &st);
    st.fire_t.stop();
    if let Some(due) = st
        .store
        .items
        .iter()
        .filter(|i| pending(i))
        .filter_map(|i| i.due)
        .min()
    {
        let secs = (due - now()).max(1) as u64;
        // cap so a long sleep/resume still re-checks
        let dur = Duration::from_secs(secs.min(3600));
        let (w, sh, s2) = (ui.as_weak(), shell.clone(), state.clone());
        st.fire_t.start(TimerMode::SingleShot, dur, move || {
            if let Some(ui) = w.upgrade() {
                schedule(&ui, &sh, &s2);
            }
        });
    }
}

thread_local! { static STATE: RefCell<Option<Rc<RefCell<State>>>> = RefCell::new(None); }

/// Re-render list text after a language change.
pub fn rerender(ui: &MainWindow) {
    STATE.with(|s| {
        if let Some(st) = s.borrow().as_ref() {
            refresh(ui, &st.borrow());
        }
    });
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let store: Store = std::fs::read_to_string(path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let state = Rc::new(RefCell::new(State {
        store,
        fire_t: Timer::default(),
        tick_t: Timer::default(),
    }));
    STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    let g = ui.global::<RemindersState>();

    {
        let (w, sh, st) = (ui.as_weak(), shell.clone(), state.clone());
        g.on_add(move |text, mins| {
            let text = text.trim().to_string();
            let Some(ui) = w.upgrade() else { return };
            if text.is_empty() {
                return;
            }
            {
                let mut s = st.borrow_mut();
                s.store.next_id += 1;
                let id = s.store.next_id;
                let due = if mins > 0 {
                    Some(now() + mins as i64 * 60)
                } else {
                    None
                };
                s.store.items.insert(
                    0,
                    Item {
                        id,
                        text,
                        done: false,
                        due,
                        fired: false,
                    },
                );
                save(&s.store);
            }
            schedule(&ui, &sh, &st);
        });
    }
    {
        let (w, sh, st) = (ui.as_weak(), shell.clone(), state.clone());
        g.on_toggle(move |id| {
            let Some(ui) = w.upgrade() else { return };
            {
                let mut s = st.borrow_mut();
                if let Some(i) = s.store.items.iter_mut().find(|i| i.id == id) {
                    i.done = !i.done;
                }
                save(&s.store);
            }
            schedule(&ui, &sh, &st);
        });
    }
    {
        let (w, sh, st) = (ui.as_weak(), shell.clone(), state.clone());
        g.on_remove(move |id| {
            let Some(ui) = w.upgrade() else { return };
            {
                let mut s = st.borrow_mut();
                s.store.items.retain(|i| i.id != id);
                save(&s.store);
            }
            schedule(&ui, &sh, &st);
        });
    }
    {
        let sh = shell.clone();
        g.on_focus_input(move |on| sh.set_text_focus(on));
    }
    // Refresh relative text only while the island is open: the ticker is stopped when closed.
    {
        let (w, st) = (ui.as_weak(), state.clone());
        shell.on_view_change(move |ui| {
            let open = ui.global::<crate::Nav>().get_open();
            let s = st.borrow();
            if !open {
                s.tick_t.stop();
            } else if !s.tick_t.running() {
                let (w, st2) = (w.clone(), st.clone());
                s.tick_t
                    .start(TimerMode::Repeated, Duration::from_secs(15), move || {
                        if let Some(ui) = w.upgrade() {
                            refresh(&ui, &st2.borrow());
                        }
                    });
            }
        });
    }
    // Fires overdue reminders from before startup, then arms the timer.
    schedule(ui, shell, &state);
}
