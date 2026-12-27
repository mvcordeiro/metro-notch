//! Desktop wallpaper that follows light / dark (Settings > Appearance). Off until the user turns it on.
//! Empty slots use the pair that ships with Windows; picked images are copied into the data folder. The wallpaper that
//! was there before is saved when sync is turned on and put back when it is turned off. Nothing here polls: `sync` runs
//! when the scheme or the settings change.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer, Weak};
use windows::core::{w, PCWSTR};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::appearance::Cfg;
use crate::settings::{data_dir, t};
use crate::shell::Shell;
use crate::{Appearance, MainWindow, Settings};

/// What this app did to the desktop, kept across restarts so a wallpaper the user sets by hand survives until the next
/// light / dark switch.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
struct State {
    /// The wallpaper to give back.
    before: String,
    applied: String,
}

fn state_path() -> PathBuf {
    data_dir().join("wallpaper.toml")
}

fn load() -> Option<State> {
    toml::from_str(&std::fs::read_to_string(state_path()).ok()?).ok()
}

fn save(s: &State) {
    if let Ok(x) = toml::to_string(s) {
        let _ = std::fs::write(state_path(), x);
    }
}

/// Windows ships a light and a dark wallpaper; older versions only have the first.
fn stock(light: bool) -> PathBuf {
    let dir = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join("Web\\Wallpaper\\Windows");
    let dark = dir.join("img19.jpg");
    if light || !dark.exists() {
        dir.join("img0.jpg")
    } else {
        dark
    }
}

fn target(c: &Cfg, light: bool) -> PathBuf {
    let own = PathBuf::from(if light {
        &c.wallpaper_light
    } else {
        &c.wallpaper_dark
    });
    if own.is_file() {
        own
    } else {
        stock(light)
    }
}

fn current() -> Option<String> {
    let mut buf = [0u16; 1024];
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?
    };
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    Some(String::from_utf16_lossy(&buf[..n]))
}

fn set(path: &str) -> bool {
    let mut p = crate::win::wide(path);
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(p.as_mut_ptr().cast()),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .is_ok()
    }
}

/// Slideshows and Spotlight hand out a file that Windows overwrites later, so keep a copy of the image itself.
fn keep_copy(path: &str) -> String {
    let src = Path::new(path);
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("jpg");
    let dst = data_dir().join(format!("wallpaper-before.{ext}"));
    match std::fs::copy(src, &dst) {
        Ok(_) => dst.to_string_lossy().into_owned(),
        Err(_) => path.to_string(),
    }
}

/// What to do for the current settings: the wallpaper to set, and the state to remember (None = forget it).
fn plan(
    on: bool,
    want: &str,
    state: Option<State>,
    now: impl FnOnce() -> String,
) -> (Option<String>, Option<State>) {
    match (on, state) {
        (false, None) => (None, None),
        (false, Some(s)) => (Some(s.before), None),
        (true, Some(s)) if s.applied == want => (None, Some(s)),
        (true, Some(s)) => (
            Some(want.into()),
            Some(State {
                applied: want.into(),
                ..s
            }),
        ),
        (true, None) => (
            Some(want.into()),
            Some(State {
                before: now(),
                applied: want.into(),
            }),
        ),
    }
}

/// A second copy of the app (scripts/sandbox.ps1) must not fight the installed one over the desktop.
pub fn is_sandbox() -> bool {
    std::env::var_os("NOTCH_ALLOW_MULTI").is_some()
}

pub fn sync(c: &Cfg, light: bool) {
    if is_sandbox() {
        return;
    }
    let state = load();
    if !c.sync_wallpaper && state.is_none() {
        return;
    }
    let want = target(c, light).to_string_lossy().into_owned();
    let (wallpaper, next) = plan(c.sync_wallpaper, &want, state.clone(), || {
        current().map(|p| keep_copy(&p)).unwrap_or_default()
    });
    if next != state {
        match &next {
            Some(s) => save(s),
            None => {
                let _ = std::fs::remove_file(state_path());
            }
        }
    }
    if let Some(p) = wallpaper {
        // Explorer decodes the image before this returns.
        std::thread::spawn(move || set(&p));
    }
}

fn pick() -> Option<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let name = crate::win::wide(t("Images", "Imagens"));
        let _ = d.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: PCWSTR(name.as_ptr()),
            pszSpec: w!("*.jpg;*.jpeg;*.png"),
        }]);
        let _ = d.SetOptions(FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
        d.Show(None).ok()?;
        let name = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as _));
        path.map(PathBuf::from)
    }
}

/// Copy a picked image into the data folder. The name carries the time so a new image is a new path.
fn import(src: &Path, light: bool) -> Option<PathBuf> {
    let dir = data_dir().join("wallpapers");
    std::fs::create_dir_all(&dir).ok()?;
    let slot = if light { "light-" } else { "dark-" };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    let ext = src.extension()?.to_str()?.to_lowercase();
    let dst = dir.join(format!("{slot}{stamp}.{ext}"));
    std::fs::copy(src, &dst).ok()?;
    for old in std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()) {
        if old != dst
            && old
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(slot))
        {
            let _ = std::fs::remove_file(old);
        }
    }
    Some(dst)
}

fn thumbnail(path: &Path) -> Option<SharedPixelBuffer<Rgb8Pixel>> {
    let img = image::open(path)
        .ok()?
        .resize_to_fill(320, 180, image::imageops::FilterType::Triangle)
        .to_rgb8();
    Some(SharedPixelBuffer::clone_from_slice(
        img.as_raw(),
        img.width(),
        img.height(),
    ))
}

fn show_previews(ui: &MainWindow) {
    let c = crate::appearance::read(ui);
    for light in [true, false] {
        let (path, w) = (target(&c, light), ui.as_weak());
        std::thread::spawn(move || {
            let Some(px) = thumbnail(&path) else { return };
            let _ = w.upgrade_in_event_loop(move |ui| {
                let a = ui.global::<Appearance>();
                let img = Image::from_rgb8(px);
                if light {
                    a.set_preview_light(img)
                } else {
                    a.set_preview_dark(img)
                }
            });
        });
    }
}

fn set_slot(ui: &MainWindow, light: bool, path: &str) {
    let a = ui.global::<Appearance>();
    if light {
        a.set_wallpaper_light(path.into())
    } else {
        a.set_wallpaper_dark(path.into())
    }
    ui.global::<Settings>().invoke_changed();
    show_previews(ui);
}

pub fn init(ui: &MainWindow, _shell: &Shell) {
    let a = ui.global::<Appearance>();
    let on = |f: fn(&MainWindow, bool)| {
        let w: Weak<MainWindow> = ui.as_weak();
        move |light: bool| {
            if let Some(ui) = w.upgrade() {
                f(&ui, light);
            }
        }
    };
    let previews = on(|ui, _| show_previews(ui));
    a.on_load_previews(move || previews(true));
    a.on_clear_wallpaper(on(|ui, light| set_slot(ui, light, "")));
    a.on_pick_wallpaper(on(|ui, light| {
        let w = ui.as_weak();
        std::thread::spawn(move || {
            let Some(path) = pick().and_then(|p| import(&p, light)) else {
                return;
            };
            let _ =
                w.upgrade_in_event_loop(move |ui| set_slot(&ui, light, &path.to_string_lossy()));
        });
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(before: &str, applied: &str) -> Option<State> {
        Some(State {
            before: before.into(),
            applied: applied.into(),
        })
    }

    #[test]
    fn turning_on_remembers_what_was_there() {
        assert_eq!(
            plan(true, "day", None, || "mine".into()),
            (Some("day".into()), st("mine", "day"))
        );
    }

    #[test]
    fn a_switch_changes_it_once_and_leaves_manual_changes_alone() {
        assert_eq!(
            plan(true, "night", st("mine", "day"), || unreachable!()),
            (Some("night".into()), st("mine", "night"))
        );
        assert_eq!(
            plan(true, "night", st("mine", "night"), || unreachable!()),
            (None, st("mine", "night"))
        );
    }

    #[test]
    fn turning_off_gives_the_old_one_back() {
        assert_eq!(
            plan(false, "day", st("mine", "day"), || unreachable!()),
            (Some("mine".into()), None)
        );
        assert_eq!(plan(false, "day", None, || unreachable!()), (None, None));
    }

    #[test]
    fn missing_images_fall_back_to_the_windows_pair() {
        let mut c = Cfg::default();
        c.wallpaper_dark = "Z:\\gone.jpg".into();
        assert_eq!(target(&c, false), stock(false));
        assert_eq!(target(&c, true), stock(true));
    }
}
