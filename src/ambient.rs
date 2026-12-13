//! Synthesized ambient sound (Brown Noise & Soft Rain) for the Focus Timer.
//! Streams stereo procedural PCM via Windows WASAPI shared mode with zero external audio files,
//! zero network access, and zero threads/CPU while turned off.
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use slint::ComponentHandle;

use crate::{MainWindow, TimerState};

pub const MODE_OFF: i32 = 0;
pub const MODE_BROWN: i32 = 1;
pub const MODE_RAIN: i32 = 2;

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
#[serde(default)]
struct Saved {
    mode: i32,    // 1 brown, 2 rain (remembered preference when toggling on)
    volume: f32,  // 0.0..=1.0
    sync: bool,   // follow focus timer start/stop
}

impl Default for Saved {
    fn default() -> Self {
        Saved {
            mode: MODE_BROWN,
            volume: 0.45,
            sync: true,
        }
    }
}

struct Shared {
    stop: AtomicBool,
    mode: AtomicU8,
    volume_bits: AtomicU32,
}

impl Shared {
    fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0)
    }
    fn set_volume(&self, v: f32) {
        self.volume_bits
            .store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

struct Engine {
    saved: Saved,
    playing: bool,
    active_mode: i32,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
}

fn save_path() -> std::path::PathBuf {
    crate::settings::data_dir().join("ambient.json")
}

fn load_saved() -> Saved {
    std::fs::read_to_string(save_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Saved>(&s).ok())
        .map(|mut s| {
            if s.mode != MODE_BROWN && s.mode != MODE_RAIN {
                s.mode = MODE_BROWN;
            }
            s.volume = s.volume.clamp(0.0, 1.0);
            s
        })
        .unwrap_or_default()
}

fn persist(s: &Saved) {
    if let Ok(json) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(save_path(), json);
    }
}

// ---- Pure Rust procedural DSP synthesizer ---------------------------------------------------

struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9e37_79b9_7f4a_7c15 } else { seed })
    }
    #[inline]
    fn next_f32(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        // Map top 24 bits to [-1.0, 1.0]
        ((x >> 40) as i32 as f32 / 8_388_608.0) - 1.0
    }
}

struct Droplet {
    amp: f32,
    decay: f32,
    pan_l: f32,
    pan_r: f32,
    phase: f32,
    step: f32,
}

impl Default for Droplet {
    fn default() -> Self {
        Self {
            amp: 0.0,
            decay: 0.995,
            pan_l: 0.7,
            pan_r: 0.7,
            phase: 0.0,
            step: 0.1,
        }
    }
}

pub struct Synth {
    rng_l: XorShift64,
    rng_r: XorShift64,
    rng_d: XorShift64,
    // Brown noise leaky integrators
    brown_l: f32,
    brown_r: f32,
    // Soft rain filter states (pinkish bed + gentle highpass/lowpass)
    rain_lp_l: f32,
    rain_lp_r: f32,
    rain_hp_l: f32,
    rain_hp_r: f32,
    lfo_phase: f32,
    droplets: [Droplet; 4],
    smooth_vol: f32,
    sample_rate: f32,
}

impl Synth {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            rng_l: XorShift64::new(0x1234_5678_9abc_def1),
            rng_r: XorShift64::new(0xfedc_ba98_7654_3217),
            rng_d: XorShift64::new(0x55aa_33cc_77ee_1199),
            brown_l: 0.0,
            brown_r: 0.0,
            rain_lp_l: 0.0,
            rain_lp_r: 0.0,
            rain_hp_l: 0.0,
            rain_hp_r: 0.0,
            lfo_phase: 0.0,
            droplets: Default::default(),
            smooth_vol: 0.0,
            sample_rate: (sample_rate.max(8000)) as f32,
        }
    }

    #[inline]
    pub fn next_frame(&mut self, mode: u8, target_vol: f32) -> (f32, f32) {
        self.smooth_vol += (target_vol - self.smooth_vol) * 0.0008;
        if self.smooth_vol < 1e-5 && target_vol < 1e-5 {
            return (0.0, 0.0);
        }

        let wl = self.rng_l.next_f32();
        let wr = self.rng_r.next_f32();

        let (raw_l, raw_r) = match mode {
            1 => {
                // Warm Brownian noise (1-pole leaky integrator scaled for sample rate)
                let k = (950.0 / self.sample_rate).clamp(0.008, 0.045);
                self.brown_l = (self.brown_l + k * wl) / (1.0 + k * 0.92);
                self.brown_r = (self.brown_r + k * wr) / (1.0 + k * 0.92);
                // Slight stereo blend so headphones feel cozy and natural
                let l = (self.brown_l * 0.82 + self.brown_r * 0.18) * 2.2;
                let r = (self.brown_r * 0.82 + self.brown_l * 0.18) * 2.2;
                (l, r)
            }
            2 => {
                // Soft Rain: gentle band-shaped rainfall bed + slow organic swell + soft droplets
                self.lfo_phase += 0.14 * std::f32::consts::TAU / self.sample_rate;
                if self.lfo_phase > std::f32::consts::TAU {
                    self.lfo_phase -= std::f32::consts::TAU;
                }
                let swell = 0.84 + 0.16 * self.lfo_phase.sin();

                let lp_k = (2400.0 / self.sample_rate).clamp(0.04, 0.35);
                let hp_k = (260.0 / self.sample_rate).clamp(0.003, 0.05);
                self.rain_lp_l += lp_k * (wl - self.rain_lp_l);
                self.rain_lp_r += lp_k * (wr - self.rain_lp_r);
                self.rain_hp_l += hp_k * (self.rain_lp_l - self.rain_hp_l);
                self.rain_hp_r += hp_k * (self.rain_lp_r - self.rain_hp_r);

                let mut l = (self.rain_lp_l - self.rain_hp_l * 0.65) * 0.55 * swell;
                let mut r = (self.rain_lp_r - self.rain_hp_r * 0.65) * 0.55 * swell;

                // Soft rain droplets (sparse damped tiny pings)
                let trigger_prob = 5.5 / self.sample_rate;
                for d in &mut self.droplets {
                    if d.amp < 0.0008 {
                        let u = (self.rng_d.next_f32() + 1.0) * 0.5;
                        if u < trigger_prob {
                            let pan = (self.rng_d.next_f32() + 1.0) * 0.5;
                            let freq = 750.0 + ((self.rng_d.next_f32() + 1.0) * 0.5) * 1400.0;
                            d.amp = 0.08 + ((self.rng_d.next_f32() + 1.0) * 0.5) * 0.12;
                            d.decay = (-1.0 / (self.sample_rate * 0.018)).exp();
                            d.pan_l = (1.0 - pan).sqrt();
                            d.pan_r = pan.sqrt();
                            d.phase = 0.0;
                            d.step = freq * std::f32::consts::TAU / self.sample_rate;
                        }
                    } else {
                        let s = d.phase.sin() * d.amp;
                        l += s * d.pan_l;
                        r += s * d.pan_r;
                        d.phase += d.step;
                        d.amp *= d.decay;
                    }
                }
                (l, r)
            }
            _ => (0.0, 0.0),
        };

        let gain = self.smooth_vol * 0.55;
        ((raw_l * gain).tanh(), (raw_r * gain).tanh())
    }
}

// ---- Windows WASAPI Shared-Mode Renderer ----------------------------------------------------

fn audio_thread(shared: Arc<Shared>) {
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::*;

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let res = (|| -> windows::core::Result<()> {
            let en: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dev = en.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
            let fmt_ptr = client.GetMixFormat()?;
            if fmt_ptr.is_null() {
                return Ok(());
            }
            let fmt = *fmt_ptr;
            let channels = fmt.nChannels.max(1) as usize;
            let sample_rate = fmt.nSamplesPerSec.max(8000);
            let bits = fmt.wBitsPerSample;
            let is_float = fmt.wFormatTag == 3
                || (fmt.wFormatTag == 0xFFFE && bits == 32);

            // 100 ms buffer in 100-ns reference time units
            let hns_buf = 1_000_000i64;
            let init_res = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                0,
                hns_buf,
                0,
                fmt_ptr,
                None,
            );
            CoTaskMemFree(Some(fmt_ptr as *const _));
            init_res?;

            let buf_frames = client.GetBufferSize()?;
            let render: IAudioRenderClient = client.GetService()?;
            client.Start()?;

            let mut synth = Synth::new(sample_rate);
            let mut fade_frames = 0u32;

            loop {
                let stopping = shared.stop.load(Ordering::Relaxed);
                let mode = shared.mode.load(Ordering::Relaxed);
                let target_vol = if stopping || mode == 0 {
                    0.0
                } else {
                    shared.volume()
                };

                let padding = client.GetCurrentPadding().unwrap_or(0);
                let avail = buf_frames.saturating_sub(padding);
                if avail > 0 {
                    if let Ok(dst) = render.GetBuffer(avail) {
                        if is_float {
                            let slice = std::slice::from_raw_parts_mut(
                                dst as *mut f32,
                                avail as usize * channels,
                            );
                            for f in 0..avail as usize {
                                let (l, r) = synth.next_frame(mode, target_vol);
                                let base = f * channels;
                                slice[base] = l;
                                if channels >= 2 {
                                    slice[base + 1] = r;
                                    for ch in 2..channels {
                                        slice[base + ch] = 0.0;
                                    }
                                }
                            }
                        } else if bits == 16 {
                            let slice = std::slice::from_raw_parts_mut(
                                dst as *mut i16,
                                avail as usize * channels,
                            );
                            for f in 0..avail as usize {
                                let (l, r) = synth.next_frame(mode, target_vol);
                                let base = f * channels;
                                slice[base] = (l.clamp(-1.0, 1.0) * 32767.0) as i16;
                                if channels >= 2 {
                                    slice[base + 1] = (r.clamp(-1.0, 1.0) * 32767.0) as i16;
                                    for ch in 2..channels {
                                        slice[base + ch] = 0;
                                    }
                                }
                            }
                        }
                        let _ = render.ReleaseBuffer(avail, 0);
                    }
                    if stopping {
                        fade_frames += avail;
                        if fade_frames >= sample_rate / 15 {
                            break;
                        }
                    }
                }
                if stopping && fade_frames >= sample_rate / 15 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(16));
            }

            let _ = client.Stop();
            Ok(())
        })();
        let _ = res;
        CoUninitialize();
    }
}

// ---- Engine control & Slint wiring ----------------------------------------------------------

impl Engine {
    fn start(&mut self, mode: i32) {
        let m = if mode == MODE_RAIN { MODE_RAIN } else { MODE_BROWN };
        self.saved.mode = m;
        self.active_mode = m;
        self.playing = true;
        self.shared.mode.store(m as u8, Ordering::Relaxed);
        self.shared.set_volume(self.saved.volume);
        self.shared.stop.store(false, Ordering::Relaxed);

        let alive = self
            .thread
            .as_ref()
            .is_some_and(|h| !h.is_finished());
        if !alive {
            if let Some(old) = self.thread.take() {
                let _ = old.join();
            }
            let sh = self.shared.clone();
            self.thread = Some(std::thread::spawn(move || audio_thread(sh)));
        }
    }

    fn stop(&mut self) {
        self.playing = false;
        self.active_mode = MODE_OFF;
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.mode.store(0, Ordering::Relaxed);
        if let Some(h) = self.thread.take() {
            // Detach or let it finish its short 60ms fade-out cleanly without blocking UI
            std::thread::spawn(move || {
                let _ = h.join();
            });
        }
    }
}

fn push_ui(ui: &MainWindow, eng: &Engine) {
    let g = ui.global::<TimerState>();
    g.set_ambient_mode(if eng.playing { eng.active_mode } else { MODE_OFF });
    g.set_ambient_playing(eng.playing);
    g.set_ambient_volume(eng.saved.volume);
    g.set_ambient_sync(eng.saved.sync);
}

pub fn init(ui: &MainWindow) {
    let saved = load_saved();
    let shared = Arc::new(Shared {
        stop: AtomicBool::new(true),
        mode: AtomicU8::new(0),
        volume_bits: AtomicU32::new(saved.volume.to_bits()),
    });
    let eng = Engine {
        saved,
        playing: false,
        active_mode: MODE_OFF,
        shared,
        thread: None,
    };
    push_ui(ui, &eng);
    ENGINE.with(|e| *e.borrow_mut() = Some(eng));

    let g = ui.global::<TimerState>();
    {
        let weak = ui.as_weak();
        g.on_ambient_set_mode(move |mode| {
            ENGINE.with(|e| {
                if let Some(eng) = e.borrow_mut().as_mut() {
                    if mode == MODE_OFF || (eng.playing && eng.active_mode == mode) {
                        eng.stop();
                    } else {
                        eng.start(mode);
                        persist(&eng.saved);
                    }
                    if let Some(ui) = weak.upgrade() {
                        push_ui(&ui, eng);
                    }
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_ambient_toggle(move || {
            ENGINE.with(|e| {
                if let Some(eng) = e.borrow_mut().as_mut() {
                    let next = match if eng.playing { eng.active_mode } else { MODE_OFF } {
                        MODE_OFF => MODE_BROWN,
                        MODE_BROWN => MODE_RAIN,
                        _ => MODE_OFF,
                    };
                    if next == MODE_OFF {
                        eng.stop();
                    } else {
                        eng.start(next);
                        persist(&eng.saved);
                    }
                    if let Some(ui) = weak.upgrade() {
                        push_ui(&ui, eng);
                    }
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_ambient_set_volume(move |v| {
            let v = v.clamp(0.0, 1.0);
            ENGINE.with(|e| {
                if let Some(eng) = e.borrow_mut().as_mut() {
                    eng.saved.volume = v;
                    eng.shared.set_volume(v);
                    persist(&eng.saved);
                    if let Some(ui) = weak.upgrade() {
                        push_ui(&ui, eng);
                    }
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_ambient_set_sync(move |sync| {
            ENGINE.with(|e| {
                if let Some(eng) = e.borrow_mut().as_mut() {
                    eng.saved.sync = sync;
                    persist(&eng.saved);
                    if let Some(ui) = weak.upgrade() {
                        push_ui(&ui, eng);
                    }
                }
            });
        });
    }
}

/// Called by `src/timer.rs` whenever the focus timer starts, pauses, resets, or switches focus/break.
pub fn on_timer_state(ui: &MainWindow, running: bool, on_break: bool) {
    ENGINE.with(|e| {
        if let Some(eng) = e.borrow_mut().as_mut() {
            if !eng.saved.sync {
                return;
            }
            let want = running && !on_break;
            if want && !eng.playing {
                let m = eng.saved.mode;
                eng.start(m);
                push_ui(ui, eng);
            } else if !want && eng.playing {
                eng.stop();
                push_ui(ui, eng);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synth_produces_bounded_stereo_signal_for_brown_and_rain() {
        let mut s = Synth::new(48_000);
        let mut energy_brown = 0.0f32;
        for _ in 0..4800 {
            let (l, r) = s.next_frame(1, 0.8);
            assert!(l.is_finite() && r.is_finite());
            assert!(l.abs() <= 1.0 && r.abs() <= 1.0);
            energy_brown += l * l + r * r;
        }
        assert!(energy_brown > 0.1, "brown noise should produce audible energy");

        let mut energy_rain = 0.0f32;
        for _ in 0..4800 {
            let (l, r) = s.next_frame(2, 0.8);
            assert!(l.is_finite() && r.is_finite());
            assert!(l.abs() <= 1.0 && r.abs() <= 1.0);
            energy_rain += l * l + r * r;
        }
        assert!(energy_rain > 0.1, "soft rain should produce audible energy");
    }

    #[test]
    fn synth_mutes_when_volume_zero() {
        let mut s = Synth::new(48_000);
        let (l, r) = s.next_frame(1, 0.0);
        assert_eq!((l, r), (0.0, 0.0));
    }
}
