//! Ambient sound for the Focus Timer: synthesized brown noise and three real rain recordings
//! (light, medium, heavy; CC0, see assets/sounds/README.md) embedded in the exe and decoded only while playing.
//! Streams via Windows WASAPI shared mode with zero network access and no thread while turned off.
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
pub const MODE_RAIN: i32 = 2; // light
pub const MODE_RAIN_MED: i32 = 3;
pub const MODE_RAIN_HEAVY: i32 = 4;

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
#[serde(default)]
struct Saved {
    mode: i32, // 1 brown, 2/3/4 light/medium/heavy rain (remembered preference when toggling on)
    volume: f32, // 0.0..=1.0
    sync: bool, // follow focus timer start/stop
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
            if s.mode != MODE_BROWN && !is_rain(s.mode) {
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
        Self(if seed == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            seed
        })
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

/// A decoded rain recording (interleaved stereo f32 at `rate` Hz), played in a loop.
struct Loop {
    mode: u8,
    data: Vec<f32>,
    rate: f64,
    pos: f64,
}

fn rain_bytes(mode: u8) -> &'static [u8] {
    match mode {
        3 => include_bytes!("../assets/sounds/rain_medium.ogg"),
        4 => include_bytes!("../assets/sounds/rain_heavy.ogg"),
        _ => include_bytes!("../assets/sounds/rain_light.ogg"),
    }
}

/// Decodes one of the embedded CC0 rain recordings. Only runs while a rain mode is playing.
fn decode_rain(mode: u8) -> Option<Loop> {
    use lewton::inside_ogg::OggStreamReader;
    let mut rd = OggStreamReader::new(std::io::Cursor::new(rain_bytes(mode))).ok()?;
    let ch = rd.ident_hdr.audio_channels.max(1) as usize;
    let rate = rd.ident_hdr.audio_sample_rate as f64;
    let mut data = Vec::new();
    while let Ok(Some(pk)) = rd.read_dec_packet_itl() {
        for f in pk.chunks_exact(ch) {
            let l = f[0] as f32 / 32768.0;
            let r = if ch > 1 { f[1] as f32 / 32768.0 } else { l };
            data.push(l);
            data.push(r);
        }
    }
    if data.len() < 4 {
        return None;
    }
    Some(Loop {
        mode,
        data,
        rate,
        pos: 0.0,
    })
}

pub fn is_rain(mode: i32) -> bool {
    (MODE_RAIN..=MODE_RAIN_HEAVY).contains(&mode)
}

pub struct Synth {
    rng_l: XorShift64,
    rng_r: XorShift64,
    // Brown noise leaky integrators
    brown_l: f32,
    brown_r: f32,
    rain: Option<Loop>,
    smooth_vol: f32,
    sample_rate: f32,
}

impl Synth {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            rng_l: XorShift64::new(0x1234_5678_9abc_def1),
            rng_r: XorShift64::new(0xfedc_ba98_7654_3217),
            brown_l: 0.0,
            brown_r: 0.0,
            rain: None,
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

        let (raw_l, raw_r) = match mode {
            1 => {
                let wl = self.rng_l.next_f32();
                let wr = self.rng_r.next_f32();
                // Warm Brownian noise (1-pole leaky integrator scaled for sample rate)
                let k = (950.0 / self.sample_rate).clamp(0.008, 0.045);
                self.brown_l = (self.brown_l + k * wl) / (1.0 + k * 0.92);
                self.brown_r = (self.brown_r + k * wr) / (1.0 + k * 0.92);
                // Slight stereo blend so headphones feel cozy and natural
                let l = (self.brown_l * 0.82 + self.brown_r * 0.18) * 2.2;
                let r = (self.brown_r * 0.82 + self.brown_l * 0.18) * 2.2;
                (l, r)
            }
            2..=4 => {
                if self.rain.as_ref().map(|l| l.mode) != Some(mode) {
                    self.rain = decode_rain(mode);
                }
                match self.rain.as_mut() {
                    Some(lp) => {
                        let frames = lp.data.len() / 2;
                        let i = lp.pos as usize % frames;
                        let j = (i + 1) % frames;
                        let t = lp.pos.fract() as f32;
                        let l = lp.data[i * 2] * (1.0 - t) + lp.data[j * 2] * t;
                        let r = lp.data[i * 2 + 1] * (1.0 - t) + lp.data[j * 2 + 1] * t;
                        lp.pos += lp.rate / self.sample_rate as f64;
                        if lp.pos >= frames as f64 {
                            lp.pos -= frames as f64;
                        }
                        (l * 1.6, r * 1.6)
                    }
                    None => (0.0, 0.0),
                }
            }
            _ => {
                self.rain = None;
                (0.0, 0.0)
            }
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
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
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
            let is_float = fmt.wFormatTag == 3 || (fmt.wFormatTag == 0xFFFE && bits == 32);

            // 100 ms buffer in 100-ns reference time units
            let hns_buf = 1_000_000i64;
            let init_res =
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, hns_buf, 0, fmt_ptr, None);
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
        let m = if is_rain(mode) { mode } else { MODE_BROWN };
        self.saved.mode = m;
        self.active_mode = m;
        self.playing = true;
        self.shared.mode.store(m as u8, Ordering::Relaxed);
        self.shared.set_volume(self.saved.volume);
        self.shared.stop.store(false, Ordering::Relaxed);

        let alive = self.thread.as_ref().is_some_and(|h| !h.is_finished());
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
    g.set_ambient_mode(if eng.playing {
        eng.active_mode
    } else {
        MODE_OFF
    });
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
                    let next = match if eng.playing {
                        eng.active_mode
                    } else {
                        MODE_OFF
                    } {
                        MODE_OFF => MODE_BROWN,
                        MODE_BROWN => MODE_RAIN,
                        MODE_RAIN => MODE_RAIN_MED,
                        MODE_RAIN_MED => MODE_RAIN_HEAVY,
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
    fn brown_and_every_rain_level_are_bounded_and_audible() {
        for mode in 1u8..=4 {
            let mut s = Synth::new(48_000);
            let mut energy = 0.0f32;
            for _ in 0..48_000 {
                let (l, r) = s.next_frame(mode, 0.8);
                assert!(l.is_finite() && r.is_finite());
                assert!(l.abs() <= 1.0 && r.abs() <= 1.0);
                energy += l * l + r * r;
            }
            assert!(energy > 0.1, "mode {mode} should produce audible energy");
        }
    }

    #[test]
    fn rain_levels_get_louder() {
        let rms = |mode: u8| {
            let mut s = Synth::new(48_000);
            let mut e = 0.0f32;
            for _ in 0..96_000 {
                let (l, _) = s.next_frame(mode, 0.8);
                e += l * l;
            }
            e
        };
        assert!(rms(2) < rms(3) && rms(3) < rms(4));
    }

    #[test]
    fn synth_mutes_when_volume_zero() {
        let mut s = Synth::new(48_000);
        let (l, r) = s.next_frame(1, 0.0);
        assert_eq!((l, r), (0.0, 0.0));
    }
}
