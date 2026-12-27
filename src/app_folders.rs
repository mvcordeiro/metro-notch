//! App Folders & Groups Launcher widget (iOS-style app folders on the Home grid).
//! Discovers installed Windows apps from Start Menu shortcuts (.lnk / .exe), extracts real Shell icons,
//! groups them into user-named folders persisted in app_folders.json, and launches apps in 1 click.
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use slint::{Color, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

use crate::shell::Shell;
use crate::{AppFolderTile, AppFoldersState, FolderAppTile, InstalledAppRow, MainWindow};

const MAX_FOLDERS: usize = 12;
const MAX_APPS_PER_FOLDER: usize = 24;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AppEntry {
    pub name: String,
    pub path: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub apps: Vec<AppEntry>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct FolderStore {
    pub next_id: u32,
    pub folders: Vec<Folder>,
}

impl Default for FolderStore {
    fn default() -> Self {
        Self {
            next_id: 4,
            folders: vec![
                Folder {
                    id: "f1".into(),
                    name: "Dev".into(),
                    apps: Vec::new(),
                },
                Folder {
                    id: "f2".into(),
                    name: "Design".into(),
                    apps: Vec::new(),
                },
                Folder {
                    id: "f3".into(),
                    name: "Social".into(),
                    apps: Vec::new(),
                },
            ],
        }
    }
}

impl FolderStore {
    pub fn create_folder(&mut self, name: &str) -> Option<String> {
        let trimmed = name.trim();
        if trimmed.is_empty() || self.folders.len() >= MAX_FOLDERS {
            return None;
        }
        let id = format!("f{}", self.next_id);
        self.next_id += 1;
        self.folders.push(Folder {
            id: id.clone(),
            name: trimmed.chars().take(28).collect(),
            apps: Vec::new(),
        });
        Some(id)
    }

    pub fn rename_folder(&mut self, id: &str, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(f) = self.folders.iter_mut().find(|f| f.id == id) {
            f.name = trimmed.chars().take(28).collect();
            return true;
        }
        false
    }

    pub fn delete_folder(&mut self, id: &str) -> bool {
        let before = self.folders.len();
        self.folders.retain(|f| f.id != id);
        self.folders.len() != before
    }

    pub fn add_app(&mut self, folder_id: &str, name: &str, path: &str) -> bool {
        let name = name.trim();
        let path = path.trim();
        if name.is_empty() || path.is_empty() {
            return false;
        }
        let Some(f) = self.folders.iter_mut().find(|f| f.id == folder_id) else {
            return false;
        };
        if f.apps.len() >= MAX_APPS_PER_FOLDER {
            return false;
        }
        if f.apps.iter().any(|a| a.path.eq_ignore_ascii_case(path)) {
            return false;
        }
        f.apps.push(AppEntry {
            name: name.chars().take(48).collect(),
            path: path.to_string(),
        });
        true
    }

    pub fn remove_app(&mut self, folder_id: &str, path: &str) -> bool {
        let Some(f) = self.folders.iter_mut().find(|f| f.id == folder_id) else {
            return false;
        };
        let before = f.apps.len();
        f.apps.retain(|a| !a.path.eq_ignore_ascii_case(path));
        f.apps.len() != before
    }

    pub fn seed_from_installed(&mut self, installed: &[AppEntry], pt: bool) {
        if let Some(f3) = self.folders.iter_mut().find(|f| f.id == "f3") {
            f3.name = if pt { "Comunicação" } else { "Communication" }.into();
        }
        let dev_keys = [
            "visual studio code",
            "cursor",
            "windows terminal",
            "terminal",
            "powershell",
            "github",
            "git bash",
            "docker",
            "postman",
            "antigravity",
        ];
        let design_keys = [
            "figma",
            "blender",
            "photoshop",
            "illustrator",
            "paint",
            "canva",
            "gimp",
            "inkscape",
            "photos",
            "fotos",
        ];
        let comm_keys = [
            "discord", "slack", "teams", "whatsapp", "telegram", "zoom", "outlook", "chrome",
            "edge", "firefox",
        ];

        for app in installed {
            let low = app.name.to_ascii_lowercase();
            if dev_keys.iter().any(|k| low.contains(k)) && self.folders[0].apps.len() < 6 {
                self.add_app("f1", &app.name, &app.path);
            } else if design_keys.iter().any(|k| low.contains(k)) && self.folders[1].apps.len() < 6
            {
                self.add_app("f2", &app.name, &app.path);
            } else if comm_keys.iter().any(|k| low.contains(k)) && self.folders[2].apps.len() < 6 {
                self.add_app("f3", &app.name, &app.path);
            }
        }
    }
}

pub fn app_badge(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().filter(|w| !w.is_empty()).collect();
    if words.len() >= 2 {
        let a = words[0].chars().next().unwrap_or('A');
        let b = words[1].chars().next().unwrap_or(' ');
        format!("{a}{b}").to_uppercase()
    } else {
        name.chars().take(2).collect::<String>().to_uppercase()
    }
}

fn app_tint(name: &str) -> Color {
    const TINTS: [(u8, u8, u8); 8] = [
        (0x4c, 0xc2, 0xff),
        (0x7e, 0xe0, 0xa6),
        (0xff, 0xb4, 0x54),
        (0xff, 0x7a, 0xa8),
        (0xa9, 0x9b, 0xff),
        (0x3d, 0xd6, 0xd0),
        (0xf7, 0x76, 0x8e),
        (0x7a, 0xa2, 0xf7),
    ];
    let hash: usize = name.bytes().fold(17usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    });
    let (r, g, b) = TINTS[hash % TINTS.len()];
    Color::from_rgb_u8(r, g, b)
}

pub fn should_skip_shortcut(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    const SKIP: [&str; 11] = [
        "uninstall",
        "desinstalar",
        "readme",
        "leia-me",
        "help",
        "ajuda",
        "manual",
        "documentation",
        "release notes",
        "license",
        "website",
    ];
    l.is_empty() || SKIP.iter().any(|k| l.contains(k))
}

pub fn filter_apps<'a>(apps: &'a [AppEntry], query: &str) -> Vec<&'a AppEntry> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return apps.iter().take(60).collect();
    }
    apps.iter()
        .filter(|a| a.name.to_ascii_lowercase().contains(&q))
        .take(60)
        .collect()
}

// ---- Windows Start Menu scanning & Shell icon extraction ------------------------------------

fn scan_dir(dir: &Path, depth: usize, seen: &mut HashSet<String>, out: &mut Vec<AppEntry>) {
    if depth > 3 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_dir(&path, depth + 1, seen, out);
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext != "lnk" && ext != "exe" {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let name = stem.trim().to_string();
        if should_skip_shortcut(&name) {
            continue;
        }
        let key = name.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(AppEntry {
                name,
                path: path.to_string_lossy().to_string(),
            });
        }
    }
}

fn discover_installed_apps() -> Vec<AppEntry> {
    let mut dirs = Vec::new();
    if let Some(pd) = std::env::var_os("ProgramData") {
        dirs.push(
            PathBuf::from(pd)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    if let Some(ap) = std::env::var_os("APPDATA") {
        dirs.push(
            PathBuf::from(ap)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for d in dirs {
        scan_dir(&d, 0, &mut seen, &mut out);
    }
    out.sort_by_key(|a| a.name.to_ascii_lowercase());
    out
}

/// Extract a 32x32 RGBA icon for a `.lnk` or `.exe` via Win32 `SHGetFileInfoW`.
fn extract_shell_icon(path: &str) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut sfi = SHFILEINFOW::default();
        let ret = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut sfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ret == 0 || sfi.hIcon.is_invalid() {
            return None;
        }
        let hicon = sfi.hIcon;
        let mut ii = ICONINFO::default();
        if GetIconInfo(hicon, &mut ii).is_err() {
            let _ = DestroyIcon(hicon);
            return None;
        }

        let res = (|| -> Option<SharedPixelBuffer<Rgba8Pixel>> {
            if ii.hbmColor.is_invalid() {
                return None;
            }
            let mut bm = BITMAP::default();
            if GetObjectW(
                ii.hbmColor.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut _ as *mut _),
            ) == 0
            {
                return None;
            }
            let w = bm.bmWidth.clamp(1, 64) as u32;
            let h = bm.bmHeight.abs().clamp(1, 64) as u32;
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w as i32;
            bmi.bmiHeader.biHeight = -(h as i32); // top-down
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0;

            let mut bgra = vec![0u8; (w * h * 4) as usize];
            let dc = GetDC(None);
            let lines = GetDIBits(
                dc,
                ii.hbmColor,
                0,
                h,
                Some(bgra.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            let _ = ReleaseDC(None, dc);
            if lines == 0 {
                return None;
            }

            // Convert BGRA -> RGBA and verify alpha channel isn't all-zero (legacy 24bpp icons)
            let any_alpha = bgra.chunks_exact(4).any(|px| px[3] > 0);
            let mut rgba = vec![0u8; bgra.len()];
            for (src, dst) in bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = if any_alpha {
                    src[3]
                } else if src[0] != 0 || src[1] != 0 || src[2] != 0 {
                    255
                } else {
                    0
                };
            }
            Some(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                &rgba, w, h,
            ))
        })();

        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(ii.hbmColor.into());
        }
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask.into());
        }
        let _ = DestroyIcon(hicon);
        res
    }
}

fn launch_path(path: &str) {
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

// ---- Persistence & Slint state sync ---------------------------------------------------------

fn store_path() -> PathBuf {
    crate::settings::data_dir().join("app_folders.json")
}

fn load_store() -> Option<FolderStore> {
    std::fs::read_to_string(store_path())
        .ok()
        .and_then(|s| serde_json::from_str::<FolderStore>(&s).ok())
}

fn persist(s: &FolderStore) {
    if let Ok(json) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(store_path(), json);
    }
}

struct Ctx {
    store: FolderStore,
    installed: Vec<AppEntry>,
    icons: HashMap<String, Option<SharedPixelBuffer<Rgba8Pixel>>>,
    open_folder_id: String,
    search_query: String,
    scanned: bool,
    scanning: bool,
}

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
}

impl Ctx {
    fn icon_for(&mut self, path: &str) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
        let key = path.to_ascii_lowercase();
        if let Some(cached) = self.icons.get(&key) {
            return cached.clone();
        }
        let icon = extract_shell_icon(path);
        self.icons.insert(key, icon.clone());
        icon
    }

    fn make_app_tile(&mut self, app: &AppEntry) -> FolderAppTile {
        let icon = self.icon_for(&app.path);
        let has_icon = icon.is_some();
        FolderAppTile {
            name: app.name.as_str().into(),
            path: app.path.as_str().into(),
            badge: app_badge(&app.name).into(),
            tint: app_tint(&app.name),
            icon: icon.map(Image::from_rgba8).unwrap_or_default(),
            has_icon,
        }
    }

    fn sync_ui(&mut self, ui: &MainWindow) {
        let g = ui.global::<AppFoldersState>();
        let folders_snapshot = self.store.folders.clone();
        let mut tiles = Vec::with_capacity(folders_snapshot.len());
        for f in &folders_snapshot {
            let mut preview_apps = Vec::new();
            for app in f.apps.iter().take(6) {
                preview_apps.push(self.make_app_tile(app));
            }
            tiles.push(AppFolderTile {
                id: f.id.as_str().into(),
                name: f.name.as_str().into(),
                count: f.apps.len() as i32,
                apps: ModelRc::new(VecModel::from(preview_apps)),
            });
        }
        g.set_folders(ModelRc::new(VecModel::from(tiles)));

        g.set_open_folder_id(self.open_folder_id.as_str().into());
        if let Some(open_f) = folders_snapshot
            .iter()
            .find(|f| f.id == self.open_folder_id)
            .cloned()
        {
            g.set_open_folder_name(open_f.name.as_str().into());
            let open_apps: Vec<FolderAppTile> =
                open_f.apps.iter().map(|a| self.make_app_tile(a)).collect();
            g.set_open_apps(ModelRc::new(VecModel::from(open_apps)));
        } else {
            g.set_open_folder_name(Default::default());
            g.set_open_apps(ModelRc::new(VecModel::from(Vec::<FolderAppTile>::new())));
        }

        self.sync_installed_list(ui);
    }

    fn sync_installed_list(&mut self, ui: &MainWindow) {
        let open_paths: HashSet<String> = self
            .store
            .folders
            .iter()
            .find(|f| f.id == self.open_folder_id)
            .map(|f| f.apps.iter().map(|a| a.path.to_ascii_lowercase()).collect())
            .unwrap_or_default();

        let filtered: Vec<AppEntry> = filter_apps(&self.installed, &self.search_query)
            .into_iter()
            .cloned()
            .collect();
        let rows: Vec<InstalledAppRow> = filtered
            .iter()
            .map(|a| {
                let icon = self
                    .icons
                    .get(&a.path.to_ascii_lowercase())
                    .and_then(|x| x.clone());
                let has_icon = icon.is_some();
                InstalledAppRow {
                    name: a.name.as_str().into(),
                    path: a.path.as_str().into(),
                    badge: app_badge(&a.name).into(),
                    tint: app_tint(&a.name),
                    icon: icon.map(Image::from_rgba8).unwrap_or_default(),
                    has_icon,
                    in_folder: open_paths.contains(&a.path.to_ascii_lowercase()),
                }
            })
            .collect();
        ui.global::<AppFoldersState>()
            .set_installed(ModelRc::new(VecModel::from(rows)));
    }
}

fn ensure_scanned(ui: &MainWindow, seed_if_empty: bool) {
    let start = CTX.with(|c| {
        let mut b = c.borrow_mut();
        let Some(ctx) = b.as_mut() else { return false };
        if ctx.scanned || ctx.scanning {
            return false;
        }
        ctx.scanning = true;
        true
    });
    if !start {
        return;
    }
    ui.global::<AppFoldersState>().set_scanning(true);
    let weak = ui.as_weak();
    let pt = crate::settings::is_pt();

    std::thread::spawn(move || {
        let apps = discover_installed_apps();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(u) = weak.upgrade() else { return };
            u.global::<AppFoldersState>().set_scanning(false);
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    ctx.scanning = false;
                    ctx.scanned = true;
                    ctx.installed = apps;
                    if seed_if_empty
                        && ctx.store.folders.iter().all(|f| f.apps.is_empty())
                        && !ctx.installed.is_empty()
                    {
                        let snapshot = ctx.installed.clone();
                        ctx.store.seed_from_installed(&snapshot, pt);
                        persist(&ctx.store);
                    }
                    ctx.sync_ui(&u);
                }
            });
        });
    });
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let had_saved = load_store();
    let is_first_run = had_saved.is_none();
    let store = had_saved.unwrap_or_default();

    let mut ctx = Ctx {
        store,
        installed: Vec::new(),
        icons: HashMap::new(),
        open_folder_id: String::new(),
        search_query: String::new(),
        scanned: false,
        scanning: false,
    };
    ctx.sync_ui(ui);
    CTX.with(|c| *c.borrow_mut() = Some(ctx));

    if is_first_run {
        ensure_scanned(ui, true);
    }

    let g = ui.global::<AppFoldersState>();
    {
        let sh = shell.clone();
        g.on_focus_input(move |on| sh.set_text_focus(on));
    }
    {
        let weak = ui.as_weak();
        g.on_open_folder(move |id| {
            let Some(u) = weak.upgrade() else { return };
            u.global::<AppFoldersState>().set_adding_apps(false);
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    ctx.open_folder_id = id.to_string();
                    ctx.search_query.clear();
                    ctx.sync_ui(&u);
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_close_popover(move || {
            let Some(u) = weak.upgrade() else { return };
            u.global::<AppFoldersState>().set_adding_apps(false);
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    ctx.open_folder_id.clear();
                    ctx.search_query.clear();
                    ctx.sync_ui(&u);
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_start_new_folder(move || {
            let Some(u) = weak.upgrade() else { return };
            u.global::<AppFoldersState>().set_adding_apps(false);
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    ctx.open_folder_id = "__new__".into();
                    ctx.sync_ui(&u);
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_create_folder(move |name| {
            let Some(u) = weak.upgrade() else { return };
            let created = CTX.with(|c| {
                let mut b = c.borrow_mut();
                let ctx = b.as_mut()?;
                let id = ctx.store.create_folder(name.as_str())?;
                persist(&ctx.store);
                ctx.open_folder_id = id.clone();
                ctx.sync_ui(&u);
                Some(id)
            });
            if created.is_some() {
                u.global::<AppFoldersState>().set_adding_apps(true);
                ensure_scanned(&u, false);
            }
        });
    }
    {
        let weak = ui.as_weak();
        g.on_rename_folder(move |id, name| {
            let Some(u) = weak.upgrade() else { return };
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    if ctx.store.rename_folder(id.as_str(), name.as_str()) {
                        persist(&ctx.store);
                        ctx.sync_ui(&u);
                    }
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_delete_folder(move |id| {
            let Some(u) = weak.upgrade() else { return };
            u.global::<AppFoldersState>().set_adding_apps(false);
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    if ctx.store.delete_folder(id.as_str()) {
                        persist(&ctx.store);
                        if ctx.open_folder_id == id.as_str() {
                            ctx.open_folder_id.clear();
                        }
                        ctx.sync_ui(&u);
                    }
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_toggle_add_apps(move || {
            let Some(u) = weak.upgrade() else { return };
            let next = !u.global::<AppFoldersState>().get_adding_apps();
            u.global::<AppFoldersState>().set_adding_apps(next);
            if next {
                ensure_scanned(&u, false);
                CTX.with(|c| {
                    if let Some(ctx) = c.borrow_mut().as_mut() {
                        ctx.sync_installed_list(&u);
                    }
                });
            }
        });
    }
    {
        let weak = ui.as_weak();
        g.on_search_apps(move |q| {
            let Some(u) = weak.upgrade() else { return };
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    ctx.search_query = q.to_string();
                    ctx.sync_installed_list(&u);
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_add_app(move |folder_id, name, path| {
            let Some(u) = weak.upgrade() else { return };
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    if ctx
                        .store
                        .add_app(folder_id.as_str(), name.as_str(), path.as_str())
                    {
                        persist(&ctx.store);
                        ctx.sync_ui(&u);
                    }
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_remove_app(move |folder_id, path| {
            let Some(u) = weak.upgrade() else { return };
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    if ctx.store.remove_app(folder_id.as_str(), path.as_str()) {
                        persist(&ctx.store);
                        ctx.sync_ui(&u);
                    }
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_launch_app(move |path| {
            launch_path(path.as_str());
            if let Some(u) = weak.upgrade() {
                u.global::<AppFoldersState>()
                    .set_open_folder_id(Default::default());
            }
        });
    }

    // Close popover whenever the island closes or navigates away from Home.
    shell.on_view_change(|ui| {
        let nav = ui.global::<crate::Nav>();
        if !nav.get_open() || nav.get_page() != 0 {
            let g = ui.global::<AppFoldersState>();
            if !g.get_open_folder_id().is_empty() {
                g.set_open_folder_id(Default::default());
                g.set_adding_apps(false);
                CTX.with(|c| {
                    if let Some(ctx) = c.borrow_mut().as_mut() {
                        ctx.open_folder_id.clear();
                    }
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_crud_and_deduplication() {
        let mut store = FolderStore::default();
        let fid = store.create_folder("Work").unwrap();
        assert!(store.rename_folder(&fid, "Productivity"));
        assert_eq!(
            store.folders.iter().find(|f| f.id == fid).unwrap().name,
            "Productivity"
        );

        assert!(store.add_app(&fid, "VS Code", r"C:\Apps\Code.lnk"));
        assert!(
            !store.add_app(&fid, "VS Code", r"c:\apps\code.lnk"),
            "duplicate path ignored"
        );
        assert!(store.add_app(&fid, "Figma", r"C:\Apps\Figma.lnk"));
        assert_eq!(
            store
                .folders
                .iter()
                .find(|f| f.id == fid)
                .unwrap()
                .apps
                .len(),
            2
        );

        assert!(store.remove_app(&fid, r"C:\Apps\Code.lnk"));
        assert_eq!(
            store
                .folders
                .iter()
                .find(|f| f.id == fid)
                .unwrap()
                .apps
                .len(),
            1
        );

        let json = serde_json::to_string(&store).unwrap();
        let back: FolderStore = serde_json::from_str(&json).unwrap();
        assert_eq!(back, store);

        assert!(store.delete_folder(&fid));
        assert!(store.folders.iter().all(|f| f.id != fid));
    }

    #[test]
    fn shortcut_filter_and_search_work() {
        assert!(should_skip_shortcut("Uninstall Node.js"));
        assert!(should_skip_shortcut("ReadMe"));
        assert!(!should_skip_shortcut("Visual Studio Code"));
        assert_eq!(app_badge("Visual Studio Code"), "VS");
        assert_eq!(app_badge("Figma"), "FI");

        let apps = vec![
            AppEntry {
                name: "Figma".into(),
                path: "a.lnk".into(),
            },
            AppEntry {
                name: "Firefox".into(),
                path: "b.lnk".into(),
            },
            AppEntry {
                name: "Discord".into(),
                path: "c.lnk".into(),
            },
        ];
        assert_eq!(filter_apps(&apps, "fi").len(), 2);
        assert_eq!(filter_apps(&apps, "disc").len(), 1);
        assert_eq!(filter_apps(&apps, "").len(), 3);
    }
}
