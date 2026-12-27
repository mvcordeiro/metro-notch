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
    pub theme: i32, // 0 dark, 1 light, 2 follow windows, 3 midnight, 4 graphite, 5 sakura, 6 terminal, 7 custom, 8 Windows 95/98, 9 XP, 10 Vista, 11 Windows 7, 12 Windows 8, 13 Windows 10, 14 Windows 11, 15 Liquid Glass / Spatial, 16 Nothing OS, 17 macOS Aqua, 18 Chameleon, 19 Y2K Chrome, 20 iOS 6 Skeuo, 21 Frutiger Metro, 22 Catppuccin Mocha, 23 Tokyo Night
    pub auto_theme: i32,
    pub auto_sync_windows: bool,
    pub auto_sync_notch: bool,
    pub auto_light_min: i32,
    pub auto_dark_min: i32,
    pub accent_hex: String,
    pub custom_bg: String,
    pub custom_ink: String,
    pub mode: i32,    // 0 edge line, 1 notch, 2 island, 3 hidden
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
        Cfg {
            theme: 0,
            auto_theme: 0,
            auto_sync_windows: false,
            auto_sync_notch: true,
            auto_light_min: 420,
            auto_dark_min: 1140,
            accent_hex: String::new(),
            custom_bg: String::new(),
            custom_ink: String::new(),
            mode: 0,
            h_align: 1,
            h_offset: 0,
            top_margin: 0,
            width_scale: 100,
            closed_w: 200,
            anim: 0,
            font: 0,
            font_name: String::new(),
            radius: -1,
            inner_radius: 14,
            nav_title_mode: 0,
            anim_speed: 100,
        }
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
        Geo {
            mode: 0,
            h_align: 1,
            h_offset: 0,
            top_margin: 0,
            scale: 1.0,
            closed_w: 200.0,
        }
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
        auto_theme: a.get_auto_theme(),
        auto_sync_windows: a.get_auto_sync_windows(),
        auto_sync_notch: a.get_auto_sync_notch(),
        auto_light_min: a.get_auto_light_min(),
        auto_dark_min: a.get_auto_dark_min(),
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
    if c.radius >= 0 {
        c.radius.clamp(0, 48)
    } else {
        era_corner(c.theme).unwrap_or([4, 24, 40][corners.clamp(0, 2) as usize])
    }
}

pub fn push(ui: &MainWindow, c: &Cfg) {
    let a = ui.global::<Appearance>();
    a.set_theme(c.theme);
    a.set_auto_theme(c.auto_theme.clamp(0, 2));
    a.set_auto_sync_windows(c.auto_sync_windows);
    a.set_auto_sync_notch(c.auto_sync_notch);
    a.set_auto_light_min(c.auto_light_min.clamp(0, 1439));
    a.set_auto_dark_min(c.auto_dark_min.clamp(0, 1439));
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

fn palette(theme: i32, c: &Cfg, want_light: Option<bool>) -> Palette {
    let dark = Palette {
        bg: (0, 0, 0),
        ink: (255, 255, 255),
        accent: None,
        light: false,
    };
    let light = Palette {
        bg: (0xf4, 0xf5, 0xf8),
        ink: (0x14, 0x15, 0x1a),
        accent: None,
        light: true,
    };
    let base = match theme {
        1 => light,
        2 => {
            if want_light.unwrap_or_else(win::apps_use_light_theme) {
                light
            } else {
                dark
            }
        }
        3 => Palette {
            bg: (0x0b, 0x12, 0x30),
            ink: (0xe8, 0xec, 0xff),
            accent: Some((0x7a, 0xa2, 0xff)),
            light: false,
        },
        4 => Palette {
            bg: (0x26, 0x28, 0x2c),
            ink: (0xf0, 0xf0, 0xf2),
            accent: Some((0xb8, 0xc0, 0xd0)),
            light: false,
        },
        5 => Palette {
            bg: (0xfb, 0xe3, 0xec),
            ink: (0x3a, 0x1a, 0x28),
            accent: Some((0xe0, 0x51, 0x7f)),
            light: true,
        },
        6 => Palette {
            bg: (0x03, 0x0d, 0x06),
            ink: (0x8a, 0xff, 0xa8),
            accent: Some((0x33, 0xff, 0x77)),
            light: false,
        },
        7 => {
            // user-made theme: background + text colours (accent comes from the accent field)
            let bg = parse_hex(&c.custom_bg).unwrap_or((0x14, 0x16, 0x1c));
            let lum = bg.0 as f32 * 0.299 + bg.1 as f32 * 0.587 + bg.2 as f32 * 0.114;
            let ink = parse_hex(&c.custom_ink).unwrap_or(if lum > 140.0 {
                (0x14, 0x15, 0x1a)
            } else {
                (0xf2, 0xf2, 0xf4)
            });
            Palette {
                bg,
                ink,
                accent: None,
                light: lum > 140.0,
            }
        }
        // Timeline themes (see ui/skin.slint for the bevels, gradients and glass that go with them)
        8 => Palette {
            bg: (0xc0, 0xc0, 0xc0),
            ink: (0, 0, 0),
            accent: Some((0x00, 0x00, 0x80)),
            light: true,
        },
        9 => Palette {
            bg: (0xec, 0xe9, 0xd8),
            ink: (0, 0, 0),
            accent: Some((0x31, 0x6a, 0xc5)),
            light: true,
        },
        10 => Palette {
            bg: (0x10, 0x1a, 0x24),
            ink: (0xff, 0xff, 0xff),
            accent: Some((0x3c, 0xa8, 0xf0)),
            light: false,
        },
        11 => Palette {
            bg: (0xf5, 0xf8, 0xfc),
            ink: (0x1e, 0x1e, 0x1e),
            accent: Some((0x33, 0x99, 0xff)),
            light: true,
        },
        12 => Palette {
            bg: (0x1d, 0x0f, 0x3c),
            ink: (0xff, 0xff, 0xff),
            accent: Some((0x00, 0xab, 0xa9)),
            light: false,
        },
        13 => Palette {
            bg: (0x1f, 0x1f, 0x1f),
            ink: (0xff, 0xff, 0xff),
            accent: Some((0x00, 0x78, 0xd7)),
            light: false,
        },
        // Windows 11 dark: Mica #202020, the dark-mode accent (light blue, dark text on it)
        14 => Palette {
            bg: (0x20, 0x20, 0x20),
            ink: (0xff, 0xff, 0xff),
            accent: Some((0x60, 0xcd, 0xff)),
            light: false,
        },
        // Liquid Glass / Spatial (macOS 26 / VisionOS): translucent layered dark glass with specular refraction
        15 => Palette {
            bg: (0x1a, 0x1c, 0x22),
            ink: (0xff, 0xff, 0xff),
            accent: Some((0x0a, 0x96, 0xff)),
            light: false,
        },
        // 16 Nothing OS: pure OLED black, stark white, iconic Nothing red #D71921
        16 => Palette {
            bg: (0x00, 0x00, 0x00),
            ink: (0xff, 0xff, 0xff),
            accent: Some((0xd7, 0x19, 0x21)),
            light: false,
        },
        // 17 macOS Aqua: brushed aluminum silver-grey, deep charcoal ink, gel Aqua blue
        17 => Palette {
            bg: (0xdc, 0xe1, 0xe8),
            ink: (0x12, 0x16, 0x1e),
            accent: Some((0x1b, 0x76, 0xf2)),
            light: true,
        },
        // 18 Chameleon: live OKLCH palette extracted from album art or Windows wallpaper
        18 => {
            let ch = crate::chameleon::current_palette();
            Palette {
                bg: ch.bg,
                ink: ch.ink,
                accent: Some(ch.accent),
                light: ch.light,
            }
        }
        // 19 Y2K Chrome: specular metallic silver, crisp dark ink, electric cyan
        19 => Palette {
            bg: (0xc6, 0xd0, 0xdd),
            ink: (0x0c, 0x14, 0x1f),
            accent: Some((0x00, 0xc8, 0xff)),
            light: true,
        },
        // 20 iOS 6 Skeuomorphism: dark linen slate, bright white ink, glossy steel blue
        20 => Palette {
            bg: (0x21, 0x24, 0x2a),
            ink: (0xf6, 0xf8, 0xfc),
            accent: Some((0x38, 0x89, 0xf2)),
            light: false,
        },
        // 21 Frutiger Metro: vibrant dark cobalt-teal base, saturated glossy cyan
        21 => Palette {
            bg: (0x0c, 0x22, 0x33),
            ink: (0xff, 0xff, 0xff),
            accent: Some((0x00, 0xd8, 0xeb)),
            light: false,
        },
        // 22 Catppuccin Mocha: authentic Base #1E1E2E, Text #CDD6F4, Mauve #CBA6F7
        22 => Palette {
            bg: (0x1e, 0x1e, 0x2e),
            ink: (0xcd, 0xd6, 0xf4),
            accent: Some((0xcb, 0xa6, 0xf7)),
            light: false,
        },
        // 23 Tokyo Night: authentic Night #1A1B26, Text #C0CAF5, Blue #7AA2F7
        23 => Palette {
            bg: (0x1a, 0x1b, 0x26),
            ink: (0xc0, 0xca, 0xf5),
            accent: Some((0x7a, 0xa2, 0xf7)),
            light: false,
        },
        24 => Palette {
            bg: (221, 243, 249),
            ink: (18, 49, 59),
            accent: Some((16, 113, 152)),
            light: true,
        },
        _ => dark,
    };
    let Some(system_light) = want_light else {
        return base;
    };
    if theme == 7 {
        return base;
    }
    if base.light == system_light {
        return base;
    }
    let (bg, ink, accent) = match (theme, system_light) {
        (3, true) => ((236, 242, 255), (22, 34, 74), (48, 88, 195)),
        (4, true) => ((239, 240, 242), (39, 42, 48), (79, 91, 115)),
        (5, false) => ((49, 24, 37), (255, 226, 238), (255, 128, 176)),
        (6, true) => ((233, 249, 237), (19, 53, 33), (18, 118, 65)),
        (8, false) => ((40, 40, 44), (241, 241, 240), (119, 151, 255)),
        (9, false) => ((27, 41, 59), (240, 245, 255), (95, 151, 242)),
        (10, true) => ((223, 242, 252), (18, 42, 62), (19, 111, 180)),
        (11, false) => ((21, 35, 58), (232, 243, 255), (98, 174, 255)),
        (12, true) => ((239, 230, 255), (34, 22, 63), (0, 117, 113)),
        (13 | 14, true) => ((243, 243, 243), (27, 27, 27), (0, 95, 184)),
        (15, true) => ((224, 234, 249), (26, 38, 65), (23, 102, 196)),
        (16, true) => ((243, 241, 236), (22, 21, 20), (195, 16, 30)),
        (17, false) => ((30, 38, 52), (239, 247, 255), (90, 172, 255)),
        (18, _) => {
            let mix = |a: u8, b: u8| ((u16::from(a) + 4 * u16::from(b)) / 5) as u8;
            let target = if system_light { 246 } else { 24 };
            let bg = (
                mix(base.bg.0, target),
                mix(base.bg.1, target),
                mix(base.bg.2, target),
            );
            let ink = if system_light {
                (25, 26, 31)
            } else {
                (242, 246, 255)
            };
            let accent = base.accent.map(|a| {
                if system_light {
                    // Darken bright dark-mode accents so they keep contrast on light surfaces.
                    let d = |c: u8, k: u8| ((u16::from(c) * 3 + u16::from(k) * 2) / 5) as u8;
                    (d(a.0, ink.0), d(a.1, ink.1), d(a.2, ink.2))
                } else {
                    a
                }
            });
            return Palette {
                bg,
                ink,
                accent,
                light: system_light,
            };
        }
        (19, false) => ((27, 37, 51), (236, 245, 255), (0, 208, 255)),
        (20, true) => ((223, 231, 243), (28, 43, 64), (24, 96, 195)),
        (21, true) => ((222, 247, 247), (9, 45, 66), (0, 111, 138)),
        (22, true) => ((239, 241, 245), (76, 79, 105), (136, 57, 239)),
        (24, false) => ((18, 48, 60), (222, 250, 245), (97, 222, 210)),
        (23, true) => ((225, 226, 231), (52, 59, 88), (46, 85, 174)),
        _ => {
            return if system_light {
                palette(1, c, None)
            } else {
                palette(0, c, None)
            }
        }
    };
    Palette {
        bg,
        ink,
        accent: Some(accent),
        light: system_light,
    }
}

/// Era / aesthetic skin drawn by ui/skin.slint:
/// 0 flat, 1 Classic (95/98), 2 Luna (XP), 3 Aero (Vista), 4 Aero 7 (Win 7), 5 Metro (Win 8),
/// 6 Windows 10, 7 Windows 11, 8 Liquid Glass / Spatial, 9 Nothing OS, 10 macOS Aqua,
/// 11 Chameleon, 12 Y2K Chrome, 13 iOS 6 Skeuo, 14 Frutiger Metro, 15 Catppuccin Mocha, 16 Tokyo Night.
fn skin_of(theme: i32) -> i32 {
    match theme {
        8 => 1,
        9 => 2,
        10 | 24 => 3,
        11 => 4,
        12 => 5,
        13 => 6,
        14 => 7,
        15 => 8,
        16 => 9,
        17 => 10,
        18 => 11,
        19 => 12,
        20 => 13,
        21 => 14,
        22 => 15,
        23 => 16,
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
        14 => (
            &["Segoe UI Variable Text", "Segoe UI Variable", "Segoe UI"],
            &[
                "Segoe UI Variable Display",
                "Segoe UI Variable",
                "Segoe UI Light",
            ],
        ),
        // Apple's SF Pro when installed, else Inter (the closest grotesque), else Segoe UI Variable
        15 => (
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
        // Nothing OS: clean geometric sans for body + crisp monospace / dot-matrix feel for display numbers
        16 => (
            &["Inter", "Segoe UI Variable Text", "Segoe UI"],
            &["Cascadia Mono", "Consolas", "Courier New"],
        ),
        // macOS Aqua: Lucida Grande / Segoe UI clean humanist sans
        17 => (
            &["Lucida Grande", "Lucida Sans Unicode", "Segoe UI"],
            &["Lucida Grande", "Segoe UI Semilight", "Segoe UI"],
        ),
        // Chameleon: modern variable sans
        18 => (
            &["Segoe UI Variable Text", "Inter", "Segoe UI"],
            &["Segoe UI Variable Display", "Inter", "Segoe UI Light"],
        ),
        // Y2K Chrome: sharp tech sans
        19 => (
            &["Verdana", "Tahoma", "Segoe UI"],
            &["Eurostile", "Trebuchet MS", "Segoe UI"],
        ),
        // iOS 6: Helvetica Neue / Arial clean skeuo sans
        20 => (
            &["Helvetica Neue", "Arial", "Segoe UI"],
            &["Helvetica Neue", "Arial", "Segoe UI"],
        ),
        // Frutiger Metro: crisp clean humanist sans
        21 => (
            &["Segoe UI", "Calibri", "Arial"],
            &["Segoe UI Light", "Segoe UI"],
        ),
        // Catppuccin Mocha & Tokyo Night: crisp developer typography
        22 | 23 => (
            &["Inter", "Segoe UI Variable Text", "Segoe UI"],
            &["JetBrains Mono", "Cascadia Code", "Consolas"],
        ),
        _ => return None,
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
        15 => Some(28), // Liquid Glass / Spatial: concentric 28 window, 14 tiles
        16 => Some(18), // Nothing OS: clean minimal geometry
        17 => Some(12), // macOS Aqua: rounded window frame
        18 => Some(22), // Chameleon: modern adaptive curve
        19 => Some(6),  // Y2K Chrome: chamfered tech corner
        20 => Some(10), // iOS 6 Skeuomorphism: classic Apple corner
        21 => Some(12), // Frutiger Metro: clean vector curve
        22 => Some(16), // Catppuccin Mocha: soft cozy radius
        23 => Some(12), // Tokyo Night: crisp developer card radius
        _ => None,
    }
}

const ACCENTS: [Rgb; 5] = [
    (0x4c, 0xc2, 0xff),
    (0x7e, 0xe0, 0xa6),
    (0xff, 0xb4, 0x54),
    (0xff, 0x7a, 0xa8),
    (0xa9, 0x9b, 0xff),
];
const FONTS: [&str; 5] = [
    "Segoe UI",
    "Segoe UI Variable",
    "Arial",
    "Consolas",
    "Georgia",
];

fn font_of(c: &Cfg) -> String {
    if c.font_name.is_empty() {
        FONTS[c.font.clamp(0, 4) as usize].to_string()
    } else {
        c.font_name.clone()
    }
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
    let want_light = if c.auto_sync_notch {
        crate::auto_theme::mode(c).map(|(light, _)| light)
    } else {
        None
    };
    let p = palette(c.theme, c, want_light);
    let t = ui.global::<Theme>();
    t.set_light_mode(p.light);
    t.set_island_bg(Color::from_rgb_u8(p.bg.0, p.bg.1, p.bg.2));
    t.set_text(ink(&p, 1.0));
    t.set_dim(ink(&p, if p.light { 0.78 } else { 0.72 }));
    t.set_faint(ink(&p, if p.light { 0.6 } else { 0.5 }));
    t.set_tile(if p.light {
        Color::from_argb_u8(224, 255, 255, 255)
    } else {
        ink(&p, 0.10)
    });
    t.set_tile_border(ink(&p, if p.light { 0.09 } else { 0.08 }));
    let acc = parse_hex(&c.accent_hex)
        .or(if accent_idx == 0 { p.accent } else { None })
        .unwrap_or(ACCENTS[accent_idx.clamp(0, 4) as usize]);
    t.set_accent(Color::from_rgb_u8(acc.0, acc.1, acc.2));
    // On light surfaces the bright accent / status colours are unreadable as text: mix them towards the ink.
    let adj = |c: Rgb, k: f32| -> Color {
        if !p.light {
            return Color::from_rgb_u8(c.0, c.1, c.2);
        }
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * k).round() as u8;
        Color::from_rgb_u8(m(c.0, p.ink.0), m(c.1, p.ink.1), m(c.2, p.ink.2))
    };
    t.set_accent_text(adj(acc, 0.5));
    t.set_green(adj((0x7e, 0xe0, 0xa6), 0.55));
    t.set_amber(adj((0xff, 0xb4, 0x54), 0.55));
    t.set_pink(adj((0xff, 0x7a, 0xa8), 0.5));
    // system status colours of the era / palette
    let status: Option<[Rgb; 3]> = match c.theme {
        14 => Some([(0x6c, 0xcb, 0x5f), (0xfc, 0xe1, 0x00), (0xff, 0x99, 0xa4)]), // Windows 11 dark: success, caution, critical
        15 => Some([(0x30, 0xd1, 0x58), (0xff, 0x92, 0x30), (0xff, 0x42, 0x45)]), // Liquid Glass / Spatial
        16 => Some([(0x4d, 0xe8, 0x8a), (0xff, 0xc2, 0x47), (0xd7, 0x19, 0x21)]), // Nothing OS
        17 => Some([(0x2c, 0xb8, 0x4e), (0xe6, 0x9c, 0x14), (0xe0, 0x3b, 0x42)]), // macOS Aqua
        18 => {
            let ch = crate::chameleon::current_palette();
            Some([ch.green, ch.amber, ch.pink])
        }
        19 => Some([(0x00, 0xb8, 0x84), (0xff, 0x9d, 0x00), (0xff, 0x2d, 0x78)]), // Y2K Chrome
        20 => Some([(0x55, 0xc9, 0x62), (0xf5, 0xb8, 0x41), (0xe8, 0x4d, 0x55)]), // iOS 6
        21 => Some([(0x65, 0xe6, 0x37), (0xff, 0xbc, 0x2b), (0xff, 0x3d, 0x8b)]), // Frutiger Metro
        22 => Some([(0xa6, 0xe3, 0xa1), (0xf9, 0xe2, 0xaf), (0xf3, 0x8b, 0xa8)]), // Catppuccin Mocha
        23 => Some([(0x9e, 0xce, 0x6a), (0xe0, 0xaf, 0x68), (0xf7, 0x76, 0x8e)]), // Tokyo Night
        _ => None,
    };
    if let Some([g, a, k]) = status {
        t.set_green(adj(g, 0.55));
        t.set_amber(adj(a, 0.55));
        t.set_pink(adj(k, 0.5));
    }
    if c.theme == 18 && want_light.is_none() && c.accent_hex.trim().is_empty() && accent_idx == 0 {
        let ch = crate::chameleon::current_palette();
        t.set_accent_text(Color::from_rgb_u8(
            ch.accent_text.0,
            ch.accent_text.1,
            ch.accent_text.2,
        ));
    }
    let lum = acc.0 as f32 * 0.299 + acc.1 as f32 * 0.587 + acc.2 as f32 * 0.114;
    t.set_on_accent(if lum > 150.0 {
        Color::from_rgb_u8(0x08, 0x12, 0x1c)
    } else {
        Color::from_rgb_u8(255, 255, 255)
    });
    t.set_skin(skin_of(c.theme));
    t.set_corner(resolved_radius(c, ui.global::<crate::Settings>().get_corners()) as f32);
    let f = font_of(c);
    match era_font(c.theme) {
        Some((body, light)) if f == "Segoe UI" => {
            t.set_font_light(light.as_str().into());
            t.set_font_family(body.as_str().into());
        }
        _ => {
            t.set_font_light(
                if f == "Segoe UI" {
                    "Segoe UI Light".to_string()
                } else {
                    f.clone()
                }
                .into(),
            );
            t.set_font_family(f.into());
        }
    }
}

/// Apply theme/fonts to the UI and geometry to the shell. Called from settings::apply on every change.
pub fn apply(ui: &MainWindow, shell: &Shell, c: &Cfg, accent_idx: i32) {
    if c.theme == 18 {
        crate::chameleon::refresh_wallpaper();
    }
    apply_palette(ui, c, accent_idx);
    LAST.with(|l| {
        *l.borrow_mut() = Some(Applied {
            ui: ui.as_weak(),
            cfg: c.clone(),
            accent_idx,
        })
    });
    crate::auto_theme::arm(c);
    shell.set_geo(Geo::from_cfg(c));
    crate::home_layout::relayout();
    crate::scene::sync(ui);
}

/// Re-apply the live Chameleon palette when album art or wallpaper changes.
pub fn refresh_chameleon() {
    LAST.with(|l| {
        if let Some(a) = l.borrow().as_ref() {
            if a.cfg.theme == 18 {
                if let Some(ui) = a.ui.upgrade() {
                    apply_palette(&ui, &a.cfg, a.accent_idx);
                }
            }
        }
    });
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
}

/// Windows light/dark preference or wallpaper changed (WM_SETTINGCHANGE).
pub fn system_theme_changed() {
    LAST.with(|l| {
        if let Some(a) = l.borrow().as_ref() {
            if a.cfg.theme == 2 || a.cfg.auto_sync_notch && a.cfg.auto_theme != 0 {
                if let Some(ui) = a.ui.upgrade() {
                    apply_palette(&ui, &a.cfg, a.accent_idx);
                }
            }
            if a.cfg.theme == 18 {
                crate::chameleon::refresh_wallpaper();
            }
        }
    });
}

pub fn reschedule_auto_theme() {
    let applied = LAST.with(|last| {
        last.borrow()
            .as_ref()
            .map(|a| (a.ui.clone(), a.cfg.clone(), a.accent_idx))
    });
    if let Some((weak, cfg, accent)) = applied {
        if cfg.auto_sync_notch && cfg.auto_theme != 0 {
            if let Some(ui) = weak.upgrade() {
                apply_palette(&ui, &cfg, accent);
            }
        }
        crate::auto_theme::arm(&cfg);
    }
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
