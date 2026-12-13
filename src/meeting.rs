use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Timer, TimerMode, Weak};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextW, SW_SHOWNORMAL};

use crate::shell::Shell;
use crate::{MainWindow, MeetingState, Nav};

pub const HUD_HEIGHT: f32 = 42.0;
const LEAD_SECONDS: i64 = 300;

thread_local! {
    static HUD: RefCell<Option<Rc<Hud>>> = const { RefCell::new(None) };
}

pub struct Invite {
    pub start: i64,
    pub end: i64,
    pub title: String,
    pub url: String,
}

struct Call {
    window: HWND,
    provider: &'static str,
    since: Instant,
}

struct Hud {
    ui: Weak<MainWindow>,
    shell: Shell,
    invites: RefCell<Vec<Invite>>,
    call: RefCell<Option<Call>>,
    invite_timer: Timer,
    call_timer: Timer,
}

pub fn invite_url(text: &str) -> Option<&str> {
    text.split(|c: char| c.is_whitespace() || "<>\"'".contains(c))
        .map(|piece| piece.trim_matches(|c| matches!(c, '(' | ')' | '[' | ']' | ',' | '.')))
        .find(|piece| {
            let Some(rest) = piece.strip_prefix("https://") else {
                return false;
            };
            let Some((host, path)) = rest.split_once('/') else {
                return false;
            };
            if !host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
            {
                return false;
            }
            let host = host.to_ascii_lowercase();
            (host == "meet.google.com" && meeting_code(path))
                || ((host == "zoom.us" || host.ends_with(".zoom.us")) && path.starts_with("j/"))
                || ((host == "teams.microsoft.com" || host == "teams.live.com")
                    && (path.starts_with("l/meetup-join/") || path.starts_with("meet/")))
        })
}

fn meeting_code(text: &str) -> bool {
    let code = text.split(['?', '#', '/']).next().unwrap_or_default();
    let mut parts = code.split('-');
    [3, 4, 3].into_iter().all(|len| {
        parts
            .next()
            .is_some_and(|part| part.len() == len && part.bytes().all(|b| b.is_ascii_lowercase()))
    }) && parts.next().is_none()
}

fn provider(title: &str) -> Option<&'static str> {
    let title = title.to_ascii_lowercase();
    if title.starts_with("meet - ") && title.split_ascii_whitespace().any(meeting_code) {
        Some("Google Meet")
    } else if title == "zoom meeting" || title.starts_with("zoom meeting - ") {
        Some("Zoom")
    } else if title.contains("microsoft teams")
        && (title.contains("meeting") || title.contains("reunião"))
    {
        Some("Microsoft Teams")
    } else {
        None
    }
}

fn window_provider(window: HWND) -> Option<&'static str> {
    let mut title = [0; 512];
    let len = unsafe { GetWindowTextW(window, &mut title) } as usize;
    provider(&String::from_utf16_lossy(&title[..len]))
}

fn endpoint() -> windows::core::Result<IAudioEndpointVolume> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        devices
            .GetDefaultAudioEndpoint(eCapture, eCommunications)?
            .Activate(CLSCTX_ALL, None)
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|time| time.as_secs() as i64)
        .unwrap_or_default()
}

fn upcoming(invites: &[Invite], now: i64) -> Option<&Invite> {
    invites
        .iter()
        .filter(|invite| invite.start <= now + LEAD_SECONDS && now < invite.end)
        .min_by_key(|invite| invite.start)
}

impl Hud {
    fn publish(self: &Rc<Self>) {
        let Some(ui) = self.ui.upgrade() else { return };
        let state = ui.global::<MeetingState>();
        let was_visible = state.get_show();
        let nav = ui.global::<Nav>();
        let now = now();
        let invites = self.invites.borrow();
        let invite = upcoming(&invites, now);
        let call = self.call.borrow();
        state.set_show(invite.is_some() || call.is_some());
        state.set_can_join(invite.is_some());
        state.set_active(call.is_some());
        if let Some(call) = call.as_ref() {
            let seconds = call.since.elapsed().as_secs();
            state.set_title(call.provider.into());
            state.set_elapsed(format!("{:02}:{:02}", seconds / 60, seconds % 60).into());
            if nav.get_open() {
                let mute = endpoint().and_then(|mic| unsafe { mic.GetMute() });
                state.set_has_mic(mute.is_ok());
                state.set_muted(mute.is_ok_and(|mute| mute.as_bool()));
            }
        } else if let Some(invite) = invite {
            state.set_title(invite.title.as_str().into());
            state.set_elapsed(String::new().into());
        }
        self.invite_timer.stop();
        let next_change = invites
            .iter()
            .flat_map(|invite| [invite.start - LEAD_SECONDS, invite.end])
            .filter(|&change| change > now)
            .min();
        if let Some(change) = next_change {
            let weak = Rc::downgrade(self);
            self.invite_timer.start(
                TimerMode::SingleShot,
                Duration::from_secs((change - now) as u64),
                move || {
                    if let Some(hud) = weak.upgrade() {
                        hud.publish();
                    }
                },
            );
        }
        drop(call);
        drop(invites);
        if was_visible != state.get_show() && nav.get_page() != 8 {
            self.shell.relayout_current(nav.get_page_h());
        }
    }

    fn observe(self: &Rc<Self>, window: HWND) {
        let Some(provider) = window_provider(window) else {
            return;
        };
        if self
            .call
            .borrow()
            .as_ref()
            .is_some_and(|call| call.window == window && call.provider == provider)
        {
            return;
        }
        self.call.replace(Some(Call {
            window,
            provider,
            since: Instant::now(),
        }));
        self.publish();
        let weak = Rc::downgrade(self);
        self.call_timer
            .start(TimerMode::Repeated, Duration::from_secs(1), move || {
                let Some(hud) = weak.upgrade() else { return };
                let active = hud
                    .call
                    .borrow()
                    .as_ref()
                    .is_some_and(|call| window_provider(call.window) == Some(call.provider));
                if !active {
                    hud.call.replace(None);
                    hud.call_timer.stop();
                }
                hud.publish();
            });
    }
}

pub fn foreground(window: HWND) {
    let hud = HUD.with(|h| h.borrow().clone());
    if let Some(hud) = hud {
        hud.observe(window);
    }
}

pub fn update_invites(invites: Vec<Invite>) {
    let hud = HUD.with(|h| h.borrow().clone());
    if let Some(hud) = hud {
        hud.invites.replace(invites);
        hud.publish();
    }
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let hud = Rc::new(Hud {
        ui: ui.as_weak(),
        shell: shell.clone(),
        invites: RefCell::new(Vec::new()),
        call: RefCell::new(None),
        invite_timer: Timer::default(),
        call_timer: Timer::default(),
    });
    HUD.with(|h| h.replace(Some(hud.clone())));
    let state = ui.global::<MeetingState>();
    let weak = Rc::downgrade(&hud);
    state.on_join(move || {
        let Some(hud) = weak.upgrade() else { return };
        let invites = hud.invites.borrow();
        let Some(invite) = upcoming(&invites, now()) else {
            return;
        };
        let url: Vec<_> = invite.url.encode_utf16().chain([0]).collect();
        drop(invites);
        unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(url.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
    });
    let weak = ui.as_weak();
    state.on_toggle_mic(move || {
        if let Ok(mute) = endpoint().and_then(|mic| unsafe {
            let mute = !mic.GetMute()?.as_bool();
            mic.SetMute(mute, std::ptr::null())?;
            Ok(mute)
        }) {
            if let Some(ui) = weak.upgrade() {
                ui.global::<MeetingState>().set_muted(mute);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_supported_links_and_rejects_lookalike_hosts() {
        assert_eq!(
            invite_url("Join: <https://meet.google.com/abc-defg-hij>"),
            Some("https://meet.google.com/abc-defg-hij")
        );
        assert_eq!(
            invite_url("https://meet.google.com.example.org/abc-defg-hij"),
            None
        );
        assert_eq!(invite_url("https://zoom.us@evil.example/j/1234"), None);
        assert_eq!(
            invite_url(r"https://evil.example\test.zoom.us/j/1234"),
            None
        );
        assert_eq!(
            invite_url("https://company.zoom.us/j/1234?pwd=abc"),
            Some("https://company.zoom.us/j/1234?pwd=abc")
        );
    }

    #[test]
    fn meeting_window_extends_from_five_minutes_before_start_until_end() {
        let invites = [Invite {
            start: 1000,
            end: 1200,
            title: String::new(),
            url: String::new(),
        }];
        assert!(upcoming(&invites, 699).is_none());
        assert!(upcoming(&invites, 700).is_some());
        assert!(upcoming(&invites, 1199).is_some());
        assert!(upcoming(&invites, 1200).is_none());
    }

    #[test]
    fn uses_meeting_titles_without_treating_generic_app_windows_as_calls() {
        assert_eq!(
            provider("Meet - abc-defg-hij - Google Chrome"),
            Some("Google Meet")
        );
        assert_eq!(provider("Zoom Workplace"), None);
        assert_eq!(provider("Chat | Microsoft Teams"), None);
    }
}
