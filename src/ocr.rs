use std::cell::RefCell;
use std::ptr;
use std::time::Duration;

use slint::{
    ComponentHandle, Image, PhysicalPosition, PhysicalSize, Rgba8Pixel, SharedPixelBuffer,
};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::shell::Shell;
use crate::{Appearance, ControlsState, MainWindow, OcrSelection};

type Pixels = SharedPixelBuffer<Rgba8Pixel>;

thread_local! {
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
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let result = (|| {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let max = OcrEngine::MaxImageDimension()?;
        let scale = u64::from(max.min(area.width.max(area.height)));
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
    unsafe { CoUninitialize() };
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
    window.window().set_fullscreen(true);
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

    let (weak, sh) = (ui.as_weak(), shell.clone());
    let hwnd = sh.hwnd().0 as isize;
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
                        if crate::shelf::copy_private_text(
                            windows::Win32::Foundation::HWND(hwnd as *mut _),
                            &text,
                        ) {
                            1
                        } else {
                            4
                        }
                    }
                    Err(_) => 3,
                };
                ui.global::<ControlsState>().invoke_ocr_finished(status);
            });
        });
    });

    window.show()?;
    SELECTOR.with(|selector| {
        selector.replace(Some(window));
    });
    Ok(())
}

pub fn init(ui: &MainWindow, shell: &Shell) {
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
        controls.set_ocr_busy(true);
        controls.set_ocr_status(0);
        let delay = ui.global::<Appearance>().get_close_ms().min(1500) as u64 + 140;
        sh.close();
        let weak = weak.clone();
        slint::Timer::single_shot(Duration::from_millis(delay), move || {
            std::thread::spawn(move || {
                let image = snapshot(rect);
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.global::<ControlsState>().invoke_ocr_select(
                        rect.left,
                        rect.top,
                        image.as_ref().map(|p| p.width() as i32).unwrap_or_default(),
                        image
                            .as_ref()
                            .map(|p| p.height() as i32)
                            .unwrap_or_default(),
                        image.map(Image::from_rgba8).unwrap_or_default(),
                    );
                });
            });
        });
    });
    let (weak, sh) = (ui.as_weak(), shell.clone());
    ui.global::<ControlsState>()
        .on_ocr_select(move |left, top, width, height, image| {
            let Some(ui) = weak.upgrade() else { return };
            let rect = RECT {
                left,
                top,
                right: left + width,
                bottom: top + height,
            };
            if image
                .to_rgba8()
                .is_none_or(|pixels| select(&ui, &sh, rect, pixels).is_err())
            {
                feedback(&ui, &sh, 5);
            }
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
