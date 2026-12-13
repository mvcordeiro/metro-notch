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
    if v == 0 { H_BASE } else { f32::from_bits(v) }
}

fn fit_height(shell: &Shell, preset: i32) {
    let new_h = if preset == 2 { H_CUSTOM } else { H_BASE };
    let old_h = page_h();
    if (new_h - old_h).abs() > 0.5 {
        PAGE_H.store(new_h.to_bits(), std::sync::atomic::Ordering::Relaxed);
        shell.relayout_current(old_h);
    }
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

fn push(ui: &MainWindow, shell: &Shell, st: &St) {
    let g = ui.global::<TimerState>();
    let was = g.get_active();
    let rem = if st.running { st.end.saturating_duration_since(Instant::now()) } else if st.active { st.left } else { mins(st.focus) };
    g.set_time_text(mmss(rem).into());
    let total = mins(if st.brk { st.brk_min } else { st.focus }).as_secs_f32();
    g.set_progress(if st.active { (1.0 - rem.as_secs_f32() / total).clamp(0.0, 1.0) } else { 0.0 });
    g.set_running(st.running);
    g.set_on_break(st.active && st.brk);
    g.set_active(st.active);
    g.set_local_time(local_time().into());
    crate::zones::refresh(ui);
    crate::ambient::on_timer_state(ui, st.running, st.active && st.brk);
    if was != st.active {
        shell.sync_closed_window();
    }
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let g = ui.global::<TimerState>();
    let st = Rc::new(RefCell::new(St {
        active: false, running: false, brk: false, end: Instant::now(), left: Duration::ZERO,
        focus: g.get_focus_min(), brk_min: g.get_break_min(), tick: Timer::default(), clock: Timer::default(),
    }));
    push(ui, shell, &st.borrow());

    let weak = ui.as_weak();
    // Keep the local clock fresh only while the island is open (ticker stopped when closed).
    {
        let (w, sh, s) = (weak.clone(), shell.clone(), st.clone());
        shell.on_view_change(move |ui| {
            let open = ui.global::<Nav>().get_open();
            if !open {
                s.borrow().clock.stop();
            } else if !s.borrow().clock.running() {
                push(ui, &sh, &s.borrow());
                let (w, sh, s2) = (w.clone(), sh.clone(), s.clone());
                s.borrow().clock.start(TimerMode::Repeated, Duration::from_secs(15), move || {
                    if let Some(ui) = w.upgrade() {
                        push(&ui, &sh, &s2.borrow());
                    }
                });
            }
        });
    }

    // Starts/stops the 1 Hz tick according to st.running.
    let sync_tick = {
        let (w, sh, s) = (weak.clone(), shell.clone(), st.clone());
        Rc::new(move || {
            let b = s.borrow_mut();
            if b.running {
                let (w, sh, s2) = (w.clone(), sh.clone(), s.clone());
                b.tick.start(TimerMode::Repeated, Duration::from_secs(1), move || {
                    let Some(ui) = w.upgrade() else { return };
                    let mut b = s2.borrow_mut();
                    if b.running && Instant::now() >= b.end {
                        // Phase end: auto-switch focus <-> break.
                        let was_break = b.brk;
                        b.brk = !b.brk;
                        let d = mins(if b.brk { b.brk_min } else { b.focus });
                        b.end = Instant::now() + d;
                        win::chime();
                        let (t, body) = if was_break { (crate::settings::t("Break over", "Pausa encerrada"), crate::settings::t("Time to focus.", "Hora de focar.")) } else { (crate::settings::t("Focus complete", "Foco concluído"), crate::settings::t("Take a break.", "Faça uma pausa.")) };
                        win::balloon(sh.hwnd(), t, body);
                    }
                    push(&ui, &sh, &b);
                });
            } else {
                b.tick.stop();
            }
        })
    };

    let begin = {
        let (w, sh, s, sy) = (weak.clone(), shell.clone(), st.clone(), sync_tick.clone());
        Rc::new(move |f: i32, br: i32| {
            {
                let mut b = s.borrow_mut();
                b.focus = f; b.brk_min = br; b.brk = false;
                b.active = true; b.running = true;
                b.end = Instant::now() + mins(f);
            }
            sy();
            if let Some(ui) = w.upgrade() { push(&ui, &sh, &s.borrow()); }
        })
    };

    let reset = {
        let (w, sh, s, sy) = (weak.clone(), shell.clone(), st.clone(), sync_tick.clone());
        Rc::new(move || {
            {
                let mut b = s.borrow_mut();
                b.active = false; b.running = false; b.brk = false;
            }
            sy();
            if let Some(ui) = w.upgrade() { push(&ui, &sh, &s.borrow()); }
        })
    };

    {
        let begin = begin.clone();
        g.on_start(move |f, b| begin(f, b));
    }
    {
        let (w, sh, s, sy, begin) = (weak.clone(), shell.clone(), st.clone(), sync_tick.clone(), begin.clone());
        g.on_toggle(move || {
            let (active, running) = { let b = s.borrow(); (b.active, b.running) };
            if !active {
                let (f, br) = { let b = s.borrow(); (b.focus, b.brk_min) };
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
            if let Some(ui) = w.upgrade() { push(&ui, &sh, &s.borrow()); }
        });
    }
    {
        let reset = reset.clone();
        g.on_reset(move || reset());
    }
    {
        let (w, s, reset, sh) = (weak.clone(), st.clone(), reset.clone(), shell.clone());
        g.on_set_preset(move |p| {
            let Some(ui) = w.upgrade() else { return };
            let g = ui.global::<TimerState>();
            let (f, b) = match p { 0 => (25, 5), 1 => (30, 5), _ => (g.get_focus_min(), g.get_break_min()) };
            g.set_preset(p);
            g.set_focus_min(f);
            g.set_break_min(b);
            { let mut st = s.borrow_mut(); st.focus = f; st.brk_min = b; }
            reset();
            fit_height(&sh, p);
        });
    }
    {
        let (w, s, reset, sh) = (weak.clone(), st.clone(), reset.clone(), shell.clone());
        g.on_set_custom(move |f, b| {
            let Some(ui) = w.upgrade() else { return };
            let g = ui.global::<TimerState>();
            let f = f.clamp(5, 120);
            let b = b.clamp(1, 30);
            g.set_preset(2);
            g.set_focus_min(f);
            g.set_break_min(b);
            { let mut st = s.borrow_mut(); st.focus = f; st.brk_min = b; }
            reset();
            fit_height(&sh, 2);
        });
    }
}
