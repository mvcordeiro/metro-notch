//! Screen Color Picker (Win32 GetPixel eyedropper -> HEX / OKLCH clipboard + 6 recent swatches)
//! and Quick Snippets (1-click editable text snippets persisted to color_snippets.json).
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use slint::{Color, ComponentHandle, ModelRc, Timer, TimerMode, VecModel};

use crate::chameleon::{format_hex, format_oklch, Rgb};
use crate::shell::Shell;
use crate::{ColorSnippetsState, ColorSwatch, MainWindow, QuickSnippet};

const MAX_SWATCHES: usize = 6;
const MAX_SNIPPETS: usize = 30;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SavedSnippet {
    pub id: i32,
    pub label: String,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct StoreData {
    pub use_oklch: bool,
    pub swatches: Vec<Rgb>,
    pub snippets: Vec<SavedSnippet>,
}

impl StoreData {
    pub fn record_color(&mut self, rgb: Rgb) {
        self.swatches.retain(|c| *c != rgb);
        self.swatches.insert(0, rgb);
        self.swatches.truncate(MAX_SWATCHES);
    }

    pub fn format_color(&self, rgb: Rgb) -> String {
        if self.use_oklch {
            format_oklch(rgb)
        } else {
            format_hex(rgb)
        }
    }

    pub fn add_snippet(&mut self, label: &str, text: &str) -> Option<i32> {
        let text = text.trim();
        if text.is_empty() || self.snippets.len() >= MAX_SNIPPETS {
            return None;
        }
        let label_clean = label.trim();
        let final_label = if label_clean.is_empty() {
            text.chars().take(24).collect::<String>()
        } else {
            label_clean.chars().take(40).collect::<String>()
        };
        let next_id = self.snippets.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        self.snippets.push(SavedSnippet {
            id: next_id,
            label: final_label,
            text: text.chars().take(2000).collect(),
        });
        Some(next_id)
    }

    pub fn update_snippet(&mut self, id: i32, label: &str, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        if let Some(sn) = self.snippets.iter_mut().find(|s| s.id == id) {
            let l = label.trim();
            sn.label = if l.is_empty() {
                text.chars().take(24).collect()
            } else {
                l.chars().take(40).collect()
            };
            sn.text = text.chars().take(2000).collect();
            return true;
        }
        false
    }

    pub fn remove_snippet(&mut self, id: i32) -> bool {
        let before = self.snippets.len();
        self.snippets.retain(|s| s.id != id);
        self.snippets.len() != before
    }
}

struct Ctx {
    data: StoreData,
    cancel_flag: Option<Arc<AtomicBool>>,
    feedback_timer: Timer,
}

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
}

fn data_path() -> std::path::PathBuf {
    crate::settings::data_dir().join("color_snippets.json")
}

fn load_data() -> StoreData {
    std::fs::read_to_string(data_path())
        .ok()
        .and_then(|s| serde_json::from_str::<StoreData>(&s).ok())
        .map(|mut d| {
            d.swatches.truncate(MAX_SWATCHES);
            d.snippets.truncate(MAX_SNIPPETS);
            d
        })
        .unwrap_or_default()
}

fn persist(d: &StoreData) {
    if let Ok(json) = serde_json::to_string_pretty(d) {
        let _ = std::fs::write(data_path(), json);
    }
}

fn sync_ui(ui: &MainWindow, d: &StoreData) {
    let g = ui.global::<ColorSnippetsState>();
    g.set_use_oklch(d.use_oklch);
    let sw: Vec<ColorSwatch> = d
        .swatches
        .iter()
        .map(|&rgb| ColorSwatch {
            hex: format_hex(rgb).into(),
            oklch: format_oklch(rgb).into(),
            color: Color::from_rgb_u8(rgb.0, rgb.1, rgb.2),
        })
        .collect();
    g.set_swatches(ModelRc::new(VecModel::from(sw)));
    let sn: Vec<QuickSnippet> = d
        .snippets
        .iter()
        .map(|s| QuickSnippet {
            id: s.id,
            label: s.label.as_str().into(),
            text: s.text.as_str().into(),
        })
        .collect();
    g.set_snippets(ModelRc::new(VecModel::from(sn)));
}

/// Sample the RGB pixel directly under the Windows cursor using GDI `GetPixel`.
fn sample_cursor_pixel() -> Option<Rgb> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return None;
        }
        let hdc = GetDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let cr = GetPixel(hdc, pt.x, pt.y);
        let _ = ReleaseDC(None, hdc);
        // CLR_INVALID = 0xFFFF_FFFF
        if cr.0 == 0xFFFF_FFFF {
            return None;
        }
        let r = (cr.0 & 0xFF) as u8;
        let g = ((cr.0 >> 8) & 0xFF) as u8;
        let b = ((cr.0 >> 16) & 0xFF) as u8;
        Some((r, g, b))
    }
}

fn key_down(vk: u16) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn start_eyedropper(ui: &MainWindow) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_LBUTTON, VK_RBUTTON};

    let (cancel, use_oklch) = CTX.with(|c| {
        let mut b = c.borrow_mut();
        let Some(ctx) = b.as_mut() else {
            return (None, false);
        };
        if let Some(old) = ctx.cancel_flag.take() {
            old.store(true, Ordering::Relaxed);
        }
        let flag = Arc::new(AtomicBool::new(false));
        ctx.cancel_flag = Some(flag.clone());
        (Some(flag), ctx.data.use_oklch)
    });
    let Some(cancel) = cancel else { return };

    ui.global::<ColorSnippetsState>().set_picking(true);
    let weak = ui.as_weak();

    std::thread::spawn(move || {
        // Wait for the button-click release that triggered picking so we don't immediately capture.
        let mut wait_release = 0;
        while key_down(VK_LBUTTON.0) && !cancel.load(Ordering::Relaxed) && wait_release < 100 {
            std::thread::sleep(Duration::from_millis(12));
            wait_release += 1;
        }
        std::thread::sleep(Duration::from_millis(40));

        let mut last_rgb: Option<Rgb> = None;
        let mut captured: Option<Rgb> = None;
        let mut ticks = 0u32;

        // Auto-timeout after 30 seconds if user never clicks or cancels
        while !cancel.load(Ordering::Relaxed) && ticks < 1500 {
            if key_down(VK_ESCAPE.0) || key_down(VK_RBUTTON.0) {
                break;
            }
            if let Some(rgb) = sample_cursor_pixel() {
                if last_rgb != Some(rgb) {
                    last_rgb = Some(rgb);
                    let lbl = if use_oklch {
                        format_oklch(rgb)
                    } else {
                        format_hex(rgb)
                    };
                    let w = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(u) = w.upgrade() {
                            let g = u.global::<ColorSnippetsState>();
                            g.set_live_color(Color::from_rgb_u8(rgb.0, rgb.1, rgb.2));
                            g.set_live_label(lbl.into());
                        }
                    });
                }
                if key_down(VK_LBUTTON.0) {
                    captured = Some(rgb);
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
            ticks += 1;
        }

        let _ = slint::invoke_from_event_loop(move || {
            let Some(u) = weak.upgrade() else { return };
            u.global::<ColorSnippetsState>().set_picking(false);
            if let Some(rgb) = captured {
                let formatted = CTX.with(|c| {
                    let mut b = c.borrow_mut();
                    let Some(ctx) = b.as_mut() else {
                        return format_hex(rgb);
                    };
                    ctx.cancel_flag = None;
                    ctx.data.record_color(rgb);
                    persist(&ctx.data);
                    sync_ui(&u, &ctx.data);
                    ctx.data.format_color(rgb)
                });
                let toast = format!("{}: {formatted}", crate::settings::t("Copied", "Copiado"));
                crate::shelf::copy_text_with_feedback(&formatted, Some(&toast));
            } else {
                CTX.with(|c| {
                    if let Some(ctx) = c.borrow_mut().as_mut() {
                        ctx.cancel_flag = None;
                    }
                });
            }
        });
    });
}

pub fn init(ui: &MainWindow, shell: &Shell) {
    let data = load_data();
    sync_ui(ui, &data);
    CTX.with(|c| {
        *c.borrow_mut() = Some(Ctx {
            data,
            cancel_flag: None,
            feedback_timer: Timer::default(),
        });
    });

    let g = ui.global::<ColorSnippetsState>();
    {
        let sh = shell.clone();
        g.on_focus_input(move |on| sh.set_text_focus(on));
    }
    {
        let weak = ui.as_weak();
        g.on_start_pick(move || {
            if let Some(u) = weak.upgrade() {
                start_eyedropper(&u);
            }
        });
    }
    {
        let weak = ui.as_weak();
        g.on_cancel_pick(move || {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    if let Some(f) = ctx.cancel_flag.take() {
                        f.store(true, Ordering::Relaxed);
                    }
                }
            });
            if let Some(u) = weak.upgrade() {
                u.global::<ColorSnippetsState>().set_picking(false);
            }
        });
    }
    {
        let weak = ui.as_weak();
        g.on_toggle_format(move || {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    ctx.data.use_oklch = !ctx.data.use_oklch;
                    persist(&ctx.data);
                    if let Some(u) = weak.upgrade() {
                        sync_ui(&u, &ctx.data);
                    }
                }
            });
        });
    }
    {
        g.on_copy_swatch(move |idx| {
            let formatted = CTX.with(|c| {
                let b = c.borrow();
                let ctx = b.as_ref()?;
                let rgb = *ctx.data.swatches.get(idx as usize)?;
                Some(ctx.data.format_color(rgb))
            });
            if let Some(val) = formatted {
                let toast = format!("{}: {val}", crate::settings::t("Copied", "Copiado"));
                crate::shelf::copy_text_with_feedback(&val, Some(&toast));
            }
        });
    }
    {
        let weak = ui.as_weak();
        g.on_copy_snippet(move |id| {
            let found = CTX.with(|c| {
                let b = c.borrow();
                let ctx = b.as_ref()?;
                ctx.data
                    .snippets
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| (s.label.clone(), s.text.clone()))
            });
            if let Some((label, text)) = found {
                let toast = format!("{}: {label}", crate::settings::t("Copied", "Copiado"));
                if crate::shelf::copy_text_with_feedback(&text, Some(&toast)) {
                    if let Some(u) = weak.upgrade() {
                        u.global::<ColorSnippetsState>().set_copied_snippet_id(id);
                        let w = weak.clone();
                        CTX.with(|c| {
                            if let Some(ctx) = c.borrow().as_ref() {
                                ctx.feedback_timer.start(
                                    TimerMode::SingleShot,
                                    Duration::from_millis(1200),
                                    move || {
                                        if let Some(u) = w.upgrade() {
                                            u.global::<ColorSnippetsState>()
                                                .set_copied_snippet_id(-1);
                                        }
                                    },
                                );
                            }
                        });
                    }
                }
            }
        });
    }
    {
        let weak = ui.as_weak();
        g.on_add_snippet(move |label, text| {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    if ctx
                        .data
                        .add_snippet(label.as_str(), text.as_str())
                        .is_some()
                    {
                        persist(&ctx.data);
                        if let Some(u) = weak.upgrade() {
                            sync_ui(&u, &ctx.data);
                        }
                    }
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_update_snippet(move |id, label, text| {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    if ctx.data.update_snippet(id, label.as_str(), text.as_str()) {
                        persist(&ctx.data);
                        if let Some(u) = weak.upgrade() {
                            sync_ui(&u, &ctx.data);
                        }
                    }
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        g.on_remove_snippet(move |id| {
            CTX.with(|c| {
                if let Some(ctx) = c.borrow_mut().as_mut() {
                    if ctx.data.remove_snippet(id) {
                        persist(&ctx.data);
                        if let Some(u) = weak.upgrade() {
                            sync_ui(&u, &ctx.data);
                        }
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_swatches_deduplicate_and_cap_at_six() {
        let mut d = StoreData::default();
        for i in 0..8u8 {
            d.record_color((i * 20, i * 10, 100));
        }
        assert_eq!(d.swatches.len(), 6);
        assert_eq!(d.swatches[0], (140, 70, 100));
        // Recording an existing color moves it to the front without duplicating
        d.record_color((40, 20, 100));
        assert_eq!(d.swatches.len(), 6);
        assert_eq!(d.swatches[0], (40, 20, 100));
    }

    #[test]
    fn snippets_crud_and_json_roundtrip() {
        let mut d = StoreData::default();
        let id = d.add_snippet("Email", "miguel@example.com").unwrap();
        assert_eq!(d.snippets.len(), 1);
        assert!(d.update_snippet(id, "Work Email", "dev@example.com"));
        assert_eq!(d.snippets[0].label, "Work Email");
        let json = serde_json::to_string(&d).unwrap();
        let back: StoreData = serde_json::from_str(&json).unwrap();
        assert_eq!(back, d);
        assert!(d.remove_snippet(id));
        assert!(d.snippets.is_empty());
    }
}
