//! Persistent settings (%APPDATA%\Notch\settings.toml) wired to the Slint `Settings` / `Theme` / `Nav` globals.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use slint::ComponentHandle;

use crate::shell::{Cfg, Shell};
use crate::{win, MainWindow, Nav, Settings, Theme};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    pub open_on_hover: bool,
    pub launch_at_startup: bool,
    pub hover_delay: i32,
    pub close_after: i32,
    pub accent: i32,
    pub corners: i32,
    pub motion: i32,
    pub language: i32,
    pub pages: [bool; 7],
    pub onboarded: bool,
    pub appearance: crate::appearance::Cfg,
    pub extras: crate::hud::Cfg,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            open_on_hover: true,
            launch_at_startup: false,
            hover_delay: 1,
            close_after: 0,
            accent: 0,
            corners: 1,
            motion: 0,
            language: default_language(),
            pages: [true; 7],
            onboarded: false,
            appearance: Default::default(),
            extras: Default::default(),
        }
    }
}

/// Directory for all app data. Created on demand.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("NOTCH_DATA_DIR")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let d = base.join("Notch");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn default_language() -> i32 {
    if win::user_locale_is_portuguese() {
        1
    } else {
        0
    }
}

fn path() -> PathBuf {
    data_dir().join("settings.toml")
}

fn parse(s: &str) -> Config {
    toml::from_str(s).unwrap_or_default()
}

fn load() -> Config {
    std::fs::read_to_string(path())
        .map(|s| parse(&s))
        .unwrap_or_default()
}

fn save(c: &Config) {
    if let Ok(s) = toml::to_string_pretty(c) {
        let _ = std::fs::write(path(), s);
    }
}

static PT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// True when the UI language is Portuguese (Brazil).
pub static ONBOARDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn is_pt() -> bool {
    PT.load(std::sync::atomic::Ordering::Relaxed)
}
/// Pick the string for the current language.
pub fn t<'a>(en: &'a str, pt: &'a str) -> &'a str {
    if is_pt() {
        pt
    } else {
        en
    }
}

fn push_to_ui(ui: &MainWindow, c: &Config) {
    let s = ui.global::<Settings>();
    s.set_open_on_hover(c.open_on_hover);
    s.set_launch_at_startup(c.launch_at_startup);
    s.set_hover_delay(c.hover_delay);
    s.set_close_after(c.close_after);
    s.set_accent_index(c.accent);
    s.set_corners(c.corners);
    s.set_motion(c.motion);
    s.set_language(c.language);
    s.set_onboarded(c.onboarded);
    let n = ui.global::<Nav>();
    n.set_show_home(c.pages[0]);
    n.set_show_music(c.pages[1]);
    n.set_show_timer(c.pages[2]);
    n.set_show_reminders(c.pages[3]);
    n.set_show_shelf(c.pages[4]);
    n.set_show_agenda(c.pages[5]);
    n.set_show_controls(c.pages[6]);
    crate::appearance::push(ui, &c.appearance);
    crate::hud::push(ui, &c.extras);
}

fn read_from_ui(ui: &MainWindow) -> Config {
    let s = ui.global::<Settings>();
    let n = ui.global::<Nav>();
    Config {
        open_on_hover: s.get_open_on_hover(),
        launch_at_startup: s.get_launch_at_startup(),
        hover_delay: s.get_hover_delay(),
        close_after: s.get_close_after(),
        accent: s.get_accent_index(),
        corners: s.get_corners(),
        motion: s.get_motion(),
        language: s.get_language(),
        pages: [
            n.get_show_home(),
            n.get_show_music(),
            n.get_show_timer(),
            n.get_show_reminders(),
            n.get_show_shelf(),
            n.get_show_agenda(),
            n.get_show_controls(),
        ],
        onboarded: s.get_onboarded(),
        appearance: crate::appearance::read(ui),
        extras: crate::hud::read(ui),
    }
}

fn apply(ui: &MainWindow, shell: &Shell, c: &Config) {
    ONBOARDED.store(c.onboarded, std::sync::atomic::Ordering::Relaxed);
    let t = ui.global::<Theme>();
    t.set_reduced_motion(c.motion == 1 || !win::windows_animations_enabled());
    let was = is_pt();
    PT.store(c.language == 1, std::sync::atomic::Ordering::Relaxed);
    let _ = slint::select_bundled_translation(if c.language == 1 { "pt_BR" } else { "" });
    if was != is_pt() {
        // re-render Rust-side strings
        ui.global::<crate::HomeState>().invoke_refresh();
        crate::weather::rerender(ui);
        crate::reminders::rerender(ui);
        crate::music::rerender(ui);
        crate::home_layout::sort_picker(ui);
    }
    shell.set_cfg(Cfg {
        open_on_hover: c.open_on_hover,
        hover_delay_ms: [0, 150, 400][c.hover_delay.clamp(0, 2) as usize],
        close_after_ms: [Some(500), Some(2000), None][c.close_after.clamp(0, 2) as usize],
    });
    crate::hud::apply(ui, &c.extras);
    shell.sync_closed_window();
    crate::appearance::apply(ui, shell, &crate::appearance::read(ui), c.accent);
    // If the current page was hidden, fall back to the first visible one.
    let n = ui.global::<Nav>();
    let cur = n.get_page();
    if cur < 5 && !c.pages[cur as usize] {
        let next = c
            .pages
            .iter()
            .position(|&v| v)
            .map(|i| i as i32)
            .unwrap_or(5);
        n.invoke_navigate(next);
    }
}

static PAGE_H: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Settings page height: fits the content of the current sub-tab.
pub fn page_h() -> f32 {
    let v = PAGE_H.load(std::sync::atomic::Ordering::Relaxed);
    if v == 0 {
        432.0
    } else {
        f32::from_bits(v)
    }
}

fn fit_height(ui: &MainWindow, shell: &Shell) {
    let custom = ui.global::<crate::Appearance>().get_theme() == 7;
    // Every sub-tab reports its measured content height (Settings.app-h); the sub-tab bar above it is 44 px.
    let app = ui.global::<Settings>().get_app_h();
    let raw_h: f32 = if app > 0.0 {
        44.0 + app + 8.0
    } else if custom {
        836.0
    } else {
        432.0
    };
    let h = raw_h.min(shell.max_page_h());
    let old = page_h();
    if (h - old).abs() > 0.5 {
        PAGE_H.store(h.to_bits(), std::sync::atomic::Ordering::Relaxed);
        shell.relayout_current(old);
    }
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let cfg = load();
    ONBOARDED.store(cfg.onboarded, std::sync::atomic::Ordering::Relaxed);
    push_to_ui(ui, &cfg);
    crate::appearance::init(ui, shell);
    apply(ui, shell, &cfg);
    if cfg.launch_at_startup {
        win::set_launch_at_startup(true);
    }
    let weak = ui.as_weak();
    let shell = shell.clone();
    {
        let (w, sh) = (ui.as_weak(), shell.clone());
        ui.global::<Settings>().on_sub_changed(move || {
            if let Some(ui) = w.upgrade() {
                fit_height(&ui, &sh);
            }
        });
    }
    let mut last_startup = cfg.launch_at_startup;
    ui.global::<Settings>().on_changed(move || {
        let Some(ui) = weak.upgrade() else { return };
        let c = read_from_ui(&ui);
        save(&c);
        if c.launch_at_startup != last_startup {
            last_startup = c.launch_at_startup;
            win::set_launch_at_startup(c.launch_at_startup);
        }
        apply(&ui, &shell, &c);
        fit_height(&ui, &shell);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_config_keeps_values_and_fills_new_fields() {
        // Written by an early version: no [appearance] / [extras] tables, no motion.
        let c = parse("open_on_hover = false\nhover_delay = 2\nonboarded = true\naccent = 3\n");
        assert!(!c.open_on_hover && c.onboarded);
        assert_eq!((c.hover_delay, c.accent), (2, 3));
        assert_eq!(
            c.appearance.radius, -1,
            "radius unset so the old 3-step corners migrate"
        );
        assert_eq!(c.appearance.width_scale, 100);
        assert_eq!(c.pages, [true; 7]);
    }

    #[test]
    fn corrupt_config_yields_defaults() {
        let c = parse("this is = = not toml");
        assert!(c.open_on_hover && !c.onboarded);
    }

    #[test]
    fn config_roundtrips() {
        let mut c = Config::default();
        c.appearance.theme = 6;
        c.appearance.font_name = "Consolas".into();
        c.pages[2] = false;
        let back = parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(back.appearance.theme, 6);
        assert_eq!(back.appearance.font_name, "Consolas");
        assert!(!back.pages[2]);
    }
}
