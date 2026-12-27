//! Clipboard shelf: listener, store, masonry packer.
use crate::shell::Shell;
use crate::{Clip, MainWindow, ShelfState};
use serde::{Deserialize, Serialize};
use slint::{
    ComponentHandle, Model, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode,
};
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};
use windows::Win32::UI::WindowsAndMessaging::*;

#[cfg(test)]
pub const COLS: usize = 4;
pub const COL_W: f32 = 154.0;
pub const GAP: f32 = 8.0;
pub const ROW_U: f32 = 20.0;
const CAP: usize = 200;

/// Footprint of a card in grid cells (columns, row units).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub cols: usize,
    pub rows: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// First-fit masonry packer: scans rows top to bottom, columns left to right.
/// Returns placements in input order and the total content height.
#[cfg(test)]
pub fn pack(spans: &[Span]) -> (Vec<Placed>, f32) {
    pack_n(spans, COLS, COL_W)
}

/// Packer with a configurable column count (3..=5) and column width.
pub fn pack_n(spans: &[Span], ncols: usize, col_w: f32) -> (Vec<Placed>, f32) {
    let ncols = ncols.clamp(1, 8);
    let mut grid: Vec<Vec<bool>> = Vec::new();
    let mut out = Vec::with_capacity(spans.len());
    let mut max_row = 0usize;
    for s in spans {
        let cols = s.cols.clamp(1, ncols);
        let rows = s.rows.max(1);
        let mut r = 0;
        'search: loop {
            while grid.len() < r + rows {
                grid.push(vec![false; ncols]);
            }
            for c in 0..=(ncols - cols) {
                if (r..r + rows).all(|rr| (c..c + cols).all(|cc| !grid[rr][cc])) {
                    for rr in r..r + rows {
                        for cc in c..c + cols {
                            grid[rr][cc] = true;
                        }
                    }
                    out.push(Placed {
                        x: c as f32 * (col_w + GAP),
                        y: r as f32 * ROW_U,
                        w: cols as f32 * col_w + (cols - 1) as f32 * GAP,
                        h: rows as f32 * ROW_U - GAP,
                    });
                    max_row = max_row.max(r + rows);
                    break 'search;
                }
            }
            r += 1;
        }
    }
    (out, max_row as f32 * ROW_U)
}

fn span_for(kind: &str, text: &str, img: Option<(u32, u32)>) -> Span {
    match kind {
        "color" => Span { cols: 1, rows: 4 },
        "link" => Span { cols: 2, rows: 4 },
        "image" => {
            let (w, h) = img.unwrap_or((1, 1));
            let ph = (2.0 * COL_W + GAP) * h as f32 / w.max(1) as f32;
            Span {
                cols: 2,
                rows: ((ph / ROW_U).ceil() as usize).clamp(4, 10),
            }
        }
        _ => {
            let n = text.chars().count();
            Span {
                cols: 2,
                rows: if n <= 60 {
                    4
                } else if n <= 160 {
                    6
                } else {
                    8
                },
            }
        }
    }
}

pub fn classify(t: &str) -> &'static str {
    let s = t.trim();
    let b = s.as_bytes();
    if b.len() == 7 && b[0] == b'#' && b[1..].iter().all(|c| c.is_ascii_hexdigit()) {
        "color"
    } else if (s.starts_with("http://") || s.starts_with("https://"))
        && !s.chars().any(char::is_whitespace)
    {
        "link"
    } else {
        "text"
    }
}

fn parse_color(s: &str) -> slint::Color {
    let v = u32::from_str_radix(s.trim().trim_start_matches('#'), 16).unwrap_or(0);
    slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

struct Item {
    id: i32,
    kind: &'static str,
    text: String,
    hash: u64,
    pinned: bool,
    /// full RGBA image (w, h, bytes) for copy-again
    full: Option<(u32, u32, Vec<u8>)>,
    thumb: Option<SharedPixelBuffer<Rgba8Pixel>>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    text: String,
    pinned: bool,
}

struct Store {
    items: Vec<Item>, // newest first
    next_id: i32,
    own_seq: u32,
    hwnd: HWND,
    ui: slint::Weak<MainWindow>,
}

thread_local! { static STORE: RefCell<Option<Store>> = const { RefCell::new(None) }; }
thread_local! { static COPY_FEEDBACK_TIMER: Timer = Timer::default(); }

fn hash_of(b: &[u8], tag: u8) -> u64 {
    let mut h = DefaultHasher::new();
    tag.hash(&mut h);
    b.hash(&mut h);
    h.finish()
}

fn save_path() -> std::path::PathBuf {
    crate::settings::data_dir().join("shelf.json")
}

/// Encrypt/decrypt with DPAPI (bound to the current Windows user; no key stored by us).
fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    use windows::Win32::Security::Cryptography::*;
    unsafe {
        let inp = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let ok = if protect {
            CryptProtectData(
                &inp,
                w!("Notch shelf"),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &inp,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        ok.ok()?;
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
        Some(v)
    }
}

/// Heuristic: likely credentials (API keys, tokens, private keys, random-looking strings) are never stored.
pub fn looks_secret(t: &str) -> bool {
    let s = t.trim();
    if s.contains("-----BEGIN ") && s.contains("PRIVATE KEY") {
        return true;
    }
    if s.chars().any(char::is_whitespace) || s.len() < 16 || s.len() > 512 || s.starts_with("http")
    {
        return false;
    }
    const PREFIXES: [&str; 11] = [
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "AKIA",
        "ASIA",
        "xox",
        "eyJ",
        "AIza",
        "glpat-",
        "Bearer",
    ];
    if PREFIXES.iter().any(|p| s.starts_with(p)) {
        return true;
    }
    let (mut lo, mut up, mut dig, mut sym) = (false, false, false, false);
    for c in s.chars() {
        if c.is_ascii_lowercase() {
            lo = true
        } else if c.is_ascii_uppercase() {
            up = true
        } else if c.is_ascii_digit() {
            dig = true
        } else {
            sym = true
        }
    }
    // Long single token mixing digits with letters (or case plus symbols) = password / token shaped.
    s.len() >= 20 && dig && (lo || up) && (up && lo || sym)
}

fn persist(st: &Store) {
    let v: Vec<Saved> = st
        .items
        .iter()
        .filter(|i| i.kind != "image")
        .map(|i| Saved {
            text: i.text.clone(),
            pinned: i.pinned,
        })
        .collect();
    let path = save_path();
    if v.is_empty() {
        let _ = std::fs::remove_file(&path); // nothing to keep: no file left behind
        return;
    }
    let Ok(json) = serde_json::to_vec(&v) else {
        return;
    };
    if let Some(enc) = dpapi(&json, true) {
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, enc).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    } // if encryption is unavailable we store nothing rather than plaintext
}

fn load_items(next_id: &mut i32) -> Vec<Item> {
    let Ok(raw) = std::fs::read(save_path()) else {
        return vec![];
    };
    // New format: DPAPI blob. Legacy plaintext JSON is read once, then re-saved encrypted by the next persist.
    let v: Vec<Saved> = match dpapi(&raw, false) {
        Some(plain) => serde_json::from_slice(&plain).unwrap_or_default(),
        None => serde_json::from_slice(&raw).unwrap_or_default(),
    };
    v.into_iter()
        .filter(|c| !looks_secret(&c.text))
        .take(CAP)
        .map(|c| {
            *next_id += 1;
            Item {
                id: *next_id,
                kind: classify(&c.text),
                hash: hash_of(c.text.as_bytes(), 0),
                text: c.text,
                pinned: c.pinned,
                full: None,
                thumb: None,
            }
        })
        .collect()
}

fn refresh(st: &Store) {
    let Some(ui) = st.ui.upgrade() else { return };
    // pinned first, then recency (stable)
    let mut order: Vec<&Item> = st.items.iter().collect();
    order.sort_by_key(|i| !i.pinned);
    let spans: Vec<Span> = order
        .iter()
        .map(|i| span_for(i.kind, &i.text, i.full.as_ref().map(|f| (f.0, f.1))))
        .collect();
    let n = crate::prefs::shelf_cols();
    let view_w = ui.global::<ShelfState>().get_view_w().max(200.0);
    let col_w = (view_w - (n as f32 - 1.0) * GAP) / n as f32;
    let (placed, h) = pack_n(&spans, n, col_w);
    let clips: Vec<Clip> = order
        .iter()
        .zip(placed)
        .map(|(i, p)| Clip {
            id: i.id,
            kind: i.kind.into(),
            text: if i.kind == "image" {
                format!(
                    "{} x {}",
                    i.full.as_ref().map_or(0, |f| f.0),
                    i.full.as_ref().map_or(0, |f| f.1)
                )
                .into()
            } else {
                i.text.chars().take(400).collect::<String>().into()
            },
            color: if i.kind == "color" {
                parse_color(&i.text)
            } else {
                slint::Color::from_argb_u8(0, 0, 0, 0)
            },
            image: i
                .thumb
                .clone()
                .map(slint::Image::from_rgba8)
                .unwrap_or_default(),
            x: p.x,
            y: p.y,
            w: p.w,
            h: p.h,
            pinned: i.pinned,
        })
        .collect();
    let g = ui.global::<ShelfState>();
    g.set_clips(slint::ModelRc::new(slint::VecModel::from(clips)));
    g.set_content_h(h);
}

/// Re-pack the grid (column count changed in Prefs).
pub fn relayout() {
    with_store(|st| refresh(st));
}

// ---------- clipboard access ----------

unsafe fn open_cb(hwnd: HWND) -> bool {
    for _ in 0..8 {
        if OpenClipboard(Some(hwnd)).is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    false
}

unsafe fn excluded() -> bool {
    for name in [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("CanIncludeInClipboardHistory"),
    ] {
        let f = RegisterClipboardFormatW(name);
        if f != 0 && IsClipboardFormatAvailable(f).is_ok() {
            if name == w!("ExcludeClipboardContentFromMonitorProcessing") {
                return true;
            }
            if let Ok(h) = GetClipboardData(f) {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u32;
                let zero = !p.is_null() && GlobalSize(g) >= 4 && *p == 0;
                if !p.is_null() {
                    let _ = GlobalUnlock(g);
                }
                if zero {
                    return true;
                }
            }
        }
    }
    false
}

enum Read {
    Text(String),
    Image(u32, u32, Vec<u8>),
}

unsafe fn read_clipboard(hwnd: HWND) -> Option<Read> {
    if !open_cb(hwnd) {
        return None;
    }
    let r = (|| {
        if excluded() {
            return None;
        }
        if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok() {
            let h = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let max = GlobalSize(g) / 2;
            let mut n = 0;
            while n < max && *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n.min(20_000)));
            let _ = GlobalUnlock(g);
            return if s.trim().is_empty() {
                None
            } else {
                Some(Read::Text(s))
            };
        }
        if IsClipboardFormatAvailable(CF_DIB.0 as u32).is_ok() {
            let h = GetClipboardData(CF_DIB.0 as u32).ok()?;
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u8;
            if p.is_null() {
                return None;
            }
            let sz = GlobalSize(g);
            let res = parse_dib(std::slice::from_raw_parts(p, sz));
            let _ = GlobalUnlock(g);
            return res.map(|(w, h, d)| Read::Image(w, h, d));
        }
        None
    })();
    let _ = CloseClipboard();
    r
}

fn parse_dib(b: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if b.len() < 40 {
        return None;
    }
    let u32at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let hdr = u32at(0) as usize;
    let w = u32at(4) as i32;
    let hh = u32at(8) as i32;
    let bpp = u16::from_le_bytes([b[14], b[15]]);
    let comp = u32at(16);
    let clr_used = u32at(32) as usize;
    if w <= 0
        || hh == 0
        || (bpp != 24 && bpp != 32)
        || !(comp == 0 || comp == 3)
        || (w as i64 * hh.unsigned_abs() as i64) > 8_000_000
    {
        return None;
    }
    let mut off = hdr + clr_used * 4;
    if comp == 3 && hdr == 40 {
        off += 12;
    }
    let (w, h) = (w as usize, hh.unsigned_abs() as usize);
    let bytes = (bpp / 8) as usize;
    let stride = (w * bytes + 3) & !3;
    if b.len() < off + stride * h {
        return None;
    }
    let mut out = vec![255u8; w * h * 4];
    for y in 0..h {
        let sy = if hh > 0 { h - 1 - y } else { y };
        let row = &b[off + sy * stride..];
        for x in 0..w {
            let s = &row[x * bytes..];
            let d = (y * w + x) * 4;
            out[d] = s[2];
            out[d + 1] = s[1];
            out[d + 2] = s[0];
        }
    }
    Some((w as u32, h as u32, out))
}

fn thumbnail(w: u32, h: u32, d: &[u8]) -> SharedPixelBuffer<Rgba8Pixel> {
    let maxw = 320u32;
    let (tw, th) = if w > maxw {
        (maxw, (h * maxw / w).max(1))
    } else {
        (w, h)
    };
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(tw, th);
    let px = buf.make_mut_bytes();
    for y in 0..th {
        let sy = (y as u64 * h as u64 / th as u64) as usize;
        for x in 0..tw {
            let sx = (x as u64 * w as u64 / tw as u64) as usize;
            let s = (sy * w as usize + sx) * 4;
            let o = ((y * tw + x) * 4) as usize;
            px[o..o + 4].copy_from_slice(&d[s..s + 4]);
        }
    }
    buf
}

fn on_update() {
    STORE.with(|s| {
        let mut g = s.borrow_mut();
        let Some(st) = g.as_mut() else { return };
        let Some(ui) = st.ui.upgrade() else { return };
        if ui.global::<ShelfState>().get_paused() {
            return;
        }
        if unsafe { GetClipboardSequenceNumber() } == st.own_seq {
            return;
        }
        let Some(r) = (unsafe { read_clipboard(st.hwnd) }) else {
            return;
        };
        let item = match r {
            Read::Text(text) => {
                let Some(item) = text_item(text) else { return };
                item
            }
            Read::Image(w, h, d) => {
                let hs = hash_of(&d, 1);
                let thumb = thumbnail(w, h, &d);
                Item {
                    id: 0,
                    kind: "image",
                    text: String::new(),
                    hash: hs,
                    pinned: false,
                    full: Some((w, h, d)),
                    thumb: Some(thumb),
                }
            }
        };
        remember(st, item);
    });
}

fn text_item(text: String) -> Option<Item> {
    if looks_secret(&text) {
        return None;
    }
    Some(Item {
        id: 0,
        kind: classify(&text),
        hash: hash_of(text.as_bytes(), 0),
        text,
        pinned: false,
        full: None,
        thumb: None,
    })
}

fn remember(st: &mut Store, item: Item) {
    if let Some(pos) = st.items.iter().position(|i| i.hash == item.hash) {
        let it = st.items.remove(pos);
        st.items.insert(0, it);
    } else {
        st.next_id += 1;
        let mut item = item;
        item.id = st.next_id;
        st.items.insert(0, item);
        while st.items.len() > CAP {
            match st.items.iter().rposition(|i| !i.pinned) {
                Some(p) => {
                    st.items.remove(p);
                }
                None => break,
            }
        }
    }
    // Bound memory: full-size images are only kept in RAM, at most ~48 MB in total.
    let mut total: usize = st
        .items
        .iter()
        .filter_map(|i| i.full.as_ref().map(|f| f.2.len()))
        .sum();
    while total > 48 << 20 {
        let Some(p) = st.items.iter().rposition(|i| i.full.is_some() && !i.pinned) else {
            break;
        };
        total -= st.items[p].full.as_ref().map_or(0, |f| f.2.len());
        st.items.remove(p);
    }
    persist(st);
    refresh(st);
}

/// Record OCR output using the same privacy rules as clipboard listener events.
pub fn remember_ocr_text(text: String) {
    let Some(item) = text_item(text) else { return };
    with_store(|st| {
        if st
            .ui
            .upgrade()
            .is_some_and(|ui| !ui.global::<ShelfState>().get_paused())
        {
            remember(st, item);
        }
    });
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_CLIPBOARDUPDATE {
        on_update();
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w, l)
}

unsafe fn set_text(hwnd: HWND, t: &str, private: bool) -> bool {
    let u: Vec<u16> = t.encode_utf16().chain(std::iter::once(0)).collect();
    let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2) else {
        return false;
    };
    let p = GlobalLock(g) as *mut u16;
    if p.is_null() {
        let _ = GlobalFree(Some(g));
        return false;
    }
    std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
    let _ = GlobalUnlock(g);
    if !open_cb(hwnd) {
        let _ = GlobalFree(Some(g));
        return false;
    }
    if EmptyClipboard().is_err() {
        let _ = CloseClipboard();
        let _ = GlobalFree(Some(g));
        return false;
    }
    if private && !mark_private() {
        let _ = CloseClipboard();
        let _ = GlobalFree(Some(g));
        return false;
    }
    let ok = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(g.0))).is_ok();
    let _ = CloseClipboard();
    if !ok {
        let _ = GlobalFree(Some(g));
    }
    ok
}

unsafe fn mark_private() -> bool {
    for name in [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("CanIncludeInClipboardHistory"),
        w!("CanUploadToCloudClipboard"),
    ] {
        let format = RegisterClipboardFormatW(name);
        let Ok(marker) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4) else {
            return false;
        };
        if format == 0 || SetClipboardData(format, Some(HANDLE(marker.0))).is_err() {
            let _ = GlobalFree(Some(marker));
            return false;
        }
    }
    true
}

unsafe fn set_image(hwnd: HWND, w: u32, h: u32, d: &[u8]) -> bool {
    let mut buf = Vec::with_capacity(40 + d.len());
    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&(w as i32).to_le_bytes());
    buf.extend_from_slice(&(h as i32).to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&32u16.to_le_bytes());
    buf.extend_from_slice(&[0u8; 24]);
    for y in (0..h as usize).rev() {
        for x in 0..w as usize {
            let s = (y * w as usize + x) * 4;
            buf.extend_from_slice(&[d[s + 2], d[s + 1], d[s], 255]);
        }
    }
    let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, buf.len()) else {
        return false;
    };
    let p = GlobalLock(g) as *mut u8;
    if p.is_null() {
        let _ = GlobalFree(Some(g));
        return false;
    }
    std::ptr::copy_nonoverlapping(buf.as_ptr(), p, buf.len());
    let _ = GlobalUnlock(g);
    if !open_cb(hwnd) {
        let _ = GlobalFree(Some(g));
        return false;
    }
    if EmptyClipboard().is_err() {
        let _ = CloseClipboard();
        let _ = GlobalFree(Some(g));
        return false;
    }
    let ok = SetClipboardData(CF_DIB.0 as u32, Some(HANDLE(g.0))).is_ok();
    let _ = CloseClipboard();
    if !ok {
        let _ = GlobalFree(Some(g));
    }
    ok
}

fn with_store(f: impl FnOnce(&mut Store)) {
    STORE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            f(st)
        }
    });
}

/// Copy arbitrary text to the Windows clipboard and display a brief Notch feedback toast.
pub fn copy_text_with_feedback(text: &str, feedback: Option<&str>) -> bool {
    let mut ok = false;
    STORE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            ok = unsafe { set_text(st.hwnd, text, false) };
            if ok {
                st.own_seq = unsafe { GetClipboardSequenceNumber() };
            }
            if let Some(ui) = st.ui.upgrade() {
                let msg = if ok {
                    feedback.unwrap_or_else(|| crate::settings::t("Copied!", "Copiado!"))
                } else {
                    crate::settings::t("Could not copy", "Não foi possível copiar")
                };
                ui.global::<ShelfState>()
                    .set_copy_feedback(SharedString::from(msg));
                let weak = st.ui.clone();
                COPY_FEEDBACK_TIMER.with(|timer| {
                    timer.start(
                        TimerMode::SingleShot,
                        std::time::Duration::from_millis(1800),
                        move || {
                            if let Some(ui) = weak.upgrade() {
                                ui.global::<ShelfState>()
                                    .set_copy_feedback(SharedString::new());
                            }
                        },
                    );
                });
            }
        }
    });
    ok
}

pub fn init(ui: &MainWindow, _shell: &Shell) {
    let hwnd = unsafe {
        let hi = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hi.into(),
            lpszClassName: w!("NotchClipListener"),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let Ok(h) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("NotchClipListener"),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hi.into()),
            None,
        ) else {
            return;
        };
        let _ = AddClipboardFormatListener(h);
        h
    };
    let mut next_id = 0;
    let items = load_items(&mut next_id);
    let st = Store {
        items,
        next_id,
        own_seq: 0,
        hwnd,
        ui: ui.as_weak(),
    };
    persist(&st); // migrates a legacy plaintext file to the encrypted format
    refresh(&st);
    STORE.with(|s| *s.borrow_mut() = Some(st));

    let g = ui.global::<ShelfState>();
    g.on_resized(|| relayout());
    g.on_select(|id| {
        with_store(|st| {
            if let Some(ui) = st.ui.upgrade() {
                ui.global::<ShelfState>().set_selected(id);
            }
        })
    });
    g.on_copy_again(|id| {
        with_store(|st| {
            let Some(it) = st.items.iter().find(|i| i.id == id) else {
                return;
            };
            let ok = unsafe {
                match &it.full {
                    Some((w, h, d)) => set_image(st.hwnd, *w, *h, d),
                    None => set_text(st.hwnd, &it.text, false),
                }
            };
            if ok {
                st.own_seq = unsafe { GetClipboardSequenceNumber() };
            }
            if let Some(ui) = st.ui.upgrade() {
                let shelf = ui.global::<ShelfState>();
                shelf.set_copy_feedback(SharedString::from(if ok {
                    crate::settings::t("Copied!", "Copiado!")
                } else {
                    crate::settings::t("Could not copy", "Não foi possível copiar")
                }));
                let weak = st.ui.clone();
                COPY_FEEDBACK_TIMER.with(|timer| {
                    timer.start(
                        TimerMode::SingleShot,
                        std::time::Duration::from_millis(1800),
                        move || {
                            if let Some(ui) = weak.upgrade() {
                                ui.global::<ShelfState>()
                                    .set_copy_feedback(SharedString::new());
                            }
                        },
                    );
                });
            }
        })
    });
    g.on_pin(|id| {
        with_store(|st| {
            if let Some(i) = st.items.iter_mut().find(|i| i.id == id) {
                i.pinned = !i.pinned;
            }
            persist(st);
            refresh(st);
        })
    });
    g.on_remove(|id| {
        with_store(|st| {
            st.items.retain(|i| i.id != id);
            if let Some(ui) = st.ui.upgrade() {
                ui.global::<ShelfState>().set_selected(-1);
            }
            persist(st);
            refresh(st);
        })
    });
    g.on_clear_all(|| {
        with_store(|st| {
            st.items.retain(|i| i.pinned);
            if let Some(ui) = st.ui.upgrade() {
                ui.global::<ShelfState>().set_selected(-1);
            }
            persist(st);
            refresh(st);
        })
    });
    g.on_toggle_pause(|| {
        with_store(|st| {
            if let Some(ui) = st.ui.upgrade() {
                let g = ui.global::<ShelfState>();
                g.set_paused(!g.get_paused());
                ui.global::<crate::Prefs>().invoke_changed();
            }
        })
    });
    let _ = ui.global::<ShelfState>().get_clips().row_count();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans() -> Vec<Span> {
        let k = [
            (1, 4),
            (2, 4),
            (2, 6),
            (2, 8),
            (1, 4),
            (2, 5),
            (2, 10),
            (1, 4),
            (2, 4),
        ];
        (0..40)
            .map(|i| {
                let (c, r) = k[(i * 7 + i / 3) % k.len()];
                Span { cols: c, rows: r }
            })
            .collect()
    }

    #[test]
    fn no_overlap_and_in_bounds() {
        let s = spans();
        let (p, h) = pack(&s);
        assert_eq!(p.len(), s.len());
        for (i, a) in p.iter().enumerate() {
            assert!(a.x >= 0.0 && a.x + a.w <= 4.0 * COL_W + 3.0 * GAP + 0.01);
            assert!(a.y + a.h <= h);
            for b in &p[i + 1..] {
                let sep =
                    a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(sep, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn deterministic_and_first_fit() {
        let s = spans();
        assert_eq!(pack(&s), pack(&s));
        let (p, _) = pack(&[
            Span { cols: 2, rows: 4 },
            Span { cols: 2, rows: 4 },
            Span { cols: 1, rows: 4 },
        ]);
        assert_eq!((p[0].x, p[0].y), (0.0, 0.0));
        assert_eq!((p[1].x, p[1].y), (2.0 * (COL_W + GAP), 0.0));
        assert_eq!((p[2].x, p[2].y), (0.0, 4.0 * ROW_U));
    }

    #[test]
    fn classify_kinds() {
        assert_eq!(classify("#a1B2c3"), "color");
        assert_eq!(classify("https://x.y/z"), "link");
        assert_eq!(classify("hello https://x"), "text");
    }
}
