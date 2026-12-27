//! Persistent settings (%APPDATA%\Notch\settings.toml) wired to the Slint `Settings` / `Theme` / `Nav` globals.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use slint::ComponentHandle;

use crate::shell::{Cfg, Shell};
use crate::{win, MainWindow, Settings, Theme};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    pub open_on_hover: bool,
    pub launch_at_startup: bool,
    pub hover_delay: i32,
    pub close_after: i32,
    pub accent: i32,
    pub motion: i32,
    pub language: i32,
    pub onboarded: bool,
    pub appearance: crate::appearance::Cfg,
    pub extras: crate::hud::Cfg,
    pub dock: Option<crate::dock::Cfg>, // None = written by a version before the rail (see `migrate`)
    /// Read from files written before 0.7, never written again.
    #[serde(skip_serializing)]
    pages: [bool; 7],
}

impl Default for Config {
    fn default() -> Self {
        Config {
            open_on_hover: true,
            launch_at_startup: false,
            hover_delay: 1,
            close_after: 0,
            accent: 0,
            motion: 0,
            language: default_language(),
            onboarded: false,
            appearance: Default::default(),
            extras: Default::default(),
            dock: None,
            pages: [true; 7],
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
    migrate(toml::from_str(s).unwrap_or_default())
}

/// Before 0.7 the notch hung from the top edge, with page toggles and four display modes.
fn migrate(mut c: Config) -> Config {
    use crate::dock::{Edge, Presence};
    if c.dock.is_none() {
        let mut d = crate::dock::Cfg::default();
        // People who already know the notch find it where it was.
        if c.onboarded {
            d.edge = Edge::Top;
            d.pos = [0.0, 0.5, 1.0][c.appearance.h_align.clamp(0, 2) as usize];
        }
        if c.appearance.mode == 3 || c.extras.hide_edge {
            d.presence = Presence::Hidden;
        }
        for (id, on) in [
            "home",
            "music",
            "timer",
            "reminders",
            "clipboard",
            "agenda",
            "controls",
        ]
        .iter()
        .zip(c.pages)
        {
            if !on {
                d.items.retain(|i| i != id);
            }
        }
        c.dock = Some(d);
    }
    if c.appearance.anim == 3 {
        c.motion = 1;
    }
    c.appearance = c.appearance.migrate();
    c
}

fn load() -> Config {
    std::fs::read_to_string(path())
        .map(|s| parse(&s))
        .unwrap_or_else(|_| migrate(Config::default()))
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
    s.set_motion(c.motion);
    s.set_language(c.language);
    s.set_onboarded(c.onboarded);
    crate::appearance::push(ui, &c.appearance);
    crate::hud::push(ui, &c.extras);
    crate::rail::push(ui, &c.dock.clone().unwrap_or_default());
}

fn read_from_ui(ui: &MainWindow) -> Config {
    let s = ui.global::<Settings>();
    Config {
        open_on_hover: s.get_open_on_hover(),
        launch_at_startup: s.get_launch_at_startup(),
        hover_delay: s.get_hover_delay(),
        close_after: s.get_close_after(),
        accent: s.get_accent_index(),
        motion: s.get_motion(),
        language: s.get_language(),
        onboarded: s.get_onboarded(),
        appearance: crate::appearance::read(ui),
        extras: crate::hud::read(ui),
        dock: Some(crate::rail::read(ui)),
        ..Default::default()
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
    shell.set_dock(&c.dock.clone().unwrap_or_default());
    crate::appearance::apply(ui, shell, &crate::appearance::read(ui), c.accent);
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
        assert_eq!(c.appearance.width_scale, 100);
        let d = c.dock.unwrap();
        assert_eq!(
            (d.edge, d.pos),
            (crate::dock::Edge::Top, 0.5),
            "an existing notch stays at the top"
        );
    }

    #[test]
    fn hidden_pages_and_modes_carry_over_to_the_rail() {
        let c = parse("onboarded = true\npages = [true, false, true, true, true, true, true]\n[appearance]\nmode = 3\nh_align = 2\ntheme = 14\n");
        let d = c.dock.clone().unwrap();
        assert!(!d.items.contains(&"music".to_string()) && d.items.contains(&"home".to_string()));
        assert_eq!((d.presence, d.pos), (crate::dock::Presence::Hidden, 1.0));
        assert_eq!(c.appearance.skin, 7);
        // and only once
        let saved = toml::to_string_pretty(&c).unwrap();
        let again = parse(&saved);
        assert_eq!(again.dock, c.dock);
        assert_eq!(toml::to_string_pretty(&again).unwrap(), saved);
    }

    #[test]
    fn corrupt_config_yields_defaults() {
        let c = parse("this is = = not toml");
        assert!(c.open_on_hover && !c.onboarded);
    }

    #[test]
    fn config_roundtrips() {
        let mut c = Config::default();
        c.appearance.skin = 6;
        c.appearance.font_name = "Consolas".into();
        c.dock = Some(crate::dock::Cfg {
            edge: crate::dock::Edge::Left,
            ..Default::default()
        });
        let back = parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(back.appearance.skin, 6);
        assert_eq!(back.appearance.font_name, "Consolas");
        assert_eq!(back.dock, c.dock);
    }
}
