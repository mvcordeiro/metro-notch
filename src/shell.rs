//! Notch window state machine: docking, hover, glance bubble, open panel, dragging the rail, visibility.
//!
//! The window covers the whole screen edge the rail is docked to and never resizes while the notch is in use. A window
//! region limits it to the shapes that are visible, so everything else on that edge keeps its hovers and clicks.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
use windows::Win32::Foundation::HWND;

use crate::dock::{self, Dock, Presence, Rect};
use crate::win::{self, WinEvent};
use crate::{rail, MainWindow, Nav, Rail, RailCell, Settings};

const PAGE_W: f32 = 820.0;
/// Page heights, header strip included. Home, Timer and Controls measure themselves (see `current_page_size`).
const PAGE_H: [f32; 10] = [
    376.0, // home
    298.0, // music
    316.0, // timer
    280.0, // reminders
    487.0, // clipboard
    560.0, // settings
    420.0, // agenda
    482.0, // controls
    420.0, // onboarding
    340.0, // agents
];
const SETTINGS: usize = 5;
const ONBOARDING: usize = 8;
/// Tallest panel under or over a horizontal rail.
const MAX_PANEL_H: f32 = 640.0;
/// How far the pointer may stray from a surface before it counts as gone. Covers the gap between rail and panel.
const NEAR: f32 = dock::GAP + 2.0;
/// Pointer strip along the edge that brings a hidden rail back.
const TRIGGER: f32 = 2.0;
const DRAG_START: f32 = 8.0;
const GLANCE_HIDE: Duration = Duration::from_millis(250);
/// Longest closing animation (ui/rail.slint, ui/main.slint): the window region shrinks after it.
const SETTLE: Duration = Duration::from_millis(600);
/// Grace window after an open page/sub-panel resizes so shrinking under the cursor does not
/// trigger a spurious close from WM_MOUSELEAVE or the 100 ms cursor poll.
const RESIZE_GRACE: Duration = Duration::from_millis(1500);

fn resize_grace_active(until: Option<Instant>, now: Instant) -> bool {
    until.is_some_and(|deadline| now < deadline)
}

fn should_hide_window(paused: bool, fullscreen: bool, pinned: bool) -> bool {
    paused || (fullscreen && !pinned)
}

pub struct Cfg {
    /// Pointing at a cell opens its bubble (otherwise only clicks do something).
    pub open_on_hover: bool,
    pub hover_delay_ms: u64,
    pub close_after_ms: Option<u64>, // None = never
}

/// A press on the rail that may turn into a drag. Positions are logical px in the work area.
struct Press {
    at: (f32, f32),
    /// Pointer minus rail centre when the press began, so the rail does not jump.
    grab: (f32, f32),
    edge: dock::Edge,
    moving: bool,
}

struct Inner {
    ui: slint::Weak<MainWindow>,
    hwnd: HWND,
    cells: Rc<VecModel<RailCell>>,
    dock: dock::Cfg,
    panel_scale: f32,
    win: (f32, f32),
    open: bool,
    hover: bool,
    revealed: bool, // a hidden rail (Presence::Line / Hidden) is on screen because the pointer called it
    glance: Option<usize>,
    pending: Option<usize>, // glance waiting for the hover delay
    anchor: usize,          // cell the open panel belongs to
    press: Option<Press>,
    paused: bool,
    fullscreen: bool,
    pinned: bool,
    dragging: bool, // a Home widget is being dragged
    cfg: Cfg,
    hover_t: Timer,
    close_t: Timer,
    region_t: Timer,
    poll_t: Timer, // while something is open: re-checks the cursor, because the OS sends one single leave message
    fullscreen_t: Timer, // while hidden for fullscreen: re-checks so exiting fullscreen in-place restores Notch
    display_t: Timer,
    resize_grace_until: Option<Instant>,
    listeners: Vec<Rc<dyn Fn(&MainWindow)>>,
    toast: Option<(f32, f32)>,
    region: Vec<Rect>,
}

#[derive(Clone)]
pub struct Shell(Rc<RefCell<Inner>>);

impl Shell {
    pub fn install(ui: &MainWindow) -> Option<Shell> {
        let hwnd = win::find_main()?;
        win::apply_styles(hwnd);
        let cells = Rc::new(VecModel::<RailCell>::default());
        ui.global::<Rail>().set_cells(ModelRc::from(cells.clone()));
        let sh = Shell(Rc::new(RefCell::new(Inner {
            ui: ui.as_weak(),
            hwnd,
            cells,
            dock: Default::default(),
            panel_scale: 1.0,
            win: (0.0, 0.0),
            open: false,
            hover: false,
            revealed: false,
            glance: None,
            pending: None,
            anchor: 0,
            press: None,
            paused: false,
            fullscreen: false,
            pinned: std::env::var_os("NOTCH_PIN").is_some(),
            dragging: false,
            cfg: Cfg {
                open_on_hover: true,
                hover_delay_ms: 150,
                close_after_ms: Some(500),
            },
            hover_t: Timer::default(),
            close_t: Timer::default(),
            region_t: Timer::default(),
            poll_t: Timer::default(),
            fullscreen_t: Timer::default(),
            display_t: Timer::default(),
            resize_grace_until: None,
            listeners: Vec::new(),
            toast: None,
            region: Vec::new(),
        })));
        let s2 = sh.clone();
        win::install(hwnd, Rc::new(move |e| s2.on_event(e)));
        let nav = ui.global::<Nav>();
        let s3 = sh.clone();
        nav.on_navigate(move |i| s3.navigate(i as usize));
        let s4 = sh.clone();
        nav.on_request_close(move || s4.close());
        let s5 = sh.clone();
        nav.on_toggle_pin(move || s5.set_pinned(!s5.0.borrow().pinned));
        nav.set_pinned(sh.0.borrow().pinned);
        let s6 = sh.clone();
        win::set_wheel_handler(Rc::new(move |d, h| s6.on_wheel(d, h)));
        Some(sh)
    }

    pub fn hwnd(&self) -> HWND {
        self.0.borrow().hwnd
    }

    pub fn set_cfg(&self, cfg: Cfg) {
        self.0.borrow_mut().cfg = cfg;
    }

    /// New placement or content of the rail.
    pub fn set_dock(&self, c: &dock::Cfg) {
        if self.0.borrow().dock == *c && self.0.borrow().cells.row_count() > 0 {
            return;
        }
        self.0.borrow_mut().dock = c.clone();
        self.sync_rail();
        self.notify();
    }

    pub fn set_panel_scale(&self, k: f32) {
        if (self.0.borrow().panel_scale - k).abs() > 0.001 {
            self.0.borrow_mut().panel_scale = k;
            self.layout();
        }
    }

    /// Register a callback run whenever the notch opens, closes, changes page, or the rail appears or hides.
    /// Used by pages to start/stop their own tickers so nothing runs while closed.
    pub fn on_view_change(&self, f: impl Fn(&MainWindow) + 'static) {
        self.0.borrow_mut().listeners.push(Rc::new(f));
    }

    pub fn is_open(&self) -> bool {
        self.0.borrow().open
    }

    pub fn ui_handle(&self) -> Option<MainWindow> {
        self.0.borrow().ui.upgrade()
    }

    fn scale(&self) -> f32 {
        self.ui_handle()
            .map(|u| u.window().scale_factor())
            .unwrap_or(1.0)
    }

    // ---------- geometry ----------

    fn dock(&self) -> Dock {
        let s = self.scale();
        let a = win::work_area();
        let i = self.0.borrow();
        Dock {
            edge: i.dock.edge,
            pos: i.dock.pos,
            size: i.dock.size as f32 / 100.0,
            floating: i.dock.floating,
            labels: i.dock.labels,
            cells: i.cells.row_count().saturating_sub(1),
            area: ((a.right - a.left) as f32 / s, (a.bottom - a.top) as f32 / s),
        }
    }

    pub fn open_page_w(&self) -> f32 {
        (PAGE_W * self.0.borrow().panel_scale).min(self.dock().max_panel().0)
    }

    pub fn max_page_h(&self) -> f32 {
        let d = self.dock();
        let h = d.max_panel().1;
        if d.edge.vertical() {
            h
        } else {
            h.min(MAX_PANEL_H)
        }
    }

    fn current_page_size(&self) -> (f32, f32) {
        let Some(ui) = self.ui_handle() else {
            return (PAGE_W, PAGE_H[0]);
        };
        let p = ui.global::<Nav>().get_page() as usize;
        let mut h = match p {
            0 => crate::home_layout::page_h(), // grows with its rows
            2 => crate::timer::page_h(),       // grows when the custom steppers show
            7 => ui.global::<crate::ControlsState>().get_target_height(),
            // two agents to a row, two rows at least
            9 => {
                let agents = ui.global::<crate::AgentsState>().get_agents();
                let wide = agents
                    .row_data(0)
                    .is_some_and(|a| !a.other_group.is_empty());
                let rows = (agents.row_count() + wide as usize).div_ceil(2).max(2);
                PAGE_H[9] + 116.0 * (rows - 2) as f32
            }
            _ => PAGE_H[p.min(PAGE_H.len() - 1)],
        };
        if p != ONBOARDING && ui.global::<crate::MeetingState>().get_show() {
            h += crate::meeting::HUD_HEIGHT;
        }
        (self.open_page_w(), h.min(self.max_page_h()))
    }

    fn shown(&self) -> bool {
        let i = self.0.borrow();
        i.dock.presence == Presence::Always
            || i.revealed
            || i.open
            || i.glance.is_some()
            || i.press.as_ref().is_some_and(|p| p.moving)
    }

    /// Rebuild the cells (their number may have changed), then place everything.
    pub fn sync_rail(&self) {
        let Some(ui) = self.ui_handle() else { return };
        let new = rail::cells(&ui);
        let model = self.0.borrow().cells.clone();
        if model.row_count() != new.len() {
            // Cell numbers no longer mean the same thing: follow the cells in use by id.
            let find = |n: usize| {
                let id = model.row_data(n)?.id;
                new.iter().position(|c| c.id == id)
            };
            let (glance, pending, anchor) = {
                let i = self.0.borrow();
                (i.glance, i.pending, i.anchor)
            };
            let (keep, anchor) = (
                glance.and_then(find),
                find(anchor).unwrap_or(new.len().saturating_sub(1)),
            );
            if keep.is_none() {
                self.set_glance(None);
            }
            {
                let mut i = self.0.borrow_mut();
                (i.glance, i.anchor) = (keep, anchor);
                if pending.is_some() {
                    i.pending = None;
                    i.hover_t.stop();
                }
            }
            model.set_vec(new);
            self.sync_current(&ui);
        } else {
            for (i, c) in new.into_iter().enumerate() {
                let old = model.row_data(i).unwrap_or_default();
                let c = RailCell {
                    x: old.x,
                    y: old.y,
                    w: old.w,
                    h: old.h,
                    ..c
                };
                if c != old {
                    model.set_row_data(i, c);
                }
            }
        }
        self.layout();
        self.refresh_glance();
        if self.0.borrow().hover && !self.is_open() {
            // The pointer may rest on another cell now.
            self.on_mouse_move();
        }
    }

    /// Place the window and every surface in it from the current state.
    fn layout(&self) {
        let Some(ui) = self.ui_handle() else { return };
        let d = self.dock();
        let area = win::work_area();
        let s = self.scale();
        let budget = (
            self.open_page_w(),
            if d.edge.vertical() {
                d.area.1
            } else {
                self.max_page_h()
            },
        );
        // Whole physical pixels, so surfaces welded to the right or bottom edge do not drift by a fraction.
        let (ww, wh) = d.window(budget);
        let px = ((ww * s).round() as i32, (wh * s).round() as i32);
        let win_size = (px.0 as f32 / s, px.1 as f32 / s);
        let x = if d.edge == dock::Edge::Right {
            area.right - px.0
        } else {
            area.left
        };
        let y = if d.edge == dock::Edge::Bottom {
            area.bottom - px.1
        } else {
            area.top
        };
        let hwnd = {
            let mut i = self.0.borrow_mut();
            i.win = win_size;
            i.hwnd
        };

        let r = ui.global::<Rail>();
        r.set_vertical(d.edge.vertical());
        r.set_scale(d.scale());
        r.set_dpr(s);
        let rr = d.rail(win_size);
        (r.set_x(rr.x), r.set_y(rr.y), r.set_w(rr.w), r.set_h(rr.h));
        r.set_path(d.rail_path().into());
        let l = d.line(win_size);
        (
            r.set_line_x(l.x),
            r.set_line_y(l.y),
            r.set_line_w(l.w),
            r.set_line_h(l.h),
        );
        let model = self.0.borrow().cells.clone();
        for (i, c) in d.cells(win_size).iter().enumerate() {
            let Some(old) = model.row_data(i) else {
                continue;
            };
            let mut one = [old.clone()];
            rail::place(&mut one, &[*c], s);
            if one[0] != old {
                model.set_row_data(i, one[0].clone());
            }
        }
        r.set_edge(d.edge.index());
        r.set_shown(self.shown());
        if self.is_open() {
            let size = self.current_page_size();
            let p = d.panel(win_size, size, self.0.borrow().anchor);
            let px = |v: f32| (v * s).round() / s;
            (r.set_panel_x(px(p.x)), r.set_panel_y(px(p.y)));
            let nav = ui.global::<Nav>();
            (nav.set_page_w(p.w), nav.set_page_h(p.h));
        }
        if let Some(t) = self.0.borrow().toast {
            let p = d.toast(win_size, t);
            (
                r.set_toast_x(p.x),
                r.set_toast_y(p.y),
                r.set_toast_w(p.w),
                r.set_toast_h(p.h),
            );
        }
        win::place(hwnd, x, y, px.0, px.1);
        self.sync_region();
    }

    /// Visible shapes, logical px in the window.
    fn surfaces(&self) -> Vec<Rect> {
        let d = self.dock();
        let shown = self.shown();
        let i = self.0.borrow();
        let mut v = Vec::new();
        if shown {
            v.push(d.rail(i.win).grow(1.0));
        }
        if i.dock.presence != Presence::Always {
            v.push(self.trigger(&d, i.win, i.dock.presence));
        }
        if let (true, Some(ui)) = (i.glance.is_some(), i.ui.upgrade()) {
            v.push(bubble_rect(&ui));
        }
        if let (true, Some(ui)) = (i.open, i.ui.upgrade()) {
            v.push(panel_rect(&ui).grow(1.0));
        }
        if let Some(t) = i.toast {
            v.push(d.toast(i.win, t));
        }
        v
    }

    fn trigger(&self, d: &Dock, win: (f32, f32), p: Presence) -> Rect {
        if p == Presence::Line {
            d.line(win).grow(3.0)
        } else {
            d.edge_strip(win, TRIGGER)
        }
    }

    /// Limit the window to its visible shapes. Growing is immediate; shrinking waits for the closing animation.
    fn sync_region(&self) {
        let want = self.surfaces();
        let (hwnd, now, moving) = {
            let i = self.0.borrow();
            let moving = i.press.as_ref().is_some_and(|p| p.moving);
            let mut now = want.clone();
            if !moving {
                now.extend(i.region.iter().filter(|r| !want.contains(r)).copied());
            }
            (i.hwnd, now, moving)
        };
        let s = self.scale();
        if self.0.borrow().region != now {
            win::set_region(hwnd, &now, s);
        }
        let settled = moving || now.len() == want.len();
        self.0.borrow_mut().region = now;
        if settled {
            self.0.borrow().region_t.stop();
            return;
        }
        let me = self.clone();
        self.0
            .borrow()
            .region_t
            .start(TimerMode::SingleShot, SETTLE, move || {
                let want = me.surfaces();
                win::set_region(me.hwnd(), &want, me.scale());
                me.0.borrow_mut().region = want;
            });
    }

    /// Reserve window room for the toast (volume, battery, devices); None once it has faded.
    pub fn set_toast(&self, size: Option<(f32, f32)>) {
        self.0.borrow_mut().toast = size;
        self.layout();
    }

    fn notify(&self) {
        let Some(ui) = self.ui_handle() else { return };
        let ls = self.0.borrow().listeners.clone();
        for l in ls {
            l(&ui);
        }
    }

    // ---------- pointer ----------

    /// Cursor in logical px relative to the window.
    fn cursor(&self) -> Option<(f32, f32)> {
        let s = self.scale();
        let (x, y) = win::cursor_rel(self.0.borrow().hwnd)?;
        Some((x as f32 / s, y as f32 / s))
    }

    /// Cursor in logical px relative to the work area.
    fn cursor_in_area(&self) -> Option<(f32, f32)> {
        let (s, a) = (self.scale(), win::work_area());
        let (x, y) = win::cursor_pos()?;
        Some(((x - a.left) as f32 / s, (y - a.top) as f32 / s))
    }

    fn over_rail(&self) -> bool {
        let Some((x, y)) = self.cursor() else {
            return false;
        };
        self.shown() && self.dock().rail(self.0.borrow().win).contains(x, y)
    }

    fn cell_under_cursor(&self) -> Option<usize> {
        let (x, y) = self.cursor()?;
        self.shown()
            .then(|| self.dock().cell_at(self.0.borrow().win, x, y))?
    }

    /// True when the cursor is on something that should keep the notch as it is.
    fn hot(&self) -> bool {
        let Some((x, y)) = self.cursor() else {
            return false;
        };
        let d = self.dock();
        let shown = self.shown();
        let i = self.0.borrow();
        if i.dock.presence != Presence::Always
            && self.trigger(&d, i.win, i.dock.presence).contains(x, y)
        {
            return true;
        }
        if shown && d.rail(i.win).grow(4.0).contains(x, y) {
            return true;
        }
        let Some(ui) = i.ui.upgrade() else {
            return false;
        };
        (i.open && panel_rect(&ui).grow(NEAR).contains(x, y))
            || (i.glance.is_some() && bubble_rect(&ui).grow(8.0).contains(x, y))
    }

    fn on_mouse_move(&self) {
        if self.0.borrow().paused || self.drag() {
            return;
        }
        if !self.hot() {
            self.leave();
            return;
        }
        {
            let mut i = self.0.borrow_mut();
            i.hover = true;
            i.close_t.stop();
        }
        if !self.shown() {
            self.0.borrow_mut().revealed = true;
            self.layout();
            self.notify();
            self.start_poll();
        }
        if self.is_open() {
            return;
        }
        match self.cell_under_cursor() {
            Some(c) => self.want_glance(c),
            None => {
                self.0.borrow_mut().pending = None;
                self.0.borrow().hover_t.stop();
            }
        }
    }

    fn leave(&self) {
        {
            let mut i = self.0.borrow_mut();
            i.pending = None;
            i.hover_t.stop();
            if i.dragging || i.press.is_some() || !i.hover {
                return;
            }
            if i.open
                && (resize_grace_active(i.resize_grace_until, Instant::now())
                    || i.ui
                        .upgrade()
                        .is_some_and(|u| u.global::<Nav>().get_page() as usize == ONBOARDING))
            {
                return;
            }
            i.hover = false;
        }
        let wait = {
            let i = self.0.borrow();
            if i.open {
                i.cfg.close_after_ms.map(Duration::from_millis)
            } else {
                Some(GLANCE_HIDE)
            }
        };
        let Some(wait) = wait else { return };
        let me = self.clone();
        self.0
            .borrow()
            .close_t
            .start(TimerMode::SingleShot, wait, move || {
                if me.0.borrow().hover {
                    return;
                }
                if me.is_open() {
                    me.close();
                } else {
                    me.rest();
                }
            });
    }

    /// Back to the resting rail: no bubble, and a rail that only visits goes away again.
    fn rest(&self) {
        self.set_glance(None);
        if std::mem::take(&mut self.0.borrow_mut().revealed) {
            self.layout();
            self.notify();
        }
    }

    // ---------- glance ----------

    fn want_glance(&self, cell: usize) {
        let (now, pending, on, delay) = {
            let i = self.0.borrow();
            (
                i.glance,
                i.pending,
                i.cfg.open_on_hover,
                i.cfg.hover_delay_ms,
            )
        };
        if !on || now == Some(cell) || pending == Some(cell) {
            return;
        }
        if now.is_some() || delay == 0 {
            // Already looking: moving along the rail switches at once.
            self.set_glance(Some(cell));
            return;
        }
        self.0.borrow_mut().pending = Some(cell);
        let me = self.clone();
        self.0.borrow().hover_t.start(
            TimerMode::SingleShot,
            Duration::from_millis(delay),
            move || {
                if me.0.borrow_mut().pending.take() == Some(cell) && !me.is_open() {
                    me.set_glance(Some(cell));
                }
            },
        );
    }

    pub fn set_glance(&self, cell: Option<usize>) {
        let Some(ui) = self.ui_handle() else { return };
        if self.0.borrow().glance == cell {
            return;
        }
        self.0.borrow_mut().pending = None;
        if let Some(c) = cell.and_then(|c| self.0.borrow().cells.row_data(c)) {
            rail::prepare(&ui, &c);
        }
        self.0.borrow_mut().glance = cell;
        self.sync_current(&ui);
        if cell.is_some() {
            self.refresh_glance();
            self.start_poll();
        }
        ui.global::<Rail>().set_glance(cell.is_some());
        self.sync_region();
        crate::music::sync_tick(&ui);
    }

    /// Fill the bubble again: its content, and with it its height, may have changed.
    pub fn refresh_glance(&self) {
        let Some(ui) = self.ui_handle() else { return };
        let (cell, win) = {
            let i = self.0.borrow();
            (
                i.glance.and_then(|g| Some((g, i.cells.row_data(g)?))),
                i.win,
            )
        };
        let Some((n, cell)) = cell else { return };
        let g = rail::glance(&ui, &cell);
        let d = self.dock();
        let body = (dock::BUBBLE_W, g.height());
        let (b, path) = d.bubble(win, body, n);
        g.push(&ui);
        let r = ui.global::<Rail>();
        (
            r.set_bubble_x(b.x),
            r.set_bubble_y(b.y),
            r.set_bubble_w(b.w),
            r.set_bubble_h(b.h),
        );
        r.set_body_x(if d.edge == dock::Edge::Left {
            dock::TAIL
        } else {
            0.0
        });
        r.set_body_y(if d.edge == dock::Edge::Top {
            dock::TAIL
        } else {
            0.0
        });
        (r.set_body_w(body.0), r.set_body_h(body.1));
        r.set_bubble_path(path.into());
        self.sync_region();
    }

    fn sync_current(&self, ui: &MainWindow) {
        let i = self.0.borrow();
        let c = if i.open {
            i.anchor as i32
        } else {
            i.glance.map_or(-1, |c| c as i32)
        };
        ui.global::<Rail>().set_current(c);
    }

    // ---------- dragging the rail ----------

    fn press(&self) {
        if !self.over_rail() {
            return;
        }
        let Some(at) = self.cursor_in_area() else {
            return;
        };
        let d = self.dock();
        let win = self.0.borrow().win;
        let r = d.rail(win);
        let Some((x, y)) = self.cursor() else { return };
        let grab = if d.edge.vertical() {
            (0.0, y - r.y - r.h / 2.0)
        } else {
            (x - r.x - r.w / 2.0, 0.0)
        };
        self.0.borrow_mut().press = Some(Press {
            at,
            grab,
            edge: d.edge,
            moving: false,
        });
    }

    /// Handles a pointer move while the rail is pressed. True when the move belongs to a drag.
    fn drag(&self) -> bool {
        let Some(p) = self.cursor_in_area() else {
            return false;
        };
        let start = {
            let mut i = self.0.borrow_mut();
            let Some(press) = i.press.as_mut() else {
                return false;
            };
            let far = (p.0 - press.at.0).abs().max((p.1 - press.at.1).abs()) > DRAG_START;
            let start = far && !press.moving;
            press.moving |= far;
            start
        };
        if start {
            if self.is_open() {
                self.close();
            }
            self.set_glance(None);
        }
        let d = self.dock();
        let target = {
            let i = self.0.borrow();
            let Some(press) = i.press.as_ref().filter(|p| p.moving) else {
                return true;
            };
            let grab = if press.edge == d.edge {
                press.grab
            } else {
                (0.0, 0.0)
            };
            d.drop_target((p.0 - grab.0, p.1 - grab.1))
        };
        if target != (d.edge, d.pos) {
            {
                let mut i = self.0.borrow_mut();
                (i.dock.edge, i.dock.pos) = target;
            }
            self.layout();
        }
        true
    }

    /// The button went up: finish a drag, or treat it as a click on a cell.
    fn release(&self) {
        let Some(press) = self.0.borrow_mut().press.take() else {
            return;
        };
        if !press.moving {
            if let Some(c) = self.cell_under_cursor() {
                self.activate(c);
            }
            return;
        }
        let Some(ui) = self.ui_handle() else { return };
        let (edge, pos) = {
            let i = self.0.borrow();
            (i.dock.edge, i.dock.pos)
        };
        let r = ui.global::<Rail>();
        r.set_edge(edge.index());
        r.set_pos(pos);
        ui.global::<Settings>().invoke_changed();
        self.layout();
    }

    /// A click on a cell: open its page, or close it when it is the one showing.
    pub fn activate(&self, cell: usize) {
        let Some(ui) = self.ui_handle() else { return };
        let Some(c) = self.0.borrow().cells.row_data(cell) else {
            return;
        };
        if self.is_open() && self.0.borrow().anchor == cell {
            self.0.borrow_mut().pinned = false;
            ui.global::<Nav>().set_pinned(false);
            self.close();
            return;
        }
        self.show_page(rail::page_of(c.kind), Some(cell));
    }

    fn on_wheel(&self, delta: i32, horizontal: bool) -> bool {
        if self.0.borrow().paused || !self.over_rail() {
            return false;
        }
        if !horizontal && crate::hud::wheel_volume(self, delta) {
            return true;
        }
        if !self.is_open() || !crate::hud::WHEEL_PAGES.load(std::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        thread_local!(static LAST: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) });
        let now = Instant::now();
        if LAST
            .with(|l| l.get())
            .is_some_and(|t| now.duration_since(t) < Duration::from_millis(250))
        {
            return true;
        }
        let (cur, n) = {
            let i = self.0.borrow();
            (i.anchor, i.cells.row_count())
        };
        let forward = if horizontal { delta > 0 } else { delta < 0 };
        let next = if forward {
            cur + 1
        } else {
            cur.wrapping_sub(1)
        };
        if next < n {
            LAST.with(|l| l.set(Some(now)));
            self.activate(next);
        }
        true
    }

    // ---------- events ----------

    fn on_event(&self, e: WinEvent) {
        match e {
            WinEvent::MouseMove => self.on_mouse_move(),
            WinEvent::MouseLeave => {
                // Focus changes send stray leave messages while the cursor is still over us.
                if !self.hot() {
                    self.leave();
                }
            }
            WinEvent::Press => self.press(),
            WinEvent::Click => self.release(),
            WinEvent::CaptureLost => {
                if !win::left_button_down() {
                    if self.0.borrow().dragging {
                        self.set_dragging(false);
                        if let Some(ui) = self.ui_handle() {
                            ui.global::<crate::HomeLayout>().invoke_commit();
                        }
                    }
                    if self.0.borrow().press.as_ref().is_some_and(|p| p.moving) {
                        self.release();
                    }
                }
            }
            WinEvent::MiddleClick => {
                if self.over_rail() {
                    crate::hud::toggle_play(self);
                }
            }
            WinEvent::Hotkey | WinEvent::TrayLeft => {
                // Opened this way with the pointer elsewhere, it stays until the pointer has visited it.
                if self.is_open() {
                    self.close()
                } else {
                    self.open(None)
                }
            }
            WinEvent::TrayRight => self.tray_menu(),
            WinEvent::DisplayChange => {
                self.refresh_visibility(true);
                // The scale factor and the work area settle after this message has been handled.
                let me = self.clone();
                self.0.borrow().display_t.start(
                    TimerMode::SingleShot,
                    Duration::from_millis(250),
                    move || me.layout(),
                );
            }
            WinEvent::TimeOrResume => {
                crate::appearance::reschedule_auto_theme();
                self.refresh_visibility(true);
            }
            WinEvent::ThemeChanged => crate::appearance::system_theme_changed(),
            WinEvent::ForegroundChanged => self.refresh_visibility(false),
            WinEvent::PowerStatus => crate::hud::on_power(self),
            WinEvent::Brightness(p) => crate::hud::on_brightness(self, p),
            WinEvent::Volume(mask, arrived) => crate::events::on_volume(mask, arrived),
            WinEvent::Drop => crate::files::on_drop(self),
        }
    }

    fn tray_menu(&self) {
        let (hwnd, paused, pinned) = {
            let i = self.0.borrow();
            (i.hwnd, i.paused, i.pinned)
        };
        match win::tray_menu(hwnd, paused, pinned) {
            Some(win::MENU_SETTINGS) => self.navigate(SETTINGS),
            Some(win::MENU_TOUR) => {
                if let Some(ui) = self.ui_handle() {
                    ui.global::<crate::OnboardState>().set_step(0);
                }
                self.navigate(ONBOARDING);
            }
            Some(win::MENU_PIN) => {
                self.set_pinned(!pinned);
                if !pinned {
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

    fn set_pinned(&self, on: bool) {
        self.0.borrow_mut().pinned = on;
        if let Some(ui) = self.ui_handle() {
            ui.global::<Nav>().set_pinned(on);
        }
    }

    fn set_paused(&self, p: bool) {
        self.0.borrow_mut().paused = p;
        win::set_paused(p);
        if p {
            self.close();
            self.rest();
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
        if hide {
            self.close();
            self.rest();
        }
        win::show(hwnd, !hide);
        if reposition && !hide {
            self.layout();
        }
    }

    // ---------- pages ----------

    pub fn open(&self, page: Option<usize>) {
        let page = page
            .or_else(|| {
                self.ui_handle()
                    .map(|u| u.global::<Nav>().get_page() as usize)
            })
            .unwrap_or(0);
        self.show_page(page, None);
    }

    pub fn navigate(&self, page: usize) {
        self.show_page(page, None);
    }

    /// Show a page. `cell` is the cell that asked for it; otherwise the page finds its own.
    fn show_page(&self, page: usize, cell: Option<usize>) {
        let Some(ui) = self.ui_handle() else { return };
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
        self.set_glance(None);
        let anchor = cell.unwrap_or_else(|| {
            let i = self.0.borrow();
            let last = i.cells.row_count().saturating_sub(1);
            (0..last)
                .find(|&c| {
                    i.cells
                        .row_data(c)
                        .is_some_and(|c| rail::page_of(c.kind) == page)
                })
                .unwrap_or(last)
        });
        let nav = ui.global::<Nav>();
        let same = self.is_open() && nav.get_page() as usize == page;
        {
            let mut i = self.0.borrow_mut();
            i.close_t.stop();
            i.hover_t.stop();
            i.pending = None;
            i.anchor = anchor;
            i.open = true;
        }
        nav.set_page(page as i32);
        if page == 9 && !same {
            crate::agents::refresh_if_stale(&ui);
        }
        self.sync_current(&ui);
        self.layout();
        nav.set_open(true);
        self.notify();
        self.start_poll();
    }

    pub fn close(&self) {
        if !self.0.borrow().open || self.0.borrow().pinned {
            return;
        }
        {
            let mut i = self.0.borrow_mut();
            i.open = false;
            i.revealed = false;
            i.resize_grace_until = None;
            i.hover_t.stop();
            i.close_t.stop();
        }
        self.set_text_focus(false);
        let Some(ui) = self.ui_handle() else { return };
        self.sync_current(&ui);
        ui.global::<Nav>().set_open(false);
        self.layout();
        self.notify();
        // The pointer may still be on the rail: let the next check decide.
        self.0.borrow_mut().hover = self.over_rail();
    }

    /// While a panel or bubble is open, check the cursor every 100 ms. Windows reports the pointer leaving the window only
    /// once, and that report is ignored when the cursor is still inside the tolerance band.
    fn start_poll(&self) {
        if self.0.borrow().poll_t.running() {
            return;
        }
        let me = self.clone();
        let ticks = std::cell::Cell::new(0u32);
        self.0
            .borrow()
            .poll_t
            .start(TimerMode::Repeated, Duration::from_millis(100), move || {
                let (open, glance, revealed, hover, dragging) = {
                    let i = me.0.borrow();
                    (i.open, i.glance.is_some(), i.revealed, i.hover, i.dragging)
                };
                if !open && !glance && !revealed {
                    me.0.borrow().poll_t.stop();
                    return;
                }
                if dragging && !win::left_button_down() {
                    me.set_dragging(false);
                    if let Some(ui) = me.ui_handle() {
                        ui.global::<crate::HomeLayout>().invoke_commit();
                    }
                } else if hover && !me.hot() {
                    me.leave();
                }
                ticks.set(ticks.get().wrapping_add(1));
                if glance && ticks.get() % 10 == 0 {
                    me.refresh_glance();
                }
            });
    }

    /// A page changed height while open (a third Home row, the Timer's custom steppers, a Controls sub-panel).
    pub fn relayout_current(&self, old_h: f32) {
        if !self.is_open() {
            return;
        }
        if (self.current_page_size().1 - old_h).abs() > 0.5 {
            let mut i = self.0.borrow_mut();
            i.resize_grace_until = Some(Instant::now() + RESIZE_GRACE);
            i.close_t.stop();
        }
        self.layout();
        self.notify();
    }

    /// Same, for Home only.
    pub fn relayout_page(&self, old_h: f32) {
        if self
            .ui_handle()
            .is_some_and(|u| u.global::<Nav>().get_page() == 0)
        {
            self.relayout_current(old_h);
        }
    }

    pub fn set_dragging(&self, on: bool) {
        let hwnd = {
            let mut i = self.0.borrow_mut();
            i.dragging = on;
            i.hwnd
        };
        win::set_capture(hwnd, on);
        if !on && self.is_open() && !self.hot() {
            self.leave();
        }
    }

    /// Grant/revoke keyboard focus (text fields). Called by pages with text input.
    pub fn set_text_focus(&self, on: bool) {
        win::set_focusable(self.0.borrow().hwnd, on);
        if !on && self.is_open() && !self.hot() {
            self.leave();
        }
    }
}

fn bubble_rect(ui: &MainWindow) -> Rect {
    let r = ui.global::<Rail>();
    Rect {
        x: r.get_bubble_x(),
        y: r.get_bubble_y(),
        w: r.get_bubble_w(),
        h: r.get_bubble_h(),
    }
}

fn panel_rect(ui: &MainWindow) -> Rect {
    let (r, n) = (ui.global::<Rail>(), ui.global::<Nav>());
    Rect {
        x: r.get_panel_x(),
        y: r.get_panel_y(),
        w: n.get_page_w(),
        h: n.get_page_h(),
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
