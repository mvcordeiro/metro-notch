//! Timer page logic: end-instant model, pomodoro auto-switch, 1 Hz tick only while running.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Timer, TimerMode};
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::shell::Shell;
use crate::{win, MainWindow, Nav, TimerState};

static PAGE_H: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
const H_BASE: f32 = 368.0;
const H_CUSTOM: f32 = 416.0;

/// Timer page height: taller while the custom steppers are showing.
pub fn page_h() -> f32 {
    let v = PAGE_H.load(std::sync::atomic::Ordering::Relaxed);
    if v == 0 {
        H_BASE
    } else {
        f32::from_bits(v)
    }
}

fn fit_height(shell: &Shell, preset: i32) {
    let new_h = if preset == 2 { H_CUSTOM } else { H_BASE };
    let old_h = page_h();
    if (new_h - old_h).abs() > 0.5 {
        PAGE_H.store(new_h.to_bits(), std::sync::atomic::Ordering::Relaxed);
        shell.relayout_current(old_h);
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy)]
#[serde(default)]
struct Opts {
    auto_next: bool,
    notify: bool,
    warn_min: i32,
    chime_on: bool,
    chime_kind: i32,
    chime_volume: f32,
    preset: i32, // 0 = 25/5, 1 = 30/5, 2 = custom
    focus: i32,
    brk: i32,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            auto_next: true,
            notify: true,
            warn_min: 0,
            chime_on: true,
            chime_kind: 0,
            chime_volume: 0.6,
            preset: 0,
            focus: 25,
            brk: 5,
        }
    }
}

impl Opts {
    fn clamped(mut self) -> Self {
        self.warn_min = self.warn_min.clamp(0, 5);
        self.chime_kind = self.chime_kind.clamp(0, 2);
        self.chime_volume = self.chime_volume.clamp(0.0, 1.0);
        self.preset = self.preset.clamp(0, 2);
        self.focus = self.focus.clamp(5, 120);
        self.brk = self.brk.clamp(1, 30);
        self
    }
}

fn opts_path() -> std::path::PathBuf {
    crate::settings::data_dir().join("timer.json")
}

fn load_opts() -> Opts {
    std::fs::read_to_string(opts_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Opts>(&s).ok())
        .unwrap_or_default()
        .clamped()
}

fn save_opts(o: &Opts) {
    if let Ok(s) = serde_json::to_string_pretty(o) {
        let _ = std::fs::write(opts_path(), s);
    }
}

/// Remember the chosen focus and break lengths.
fn save_length(opts: &RefCell<Opts>, preset: i32, focus: i32, brk: i32) {
    let mut o = opts.borrow_mut();
    (o.preset, o.focus, o.brk) = (preset, focus, brk);
    *o = o.clamped();
    save_opts(&o);
}

fn push_opts(ui: &MainWindow, o: &Opts) {
    let g = ui.global::<TimerState>();
    g.set_auto_next(o.auto_next);
    g.set_notify(o.notify);
    g.set_warn_min(o.warn_min);
    g.set_chime_on(o.chime_on);
    g.set_chime_kind(o.chime_kind);
    g.set_chime_volume(o.chime_volume);
}

struct St {
    active: bool,
    running: bool,
    brk: bool,
    end: Instant,
    left: Duration, // remaining while paused
    focus: i32,
    brk_min: i32,
    tick: Timer,
    clock: Timer,
    warned: bool, // heads-up already shown for this phase
}

fn mmss(d: Duration) -> String {
    let s = (d.as_millis() as u64 + 999) / 1000;
    format!("{:02}:{:02}", s / 60, s % 60)
}

fn local_time() -> String {
    let t = unsafe { GetLocalTime() };
    crate::home::fmt_clock(t.wHour, t.wMinute)
}

fn mins(m: i32) -> Duration {
    Duration::from_secs(m.max(1) as u64 * 60)
}

fn push(ui: &MainWindow, st: &St) {
    let g = ui.global::<TimerState>();
    let rem = if st.running {
        st.end.saturating_duration_since(Instant::now())
    } else if st.active {
        st.left
    } else {
        mins(st.focus)
    };
    g.set_time_text(mmss(rem).into());
    let total = mins(if st.brk { st.brk_min } else { st.focus }).as_secs_f32();
    g.set_progress(if st.active {
        (1.0 - rem.as_secs_f32() / total).clamp(0.0, 1.0)
    } else {
        0.0
    });
    g.set_running(st.running);
    g.set_on_break(st.active && st.brk);
    g.set_active(st.active);
    g.set_local_time(local_time().into());
    crate::zones::refresh(ui);
    crate::ambient::on_timer_state(ui, st.running, st.active && st.brk);
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let g = ui.global::<TimerState>();
    let opts = Rc::new(RefCell::new(load_opts()));
    push_opts(ui, &opts.borrow());
    g.set_preset(opts.borrow().preset);
    g.set_focus_min(opts.borrow().focus);
    g.set_break_min(opts.borrow().brk);
    fit_height(shell, opts.borrow().preset);
    let st = Rc::new(RefCell::new(St {
        active: false,
        running: false,
        brk: false,
        end: Instant::now(),
        left: Duration::ZERO,
        focus: g.get_focus_min(),
        brk_min: g.get_break_min(),
        tick: Timer::default(),
        clock: Timer::default(),
        warned: false,
    }));
    push(ui, &st.borrow());

    let weak = ui.as_weak();
    // Keep the local clock fresh only while the island is open (ticker stopped when closed).
    {
        let (w, s) = (weak.clone(), st.clone());
        shell.on_view_change(move |ui| {
            let open = ui.global::<Nav>().get_open();
            if !open {
                s.borrow().clock.stop();
            } else if !s.borrow().clock.running() {
                push(ui, &s.borrow());
                let (w, s2) = (w.clone(), s.clone());
                s.borrow()
                    .clock
                    .start(TimerMode::Repeated, Duration::from_secs(15), move || {
                        if let Some(ui) = w.upgrade() {
                            push(&ui, &s2.borrow());
                        }
                    });
            }
        });
    }

    // Starts/stops the 1 Hz tick according to st.running.
    let sync_tick = {
        let (w, sh, s, op) = (weak.clone(), shell.clone(), st.clone(), opts.clone());
        Rc::new(move || {
            let b = s.borrow_mut();
            if b.running {
                let (w, sh, s2, op) = (w.clone(), sh.clone(), s.clone(), op.clone());
                b.tick
                    .start(TimerMode::Repeated, Duration::from_secs(1), move || {
                        let Some(ui) = w.upgrade() else { return };
                        let mut b = s2.borrow_mut();
                        let o = *op.borrow();
                        if b.running && Instant::now() >= b.end {
                            // Phase end: switch focus <-> break, then keep going or wait for the user.
                            let was_break = b.brk;
                            b.brk = !b.brk;
                            b.warned = false;
                            let d = mins(if b.brk { b.brk_min } else { b.focus });
                            if o.auto_next {
                                b.end = Instant::now() + d;
                            } else {
                                b.running = false;
                                b.left = d;
                                b.tick.stop();
                            }
                            if o.chime_on {
                                win::chime_tone(o.chime_kind, o.chime_volume);
                            }
                            if o.notify {
                                let (t, body) = match (was_break, o.auto_next) {
                                    (true, true) => (
                                        crate::settings::t("Break over", "Pausa encerrada"),
                                        crate::settings::t("Time to focus.", "Hora de focar."),
                                    ),
                                    (true, false) => (
                                        crate::settings::t("Break over", "Pausa encerrada"),
                                        crate::settings::t(
                                            "Press Start when you are ready to focus.",
                                            "Toque em Iniciar quando quiser focar.",
                                        ),
                                    ),
                                    (false, true) => (
                                        crate::settings::t("Focus complete", "Foco concluído"),
                                        crate::settings::t("Take a break.", "Faça uma pausa."),
                                    ),
                                    (false, false) => (
                                        crate::settings::t("Focus complete", "Foco concluído"),
                                        crate::settings::t(
                                            "Press Start to begin your break.",
                                            "Toque em Iniciar para começar a pausa.",
                                        ),
                                    ),
                                };
                                win::balloon(sh.hwnd(), t, body);
                            }
                        } else if b.running && o.notify && o.warn_min > 0 && !b.warned {
                            let left = b.end.saturating_duration_since(Instant::now());
                            let total = mins(if b.brk { b.brk_min } else { b.focus });
                            if left <= mins(o.warn_min) && total > mins(o.warn_min) {
                                b.warned = true;
                                let (t, body) = if b.brk {
                                    (
                                        crate::settings::t(
                                            "Break ending soon",
                                            "A pausa vai acabar",
                                        ),
                                        crate::settings::t(
                                            "Focus time is almost here.",
                                            "Quase hora de focar.",
                                        ),
                                    )
                                } else {
                                    (
                                        crate::settings::t(
                                            "Focus ending soon",
                                            "O foco vai acabar",
                                        ),
                                        crate::settings::t("Time to wrap up.", "Hora de concluir."),
                                    )
                                };
                                win::balloon(sh.hwnd(), t, body);
                            }
                        }
                        push(&ui, &b);
                    });
            } else {
                b.tick.stop();
            }
        })
    };

    let begin = {
        let (w, s, sy) = (weak.clone(), st.clone(), sync_tick.clone());
        Rc::new(move |f: i32, br: i32| {
            {
                let mut b = s.borrow_mut();
                b.focus = f;
                b.brk_min = br;
                b.brk = false;
                b.warned = false;
                b.active = true;
                b.running = true;
                b.end = Instant::now() + mins(f);
            }
            sy();
            if let Some(ui) = w.upgrade() {
                push(&ui, &s.borrow());
            }
        })
    };

    let reset = {
        let (w, s, sy) = (weak.clone(), st.clone(), sync_tick.clone());
        Rc::new(move || {
            {
                let mut b = s.borrow_mut();
                b.active = false;
                b.running = false;
                b.brk = false;
            }
            sy();
            if let Some(ui) = w.upgrade() {
                push(&ui, &s.borrow());
            }
        })
    };

    {
        let begin = begin.clone();
        g.on_start(move |f, b| begin(f, b));
    }
    {
        let (w, s, sy, begin) = (weak.clone(), st.clone(), sync_tick.clone(), begin.clone());
        g.on_toggle(move || {
            let (active, running) = {
                let b = s.borrow();
                (b.active, b.running)
            };
            if !active {
                let (f, br) = {
                    let b = s.borrow();
                    (b.focus, b.brk_min)
                };
                begin(f, br);
                return;
            }
            {
                let mut b = s.borrow_mut();
                if running {
                    b.left = b.end.saturating_duration_since(Instant::now());
                    b.running = false;
                } else {
                    b.end = Instant::now() + b.left;
                    b.running = true;
                }
            }
            sy();
            if let Some(ui) = w.upgrade() {
                push(&ui, &s.borrow());
            }
        });
    }
    {
        let reset = reset.clone();
        g.on_reset(move || reset());
    }
    {
        let (w, s, reset, sh, o) = (
            weak.clone(),
            st.clone(),
            reset.clone(),
            shell.clone(),
            opts.clone(),
        );
        g.on_set_preset(move |p| {
            let Some(ui) = w.upgrade() else { return };
            let g = ui.global::<TimerState>();
            let (f, b) = match p {
                0 => (25, 5),
                1 => (30, 5),
                _ => (g.get_focus_min(), g.get_break_min()),
            };
            g.set_preset(p);
            g.set_focus_min(f);
            g.set_break_min(b);
            {
                let mut st = s.borrow_mut();
                st.focus = f;
                st.brk_min = b;
            }
            reset();
            fit_height(&sh, p);
            save_length(&o, p, f, b);
        });
    }
    {
        let (w, s, reset, sh, o) = (
            weak.clone(),
            st.clone(),
            reset.clone(),
            shell.clone(),
            opts.clone(),
        );
        g.on_set_custom(move |f, b| {
            let Some(ui) = w.upgrade() else { return };
            let g = ui.global::<TimerState>();
            let f = f.clamp(5, 120);
            let b = b.clamp(1, 30);
            g.set_preset(2);
            g.set_focus_min(f);
            g.set_break_min(b);
            {
                let mut st = s.borrow_mut();
                st.focus = f;
                st.brk_min = b;
            }
            reset();
            fit_height(&sh, 2);
            save_length(&o, 2, f, b);
        });
    }

    {
        let (w, o) = (weak.clone(), opts.clone());
        let upd = Rc::new(move |f: &dyn Fn(&mut Opts)| {
            let mut b = o.borrow_mut();
            f(&mut b);
            *b = b.clamped();
            save_opts(&b);
            if let Some(ui) = w.upgrade() {
                push_opts(&ui, &b);
            }
        });
        {
            let u = upd.clone();
            g.on_set_auto_next(move |v| u(&|o| o.auto_next = v));
        }
        {
            let u = upd.clone();
            g.on_set_notify(move |v| u(&|o| o.notify = v));
        }
        {
            let u = upd.clone();
            g.on_set_warn(move |v| u(&|o| o.warn_min = v));
        }
        {
            let u = upd.clone();
            g.on_set_chime_on(move |v| u(&|o| o.chime_on = v));
        }
        {
            let u = upd.clone();
            g.on_set_chime_kind(move |v| {
                u(&|o| o.chime_kind = v);
            });
        }
        {
            let u = upd.clone();
            g.on_set_chime_volume(move |v| u(&|o| o.chime_volume = v));
        }
    }
    {
        let o = opts.clone();
        g.on_test_chime(move || {
            let o = *o.borrow();
            win::chime_tone(o.chime_kind, o.chime_volume);
        });
    }
}
