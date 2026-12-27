//! Short messages beside the rail: volume, brightness, charging / low battery (and devices, from src/events.rs),
//! plus wheel-to-volume and middle-click play/pause. Everything is event driven: the volume callback and
//! power notifications wake the app; timers exist only while a message is on screen.
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Timer, TimerMode, Weak};
use windows::core::implement;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

use crate::settings::t;
use crate::shell::Shell;
use crate::{Extras, MainWindow, MusicState, Nav, Toast};

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Cfg {
    pub hud: bool,
    pub charging: bool,
    pub wheel_pages: bool,
    pub wheel_volume: bool,
    pub bluetooth: bool,
    pub wifi: bool,
    pub usb: bool,
    pub replace_osd: bool,
    /// Read from files written before 0.7, never written again.
    #[serde(skip_serializing)]
    pub hide_edge: bool,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg {
            hud: true,
            charging: true,
            wheel_pages: true,
            wheel_volume: false,
            bluetooth: true,
            wifi: true,
            usb: true,
            replace_osd: true,
            hide_edge: false,
        }
    }
}

pub static WHEEL_PAGES: AtomicBool = AtomicBool::new(true);
static WHEEL_VOL: AtomicBool = AtomicBool::new(false);
static HUD_ON: AtomicBool = AtomicBool::new(true);
static CHARGE_ON: AtomicBool = AtomicBool::new(true);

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

#[implement(IAudioEndpointVolumeCallback)]
struct VolCb(Weak<MainWindow>);

impl IAudioEndpointVolumeCallback_Impl for VolCb_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        if data.is_null() || !HUD_ON.load(Relaxed) {
            return Ok(());
        }
        let (v, m) = unsafe { ((*data).fMasterVolume, (*data).bMuted.as_bool()) };
        let _ = self.0.upgrade_in_event_loop(move |ui| on_volume(&ui, v, m));
        Ok(())
    }
}

thread_local! {
    static AUDIO: RefCell<Option<Audio>> = const { RefCell::new(None) };
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    static HIDE_T: Timer = Timer::default();
    static SHRINK_T: Timer = Timer::default();
    static LAST_AC: Cell<Option<bool>> = const { Cell::new(None) };
    static LOW_SHOWN: Cell<bool> = const { Cell::new(false) };
    static START: Cell<Option<Instant>> = const { Cell::new(None) };
    static LAST_VOL: Cell<(i32, bool)> = const { Cell::new((-1, false)) };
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

pub fn push(ui: &MainWindow, c: &Cfg) {
    let e = ui.global::<Extras>();
    e.set_hud(c.hud);
    e.set_charging(c.charging);
    e.set_wheel_pages(c.wheel_pages);
    e.set_wheel_volume(c.wheel_volume);
    e.set_bluetooth(c.bluetooth);
    e.set_wifi(c.wifi);
    e.set_usb(c.usb);
    e.set_replace_osd(c.replace_osd);
}

pub fn read(ui: &MainWindow) -> Cfg {
    let e = ui.global::<Extras>();
    Cfg {
        hud: e.get_hud(),
        charging: e.get_charging(),
        wheel_pages: e.get_wheel_pages(),
        wheel_volume: e.get_wheel_volume(),
        bluetooth: e.get_bluetooth(),
        wifi: e.get_wifi(),
        usb: e.get_usb(),
        replace_osd: e.get_replace_osd(),
        ..Default::default()
    }
}

/// Apply settings: (un)register the volume callback only while it is needed.
pub fn apply(ui: &MainWindow, c: &Cfg) {
    crate::events::apply(ui, c);
    HUD_ON.store(c.hud, Relaxed);
    CHARGE_ON.store(c.charging, Relaxed);
    WHEEL_PAGES.store(c.wheel_pages, Relaxed);
    WHEEL_VOL.store(c.wheel_volume, Relaxed);
    AUDIO.with(|a| {
        let need = c.hud || c.wheel_volume;
        if !need {
            *a.borrow_mut() = None;
        } else if a.borrow().is_none() {
            *a.borrow_mut() = open_audio(ui.as_weak());
        }
    });
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    START.with(|s| s.set(Some(Instant::now())));
    crate::events::init(ui, shell);
    SHELL.with(|s| *s.borrow_mut() = Some(shell.clone()));
    LAST_AC.with(|l| l.set(Some(crate::win::power_status().0)));
}

/// One message. `value` 0..=1 draws a bar, negative does not.
pub struct Message {
    pub glyph: &'static str,
    pub title: String,
    pub detail: String,
    pub value: f32,
    /// 0 plain, 1 good, 2 warning, 3 bad (`Rail.tone`).
    pub tone: i32,
}

const TOAST_H: f32 = 44.0;

/// Show a message beside the rail for `ms`; a newer one replaces it.
pub fn toast(ui: &MainWindow, m: Message, ms: u64) {
    let Some(sh) = SHELL.with(|s| s.borrow().clone()) else {
        return;
    };
    let w = if m.value >= 0.0 {
        240.0
    } else {
        (72.0 + m.title.chars().count() as f32 * 8.0 + m.detail.chars().count() as f32 * 7.0)
            .clamp(200.0, 400.0)
    };
    let g = ui.global::<Toast>();
    g.set_glyph(m.glyph.into());
    g.set_title(m.title.into());
    g.set_detail(m.detail.into());
    g.set_value(m.value);
    g.set_tone(m.tone);
    SHRINK_T.with(|t| t.stop());
    sh.set_toast(Some((w, TOAST_H)));
    g.set_show(true);
    let weak = ui.as_weak();
    HIDE_T.with(|h| {
        h.start(
            TimerMode::SingleShot,
            Duration::from_millis(ms),
            move || {
                if let Some(ui) = weak.upgrade() {
                    ui.global::<Toast>().set_show(false);
                }
                SHRINK_T.with(|s| {
                    s.start(TimerMode::SingleShot, Duration::from_millis(450), || {
                        if let Some(sh) = SHELL.with(|s| s.borrow().clone()) {
                            sh.set_toast(None);
                        }
                    })
                });
            },
        )
    });
}

fn level(ui: &MainWindow, glyph: &'static str, value: f32) {
    toast(
        ui,
        Message {
            glyph,
            title: format!("{:.0}%", value * 100.0),
            detail: String::new(),
            value,
            tone: 0,
        },
        1500,
    );
    crate::events::suppress_native_osd();
}

fn battery(ui: &MainWindow, glyph: &'static str, title: &str, pct: Option<i32>, tone: i32) {
    let detail = pct.map(|p| format!("{p}%")).unwrap_or_default();
    toast(
        ui,
        Message {
            glyph,
            title: title.into(),
            detail,
            value: -1.0,
            tone,
        },
        3000,
    );
}

fn on_volume(ui: &MainWindow, v: f32, muted: bool) {
    let pct = (v * 100.0).round() as i32;
    if LAST_VOL.with(|l| l.replace((pct, muted))) == (pct, muted) || ui.global::<Nav>().get_open() {
        return;
    }
    level(
        ui,
        if muted { "\u{E74F}" } else { "\u{E767}" },
        if muted { 0.0 } else { v },
    );
}

pub fn on_brightness(shell: &Shell, pct: u32) {
    // Registration delivers an initial notification: ignore the first seconds.
    if START
        .with(|s| s.get())
        .map_or(true, |s| s.elapsed() < Duration::from_secs(3))
        || !HUD_ON.load(Relaxed)
    {
        return;
    }
    let Some(ui) = shell.ui_handle() else { return };
    if ui.global::<Nav>().get_open() {
        return;
    }
    level(&ui, "\u{E706}", pct.min(100) as f32 / 100.0);
}

pub fn on_power(shell: &Shell) {
    if !CHARGE_ON.load(Relaxed) {
        return;
    }
    let (ac, charging, pct) = crate::win::power_status();
    let Some(ui) = shell.ui_handle() else { return };
    let was = LAST_AC.with(|l| l.replace(Some(ac)));
    let p = pct.unwrap_or(0);
    if was != Some(ac) {
        LOW_SHOWN.with(|l| l.set(false));
        if ac {
            match pct {
                Some(p) if p < 100 || charging => {
                    battery(&ui, "\u{E945}", t("Charging", "Carregando"), pct, 1)
                }
                _ => battery(
                    &ui,
                    "\u{E945}",
                    t("Plugged in", "Carregador conectado"),
                    None,
                    1,
                ),
            }
        }
        return;
    }
    if !ac && pct.is_some() {
        if p <= 20 && !LOW_SHOWN.with(|l| l.replace(true)) {
            battery(&ui, "\u{E850}", t("Battery low", "Bateria fraca"), pct, 3);
        } else if p > 20 {
            LOW_SHOWN.with(|l| l.set(false));
        }
    }
}

/// Wheel over the rail: +-2 % volume per notch. Returns true when consumed.
pub fn wheel_volume(_shell: &Shell, delta: i32) -> bool {
    if !WHEEL_VOL.load(Relaxed) {
        return false;
    }
    AUDIO.with(|a| {
        let a = a.borrow();
        let Some(a) = a.as_ref() else { return false };
        unsafe {
            let cur = a.ep.GetMasterVolumeLevelScalar().unwrap_or(0.0);
            let nv = (cur + delta as f32 / 120.0 * 0.02).clamp(0.0, 1.0);
            let _ = a.ep.SetMasterVolumeLevelScalar(nv, std::ptr::null());
            if nv > 0.0 {
                let _ = a.ep.SetMute(false, std::ptr::null());
            }
        }
        true
    })
}

pub fn toggle_play(shell: &Shell) {
    if let Some(ui) = shell.ui_handle() {
        let m = ui.global::<MusicState>();
        if m.get_has_session() {
            m.invoke_play_pause();
        }
    }
}
