//! User customisation: Home tile visibility, lyrics on/off, clipboard columns, saved timer and reminder presets.
//! Stored as prefs.json in the data dir; written only when the user changes something.

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::{MainWindow, Prefs, TimerPreset};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct File {
    home_weather: bool,
    home_next: bool,
    home_music: bool,
    show_lyrics: bool,
    shelf_cols: i32,
    stat_style: i32,
    timer_presets: Vec<(i32, i32)>,
    remind_presets: Vec<i32>,
    home_layout: Option<Vec<crate::home_layout::Item>>,
    home_edit_seen: bool,
    #[serde(default)]
    hidden_agents: Vec<String>,
    claude_quota_opt_in: bool,
    agents_show_remaining: bool,
    agenda_days: i32,
    clipboard_paused: bool,
}

impl Default for File {
    fn default() -> Self {
        File {
            home_weather: true,
            home_next: true,
            home_music: true,
            show_lyrics: true,
            shelf_cols: 4,
            stat_style: 0,
            timer_presets: vec![],
            remind_presets: vec![15, 60, 180],
            home_layout: None,
            home_edit_seen: false,
            hidden_agents: vec![],
            claude_quota_opt_in: true,
            agents_show_remaining: false,
            agenda_days: 1,
            clipboard_paused: false,
        }
    }
}

fn clamp_stat_style(v: i32) -> i32 {
    v.clamp(0, 2)
}

fn clamp_cols(v: i32) -> i32 {
    v.clamp(3, 5)
}

static LYRICS: AtomicBool = AtomicBool::new(true);
static COLS: AtomicI32 = AtomicI32::new(4);
static HIDDEN_AGENTS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static CLAUDE_QUOTA_OPT_IN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static AGENTS_SHOW_REMAINING: AtomicBool = AtomicBool::new(false);
static AGENDA_DAYS: AtomicI32 = AtomicI32::new(1);

fn clamp_days(v: i32) -> i32 {
    if matches!(v, 1 | 3 | 5 | 7) {
        v
    } else {
        1
    }
}

/// Days the Agenda page shows side by side.
pub fn agenda_days() -> i32 {
    AGENDA_DAYS.load(Ordering::Relaxed)
}

pub fn set_agenda_days(v: i32, ui: &MainWindow) {
    AGENDA_DAYS.store(clamp_days(v), Ordering::Relaxed);
    ui.global::<Prefs>().invoke_changed();
}

/// Before the rail grouped them, Antigravity's two sets of quotas could be hidden one by one.
fn clean_hidden(list: Vec<String>) -> Vec<String> {
    let gemini = list.iter().any(|h| h == "antigravity-gemini");
    let mut out: Vec<String> = list
        .into_iter()
        .filter(|h| !h.starts_with("antigravity-"))
        .collect();
    if gemini && !out.iter().any(|h| h == "antigravity") {
        out.push("antigravity".into());
    }
    out
}

pub fn agents_show_remaining() -> bool {
    AGENTS_SHOW_REMAINING.load(Ordering::Relaxed)
}

pub fn set_agents_show_remaining(on: bool, ui: &MainWindow) {
    AGENTS_SHOW_REMAINING.store(on, Ordering::Relaxed);
    ui.global::<Prefs>().invoke_changed();
}

pub fn claude_quota_opt_in() -> bool {
    CLAUDE_QUOTA_OPT_IN.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_claude_quota_opt_in(on: bool, ui: &MainWindow) {
    CLAUDE_QUOTA_OPT_IN.store(on, std::sync::atomic::Ordering::Relaxed);
    ui.global::<Prefs>().invoke_changed();
}

pub fn hidden_agents() -> Vec<String> {
    HIDDEN_AGENTS.lock().map(|g| g.clone()).unwrap_or_default()
}
pub fn set_hidden_agents(list: Vec<String>, ui: &MainWindow) {
    if let Ok(mut g) = HIDDEN_AGENTS.lock() {
        *g = list;
    }
    ui.global::<Prefs>().invoke_changed();
}

pub fn lyrics_on() -> bool {
    LYRICS.load(Ordering::Relaxed)
}
pub fn shelf_cols() -> usize {
    COLS.load(Ordering::Relaxed).clamp(3, 5) as usize
}

fn path() -> std::path::PathBuf {
    crate::settings::data_dir().join("prefs.json")
}

pub fn init(ui: &MainWindow) {
    let f: File = std::fs::read_to_string(path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if let Ok(mut g) = HIDDEN_AGENTS.lock() {
        *g = clean_hidden(f.hidden_agents.clone());
    }
    CLAUDE_QUOTA_OPT_IN.store(f.claude_quota_opt_in, std::sync::atomic::Ordering::Relaxed);
    AGENTS_SHOW_REMAINING.store(f.agents_show_remaining, Ordering::Relaxed);
    AGENDA_DAYS.store(clamp_days(f.agenda_days), Ordering::Relaxed);
    ui.global::<crate::ShelfState>()
        .set_paused(f.clipboard_paused);
    // Home layout: migrate the old show/hide flags into the default grid when no layout was saved yet
    let layout = f.home_layout.clone().or_else(|| {
        if f.home_weather && f.home_next && f.home_music {
            return None;
        }
        Some(
            crate::home_layout::default_items()
                .into_iter()
                .filter(|i| match i.kind {
                    1 => f.home_weather,
                    2 => f.home_next,
                    3 => f.home_music,
                    _ => true,
                })
                .collect(),
        )
    });
    crate::home_layout::preload(layout, f.home_edit_seen);
    let g = ui.global::<Prefs>();
    g.set_home_weather(f.home_weather);
    g.set_home_next(f.home_next);
    g.set_home_music(f.home_music);
    g.set_show_lyrics(f.show_lyrics);
    g.set_shelf_cols(clamp_cols(f.shelf_cols));
    g.set_stat_style(clamp_stat_style(f.stat_style));
    LYRICS.store(f.show_lyrics, Ordering::Relaxed);
    COLS.store(clamp_cols(f.shelf_cols), Ordering::Relaxed);
    let tp = Rc::new(VecModel::from(
        f.timer_presets
            .iter()
            .map(|&(a, b)| TimerPreset { focus: a, brk: b })
            .collect::<Vec<_>>(),
    ));
    let rp = Rc::new(VecModel::from(f.remind_presets.clone()));
    g.set_timer_presets(ModelRc::from(tp.clone()));
    g.set_remind_presets(ModelRc::from(rp.clone()));
    crate::shelf::relayout();

    let save = {
        let (w, tp, rp) = (ui.as_weak(), tp.clone(), rp.clone());
        Rc::new(move || {
            let Some(ui) = w.upgrade() else { return };
            let g = ui.global::<Prefs>();
            let home = crate::home_layout::snapshot();
            let f = File {
                home_weather: g.get_home_weather(),
                home_next: g.get_home_next(),
                home_music: g.get_home_music(),
                show_lyrics: g.get_show_lyrics(),
                shelf_cols: clamp_cols(g.get_shelf_cols()),
                stat_style: clamp_stat_style(g.get_stat_style()),
                timer_presets: tp.iter().map(|p| (p.focus, p.brk)).collect(),
                remind_presets: rp.iter().collect(),
                home_layout: Some(home.0),
                home_edit_seen: home.1,
                hidden_agents: hidden_agents(),
                claude_quota_opt_in: claude_quota_opt_in(),
                agents_show_remaining: agents_show_remaining(),
                agenda_days: agenda_days(),
                clipboard_paused: ui.global::<crate::ShelfState>().get_paused(),
            };
            let cols_changed = COLS.swap(f.shelf_cols, Ordering::Relaxed) != f.shelf_cols;
            LYRICS.store(f.show_lyrics, Ordering::Relaxed);
            if let Ok(s) = serde_json::to_string_pretty(&f) {
                let _ = std::fs::write(path(), s);
            }
            if cols_changed {
                crate::shelf::relayout();
            }
        })
    };

    {
        let s = save.clone();
        g.on_changed(move || s());
    }
    {
        let (s, tp) = (save.clone(), tp.clone());
        g.on_add_timer_preset(move |a, b| {
            if tp.iter().any(|p| p.focus == a && p.brk == b) || tp.row_count() >= 4 {
                return;
            }
            tp.push(TimerPreset { focus: a, brk: b });
            s();
        });
    }
    {
        let (s, tp) = (save.clone(), tp.clone());
        g.on_remove_timer_preset(move |i| {
            if (i as usize) < tp.row_count() {
                tp.remove(i as usize);
                s();
            }
        });
    }
    {
        let (s, rp) = (save.clone(), rp.clone());
        g.on_add_remind_preset(move |m| {
            if m <= 0 || m > 1440 || rp.iter().any(|x| x == m) || rp.row_count() >= 5 {
                return;
            }
            // keep ascending order
            let pos = rp.iter().position(|x| x > m).unwrap_or(rp.row_count());
            rp.insert(pos, m);
            s();
        });
    }
    {
        let (s, rp) = (save, rp);
        g.on_remove_remind_preset(move |i| {
            if (i as usize) < rp.row_count() {
                rp.remove(i as usize);
                s();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_style_is_clamped() {
        assert_eq!(clamp_stat_style(-4), 0);
        assert_eq!(clamp_stat_style(1), 1);
        assert_eq!(clamp_stat_style(9), 2);
    }

    #[test]
    fn clipboard_columns_are_clamped() {
        assert_eq!((clamp_cols(1), clamp_cols(4), clamp_cols(8)), (3, 4, 5));
    }

    #[test]
    fn old_prefs_file_gets_defaults() {
        // A file written before the Home grid, stat styles and presets existed.
        let f: File =
            serde_json::from_str(r#"{"home_weather":false,"show_lyrics":false}"#).unwrap();
        assert!(!f.home_weather && !f.show_lyrics);
        assert!(f.home_music && f.home_next);
        assert_eq!((f.shelf_cols, f.stat_style), (4, 0));
        assert_eq!(f.remind_presets, vec![15, 60, 180]);
        assert!(f.home_layout.is_none() && !f.home_edit_seen);
    }

    #[test]
    fn agenda_view_and_hidden_agents_are_checked() {
        let f: File = serde_json::from_str(r#"{"agenda_days":5}"#).unwrap();
        assert_eq!(clamp_days(f.agenda_days), 5);
        assert_eq!((clamp_days(0), clamp_days(4), clamp_days(7)), (1, 1, 7));
        let hidden = |l: &[&str]| clean_hidden(l.iter().map(|s| s.to_string()).collect());
        assert_eq!(
            hidden(&["codex", "antigravity-gemini", "antigravity-claude"]),
            ["codex", "antigravity"]
        );
        assert!(hidden(&["antigravity-claude"]).is_empty());
    }

    #[test]
    fn claude_limits_are_on_unless_switched_off() {
        let on = |json: &str| {
            let f: File = serde_json::from_str(json).unwrap();
            f.claude_quota_opt_in
        };
        assert!(File::default().claude_quota_opt_in && on("{}"));
        assert!(!on(r#"{"claude_quota_opt_in":false}"#));
    }

    #[test]
    fn garbage_prefs_fall_back() {
        assert!(serde_json::from_str::<File>("not json").is_err());
    }
}
