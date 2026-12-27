//! Thin Win32 helpers: window styles, positioning, mouse tracking, tray, hotkey, hooks.
use std::cell::RefCell;
use std::rc::Rc;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, RGN_OR,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WinEvent {
    MouseMove, // every WM_MOUSEMOVE over the window (the shell tests it against the visible shape)
    MouseLeave,
    Hotkey,
    TrayLeft,
    TrayRight,
    DisplayChange,
    ThemeChanged,
    TimeOrResume,
    ForegroundChanged,
    PowerStatus,
    Brightness(u32),   // percent
    Volume(u32, bool), // drive-letter mask, arrived (false = removed): WM_DEVICECHANGE
    Press,             // left button down
    Click,             // left button up
    MiddleClick,
    Drop, // files dropped; take them with `take_dropped()`
    CaptureLost,
}

pub const NO_WINDOW: u32 = 0x0800_0000;
pub const MENU_SETTINGS: u32 = 1;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn shell_open(target: &str, params: &str) {
    let target_w = wide(target);
    let params_w = wide(params);
    let params_ptr = if params.is_empty() {
        PCWSTR::null()
    } else {
        PCWSTR(params_w.as_ptr())
    };
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(target_w.as_ptr()),
            params_ptr,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
pub const MENU_PAUSE: u32 = 2;
pub const MENU_QUIT: u32 = 3;
pub const MENU_TOUR: u32 = 4;
pub const MENU_PIN: u32 = 5;
/// GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS
const BRIGHTNESS_GUID: windows::core::GUID =
    windows::core::GUID::from_u128(0xaded5e82_b909_4619_9949_f5d71dac0bcb);
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_TRAY: u32 = WM_APP + 1;
const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const WINEVENT_OUTOFCONTEXT: u32 = 0;

type Handler = Rc<dyn Fn(WinEvent)>;
/// Wheel handler: (delta in 120ths, horizontal) -> true when consumed.
type WheelHandler = Rc<dyn Fn(i32, bool) -> bool>;
thread_local! {
    static HANDLER: RefCell<Option<Handler>> = RefCell::new(None);
    static ORIG: RefCell<isize> = RefCell::new(0);
    static TRACKING: RefCell<bool> = RefCell::new(false);
    static OUR_HWND: RefCell<isize> = RefCell::new(0);
    static LAST_RECT: std::cell::Cell<Option<(i32, i32, i32)>> = const { std::cell::Cell::new(None) };
    static PAUSED: RefCell<bool> = RefCell::new(false);
    static WHEEL: RefCell<Option<WheelHandler>> = RefCell::new(None);
    static DROPPED: RefCell<Vec<String>> = RefCell::new(Vec::new());
    static TASKBAR_CREATED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn should_block_syscommand(wparam: usize) -> bool {
    let cmd = (wparam & 0xFFF0) as u32;
    cmd == SC_CLOSE || cmd == SC_MINIMIZE
}

pub fn set_wheel_handler(h: WheelHandler) {
    WHEEL.with(|w| *w.borrow_mut() = Some(h));
}

/// Files received by the last WM_DROPFILES.
pub fn take_dropped() -> Vec<String> {
    DROPPED.with(|d| std::mem::take(&mut *d.borrow_mut()))
}

/// Power status: (on AC, charging, percent 0..=100 or None when there is no battery).
pub fn power_status() -> (bool, bool, Option<i32>) {
    let mut s = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    unsafe {
        if windows::Win32::System::Power::GetSystemPowerStatus(&mut s).is_err() {
            return (false, false, None);
        }
    }
    let pct = if s.BatteryFlag & 128 != 0 || s.BatteryLifePercent == 255 {
        None
    } else {
        Some(s.BatteryLifePercent as i32)
    };
    (s.ACLineStatus == 1, s.BatteryFlag & 8 != 0, pct)
}

fn emit(e: WinEvent) {
    let h = HANDLER.with(|h| h.borrow().clone());
    if let Some(h) = h {
        h(e);
    }
}

pub fn find_main() -> Option<HWND> {
    // Another Metro Notch may be running (a sandbox next to the installed one): take our own window only.
    unsafe {
        let mut after = None;
        while let Ok(h) = FindWindowExW(None, after, PCWSTR::null(), w!("Metro Notch")) {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == std::process::id() {
                return Some(h);
            }
            after = Some(h);
        }
        None
    }
}

/// Tool window, topmost, never activates, never in the taskbar / Alt-Tab.
/// The extended style is changed while the window is hidden so the shell drops any taskbar button it already made.
pub fn apply_styles(hwnd: HWND) {
    unsafe {
        let was_visible = IsWindowVisible(hwnd).as_bool();
        if was_visible {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let ex = (ex
            | (WS_EX_TOOLWINDOW.0 as isize)
            | (WS_EX_NOACTIVATE.0 as isize)
            | (WS_EX_TOPMOST.0 as isize))
            & !(WS_EX_APPWINDOW.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        if was_visible {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

/// Allow (or forbid) the window to take keyboard focus, for text fields.
pub fn set_focusable(hwnd: HWND, on: bool) {
    unsafe {
        let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if on {
            ex &= !(WS_EX_NOACTIVATE.0 as isize);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
            let _ = SetForegroundWindow(hwnd);
        } else {
            ex |= WS_EX_NOACTIVATE.0 as isize;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
        }
    }
}

/// The primary monitor without the taskbar, physical px.
pub fn work_area() -> RECT {
    unsafe {
        let mut r = RECT::default();
        if SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut r as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && r.right > r.left
        {
            r
        } else {
            RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            }
        }
    }
}

pub fn set_capture(hwnd: HWND, on: bool) {
    unsafe {
        if on {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
        } else if windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == hwnd {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
        }
    }
}

pub fn left_button_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

/// Place the window, physical px.
pub fn place(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_ok()
            && (r.left, r.top, r.right - r.left, r.bottom - r.top) == (x, y, w, h)
        {
            return;
        }
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
    }
}

/// Limit the window to `rects` (logical px at `scale`): outside them it neither draws nor takes the mouse.
pub fn set_region(hwnd: HWND, rects: &[crate::dock::Rect], scale: f32) {
    unsafe {
        let all = CreateRectRgn(0, 0, 0, 0);
        for r in rects {
            let one = CreateRectRgn(
                (r.x * scale).floor() as i32,
                (r.y * scale).floor() as i32,
                ((r.x + r.w) * scale).ceil() as i32,
                ((r.y + r.h) * scale).ceil() as i32,
            );
            let _ = CombineRgn(Some(all), Some(all), Some(one), RGN_OR);
            let _ = DeleteObject(one.into());
        }
        // The system owns the region from here on.
        let _ = SetWindowRgn(hwnd, Some(all), true);
    }
}

/// HKCU Personalize\AppsUseLightTheme (true = apps use the light theme).
pub fn apps_use_light_theme() -> bool {
    unsafe {
        let mut v: u32 = 0;
        let mut sz = 4u32;
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as *mut _),
            Some(&mut sz),
        );
        r.is_ok() && v != 0
    }
}

pub fn show(hwnd: HWND, visible: bool) {
    unsafe {
        if IsWindowVisible(hwnd).as_bool() == visible {
            return;
        }
        let _ = ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

pub fn set_paused(p: bool) {
    PAUSED.with(|c| *c.borrow_mut() = p);
}

/// True when another app is running full-screen / presenting (shell's notion).
pub fn other_app_fullscreen() -> bool {
    unsafe {
        match SHQueryUserNotificationState() {
            Ok(s) => s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE,
            Err(_) => false,
        }
    }
}

pub fn windows_animations_enabled() -> bool {
    unsafe {
        let mut b = windows::core::BOOL(1);
        let ok = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut b as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        if ok.is_ok() {
            b.as_bool()
        } else {
            true
        }
    }
}

pub fn set_launch_at_startup(on: bool) {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            Some(0),
            KEY_SET_VALUE,
            &mut key,
        )
        .is_err()
        {
            return;
        }
        if on {
            if let Ok(exe) = std::env::current_exe() {
                let val = format!("\"{}\"", exe.display());
                let wide: Vec<u16> = val.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                let _ = RegSetValueExW(key, w!("Notch"), None, REG_SZ, Some(bytes));
            }
        } else {
            let _ = RegDeleteValueW(key, w!("Notch"));
        }
        let _ = RegCloseKey(key);
    }
}

/// Returns true when this process is the first instance.
pub fn single_instance() -> bool {
    if std::env::var_os("NOTCH_ALLOW_MULTI").is_some() {
        return true;
    }
    use windows::Win32::System::Threading::CreateMutexW;
    unsafe {
        match CreateMutexW(None, true, w!("Local\\NotchSingleInstance")) {
            Ok(h) => {
                let already = GetLastError() == ERROR_ALREADY_EXISTS;
                let _ = h; // the mutex handle is deliberately kept open for the process lifetime
                !already
            }
            Err(_) => true,
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let first = TRACKING.with(|t| {
                let was = *t.borrow();
                *t.borrow_mut() = true;
                !was
            });
            if first {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            emit(WinEvent::MouseMove);
        }
        WM_MOUSELEAVE => {
            TRACKING.with(|t| *t.borrow_mut() = false);
            emit(WinEvent::MouseLeave);
        }
        WM_HOTKEY => emit(WinEvent::Hotkey),
        WM_LBUTTONDOWN => emit(WinEvent::Press),
        WM_LBUTTONUP => emit(WinEvent::Click),
        WM_MBUTTONUP => emit(WinEvent::MiddleClick),
        WM_CAPTURECHANGED => emit(WinEvent::CaptureLost),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let h = WHEEL.with(|w| w.borrow().clone());
            if let Some(h) = h {
                if h(delta, msg == WM_MOUSEHWHEEL) {
                    return LRESULT(0);
                }
            }
        }
        WM_CLOSE => return LRESULT(0),
        WM_SYSCOMMAND if should_block_syscommand(wp.0) => return LRESULT(0),
        WM_ENDSESSION if wp.0 != 0 => {
            remove_tray(hwnd);
            let _ = slint::quit_event_loop();
            return LRESULT(0);
        }
        WM_POWERBROADCAST => {
            if wp.0 == 0x12 || wp.0 == 0x07 {
                emit(WinEvent::TimeOrResume);
            }
            if wp.0 == 0xA {
                emit(WinEvent::PowerStatus); // PBT_APMPOWERSTATUSCHANGE
            } else if wp.0 == 0x8013 && lp.0 != 0 {
                // PBT_POWERSETTINGCHANGE: POWERBROADCAST_SETTING { GUID, DataLength, Data[] }
                let p = lp.0 as *const u8;
                let len = *(p.add(16) as *const u32);
                if len >= 4 {
                    let g = *(p as *const windows::core::GUID);
                    if g == BRIGHTNESS_GUID {
                        emit(WinEvent::Brightness(*(p.add(20) as *const u32)));
                    }
                }
            }
        }
        0x0219 => {
            // WM_DEVICECHANGE: DBT_DEVICEARRIVAL 0x8000 / DBT_DEVICEREMOVECOMPLETE 0x8004 for logical volumes.
            if (wp.0 == 0x8000 || wp.0 == 0x8004) && lp.0 != 0 {
                let p = lp.0 as *const u8;
                if *(p.add(4) as *const u32) == 2 && *(p.add(16) as *const u16) & 2 == 0 {
                    emit(WinEvent::Volume(*(p.add(12) as *const u32), wp.0 == 0x8000));
                }
            }
        }
        WM_DROPFILES => {
            let hd = HDROP(wp.0 as *mut _);
            let n = DragQueryFileW(hd, 0xFFFF_FFFF, None);
            let mut v = Vec::new();
            for i in 0..n {
                let len = DragQueryFileW(hd, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                let got = DragQueryFileW(hd, i, Some(&mut buf)) as usize;
                v.push(String::from_utf16_lossy(&buf[..got]));
            }
            DragFinish(hd);
            DROPPED.with(|d| d.borrow_mut().extend(v));
            emit(WinEvent::Drop);
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => emit(WinEvent::DisplayChange),
        WM_TIMECHANGE => emit(WinEvent::TimeOrResume),
        WM_SETTINGCHANGE => {
            let is_theme = lp.0 != 0
                && PCWSTR(lp.0 as *const u16)
                    .to_string()
                    .map(|s| s == "ImmersiveColorSet")
                    .unwrap_or(false);
            emit(if is_theme {
                WinEvent::ThemeChanged
            } else {
                WinEvent::DisplayChange
            });
        }
        WM_TRAY => {
            let ev = (lp.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP {
                emit(WinEvent::TrayLeft);
            } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                emit(WinEvent::TrayRight);
            }
            return LRESULT(0);
        }
        _ => {
            let tc = TASKBAR_CREATED.with(|m| m.get());
            if tc != 0 && msg == tc {
                add_tray(hwnd);
            }
        }
    }
    let orig = ORIG.with(|o| *o.borrow());
    let orig: WNDPROC = std::mem::transmute(orig);
    CallWindowProcW(orig, hwnd, msg, wp, lp)
}

unsafe extern "system" fn fg_hook(
    _h: HWINEVENTHOOK,
    _ev: u32,
    hwnd: HWND,
    _o: i32,
    _c: i32,
    _t: u32,
    _ms: u32,
) {
    let ours = OUR_HWND.with(|o| *o.borrow());
    if hwnd.0 as isize != ours {
        crate::win_controls::remember_foreground(hwnd);
        crate::meeting::foreground(hwnd);
    }
    emit(WinEvent::ForegroundChanged);
}

unsafe extern "system" fn fg_title_changed(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object == OBJID_WINDOW.0 && child == 0 && hwnd == unsafe { GetForegroundWindow() } {
        crate::meeting::foreground(hwnd);
    }
}

/// Subclass the window, register hotkey, tray icon and foreground hook. Events go to `handler`.
pub fn install(hwnd: HWND, handler: Handler) {
    let foreground = unsafe { GetForegroundWindow() };
    if foreground != hwnd {
        crate::win_controls::remember_foreground(foreground);
    }
    HANDLER.with(|h| *h.borrow_mut() = Some(handler));
    OUR_HWND.with(|o| *o.borrow_mut() = hwnd.0 as isize);
    unsafe {
        let orig = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, wndproc as *const () as usize as isize);
        ORIG.with(|o| *o.borrow_mut() = orig);
        // File drops: winit registers an OLE drop target that would swallow WM_DROPFILES.
        let _ = windows::Win32::System::Ole::RevokeDragDrop(hwnd);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) | (WS_EX_ACCEPTFILES.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
        DragAcceptFiles(hwnd, true);
        let _ = windows::Win32::System::Power::RegisterPowerSettingNotification(
            HANDLE(hwnd.0),
            &BRIGHTNESS_GUID,
            REGISTER_NOTIFICATION_FLAGS(0), // DEVICE_NOTIFY_WINDOW_HANDLE
        );
        let _ = RegisterHotKey(Some(hwnd), 1, MOD_WIN | MOD_ALT | MOD_NOREPEAT, 'N' as u32);
        let _ = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(fg_hook),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        let _ = SetWinEventHook(
            EVENT_OBJECT_NAMECHANGE,
            EVENT_OBJECT_NAMECHANGE,
            None,
            Some(fg_title_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        TASKBAR_CREATED.with(|m| m.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
        add_tray(hwnd);
    }
}

unsafe fn make_icon() -> HICON {
    // Same icon as the exe (resource 1, see assets/notch.rc).
    if let Ok(hinst) = GetModuleHandleW(None) {
        if let Ok(h) = LoadImageW(
            Some(hinst.into()),
            PCWSTR(1 as *const u16),
            IMAGE_ICON,
            16,
            16,
            LR_DEFAULTCOLOR,
        ) {
            if !h.is_invalid() {
                return HICON(h.0);
            }
        }
    }
    // 16x16 32bpp: white notch bar on the top edge.
    let (w, h) = (16i32, 16i32);
    let mut xor = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let in_bar = (y < 3 && (2..14).contains(&x))
                || (y < 9 && (4..12).contains(&x) && y >= 3 && false);
            let in_island = y < 9 && (3..13).contains(&x) && (y < 8 || (4..12).contains(&x));
            if in_bar || in_island {
                let i = ((y * w + x) * 4) as usize;
                xor[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
    let and = vec![0u8; (w * h / 8) as usize];
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    CreateIcon(Some(hinst.into()), w, h, 1, 32, and.as_ptr(), xor.as_ptr()).unwrap_or_default()
}

unsafe fn add_tray(hwnd: HWND) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: make_icon(),
        ..Default::default()
    };
    let tip: Vec<u16> = "Metro Notch".encode_utf16().collect();
    nid.szTip[..tip.len()].copy_from_slice(&tip);
    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
}

pub fn remove_tray(hwnd: HWND) {
    unsafe {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Shows the tray menu and returns the chosen command (or None).
pub fn tray_menu(hwnd: HWND, paused: bool, pinned: bool) -> Option<u32> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let w16 = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        let t = crate::settings::t;
        let (settings, tour, pin, pause, quit) = (
            w16(t("Settings", "Ajustes")),
            w16(t("Welcome tour", "Tour de boas-vindas")),
            w16(t("Keep open", "Manter aberto")),
            w16(t("Pause notch", "Pausar o Notch")),
            w16(t("Quit", "Sair")),
        );
        let check = |on: bool| {
            if on {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            }
        };
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            MENU_SETTINGS as usize,
            PCWSTR(settings.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_STRING, MENU_TOUR as usize, PCWSTR(tour.as_ptr()));
        let _ = AppendMenuW(menu, check(pinned), MENU_PIN as usize, PCWSTR(pin.as_ptr()));
        let _ = AppendMenuW(
            menu,
            check(paused),
            MENU_PAUSE as usize,
            PCWSTR(pause.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT as usize, PCWSTR(quit.as_ptr()));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        if cmd.0 > 0 {
            Some(cmd.0 as u32)
        } else {
            None
        }
    }
}

/// Tray balloon notification (works for unpackaged apps without an AppUserModelID).
pub fn balloon(hwnd: HWND, title: &str, body: &str) {
    unsafe {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_INFO,
            ..Default::default()
        };
        let t: Vec<u16> = title.encode_utf16().take(63).collect();
        nid.szInfoTitle[..t.len()].copy_from_slice(&t);
        let b: Vec<u16> = body.encode_utf16().take(255).collect();
        nid.szInfo[..b.len()].copy_from_slice(&b);
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Short system chime.
pub fn chime() {
    unsafe {
        let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
    }
}

/// Timer chime with a chosen tone (0 soft, 1 bell, 2 digital) and volume 0..1: synthesized, played from memory
/// on a short-lived thread (no audio files, nothing left running afterwards).
pub fn chime_tone(kind: i32, volume: f32) {
    let vol = volume.clamp(0.0, 1.0);
    if vol <= 0.0 {
        return;
    }
    std::thread::spawn(move || {
        let wav = tone_wav(kind, vol);
        unsafe {
            use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
            let _ = PlaySoundW(
                windows::core::PCWSTR(wav.as_ptr() as *const u16),
                None,
                SND_MEMORY | SND_NODEFAULT | SND_SYNC,
            );
        }
    });
}

fn tone_wav(kind: i32, vol: f32) -> Vec<u8> {
    const SR: u32 = 44_100;
    let tau = std::f32::consts::TAU;
    let (secs, notes): (f32, Vec<(f32, f32, f32)>) = match kind {
        // (start s, freq Hz, decay s)
        1 => (
            2.2,
            vec![
                (0.0, 880.0, 0.7),
                (0.0, 1760.0 * 1.003, 0.35),
                (0.0, 2349.0, 0.2),
            ],
        ),
        2 => (
            0.9,
            vec![
                (0.0, 1200.0, 0.06),
                (0.25, 1200.0, 0.06),
                (0.5, 1500.0, 0.09),
            ],
        ),
        _ => (
            1.6,
            vec![(0.0, 523.25, 0.5), (0.22, 659.25, 0.5), (0.44, 783.99, 0.7)],
        ),
    };
    let n = (SR as f32 * secs) as usize;
    let mut pcm: Vec<i16> = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / SR as f32;
        let mut v = 0.0f32;
        for &(start, f, d) in &notes {
            if t >= start {
                let tt = t - start;
                let env = (-tt / d).exp() * (1.0 - (-tt * 400.0).exp());
                let s = if kind == 2 {
                    (tau * f * tt).sin().signum() * 0.5
                } else {
                    (tau * f * tt).sin()
                };
                v += s * env * 0.4;
            }
        }
        pcm.push((v.clamp(-1.0, 1.0) * vol * vol * 30_000.0) as i16);
    }
    let data_len = (pcm.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&SR.to_le_bytes());
    b.extend_from_slice(&(SR * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

pub fn user_locale_is_portuguese() -> bool {
    use windows::Win32::Globalization::GetUserDefaultLocaleName;
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
    n > 2 && String::from_utf16_lossy(&buf[..2]).eq_ignore_ascii_case("pt")
}

/// Stands in for the real cursor while `shots.rs` drives the app.
#[cfg(debug_assertions)]
pub static FAKE_CURSOR: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);

/// Cursor on the desktop, physical px.
pub fn cursor_pos() -> Option<(i32, i32)> {
    #[cfg(debug_assertions)]
    if let Some(p) = *FAKE_CURSOR.lock().unwrap() {
        return Some(p);
    }
    unsafe {
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        Some((pt.x, pt.y))
    }
}

/// Cursor relative to the window's top-left, physical px.
pub fn cursor_rel(hwnd: HWND) -> Option<(i32, i32)> {
    let (x, y) = cursor_pos()?;
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r).ok()? };
    Some((x - r.left, y - r.top))
}

/// Installed font family names (sorted, deduplicated, no vertical "@" variants).
pub fn system_fonts() -> Vec<String> {
    use windows::Win32::Graphics::Gdi::*;
    unsafe extern "system" fn cb(
        lf: *const LOGFONTW,
        _tm: *const TEXTMETRICW,
        _ft: u32,
        lp: LPARAM,
    ) -> i32 {
        let out = &mut *(lp.0 as *mut Vec<String>);
        let name = &(*lf).lfFaceName;
        let n = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let s = String::from_utf16_lossy(&name[..n]);
        let l = s.to_lowercase();
        const SKIP: [&str; 14] = [
            "oem",
            "marlett",
            "webdings",
            "wingdings",
            "symbol",
            "mdl2",
            "fluent icons",
            "specialty",
            "fixedsys",
            "modern",
            "small fonts",
            "ms serif",
            "ms sans",
            "system",
        ];
        if !s.is_empty()
            && !s.starts_with('@')
            && !SKIP.iter().any(|k| l.contains(k))
            && l != "terminal"
            && l != "roman"
            && l != "script"
        {
            out.push(s);
        }
        1
    }
    let mut out: Vec<String> = Vec::new();
    unsafe {
        let dc = GetDC(None);
        let mut lf = LOGFONTW::default();
        lf.lfCharSet = DEFAULT_CHARSET;
        EnumFontFamiliesExW(dc, &lf, Some(cb), LPARAM(&mut out as *mut _ as isize), 0);
        ReleaseDC(None, dc);
    }
    out.sort_by_key(|s| s.to_lowercase());
    out.dedup();
    out
}

/// True when the computer runs on mains power.
pub fn plugged_in() -> bool {
    let mut s = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    // SAFETY: Windows fills the struct we own.
    unsafe {
        windows::Win32::System::Power::GetSystemPowerStatus(&mut s).is_ok() && s.ACLineStatus == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_close_and_minimize_syscommands_only() {
        assert!(should_block_syscommand(SC_CLOSE as usize));
        assert!(should_block_syscommand((SC_CLOSE as usize) | 0x0001));
        assert!(should_block_syscommand(SC_MINIMIZE as usize));
        assert!(should_block_syscommand((SC_MINIMIZE as usize) | 0x0002));
        assert!(!should_block_syscommand(0xF170)); // SC_MONITORPOWER
        assert!(!should_block_syscommand(SC_RESTORE as usize));
    }
}
