//! Appearance: theme palettes, light / dark scheme, fonts.
//! Raw choices live in the Slint `Appearance` global; this module turns them into `Theme` colours.
use std::cell::RefCell;

use serde::{Deserialize, Serialize};
use slint::{Color, ComponentHandle};

use crate::shell::Shell;
use crate::{win, Appearance, MainWindow, Theme};

/// Themes, in the order of the settings grid. Same number as `Theme.skin` in ui/skin.slint.
pub const NOTCH: i32 = 0;
const W95: i32 = 1;
const XP: i32 = 2;
const VISTA: i32 = 3;
const W7: i32 = 4;
const W8: i32 = 5;
const W10: i32 = 6;
const W11: i32 = 7;
const IOS26: i32 = 8;
const IOS6: i32 = 9;

/// Light / dark choice.
pub const SCHEME_SYSTEM: i32 = 0;
const SCHEME_LIGHT: i32 = 1;
const SCHEME_DARK: i32 = 2;
pub const SCHEME_SUN: i32 = 3;
pub const SCHEME_FIXED: i32 = 4;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Cfg {
    pub skin: i32,   // 0..=9, -1 = written by a version before the rail (see `migrate`)
    pub scheme: i32, // 0 system, 1 light, 2 dark, 3 sunrise / sunset, 4 fixed hours
    pub sync_windows: bool,
    pub sync_wallpaper: bool,
    pub wallpaper_light: String, // "" = the wallpaper that ships with Windows
    pub wallpaper_dark: String,
    pub auto_light_min: i32,
    pub auto_dark_min: i32,
    pub accent_hex: String,
    pub width_scale: i32, // percent
    pub font_name: String,
    pub radius: i32,       // px; -1 = the theme's own
    pub rail_themed: bool, // the rail and its bubbles take the theme's surface instead of black

    // Read from files written before 0.7, never written again.
    #[serde(skip_serializing)]
    theme: i32,
    #[serde(skip_serializing)]
    auto_theme: i32,
    #[serde(skip_serializing)]
    auto_sync_windows: bool,
    #[serde(skip_serializing)]
    pub mode: i32,
    #[serde(skip_serializing)]
    pub h_align: i32,
    #[serde(skip_serializing)]
    pub anim: i32,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            skin: -1,
            scheme: SCHEME_SYSTEM,
            sync_windows: false,
            sync_wallpaper: false,
            wallpaper_light: String::new(),
            wallpaper_dark: String::new(),
            auto_light_min: 420,
            auto_dark_min: 1140,
            accent_hex: String::new(),
            width_scale: 100,
            font_name: String::new(),
            radius: -1,
            rail_themed: false,
            theme: -1,
            auto_theme: 0,
            auto_sync_windows: false,
            mode: 0,
            h_align: 1,
            anim: 0,
        }
    }
}

impl Cfg {
    /// Before 0.7 `theme` mixed looks and light / dark, and had 25 entries. The Windows and iOS ones keep their look;
    /// the rest become the Notch theme with the lightness they had.
    pub fn migrate(mut self) -> Cfg {
        if self.skin >= 0 {
            self.skin = self.skin.min(IOS6);
            return self;
        }
        let (skin, scheme) = match self.theme {
            -1 | 2 => (NOTCH, SCHEME_SYSTEM),
            1 | 5 | 17 | 19 | 24 => (NOTCH, SCHEME_LIGHT),
            t @ (8 | 9 | 11) => (t - 7, SCHEME_LIGHT),
            t @ (10 | 12 | 13 | 14) => (t - 7, SCHEME_DARK),
            15 => (IOS26, SCHEME_DARK),
            20 => (IOS6, SCHEME_DARK),
            _ => (NOTCH, SCHEME_DARK),
        };
        self.skin = skin;
        self.scheme = match self.auto_theme {
            1 => SCHEME_SUN,
            2 => SCHEME_FIXED,
            _ => scheme,
        };
        self.sync_windows = self.auto_sync_windows;
        self.radius = -1;
        self
    }

    /// Light right now?
    pub fn is_light(&self) -> bool {
        match self.scheme {
            SCHEME_LIGHT => true,
            SCHEME_DARK => false,
            SCHEME_SUN | SCHEME_FIXED => crate::auto_theme::mode(self)
                .map_or_else(win::apps_use_light_theme, |(light, _)| light),
            _ => win::apps_use_light_theme(),
        }
    }
}

pub fn read(ui: &MainWindow) -> Cfg {
    let a = ui.global::<Appearance>();
    Cfg {
        skin: a.get_theme(),
        scheme: a.get_scheme(),
        sync_windows: a.get_sync_windows(),
        sync_wallpaper: a.get_sync_wallpaper(),
        wallpaper_light: a.get_wallpaper_light().to_string(),
        wallpaper_dark: a.get_wallpaper_dark().to_string(),
        auto_light_min: a.get_auto_light_min(),
        auto_dark_min: a.get_auto_dark_min(),
        accent_hex: a.get_accent_hex().to_string(),
        width_scale: a.get_width_scale(),
        font_name: a.get_font_name().to_string(),
        radius: a.get_radius(),
        rail_themed: a.get_rail_themed(),
        ..Default::default()
    }
}

pub fn push(ui: &MainWindow, c: &Cfg) {
    let a = ui.global::<Appearance>();
    a.set_theme(c.skin.clamp(NOTCH, IOS6));
    a.set_scheme(c.scheme.clamp(SCHEME_SYSTEM, SCHEME_FIXED));
    a.set_sync_windows(c.sync_windows);
    a.set_sync_wallpaper(c.sync_wallpaper);
    a.set_wallpaper_light(c.wallpaper_light.as_str().into());
    a.set_wallpaper_dark(c.wallpaper_dark.as_str().into());
    a.set_auto_light_min(c.auto_light_min.clamp(0, 1439));
    a.set_auto_dark_min(c.auto_dark_min.clamp(0, 1439));
    a.set_accent_hex(c.accent_hex.as_str().into());
    a.set_width_scale(c.width_scale.clamp(100, 140));
    a.set_font_name(
        if c.font_name.is_empty() {
            "Segoe UI"
        } else {
            c.font_name.as_str()
        }
        .into(),
    );
    a.set_radius(c.radius.clamp(-1, 40));
    a.set_rail_themed(c.rail_themed);
}

pub fn resolved_radius(c: &Cfg) -> i32 {
    if c.radius >= 0 {
        c.radius.clamp(0, 40)
    } else {
        theme_corner(c.skin)
    }
}

type Rgb = (u8, u8, u8);

struct Palette {
    bg: Rgb,
    ink: Rgb,
    accent: Rgb,
}

fn palette(skin: i32, light: bool) -> Palette {
    let (bg, ink, accent) = match (skin, light) {
        (W95, true) => ((0xc0, 0xc0, 0xc0), (0, 0, 0), (0x00, 0x00, 0x80)),
        (W95, false) => ((40, 40, 44), (241, 241, 240), (119, 151, 255)),
        (XP, true) => ((0xec, 0xe9, 0xd8), (0, 0, 0), (0x31, 0x6a, 0xc5)),
        (XP, false) => ((27, 41, 59), (240, 245, 255), (95, 151, 242)),
        (VISTA, true) => ((223, 242, 252), (18, 42, 62), (19, 111, 180)),
        (VISTA, false) => ((0x10, 0x1a, 0x24), (255, 255, 255), (0x3c, 0xa8, 0xf0)),
        (W7, true) => ((0xf5, 0xf8, 0xfc), (0x1e, 0x1e, 0x1e), (0x1f, 0x7a, 0xd6)),
        (W7, false) => ((21, 35, 58), (232, 243, 255), (98, 174, 255)),
        (W8, true) => ((239, 230, 255), (34, 22, 63), (0, 117, 113)),
        (W8, false) => ((0x1d, 0x0f, 0x3c), (255, 255, 255), (0x00, 0xab, 0xa9)),
        (W10, true) => ((243, 243, 243), (27, 27, 27), (0, 0x78, 0xd7)),
        (W10, false) => ((0x1f, 0x1f, 0x1f), (255, 255, 255), (0x00, 0x78, 0xd7)),
        (W11, true) => ((243, 243, 243), (27, 27, 27), (0, 95, 184)),
        (W11, false) => ((0x20, 0x20, 0x20), (255, 255, 255), (0x60, 0xcd, 0xff)),
        (IOS26, true) => ((0xf2, 0xf2, 0xf7), (0x0b, 0x0b, 0x0f), (0x00, 0x7a, 0xff)),
        (IOS26, false) => ((0x1a, 0x1c, 0x22), (255, 255, 255), (0x0a, 0x84, 0xff)),
        (IOS6, true) => ((223, 231, 243), (28, 43, 64), (24, 96, 195)),
        (IOS6, false) => ((0x21, 0x24, 0x2a), (0xf6, 0xf8, 0xfc), (0x38, 0x89, 0xf2)),
        // Notch: the Astryx neutral palette
        (_, true) => ((0xf1, 0xf4, 0xf7), (0x0a, 0x13, 0x17), (0x00, 0x64, 0xe0)),
        (_, false) => ((0x11, 0x11, 0x12), (0xdf, 0xe2, 0xe5), (0x01, 0x71, 0xe3)),
    };
    Palette { bg, ink, accent }
}

/// Status colours used as text and thin strokes: (good, near a limit, over), readable on the theme's surface.
fn status(skin: i32, light: bool) -> [Rgb; 3] {
    match (skin, light) {
        (_, true) => [(0x0d, 0x73, 0x22), (0x8a, 0x5a, 0x00), (0xc9, 0x13, 0x32)],
        (W11, false) => [(0x6c, 0xcb, 0x5f), (0xfc, 0xe1, 0x00), (0xff, 0x99, 0xa4)],
        (IOS26 | IOS6, false) => [(0x30, 0xd1, 0x58), (0xff, 0x9f, 0x0a), (0xff, 0x69, 0x61)],
        _ => [(0x3c, 0xc4, 0x6c), (0xf2, 0xc0, 0x0b), (0xff, 0x6b, 0x7d)],
    }
}

/// The quietest text that still reads at 4.5:1 on the panel.
fn faint_alpha(ink: Rgb, bg: Rgb) -> f32 {
    (60..100)
        .step_by(2)
        .map(|a| a as f32 / 100.0)
        .find(|a| contrast(mix(bg, ink, *a), bg) >= 4.5)
        .unwrap_or(1.0)
}

/// A theme brings its own typeface unless the user picked a font other than the default.
/// (body, display) candidates, first installed one wins.
fn theme_font(skin: i32) -> (String, String) {
    let (body, display): (&[&str], &[&str]) = match skin {
        W95 => (
            &["Microsoft Sans Serif", "Segoe UI"],
            &["Microsoft Sans Serif", "Segoe UI"],
        ),
        XP => (&["Tahoma", "Segoe UI"], &["Trebuchet MS", "Segoe UI"]),
        VISTA | W7 | W8 => (&["Segoe UI"], &["Segoe UI Light"]),
        W10 => (&["Segoe UI"], &["Segoe UI Semilight", "Segoe UI"]),
        IOS26 => (
            &[
                "SF Pro Text",
                "SF Pro",
                "Inter",
                "Segoe UI Variable Text",
                "Segoe UI",
            ],
            &[
                "SF Pro Display",
                "SF Pro",
                "Inter",
                "Segoe UI Variable Display",
                "Segoe UI",
            ],
        ),
        IOS6 => (
            &["Helvetica Neue", "Arial", "Segoe UI"],
            &["Helvetica Neue", "Arial", "Segoe UI"],
        ),
        _ => (
            &["Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI"],
            &["Segoe UI Variable Display", "Segoe UI Variable", "Segoe UI"],
        ),
    };
    let pick = |c: &[&str]| -> String {
        INSTALLED.with(|f| {
            let f = f.get_or_init(win::system_fonts);
            c.iter()
                .find(|n| f.iter().any(|x| x.eq_ignore_ascii_case(n)))
                .unwrap_or(&c[c.len() - 1])
                .to_string()
        })
    };
    (pick(body), pick(display))
}

thread_local! {
    static INSTALLED: std::cell::OnceCell<Vec<String>> = const { std::cell::OnceCell::new() };
}

/// Corner radius of the panels.
fn theme_corner(skin: i32) -> i32 {
    match skin {
        W95 | W8 | W10 => 0,
        XP | VISTA | W7 | W11 => 8,
        IOS26 => 28,
        IOS6 => 10,
        _ => 20,
    }
}

/// Accent swatches; the first one means "the theme's own accent".
const ACCENTS: [Option<Rgb>; 5] = [
    None,
    Some((0x18, 0x8a, 0x4c)),
    Some((0xc2, 0x6a, 0x00)),
    Some((0xd6, 0x36, 0x7a)),
    Some((0x7a, 0x5a, 0xe6)),
];

pub fn parse_hex(s: &str) -> Option<Rgb> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn mix(a: Rgb, b: Rgb, k: f32) -> Rgb {
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * k).round() as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

fn rgb(c: Rgb) -> Color {
    Color::from_rgb_u8(c.0, c.1, c.2)
}

fn alpha(c: Rgb, a: f32) -> Color {
    Color::from_argb_u8((a * 255.0).round() as u8, c.0, c.1, c.2)
}

/// WCAG relative luminance.
fn luminance(c: Rgb) -> f32 {
    let f = |u: u8| {
        let v = u as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2)
}

fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `c` moved towards `ink` just far enough to be readable as text on `bg`.
fn readable(c: Rgb, ink: Rgb, bg: Rgb) -> Rgb {
    (0..=10)
        .map(|i| mix(c, ink, i as f32 / 10.0))
        .find(|m| contrast(*m, bg) >= 4.5)
        .unwrap_or(ink)
}

struct Applied {
    ui: slint::Weak<MainWindow>,
    cfg: Cfg,
    accent_idx: i32,
}

thread_local! {
    static LAST: RefCell<Option<Applied>> = const { RefCell::new(None) };
}

fn apply_palette(ui: &MainWindow, c: &Cfg, accent_idx: i32) {
    let light = c.is_light();
    let p = palette(c.skin, light);
    let t = ui.global::<Theme>();
    t.set_light_mode(light);
    t.set_skin(c.skin);
    t.set_island_bg(rgb(p.bg));
    t.set_text(rgb(p.ink));
    t.set_dim(alpha(p.ink, if light { 0.78 } else { 0.76 }));
    t.set_faint(alpha(p.ink, faint_alpha(p.ink, p.bg)));
    t.set_tile(match (c.skin, light) {
        (NOTCH, true) => rgb((255, 255, 255)),
        (NOTCH, false) => rgb((0x1f, 0x1f, 0x22)),
        (_, true) => Color::from_argb_u8(224, 255, 255, 255),
        _ => alpha(p.ink, 0.10),
    });
    t.set_tile_border(alpha(p.ink, if light { 0.10 } else { 0.08 }));
    let acc = parse_hex(&c.accent_hex)
        .or(ACCENTS[accent_idx.clamp(0, 4) as usize])
        .unwrap_or(p.accent);
    t.set_accent(rgb(acc));
    t.set_accent_text(rgb(readable(acc, p.ink, p.bg)));
    let on = |ink: Rgb| contrast(ink, acc);
    t.set_on_accent(rgb(
        if on((255, 255, 255)) >= 3.0 || on((255, 255, 255)) > on((8, 18, 28)) {
            (255, 255, 255)
        } else {
            (8, 18, 28)
        },
    ));
    let [good, near, over] = status(c.skin, light);
    t.set_green(rgb(readable(good, p.ink, p.bg)));
    t.set_amber(rgb(readable(near, p.ink, p.bg)));
    t.set_pink(rgb(readable(over, p.ink, p.bg)));
    t.set_corner(resolved_radius(c) as f32);
    if c.font_name.is_empty() || c.font_name == "Segoe UI" {
        let (body, display) = theme_font(c.skin);
        t.set_font_light(display.into());
        t.set_font_family(body.into());
    } else {
        t.set_font_light(c.font_name.as_str().into());
        t.set_font_family(c.font_name.as_str().into());
    }
    crate::wallpaper::sync(c, light);
}

/// Apply theme/fonts to the UI. Called from settings::apply on every change.
pub fn apply(ui: &MainWindow, shell: &Shell, c: &Cfg, accent_idx: i32) {
    apply_palette(ui, c, accent_idx);
    LAST.with(|l| {
        *l.borrow_mut() = Some(Applied {
            ui: ui.as_weak(),
            cfg: c.clone(),
            accent_idx,
        })
    });
    crate::auto_theme::arm(c);
    shell.set_panel_scale(c.width_scale.clamp(100, 140) as f32 / 100.0);
    crate::home_layout::relayout();
}

/// Wire UI callbacks owned by this module.
pub fn init(ui: &MainWindow, shell: &Shell) {
    let sh = shell.clone();
    ui.global::<Appearance>()
        .on_focus_input(move |on| sh.set_text_focus(on));
    let all = std::rc::Rc::new(win::system_fonts());
    let set = {
        let (w, all) = (ui.as_weak(), all.clone());
        move |q: &str| {
            let q = q.trim().to_lowercase();
            let v: Vec<slint::SharedString> = all
                .iter()
                .filter(|f| q.is_empty() || f.to_lowercase().contains(&q))
                .map(|f| f.as_str().into())
                .collect();
            if let Some(ui) = w.upgrade() {
                ui.global::<Appearance>()
                    .set_fonts(slint::ModelRc::new(slint::VecModel::from(v)));
            }
        }
    };
    set("");
    ui.global::<Appearance>()
        .on_filter_fonts(move |q| set(q.as_str()));
    crate::wallpaper::init(ui, shell);
}

fn reapply() -> Option<Cfg> {
    let (weak, cfg, accent) = LAST.with(|l| {
        l.borrow()
            .as_ref()
            .map(|a| (a.ui.clone(), a.cfg.clone(), a.accent_idx))
    })?;
    apply_palette(&weak.upgrade()?, &cfg, accent);
    Some(cfg)
}

/// Windows light/dark preference changed (WM_SETTINGCHANGE).
pub fn system_theme_changed() {
    reapply();
}

/// The clock crossed a switch time, jumped, or the location changed.
pub fn reschedule_auto_theme() {
    if let Some(cfg) = reapply() {
        crate::auto_theme::arm(&cfg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old(theme: i32, auto_theme: i32) -> Cfg {
        Cfg {
            theme,
            auto_theme,
            ..Default::default()
        }
        .migrate()
    }

    #[test]
    fn hex_parsing() {
        assert_eq!(parse_hex("#4cc2ff"), Some((0x4c, 0xc2, 0xff)));
        assert_eq!(parse_hex("  FFB454 "), Some((0xff, 0xb4, 0x54)));
        assert_eq!(parse_hex("#fff"), None);
        assert_eq!(parse_hex("#gg0000"), None);
        assert_eq!(parse_hex(""), None);
    }

    #[test]
    fn radius_is_the_themes_own_until_the_user_sets_one() {
        let mut c = Cfg {
            skin: W95,
            ..Default::default()
        };
        assert_eq!(resolved_radius(&c), 0);
        c.skin = NOTCH;
        assert_eq!(resolved_radius(&c), 20);
        c.radius = 100;
        assert_eq!(resolved_radius(&c), 40);
        c.radius = 0;
        assert_eq!(resolved_radius(&c), 0);
    }

    #[test]
    fn old_themes_map_to_the_ones_that_stayed() {
        assert_eq!((old(0, 0).skin, old(0, 0).scheme), (NOTCH, SCHEME_DARK));
        assert_eq!((old(1, 0).skin, old(1, 0).scheme), (NOTCH, SCHEME_LIGHT));
        assert_eq!((old(2, 0).skin, old(2, 0).scheme), (NOTCH, SCHEME_SYSTEM));
        for (was, now) in [
            (8, W95),
            (9, XP),
            (10, VISTA),
            (11, W7),
            (12, W8),
            (13, W10),
            (14, W11),
            (15, IOS26),
            (20, IOS6),
        ] {
            assert_eq!(old(was, 0).skin, now);
        }
        // removed looks
        for was in [3, 4, 5, 6, 7, 16, 17, 18, 19, 21, 22, 23, 24] {
            assert_eq!(old(was, 0).skin, NOTCH);
        }
        assert_eq!(
            (old(14, 1).scheme, old(14, 2).scheme),
            (SCHEME_SUN, SCHEME_FIXED)
        );
    }

    #[test]
    fn migration_leaves_new_files_alone() {
        let c = Cfg {
            skin: W7,
            scheme: SCHEME_LIGHT,
            radius: 12,
            theme: 23,
            ..Default::default()
        };
        assert_eq!(c.clone().migrate(), c);
    }

    #[test]
    fn text_is_readable_in_every_theme() {
        for skin in NOTCH..=IOS6 {
            for light in [false, true] {
                let p = palette(skin, light);
                assert!(contrast(p.ink, p.bg) >= 7.0, "ink {skin} {light}");
                for c in status(skin, light).into_iter().chain([p.accent]) {
                    assert!(
                        contrast(readable(c, p.ink, p.bg), p.bg) >= 4.5,
                        "status {skin} {light}"
                    );
                }
                let faint = mix(p.bg, p.ink, faint_alpha(p.ink, p.bg));
                assert!(
                    contrast(faint, p.bg) >= 4.5,
                    "faint {skin} {light} {}",
                    contrast(faint, p.bg)
                );
            }
        }
    }
}
