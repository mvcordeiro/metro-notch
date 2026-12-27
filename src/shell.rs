//! Island window state machine: hover/open/close, sizing, page navigation, visibility.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Timer, TimerMode};
use windows::Win32::Foundation::HWND;

use crate::win::{self, WinEvent};
use crate::{Activity, MainWindow, Nav};

pub const PAGES: [(f32, f32); 10] = [
    (820.0, 376.0), // home
    (820.0, 298.0), // music
    (820.0, 316.0), // timer
    (820.0, 280.0), // reminders
    (820.0, 487.0), // shelf
    (820.0, 668.0), // settings
    (820.0, 420.0), // agenda
    (820.0, 482.0), // controls
    (820.0, 420.0), // onboarding
    (820.0, 340.0), // agents
];
const SLACK: f32 = 28.0; // room for spring overshoot, logical px
const FLARE: f32 = 12.0;
/// Idle edge line is 128x4; the window is just that plus the hover tolerance, so the transparent
/// rest of the closed window never swallows hovers or clicks meant for apps underneath.
const LINE_VIS: (f32, f32) = (128.0, 4.0);
const TOL_X: f32 = 6.0; // hover tolerance beside the visible closed shape, logical px
const TOL_Y: f32 = 4.0; // ... and below it
const LINE_WIN: (f32, f32) = (LINE_VIS.0 + 2.0 * TOL_X, LINE_VIS.1 + TOL_Y);
const OPEN_TOL: f32 = 4.0; // hover tolerance around the open island, logical px
const EXTRA_PAD: f32 = 8.0; // window padding callers add around a closed activity pill (width)
/// Grace window after an open page/sub-panel resizes so shrinking under the cursor does not
/// trigger a spurious close from WM_MOUSELEAVE or the 100 ms cursor poll.
const RESIZE_GRACE: Duration = Duration::from_millis(1500);

fn resize_grace_active(until: Option<Instant>, now: Instant) -> bool {
    until.is_some_and(|deadline| now < deadline)
}

fn should_hide_window(paused: bool, fullscreen: bool, pinned: bool) -> bool {
    paused || (fullscreen && !pinned)
}

fn now_playing_window(geo: crate::appearance::Geo) -> (f32, f32) {
    let (width, height) = geo.now_playing_body();
    (width + EXTRA_PAD, height + 2.0)
}

pub struct Cfg {
    pub open_on_hover: bool,
    pub hover_delay_ms: u64,
    pub close_after_ms: Option<u64>, // None = never
}

struct Inner {
    ui: slint::Weak<MainWindow>,
    hwnd: HWND,
    open: bool,
    hover: bool,
    paused: bool,
    fullscreen: bool,
    text_focus: bool,
    pinned: bool,
    dragging: bool,
    cfg: Cfg,
    geo: crate::appearance::Geo,
    hover_t: Timer,
    close_t: Timer,
    shrink_t: Timer,
    poll_t: Timer, // while open: re-checks the cursor, because the OS sends one single leave message
    fullscreen_t: Timer, // while hidden for fullscreen: re-checks so exiting fullscreen in-place restores Notch
    sticky: bool, // opened from the tray / hotkey with the cursor elsewhere: stay open until it has been hovered once
    resize_grace_until: Option<Instant>,
    listeners: Vec<Rc<dyn Fn(&MainWindow)>>,
    act: Option<(f32, f32)>, // live-activity pill (HUD / charging) window size while closed
    np: Option<(f32, f32)>,  // now-playing mini activity window size while closed
    ev: Option<(f32, f32)>,  // system-event pill (Bluetooth / Wi-Fi / USB) window size while closed
}

#[derive(Clone)]
pub struct Shell(Rc<RefCell<Inner>>);

impl Shell {
    pub fn install(ui: &MainWindow) -> Option<Shell> {
        let hwnd = win::find_main()?;
        win::apply_styles(hwnd);
        let sh = Shell(Rc::new(RefCell::new(Inner {
            ui: ui.as_weak(),
            hwnd,
            open: false,
            hover: false,
            paused: false,
            fullscreen: false,
            text_focus: false,
            pinned: std::env::var_os("NOTCH_PIN").is_some(),
            dragging: false,
            cfg: Cfg {
                open_on_hover: true,
                hover_delay_ms: 150,
                close_after_ms: Some(500),
            },
            geo: Default::default(),
            hover_t: Timer::default(),
            close_t: Timer::default(),
            shrink_t: Timer::default(),
            poll_t: Timer::default(),
            fullscreen_t: Timer::default(),
            sticky: false,
            resize_grace_until: None,
            listeners: Vec::new(),
            act: None,
            np: None,
            ev: None,
        })));
        let s2 = sh.clone();
        win::install(hwnd, Rc::new(move |e| s2.on_event(e)));
        let nav = ui.global::<Nav>();
        let s3 = sh.clone();
        nav.on_navigate(move |i| s3.navigate(i as usize));
        let s4 = sh.clone();
        nav.on_request_close(move || s4.close());
        let s5 = sh.clone();
        win::set_wheel_handler(Rc::new(move |d, h| s5.on_wheel(d, h)));
        sh.sync_closed_window();
        Some(sh)
    }

    pub fn hwnd(&self) -> HWND {
        self.0.borrow().hwnd
    }

    pub fn set_cfg(&self, cfg: Cfg) {
        self.0.borrow_mut().cfg = cfg;
    }

    /// New display mode / placement / size settings: re-place the window and retarget the island.
    pub fn set_geo(&self, g: crate::appearance::Geo) {
        if self.0.borrow().geo == g {
            return;
        }
        {
            let mut inner = self.0.borrow_mut();
            inner.geo = g;
            if inner.np.is_some() {
                inner.np = Some(now_playing_window(g));
            }
        }
        if let Some(ui) = self.ui() {
            let activity = ui.global::<Activity>();
            let (width, height) = g.now_playing_body();
            activity.set_np_w(width);
            activity.set_np_h(height);
        }
        if self.is_open() {
            self.layout_open(None);
            self.apply_targets(true);
        } else {
            self.sync_closed_window();
            self.apply_targets(false);
        }
    }

    /// Register a callback run whenever the island opens, closes or changes page.
    /// Used by pages to start/stop their own tickers so nothing runs while closed.
    pub fn on_view_change(&self, f: impl Fn(&MainWindow) + 'static) {
        self.0.borrow_mut().listeners.push(Rc::new(f));
    }

    pub fn is_open(&self) -> bool {
        self.0.borrow().open
    }

    fn ui(&self) -> Option<MainWindow> {
        self.0.borrow().ui.upgrade()
    }

    fn scale(&self) -> f32 {
        self.ui().map(|u| u.window().scale_factor()).unwrap_or(1.0)
    }

    fn place(&self, w: f32, h: f32) {
        let s = self.scale();
        let (hwnd, g) = {
            let i = self.0.borrow();
            (i.hwnd, i.geo)
        };
        win::place_at(
            hwnd,
            (w * s).round() as i32,
            (h * s).round() as i32,
            g.h_align,
            (g.h_offset as f32 * s).round() as i32,
            (g.top() * s).round() as i32,
        );
    }

    /// OS window size for the closed state.
    pub fn sync_closed_window(&self) {
        if self.0.borrow().open {
            return;
        }
        let g = self.0.borrow().geo;
        let (mut w, mut h) = match g.closed_body() {
            Some((bw, bh)) => (
                bw + if g.mode == 1 { 2.0 * FLARE } else { 0.0 } + 4.0,
                bh + 2.0,
            ),
            None => LINE_WIN,
        };
        let flares = if g.mode == 1 { 2.0 * FLARE } else { 0.0 }; // Notch mode draws flares around closed activities
        for (ew, eh) in {
            let i = self.0.borrow();
            [i.act, i.np, i.ev]
        }
        .into_iter()
        .flatten()
        {
            w = w.max(ew + flares);
            h = h.max(eh);
        }
        self.place(w, h);
    }

    /// Reserve window room for a closed-state activity. `slot` 0 = HUD/charging pill, 1 = now playing.
    pub fn set_closed_extra(&self, slot: usize, size: Option<(f32, f32)>) {
        {
            let mut i = self.0.borrow_mut();
            let cell = match slot {
                0 => &mut i.act,
                2 => &mut i.ev,
                _ => &mut i.np,
            };
            if *cell == size {
                return;
            }
            *cell = size;
        }
        if !self.is_open() {
            self.sync_closed_window();
        }
    }

    pub fn reserve_now_playing(&self) {
        let geo = self.0.borrow().geo;
        self.set_closed_extra(1, Some(now_playing_window(geo)));
    }

    pub fn ui_handle(&self) -> Option<MainWindow> {
        self.ui()
    }

    fn on_wheel(&self, delta: i32, horizontal: bool) -> bool {
        if self.0.borrow().paused {
            return false;
        }
        if !self.is_open() {
            return !horizontal && self.closed_hit() && crate::hud::wheel_volume(self, delta);
        }
        if !crate::hud::WHEEL_PAGES.load(std::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        // Vertical wheel switches pages only over the tab strip, so page content can still scroll.
        let hwnd = self.0.borrow().hwnd;
        let over_tabs = unsafe {
            use windows::Win32::Foundation::{POINT, RECT};
            use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};
            let (mut pt, mut r) = (POINT::default(), RECT::default());
            GetCursorPos(&mut pt).is_ok()
                && GetWindowRect(hwnd, &mut r).is_ok()
                && pt.y - r.top < (52.0 * self.scale()) as i32
        };
        if !horizontal && !over_tabs {
            return false;
        }
        thread_local!(static LAST: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) });
        let now = std::time::Instant::now();
        if LAST
            .with(|l| l.get())
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(250))
        {
            return true;
        }
        let Some(ui) = self.ui() else { return false };
        let n = ui.global::<Nav>();
        let cur = n.get_page();
        if cur == 8 {
            return false;
        }
        let order: Vec<i32> = [
            (0, n.get_show_home()),
            (1, n.get_show_music()),
            (2, n.get_show_timer()),
            (3, n.get_show_reminders()),
            (4, n.get_show_shelf()),
            (6, n.get_show_agenda()),
            (7, n.get_show_controls()),
            (9, true),
            (5, true),
        ]
        .into_iter()
        .filter(|(_, v)| *v)
        .map(|(i, _)| i)
        .collect();
        let Some(pos) = order.iter().position(|&p| p == cur) else {
            return false;
        };
        let forward = if horizontal { delta > 0 } else { delta < 0 };
        let np = if forward {
            pos + 1
        } else {
            pos.wrapping_sub(1)
        };
        if let Some(&page) = order.get(np) {
            LAST.with(|l| l.set(Some(now)));
            self.navigate(page as usize);
        }
        true
    }

    fn current_page_size(&self) -> (f32, f32) {
        let p = self
            .ui()
            .map(|u| u.global::<Nav>().get_page() as usize)
            .unwrap_or(0);
        let (w, mut h) = PAGES.get(p).copied().unwrap_or(PAGES[0]);
        if p == 0 {
            h = crate::home_layout::page_h(); // Home grows to fit a third row
        } else if p == 5 {
            h = crate::settings::page_h(); // Settings fits its sub-tab
        } else if p == 2 {
            h = crate::timer::page_h(); // Timer grows when the custom steppers show
        }
        if p == 7 {
            if let Some(ui) = self.ui() {
                h = ui
                    .global::<crate::ControlsState>()
                    .get_target_height()
                    .min(self.max_page_h());
            }
        }
        if p != 8
            && self
                .ui()
                .is_some_and(|ui| ui.global::<crate::MeetingState>().get_show())
        {
            h += crate::meeting::HUD_HEIGHT;
        }
        (w * self.0.borrow().geo.scale, h)
    }

    pub fn set_dragging(&self, on: bool) {
        let hwnd = {
            let mut i = self.0.borrow_mut();
            i.dragging = on;
            i.hwnd
        };
        win::set_capture(hwnd, on);
        if !on && self.is_open() && !self.open_hit() {
            self.hover_changed(false);
        }
    }

    pub fn max_page_h(&self) -> f32 {
        let top = self.0.borrow().geo.top();
        let sf = self.ui().map(|u| u.window().scale_factor()).unwrap_or(1.0);
        let work_h = win::work_area_height_px() as f32 / sf;
        (work_h - top - SLACK - 16.0).max(260.0)
    }

    pub fn open_page_w(&self) -> f32 {
        PAGES[0].0 * self.0.borrow().geo.scale
    }

    fn on_event(&self, e: WinEvent) {
        match e {
            WinEvent::MouseEnter => {
                if self.is_open() {
                    self.hover_changed(true);
                }
            }
            WinEvent::MouseMove => self.on_mouse_move(),
            WinEvent::MouseLeave => self.hover_changed(false),
            WinEvent::CaptureLost => {
                if self.0.borrow().dragging && !win::left_button_down() {
                    self.set_dragging(false);
                    if let Some(ui) = self.ui() {
                        ui.global::<crate::HomeLayout>().invoke_commit();
                    }
                }
            }
            WinEvent::Hotkey | WinEvent::TrayLeft => self.toggle_sticky(),
            WinEvent::TrayRight => {
                let (hwnd, paused) = {
                    let i = self.0.borrow();
                    (i.hwnd, i.paused)
                };
                match win::tray_menu(hwnd, paused, self.0.borrow().pinned) {
                    Some(win::MENU_SETTINGS) => {
                        self.navigate(5);
                    }
                    Some(win::MENU_TOUR) => {
                        if let Some(ui) = self.ui() {
                            ui.global::<crate::OnboardState>().set_step(0);
                        }
                        self.navigate(8);
                    }
                    Some(win::MENU_PIN) => {
                        let p = !self.0.borrow().pinned;
                        self.0.borrow_mut().pinned = p;
                        if p {
                            self.open(None);
                        }
                    }
                    Some(win::MENU_PAUSE) => self.set_paused(!paused),
                    Some(win::MENU_QUIT) => {
                        win::remove_tray(hwnd);
                        let _ = slint::quit_event_loop();
                    }
                    _ => {}
                }
            }
            WinEvent::DisplayChange => self.refresh_visibility(true),
            WinEvent::TimeOrResume => {
                crate::appearance::reschedule_auto_theme();
                self.refresh_visibility(true);
            }
            WinEvent::ThemeChanged => crate::appearance::system_theme_changed(),
            WinEvent::ForegroundChanged => {
                self.refresh_visibility(false);
            }
            WinEvent::PowerStatus => crate::hud::on_power(self),
            WinEvent::Brightness(p) => crate::hud::on_brightness(self, p),
            WinEvent::Volume(mask, arrived) => crate::events::on_volume(mask, arrived),
            WinEvent::Click => {
                let (open, hover, paused) = {
                    let i = self.0.borrow();
                    (i.open, i.cfg.open_on_hover, i.paused)
                };
                if !open && !hover && !paused && self.closed_hit() {
                    self.open(None);
                }
            }
            WinEvent::MiddleClick => {
                if !self.is_open() && self.closed_hit() {
                    crate::hud::toggle_play(self);
                }
            }
            WinEvent::Drop => crate::files::on_drop(self),
        }
    }

    fn set_paused(&self, p: bool) {
        self.0.borrow_mut().paused = p;
        win::set_paused(p);
        if p {
            self.close();
        }
        self.refresh_visibility(true);
    }

    fn refresh_visibility(&self, reposition: bool) {
        let (hwnd, hide, watch_fs) = {
            let mut i = self.0.borrow_mut();
            i.fullscreen = win::other_app_fullscreen();
            let hide = should_hide_window(i.paused, i.fullscreen, i.pinned);
            (i.hwnd, hide, hide && i.fullscreen && !i.paused)
        };
        if watch_fs {
            if !self.0.borrow().fullscreen_t.running() {
                let me = self.clone();
                self.0.borrow().fullscreen_t.start(
                    TimerMode::Repeated,
                    Duration::from_secs(2),
                    move || {
                        if !win::other_app_fullscreen() {
                            me.refresh_visibility(true);
                        }
                    },
                );
            }
        } else {
            self.0.borrow().fullscreen_t.stop();
        }
        if hide && self.is_open() {
            self.close();
        }
        win::show(hwnd, !hide);
        if reposition && !hide {
            if self.is_open() {
                self.layout_open(None);
            } else {
                self.sync_closed_window();
            }
        }
    }

    fn hover_changed(&self, inside: bool) {
        // Ignore spurious leave events (focus changes) while the cursor is still over us or a text field is active.
        if !inside {
            if self.0.borrow().dragging {
                return;
            }
            if !self.is_open() {
                // Closed: just forget the pending hover; there is nothing to close.
                self.0.borrow_mut().hover = false;
                self.0.borrow().hover_t.stop();
                return;
            }
            if self.in_resize_grace() {
                return;
            }
            if self
                .ui()
                .map(|u| u.global::<Nav>().get_page() == 8)
                .unwrap_or(false)
            {
                return; // keep the welcome tour open
            }
            if self.open_hit() {
                return; // still over the island (focus changes send stray leave messages)
            }
        }
        let (open, open_on_hover, delay, close_after) = {
            let mut i = self.0.borrow_mut();
            i.hover = inside;
            (
                i.open,
                i.cfg.open_on_hover,
                i.cfg.hover_delay_ms,
                i.cfg.close_after_ms,
            )
        };
        let weak = self.clone();
        if inside {
            self.0.borrow_mut().sticky = false;
            self.0.borrow().close_t.stop();
            if !open && open_on_hover {
                if delay == 0 {
                    self.open(None);
                } else {
                    self.0.borrow().hover_t.start(
                        TimerMode::SingleShot,
                        Duration::from_millis(delay),
                        move || {
                            if weak.0.borrow().hover {
                                weak.open(None);
                            }
                        },
                    );
                }
            }
        } else {
            self.0.borrow().hover_t.stop();
            if open {
                if let Some(ms) = close_after {
                    self.0.borrow().close_t.start(
                        TimerMode::SingleShot,
                        Duration::from_millis(ms),
                        move || {
                            if !weak.0.borrow().hover {
                                weak.close();
                            }
                        },
                    );
                }
            }
        }
    }

    /// Visible closed shapes, (w, h) in logical px, each centred on the window and touching its top.
    fn closed_shapes(&self) -> Vec<(f32, f32)> {
        let (g, ex) = {
            let i = self.0.borrow();
            (
                i.geo,
                [(i.act, EXTRA_PAD), (i.np, EXTRA_PAD), (i.ev, EXTRA_PAD)],
            )
        };
        let mut v = vec![match g.closed_body() {
            Some((bw, bh)) => (bw + if g.mode == 1 { 2.0 * FLARE } else { 0.0 }, bh),
            None => LINE_VIS,
        }];
        for (sz, pad) in ex {
            if let Some((w, h)) = sz {
                v.push((
                    w - pad + if g.mode == 1 { 2.0 * FLARE } else { 0.0 },
                    h - 2.0,
                ));
            }
        }
        v
    }

    /// Cursor position in logical px relative to the window top-left, plus the window width.
    fn cursor_logical(&self) -> Option<(f32, f32, f32)> {
        let s = self.scale();
        let (x, y, w, _) = win::cursor_rel(self.0.borrow().hwnd)?;
        Some((x as f32 / s, y as f32 / s, w as f32 / s))
    }

    /// True when the cursor is on the visible closed shape (edge line, closed notch/island body or
    /// a live activity), with a few px of tolerance. The invisible rest of the window does not count.
    fn closed_hit(&self) -> bool {
        let Some((x, y, ww)) = self.cursor_logical() else {
            return false;
        };
        let dx = (x - ww / 2.0).abs();
        self.closed_shapes()
            .into_iter()
            .any(|(w, h)| dx <= w / 2.0 + TOL_X && y >= 0.0 && y <= h + TOL_Y)
    }

    /// True when the cursor is on the open island (its page size, not the surrounding spring slack).
    fn open_hit(&self) -> bool {
        let Some((x, y, ww)) = self.cursor_logical() else {
            return false;
        };
        let (w, h) = self.current_page_size();
        (x - ww / 2.0).abs() <= w / 2.0 + OPEN_TOL && y <= h + OPEN_TOL
    }

    fn on_mouse_move(&self) {
        let (open, paused, hover) = {
            let i = self.0.borrow();
            (i.open, i.paused, i.hover)
        };
        if paused {
            return;
        }
        let inside = if open {
            self.open_hit()
        } else {
            self.closed_hit()
        };
        if inside != hover {
            self.hover_changed(inside);
        }
    }

    /// Resize the OS window for the open island. `prev` = previous page size to keep large during a transition.
    fn layout_open(&self, prev: Option<(f32, f32)>) {
        let (w, h) = self.current_page_size();
        let (mw, mh) = prev
            .map(|(pw, ph)| (w.max(pw), h.max(ph)))
            .unwrap_or((w, h));
        self.place(mw + 2.0 * SLACK, mh + SLACK);
        if prev.is_some() {
            let me = self.clone();
            self.0.borrow().shrink_t.start(
                TimerMode::SingleShot,
                Duration::from_millis(750),
                move || {
                    if me.0.borrow().open {
                        let (w, h) = me.current_page_size();
                        me.place(w + 2.0 * SLACK, h + SLACK);
                    }
                },
            );
        }
    }

    fn apply_targets(&self, open: bool) {
        let Some(ui) = self.ui() else { return };
        let nav = ui.global::<Nav>();
        if open {
            let (w, h) = self.current_page_size();
            nav.set_page_w(w);
            nav.set_page_h(h);
            nav.set_target_w(w);
            nav.set_target_h(h);
        } else {
            let (bw, bh) = self.0.borrow().geo.closed_body().unwrap_or((128.0, 4.0));
            nav.set_target_w(bw);
            nav.set_target_h(bh);
        }
        nav.set_open(open);
        let ls = self.0.borrow().listeners.clone();
        for l in ls {
            l(&ui);
        }
    }

    pub fn open(&self, page: Option<usize>) {
        let (paused, pinned, was_fs, hwnd) = {
            let i = self.0.borrow();
            (i.paused, i.pinned, i.fullscreen, i.hwnd)
        };
        if paused {
            return;
        }
        if was_fs {
            let fs = win::other_app_fullscreen();
            self.0.borrow_mut().fullscreen = fs;
            if should_hide_window(false, fs, pinned) {
                return;
            }
            self.0.borrow().fullscreen_t.stop();
            win::show(hwnd, true);
        }
        if let (Some(p), Some(ui)) = (page, self.ui()) {
            ui.global::<Nav>().set_page(p as i32);
        }
        {
            let i = self.0.borrow();
            i.shrink_t.stop();
            i.close_t.stop();
        }
        self.0.borrow_mut().open = true;
        self.layout_open(None);
        self.apply_targets(true);
        self.start_poll();
    }

    /// While open, check the cursor every 100 ms. Windows reports the pointer leaving the window only once, and that
    /// report is ignored when the cursor is still inside the tolerance band, so without this the island could stay open.
    fn start_poll(&self) {
        let me = self.clone();
        self.0
            .borrow()
            .poll_t
            .start(TimerMode::Repeated, Duration::from_millis(100), move || {
                let (open, hover, paused, dragging) = {
                    let i = me.0.borrow();
                    (i.open, i.hover, i.paused, i.dragging)
                };
                if !open {
                    me.0.borrow().poll_t.stop();
                } else if dragging && !win::left_button_down() {
                    me.set_dragging(false);
                    if let Some(ui) = me.ui() {
                        ui.global::<crate::HomeLayout>().invoke_commit();
                    }
                } else if hover && !paused && !dragging && !me.open_hit() {
                    me.hover_changed(false);
                }
            });
    }

    /// Tray click / hotkey: toggles, and an island opened this way stays until the pointer has visited it.
    fn toggle_sticky(&self) {
        if self.is_open() {
            self.close();
        } else {
            self.open(None);
            self.0.borrow_mut().sticky = self.is_open();
        }
    }

    pub fn close(&self) {
        if !self.0.borrow().open || self.0.borrow().pinned {
            return;
        }
        self.0.borrow_mut().open = false;
        self.0.borrow_mut().hover = false;
        self.0.borrow_mut().sticky = false;
        self.0.borrow_mut().resize_grace_until = None;
        self.0.borrow().poll_t.stop();
        self.0.borrow().hover_t.stop();
        self.0.borrow().close_t.stop();
        if let Some(h) = self.ui() {
            self.set_text_focus(false);
            let _ = h;
        }
        self.apply_targets(false);
        let me = self.clone();
        // Keep the big OS window until the close animation has finished, then shrink it once.
        let ms = self
            .ui()
            .map(|u| u.global::<crate::Appearance>().get_close_ms() as u64)
            .unwrap_or(400)
            .min(1500)
            + 120;
        self.0.borrow().shrink_t.start(
            TimerMode::SingleShot,
            Duration::from_millis(ms),
            move || {
                if !me.0.borrow().open {
                    me.sync_closed_window();
                }
            },
        );
    }

    pub fn navigate(&self, page: usize) {
        let Some(ui) = self.ui() else { return };
        if !self.is_open() {
            self.open(Some(page));
            return;
        }
        let prev = self.current_page_size();
        ui.global::<Nav>().set_page(page as i32);
        if page == 9 {
            crate::agents::refresh_if_stale(&ui);
        }
        self.layout_open(Some(prev));
        self.apply_targets(true);
    }

    fn in_resize_grace(&self) -> bool {
        resize_grace_active(self.0.borrow().resize_grace_until, Instant::now())
    }

    fn arm_resize_grace(&self) {
        let mut i = self.0.borrow_mut();
        i.resize_grace_until = Some(Instant::now() + RESIZE_GRACE);
        i.close_t.stop();
        if !i.sticky {
            i.hover = true;
        }
    }

    /// Home changed height (third row appeared or went away while the island is open): resize smoothly.
    /// Same as `relayout_page` but for whatever page is showing (Timer custom row, Controls sub-panels).
    pub fn relayout_current(&self, old_h: f32) {
        if !self.is_open() {
            return;
        }
        let (w, new_h) = self.current_page_size();
        if (new_h - old_h).abs() > 0.5 {
            self.arm_resize_grace();
        }
        self.layout_open(Some((w, old_h)));
        self.apply_targets(true);
    }

    pub fn relayout_page(&self, old_h: f32) {
        if !self.is_open() {
            return;
        }
        let Some(ui) = self.ui() else { return };
        if ui.global::<Nav>().get_page() != 0 {
            return;
        }
        let (w, new_h) = self.current_page_size();
        if (new_h - old_h).abs() > 0.5 {
            self.arm_resize_grace();
        }
        self.layout_open(Some((w, old_h)));
        self.apply_targets(true);
    }

    /// Grant/revoke keyboard focus (text fields). Called by pages with text input.
    pub fn set_text_focus(&self, on: bool) {
        self.0.borrow_mut().text_focus = on;
        win::set_focusable(self.0.borrow().hwnd, on);
        if !on && self.is_open() && !win::cursor_in_window(self.0.borrow().hwnd) {
            self.hover_changed(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_grace_window_protects_until_deadline() {
        let now = Instant::now();
        assert!(!resize_grace_active(None, now));
        let deadline = now + RESIZE_GRACE;
        assert!(resize_grace_active(Some(deadline), now));
        assert!(resize_grace_active(
            Some(deadline),
            now + Duration::from_millis(800)
        ));
        assert!(!resize_grace_active(Some(deadline), deadline));
        assert!(!resize_grace_active(
            Some(deadline),
            deadline + Duration::from_millis(1)
        ));
    }

    #[test]
    fn hide_window_respects_pause_fullscreen_and_pin() {
        assert!(!should_hide_window(false, false, false));
        assert!(should_hide_window(true, false, false));
        assert!(should_hide_window(true, false, true));
        assert!(should_hide_window(false, true, false));
        assert!(!should_hide_window(false, true, true));
    }
}
