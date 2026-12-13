//! Appearance customization: theme palettes, display mode / placement geometry, fonts.
//! Raw choices live in the Slint `Appearance` global; this module turns them into `Theme` colours and shell geometry.
use std::cell::RefCell;

use serde::{Deserialize, Serialize};
use slint::{Color, ComponentHandle};

use crate::shell::Shell;
use crate::{win, Appearance, MainWindow, Theme};

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Cfg {
    pub theme: i32, // 0 dark, 1 light, 2 follow windows, 3 midnight, 4 graphite, 5 sakura, 6 terminal, 7 custom, 8 Windows 95/98, 9 XP, 10 Vista, 11 Windows 7, 12 Windows 8, 13 Windows 10, 14 Windows 11, 15 Liquid Glass
    pub accent_hex: String,
    pub custom_bg: String,
    pub custom_ink: String,
    pub mode: i32, // 0 edge line, 1 notch, 2 island, 3 hidden
    pub h_align: i32, // 0 left, 1 center, 2 right
    pub h_offset: i32,
    pub top_margin: i32,
    pub width_scale: i32, // percent
    pub closed_w: i32,
    pub anim: i32, // 0 spring, 1 smooth, 2 snappy, 3 none
    pub font: i32, // legacy index, used only when `font_name` is empty
    pub font_name: String,
    pub radius: i32, // px; -1 = not set yet (migrate from the old 3-step `corners`)
    pub inner_radius: i32,
    pub nav_title_mode: i32,
    pub anim_speed: i32, // percent
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg { theme: 0, accent_hex: String::new(), custom_bg: String::new(), custom_ink: String::new(), mode: 0, h_align: 1, h_offset: 0, top_margin: 0, width_scale: 100, closed_w: 200, anim: 0, font: 0, font_name: String::new(), radius: -1, inner_radius: 14, nav_title_mode: 0, anim_speed: 100 }
    }
}

/// Placement/size inputs the shell needs.
#[derive(Clone, Copy, PartialEq)]
pub struct Geo {
    pub mode: i32,
    pub h_align: i32,
    pub h_offset: i32,
    pub top_margin: i32,
    pub scale: f32,
    pub closed_w: f32,
}

impl Default for Geo {
    fn default() -> Self {
        Geo { mode: 0, h_align: 1, h_offset: 0, top_margin: 0, scale: 1.0, closed_w: 200.0 }
    }
}

impl Geo {
    pub fn from_cfg(c: &Cfg) -> Geo {
        Geo {
            mode: c.mode.clamp(0, 3),
            h_align: c.h_align.clamp(0, 2),
            h_offset: c.h_offset.clamp(-1000, 1000),
            top_margin: c.top_margin.clamp(0, 200),
            scale: c.width_scale.clamp(100, 140) as f32 / 100.0,
            closed_w: c.closed_w.clamp(120, 320) as f32,
        }
    }
    /// Window top offset in logical px (island floats 8px off the edge).
    pub fn top(&self) -> f32 {
        self.top_margin as f32 + if self.mode == 2 { 8.0 } else { 0.0 }
    }
    /// Closed island body size (notch/island), or None when only the edge line / nothing shows.
    pub fn closed_body(&self) -> Option<(f32, f32)> {
        match self.mode {
            1 => Some((self.closed_w, 32.0)),
            2 => Some((self.closed_w, 28.0)),
            _ => None,
        }
    }

    /// Now-playing body size, before the native window's transparent margins.
    pub fn now_playing_body(&self) -> (f32, f32) {
        let width = self.closed_body().map_or(240.0, |(w, _)| w + 120.0);
        (width, if self.mode == 2 { 38.0 } else { 40.0 })
    }
}

pub fn read(ui: &MainWindow) -> Cfg {
    let a = ui.global::<Appearance>();
    Cfg {
        theme: a.get_theme(),
        accent_hex: a.get_accent_hex().to_string(),
        custom_bg: a.get_custom_bg().to_string(),
        custom_ink: a.get_custom_ink().to_string(),
        mode: a.get_mode(),
        h_align: a.get_h_align(),
        h_offset: a.get_h_offset(),
        top_margin: a.get_top_margin(),
        width_scale: a.get_width_scale(),
        closed_w: a.get_closed_w(),
        anim: a.get_anim(),
        font: 0,
        font_name: a.get_font_name().to_string(),
        radius: a.get_radius(),
        inner_radius: a.get_inner_radius(),
        nav_title_mode: a.get_nav_title_mode(),
        anim_speed: a.get_anim_speed(),
    }
}

pub fn resolved_radius(c: &Cfg, corners: i32) -> i32 {
    if c.radius >= 0 { c.radius.clamp(0, 48) } else { era_corner(c.theme).unwrap_or([4, 24, 40][corners.clamp(0, 2) as usize]) }
}

pub fn push(ui: &MainWindow, c: &Cfg) {
    let a = ui.global::<Appearance>();
    a.set_theme(c.theme);
    a.set_accent_hex(c.accent_hex.clone().into());
    a.set_custom_bg(c.custom_bg.clone().into());
    a.set_custom_ink(c.custom_ink.clone().into());
    a.set_mode(c.mode);
    a.set_h_align(c.h_align);
    a.set_h_offset(c.h_offset);
    a.set_top_margin(c.top_margin);
    a.set_width_scale(c.width_scale.clamp(100, 140));
    a.set_closed_w(c.closed_w);
    a.set_anim(c.anim);
    a.set_font_name(font_of(c).into());
    a.set_radius(c.radius.clamp(-1, 48));
    a.set_inner_radius(c.inner_radius.clamp(2, 28));
    a.set_nav_title_mode(c.nav_title_mode.clamp(0, 1));
    a.set_anim_speed(c.anim_speed.clamp(50, 200));
}

type Rgb = (u8, u8, u8);

struct Palette {
    bg: Rgb,
    ink: Rgb,
    accent: Option<Rgb>,
    light: bool,
}

fn palette(theme: i32, c: &Cfg) -> Palette {
    let dark = Palette { bg: (0, 0, 0), ink: (255, 255, 255), accent: None, light: false };
    let light = Palette { bg: (0xf6, 0xf6, 0xf8), ink: (0x14, 0x15, 0x1a), accent: None, light: true };
    match theme {
        1 => light,
        2 => {
            if win::apps_use_light_theme() { light } else { dark }
        }
        3 => Palette { bg: (0x0b, 0x12, 0x30), ink: (0xe8, 0xec, 0xff), accent: Some((0x7a, 0xa2, 0xff)), light: false },
        4 => Palette { bg: (0x26, 0x28, 0x2c), ink: (0xf0, 0xf0, 0xf2), accent: Some((0xb8, 0xc0, 0xd0)), light: false },
        5 => Palette { bg: (0xfb, 0xe3, 0xec), ink: (0x3a, 0x1a, 0x28), accent: Some((0xe0, 0x51, 0x7f)), light: true },
        6 => Palette { bg: (0x03, 0x0d, 0x06), ink: (0x8a, 0xff, 0xa8), accent: Some((0x33, 0xff, 0x77)), light: false },
        7 => {
            // user-made theme: background + text colours (accent comes from the accent field)
            let bg = parse_hex(&c.custom_bg).unwrap_or((0x14, 0x16, 0x1c));
            let lum = bg.0 as f32 * 0.299 + bg.1 as f32 * 0.587 + bg.2 as f32 * 0.114;
            let ink = parse_hex(&c.custom_ink).unwrap_or(if lum > 140.0 { (0x14, 0x15, 0x1a) } else { (0xf2, 0xf2, 0xf4) });
            Palette { bg, ink, accent: None, light: lum > 140.0 }
        }
        // Timeline themes (see ui/skin.slint for the bevels, gradients and glass that go with them)
        8 => Palette { bg: (0xc0, 0xc0, 0xc0), ink: (0, 0, 0), accent: Some((0x00, 0x00, 0x80)), light: true },
        9 => Palette { bg: (0xec, 0xe9, 0xd8), ink: (0, 0, 0), accent: Some((0x31, 0x6a, 0xc5)), light: true },
        10 => Palette { bg: (0x10, 0x1a, 0x24), ink: (0xff, 0xff, 0xff), accent: Some((0x3c, 0xa8, 0xf0)), light: false },
        11 => Palette { bg: (0xf5, 0xf8, 0xfc), ink: (0x1e, 0x1e, 0x1e), accent: Some((0x33, 0x99, 0xff)), light: true },
        12 => Palette { bg: (0x1d, 0x0f, 0x3c), ink: (0xff, 0xff, 0xff), accent: Some((0x00, 0xab, 0xa9)), light: false },
        13 => Palette { bg: (0x1f, 0x1f, 0x1f), ink: (0xff, 0xff, 0xff), accent: Some((0x00, 0x78, 0xd7)), light: false },
        // Windows 11 dark: Mica #202020, the dark-mode accent (light blue, dark text on it)
        14 => Palette { bg: (0x20, 0x20, 0x20), ink: (0xff, 0xff, 0xff), accent: Some((0x60, 0xcd, 0xff)), light: false },
        // Liquid Glass (macOS 26 dark): window background and the 2025 system blue
        15 => Palette { bg: (0x1c, 0x1c, 0x1e), ink: (0xff, 0xff, 0xff), accent: Some((0x00, 0x91, 0xff)), light: false },
        _ => dark,
    }
}

/// Era skin drawn by ui/skin.slint: 0 flat, 1 Classic (95/98), 2 Luna (XP), 3 Aero (Vista).
fn skin_of(theme: i32) -> i32 {
    match theme {
        8 => 1,
        9 => 2,
        10 => 3,
        11 => 4,
        12 => 5,
        13 => 6,
        14 => 7,
        15 => 8,
        _ => 0,
    }
}

/// An era theme brings its own typeface unless the user picked a font other than the default.
/// (body, light/display) candidates, first installed one wins.
fn era_font(theme: i32) -> Option<(String, String)> {
    let (body, light): (&[&str], &[&str]) = match theme {
        8 => (&["Microsoft Sans Serif"], &["Microsoft Sans Serif"]),
        9 => (&["Tahoma"], &["Trebuchet MS"]),
        10 | 11 | 12 => (&["Segoe UI"], &["Segoe UI Light"]),
        13 => (&["Segoe UI"], &["Segoe UI Semilight"]),
        14 => (&["Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI"], &["Segoe UI Variable Display", "Segoe UI Variable", "Segoe UI Light"]),
        // Apple's SF Pro when installed, else Inter (the closest grotesque), else Segoe UI Variable
        15 => (&["SF Pro Text", "SF Pro", "Inter", "Segoe UI Variable Text", "Segoe UI"], &["SF Pro Display", "SF Pro", "Inter", "Segoe UI Variable Display", "Segoe UI"]),
        _ => return None,
    };
    let pick = |c: &[&str]| -> String {
        INSTALLED.with(|f| {
            let f = f.get_or_init(win::system_fonts);
            c.iter().find(|n| f.iter().any(|x| x.eq_ignore_ascii_case(n))).unwrap_or(&c[c.len() - 1]).to_string()
        })
    };
    Some((pick(body), pick(light)))
}

thread_local! {
    static INSTALLED: std::cell::OnceCell<Vec<String>> = const { std::cell::OnceCell::new() };
}

/// An era theme brings its own window corner radius.
fn era_corner(theme: i32) -> Option<i32> {
    match theme {
        8 => Some(0),
        9 => Some(8),
        10 | 11 | 14 => Some(8),
        12 | 13 => Some(0),
        15 => Some(28),   // concentric: 28 window, 14 page margin, 14 tiles
        _ => None,
    }
}

const ACCENTS: [Rgb; 5] = [(0x4c, 0xc2, 0xff), (0x7e, 0xe0, 0xa6), (0xff, 0xb4, 0x54), (0xff, 0x7a, 0xa8), (0xa9, 0x9b, 0xff)];
const FONTS: [&str; 5] = ["Segoe UI", "Segoe UI Variable", "Arial", "Consolas", "Georgia"];

fn font_of(c: &Cfg) -> String {
    if c.font_name.is_empty() { FONTS[c.font.clamp(0, 4) as usize].to_string() } else { c.font_name.clone() }
}

fn parse_hex(s: &str) -> Option<Rgb> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn ink(p: &Palette, alpha: f32) -> Color {
    Color::from_argb_u8((alpha * 255.0).round() as u8, p.ink.0, p.ink.1, p.ink.2)
}

struct Applied {
    ui: slint::Weak<MainWindow>,
    cfg: Cfg,
    accent_idx: i32,
}

thread_local! {
    static LAST: RefCell<Option<Applied>> = RefCell::new(None);
}

fn apply_palette(ui: &MainWindow, c: &Cfg, accent_idx: i32) {
    let p = palette(c.theme, c);
    let t = ui.global::<Theme>();
    t.set_island_bg(Color::from_rgb_u8(p.bg.0, p.bg.1, p.bg.2));
    t.set_text(ink(&p, 1.0));
    t.set_dim(ink(&p, if p.light { 0.78 } else { 0.72 }));
    t.set_faint(ink(&p, if p.light { 0.6 } else { 0.5 }));
    t.set_tile(ink(&p, if p.light { 0.08 } else { 0.10 }));
    t.set_tile_border(ink(&p, if p.light { 0.10 } else { 0.08 }));
    let acc = parse_hex(&c.accent_hex).or(if accent_idx == 0 { p.accent } else { None }).unwrap_or(ACCENTS[accent_idx.clamp(0, 4) as usize]);
    t.set_accent(Color::from_rgb_u8(acc.0, acc.1, acc.2));
    // On light surfaces the bright accent / status colours are unreadable as text: mix them towards the ink.
    let adj = |c: Rgb, k: f32| -> Color {
        if !p.light { return Color::from_rgb_u8(c.0, c.1, c.2); }
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * k).round() as u8;
        Color::from_rgb_u8(m(c.0, p.ink.0), m(c.1, p.ink.1), m(c.2, p.ink.2))
    };
    t.set_accent_text(adj(acc, 0.5));
    t.set_green(adj((0x7e, 0xe0, 0xa6), 0.55));
    t.set_amber(adj((0xff, 0xb4, 0x54), 0.55));
    t.set_pink(adj((0xff, 0x7a, 0xa8), 0.5));
    // system status colours of the era
    let status: Option<[Rgb; 3]> = match c.theme {
        14 => Some([(0x6c, 0xcb, 0x5f), (0xfc, 0xe1, 0x00), (0xff, 0x99, 0xa4)]),   // Windows 11 dark: success, caution, critical
        15 => Some([(0x30, 0xd1, 0x58), (0xff, 0x92, 0x30), (0xff, 0x42, 0x45)]),   // Apple 2025 dark: green, orange, red
        _ => None,
    };
    if let Some([g, a, k]) = status {
        t.set_green(adj(g, 0.55));
        t.set_amber(adj(a, 0.55));
        t.set_pink(adj(k, 0.5));
    }
    let lum = acc.0 as f32 * 0.299 + acc.1 as f32 * 0.587 + acc.2 as f32 * 0.114;
    t.set_on_accent(if lum > 150.0 { Color::from_rgb_u8(0x08, 0x12, 0x1c) } else { Color::from_rgb_u8(255, 255, 255) });
    t.set_skin(skin_of(c.theme));
    t.set_corner(resolved_radius(c, ui.global::<crate::Settings>().get_corners()) as f32);
    let f = font_of(c);
    match era_font(c.theme) {
        Some((body, light)) if f == "Segoe UI" => {
            t.set_font_light(light.as_str().into());
            t.set_font_family(body.as_str().into());
        }
        _ => {
            t.set_font_light(if f == "Segoe UI" { "Segoe UI Light".to_string() } else { f.clone() }.into());
            t.set_font_family(f.into());
        }
    }
}

/// Apply theme/fonts to the UI and geometry to the shell. Called from settings::apply on every change.
pub fn apply(ui: &MainWindow, shell: &Shell, c: &Cfg, accent_idx: i32) {
    apply_palette(ui, c, accent_idx);
    LAST.with(|l| *l.borrow_mut() = Some(Applied { ui: ui.as_weak(), cfg: c.clone(), accent_idx }));
    shell.set_geo(Geo::from_cfg(c));
    crate::home_layout::relayout();
}

/// Wire UI callbacks owned by this module.
pub fn init(ui: &MainWindow, shell: &Shell) {
    let sh = shell.clone();
    ui.global::<Appearance>().on_focus_input(move |on| sh.set_text_focus(on));
    let all = std::rc::Rc::new(win::system_fonts());
    let set = {
        let (w, all) = (ui.as_weak(), all.clone());
        move |q: &str| {
            let q = q.trim().to_lowercase();
            let v: Vec<slint::SharedString> = all.iter().filter(|f| q.is_empty() || f.to_lowercase().contains(&q)).map(|f| f.as_str().into()).collect();
            if let Some(ui) = w.upgrade() {
                ui.global::<Appearance>().set_fonts(slint::ModelRc::new(slint::VecModel::from(v)));
            }
        }
    };
    set("");
    ui.global::<Appearance>().on_filter_fonts(move |q| set(q.as_str()));
}

/// Windows light/dark preference changed (WM_SETTINGCHANGE "ImmersiveColorSet").
pub fn system_theme_changed() {
    LAST.with(|l| {
        if let Some(a) = l.borrow().as_ref() {
            if a.cfg.theme == 2 {
                if let Some(ui) = a.ui.upgrade() {
                    apply_palette(&ui, &a.cfg, a.accent_idx);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_parsing() {
        assert_eq!(parse_hex("#4cc2ff"), Some((0x4c, 0xc2, 0xff)));
        assert_eq!(parse_hex("  FFB454 "), Some((0xff, 0xb4, 0x54)));
        assert_eq!(parse_hex("#fff"), None);
        assert_eq!(parse_hex("#gg0000"), None);
        assert_eq!(parse_hex(""), None);
    }

    #[test]
    fn radius_uses_slider_or_old_corner_steps() {
        let mut c = Cfg::default();
        assert_eq!(resolved_radius(&c, 0), 4);
        assert_eq!(resolved_radius(&c, 1), 24);
        assert_eq!(resolved_radius(&c, 2), 40);
        assert_eq!(resolved_radius(&c, 99), 40);
        c.radius = 100;
        assert_eq!(resolved_radius(&c, 1), 48);
        c.radius = 0;
        assert_eq!(resolved_radius(&c, 1), 0);
    }

    #[test]
    fn font_falls_back_to_legacy_index() {
        let mut c = Cfg::default();
        assert_eq!(font_of(&c), "Segoe UI");
        c.font = 3;
        assert_eq!(font_of(&c), "Consolas");
        c.font = 40;
        assert_eq!(font_of(&c), "Georgia");
        c.font_name = "Cascadia Code".into();
        assert_eq!(font_of(&c), "Cascadia Code");
    }
}
