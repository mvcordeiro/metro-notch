//! Rail geometry: where the rail, its cells, the glance bubble, the panel and the toast sit for each screen edge.
//! Pure functions in logical px, relative to the notch window. Every silhouette is written once in "canonical" space
//! (`along` the edge, `depth` away from it) and mapped onto the real edge by `Edge::map`.
use std::fmt::Write;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Top,
    #[default]
    Right,
    Bottom,
    Left,
}

impl Edge {
    pub const ALL: [Edge; 4] = [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left];

    pub fn from_index(i: i32) -> Edge {
        Edge::ALL[i.clamp(0, 3) as usize]
    }

    pub fn index(self) -> i32 {
        self as i32
    }

    /// The rail runs top to bottom.
    pub fn vertical(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }

    /// Canonical (along, depth) to x, y inside a window of `size` that touches this edge.
    fn map(self, along: f32, depth: f32, size: (f32, f32)) -> (f32, f32) {
        match self {
            Edge::Top => (along, depth),
            Edge::Bottom => (along, size.1 - depth),
            Edge::Left => (depth, along),
            Edge::Right => (size.0 - depth, along),
        }
    }

    /// Canonical box (`along`, `depth`, `len` along the edge, `thick` away from it) to a rectangle.
    fn rect(self, along: f32, depth: f32, len: f32, thick: f32, size: (f32, f32)) -> Rect {
        match self {
            Edge::Top => Rect {
                x: along,
                y: depth,
                w: len,
                h: thick,
            },
            Edge::Bottom => Rect {
                x: along,
                y: size.1 - depth - thick,
                w: len,
                h: thick,
            },
            Edge::Left => Rect {
                x: depth,
                y: along,
                w: thick,
                h: len,
            },
            Edge::Right => Rect {
                x: size.0 - depth - thick,
                y: along,
                w: thick,
                h: len,
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }

    pub fn grow(&self, by: f32) -> Rect {
        Rect {
            x: self.x - by,
            y: self.y - by,
            w: self.w + 2.0 * by,
            h: self.h + 2.0 * by,
        }
    }
}

/// What the closed notch looks like.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Presence {
    /// The rail is always on screen.
    #[default]
    Always,
    /// Only a thin line; the rail slides out when the pointer reaches it.
    Line,
    /// Nothing at all until the pointer touches the edge.
    Hidden,
}

impl Presence {
    pub fn from_index(i: i32) -> Presence {
        [Presence::Always, Presence::Line, Presence::Hidden][i.clamp(0, 2) as usize]
    }
}

/// Saved placement and content of the rail (`[dock]` in settings.toml).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Cfg {
    pub edge: Edge,
    /// Position along the edge, 0 (left / top) to 1 (right / bottom).
    pub pos: f32,
    /// Percent.
    pub size: i32,
    pub presence: Presence,
    /// Detached from the edge, fully rounded, instead of flowing out of the bezel.
    pub floating: bool,
    pub labels: bool,
    /// Cell ids in order. Ids missing here are off.
    pub items: Vec<String>,
    /// Agents without a ring of their own. New agents show up by themselves.
    pub agents_off: Vec<String>,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            edge: Edge::Right,
            pos: 0.5,
            size: 100,
            presence: Presence::Always,
            floating: false,
            labels: true,
            items: ["home", "clock", "agents", "music", "timer", "controls"]
                .map(String::from)
                .to_vec(),
            agents_off: Vec::new(),
        }
    }
}

/// Everything the geometry depends on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Dock {
    pub edge: Edge,
    pub pos: f32,
    pub size: f32,
    pub floating: bool,
    pub labels: bool,
    pub cells: usize,
    /// Work area of the monitor, logical px.
    pub area: (f32, f32),
}

pub const GAP: f32 = 12.0; // rail to panel
pub const TAIL: f32 = 20.0; // length of the bubble's pointer
const TAIL_GAP: f32 = 6.0; // pointer tip to rail
const TAIL_HALF: f32 = 20.0;
pub const BUBBLE_W: f32 = 272.0;
pub const BUBBLE_R: f32 = 20.0;
const MARGIN: f32 = 8.0; // smallest distance between a surface and the screen edge
const FLOAT_GAP: f32 = 8.0;
const FLARE: f32 = 32.0;
const PAD: f32 = 20.0;
/// The settings button at the end of the rail.
const GEAR: f32 = 28.0;
const MIN_SCALE: f32 = 0.6;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Metrics {
    depth: f32,
    cell: f32,
    spacing: f32,
}

impl Dock {
    /// Unscaled sizes. The ring sits over its label on every edge; a horizontal rail uses a smaller ring.
    fn metrics(&self) -> Metrics {
        match (self.edge.vertical(), self.labels) {
            (true, true) => Metrics {
                depth: 64.0,
                cell: 60.0,
                spacing: 20.0,
            },
            (true, false) => Metrics {
                depth: 60.0,
                cell: 40.0,
                spacing: 16.0,
            },
            (false, true) => Metrics {
                depth: 60.0,
                cell: 64.0,
                spacing: 8.0,
            },
            (false, false) => Metrics {
                depth: 48.0,
                cell: 32.0,
                spacing: 16.0,
            },
        }
    }

    fn along_len(&self) -> f32 {
        if self.edge.vertical() {
            self.area.1
        } else {
            self.area.0
        }
    }

    fn natural_len(&self) -> f32 {
        let m = self.metrics();
        let n = self.cells as f32;
        2.0 * PAD + n * (m.cell + m.spacing) + GEAR
    }

    fn flare_unscaled(&self) -> f32 {
        if self.floating {
            0.0
        } else {
            FLARE
        }
    }

    /// Size factor: the user's choice, reduced when the rail would not fit on the edge.
    pub fn scale(&self) -> f32 {
        let fit =
            (self.along_len() - 2.0 * MARGIN) / (self.natural_len() + 2.0 * self.flare_unscaled());
        self.size.min(fit).max(MIN_SCALE)
    }

    pub fn depth(&self) -> f32 {
        self.metrics().depth * self.scale()
    }

    fn offset(&self) -> f32 {
        if self.floating {
            FLOAT_GAP
        } else {
            0.0
        }
    }

    /// Start of the silhouette along the edge and its full length, flares included.
    fn span(&self) -> (f32, f32) {
        let len = (self.natural_len() + 2.0 * self.flare_unscaled()) * self.scale();
        let free = (self.along_len() - len).max(0.0);
        let margin = if self.floating {
            MARGIN.min(free / 2.0)
        } else {
            0.0
        };
        (
            margin + (free - 2.0 * margin) * self.pos.clamp(0.0, 1.0),
            len,
        )
    }

    /// The window: the whole edge long, and deep enough for the largest panel next to the rail.
    pub fn window(&self, panel: (f32, f32)) -> (f32, f32) {
        let extra = self.offset() + self.depth() + GAP + MARGIN;
        if self.edge.vertical() {
            ((panel.0 + extra).min(self.area.0), self.area.1)
        } else {
            (self.area.0, (panel.1 + extra).min(self.area.1))
        }
    }

    /// Room for a panel, so pages can cap their height.
    pub fn max_panel(&self) -> (f32, f32) {
        let used = self.offset() + self.depth() + GAP + MARGIN;
        if self.edge.vertical() {
            (self.area.0 - used, self.area.1 - 2.0 * MARGIN)
        } else {
            (self.area.0 - 2.0 * MARGIN, self.area.1 - used)
        }
    }

    pub fn rail(&self, win: (f32, f32)) -> Rect {
        let (start, len) = self.span();
        self.edge.rect(start, self.offset(), len, self.depth(), win)
    }

    /// The idle line of `Presence::Line`.
    pub fn line(&self, win: (f32, f32)) -> Rect {
        let (start, len) = self.span();
        let short = (len * 0.4).clamp(64.0, 160.0).min(len);
        self.edge
            .rect(start + (len - short) / 2.0, 0.0, short, 4.0, win)
    }

    /// Pointer strip on the screen edge, as long as the rail.
    pub fn edge_strip(&self, win: (f32, f32), thick: f32) -> Rect {
        let (start, len) = self.span();
        self.edge.rect(start, 0.0, len, thick, win)
    }

    /// Cell rectangles in window coordinates; the last one is the settings button.
    pub fn cells(&self, win: (f32, f32)) -> Vec<Rect> {
        let (m, k) = (self.metrics(), self.scale());
        let first = self.span().0 + (self.flare_unscaled() + PAD) * k;
        let slot = |i: usize, len: f32| {
            self.edge.rect(
                first + i as f32 * (m.cell + m.spacing) * k,
                self.offset(),
                len * k,
                m.depth * k,
                win,
            )
        };
        (0..self.cells)
            .map(|i| slot(i, m.cell))
            .chain(std::iter::once(slot(self.cells, GEAR)))
            .collect()
    }

    /// Cell under a point: the slots are widened to meet halfway, so there is no dead gap between two cells.
    pub fn cell_at(&self, win: (f32, f32), x: f32, y: f32) -> Option<usize> {
        if !self.rail(win).contains(x, y) {
            return None;
        }
        let half = self.metrics().spacing * self.scale() / 2.0;
        let p = if self.edge.vertical() { y } else { x };
        self.cells(win).iter().position(|c| {
            let (a, l) = if self.edge.vertical() {
                (c.y, c.h)
            } else {
                (c.x, c.w)
            };
            p >= a - half && p < a + l + half
        })
    }

    fn center_along(&self, r: Rect) -> f32 {
        if self.edge.vertical() {
            r.y + r.h / 2.0
        } else {
            r.x + r.w / 2.0
        }
    }

    /// A surface of `size` beside the rail, centred on `anchor` and kept on screen.
    fn beside(&self, win: (f32, f32), size: (f32, f32), anchor: f32, gap: f32) -> Rect {
        let (len, thick) = if self.edge.vertical() {
            (size.1, size.0)
        } else {
            (size.0, size.1)
        };
        let max = (self.along_len() - len - MARGIN).max(MARGIN);
        let along = (anchor - len / 2.0).clamp(MARGIN, max);
        self.edge
            .rect(along, self.offset() + self.depth() + gap, len, thick, win)
    }

    pub fn panel(&self, win: (f32, f32), size: (f32, f32), cell: usize) -> Rect {
        let cells = self.cells(win);
        self.beside(
            win,
            size,
            self.center_along(cells[cell.min(cells.len() - 1)]),
            GAP,
        )
    }

    /// Volume, battery and device messages: beside the middle of the rail.
    pub fn toast(&self, win: (f32, f32), size: (f32, f32)) -> Rect {
        self.beside(win, size, self.center_along(self.rail(win)), GAP)
    }

    /// Glance bubble for a cell: its rectangle (pointer included), and its outline in that rectangle.
    pub fn bubble(&self, win: (f32, f32), body: (f32, f32), cell: usize) -> (Rect, String) {
        let cells = self.cells(win);
        let anchor = self.center_along(cells[cell.min(cells.len() - 1)]);
        let size = if self.edge.vertical() {
            (body.0 + TAIL, body.1)
        } else {
            (body.0, body.1 + TAIL)
        };
        let r = self.beside(win, size, anchor, TAIL_GAP);
        let along = if self.edge.vertical() { r.y } else { r.x };
        (r, bubble_path(self.edge, (r.w, r.h), anchor - along))
    }

    /// Outline of the rail in its own rectangle.
    pub fn rail_path(&self) -> String {
        let (k, (_, len)) = (self.scale(), self.span());
        let d = self.depth();
        let size = if self.edge.vertical() {
            (d, len)
        } else {
            (len, d)
        };
        let mut p = Pen::new(self.edge, size);
        if self.floating {
            let r = (d / 2.0).min(28.0 * k);
            p.rounded(0.0, len, 0.0, d, r);
            return p.out;
        }
        let f = FLARE * k;
        let c = (28.0 * k).min(d * 0.52);
        // Flare: leaves the bezel at a shallow angle, sweeps in, and meets the convex shoulder with one shared tangent.
        let w = d - c;
        p.go('M', &[(0.0, 0.0)]);
        p.go('C', &[(f * 0.42, w * 0.10), (f, w * 0.32), (f, w)]);
        p.go('C', &[(f, w + c * 0.55), (f + c * 0.45, d), (f + c, d)]);
        p.go('L', &[(len - f - c, d)]);
        p.go(
            'C',
            &[
                (len - f - c * 0.45, d),
                (len - f, w + c * 0.55),
                (len - f, w),
            ],
        );
        p.go(
            'C',
            &[(len - f, w * 0.32), (len - f * 0.42, w * 0.10), (len, 0.0)],
        );
        p.out.push('Z');
        p.out
    }

    /// Edge and position for a pointer at `p` (logical px in the work area) that drags the rail.
    /// Switching edges needs a clear win, so the rail does not flicker between two of them in a corner.
    pub fn drop_target(&self, p: (f32, f32)) -> (Edge, f32) {
        let dist = |e: Edge| match e {
            Edge::Top => p.1,
            Edge::Bottom => self.area.1 - p.1,
            Edge::Left => p.0,
            Edge::Right => self.area.0 - p.0,
        };
        let best = Edge::ALL
            .into_iter()
            .min_by(|a, b| dist(*a).total_cmp(&dist(*b)))
            .unwrap_or(self.edge);
        let edge = if dist(best) + 48.0 < dist(self.edge) {
            best
        } else {
            self.edge
        };
        let moved = Dock { edge, ..*self };
        let along = if edge.vertical() { p.1 } else { p.0 };
        let (_, len) = moved.span();
        let free = moved.along_len() - len;
        let pos = if free <= 1.0 {
            0.5
        } else {
            ((along - len / 2.0) / free).clamp(0.0, 1.0)
        };
        // a light magnet at the centre
        (edge, if (pos - 0.5).abs() < 0.03 { 0.5 } else { pos })
    }
}

/// Writes SVG path commands in canonical space.
struct Pen {
    edge: Edge,
    size: (f32, f32),
    out: String,
}

impl Pen {
    fn new(edge: Edge, size: (f32, f32)) -> Pen {
        Pen {
            edge,
            size,
            out: String::with_capacity(256),
        }
    }

    fn go(&mut self, cmd: char, pts: &[(f32, f32)]) {
        self.out.push(cmd);
        for &(a, d) in pts {
            let (x, y) = self.edge.map(a, d, self.size);
            let _ = write!(self.out, "{x:.2} {y:.2} ");
        }
    }

    fn rounded(&mut self, a0: f32, a1: f32, d0: f32, d1: f32, r: f32) {
        let k = r * 0.45;
        self.go('M', &[(a0 + r, d0)]);
        self.go('L', &[(a1 - r, d0)]);
        self.go('C', &[(a1 - k, d0), (a1, d0 + k), (a1, d0 + r)]);
        self.go('L', &[(a1, d1 - r)]);
        self.go('C', &[(a1, d1 - k), (a1 - k, d1), (a1 - r, d1)]);
        self.go('L', &[(a0 + r, d1)]);
        self.go('C', &[(a0 + k, d1), (a0, d1 - k), (a0, d1 - r)]);
        self.go('L', &[(a0, d0 + r)]);
        self.go('C', &[(a0, d0 + k), (a0 + k, d0), (a0 + r, d0)]);
        self.out.push('Z');
    }
}

/// Rounded card whose side facing the rail swells into a pointer at `tip` (along).
fn bubble_path(edge: Edge, size: (f32, f32), tip: f32) -> String {
    let (len, thick) = if edge.vertical() {
        (size.1, size.0)
    } else {
        (size.0, size.1)
    };
    let r = BUBBLE_R.min(len / 2.0);
    // A card shorter than corners plus pointer gets a narrower pointer rather than a broken outline.
    let h = TAIL_HALF.min(len / 2.0 - r).max(8.0);
    let t = tip.clamp((r + h).min(len / 2.0), (len - r - h).max(len / 2.0));
    let (a0, a1, d0, d1) = (0.0, len, TAIL, thick);
    let k = r * 0.45;
    let mut p = Pen::new(edge, size);
    p.go('M', &[(a0 + r, d0)]);
    p.go('L', &[(t - h, d0)]);
    p.go(
        'C',
        &[
            (t - h * 0.45, d0),
            (t - h * 0.3, d0 - TAIL * 0.35),
            (t, 0.0),
        ],
    );
    p.go(
        'C',
        &[
            (t + h * 0.3, d0 - TAIL * 0.35),
            (t + h * 0.45, d0),
            (t + h, d0),
        ],
    );
    p.go('L', &[(a1 - r, d0)]);
    p.go('C', &[(a1 - k, d0), (a1, d0 + k), (a1, d0 + r)]);
    p.go('L', &[(a1, d1 - r)]);
    p.go('C', &[(a1, d1 - k), (a1 - k, d1), (a1 - r, d1)]);
    p.go('L', &[(a0 + r, d1)]);
    p.go('C', &[(a0 + k, d1), (a0, d1 - k), (a0, d1 - r)]);
    p.go('L', &[(a0, d0 + r)]);
    p.go('C', &[(a0, d0 + k), (a0 + k, d0), (a0 + r, d0)]);
    p.out.push('Z');
    p.out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANEL: (f32, f32) = (820.0, 560.0);

    fn dock(edge: Edge) -> Dock {
        Dock {
            edge,
            pos: 0.5,
            size: 1.0,
            floating: false,
            labels: true,
            cells: 6,
            area: (1920.0, 1032.0),
        }
    }

    fn inside(outer: (f32, f32), r: Rect) -> bool {
        r.x >= -0.01 && r.y >= -0.01 && r.x + r.w <= outer.0 + 0.01 && r.y + r.h <= outer.1 + 0.01
    }

    fn overlap(a: Rect, b: Rect) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    #[test]
    fn rail_touches_its_edge_unless_floating() {
        for edge in Edge::ALL {
            let mut d = dock(edge);
            for floating in [false, true] {
                d.floating = floating;
                let win = d.window(PANEL);
                let r = d.rail(win);
                let gap = match edge {
                    Edge::Top => r.y,
                    Edge::Bottom => win.1 - r.y - r.h,
                    Edge::Left => r.x,
                    Edge::Right => win.0 - r.x - r.w,
                };
                assert!(
                    (gap - if floating { FLOAT_GAP } else { 0.0 }).abs() < 0.01,
                    "{edge:?}"
                );
            }
        }
    }

    #[test]
    fn every_surface_stays_on_screen_and_off_the_rail() {
        for edge in Edge::ALL {
            for pos in [0.0, 0.3, 1.0] {
                for floating in [false, true] {
                    let d = Dock {
                        pos,
                        floating,
                        ..dock(edge)
                    };
                    let win = d.window(PANEL);
                    let rail = d.rail(win);
                    assert!(inside(win, rail));
                    for i in 0..=d.cells {
                        let cell = d.cells(win)[i];
                        assert!(inside(win, cell) && overlap(rail, cell));
                        let (b, _) = d.bubble(win, (BUBBLE_W, 150.0), i);
                        let p = d.panel(win, PANEL, i);
                        assert!(inside(win, b) && !overlap(b, rail), "{edge:?} bubble {i}");
                        assert!(inside(win, p) && !overlap(p, rail), "{edge:?} panel {i}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_long_rail_shrinks_to_fit_a_small_screen() {
        let d = Dock {
            cells: 9,
            area: (1280.0, 672.0),
            size: 1.3,
            ..dock(Edge::Right)
        };
        assert!(d.scale() < 1.0);
        assert!(inside(d.window(PANEL), d.rail(d.window(PANEL))));
    }

    #[test]
    fn pointing_at_a_cell_finds_it() {
        for edge in Edge::ALL {
            let d = dock(edge);
            let win = d.window(PANEL);
            for (i, c) in d.cells(win).iter().enumerate() {
                assert_eq!(d.cell_at(win, c.x + c.w / 2.0, c.y + c.h / 2.0), Some(i));
            }
            let r = d.rail(win);
            assert_eq!(d.cell_at(win, r.x + r.w / 2.0 + win.0, r.y), None);
        }
    }

    #[test]
    fn dragging_picks_the_nearest_edge_with_hysteresis() {
        let d = dock(Edge::Right);
        assert_eq!(d.drop_target((1900.0, 516.0)), (Edge::Right, 0.5));
        assert_eq!(d.drop_target((10.0, 516.0)).0, Edge::Left);
        assert_eq!(d.drop_target((960.0, 5.0)), (Edge::Top, 0.5));
        assert_eq!(d.drop_target((960.0, 1030.0)).0, Edge::Bottom);
        // the top is nearer by less than the hysteresis: stay
        assert_eq!(d.drop_target((1890.0, 10.0)), (Edge::Right, 0.0));
    }

    #[test]
    fn dropping_the_rail_centres_it_on_the_pointer() {
        let d = dock(Edge::Left);
        let (edge, pos) = d.drop_target((4.0, 420.0));
        let moved = Dock { edge, pos, ..d };
        let r = moved.rail(moved.window(PANEL));
        assert!((r.y + r.h / 2.0 - 420.0).abs() < 0.5);
    }

    #[test]
    fn config_survives_a_partial_file() {
        let c: Cfg = toml::from_str("edge = \"left\"\nfloating = true\n").unwrap();
        assert_eq!((c.edge, c.floating, c.size), (Edge::Left, true, 100));
        assert_eq!(c.items, Cfg::default().items);
    }
}
