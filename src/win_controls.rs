use std::cell::Cell;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Power::*;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static FOREGROUND: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static PIN: Cell<Option<Pin>> = const { Cell::new(None) };
}

#[derive(Clone, Copy)]
struct Pin {
    hwnd: HWND,
    thread: u32,
    process: u32,
    was_topmost: bool,
}

impl Pin {
    fn still_exists(self) -> bool {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(self.hwnd, Some(&mut process)) };
        thread != 0 && thread == self.thread && process == self.process
    }

    fn set_topmost(self, enabled: bool) -> Result<(), ()> {
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(if enabled {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )
        }
        .map_err(|_| ())
    }
}

pub fn remember_foreground(hwnd: HWND) {
    let mut process = 0;
    let window_thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
    if window_thread != 0 && process != unsafe { GetCurrentProcessId() } {
        FOREGROUND.set(hwnd);
    }
}

pub fn toggle_pin() -> Result<String, ()> {
    if let Some(pin) = PIN.get() {
        if pin.still_exists() {
            pin.set_topmost(pin.was_topmost)?;
        }
        PIN.set(None);
        return Ok(String::new());
    }

    let hwnd = FOREGROUND.get();
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
    if thread == 0 {
        return Err(());
    }
    let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) };
    let pin = Pin {
        hwnd,
        thread,
        process,
        was_topmost: style as u32 & WS_EX_TOPMOST.0 != 0,
    };
    let mut title = [0u16; 512];
    let length = unsafe { GetWindowTextW(hwnd, &mut title) } as usize;
    pin.set_topmost(true)?;
    PIN.set(Some(pin));
    Ok(window_label(&title[..length], process))
}

fn window_label(title: &[u16], process: u32) -> String {
    let title = String::from_utf16_lossy(title);
    if title.trim().is_empty() {
        format!("PID {process}")
    } else {
        title
    }
}

pub fn set_awake(enabled: bool) -> bool {
    let flags = if enabled {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe { SetThreadExecutionState(flags).0 != 0 }
}

pub fn shutdown() {
    set_awake(false);
    if let Some(pin) = PIN.take().filter(|pin| pin.still_exists()) {
        let _ = pin.set_topmost(pin.was_topmost);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_untitled_windows_and_preserves_unicode_titles() {
        assert_eq!(window_label(&[], 123), "PID 123");
        assert_eq!(window_label(&[32], 123), "PID 123");
        assert_eq!(
            window_label(&"Reunião".encode_utf16().collect::<Vec<_>>(), 123),
            "Reunião"
        );
    }
}
