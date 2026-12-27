// Debug builds only: NOTCH_SHOTS=<file> renders the states listed in it to PNGs next to it, then quits.
// One state per line, name first: `settings-dark page=5 sub=1 theme=7 scheme=2 edge=1 y=400`.
// Keys keep their value until a later line changes them, except page, cell and toast.
// `over`, `click`, `drag` and `away` go through the window procedure with a stand-in cursor, and leave the rest alone:
// `over=2` points at a cell, `click=2` clicks it, `drag=0` pulls the rail to an edge, `away=1` leaves.

use crate::shell::Shell;
use crate::*;
use slint::{ComponentHandle, Global, Model, Timer};
use std::path::PathBuf;
use std::time::Duration;
use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
};

const SETTLE: Duration = Duration::from_millis(1600);

pub fn init(ui: &MainWindow, shell: &Shell) {
    let Some(file) = std::env::var_os("NOTCH_SHOTS").map(PathBuf::from) else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(&file) else {
        return;
    };
    let lines: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    let dir = file.parent().map(PathBuf::from).unwrap_or_default();
    // The real mouse must not open or close anything meanwhile.
    *win::FAKE_CURSOR.lock().unwrap() = Some((-9999, -9999));
    step(ui.as_weak(), shell.clone(), dir, lines, 0);
}

/// Waits, saves what line n - 1 asked for, then sets up line n. Saving is slow in a debug build, so the wait starts after it.
fn step(weak: slint::Weak<MainWindow>, shell: Shell, dir: PathBuf, lines: Vec<String>, n: usize) {
    Timer::single_shot(SETTLE, move || {
        let Some(ui) = weak.upgrade() else { return };
        if n > 0 {
            save(
                &ui,
                &dir.join(format!(
                    "{}.png",
                    lines[n - 1].split(' ').next().unwrap_or("shot")
                )),
            );
        }
        let Some(line) = lines.get(n) else {
            let _ = slint::quit_event_loop();
            return;
        };
        show(&ui, &shell, line);
        step(weak, shell, dir, lines, n + 1);
    });
}

/// Send a mouse message at a desktop position, physical px.
fn mouse(shell: &Shell, msg: u32, (x, y): (i32, i32)) {
    *win::FAKE_CURSOR.lock().unwrap() = Some((x, y));
    let mut p = POINT { x, y };
    unsafe {
        let _ = ScreenToClient(shell.hwnd(), &mut p);
        SendMessageW(
            shell.hwnd(),
            msg,
            Some(WPARAM(0)),
            Some(LPARAM((((p.y & 0xffff) << 16) | (p.x & 0xffff)) as isize)),
        );
    }
}

fn cell_at(ui: &MainWindow, shell: &Shell, n: usize) -> Option<(i32, i32)> {
    let c = Rail::get(ui).get_cells().row_data(n)?;
    let s = ui.window().scale_factor();
    let mut p = POINT {
        x: ((c.x + c.w / 2.0) * s) as i32,
        y: ((c.y + c.h / 2.0) * s) as i32,
    };
    let _ = unsafe { ClientToScreen(shell.hwnd(), &mut p) };
    Some((p.x, p.y))
}

fn pointer(ui: &MainWindow, shell: &Shell, key: &str, v: i32) {
    let a = win::work_area();
    let mid = ((a.left + a.right) / 2, (a.top + a.bottom) / 2);
    match key {
        "over" | "click" => {
            let Some(p) = cell_at(ui, shell, v as usize) else {
                return;
            };
            mouse(shell, WM_MOUSEMOVE, p);
            if key == "click" {
                mouse(shell, WM_LBUTTONDOWN, p);
                mouse(shell, WM_LBUTTONUP, p);
            }
        }
        "drag" => {
            let Some(p) = cell_at(ui, shell, 2) else {
                return;
            };
            let to = [
                (mid.0, a.top + 4),
                (a.right - 4, mid.1),
                (mid.0, a.bottom - 4),
                (a.left + 4, mid.1),
            ][v.clamp(0, 3) as usize];
            mouse(shell, WM_MOUSEMOVE, p);
            mouse(shell, WM_LBUTTONDOWN, p);
            mouse(shell, WM_MOUSEMOVE, ((p.0 + to.0) / 2, (p.1 + to.1) / 2));
            mouse(shell, WM_MOUSEMOVE, to);
            mouse(shell, WM_LBUTTONUP, to);
        }
        _ => mouse(shell, WM_MOUSEMOVE, mid),
    }
}

fn show(ui: &MainWindow, shell: &Shell, line: &str) {
    if let Some((k, v)) = line
        .split(' ')
        .skip(1)
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| matches!(*k, "over" | "click" | "drag" | "away"))
    {
        pointer(ui, shell, k, v.parse().unwrap_or(0));
        return;
    }
    let (rail, look, set) = (Rail::get(ui), Appearance::get(ui), Settings::get(ui));
    let (mut page, mut cell, mut toast) = (None, None, None);
    for (k, v) in line.split(' ').skip(1).filter_map(|p| p.split_once('=')) {
        let v: i32 = v.parse().unwrap_or(0);
        match k {
            "edge" => rail.set_edge(v),
            "pos" => rail.set_pos(v as f32 / 100.0),
            "size" => rail.set_size(v),
            "presence" => rail.set_presence(v),
            "float" => rail.set_floating(v != 0),
            "labels" => rail.set_labels(v != 0),
            "theme" => look.set_theme(v),
            "scheme" => look.set_scheme(v),
            "themed" => look.set_rail_themed(v != 0),
            "wall" => {
                look.set_sync_wallpaper(v != 0);
                look.invoke_load_previews();
            }
            "lang" => set.set_language(v),
            "motion" => set.set_motion(v),
            "sub" => set.set_sub_tab(v),
            "step" => OnboardState::get(ui).set_step(v),
            "y" => SettingsScroll::get(ui).set_y(-v as f32),
            "timer" => TimerState::get(ui).invoke_start(v, 5),
            "page" => page = Some(v as usize),
            "cell" => cell = Some(v as usize),
            "toast" => toast = Some(v),
            _ => eprintln!("shots: unknown key {k}"),
        }
    }
    set.invoke_changed();
    shell.set_glance(None);
    match page {
        Some(p) => shell.open(Some(p)),
        None => shell.close(),
    }
    if let Some(t) = toast {
        Toast::get(ui).invoke_test(t);
    }
    if let Some(c) = cell {
        shell.set_glance(Some(c));
    }
}

fn save(ui: &MainWindow, path: &std::path::Path) {
    let (nav, rail) = (Nav::get(ui), Rail::get(ui));
    eprintln!(
        "{}: open={} page={} glance={} current={} edge={} pos={:.2} shown={}",
        path.file_stem().unwrap_or_default().to_string_lossy(),
        nav.get_open(),
        nav.get_page(),
        rail.get_glance(),
        rail.get_current(),
        rail.get_edge(),
        rail.get_pos(),
        rail.get_shown()
    );
    let agents = crate::AgentsState::get(ui).get_agents();
    let reading =
        |a: crate::AgentItem| format!("{} {:.0}/{:.0} {}", a.id, a.h5_pct, a.wk_pct, a.usage_5h);
    eprintln!(
        "    {}",
        agents.iter().map(reading).collect::<Vec<_>>().join(", ")
    );
    let Ok(shot) = ui.window().take_snapshot() else {
        return;
    };
    let _ = image::save_buffer(
        path,
        shot.as_bytes(),
        shot.width(),
        shot.height(),
        image::ColorType::Rgba8,
    );
}
