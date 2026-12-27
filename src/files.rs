//! File shelf: paths dropped from Explorer (WM_DROPFILES) onto the island, kept in data_dir()/files.json.
use std::cell::RefCell;
use std::path::Path;

use slint::{ComponentHandle, ModelRc, VecModel};
use windows::core::{w, PCWSTR};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::settings::data_dir;
use crate::shell::Shell;
use crate::{FileItem, FilesState, MainWindow};

const MAX: usize = 200;

thread_local! {
    static LIST: RefCell<Vec<(i32, String)>> = const { RefCell::new(Vec::new()) };
    static NEXT: std::cell::Cell<i32> = const { std::cell::Cell::new(1) };
}

fn file() -> std::path::PathBuf {
    data_dir().join("files.json")
}

fn save() {
    let v: Vec<String> = LIST.with(|l| l.borrow().iter().map(|(_, p)| p.clone()).collect());
    if v.is_empty() {
        let _ = std::fs::remove_file(file());
    } else if let Ok(s) = serde_json::to_string(&v) {
        let _ = std::fs::write(file(), s);
    }
}

fn glyph(p: &str, is_dir: bool) -> String {
    if is_dir {
        return "DIR".into();
    }
    match Path::new(p).extension().and_then(|e| e.to_str()) {
        Some(e) if !e.is_empty() => e.chars().take(4).collect::<String>().to_uppercase(),
        _ => "FILE".into(),
    }
}

fn render(ui: &MainWindow, check: bool) {
    let items: Vec<FileItem> = LIST.with(|l| {
        l.borrow()
            .iter()
            .map(|(id, p)| {
                let path = Path::new(p);
                let meta = if check {
                    Some(path.metadata().ok())
                } else {
                    None
                };
                let is_dir = meta
                    .as_ref()
                    .and_then(|m| m.as_ref())
                    .map(|m| m.is_dir())
                    .unwrap_or(false);
                FileItem {
                    id: *id,
                    name: path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| p.clone())
                        .into(),
                    dir: path
                        .parent()
                        .map(|d| d.to_string_lossy().to_string())
                        .unwrap_or_default()
                        .into(),
                    glyph: glyph(p, is_dir).into(),
                    missing: matches!(meta, Some(None)),
                }
            })
            .collect()
    });
    ui.global::<FilesState>()
        .set_files(ModelRc::new(VecModel::from(items)));
}

fn path_of(id: i32) -> Option<String> {
    LIST.with(|l| {
        l.borrow()
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, p)| p.clone())
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    if let Some(v) = std::fs::read_to_string(file())
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
    {
        LIST.with(|l| {
            *l.borrow_mut() = v
                .into_iter()
                .take(MAX)
                .map(|p| {
                    let id = NEXT.with(|n| n.replace(n.get() + 1));
                    (id, p)
                })
                .collect()
        });
    }
    render(ui, false);
    let g = ui.global::<FilesState>();
    g.on_open(|id| {
        if let Some(p) = path_of(id) {
            let p = wide(&p);
            unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    PCWSTR(p.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
            }
        }
    });
    g.on_reveal(|id| {
        if let Some(p) = path_of(id) {
            let a = wide(&format!("/select,\"{p}\""));
            unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    w!("explorer.exe"),
                    PCWSTR(a.as_ptr()),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
            }
        }
    });
    let wk = ui.as_weak();
    g.on_remove(move |id| {
        LIST.with(|l| l.borrow_mut().retain(|(i, _)| *i != id));
        save();
        if let Some(ui) = wk.upgrade() {
            render(&ui, true);
        }
    });
    let wk = ui.as_weak();
    g.on_clear(move || {
        LIST.with(|l| l.borrow_mut().clear());
        save();
        if let Some(ui) = wk.upgrade() {
            render(&ui, true);
        }
    });
    // Check for deleted files only when the Files tab is actually on screen.
    shell.on_view_change(|ui| {
        let nav = ui.global::<crate::Nav>();
        if nav.get_open() && nav.get_page() == 4 && ui.global::<FilesState>().get_tab() == 1 {
            render(ui, true);
        }
    });
}

pub fn on_drop(shell: &Shell) {
    let dropped = crate::win::take_dropped();
    let Some(ui) = shell.ui_handle() else { return };
    if dropped.is_empty() {
        return;
    }
    LIST.with(|l| {
        let mut l = l.borrow_mut();
        for p in dropped.into_iter().rev() {
            l.retain(|(_, q)| !q.eq_ignore_ascii_case(&p));
            let id = NEXT.with(|n| n.replace(n.get() + 1));
            l.insert(0, (id, p));
        }
        l.truncate(MAX);
    });
    save();
    ui.global::<FilesState>().set_tab(1);
    render(&ui, true);
    shell.navigate(4);
}
