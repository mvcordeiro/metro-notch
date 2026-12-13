use std::cell::RefCell;
use std::ptr;
use std::time::Duration;

use slint::{
    ComponentHandle, Image, PhysicalPosition, PhysicalSize, Rgba8Pixel, SharedPixelBuffer, Timer,
    TimerMode,
};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, IsWindowVisible};

use crate::shell::Shell;
use crate::{Appearance, ControlsState, MainWindow, OcrSelection};

type Pixels = SharedPixelBuffer<Rgba8Pixel>;

thread_local! {
    static ACTIVE_SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    static FEEDBACK_TIMER: Timer = Timer::default();
    static SELECTOR: RefCell<Option<OcrSelection>> = const { RefCell::new(None) };
}

fn monitor_at_cursor() -> Option<RECT> {
    let mut cursor = POINT::default();
    unsafe {
        GetCursorPos(&mut cursor).ok()?;
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(monitor, &mut info)
            .as_bool()
            .then_some(info.rcMonitor)
    }
}

fn snapshot(rect: RECT) -> Option<Pixels> {
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if !(1..=8192).contains(&w)
        || !(1..=8192).contains(&h)
        || i64::from(w) * i64::from(h) > 34_000_000
    {
        return None;
    }
    unsafe {
        let screen = GetDC(None);
        if screen.0.is_null() {
            return None;
        }
        let result = (|| {
            let dc = CreateCompatibleDC(Some(screen));
            if dc.0.is_null() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut data = ptr::null_mut();
            let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut data, None, 0);
            let result = bitmap.ok().and_then(|bitmap| {
                let previous = SelectObject(dc, HGDIOBJ(bitmap.0));
                let result = if data.is_null() || previous.0.is_null() {
                    None
                } else {
                    BitBlt(
                        dc,
                        0,
                        0,
                        w,
                        h,
                        Some(screen),
                        rect.left,
                        rect.top,
                        ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0),
                    )
                    .ok()
                    .filter(|()| GdiFlush().as_bool())
                    .map(|()| {
                        let bytes = std::slice::from_raw_parts(
                            data.cast::<u8>(),
                            w as usize * h as usize * 4,
                        );
                        let mut image = Pixels::new(w as u32, h as u32);
                        for (dst, src) in image
                            .make_mut_bytes()
                            .chunks_exact_mut(4)
                            .zip(bytes.chunks_exact(4))
                        {
                            dst.copy_from_slice(&[src[2], src[1], src[0], 255]);
                        }
                        image
                    })
                };
                if !previous.0.is_null() {
                    SelectObject(dc, previous);
                }
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                result
            });
            let _ = DeleteDC(dc);
            result
        })();
        ReleaseDC(None, screen);
        result
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Area {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

fn area(width: u32, height: u32, selection: [f32; 4]) -> Option<Area> {
    if selection.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let [x1, y1, x2, y2] = selection.map(|v| v.clamp(0.0, 1.0));
    let x = (x1.min(x2) * width as f32).floor() as u32;
    let y = (y1.min(y2) * height as f32).floor() as u32;
    let right = (x1.max(x2) * width as f32).ceil() as u32;
    let bottom = (y1.max(y2) * height as f32).ceil() as u32;
    let (width, height) = (right - x, bottom - y);
    (width >= 4 && height >= 4).then_some(Area {
        x,
        y,
        width,
        height,
    })
}

fn recognize(image: Pixels, area: Area) -> windows::core::Result<String> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let result = (|| {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages().or_else(|_| {
            let language = OcrEngine::AvailableRecognizerLanguages()?.GetAt(0)?;
            OcrEngine::TryCreateFromLanguage(&language)
        })?;
        let max = OcrEngine::MaxImageDimension()?;
        let small = area.width < 320 || area.height < 160;
        let margin = if small {
            16.min(max.saturating_sub(1) / 2)
        } else {
            0
        };
        let limit = max - 2 * margin;
        let scale = u64::from(limit.min(area.width.max(area.height)));
        let denominator = u64::from(area.width.max(area.height));
        let width = ((u64::from(area.width) * scale / denominator) as u32).max(1);
        let height = ((u64::from(area.height) * scale / denominator) as u32).max(1);
        let bytes = image.as_bytes();
        let mut gray = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            let src_y = area.y + (u64::from(y) * u64::from(area.height) / u64::from(height)) as u32;
            for x in 0..width {
                let src_x =
                    area.x + (u64::from(x) * u64::from(area.width) / u64::from(width)) as u32;
                let offset = (src_y as usize * image.width() as usize + src_x as usize) * 4;
                let r = u16::from(bytes[offset]);
                let g = u16::from(bytes[offset + 1]);
                let b = u16::from(bytes[offset + 2]);
                gray.push(((77 * r + 150 * g + 29 * b) >> 8) as u8);
            }
        }
        let (gray, width, height) = if small {
            let source = image::GrayImage::from_raw(width, height, gray)
                .expect("grayscale pixels match the scaled selection");
            let factor = if width < 160 || height < 80 { 3 } else { 2 };
            let ratio = (f64::from(limit) / f64::from(width.max(height))).min(factor as f64);
            let scaled_width = ((f64::from(width) * ratio) as u32).max(1);
            let scaled_height = ((f64::from(height) * ratio) as u32).max(1);
            let source = image::imageops::resize(
                &source,
                scaled_width,
                scaled_height,
                image::imageops::FilterType::Triangle,
            );
            let width = scaled_width + 2 * margin;
            let height = scaled_height + 2 * margin;
            let mut padded = image::GrayImage::from_pixel(width, height, image::Luma([255]));
            image::imageops::replace(&mut padded, &source, i64::from(margin), i64::from(margin));
            (padded.into_raw(), width, height)
        } else {
            (gray, width, height)
        };
        let writer = DataWriter::new()?;
        writer.WriteBytes(&gray)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &writer.DetachBuffer()?,
            BitmapPixelFormat::Gray8,
            width as i32,
            height as i32,
        )?;
        Ok(engine.RecognizeAsync(&bitmap)?.join()?.Text()?.to_string())
    })();
    unsafe { RoUninitialize() };
    result
}

fn dismiss() {
    SELECTOR.with(|selector| {
        if let Some(window) = selector.take() {
            let _ = window.hide();
        }
    });
}

fn feedback(ui: &MainWindow, shell: &Shell, status: i32) {
    let controls = ui.global::<ControlsState>();
    controls.set_ocr_busy(false);
    controls.set_ocr_status(status);
    if !shell.is_open() {
        shell.open(Some(7));
    }
    let weak = ui.as_weak();
    FEEDBACK_TIMER.with(|timer| {
        timer.stop();
        if status != 0 {
            timer.start(TimerMode::SingleShot, Duration::from_secs(3), move || {
                if let Some(ui) = weak.upgrade() {
                    ui.global::<ControlsState>().set_ocr_status(0);
                }
            });
        }
    });
}

fn select(
    ui: &MainWindow,
    shell: &Shell,
    rect: RECT,
    pixels: Pixels,
) -> Result<(), slint::PlatformError> {
    let window = OcrSelection::new()?;
    window.set_screenshot(Image::from_rgba8(pixels.clone()));
    window
        .window()
        .set_position(PhysicalPosition::new(rect.left, rect.top));
    window
        .window()
        .set_size(PhysicalSize::new(pixels.width(), pixels.height()));

    let (weak, sh) = (ui.as_weak(), shell.clone());
    window.on_cancel(move || {
        dismiss();
        if let Some(ui) = weak.upgrade() {
            feedback(&ui, &sh, 0);
        }
    });
    let window_weak = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(window) = window_weak.upgrade() {
            window.invoke_cancel();
        }
        slint::CloseRequestResponse::HideWindow
    });

    let weak = ui.as_weak();
    let pixels = RefCell::new(Some(pixels));
    window.on_capture(move |x1, y1, x2, y2| {
        let mut pixels = pixels.borrow_mut();
        let Some(image) = pixels.as_ref() else { return };
        let Some(region) = area(image.width(), image.height(), [x1, y1, x2, y2]) else {
            return;
        };
        let Some(image) = pixels.take() else { return };
        dismiss();
        let weak = weak.clone();
        std::thread::spawn(move || {
            let result = recognize(image, region);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let status = match result {
                    Ok(text) if text.trim().is_empty() => 2,
                    Ok(text) => {
                        if crate::shelf::copy_text_with_feedback(
                            &text,
                            Some(crate::settings::t(
                                "Text copied to the clipboard",
                                "Texto copiado para a área de transferência",
                            )),
                        ) {
                            crate::shelf::remember_ocr_text(text);
                            1
                        } else {
                            4
                        }
                    }
                    Err(error) => {
                        eprintln!("Windows OCR recognition failed: {error}");
                        3
                    }
                };
                ui.global::<ControlsState>().invoke_ocr_finished(status);
            });
        });
    });

    window.show()?;
    window
        .window()
        .set_position(PhysicalPosition::new(rect.left, rect.top));
    window.window().set_size(PhysicalSize::new(
        rect.right.abs_diff(rect.left),
        rect.bottom.abs_diff(rect.top),
    ));
    SELECTOR.with(|selector| {
        selector.replace(Some(window));
    });
    Ok(())
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    ACTIVE_SHELL.with(|slot| slot.replace(Some(shell.clone())));
    let (weak, sh) = (ui.as_weak(), shell.clone());
    ui.global::<ControlsState>().on_ocr_finished(move |status| {
        if let Some(ui) = weak.upgrade() {
            feedback(&ui, &sh, status);
        }
    });
    let (weak, sh) = (ui.as_weak(), shell.clone());
    ui.global::<ControlsState>().on_start_ocr(move || {
        let Some(ui) = weak.upgrade() else { return };
        let controls = ui.global::<ControlsState>();
        if controls.get_ocr_busy() {
            return;
        }
        let Some(rect) = monitor_at_cursor() else {
            feedback(&ui, &sh, 5);
            return;
        };
        FEEDBACK_TIMER.with(Timer::stop);
        controls.set_ocr_busy(true);
        controls.set_ocr_status(0);
        let delay = ui.global::<Appearance>().get_close_ms().min(1500) as u64 + 140;
        sh.close();
        let (weak, shell) = (weak.clone(), sh.clone());
        slint::Timer::single_shot(Duration::from_millis(delay), move || {
            let hwnd = shell.hwnd();
            let was_visible = unsafe { IsWindowVisible(hwnd).as_bool() };
            crate::win::show(hwnd, false);
            // Flush the compositor after hiding the notch before capturing the monitor.
            std::thread::spawn(move || {
                let _ = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() };
                let image = snapshot(rect);
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    let shell = ACTIVE_SHELL.with(|slot| slot.borrow().clone());
                    if let Some(shell) = shell {
                        if was_visible {
                            crate::win::show(shell.hwnd(), true);
                        }
                        if image.is_none_or(|pixels| select(&ui, &shell, rect, pixels).is_err()) {
                            feedback(&ui, &shell, 5);
                        }
                    }
                });
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_reversed_selection_to_screen_edges() {
        assert_eq!(
            area(100, 100, [1.2, 0.75, 0.25, -0.1]),
            Some(Area {
                x: 25,
                y: 0,
                width: 75,
                height: 75
            })
        );
        assert_eq!(area(100, 100, [0.5, 0.5, 0.5, 0.5]), None);
    }
}
