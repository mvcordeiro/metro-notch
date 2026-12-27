//! "Like" for the track that is playing. Windows media sessions (SMTC) have no like command, so this presses the
//! playing app's own shortcut: Spotify desktop (Alt+Shift+B) and a visible YouTube Music window or tab ("+").
//! The app is brought forward for a moment and the previous window gets the focus back. Best effort: nothing happens
//! when the app's window is hidden, minimised or not the active tab.
use std::time::Duration;
use windows::core::BOOL;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

struct Find {
    spotify: bool,
    found: Option<HWND>,
}

unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
    let f = &mut *(lp.0 as *mut Find);
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return true.into();
    }
    let mut t = [0u16; 256];
    let n = GetWindowTextW(hwnd, &mut t);
    if n <= 0 {
        return true.into();
    }
    let title = String::from_utf16_lossy(&t[..n as usize]);
    let hit = if f.spotify {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => {
                let mut buf = [0u16; 520];
                let mut len = buf.len() as u32;
                let ok = QueryFullProcessImageNameW(
                    h,
                    PROCESS_NAME_WIN32,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
                .is_ok();
                let _ = CloseHandle(h);
                ok && String::from_utf16_lossy(&buf[..len as usize])
                    .to_lowercase()
                    .ends_with(r"\spotify.exe")
            }
            Err(_) => false,
        }
    } else {
        title.contains("YouTube Music")
    };
    if hit {
        f.found = Some(hwnd);
        return false.into();
    }
    true.into()
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn ch(c: u16, up: bool) -> INPUT {
    let f = KEYEVENTF_UNICODE
        | if up {
            KEYEVENTF_KEYUP
        } else {
            KEYBD_EVENT_FLAGS(0)
        };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: c,
                dwFlags: f,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// `app_id` = the media session's SourceAppUserModelId.
pub fn send(app_id: &str) {
    let spotify = app_id.to_lowercase().contains("spotify");
    let mut f = Find {
        spotify,
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut f as *mut _ as isize));
        let Some(target) = f.found else { return };
        let prev = GetForegroundWindow();
        // a tap on Alt lets this background process take the foreground
        SendInput(
            &[key(VK_MENU, false), key(VK_MENU, true)],
            std::mem::size_of::<INPUT>() as i32,
        );
        let _ = SetForegroundWindow(target);
        std::thread::sleep(Duration::from_millis(150));
        let keys = if spotify {
            vec![
                key(VK_MENU, false),
                key(VK_SHIFT, false),
                key(VIRTUAL_KEY(b'B' as u16), false),
                key(VIRTUAL_KEY(b'B' as u16), true),
                key(VK_SHIFT, true),
                key(VK_MENU, true),
            ]
        } else {
            vec![ch(b'+' as u16, false), ch(b'+' as u16, true)]
        };
        SendInput(&keys, std::mem::size_of::<INPUT>() as i32);
        std::thread::sleep(Duration::from_millis(120));
        if !prev.is_invalid() && prev != target {
            let _ = SetForegroundWindow(prev);
        }
    }
}

/// Global "next / previous track" media key.
pub fn media_key(next: bool) {
    let vk = if next {
        VK_MEDIA_NEXT_TRACK
    } else {
        VK_MEDIA_PREV_TRACK
    };
    unsafe {
        SendInput(
            &[key(vk, false), key(vk, true)],
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}
