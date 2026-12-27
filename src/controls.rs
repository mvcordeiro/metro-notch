//! Controls page: volume (IAudioEndpointVolume + change callback), laptop brightness (LCD IOCTL),
//! battery, theme/keep-awake toggles and launcher tools. Event-driven; reads happen only when the page opens.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{ComponentHandle, Weak};
use windows::core::{implement, w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::shell::Shell;
use crate::{ControlsState, CustomAction, MainWindow};

#[implement(IAudioEndpointVolumeCallback)]
struct VolCb(Weak<MainWindow>);

impl IAudioEndpointVolumeCallback_Impl for VolCb_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        if data.is_null() {
            return Ok(());
        }
        let (v, m) = unsafe { ((*data).fMasterVolume, (*data).bMuted.as_bool()) };
        let _ = self.0.upgrade_in_event_loop(move |ui| {
            let g = ui.global::<ControlsState>();
            g.set_volume(v);
            g.set_muted(m);
        });
        Ok(())
    }
}

struct Audio {
    ep: IAudioEndpointVolume,
    cb: IAudioEndpointVolumeCallback,
}
impl Drop for Audio {
    fn drop(&mut self) {
        unsafe {
            let _ = self.ep.UnregisterControlChangeNotify(&self.cb);
        }
    }
}

fn open_audio(weak: Weak<MainWindow>) -> Option<Audio> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        let ep: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None).ok()?;
        let cb: IAudioEndpointVolumeCallback = VolCb(weak).into();
        ep.RegisterControlChangeNotify(&cb).ok()?;
        Some(Audio { ep, cb })
    }
}

// ---- brightness via the laptop panel device (no WMI/PowerShell) ----
const IOCTL_QUERY_SUPPORTED: u32 = 0x230408;
const IOCTL_QUERY_DISPLAY: u32 = 0x230411;
const IOCTL_SET_DISPLAY: u32 = 0x230410;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct DisplayBrightness {
    policy: u8,
    ac: u8,
    dc: u8,
}

fn lcd() -> Option<HANDLE> {
    unsafe {
        CreateFileW(
            w!("\\\\.\\LCD"),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()
    }
}

fn read_brightness() -> Option<f32> {
    let h = lcd()?;
    let mut sup = [0u8; 256];
    let mut n = 0u32;
    let mut cur = DisplayBrightness::default();
    let ok = unsafe {
        DeviceIoControl(
            h,
            IOCTL_QUERY_SUPPORTED,
            None,
            0,
            Some(sup.as_mut_ptr() as *mut _),
            256,
            Some(&mut n),
            None,
        )
        .is_ok()
            && DeviceIoControl(
                h,
                IOCTL_QUERY_DISPLAY,
                None,
                0,
                Some(&mut cur as *mut _ as *mut _),
                3,
                Some(&mut n),
                None,
            )
            .is_ok()
    };
    unsafe {
        let _ = CloseHandle(h);
    }
    if !ok {
        return None;
    }
    let on_ac = unsafe {
        let mut s = SYSTEM_POWER_STATUS::default();
        GetSystemPowerStatus(&mut s).is_ok() && s.ACLineStatus == 1
    };
    Some((if on_ac { cur.ac } else { cur.dc }) as f32 / 100.0)
}

fn write_brightness(v: f32) {
    let Some(h) = lcd() else { return };
    let p = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
    let b = DisplayBrightness {
        policy: 3,
        ac: p,
        dc: p,
    };
    let mut n = 0u32;
    unsafe {
        let _ = DeviceIoControl(
            h,
            IOCTL_SET_DISPLAY,
            Some(&b as *const _ as *const _),
            3,
            None,
            0,
            Some(&mut n),
            None,
        );
        let _ = CloseHandle(h);
    }
}

// ---- theme ----
const PERS: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

fn is_dark() -> bool {
    let mut v = 1u32;
    let mut sz = 4u32;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            PERS,
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as *mut _),
            Some(&mut sz),
        );
    }
    v == 0
}

fn set_dark(dark: bool) {
    let val: u32 = if dark { 0 } else { 1 };
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PERS, None, KEY_SET_VALUE, &mut k).is_ok() {
            for name in [w!("AppsUseLightTheme"), w!("SystemUsesLightTheme")] {
                let _ = RegSetValueExW(k, name, None, REG_DWORD, Some(&val.to_le_bytes()));
            }
            let _ = RegCloseKey(k);
        }
        let mut r = 0usize;
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("ImmersiveColorSet").as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            200,
            Some(&mut r),
        );
    }
}

fn battery() -> Option<(i32, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe {
        GetSystemPowerStatus(&mut s).ok()?;
    }
    if s.BatteryFlag & 128 != 0 || s.BatteryLifePercent == 255 {
        return None;
    }
    Some((
        s.BatteryLifePercent as i32,
        s.ACLineStatus == 1 || s.BatteryFlag & 8 != 0,
    ))
}

fn launch(target: PCWSTR) -> bool {
    let h = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (h.0 as isize) > 32
}

fn key(vks: &[VIRTUAL_KEY]) {
    let mk = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                ..Default::default()
            },
        },
    };
    let mut v: Vec<INPUT> = vks.iter().map(|k| mk(*k, false)).collect();
    v.extend(vks.iter().rev().map(|k| mk(*k, true)));
    unsafe {
        SendInput(&v, std::mem::size_of::<INPUT>() as i32);
    }
}

const NIGHT_LIGHT_KEY: PCWSTR = w!(
    r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate"
);

fn night_light(enable: Option<bool>) -> Option<bool> {
    unsafe {
        let mut key = HKEY::default();
        let access = if enable.is_some() {
            KEY_QUERY_VALUE | KEY_SET_VALUE
        } else {
            KEY_QUERY_VALUE
        };
        if RegOpenKeyExW(HKEY_CURRENT_USER, NIGHT_LIGHT_KEY, None, access, &mut key)
            != ERROR_SUCCESS
        {
            return None;
        }
        let result = (|| {
            let mut raw = [0u8; 43];
            let mut len = raw.len() as u32;
            let mut kind = REG_VALUE_TYPE::default();
            if RegQueryValueExW(
                key,
                w!("Data"),
                None,
                Some(&mut kind),
                Some(raw.as_mut_ptr()),
                Some(&mut len),
            ) != ERROR_SUCCESS
                || kind != REG_BINARY
            {
                return None;
            }
            let enabled = match (len, raw[18]) {
                (41, 0x13) => false,
                (43, 0x15) if raw[23..25] == [0x10, 0] => true,
                _ => return None,
            };
            let Some(enable) = enable.filter(|wanted| *wanted != enabled) else {
                return Some(enabled);
            };
            let mut data = raw[..len as usize].to_vec();
            for byte in &mut data[10..15] {
                let (next, carry) = byte.overflowing_add(1);
                *byte = next;
                if !carry {
                    break;
                }
            }
            if enable {
                data[18] = 0x15;
                data.splice(23..23, [0x10, 0]);
            } else {
                data[18] = 0x13;
                data.drain(23..25);
            }
            (RegSetValueExW(key, w!("Data"), None, REG_BINARY, Some(&data)) == ERROR_SUCCESS)
                .then_some(enable)
        })();
        let _ = RegCloseKey(key);
        result
    }
}

fn captions_window() -> Option<HWND> {
    unsafe { FindWindowW(w!("LiveCaptionsDesktopWindow"), PCWSTR::null()).ok() }
}

thread_local! {
    static SYSTEM_TOGGLE_BUSY: [Cell<bool>; 3] = [const { Cell::new(false) }; 3];
}

#[derive(Clone, Copy)]
enum SystemToggle {
    NightLight,
    EnergySaver,
    Captions,
}

impl SystemToggle {
    fn read(self) -> i32 {
        match self {
            Self::NightLight => night_light(None).map(i32::from).unwrap_or(-1),
            Self::EnergySaver => crate::sysinfo::energy_saver(),
            Self::Captions => i32::from(captions_window().is_some()),
        }
    }

    fn apply(self, enable: bool) {
        match self {
            Self::NightLight => {
                if night_light(Some(enable)).is_none() {
                    let _ = launch(w!("ms-settings:nightlight"));
                }
            }
            Self::EnergySaver => {
                if !crate::sysinfo::set_energy_saver(enable) {
                    let _ = launch(w!("ms-settings:batterysaver"));
                }
            }
            Self::Captions => {
                if enable {
                    if captions_window().is_none() && !launch(w!("LiveCaptions.exe")) {
                        key(&[VK_LWIN, VK_CONTROL, VIRTUAL_KEY(u16::from(b'L'))]);
                    }
                } else if let Some(window) = captions_window() {
                    let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                }
            }
        }
    }

    fn state(self, controls: &ControlsState) -> i32 {
        match self {
            Self::NightLight => controls.get_night_light(),
            Self::EnergySaver => controls.get_energy_saver(),
            Self::Captions => controls.get_live_captions(),
        }
    }

    fn update(self, controls: &ControlsState, state: i32) {
        match self {
            Self::NightLight => controls.set_night_light(state),
            Self::EnergySaver => controls.set_energy_saver(state),
            Self::Captions => controls.set_live_captions(state),
        }
    }
}

fn init_system_toggles(ui: &MainWindow) {
    let toggle = |kind: SystemToggle| {
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            if SYSTEM_TOGGLE_BUSY.with(|busy| busy[kind as usize].replace(true)) {
                return;
            }
            let controls = ui.global::<ControlsState>();
            let state = kind.state(&controls);
            let enable = state != 1;
            kind.update(&controls, i32::from(enable));
            let weak = weak.clone();
            std::thread::spawn(move || {
                kind.apply(enable);
                let mut state = kind.read();
                for _ in 0..12 {
                    if state == i32::from(enable) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(125));
                    state = kind.read();
                }
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    let controls = ui.global::<ControlsState>();
                    SYSTEM_TOGGLE_BUSY.with(|busy| busy[kind as usize].set(false));
                    kind.update(&controls, state);
                });
            });
        }
    };
    let controls = ui.global::<ControlsState>();
    controls.on_toggle_night_light(toggle(SystemToggle::NightLight));
    controls.on_toggle_energy_saver(toggle(SystemToggle::EnergySaver));
    controls.on_toggle_live_captions(toggle(SystemToggle::Captions));
}

fn refresh(ui: &MainWindow, audio: &RefCell<Option<Audio>>) {
    let g = ui.global::<ControlsState>();
    if audio.borrow().is_none() {
        *audio.borrow_mut() = open_audio(ui.as_weak());
    }
    match audio.borrow().as_ref() {
        Some(a) => unsafe {
            g.set_has_volume(true);
            g.set_volume(a.ep.GetMasterVolumeLevelScalar().unwrap_or(0.0));
            g.set_muted(a.ep.GetMute().map(|m| m.as_bool()).unwrap_or(false));
        },
        None => g.set_has_volume(false),
    }
    match read_brightness() {
        Some(b) => {
            g.set_has_brightness(true);
            g.set_brightness(b);
        }
        None => g.set_has_brightness(false),
    }
    match battery() {
        Some((p, c)) => {
            g.set_has_battery(true);
            g.set_battery_pct(p);
            g.set_charging(c);
            g.set_battery_text(
                if c {
                    format!("{p}% · {}", crate::settings::t("charging", "carregando"))
                } else {
                    format!("{p}%")
                }
                .into(),
            );
        }
        None => g.set_has_battery(false),
    }
    g.set_dark(is_dark());
    refresh_radios(ui.as_weak(), None);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let states = [
            SystemToggle::NightLight,
            SystemToggle::EnergySaver,
            SystemToggle::Captions,
        ]
        .map(|kind| (kind, kind.read()));
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let controls = ui.global::<ControlsState>();
            SYSTEM_TOGGLE_BUSY.with(|busy| {
                for (kind, state) in states {
                    if !busy[kind as usize].get() {
                        kind.update(&controls, state);
                    }
                }
            });
        });
    });
}

// ---- user-defined quick actions (label + command/URL), stored in actions.json ----
fn actions_path() -> std::path::PathBuf {
    crate::settings::data_dir().join("actions.json")
}

fn load_actions() -> Vec<(String, String)> {
    std::fs::read_to_string(actions_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn push_actions(ui: &MainWindow, v: &[(String, String)]) {
    let rows: Vec<CustomAction> = v
        .iter()
        .map(|(l, c)| CustomAction {
            label: l.into(),
            cmd: c.into(),
        })
        .collect();
    ui.global::<ControlsState>()
        .set_custom(slint::ModelRc::new(slint::VecModel::from(rows)));
}

fn run_action(cmd: &str) {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return;
    }
    // Split quoted executable + args, or unquoted `<exe> <args>` (keep URLs and existing paths intact).
    let (target, params) = if let Some(rest) = cmd.strip_prefix('"') {
        match rest.find('"') {
            Some(end) => (&rest[..end], rest[end + 1..].trim()),
            None => (cmd, ""),
        }
    } else if cmd.contains("://") || std::path::Path::new(cmd).exists() {
        (cmd, "")
    } else if let Some((head, tail)) = cmd.split_once(char::is_whitespace) {
        (head, tail.trim())
    } else {
        (cmd, "")
    };
    crate::win::shell_open(target, params);
}

pub fn init_actions(ui: &MainWindow, shell: &Shell) {
    let g = ui.global::<ControlsState>();
    let list = std::rc::Rc::new(RefCell::new(load_actions()));
    push_actions(ui, &list.borrow());
    {
        let (w, l) = (ui.as_weak(), list.clone());
        g.on_add_custom(move |label, cmd| {
            let (label, cmd) = (label.trim().to_string(), cmd.trim().to_string());
            if label.is_empty() || cmd.is_empty() || l.borrow().len() >= 6 {
                return;
            }
            l.borrow_mut().push((label, cmd));
            if let Ok(s) = serde_json::to_string_pretty(&*l.borrow()) {
                let _ = std::fs::write(actions_path(), s);
            }
            if let Some(ui) = w.upgrade() {
                push_actions(&ui, &l.borrow());
            }
        });
    }
    {
        let (w, l) = (ui.as_weak(), list.clone());
        g.on_remove_custom(move |i| {
            if (i as usize) < l.borrow().len() {
                l.borrow_mut().remove(i as usize);
            }
            if let Ok(s) = serde_json::to_string_pretty(&*l.borrow()) {
                let _ = std::fs::write(actions_path(), s);
            }
            if let Some(ui) = w.upgrade() {
                push_actions(&ui, &l.borrow());
            }
        });
    }
    {
        let (sh, l) = (shell.clone(), list.clone());
        g.on_run_custom(move |i| {
            if let Some((_, c)) = l.borrow().get(i as usize) {
                sh.close();
                run_action(c);
            }
        });
    }
    {
        let sh = shell.clone();
        g.on_focus_input(move |on| sh.set_text_focus(on));
    }
}

fn apply_stats(ui: &MainWindow, s: &crate::sysinfo::Stats) {
    let g = ui.global::<ControlsState>();
    g.set_cpu(s.cpu);
    g.set_ram(s.ram);
    g.set_ram_text(format!("{:.1} / {:.0} GB", s.ram_used_gb, s.ram_total_gb).into());
    g.set_disk(s.disk);
    g.set_disk_text(format!("{:.0} / {:.0} GB", s.disk_used_gb, s.disk_total_gb).into());
    g.set_has_gpu(s.gpu.is_some());
    g.set_gpu(s.gpu.unwrap_or(0.0));
    g.set_net_down(crate::sysinfo::rate(s.down_bps).into());
    g.set_net_up(crate::sysinfo::rate(s.up_bps).into());
}

fn refresh_radios(w: Weak<MainWindow>, toggle: Option<bool>) {
    std::thread::spawn(move || {
        if let Some(bt) = toggle {
            crate::sysinfo::toggle_radio(bt);
        }
        let (bt, wf) = crate::sysinfo::radio_states();
        let _ = w.upgrade_in_event_loop(move |ui| {
            let g = ui.global::<ControlsState>();
            g.set_bt(bt);
            g.set_wifi(wf);
        });
    });
}

thread_local! {
    static STATS_T: slint::Timer = slint::Timer::default();
    static SAMPLER: RefCell<Option<crate::sysinfo::Sampler>> = const { RefCell::new(None) };
}

/// 1 Hz sampling only while the island is open on the Controls page.
fn sync_stats(ui: &MainWindow) {
    let nav = ui.global::<crate::Nav>();
    let want = nav.get_open() && nav.get_page() == 7;
    STATS_T.with(|t| {
        if !want {
            t.stop();
            SAMPLER.with(|s| *s.borrow_mut() = None);
        } else if !t.running() {
            SAMPLER.with(|s| *s.borrow_mut() = Some(crate::sysinfo::Sampler::new()));
            let w = ui.as_weak();
            t.start(
                slint::TimerMode::Repeated,
                std::time::Duration::from_secs(1),
                move || {
                    let Some(ui) = w.upgrade() else { return };
                    ui.global::<ControlsState>().set_dark(is_dark());
                    if let Some(st) = SAMPLER.with(|s| s.borrow_mut().as_mut().map(|s| s.sample()))
                    {
                        apply_stats(&ui, &st);
                    }
                },
            );
            // Prime so the first real sample (1 s later) has a baseline.
            SAMPLER.with(|s| {
                if let Some(s) = s.borrow_mut().as_mut() {
                    let _ = s.sample();
                }
            });
        }
    });
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    init_actions(ui, shell);
    init_system_toggles(ui);
    init_wifi(ui, shell);
    init_bluetooth(ui, shell);
    crate::camera_mirror::init(ui, shell);
    crate::ocr::init(ui, shell);
    shell.on_view_change(sync_stats);
    {
        let w = ui.as_weak();
        ui.global::<ControlsState>().on_toggle_radio(move |bt| {
            // Optimistic flip so the tile answers at once; the thread then re-reads the real state.
            if let Some(ui) = w.upgrade() {
                let g = ui.global::<ControlsState>();
                if bt {
                    if g.get_bt() >= 0 {
                        g.set_bt(1 - g.get_bt());
                    }
                } else if g.get_wifi() >= 0 {
                    g.set_wifi(1 - g.get_wifi());
                }
            }
            refresh_radios(w.clone(), Some(bt));
        });
    }
    let g = ui.global::<ControlsState>();
    let audio: Rc<RefCell<Option<Audio>>> = Rc::new(RefCell::new(None));
    let (w, sh) = (ui.as_weak(), shell.clone());
    g.on_resize(move || {
        let Some(ui) = w.upgrade() else { return };
        let nav = ui.global::<crate::Nav>();
        if nav.get_open() && nav.get_page() == 7 {
            sh.relayout_current(nav.get_page_h());
        }
    });

    {
        let (w, a) = (ui.as_weak(), audio.clone());
        g.on_refresh(move || {
            if let Some(ui) = w.upgrade() {
                refresh(&ui, &a);
            }
        });
    }
    {
        let a = audio.clone();
        g.on_set_volume(move |v| {
            if let Some(a) = a.borrow().as_ref() {
                unsafe {
                    let _ =
                        a.ep.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
                    if v > 0.0 {
                        let _ = a.ep.SetMute(false, std::ptr::null());
                    }
                }
            }
        });
    }
    {
        let a = audio.clone();
        g.on_toggle_mute(move || {
            if let Some(a) = a.borrow().as_ref() {
                unsafe {
                    let m = a.ep.GetMute().map(|m| m.as_bool()).unwrap_or(false);
                    let _ = a.ep.SetMute(!m, std::ptr::null());
                }
            }
        });
    }
    g.on_set_brightness(write_brightness);
    {
        let w = ui.as_weak();
        g.on_toggle_dark(move || {
            let want = !is_dark();
            // Flip the tile first; the broadcast below can re-enter the event loop.
            if let Some(ui) = w.upgrade() {
                ui.global::<ControlsState>().set_dark(want);
            }
            set_dark(want);
        });
    }
    {
        let w = ui.as_weak();
        g.on_toggle_awake(move || {
            if let Some(ui) = w.upgrade() {
                let g = ui.global::<ControlsState>();
                let want = !g.get_awake();
                if crate::win_controls::set_awake(want) {
                    g.set_awake(want);
                }
            }
        });
    }
    {
        let w = ui.as_weak();
        g.on_toggle_pin(move || {
            if let Some(ui) = w.upgrade() {
                let g = ui.global::<ControlsState>();
                match crate::win_controls::toggle_pin() {
                    Ok(title) => {
                        g.set_pinned_title(title.into());
                        g.set_pin_error(false);
                    }
                    Err(()) => g.set_pin_error(true),
                }
            }
        });
    }
    {
        let sh = shell.clone();
        g.on_tool(move |i| {
            // Capture tools need the island out of the way first.
            if matches!(i, 0 | 1) {
                sh.close();
            }
            match i {
                0 => {
                    let _ = launch(w!("ms-screenclip:"));
                }
                1 => key(&[VK_LWIN, VK_SHIFT, VK_R]),
                3 => unsafe {
                    let _ = windows::Win32::System::Shutdown::LockWorkStation();
                },
                4 => {
                    let _ = launch(w!("ms-settings:"));
                }
                6 => {
                    let _ = launch(w!("calc.exe"));
                }
                8 => unsafe {
                    let _ = PostMessageW(Some(sh.hwnd()), WM_SYSCOMMAND, WPARAM(0xF170), LPARAM(2));
                },
                9 => {
                    let _ = launch(w!("ms-settings:network-airplanemode"));
                }
                13 => {
                    let _ = launch(w!("ms-settings:notifications"));
                }
                14 => {
                    let _ = launch(w!("ms-settings:bluetooth"));
                }
                _ => {}
            }
        });
    }
}

fn init_wifi(ui: &MainWindow, shell: &Shell) {
    use slint::{ModelRc, VecModel};
    let rows = std::sync::Arc::new(std::sync::Mutex::new(Vec::<crate::wifi::Network>::new()));
    let g = ui.global::<ControlsState>();
    let (w, data) = (ui.as_weak(), rows.clone());
    g.on_load_wifi(move || {
        let Some(ui) = w.upgrade() else { return };
        let g = ui.global::<ControlsState>();
        if g.get_wifi_busy() {
            return;
        }
        g.set_wifi_busy(true);
        g.set_wifi_error(false);
        let (w, data) = (w.clone(), data.clone());
        std::thread::spawn(move || {
            let result = crate::wifi::networks();
            let _ = w.upgrade_in_event_loop(move |ui| {
                let g = ui.global::<ControlsState>();
                g.set_wifi_busy(false);
                g.set_wifi_error(result.is_err());
                let mut data = data.lock().unwrap_or_else(|e| e.into_inner());
                *data = result.unwrap_or_default();
                let model = data
                    .iter()
                    .map(|network| crate::WifiRow {
                        name: network.name().into(),
                        connected: network.connected(),
                        signal: network.signal(),
                        needs_password: network.needs_password(),
                        supported: network.supported(),
                    })
                    .collect::<Vec<_>>();
                g.set_networks(ModelRc::new(VecModel::from(model)));
            });
        });
    });
    let w = ui.as_weak();
    g.on_change_wifi(move |index, password| {
        let Some(ui) = w.upgrade() else { return };
        let g = ui.global::<ControlsState>();
        if g.get_wifi_busy() {
            return;
        }
        let Some(network) = rows.lock().unwrap().get(index as usize).cloned() else {
            return;
        };
        g.set_wifi_busy(true);
        g.set_wifi_error(false);
        let w = w.clone();
        let password = password.to_string();
        std::thread::spawn(move || {
            let result = network.change(&password);
            let _ = w.upgrade_in_event_loop(move |ui| {
                let g = ui.global::<ControlsState>();
                g.set_wifi_busy(false);
                g.set_wifi_error(result.is_err());
                if result.is_ok() {
                    g.set_wifi_requested(true);
                    g.invoke_load_wifi();
                }
            });
        });
    });
    shell.on_view_change(|ui| {
        let nav = ui.global::<crate::Nav>();
        if !nav.get_open() || nav.get_page() != 7 {
            let g = ui.global::<ControlsState>();
            g.set_wifi_panel(false);
            g.set_wifi_requested(false);
        }
    });
}

fn init_bluetooth(ui: &MainWindow, shell: &Shell) {
    use slint::{ModelRc, VecModel};

    let w = ui.as_weak();
    ui.global::<ControlsState>().on_load_bluetooth(move || {
        let Some(ui) = w.upgrade() else { return };
        let g = ui.global::<ControlsState>();
        if g.get_bluetooth_busy() {
            return;
        }
        g.set_bluetooth_busy(true);
        let w = w.clone();
        std::thread::spawn(move || {
            let result = crate::bt_battery::paired();
            let _ = w.upgrade_in_event_loop(move |ui| {
                let g = ui.global::<ControlsState>();
                g.set_bluetooth_busy(false);
                g.set_bluetooth_error(result.is_err());
                let rows = result
                    .unwrap_or_default()
                    .into_iter()
                    .map(|device| crate::BluetoothRow {
                        name: device.name.into(),
                        connected: device.connected,
                        battery: device.battery.map(i32::from).unwrap_or(-1),
                    })
                    .collect::<Vec<_>>();
                let batteries = rows
                    .iter()
                    .filter(|row| row.connected && row.battery >= 0)
                    .cloned()
                    .collect::<Vec<_>>();
                g.set_peripherals(ModelRc::new(VecModel::from(rows)));
                g.set_peripheral_batteries(ModelRc::new(VecModel::from(batteries)));
            });
        });
    });
    shell.on_view_change(|ui| {
        let nav = ui.global::<crate::Nav>();
        if !nav.get_open() || nav.get_page() != 7 {
            ui.global::<ControlsState>().set_bluetooth_panel(false);
        }
    });
}
