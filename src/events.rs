//! System-event pills in the closed notch (Bluetooth, Wi-Fi, USB drives) plus hiding the native volume /
//! brightness flyout. Everything is event driven: WinRT watchers and WM_DEVICECHANGE wake the app; timers
//! only exist while a pill (or a short native-flyout sweep) is active.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode, Weak};
use windows::core::{Interface, BOOL, HSTRING, PWSTR};
use windows::Devices::Enumeration::*;
use windows::Foundation::{IPropertyValue, IReference, TypedEventHandler};
use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_collections::{IIterable, IMapView};

use crate::settings::t;
use crate::shell::Shell;
use crate::{Appearance, EventPill, MainWindow};

pub static BT_ON: AtomicBool = AtomicBool::new(true);
pub static WIFI_ON: AtomicBool = AtomicBool::new(true);
pub static USB_ON: AtomicBool = AtomicBool::new(true);
pub static REPLACE_OSD: AtomicBool = AtomicBool::new(true);

#[derive(Clone)]
struct Ev {
    icon: i32,
    off: bool,
    title: String,
    status: String,
    ms: u64,
}

thread_local! {
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    static QUEUE: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static HIDE_T: Timer = Timer::default();
    static GAP_T: Timer = Timer::default();
    static TEST_T: Timer = Timer::default();
    static OSD_T: Vec<Timer> = (0..9).map(|_| Timer::default()).collect();
    static BT: RefCell<Option<(DeviceWatcher, Arc<AtomicBool>)>> = const { RefCell::new(None) };
    static NET: RefCell<Option<(NetworkStatusChangedEventHandler, i64)>> = const { RefCell::new(None) };
    static LABELS: RefCell<HashMap<u32, String>> = RefCell::new(HashMap::new());
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    SHELL.with(|s| *s.borrow_mut() = Some(shell.clone()));
    let sh = shell.clone();
    // Dev/screenshot aid: NOTCH_TEST_EVENT=<0|1|2> shows that sample pill shortly after start-up.
    if let Some(k) = std::env::var("NOTCH_TEST_EVENT")
        .ok()
        .and_then(|v| v.parse::<i32>().ok())
    {
        let u = ui.as_weak();
        Timer::single_shot(Duration::from_millis(2500), move || {
            if let Some(u) = u.upgrade() {
                u.global::<EventPill>().invoke_test(k);
            }
        });
    }
    ui.global::<EventPill>().on_test(move |kind| {
        // The pill lives on the closed notch: close the island first so the test is visible.
        if sh.is_open() {
            sh.close();
        }
        TEST_T.with(|tm| {
            tm.start(
                TimerMode::SingleShot,
                Duration::from_millis(700),
                move || {
                    let ev = match kind {
                        0 => bt_event(t("Sample headphones", "Fone de exemplo"), 0, true, Some(80)),
                        1 => wifi_event("Home Wi-Fi"),
                        _ => usb_event('E', "USB DISK", true),
                    };
                    enqueue(ev, true);
                },
            )
        });
    });
}

pub fn apply(ui: &MainWindow, c: &crate::hud::Cfg) {
    BT_ON.store(c.bluetooth, Relaxed);
    WIFI_ON.store(c.wifi, Relaxed);
    USB_ON.store(c.usb, Relaxed);
    REPLACE_OSD.store(c.replace_osd, Relaxed);
    BT.with(|b| {
        if !c.bluetooth {
            if let Some((w, alive)) = b.borrow_mut().take() {
                alive.store(false, Relaxed);
                let _ = w.Stop();
            }
        } else if b.borrow().is_none() {
            *b.borrow_mut() = start_bt(ui.as_weak());
        }
    });
    NET.with(|n| {
        if !c.wifi {
            if let Some((h, tok)) = n.borrow_mut().take() {
                let _ = NetworkInformation::RemoveNetworkStatusChanged(tok);
                drop(h);
            }
        } else if n.borrow().is_none() {
            *n.borrow_mut() = start_net(ui.as_weak());
        }
    });
}

// ---------- queue / presentation ----------

fn enqueue(ev: Ev, force: bool) {
    let Some(sh) = SHELL.with(|s| s.borrow().clone()) else {
        return;
    };
    if !force {
        // Hidden display mode: nothing to draw on.
        let Some(ui) = sh.ui_handle() else { return };
        if ui.global::<Appearance>().get_mode() == 3 {
            return;
        }
    }
    QUEUE.with(|q| {
        let mut q = q.borrow_mut();
        if q.len() >= 3 {
            q.pop_front();
        }
        q.push_back(ev);
    });
    if !BUSY.with(|b| b.get()) {
        next();
    }
}

fn next() {
    let Some(ev) = QUEUE.with(|q| q.borrow_mut().pop_front()) else {
        BUSY.with(|b| b.set(false));
        return;
    };
    let Some(sh) = SHELL.with(|s| s.borrow().clone()) else {
        return;
    };
    let Some(ui) = sh.ui_handle() else { return };
    BUSY.with(|b| b.set(true));
    let w = (76.0
        + ev.title.chars().count() as f32 * 8.4
        + ev.status.chars().count() as f32 * 7.6
        + 12.0)
        .clamp(220.0, 440.0);
    let p = ui.global::<EventPill>();
    p.set_icon(ev.icon);
    p.set_off(ev.off);
    p.set_title(ev.title.into());
    p.set_status(ev.status.into());
    p.set_pill_w(w);
    sh.set_closed_extra(2, Some((w + 8.0, 36.0)));
    p.set_show(true);
    let weak = ui.as_weak();
    HIDE_T.with(|h| {
        h.start(
            TimerMode::SingleShot,
            Duration::from_millis(ev.ms),
            move || {
                if let Some(ui) = weak.upgrade() {
                    ui.global::<EventPill>().set_show(false);
                }
                GAP_T.with(|g| {
                    g.start(TimerMode::SingleShot, Duration::from_millis(450), || {
                        if let Some(sh) = SHELL.with(|s| s.borrow().clone()) {
                            sh.set_closed_extra(2, None);
                        }
                        next();
                    })
                });
            },
        )
    });
}

// ---------- Bluetooth ----------

fn bt_event(name: &str, icon: i32, connected: bool, battery: Option<u8>) -> Ev {
    let mut status = if connected {
        t("Connected", "Conectado").to_string()
    } else {
        t("Disconnected", "Desconectado").to_string()
    };
    if let (true, Some(b)) = (connected, battery) {
        status = format!("{status} · {b}%");
    }
    Ev {
        icon,
        off: !connected,
        title: name.to_string(),
        status,
        ms: 3000,
    }
}

fn bt_icon(name: &str, major: Option<u32>, minor: Option<u32>) -> i32 {
    match (major, minor) {
        (Some(4), Some(m)) => return if matches!(m, 5 | 14 | 16) { 1 } else { 0 }, // audio/video: loudspeaker/portable/hifi vs headsets
        (Some(5), Some(m)) => {
            return if m & 0x40 != 0 {
                3
            } else if m & 0x80 != 0 {
                2
            } else {
                4
            }
        }
        _ => {}
    }
    let n = name.to_lowercase();
    let has = |ks: &[&str]| ks.iter().any(|k| n.contains(k));
    if has(&[
        "headphone",
        "headset",
        "buds",
        "airpods",
        "earbud",
        "earphone",
        "wh-",
        "wf-",
        "fone",
    ]) {
        0
    } else if has(&[
        "speaker", "soundbar", "boom", "charge ", "flip", "echo", "caixa", "som",
    ]) {
        1
    } else if has(&["mouse", "mx master", "mx anywhere", "trackpad"]) {
        2
    } else if has(&["keyboard", "keys", "teclado"]) {
        3
    } else {
        4
    }
}

fn get_val<T: windows::core::RuntimeType + 'static>(
    m: &IMapView<HSTRING, windows::core::IInspectable>,
    key: &str,
) -> Option<T> {
    let v = m.Lookup(&HSTRING::from(key)).ok()?;
    v.cast::<IReference<T>>().ok()?.Value().ok()
}

fn get_num(m: &IMapView<HSTRING, windows::core::IInspectable>, key: &str) -> Option<u32> {
    let v = m.Lookup(&HSTRING::from(key)).ok()?;
    let pv = v.cast::<IPropertyValue>().ok()?;
    pv.GetUInt32()
        .ok()
        .or_else(|| pv.GetUInt8().ok().map(|b| b as u32))
        .or_else(|| pv.GetInt32().ok().map(|i| i as u32))
}

struct Dev {
    name: String,
    connected: bool,
    icon: i32,
    battery: Option<u8>,
}

const K_CONN: &str = "System.Devices.Aep.IsConnected";
const K_PAIRED: &str = "System.Devices.Aep.IsPaired";
const K_MAJOR: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
const K_MINOR: &str = "System.Devices.Aep.Bluetooth.Cod.Minor";
const K_BATT: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

fn start_bt(weak: Weak<MainWindow>) -> Option<(DeviceWatcher, Arc<AtomicBool>)> {
    let filter = HSTRING::from("(System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\") OR (System.Devices.Aep.ProtocolId:=\"{bb7bb05e-5972-42b5-94fc-76eaa7084d49}\")");
    let props: Vec<HSTRING> = [K_CONN, K_PAIRED, K_MAJOR, K_MINOR, K_BATT]
        .iter()
        .map(|s| HSTRING::from(*s))
        .collect();
    let props = IIterable::<HSTRING>::from(props);
    let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        &filter,
        &props,
        DeviceInformationKind::AssociationEndpoint,
    )
    .ok()?;
    let alive = Arc::new(AtomicBool::new(true));
    let ready = Arc::new(AtomicBool::new(false));
    let devs: Arc<Mutex<HashMap<String, Dev>>> = Arc::new(Mutex::new(HashMap::new()));

    let (d, a) = (devs.clone(), alive.clone());
    w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(
        move |_, info| {
            if !a.load(Relaxed) {
                return Ok(());
            }
            let Some(info) = info.as_ref() else {
                return Ok(());
            };
            let Ok(p) = info.Properties() else {
                return Ok(());
            };
            if get_val::<bool>(&p, K_PAIRED) != Some(true) {
                return Ok(());
            }
            let name = info.Name().map(|n| n.to_string()).unwrap_or_default();
            let icon = bt_icon(&name, get_num(&p, K_MAJOR), get_num(&p, K_MINOR));
            let dev = Dev {
                name,
                connected: get_val::<bool>(&p, K_CONN).unwrap_or(false),
                icon,
                battery: get_val::<u8>(&p, K_BATT),
            };
            d.lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(info.Id().map(|i| i.to_string()).unwrap_or_default(), dev);
            Ok(())
        },
    ))
    .ok()?;

    let (d, a, r, wk) = (devs.clone(), alive.clone(), ready.clone(), weak.clone());
    w.Updated(
        &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, upd| {
            if !a.load(Relaxed) || !r.load(Relaxed) {
                return Ok(());
            }
            let Some(upd) = upd.as_ref() else {
                return Ok(());
            };
            let (Ok(id), Ok(p)) = (upd.Id(), upd.Properties()) else {
                return Ok(());
            };
            let mut g = d.lock().unwrap_or_else(|e| e.into_inner());
            let Some(dev) = g.get_mut(&id.to_string()) else {
                return Ok(());
            };
            if let Some(b) = get_val::<u8>(&p, K_BATT) {
                dev.battery = Some(b);
            }
            let Some(conn) = get_val::<bool>(&p, K_CONN) else {
                return Ok(());
            };
            if conn == dev.connected {
                return Ok(());
            }
            dev.connected = conn;
            let (name, icon, batt) = (dev.name.clone(), dev.icon, dev.battery);
            drop(g);
            let _ = wk.upgrade_in_event_loop(move |_| {
                if BT_ON.load(Relaxed) {
                    enqueue(bt_event(&name, icon, conn, batt), false);
                }
            });
            Ok(())
        }),
    )
    .ok()?;

    let (d, a) = (devs.clone(), alive.clone());
    w.Removed(
        &TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, upd| {
            if a.load(Relaxed) {
                if let Some(Ok(id)) = upd.as_ref().map(|u| u.Id()) {
                    d.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id.to_string());
                }
            }
            Ok(())
        }),
    )
    .ok()?;

    let r = ready.clone();
    w.EnumerationCompleted(&TypedEventHandler::<
        DeviceWatcher,
        windows::core::IInspectable,
    >::new(move |_, _| {
        r.store(true, Relaxed);
        Ok(())
    }))
    .ok()?;
    w.Start().ok()?;
    Some((w, alive))
}

// ---------- Wi-Fi ----------

fn wifi_event(ssid: &str) -> Ev {
    Ev {
        icon: 5,
        off: false,
        title: ssid.to_string(),
        status: t("Connected", "Conectado").to_string(),
        ms: 3000,
    }
}

fn current_ssid() -> Option<String> {
    let p = NetworkInformation::GetInternetConnectionProfile().ok()?;
    if !p.IsWlanConnectionProfile().unwrap_or(false) {
        return None;
    }
    p.ProfileName()
        .ok()
        .map(|n| n.to_string())
        .filter(|n| !n.is_empty())
}

fn start_net(weak: Weak<MainWindow>) -> Option<(NetworkStatusChangedEventHandler, i64)> {
    let last = Arc::new(Mutex::new(current_ssid()));
    let h = NetworkStatusChangedEventHandler::new(move |_| {
        let now = current_ssid();
        let mut l = last.lock().unwrap_or_else(|e| e.into_inner());
        if *l != now {
            *l = now.clone();
            if let Some(s) = now {
                let _ = weak.upgrade_in_event_loop(move |_| {
                    if WIFI_ON.load(Relaxed) {
                        enqueue(wifi_event(&s), false);
                    }
                });
            }
        }
        Ok(())
    });
    let tok = NetworkInformation::NetworkStatusChanged(&h).ok()?;
    Some((h, tok))
}

// ---------- USB / volumes ----------

fn usb_event(letter: char, label: &str, arrived: bool) -> Ev {
    let name = if label.is_empty() {
        t("Drive", "Unidade").to_string()
    } else {
        label.to_string()
    };
    Ev {
        icon: 6,
        off: !arrived,
        title: format!("{name} ({letter}:)"),
        status: if arrived {
            t("Connected", "Conectado").to_string()
        } else {
            t("Removed", "Removido").to_string()
        },
        ms: 3000,
    }
}

/// WM_DEVICECHANGE volume arrival / removal. `mask` has one bit per drive letter.
pub fn on_volume(mask: u32, arrived: bool) {
    if !USB_ON.load(Relaxed) {
        return;
    }
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let label = if arrived {
            let root: Vec<u16> = format!("{letter}:\\")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let kind = unsafe { GetDriveTypeW(windows::core::PCWSTR(root.as_ptr())) };
            if kind == 4 || kind == 5 {
                continue; // network / optical
            }
            let mut buf = [0u16; 64];
            let ok = unsafe {
                GetVolumeInformationW(
                    windows::core::PCWSTR(root.as_ptr()),
                    Some(&mut buf),
                    None,
                    None,
                    None,
                    None,
                )
                .is_ok()
            };
            let l = if ok {
                String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)])
            } else {
                String::new()
            };
            LABELS.with(|m| m.borrow_mut().insert(i, l.clone()));
            l
        } else {
            LABELS
                .with(|m| m.borrow_mut().remove(&i))
                .unwrap_or_default()
        };
        enqueue(usb_event(letter, &label, arrived), false);
    }
}

// ---------- native volume / brightness flyout ----------

/// Called when our own volume / brightness pill is shown. Sweeps for the native Windows flyout a few times
/// right after the key press and hides it (SWP_HIDEWINDOW only: explorer is never touched otherwise).
pub fn suppress_native_osd() {
    if !REPLACE_OSD.load(Relaxed) {
        return;
    }
    const AT: [u64; 9] = [0, 40, 90, 160, 260, 400, 600, 900, 1400];
    OSD_T.with(|ts| {
        for (tm, ms) in ts.iter().zip(AT) {
            tm.stop();
            tm.start(
                TimerMode::SingleShot,
                Duration::from_millis(ms.max(1)),
                hide_native_osd,
            );
        }
    });
}

fn exe_is_explorer(pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut buf = [0u16; 260];
        let mut n = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(h, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut n)
                .is_ok();
        let _ = CloseHandle(h);
        ok && String::from_utf16_lossy(&buf[..n as usize])
            .to_lowercase()
            .ends_with("\\explorer.exe")
    }
}

unsafe extern "system" fn osd_enum(hwnd: HWND, lp: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() {
        return TRUE;
    }
    let mut cls = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut cls) as usize;
    let cls = String::from_utf16_lossy(&cls[..n]);
    if cls != "NativeHWNDHost" && cls != "XamlExplorerHostIslandWindow" {
        return TRUE;
    }
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() {
        return TRUE;
    }
    // The flyout is a small window near the top of the screen; never touch big windows (taskbar, search, ...).
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w > 800 || h > 300 || r.top > 300 || r.top < -50 {
        return TRUE;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || !exe_is_explorer(pid) {
        return TRUE;
    }
    let _ = SetWindowPos(
        hwnd,
        None,
        0,
        0,
        0,
        0,
        SWP_HIDEWINDOW
            | SWP_NOMOVE
            | SWP_NOSIZE
            | SWP_NOZORDER
            | SWP_NOACTIVATE
            | SWP_ASYNCWINDOWPOS,
    );
    let cnt = lp.0 as *mut u32;
    *cnt += 1;
    TRUE
}

fn hide_native_osd() {
    let mut count = 0u32;
    unsafe {
        let _ = EnumWindows(Some(osd_enum), LPARAM(&mut count as *mut u32 as isize));
    }
}
