use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer};
use windows::core::{implement, Ref, HRESULT};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};

use crate::shell::Shell;
use crate::{ControlsState, MainWindow, Nav};

const WIDTH: usize = 320;
const HEIGHT: usize = 180;
const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const FRAME_INTERVAL: Duration = Duration::from_millis(67);
type Frame = SharedPixelBuffer<Rgb8Pixel>;
type Sample = windows::core::Result<Option<Frame>>;

fn unavailable() -> windows::core::Error {
    windows::core::Error::from_hresult(HRESULT(0x80004005_u32 as i32))
}

struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct MediaFoundation;
impl Drop for MediaFoundation {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

struct Source(IMFMediaSource);
impl Drop for Source {
    fn drop(&mut self) {
        let _ = unsafe { self.0.Shutdown() };
    }
}

fn attributes(capacity: u32) -> windows::core::Result<IMFAttributes> {
    let mut attrs = None;
    unsafe { MFCreateAttributes(&mut attrs, capacity)? };
    attrs.ok_or_else(unavailable)
}

fn camera() -> windows::core::Result<Source> {
    let attrs = attributes(1)?;
    unsafe {
        attrs.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        let mut devices = ptr::null_mut();
        let mut count = 0;
        MFEnumDeviceSources(&attrs, &mut devices, &mut count)?;
        if devices.is_null() {
            return Err(unavailable());
        }
        // Media Foundation allocates the array with COM and transfers ownership of each reference.
        let entries = std::slice::from_raw_parts_mut(devices, count as usize);
        let first = entries.first_mut().and_then(Option::take);
        for entry in entries {
            entry.take();
        }
        CoTaskMemFree(Some(devices.cast()));
        Ok(Source(first.ok_or_else(unavailable)?.ActivateObject()?))
    }
}

#[implement(IMFSourceReaderCallback)]
struct Callback {
    frames: mpsc::Sender<Sample>,
    format: Arc<AtomicU64>,
    stride: Arc<AtomicI32>,
}

impl IMFSourceReaderCallback_Impl for Callback_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _: u32,
        flags: u32,
        _: i64,
        sample: Ref<IMFSample>,
    ) -> windows::core::Result<()> {
        let result = status.ok().and_then(|()| {
            let invalid = MF_SOURCE_READERF_ERROR.0
                | MF_SOURCE_READERF_ENDOFSTREAM.0
                | MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0;
            if flags & invalid as u32 != 0 {
                return Err(unavailable());
            }
            sample
                .as_ref()
                .map(|sample| {
                    frame(
                        sample,
                        self.format.load(Ordering::Relaxed),
                        self.stride.load(Ordering::Relaxed),
                    )
                })
                .transpose()
        });
        let _ = self.frames.send(result);
        Ok(())
    }

    fn OnFlush(&self, _: u32) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnEvent(&self, _: u32, _: Ref<IMFMediaEvent>) -> windows::core::Result<()> {
        Ok(())
    }
}

fn frame(sample: &IMFSample, format: u64, signed_stride: i32) -> windows::core::Result<Frame> {
    let (width, height) = ((format >> 32) as usize, format as u32 as usize);
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return Err(unavailable());
    }
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut len) = (ptr::null_mut(), 0);
        buffer.Lock(&mut data, None, Some(&mut len))?;
        // Lock exposes the contiguous RGB32 buffer, typically a bottom-up DIB.
        let stride = if signed_stride == 0 {
            -(width as i32 * 4)
        } else {
            signed_stride
        };
        let pitch = stride.unsigned_abs() as usize;
        let result =
            if data.is_null() || pitch < width * 4 || (len as usize) < pitch.saturating_mul(height)
            {
                Err(unavailable())
            } else {
                let bytes = std::slice::from_raw_parts(data, len as usize);
                Ok(mirror(width, height, |x, y| {
                    rgb32_pixel(bytes, stride, height, x, y)
                }))
            };
        let _ = buffer.Unlock();
        result
    }
}

fn rgb32_pixel(bytes: &[u8], stride: i32, height: usize, x: usize, y: usize) -> [u8; 3] {
    let row = if stride < 0 { height - 1 - y } else { y };
    let offset = row * stride.unsigned_abs() as usize + x * 4;
    [bytes[offset + 2], bytes[offset + 1], bytes[offset]]
}

fn mirror(width: usize, height: usize, pixel: impl Fn(usize, usize) -> [u8; 3]) -> Frame {
    let crop_width = width.min(height * WIDTH / HEIGHT).max(1);
    let crop_height = height.min(width * HEIGHT / WIDTH).max(1);
    let left = (width - crop_width) / 2;
    let top = (height - crop_height) / 2;
    let mut output = Frame::new(WIDTH as u32, HEIGHT as u32);
    let pixels = output.make_mut_slice();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let [r, g, b] = pixel(
                left + crop_width - 1 - x * crop_width / WIDTH,
                top + y * crop_height / HEIGHT,
            );
            pixels[y * WIDTH + x] = Rgb8Pixel { r, g, b };
        }
    }
    output
}

fn preview(cancel: &AtomicBool, frame_ready: impl Fn(Frame)) -> windows::core::Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let _com = Com;
    unsafe { MFStartup(MF_VERSION, 0)? };
    let _platform = MediaFoundation;
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let source = camera()?;

    let (frames, samples) = mpsc::channel();
    let format = Arc::new(AtomicU64::new(0));
    let stride = Arc::new(AtomicI32::new(0));
    let callback: IMFSourceReaderCallback = Callback {
        frames,
        format: format.clone(),
        stride: stride.clone(),
    }
    .into();
    let attrs = attributes(2)?;
    unsafe {
        attrs.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &callback)?;
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromMediaSource(&source.0, &attrs)?;
        let mut best: Option<(u64, IMFMediaType)> = None;
        for index in 0..128 {
            let Ok(media) = reader.GetNativeMediaType(STREAM, index) else {
                break;
            };
            let Ok(size) = media.GetUINT64(&MF_MT_FRAME_SIZE) else {
                continue;
            };
            let (w, h) = (size >> 32, size & 0xffff_ffff);
            let rate = media.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or((15 << 32) | 1);
            let fps = (rate >> 32) / (rate & 0xffff_ffff).max(1);
            let score = w.abs_diff(WIDTH as u64) + h.abs_diff(HEIGHT as u64) + 8 * fps.abs_diff(15);
            if best.as_ref().is_none_or(|(previous, _)| score < *previous) {
                best = Some((score, media));
            }
        }
        if let Some((_, native)) = best {
            reader.SetCurrentMediaType(STREAM, None, &native)?;
        }
        let output = MFCreateMediaType()?;
        output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        reader.SetCurrentMediaType(STREAM, None, &output)?;
        let current = reader.GetCurrentMediaType(STREAM)?;
        format.store(current.GetUINT64(&MF_MT_FRAME_SIZE)?, Ordering::Relaxed);
        stride.store(
            current.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(0) as i32,
            Ordering::Relaxed,
        );

        let mut last_frame = Instant::now();
        while !cancel.load(Ordering::Acquire) {
            let started = Instant::now();
            reader.ReadSample(STREAM, 0, None, None, None, None)?;
            loop {
                if cancel.load(Ordering::Acquire) {
                    return Ok(());
                }
                match samples.recv_timeout(Duration::from_millis(25)) {
                    Ok(result) => {
                        if let Some(frame) = result? {
                            last_frame = Instant::now();
                            if !cancel.load(Ordering::Acquire) {
                                frame_ready(frame);
                            }
                        }
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout)
                        if last_frame.elapsed() < Duration::from_secs(2) => {}
                    Err(_) => return Err(unavailable()),
                }
            }
            if last_frame.elapsed() >= Duration::from_secs(2) {
                return Err(unavailable());
            }
            std::thread::sleep(FRAME_INTERVAL.saturating_sub(started.elapsed()));
        }
    }
    Ok(())
}

#[derive(Clone, Default)]
struct Session(Arc<Mutex<Option<Arc<AtomicBool>>>>);

struct SessionGuard {
    session: Session,
    cancel: Arc<AtomicBool>,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.session.finish(&self.cancel);
    }
}

impl Session {
    fn try_start(&self) -> Option<(Arc<AtomicBool>, SessionGuard)> {
        let mut active = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if active.is_some() {
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *active = Some(cancel.clone());
        let guard = SessionGuard {
            session: self.clone(),
            cancel: cancel.clone(),
        };
        Some((cancel, guard))
    }

    fn stop(&self) {
        if let Some(cancel) = self.0.lock().unwrap_or_else(|e| e.into_inner()).take() {
            cancel.store(true, Ordering::Release);
        }
    }

    fn finish(&self, cancel: &Arc<AtomicBool>) {
        let mut active = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if active.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, cancel)) {
            *active = None;
        }
    }
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let session = Session::default();
    let weak = ui.as_weak();
    let current = session.clone();
    ui.global::<ControlsState>().on_open_camera(move || {
        let Some(ui) = weak.upgrade() else { return };
        let Some((cancel, guard)) = current.try_start() else {
            return;
        };
        let g = ui.global::<ControlsState>();
        g.set_camera_panel(true);
        g.set_camera_ready(false);
        g.set_camera_error(false);
        g.set_camera_frame(Image::default());
        let weak = weak.clone();
        std::thread::spawn(move || {
            let _guard = guard;
            let result = preview(&cancel, |frame| {
                let guard = cancel.clone();
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if guard.load(Ordering::Acquire) {
                        return;
                    }
                    let g = ui.global::<ControlsState>();
                    g.set_camera_frame(Image::from_rgb8(frame));
                    g.set_camera_ready(true);
                });
            });
            drop(_guard);
            if result.is_err() {
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if cancel.load(Ordering::Acquire) {
                        return;
                    }
                    let g = ui.global::<ControlsState>();
                    g.set_camera_ready(false);
                    g.set_camera_error(true);
                    g.set_camera_frame(Image::default());
                });
            }
        });
    });
    let weak = ui.as_weak();
    let current = session.clone();
    ui.global::<ControlsState>().on_close_camera(move || {
        current.stop();
        if let Some(ui) = weak.upgrade() {
            clear(&ui);
        }
    });
    shell.on_view_change(move |ui| {
        let nav = ui.global::<Nav>();
        if !nav.get_open() || nav.get_page() != 7 {
            session.stop();
            clear(ui);
        }
    });
}

fn clear(ui: &MainWindow) {
    let g = ui.global::<ControlsState>();
    g.set_camera_panel(false);
    g.set_camera_ready(false);
    g.set_camera_error(false);
    g.set_camera_frame(Image::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirrors_horizontally_and_keeps_vertical_order() {
        let frame = mirror(320, 180, |x, y| [(x % 256) as u8, y as u8, 0]);
        let frame = frame.as_slice();
        assert_eq!(frame.len(), WIDTH * HEIGHT);
        assert_eq!(frame[0].r, (319 % 256) as u8);
        assert_eq!(frame[319].r, 0);
        assert_eq!(frame[179 * WIDTH].g, 179);
    }

    #[test]
    fn session_reopens_after_stop_or_thread_exit() {
        let session = Session::default();

        // Open -> reject duplicate -> stop -> reopen immediately while old thread is still unwinding.
        let (first_cancel, first_guard) = session.try_start().expect("first open");
        assert!(
            session.try_start().is_none(),
            "duplicate open blocked while active"
        );
        session.stop();
        assert!(
            first_cancel.load(Ordering::Acquire),
            "stop cancels active session"
        );

        let (second_cancel, second_guard) = session.try_start().expect("reopen after stop");
        assert!(!second_cancel.load(Ordering::Acquire));

        // Late exit of the first worker must not clear the newly reopened session.
        drop(first_guard);
        assert!(
            session.try_start().is_none(),
            "second session stays active after stale guard drop"
        );

        // When the active worker thread exits (normal or error), its guard clears the session so reopen works.
        drop(second_guard);
        let (third_cancel, third_guard) = session.try_start().expect("reopen after worker exit");
        assert!(!third_cancel.load(Ordering::Acquire));
        drop(third_guard);
    }
}

#[cfg(test)]
mod orientation_tests {
    use super::*;

    #[test]
    fn bottom_up_bgr_rows_become_an_upright_mirror() {
        let mut source = vec![0; WIDTH * HEIGHT * 4];
        let top_right = ((HEIGHT - 1) * WIDTH + WIDTH - 1) * 4;
        source[top_right..top_right + 3].copy_from_slice(&[1, 2, 3]);
        source[..3].copy_from_slice(&[4, 5, 6]);

        let pitch = (WIDTH * 4) as i32;
        let frame = mirror(WIDTH, HEIGHT, |x, y| {
            rgb32_pixel(&source, -pitch, HEIGHT, x, y)
        });
        let pixels = frame.as_slice();
        assert_eq!((pixels[0].r, pixels[0].g, pixels[0].b), (3, 2, 1));
        let last = pixels.last().unwrap();
        assert_eq!((last.r, last.g, last.b), (6, 5, 4));
        assert_eq!(rgb32_pixel(&source, pitch, HEIGHT, 0, 0), [6, 5, 4]);
    }
}
