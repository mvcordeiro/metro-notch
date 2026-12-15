//! Frutiger Aero sky scene: drifts the bubbles behind the open island.
//! The clock runs only while the island is open on that theme with full motion; closed, on another theme or with reduced
//! motion it is stopped, so nothing wakes the event loop (see docs/PRIVACY-AND-BATTERY.md: no animation-tick()).

use std::cell::Cell;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Timer, TimerMode};

use crate::shell::Shell;
use crate::{Appearance, MainWindow, Nav, Theme};

const FRUTIGER_AERO: i32 = 24;

thread_local! {
    static TICK: Timer = Timer::default();
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    shell.on_view_change(sync);
    sync(ui);
}

/// Start or stop the scene clock to match the island's state. Also called after every appearance change.
pub fn sync(ui: &MainWindow) {
    let want = ui.global::<Nav>().get_open()
        && ui.global::<Appearance>().get_theme() == FRUTIGER_AERO
        && !ui.global::<Theme>().get_reduced_motion();
    TICK.with(|t| {
        if !want {
            t.stop();
            LAST.with(|l| l.set(None));
            return;
        }
        if t.running() {
            return;
        }
        LAST.with(|l| l.set(Some(Instant::now())));
        let weak = ui.as_weak();
        t.start(TimerMode::Repeated, Duration::from_millis(33), move || {   // 30 fps: slow, soft drift
            let Some(ui) = weak.upgrade() else { return };
            let now = Instant::now();
            let dt = LAST.with(|l| l.replace(Some(now))).map_or(0.0, |p| (now - p).as_secs_f32());
            let th = ui.global::<Theme>();
            th.set_scene_t((th.get_scene_t() + dt) % 3600.0);
        });
    });
}
