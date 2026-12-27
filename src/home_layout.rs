//! Customisable Home grid: 4 columns, up to 3 rows, as many widgets as fit.
//! The Slint side only sends gestures (arrange/add/remove/...); the layout rules live here so they are in one place.
//! Persisted as part of prefs.json (see prefs.rs); nothing here runs on a timer.
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::shell::Shell;
use crate::{HomeCat, HomeItem, HomeLayout, MainWindow, Prefs};

pub const COLS: i32 = 4;
pub const MAX_TILE_H: i32 = 3;
pub const MAX_GRID_ROWS: i32 = 64;
pub const HEADER_H: f32 = 44.0;
pub const GAP: f32 = 8.0;
pub const MIN_ROW_H: f32 = 72.0;
pub const MAX_ROW_H: f32 = 112.0;
const H2: f32 = 376.0; // fallback page height

/// Grid cell dimensions (cw, rh) matching ui/home.slint pixel-for-pixel.
pub fn cell_metrics(page_w: f32, pad: f32) -> (f32, f32) {
    let cw = ((page_w - 2.0 * pad - (COLS - 1) as f32 * GAP) / COLS as f32).max(40.0);
    let rh = cw.clamp(MIN_ROW_H, MAX_ROW_H);
    (cw, rh)
}

/// Inner canvas height for `grid_rows` rows (rows + inter-row gaps + bottom margin `pad`).
pub fn calc_canvas_h(grid_rows: i32, rh: f32, pad: f32) -> f32 {
    let rows = grid_rows.max(1);
    rows as f32 * rh + (rows - 1) as f32 * GAP + pad
}

/// Total Home page height (tab header + grid canvas), clamped to `[200, max_h]`.
pub fn calc_page_h(grid_rows: i32, page_w: f32, pad: f32, max_h: f32) -> f32 {
    let (_, rh) = cell_metrics(page_w, pad);
    let content_h = calc_canvas_h(grid_rows, rh, pad);
    (HEADER_H + content_h).clamp(200.0, max_h.max(200.0))
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Item {
    pub kind: i32,
    pub col: i32,
    pub row: i32,
    pub w: i32,
    pub h: i32,
    pub tint: i32,
    pub text: String,
}

impl Default for Item {
    fn default() -> Self {
        Item {
            kind: 0,
            col: 0,
            row: 0,
            w: 1,
            h: 1,
            tint: 0,
            text: String::new(),
        }
    }
}

/// kind, min w, min h, max w, max h, default w, default h
const CAT: [(i32, i32, i32, i32, i32, i32, i32); 24] = [
    (0, 1, 1, 4, 3, 2, 2),  // clock
    (1, 1, 1, 4, 3, 1, 1),  // weather
    (2, 1, 1, 4, 3, 1, 1),  // next up
    (3, 1, 1, 4, 3, 2, 1),  // music
    (4, 1, 1, 4, 3, 2, 1),  // next event
    (5, 1, 1, 4, 2, 1, 1),  // timer
    (6, 1, 1, 4, 3, 2, 2),  // reminders
    (7, 1, 1, 4, 3, 2, 1),  // clipboard
    (8, 1, 1, 4, 2, 1, 1),  // battery
    (9, 1, 1, 4, 2, 2, 1),  // volume
    (10, 1, 1, 4, 2, 2, 1), // brightness
    (11, 1, 1, 4, 2, 1, 1), // system
    (12, 1, 1, 4, 3, 2, 2), // calendar
    (13, 1, 1, 4, 3, 1, 1), // world clock
    (14, 1, 1, 4, 2, 2, 1), // quick actions
    (15, 1, 1, 4, 3, 1, 1), // Gmail shortcut
    (16, 1, 1, 4, 3, 2, 1), // note
    (17, 1, 1, 4, 3, 2, 2), // agenda
    (18, 1, 1, 4, 3, 2, 1), // agents
    (19, 1, 1, 4, 3, 2, 2), // app folders
    (20, 1, 1, 4, 3, 2, 2), // color picker & quick snippets
    (21, 2, 1, 4, 2, 2, 1), // instant calculator & converter
    (22, 2, 1, 4, 3, 2, 2), // github pr / ci pulse
    (23, 1, 1, 4, 3, 2, 1), // Bluetooth battery
];

thread_local! {
    static ITEMS: RefCell<Vec<Item>> = const { RefCell::new(Vec::new()) };
    static BASE: RefCell<Option<Vec<Item>>> = const { RefCell::new(None) };
    static GESTURE_MIN_ROWS: Cell<i32> = const { Cell::new(0) };
    static PRELOAD: RefCell<Option<Vec<Item>>> = const { RefCell::new(None) };
    static SEEN: Cell<bool> = const { Cell::new(false) };
    static CTX: RefCell<Option<Rc<Ctx>>> = const { RefCell::new(None) };
}

static PAGE_H: AtomicU32 = AtomicU32::new(0);

/// Height of the Home page for the shell (grows to fit added rows up to work area).
pub fn page_h() -> f32 {
    let v = PAGE_H.load(Ordering::Relaxed);
    if v == 0 {
        H2
    } else {
        f32::from_bits(v)
    }
}

/// Recompute Home page height when appearance (theme padding, width scale, display mode) changes.
pub fn relayout() {
    CTX.with(|c| {
        if let Some(ctx) = c.borrow().as_ref() {
            ctx.sync();
        }
    });
}

/// Returns true if at least one tile of `kind` is currently placed on the Home grid.
pub fn has_kind(kind: i32) -> bool {
    ITEMS.with(|i| i.borrow().iter().any(|it| it.kind == kind))
}

/// Catalogue names (kind, English, Portuguese): the add-widget list is sorted by the one in the current language.
const NAMES: [(i32, &str, &str); 24] = [
    (0, "Clock", "Relógio"),
    (1, "Weather", "Clima"),
    (2, "Next up", "A seguir"),
    (3, "Music", "Música"),
    (4, "Next event", "Próximo evento"),
    (5, "Timer", "Timer"),
    (6, "Reminders", "Lembretes"),
    (7, "Clipboard", "Clipboard"),
    (8, "Battery", "Bateria"),
    (9, "Volume", "Volume"),
    (10, "Brightness", "Brilho"),
    (11, "System", "Sistema"),
    (12, "Calendar", "Calendário"),
    (13, "World clock", "Relógio mundial"),
    (14, "Quick actions", "Ações rápidas"),
    (15, "Gmail", "Gmail"),
    (16, "Note", "Nota"),
    (17, "Agenda", "Agenda"),
    (18, "Agents", "Agentes"),
    (19, "App folders", "Pastas de apps"),
    (20, "Color & snippets", "Cores e snippets"),
    (21, "Calculator", "Calculadora"),
    (22, "PR Pulse", "PR Pulse"),
    (23, "Bluetooth battery", "Bateria Bluetooth"),
];

fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'á' | 'ã' | 'â' | 'à' => 'a',
            'é' | 'ê' => 'e',
            'í' => 'i',
            'ó' | 'õ' | 'ô' => 'o',
            'ú' => 'u',
            'ç' => 'c',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

/// Widget kinds in alphabetical order of their (translated) names.
pub fn picker_order(pt: bool) -> Vec<i32> {
    let mut v: Vec<(String, i32)> = NAMES
        .iter()
        .map(|n| (fold(if pt { n.2 } else { n.1 }), n.0))
        .collect();
    v.sort();
    v.into_iter().map(|(_, k)| k).collect()
}

/// (Re)fill the add-widget list order; call again after a language change.
pub fn sort_picker(ui: &MainWindow) {
    ui.global::<HomeLayout>()
        .set_order(ModelRc::new(VecModel::from(picker_order(
            crate::settings::is_pt(),
        ))));
}

pub fn default_items() -> Vec<Item> {
    let mk = |kind, col, row, w, h| Item {
        kind,
        col,
        row,
        w,
        h,
        ..Default::default()
    };
    vec![
        mk(0, 0, 0, 2, 2),
        mk(1, 2, 0, 1, 1),
        mk(2, 3, 0, 1, 1),
        mk(3, 2, 1, 2, 1),
        mk(18, 0, 2, 2, 1),
    ]
}

/// prefs.rs hands over what it read from disk.
pub fn preload(items: Option<Vec<Item>>, seen: bool) {
    PRELOAD.with(|p| *p.borrow_mut() = items);
    SEEN.with(|s| s.set(seen));
}

/// What prefs.rs writes back.
pub fn snapshot() -> (Vec<Item>, bool) {
    (ITEMS.with(|i| i.borrow().clone()), SEEN.with(|s| s.get()))
}

fn cat(kind: i32) -> Option<&'static (i32, i32, i32, i32, i32, i32, i32)> {
    CAT.iter().find(|c| c.0 == kind)
}

fn clamp_item(it: &mut Item) {
    let Some(c) = cat(it.kind) else { return };
    it.w = it.w.clamp(c.1, c.3.min(COLS));
    it.h = it.h.clamp(c.2, c.4.min(MAX_TILE_H));
    it.col = it.col.clamp(0, COLS - it.w);
    it.row = it.row.clamp(0, MAX_GRID_ROWS - it.h);
    it.tint = it.tint.clamp(0, 7);
    if it.text.len() > 2000 {
        it.text = it.text.chars().take(2000).collect();
    }
}

fn overlaps(a: &Item, b: &Item) -> bool {
    a.col < b.col + b.w && b.col < a.col + a.w && a.row < b.row + b.h && b.row < a.row + a.h
}

fn in_bounds(a: &Item) -> bool {
    a.col >= 0 && a.row >= 0 && a.col + a.w <= COLS && a.row + a.h <= MAX_GRID_ROWS
}

/// Compute target `(col, row, w, h)` for resizing `orig` from corner `(sx, sy)` by cell deltas `(dc, dr)`.
/// Matches `ui/home.slint` `apply-resize-at-pointer` exactly.
#[cfg(test)]
fn resize_rect(orig: &Item, sx: i32, sy: i32, dc: i32, dr: i32) -> (i32, i32, i32, i32) {
    let Some(c) = cat(orig.kind) else {
        return (orig.col, orig.row, orig.w, orig.h);
    };
    let nw = if sx > 0 {
        (orig.w + dc).clamp(c.1, c.3.min(COLS - orig.col))
    } else {
        (orig.w - dc).clamp(c.1, c.3.min(orig.col + orig.w))
    };
    let nh = if sy > 0 {
        (orig.h + dr).clamp(c.2, c.4.min(MAX_GRID_ROWS - orig.row))
    } else {
        (orig.h - dr).clamp(c.2, c.4.min(orig.row + orig.h))
    };
    let nc = if sx > 0 {
        orig.col
    } else {
        orig.col + orig.w - nw
    };
    let nr = if sy > 0 {
        orig.row
    } else {
        orig.row + orig.h - nh
    };
    (nc, nr, nw, nh)
}

/// Arrange item `idx` to `(col, row, w, h)` starting from a gesture baseline `base`.
/// Always resolving against `base` ensures neighboring tiles displaced during a drag/resize
/// return cleanly to their original slots if the user moves past or shrinks back.
fn arrange_from(
    base: &[Item],
    idx: usize,
    col: i32,
    row: i32,
    w: i32,
    h: i32,
) -> Option<Vec<Item>> {
    if idx >= base.len() {
        return None;
    }
    let old = &base[idx];
    let mut n = Item {
        col,
        row,
        w,
        h,
        ..old.clone()
    };
    clamp_item(&mut n);
    if n == *old {
        return Some(base.to_vec());
    }
    let mut items = base.to_vec();
    items[idx] = n.clone();
    let same_shape = n.w == old.w && n.h == old.h;
    if same_shape {
        try_swap(&items, idx, old).or_else(|| resolve(&items, idx))
    } else {
        resolve(&items, idx)
    }
}

/// Keep `items[fixed]` where it is and push colliding tiles down. None if something falls off the grid.
fn resolve(items: &[Item], fixed: usize) -> Option<Vec<Item>> {
    let mut out = items.to_vec();
    let mut order: Vec<usize> = (0..items.len()).filter(|&i| i != fixed).collect();
    order.sort_by_key(|&i| (items[i].row, items[i].col));
    let mut placed = vec![fixed];
    for i in order {
        while placed.iter().any(|&p| overlaps(&out[i], &out[p])) {
            out[i].row += 1;
            if out[i].row + out[i].h > MAX_GRID_ROWS {
                return None;
            }
        }
        placed.push(i);
    }
    Some(out)
}

/// Dropping onto exactly one tile of a different shape swaps places when it fits.
fn try_swap(items: &[Item], idx: usize, old: &Item) -> Option<Vec<Item>> {
    let hits: Vec<usize> = (0..items.len())
        .filter(|&i| i != idx && overlaps(&items[i], &items[idx]))
        .collect();
    if hits.len() != 1 {
        return None;
    }
    let mut out = items.to_vec();
    let o = hits[0];
    out[o].col = old.col;
    out[o].row = old.row;
    if !in_bounds(&out[o]) {
        return None;
    }
    for i in 0..out.len() {
        if i != o && overlaps(&out[i], &out[o]) {
            return None;
        }
    }
    Some(out)
}

fn find_spot(items: &[Item], w: i32, h: i32) -> Option<(i32, i32)> {
    for row in 0..MAX_GRID_ROWS {
        for col in 0..=(COLS - w) {
            let t = Item {
                col,
                row,
                w,
                h,
                ..Default::default()
            };
            if !items.iter().any(|i| overlaps(i, &t)) {
                return Some((col, row));
            }
        }
    }
    None
}

fn find_spot_near(
    items: &[Item],
    w: i32,
    h: i32,
    pref_col: i32,
    pref_row: i32,
) -> Option<(i32, i32)> {
    let row = pref_row.clamp(0, (MAX_GRID_ROWS - h).max(0));
    let c0 = pref_col.clamp(0, (COLS - w).max(0));
    let t = Item {
        col: c0,
        row,
        w,
        h,
        ..Default::default()
    };
    if !items.iter().any(|i| overlaps(i, &t)) {
        return Some((c0, row));
    }
    // Try other columns on the same row that still cover pref_col
    for col in (0..=(COLS - w)).rev() {
        if col <= pref_col && pref_col < col + w {
            let t = Item {
                col,
                row,
                w,
                h,
                ..Default::default()
            };
            if !items.iter().any(|i| overlaps(i, &t)) {
                return Some((col, row));
            }
        }
    }
    find_spot(items, w, h)
}

fn normalize(src: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for mut it in src.into_iter().filter(|i| cat(i.kind).is_some()) {
        clamp_item(&mut it);
        if out.iter().any(|o| overlaps(o, &it)) {
            match find_spot(&out, it.w, it.h).or_else(|| {
                it.w = 1;
                it.h = 1;
                find_spot(&out, 1, 1)
            }) {
                Some((c, r)) => {
                    it.col = c;
                    it.row = r;
                }
                None => continue,
            }
        }
        out.push(it);
    }
    out
}

fn used_rows(items: &[Item]) -> i32 {
    items.iter().map(|i| i.row + i.h).max().unwrap_or(0)
}

fn to_slint(i: &Item) -> HomeItem {
    HomeItem {
        kind: i.kind,
        col: i.col,
        row: i.row,
        w: i.w,
        h: i.h,
        tint: i.tint,
        text: i.text.as_str().into(),
    }
}

fn controls_needed(items: &[Item]) -> bool {
    items.iter().any(|i| matches!(i.kind, 8 | 9 | 10 | 14))
}

struct Ctx {
    ui: slint::Weak<MainWindow>,
    shell: Shell,
    model: Rc<VecModel<HomeItem>>,
}

impl Ctx {
    /// Push `ITEMS` into the Slint model, touching only rows that changed so tiles animate to their new cells.
    fn sync(&self) {
        let items = ITEMS.with(|i| i.borrow().clone());
        while self.model.row_count() > items.len() {
            self.model.remove(self.model.row_count() - 1);
        }
        for (n, it) in items.iter().enumerate() {
            let row = to_slint(it);
            if n < self.model.row_count() {
                if self.model.row_data(n).as_ref() != Some(&row) {
                    self.model.set_row_data(n, row);
                }
            } else {
                self.model.push(row);
            }
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<HomeLayout>();
        let editing = g.get_editing();
        let actual_rows = used_rows(&items).max(1);
        let mut grid_rows = if editing {
            (actual_rows + 1).max(2)
        } else {
            actual_rows
        };
        if BASE.with(|b| b.borrow().is_some()) {
            let min_r = GESTURE_MIN_ROWS.with(|m| m.get());
            if grid_rows < min_r {
                grid_rows = min_r;
            } else {
                GESTURE_MIN_ROWS.with(|m| m.set(grid_rows));
            }
        }
        g.set_rows(actual_rows);
        g.set_grid_rows(grid_rows);
        g.set_can_add(find_spot(&items, 1, 1).is_some());
        g.set_needs_controls(controls_needed(&items));
        let page_w = self.shell.open_page_w();
        let pad = ui.global::<crate::Skin>().get_page_pad();
        let max_h = self.shell.max_page_h();
        let new_h = calc_page_h(grid_rows, page_w, pad, max_h);
        let old_h = page_h();
        if (new_h - old_h).abs() > 0.5 {
            PAGE_H.store(new_h.to_bits(), Ordering::Relaxed);
            self.shell.relayout_page(old_h);
        }
    }

    fn persist(&self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<Prefs>().invoke_changed();
        }
    }
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let items = normalize(
        PRELOAD
            .with(|p| p.borrow_mut().take())
            .unwrap_or_else(default_items),
    );
    ITEMS.with(|i| *i.borrow_mut() = items);
    let model = Rc::new(VecModel::<HomeItem>::default());
    let ctx = Rc::new(Ctx {
        ui: ui.as_weak(),
        shell: shell.clone(),
        model: model.clone(),
    });
    CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    let g = ui.global::<HomeLayout>();
    g.set_items(ModelRc::from(model));
    let catalog: Vec<HomeCat> = CAT
        .iter()
        .map(|c| HomeCat {
            kind: c.0,
            min_w: c.1,
            min_h: c.2,
            max_w: c.3,
            max_h: c.4,
            def_w: c.5,
            def_h: c.6,
        })
        .collect();
    g.set_catalog(ModelRc::new(VecModel::from(catalog)));
    sort_picker(ui);
    PAGE_H.store(0, Ordering::Relaxed);
    ctx.sync();

    {
        let ctx = ctx.clone();
        g.on_arrange(move |idx, col, row, w, h| {
            let idx = idx as usize;
            let current = ITEMS.with(|i| i.borrow().clone());
            let base = BASE
                .with(|b| b.borrow().clone())
                .unwrap_or_else(|| current.clone());
            if let Some(res) = arrange_from(&base, idx, col, row, w, h) {
                if res != current {
                    ITEMS.with(|i| *i.borrow_mut() = res);
                    ctx.sync();
                }
            }
        });
    }
    {
        let ctx = ctx.clone();
        g.on_commit(move || {
            let had_base = BASE.with(|b| b.borrow_mut().take().is_some());
            GESTURE_MIN_ROWS.with(|m| m.set(0));
            if had_base {
                ctx.sync();
            }
            ctx.persist();
        });
    }
    {
        let ctx = ctx.clone();
        g.on_set_dragging(move |on| {
            if on {
                let snap = ITEMS.with(|i| i.borrow().clone());
                let rows = (used_rows(&snap).max(1) + 1).max(2);
                BASE.with(|b| *b.borrow_mut() = Some(snap));
                GESTURE_MIN_ROWS.with(|m| m.set(rows));
            } else {
                BASE.with(|b| *b.borrow_mut() = None);
                GESTURE_MIN_ROWS.with(|m| m.set(0));
            }
            ctx.shell.set_dragging(on);
        });
    }
    {
        let ctx = ctx.clone();
        g.on_add(move |kind| {
            let Some(c) = cat(kind).copied() else { return };
            let mut items = ITEMS.with(|i| i.borrow().clone());
            // biggest size (down to the minimum) that still fits somewhere
            let mut sizes: Vec<(i32, i32)> = Vec::new();
            for w in (c.1..=c.5).rev() {
                for h in (c.2..=c.6).rev() {
                    sizes.push((w, h));
                }
            }
            sizes.sort_by_key(|&(w, h)| std::cmp::Reverse(w * h));
            let Some((w, h, col, row)) = sizes
                .iter()
                .find_map(|&(w, h)| find_spot(&items, w, h).map(|(c, r)| (w, h, c, r)))
            else {
                return;
            };
            items.push(Item {
                kind,
                col,
                row,
                w,
                h,
                ..Default::default()
            });
            ITEMS.with(|i| *i.borrow_mut() = items);
            if let Some(ui) = ctx.ui.upgrade() {
                let g = ui.global::<HomeLayout>();
                g.set_reveal_row(row);
                g.set_reveal_seq(g.get_reveal_seq() + 1);
            }
            ctx.sync();
            ctx.persist();
        });
    }
    {
        let ctx = ctx.clone();
        g.on_add_at(move |kind, pref_col, pref_row| {
            let Some(c) = cat(kind).copied() else { return };
            let mut items = ITEMS.with(|i| i.borrow().clone());
            let mut sizes: Vec<(i32, i32)> = Vec::new();
            for w in (c.1..=c.5).rev() {
                for h in (c.2..=c.6).rev() {
                    sizes.push((w, h));
                }
            }
            sizes.sort_by_key(|&(w, h)| std::cmp::Reverse(w * h));
            let Some((w, h, col, row)) = sizes.iter().find_map(|&(w, h)| {
                find_spot_near(&items, w, h, pref_col, pref_row).map(|(c, r)| (w, h, c, r))
            }) else {
                return;
            };
            items.push(Item {
                kind,
                col,
                row,
                w,
                h,
                ..Default::default()
            });
            ITEMS.with(|i| *i.borrow_mut() = items);
            if let Some(ui) = ctx.ui.upgrade() {
                let g = ui.global::<HomeLayout>();
                g.set_reveal_row(row);
                g.set_reveal_seq(g.get_reveal_seq() + 1);
            }
            ctx.sync();
            ctx.persist();
        });
    }
    {
        let ctx = ctx.clone();
        g.on_remove(move |idx| {
            ITEMS.with(|i| {
                let mut i = i.borrow_mut();
                if (idx as usize) < i.len() {
                    i.remove(idx as usize);
                }
            });
            ctx.sync();
            ctx.persist();
        });
    }
    {
        let ctx = ctx.clone();
        g.on_set_tint(move |idx, t| {
            ITEMS.with(|i| {
                if let Some(it) = i.borrow_mut().get_mut(idx as usize) {
                    it.tint = t.clamp(0, 7);
                }
            });
            ctx.sync();
            ctx.persist();
        });
    }
    {
        let ctx = ctx.clone();
        g.on_set_text(move |idx, t| {
            ITEMS.with(|i| {
                if let Some(it) = i.borrow_mut().get_mut(idx as usize) {
                    it.text = t.to_string();
                }
            });
            ctx.persist();
        });
    }
    {
        let ctx = ctx.clone();
        g.on_reset(move || {
            ITEMS.with(|i| *i.borrow_mut() = default_items());
            ctx.sync();
            ctx.persist();
        });
    }
    {
        let ctx = ctx.clone();
        g.on_set_editing(move |on| {
            if let Some(ui) = ctx.ui.upgrade() {
                let g = ui.global::<HomeLayout>();
                // first time in edit mode: play the resize demo once
                if on && !SEEN.with(|s| s.get()) {
                    SEEN.with(|s| s.set(true));
                    g.set_demo(true);
                    ctx.persist();
                } else if !on {
                    g.set_demo(false);
                }
            }
            ctx.sync();
        });
    }
    {
        let sh = shell.clone();
        g.on_focus_input(move |on| sh.set_text_focus(on));
    }
    // Leave edit mode when the island closes or another page opens, so the page height settles.
    {
        let ctx = ctx.clone();
        shell.on_view_change(move |ui| {
            let g = ui.global::<HomeLayout>();
            if g.get_editing()
                && (!ui.global::<crate::Nav>().get_open()
                    || ui.global::<crate::Nav>().get_page() != 0)
            {
                g.set_editing(false);
                g.set_demo(false);
                ctx.sync();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it(kind: i32, col: i32, row: i32, w: i32, h: i32) -> Item {
        Item {
            kind,
            col,
            row,
            w,
            h,
            ..Default::default()
        }
    }

    #[test]
    fn overlap_rules() {
        let a = it(0, 0, 0, 2, 2);
        assert!(overlaps(&a, &it(1, 1, 1, 1, 1)));
        assert!(
            !overlaps(&a, &it(1, 2, 0, 1, 1)),
            "touching edges do not overlap"
        );
        assert!(!overlaps(&a, &it(1, 0, 2, 1, 1)));
    }

    #[test]
    fn bounds() {
        assert!(in_bounds(&it(0, 2, 1, 2, 2)));
        assert!(!in_bounds(&it(0, 3, 0, 2, 1)));
        assert!(in_bounds(&it(0, 0, 2, 1, 2)));
        assert!(!in_bounds(&it(0, -1, 0, 1, 1)));
    }

    #[test]
    fn default_layout_is_valid() {
        let d = default_items();
        assert_eq!(normalize(d.clone()), d);
        assert!(d.iter().all(in_bounds));
    }

    #[test]
    fn agents_can_be_added_and_survive_loading_the_home_grid() {
        let agents = default_items()
            .into_iter()
            .find(|item| item.kind == 18)
            .unwrap();
        assert!(picker_order(false).contains(&agents.kind));
        assert!(picker_order(true).contains(&agents.kind));
        let json = serde_json::to_string(&vec![agents.clone()]).unwrap();
        let saved = serde_json::from_str::<Vec<Item>>(&json).unwrap();
        assert_eq!(normalize(saved), vec![agents]);
    }

    #[test]
    fn catalogue_is_consistent() {
        for (i, c) in CAT.iter().enumerate() {
            assert_eq!(c.0 as usize, i, "kinds are dense and ordered");
            assert!(
                c.1 <= c.5 && c.5 <= c.3 && c.2 <= c.6 && c.6 <= c.4,
                "default size within min/max for kind {}",
                c.0
            );
            assert!(c.3 <= COLS && c.4 <= MAX_TILE_H);
        }
    }

    #[test]
    fn clamp_limits_size_position_tint_and_text() {
        let mut x = Item {
            kind: 5,
            col: 9,
            row: 9,
            w: 9,
            h: 9,
            tint: 99,
            text: "x".repeat(5000),
        };
        clamp_item(&mut x);
        // Timer widget is at most 4 x 2.
        assert_eq!((x.w, x.h), (4, 2));
        assert_eq!((x.col, x.row), (0, 9));
        assert_eq!(x.tint, 7);
        assert_eq!(x.text.chars().count(), 2000);
    }

    #[test]
    fn find_spot_scans_row_major() {
        let items = vec![it(0, 0, 0, 2, 2)];
        assert_eq!(find_spot(&items, 1, 1), Some((2, 0)));
        assert_eq!(find_spot(&items, 2, 1), Some((2, 0)));
        assert_eq!(find_spot(&items, 3, 1), Some((0, 2)));
        assert_eq!(find_spot(&items, 4, 3), Some((0, 2)));
    }

    #[test]
    fn find_spot_reports_a_full_grid() {
        let mut items = vec![];
        for r in 0..MAX_GRID_ROWS {
            for c in 0..COLS {
                items.push(it(1, c, r, 1, 1));
            }
        }
        assert_eq!(find_spot(&items, 1, 1), None);
    }

    #[test]
    fn resolve_pushes_colliding_tiles_down() {
        let items = vec![it(0, 0, 0, 2, 1), it(1, 0, 0, 1, 1)];
        let out = resolve(&items, 0).unwrap();
        assert_eq!((out[0].col, out[0].row), (0, 0));
        assert_eq!((out[1].col, out[1].row), (0, 1));
    }

    #[test]
    fn resolve_fails_when_something_falls_off() {
        let items = vec![
            it(0, 0, MAX_GRID_ROWS - 1, 4, 1),
            it(1, 0, MAX_GRID_ROWS - 1, 1, 1),
        ];
        assert!(resolve(&items, 0).is_none());
    }

    #[test]
    fn swap_exchanges_with_a_single_tile() {
        // idx 0 (2x1) was dragged from (0,0) onto the 1x1 tile at (2,0)... it now sits at (2,0) overlapping it.
        let old = it(0, 0, 0, 2, 1);
        let items = vec![it(0, 2, 0, 2, 1), it(1, 2, 0, 1, 1)];
        let out = try_swap(&items, 0, &old).unwrap();
        assert_eq!((out[1].col, out[1].row), (0, 0));
        assert!(!overlaps(&out[0], &out[1]));
    }

    #[test]
    fn swap_refuses_multiple_hits_or_no_hit() {
        let old = it(0, 0, 0, 1, 1);
        let two = vec![it(0, 1, 0, 2, 1), it(1, 1, 0, 1, 1), it(2, 2, 0, 1, 1)];
        assert!(try_swap(&two, 0, &old).is_none());
        let none = vec![it(0, 1, 0, 1, 1), it(1, 3, 2, 1, 1)];
        assert!(try_swap(&none, 0, &old).is_none());
    }

    #[test]
    fn normalize_drops_unknown_and_repairs_overlaps() {
        let src = vec![it(0, 0, 0, 2, 2), it(99, 0, 0, 1, 1), it(1, 1, 1, 1, 1)];
        let out = normalize(src);
        assert_eq!(out.len(), 2, "unknown kind dropped");
        assert!(!overlaps(&out[0], &out[1]), "overlap moved to a free spot");
        assert!(out.iter().all(in_bounds));
    }

    #[test]
    fn normalize_allows_unlimited_widgets() {
        let src: Vec<Item> = (0..40).map(|_| it(1, 0, 0, 1, 1)).collect();
        let out = normalize(src);
        assert_eq!(out.len(), 40);
        assert!(out.iter().all(in_bounds));
    }

    #[test]
    fn rows_used() {
        assert_eq!(used_rows(&[]), 0);
        assert_eq!(used_rows(&[it(0, 0, 0, 1, 1), it(1, 0, 1, 1, 2)]), 3);
    }

    #[test]
    fn items_survive_old_json() {
        let v: Vec<Item> = serde_json::from_str(r#"[{"kind":3,"col":2,"row":1}]"#).unwrap();
        assert_eq!((v[0].kind, v[0].w, v[0].h, v[0].tint), (3, 1, 1, 0));
    }

    #[test]
    fn arrange_move_across_rows_past_3_and_revert() {
        let base = vec![
            it(0, 0, 0, 2, 2),
            it(1, 2, 0, 1, 1),
            it(3, 0, 3, 2, 1),
            it(12, 0, 4, 2, 2),
        ];
        // Move weather (idx 1) down to row 5 (past 3 rows)
        let moved = arrange_from(&base, 1, 3, 5, 1, 1).unwrap();
        assert_eq!(
            (moved[1].col, moved[1].row, moved[1].w, moved[1].h),
            (3, 5, 1, 1)
        );
        assert!(moved.iter().all(in_bounds));
        assert_eq!(used_rows(&moved), 6);

        // Dragging Weather (2,0) onto Clock (0,0) swaps Clock into (2,0) when free, and dragging back restores base
        let swapped = arrange_from(&base, 1, 0, 0, 1, 1).unwrap();
        assert_eq!((swapped[1].col, swapped[1].row), (0, 0));
        assert_eq!((swapped[0].col, swapped[0].row), (2, 0));
        assert_eq!(arrange_from(&base, 1, 2, 0, 1, 1).unwrap(), base);

        // When (3,0) is occupied so Clock (2x2) cannot swap into (2,0), Clock is pushed down and still reverts cleanly
        let blocked = vec![it(0, 0, 0, 2, 2), it(1, 2, 0, 1, 1), it(2, 3, 0, 1, 1)];
        let pushed = arrange_from(&blocked, 1, 0, 0, 1, 1).unwrap();
        assert_eq!((pushed[1].col, pushed[1].row), (0, 0));
        assert!(pushed[0].row >= 1);
        assert_eq!(arrange_from(&blocked, 1, 2, 0, 1, 1).unwrap(), blocked);
    }

    #[test]
    fn arrange_resize_all_four_corners_and_sizes() {
        // Widget at (col: 1, row: 2, w: 2, h: 1) -> clock kind 0 (1x1..4x3)
        let base = vec![
            it(0, 1, 2, 2, 1),
            it(1, 0, 2, 1, 1), // left neighbor
            it(2, 3, 2, 1, 1), // right neighbor
            it(3, 1, 1, 2, 1), // top neighbor
            it(4, 1, 3, 2, 1), // bottom neighbor
        ];

        // Bottom-right corner (sx=+1, sy=+1): grow +1 col, +2 rows -> (1, 2, 3x3) spanning rows 2..5 (>3!)
        let (nc, nr, nw, nh) = resize_rect(&base[0], 1, 1, 1, 2);
        assert_eq!((nc, nr, nw, nh), (1, 2, 3, 3));
        let out = arrange_from(&base, 0, nc, nr, nw, nh).unwrap();
        assert_eq!((out[0].col, out[0].row, out[0].w, out[0].h), (1, 2, 3, 3));
        assert!(out.iter().all(in_bounds));
        for i in 1..out.len() {
            assert!(!overlaps(&out[0], &out[i]));
        }

        // Top-left corner (sx=-1, sy=-1): grow left 1 col and up 1 row -> right edge stays col 3, bottom edge stays row 3
        let (nc, nr, nw, nh) = resize_rect(&base[0], -1, -1, -1, -1);
        assert_eq!((nc, nr, nw, nh), (0, 1, 3, 2));
        let out = arrange_from(&base, 0, nc, nr, nw, nh).unwrap();
        assert_eq!((out[0].col, out[0].row, out[0].w, out[0].h), (0, 1, 3, 2));
        for i in 1..out.len() {
            assert!(!overlaps(&out[0], &out[i]));
        }

        // Top-right corner (sx=+1, sy=-1): shrink 1 col from right, grow 2 rows up -> (1, 0, 1x3)
        let (nc, nr, nw, nh) = resize_rect(&base[0], 1, -1, -1, -2);
        assert_eq!((nc, nr, nw, nh), (1, 0, 1, 3));
        let out = arrange_from(&base, 0, nc, nr, nw, nh).unwrap();
        assert_eq!((out[0].col, out[0].row, out[0].w, out[0].h), (1, 0, 1, 3));
        for i in 1..out.len() {
            assert!(!overlaps(&out[0], &out[i]));
        }

        // Bottom-left corner (sx=-1, sy=+1): shrink 1 col from left (anchored right=3 -> col=2, w=1), grow 1 row down
        let (nc, nr, nw, nh) = resize_rect(&base[0], -1, 1, 1, 1);
        assert_eq!((nc, nr, nw, nh), (2, 2, 1, 2));
        let out = arrange_from(&base, 0, nc, nr, nw, nh).unwrap();
        assert_eq!((out[0].col, out[0].row, out[0].w, out[0].h), (2, 2, 1, 2));

        // Reverting back to original size restores all neighbors cleanly
        let (nc, nr, nw, nh) = resize_rect(&base[0], 1, 1, 0, 0);
        assert_eq!(arrange_from(&base, 0, nc, nr, nw, nh).unwrap(), base);
    }

    #[test]
    fn resize_works_beyond_row_3_and_clamps_bounds() {
        let base = vec![it(0, 0, 5, 1, 1), it(1, 1, 5, 1, 1)];
        // Grow from row 5 down to 4x3 (rows 5..8)
        let (nc, nr, nw, nh) = resize_rect(&base[0], 1, 1, 5, 5);
        assert_eq!((nc, nr, nw, nh), (0, 5, 4, 3));
        let out = arrange_from(&base, 0, nc, nr, nw, nh).unwrap();
        assert_eq!((out[0].col, out[0].row, out[0].w, out[0].h), (0, 5, 4, 3));
        assert_eq!(out[1].row, 8);
        assert_eq!(used_rows(&out), 9);

        // Timer (kind 5) max_h = 2: bottom-right drag of +4 rows clamps to h=2
        let timer = it(5, 2, 4, 1, 1);
        let (nc, nr, nw, nh) = resize_rect(&timer, 1, 1, 1, 4);
        assert_eq!((nc, nr, nw, nh), (2, 4, 2, 2));
    }

    #[test]
    fn page_h_grows_per_row_and_clamps_to_work_area() {
        let page_w = 820.0;
        let pad = 14.0;
        let max_h = 760.0;
        let (cw, rh) = cell_metrics(page_w, pad);
        assert!((cw - (820.0 - 28.0 - 24.0) / 4.0).abs() < 0.01);
        assert_eq!(rh, 112.0);

        let h2 = calc_page_h(2, page_w, pad, max_h);
        let h3 = calc_page_h(3, page_w, pad, max_h);
        let h4 = calc_page_h(4, page_w, pad, max_h);
        let h8 = calc_page_h(8, page_w, pad, max_h);

        assert!((h2 - (44.0 + 2.0 * 112.0 + 8.0 + 14.0)).abs() < 0.01);
        assert!(
            (h3 - h2 - (112.0 + 8.0)).abs() < 0.01,
            "adding a row grows by rh + gap"
        );
        assert!((h4 - h3 - (112.0 + 8.0)).abs() < 0.01);
        assert_eq!(h8, max_h, "tall layouts clamp cleanly to usable work area");

        // Verify PAGE_H atomic accessor
        PAGE_H.store(h3.to_bits(), Ordering::Relaxed);
        assert!((page_h() - h3).abs() < 0.01);
        PAGE_H.store(0, Ordering::Relaxed);
        assert_eq!(page_h(), H2);
    }
}
