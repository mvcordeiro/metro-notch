//! Closed-island live activities: volume/brightness HUD, charging / low battery, now playing mini,
//! plus wheel-to-volume and middle-click play/pause. Everything is event driven: the volume callback and
//! power notifications wake the app; timers exist only while a pill is on screen.
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Model, Timer, TimerMode, Weak};
use windows::core::implement;
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

use crate::settings::t;
use crate::shell::Shell;
use crate::{Activity, Appearance, Extras, MainWindow, MusicState, Nav};

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Cfg {
    pub hud: bool,
    pub charging: bool,
    pub now_playing: bool,
    pub wheel_pages: bool,
    pub wheel_volume: bool,
    pub bluetooth: bool,
    pub wifi: bool,
    pub usb: bool,
    pub replace_osd: bool,
    pub hide_edge: bool,
    pub np_left: i32,
    pub np_center: i32,
    pub np_right: i32,
    pub np_weather: i32,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg { hud: true, charging: true, now_playing: true, wheel_pages: true, wheel_volume: false, bluetooth: true, wifi: true, usb: true, replace_osd: true, hide_edge: false, np_left: 1, np_center: 2, np_right: 3, np_weather: 0 }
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
        unsafe { let _ = self.ep.UnregisterControlChangeNotify(&self.cb); }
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
    static NP_T: Timer = Timer::default();
    static NP_CLOCK: Timer = Timer::default();
    static IDLE_CLOCK: Timer = Timer::default();
    static LAST_AC: Cell<Option<bool>> = const { Cell::new(None) };
    static LOW_SHOWN: Cell<bool> = const { Cell::new(false) };
    static START: Cell<Option<Instant>> = const { Cell::new(None) };
    static LAST_VOL: Cell<(i32, bool)> = const { Cell::new((-1, false)) };
    static METER_T: Timer = Timer::default();
    static METER: RefCell<Option<Meter>> = const { RefCell::new(None) };
    static LEVELS: std::rc::Rc<slint::VecModel<f32>> = std::rc::Rc::new(slint::VecModel::from(vec![0.0f32; 4]));
    static LV_STATE: Cell<[f32; 3]> = const { Cell::new([0.0; 3]) }; // slow average, previous peak, bass-ish smoothed level
}

/// Peak meter of the default output device (what is actually being played), plus its master volume so the
/// bars do not shrink just because the volume is low.
struct Meter {
    meter: IAudioMeterInformation,
    vol: Option<IAudioEndpointVolume>,
}

fn open_meter() -> Option<Meter> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        let meter: IAudioMeterInformation = dev.Activate(CLSCTX_ALL, None).ok()?;
        meter.GetPeakValue().ok()?;
        let vol: Option<IAudioEndpointVolume> = dev.Activate(CLSCTX_ALL, None).ok();
        Some(Meter { meter, vol })
    }
}

/// Map one meter reading onto the four bars. All bars react to the real peak; they differ in how fast
/// they fall (bass-like slow bar ... transient-sensitive fast bar) so the row looks like an equalizer.
fn meter_tick(ui: &MainWindow) {
    let peak = METER.with(|m| {
        let m = m.borrow();
        let m = m.as_ref()?;
        unsafe {
            let p = m.meter.GetPeakValue().ok()?;
            let v = m.vol.as_ref().and_then(|v| v.GetMasterVolumeLevelScalar().ok()).unwrap_or(1.0).clamp(0.08, 1.0);
            Some((p / v).clamp(0.0, 1.0))
        }
    });
    let a = ui.global::<Activity>();
    let Some(p) = peak else {
        // No meter (no endpoint, or it stopped answering): a gentle synthetic equalizer on the same 15 fps timer.
        // This used to be an animation-tick() loop in Slint, which repainted the window at 60 fps.
        let t = START.with(|s| s.get()).map(|s| s.elapsed().as_secs_f32()).unwrap_or(0.0);
        LEVELS.with(|l| {
            for i in 0..4 {
                let v = 0.2 + 0.8 * (0.5 + 0.5 * (std::f32::consts::TAU * (t * 1000.0 / (420.0 + i as f32 * 130.0) + i as f32 * 0.31)).sin());
                let q = (v * 14.0).round() / 14.0;
                if (q - l.row_data(i).unwrap_or(0.0)).abs() > 0.001 {
                    l.set_row_data(i, q);
                }
            }
        });
        if !a.get_live() {
            a.set_live(true);
        }
        return;
    };
    // perceptual curve: quiet passages still move, loud ones do not pin at 1
    let x = (p.powf(0.55) * 1.15).min(1.0);
    let [slow, prev, _] = LV_STATE.with(|s| s.get());
    let slow = if x > slow { slow + (x - slow) * 0.35 } else { slow * 0.93 };
    let transient = ((x - prev).max(0.0) * 2.5).min(1.0);
    let cur = LEVELS.with(|l| [l.row_data(0).unwrap_or(0.0), l.row_data(1).unwrap_or(0.0), l.row_data(2).unwrap_or(0.0), l.row_data(3).unwrap_or(0.0)]);
    let fall = |old: f32, new: f32, k: f32| if new > old { new } else { old * k + new * (1.0 - k) };
    let next = [
        fall(cur[0], slow, 0.78),
        fall(cur[1], x * 0.92, 0.6),
        fall(cur[2], (x * 0.7 + transient * 0.45).min(1.0), 0.5),
        fall(cur[3], (x * 0.55 + transient * 0.7).min(1.0), 0.4),
    ];
    LV_STATE.with(|s| s.set([slow, x, 0.0]));
    LEVELS.with(|l| {
        // Each write repaints the window. A bar is 16px tall and 86% of it moves, so snap each level to whole
        // pixels and only write when a bar actually changes height: silence and steady tones cost nothing.
        const STEPS: f32 = 14.0;
        for (i, v) in next.iter().enumerate() {
            let q = (v * STEPS).round() / STEPS;
            if (q - cur[i]).abs() > 0.001 {
                l.set_row_data(i, q);
            }
        }
    });
    if !a.get_live() {
        a.set_live(true);
    }
}

#[allow(dead_code)] // the equalizer was removed from the now-playing notch; kept until the meter code is deleted
fn start_meter(ui: &MainWindow) {
    if ui.global::<crate::Theme>().get_reduced_motion() {
        return; // static bars
    }
    let m = open_meter();
    let ok = m.is_some();
    METER.with(|c| *c.borrow_mut() = m);
    let a = ui.global::<Activity>();
    a.set_levels(slint::ModelRc::from(LEVELS.with(|l| l.clone())));
    let _ = ok; // without an endpoint meter_tick draws a synthetic equalizer
    a.set_live(true);
    let weak = ui.as_weak();
    METER_T.with(|t| {
        t.start(TimerMode::Repeated, Duration::from_millis(66), move || {   // 15 fps: four 16px bars need no more
            if let Some(ui) = weak.upgrade() {
                meter_tick(&ui);
            }
        })
    });
}

fn stop_meter(ui: Option<&MainWindow>) {
    METER_T.with(|t| t.stop());
    METER.with(|c| *c.borrow_mut() = None);
    LV_STATE.with(|s| s.set([0.0; 3]));
    LEVELS.with(|l| (0..4).for_each(|i| l.set_row_data(i, 0.0)));
    if let Some(ui) = ui {
        ui.global::<Activity>().set_live(false);
    }
}

fn open_audio(weak: Weak<MainWindow>) -> Option<Audio> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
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
    e.set_now_playing(c.now_playing);
    e.set_wheel_pages(c.wheel_pages);
    e.set_wheel_volume(c.wheel_volume);
    e.set_bluetooth(c.bluetooth);
    e.set_wifi(c.wifi);
    e.set_usb(c.usb);
    e.set_replace_osd(c.replace_osd);
    e.set_hide_edge(c.hide_edge);
    // Each kind (1 art, 2 clock / timer, 3 weather) may sit in one slot only; later duplicates and unknown kinds become empty.
    let mut slots = [c.np_left, c.np_center, c.np_right];
    for i in 0..3 {
        if !(0..=3).contains(&slots[i]) || (slots[i] != 0 && slots[..i].contains(&slots[i])) {
            slots[i] = 0;
        }
    }
    e.set_np_left(slots[0]);
    e.set_np_center(slots[1]);
    e.set_np_right(slots[2]);
    e.set_np_weather(c.np_weather.clamp(0, 2));
}

pub fn read(ui: &MainWindow) -> Cfg {
    let e = ui.global::<Extras>();
    Cfg { hud: e.get_hud(), charging: e.get_charging(), now_playing: e.get_now_playing(), wheel_pages: e.get_wheel_pages(), wheel_volume: e.get_wheel_volume(), bluetooth: e.get_bluetooth(), wifi: e.get_wifi(), usb: e.get_usb(), replace_osd: e.get_replace_osd(), hide_edge: e.get_hide_edge(), np_left: e.get_np_left(), np_center: e.get_np_center(), np_right: e.get_np_right(), np_weather: e.get_np_weather() }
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
    shell.on_view_change(sync_idle_clock);
    sync_idle_clock(ui);
    LAST_AC.with(|l| l.set(Some(crate::win::power_status().0)));
    let sh = shell.clone();
    let weak = ui.as_weak();
    ui.global::<Activity>().on_np_changed(move |on| {
        if on {
            NP_T.with(|t| t.stop());
            let Some(ui) = weak.upgrade() else { return };
            update_np_time(&ui);
            NP_CLOCK.with(|t| {
                let w2 = weak.clone();
                t.start(TimerMode::Repeated, Duration::from_secs(20), move || {
                    if let Some(ui) = w2.upgrade() {
                        update_np_time(&ui);
                    }
                });
            });
            sh.reserve_now_playing();
        } else {
            NP_CLOCK.with(|t| t.stop());
            stop_meter(weak.upgrade().as_ref());
            let sh = sh.clone();
            NP_T.with(|t| t.start(TimerMode::SingleShot, Duration::from_millis(450), move || sh.set_closed_extra(1, None)));
        }
    });
}

fn show(ui: &MainWindow, kind: i32, value: f32, text: String, bar: bool, ms: u64) {
    let Some(sh) = SHELL.with(|s| s.borrow().clone()) else { return };
    let w = if bar { 230.0 } else { 196.0 };
    let a = ui.global::<Activity>();
    a.set_kind(kind);
    a.set_value(value);
    a.set_text(text.into());
    a.set_pill_w(w);
    SHRINK_T.with(|t| t.stop());
    sh.set_closed_extra(0, Some((w + 8.0, 36.0)));
    a.set_show(true);
    if kind <= 2 {
        crate::events::suppress_native_osd();
    }
    let weak = ui.as_weak();
    HIDE_T.with(|h| {
        h.start(TimerMode::SingleShot, Duration::from_millis(ms), move || {
            if let Some(ui) = weak.upgrade() {
                ui.global::<Activity>().set_show(false);
            }
            SHRINK_T.with(|s| s.start(TimerMode::SingleShot, Duration::from_millis(450), || {
                if let Some(sh) = SHELL.with(|s| s.borrow().clone()) {
                    sh.set_closed_extra(0, None);
                }
            }));
        })
    });
}

fn on_volume(ui: &MainWindow, v: f32, muted: bool) {
    let pct = (v * 100.0).round() as i32;
    if LAST_VOL.with(|l| l.replace((pct, muted))) == (pct, muted) || ui.global::<Nav>().get_open() {
        return;
    }
    show(ui, if muted { 1 } else { 0 }, if muted { 0.0 } else { v }, if muted { "0".into() } else { pct.to_string() }, true, 1500);
}

pub fn on_brightness(shell: &Shell, pct: u32) {
    // Registration delivers an initial notification: ignore the first seconds.
    if START.with(|s| s.get()).map_or(true, |s| s.elapsed() < Duration::from_secs(3)) || !HUD_ON.load(Relaxed) {
        return;
    }
    let Some(ui) = shell.ui_handle() else { return };
    if ui.global::<Nav>().get_open() {
        return;
    }
    show(&ui, 2, pct.min(100) as f32 / 100.0, pct.min(100).to_string(), true, 1500);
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
            let (kind, text) = match pct {
                Some(p) if p < 100 || charging => (3, format!("{} {p}%", t("Charging", "Carregando"))),
                _ => (4, t("Plugged in", "Carregador conectado").to_string()),
            };
            show(&ui, kind, p as f32 / 100.0, text, false, 3000);
        }
        return;
    }
    if !ac && pct.is_some() {
        if p <= 20 && !LOW_SHOWN.with(|l| l.replace(true)) {
            show(&ui, 5, p as f32 / 100.0, format!("{} {p}%", t("Battery low", "Bateria fraca")), false, 3000);
        } else if p > 20 {
            LOW_SHOWN.with(|l| l.set(false));
        }
    }
}

/// Wheel over the closed notch: +-2 % volume per notch. Returns true when consumed.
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

/// Notch and Island modes show the local time on the closed shape when nothing else is on it. The 20 s timer exists only then.
fn sync_idle_clock(ui: &MainWindow) {
    let mode = ui.global::<Appearance>().get_mode();
    let want = !ui.global::<Nav>().get_open() && (mode == 1 || mode == 2);
    IDLE_CLOCK.with(|t| {
        if !want {
            t.stop();
        } else if !t.running() {
            update_np_time(ui);
            let w = ui.as_weak();
            t.start(TimerMode::Repeated, Duration::from_secs(20), move || {
                if let Some(ui) = w.upgrade() {
                    update_np_time(&ui);
                }
            });
        }
    });
    if want {
        update_np_time(ui);
    }
}

/// Local clock text for the closed now-playing notch (refreshed every 20 s while it is visible).
fn update_np_time(ui: &MainWindow) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    ui.global::<Activity>().set_np_time(crate::home::fmt_clock(t.wHour, t.wMinute).into());
}
