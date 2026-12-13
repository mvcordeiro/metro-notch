//! Chameleon dynamic theme engine: OKLCH color math, WCAG AA contrast enforcement,
//! and live palette extraction from playing album art or the current Windows wallpaper.
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub type Rgb = (u8, u8, u8);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklch {
    pub l: f32, // 0.0 ..= 1.0
    pub c: f32, // 0.0 .. ~0.4
    pub h: f32, // 0.0 .. 360.0 degrees
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChameleonPalette {
    pub bg: Rgb,
    pub ink: Rgb,
    pub accent: Rgb,
    pub accent_text: Rgb,
    pub green: Rgb,
    pub amber: Rgb,
    pub pink: Rgb,
    pub light: bool,
}

impl Default for ChameleonPalette {
    fn default() -> Self {
        palette_from_hue(225.0, 0.14)
    }
}

// ---- sRGB <-> linear <-> Oklab <-> OKLCH ----------------------------------------------------

fn srgb_to_linear(u: u8) -> f32 {
    let x = u as f32 / 255.0;
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(x: f32) -> u8 {
    let x = x.clamp(0.0, 1.0);
    let s = if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0).round() as u8
}

pub fn rgb_to_oklch((r, g, b): Rgb) -> Oklch {
    let lr = srgb_to_linear(r);
    let lg = srgb_to_linear(g);
    let lb = srgb_to_linear(b);

    let l_ = 0.412_221_46 * lr + 0.536_332_55 * lg + 0.051_445_995 * lb;
    let m_ = 0.211_903_5 * lr + 0.680_699_5 * lg + 0.107_396_96 * lb;
    let s_ = 0.088_302_46 * lr + 0.281_718_85 * lg + 0.629_978_7 * lb;

    let l_cbrt = l_.max(0.0).cbrt();
    let m_cbrt = m_.max(0.0).cbrt();
    let s_cbrt = s_.max(0.0).cbrt();

    let l = 0.210_454_26 * l_cbrt + 0.793_617_8 * m_cbrt - 0.004_072_047 * s_cbrt;
    let a = 1.977_998_5 * l_cbrt - 2.428_592_2 * m_cbrt + 0.450_593_7 * s_cbrt;
    let b_ok = 0.025_904_037 * l_cbrt + 0.782_771_77 * m_cbrt - 0.808_675_77 * s_cbrt;

    let c = (a * a + b_ok * b_ok).sqrt();
    let mut h = b_ok.atan2(a).to_degrees();
    if h < 0.0 {
        h += 360.0;
    }
    if c < 1e-5 {
        h = 0.0;
    }
    Oklch {
        l: l.clamp(0.0, 1.0),
        c: c.max(0.0),
        h,
    }
}

pub fn oklch_to_rgb(c: Oklch) -> Rgb {
    // Gamut-map by gently reducing chroma if any channel falls outside [0, 1].
    let mut chroma = c.c.max(0.0);
    let h_rad = c.h.to_radians();
    let (sin_h, cos_h) = h_rad.sin_cos();

    for _ in 0..8 {
        let a = chroma * cos_h;
        let b_ok = chroma * sin_h;

        let l_ = c.l + 0.396_337_78 * a + 0.215_803_76 * b_ok;
        let m_ = c.l - 0.105_561_35 * a - 0.063_854_17 * b_ok;
        let s_ = c.l - 0.089_484_18 * a - 1.291_485_5 * b_ok;

        let l3 = l_ * l_ * l_;
        let m3 = m_ * m_ * m_;
        let s3 = s_ * s_ * s_;

        let r = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
        let g = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
        let b = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;

        if (-0.002..=1.002).contains(&r)
            && (-0.002..=1.002).contains(&g)
            && (-0.002..=1.002).contains(&b)
        {
            return (linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b));
        }
        chroma *= 0.85;
    }

    let a = chroma * cos_h;
    let b_ok = chroma * sin_h;
    let l_ = c.l + 0.396_337_78 * a + 0.215_803_76 * b_ok;
    let m_ = c.l - 0.105_561_35 * a - 0.063_854_17 * b_ok;
    let s_ = c.l - 0.089_484_18 * a - 1.291_485_5 * b_ok;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let r = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
    let g = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
    let b = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;
    (linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b))
}

pub fn format_hex((r, g, b): Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", r, g, b)
}

pub fn format_oklch(rgb: Rgb) -> String {
    let o = rgb_to_oklch(rgb);
    format!("oklch({:.1}% {:.3} {:.1})", o.l * 100.0, o.c, o.h)
}

// ---- WCAG 2.1 contrast ----------------------------------------------------------------------

pub fn relative_luminance((r, g, b): Rgb) -> f32 {
    0.2126 * srgb_to_linear(r) + 0.7152 * srgb_to_linear(g) + 0.0722 * srgb_to_linear(b)
}

pub fn contrast_ratio(a: Rgb, b: Rgb) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Adjust OKLCH lightness of `fg` until it reaches at least `min_ratio` against `bg`.
pub fn ensure_aa_contrast(fg: Oklch, bg: Rgb, min_ratio: f32) -> Rgb {
    let bg_lum = relative_luminance(bg);
    let go_lighter = bg_lum < 0.35;
    let mut cur = fg;
    for _ in 0..24 {
        let rgb = oklch_to_rgb(cur);
        if contrast_ratio(rgb, bg) >= min_ratio {
            return rgb;
        }
        cur.l = if go_lighter {
            (cur.l + 0.035).min(0.99)
        } else {
            (cur.l - 0.035).max(0.05)
        };
    }
    // Fallback if chroma limited lightness
    let rgb = oklch_to_rgb(Oklch {
        l: if go_lighter { 0.96 } else { 0.12 },
        c: cur.c.min(0.04),
        h: cur.h,
    });
    if contrast_ratio(rgb, bg) >= min_ratio {
        rgb
    } else if go_lighter {
        (0xf8, 0xf8, 0xfa)
    } else {
        (0x10, 0x12, 0x16)
    }
}

/// Build an AA-compliant Chameleon palette from a seed OKLCH hue & chroma.
pub fn palette_from_hue(hue: f32, seed_chroma: f32) -> ChameleonPalette {
    let h = hue.rem_euclid(360.0);
    let tint_c = (seed_chroma * 0.26).clamp(0.014, 0.042);
    let bg = oklch_to_rgb(Oklch { l: 0.17, c: tint_c, h });
    let ink = ensure_aa_contrast(Oklch { l: 0.95, c: (tint_c * 0.45).min(0.015), h }, bg, 7.0);
    let acc_c = seed_chroma.clamp(0.11, 0.18);
    let accent = ensure_aa_contrast(Oklch { l: 0.74, c: acc_c, h }, bg, 4.5);
    let accent_text = ensure_aa_contrast(Oklch { l: 0.80, c: acc_c, h }, bg, 4.5);
    let green = ensure_aa_contrast(Oklch { l: 0.78, c: 0.14, h: 150.0 }, bg, 4.5);
    let amber = ensure_aa_contrast(Oklch { l: 0.80, c: 0.14, h: 72.0 }, bg, 4.5);
    let pink = ensure_aa_contrast(Oklch { l: 0.74, c: 0.16, h: 355.0 }, bg, 4.5);
    ChameleonPalette {
        bg,
        ink,
        accent,
        accent_text,
        green,
        amber,
        pink,
        light: false,
    }
}

/// Extract a harmonious OKLCH palette from an RGBA8 pixel buffer (album art or wallpaper).
pub fn extract_palette_from_rgba(rgba: &[u8], w: u32, h: u32) -> ChameleonPalette {
    let total_px = (w as usize).saturating_mul(h as usize);
    if total_px == 0 || rgba.len() < total_px * 4 {
        return ChameleonPalette::default();
    }
    // Sample up to ~2048 pixels evenly across the image.
    let stride = (total_px / 2048).max(1);
    const BINS: usize = 36; // 10-degree hue buckets
    let mut weight = [0.0f32; BINS];
    let mut chroma_sum = [0.0f32; BINS];
    let mut hue_sin = [0.0f32; BINS];
    let mut hue_cos = [0.0f32; BINS];

    let mut idx = 0;
    while idx < total_px {
        let o = idx * 4;
        let a = rgba[o + 3];
        if a > 128 {
            let ok = rgb_to_oklch((rgba[o], rgba[o + 1], rgba[o + 2]));
            // Favor mid-lightness chromatic pixels over mud/black/white
            if ok.c > 0.035 && ok.l > 0.12 && ok.l < 0.92 {
                let b = ((ok.h / 10.0).floor() as usize) % BINS;
                let l_factor = 1.0 - (ok.l - 0.55).abs() * 1.1;
                let w_px = (ok.c * ok.c * l_factor.max(0.15)).max(0.0001);
                weight[b] += w_px;
                chroma_sum[b] += ok.c * w_px;
                let rad = ok.h.to_radians();
                hue_sin[b] += rad.sin() * w_px;
                hue_cos[b] += rad.cos() * w_px;
            }
        }
        idx += stride;
    }

    // Smooth adjacent hue buckets (3-bin triangular kernel) to avoid boundary splits
    let mut best_bin = 0;
    let mut best_score = 0.0f32;
    for b in 0..BINS {
        let prev = (b + BINS - 1) % BINS;
        let next = (b + 1) % BINS;
        let score = weight[b] + 0.5 * (weight[prev] + weight[next]);
        if score > best_score {
            best_score = score;
            best_bin = b;
        }
    }

    if best_score < 1e-4 {
        // Monochrome / neutral image -> tasteful cool slate palette
        return palette_from_hue(225.0, 0.06);
    }

    let prev = (best_bin + BINS - 1) % BINS;
    let next = (best_bin + 1) % BINS;
    let sin_sum = hue_sin[best_bin] + 0.5 * (hue_sin[prev] + hue_sin[next]);
    let cos_sum = hue_cos[best_bin] + 0.5 * (hue_cos[prev] + hue_cos[next]);
    let mut hue = sin_sum.atan2(cos_sum).to_degrees();
    if hue < 0.0 {
        hue += 360.0;
    }
    let avg_chroma = (chroma_sum[best_bin] / weight[best_bin].max(1e-5)).clamp(0.08, 0.22);
    palette_from_hue(hue, avg_chroma)
}

// ---- Live state: album art priority -> Windows wallpaper fallback ---------------------------

#[derive(Default)]
struct State {
    art_palette: Option<ChameleonPalette>,
    wall_palette: Option<ChameleonPalette>,
    wall_key: Option<(PathBuf, Option<SystemTime>)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn current_wallpaper_path() -> Option<PathBuf> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut buf = [0u16; 520];
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr() as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    if ok {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if len > 0 {
            let p = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
            if p.exists() {
                return Some(p);
            }
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let transcoded = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Themes")
            .join("TranscodedWallpaper");
        if transcoded.exists() {
            return Some(transcoded);
        }
    }
    None
}

fn decode_wallpaper(path: &Path) -> Option<ChameleonPalette> {
    let img = image::open(path).ok()?;
    let small = img.thumbnail(64, 64).to_rgba8();
    Some(extract_palette_from_rgba(small.as_raw(), small.width(), small.height()))
}

/// Update the Chameleon source from the currently playing track's album cover (or None if stopped).
pub fn set_music_art(rgba: Option<(&[u8], u32, u32)>) {
    let next = rgba.map(|(buf, w, h)| extract_palette_from_rgba(buf, w, h));
    let changed = STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.art_palette != next {
            st.art_palette = next;
            true
        } else {
            false
        }
    });
    if changed {
        crate::appearance::refresh_chameleon();
    }
}

/// Re-read the Windows desktop wallpaper if it changed since last check.
pub fn refresh_wallpaper() {
    let Some(path) = current_wallpaper_path() else { return };
    let mtime = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
    let key = (path.clone(), mtime);
    let need = STATE.with(|s| s.borrow().wall_key.as_ref() != Some(&key));
    if !need {
        return;
    }
    // Decode on a short-lived background thread so large 4K wallpapers never block the UI thread.
    std::thread::spawn(move || {
        let pal = decode_wallpaper(&path);
        let _ = slint::invoke_from_event_loop(move || {
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.wall_key = Some(key);
                if let Some(p) = pal {
                    st.wall_palette = Some(p);
                }
            });
            crate::appearance::refresh_chameleon();
        });
    });
}

/// Current active Chameleon palette (playing album art takes priority over desktop wallpaper).
pub fn current_palette() -> ChameleonPalette {
    STATE.with(|s| {
        let st = s.borrow();
        st.art_palette
            .or(st.wall_palette)
            .unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklch_roundtrip_primaries_and_neutrals() {
        let samples: [Rgb; 7] = [
            (0, 0, 0),
            (255, 255, 255),
            (128, 128, 128),
            (215, 25, 33),   // Nothing red
            (76, 194, 255),  // Notch cyan
            (126, 224, 166), // Green
            (203, 166, 247), // Catppuccin Mauve
        ];
        for rgb in samples {
            let ok = rgb_to_oklch(rgb);
            let back = oklch_to_rgb(ok);
            assert!(
                (rgb.0 as i32 - back.0 as i32).abs() <= 2
                    && (rgb.1 as i32 - back.1 as i32).abs() <= 2
                    && (rgb.2 as i32 - back.2 as i32).abs() <= 2,
                "roundtrip mismatch: {rgb:?} -> {ok:?} -> {back:?}"
            );
        }
    }

    #[test]
    fn contrast_ratio_matches_wcag() {
        let bw = contrast_ratio((0, 0, 0), (255, 255, 255));
        assert!((bw - 21.0).abs() < 0.05, "black/white should be 21:1, got {bw}");
        let same = contrast_ratio((80, 120, 200), (80, 120, 200));
        assert!((same - 1.0).abs() < 0.001);
    }

    #[test]
    fn extracted_palettes_track_hue_and_meet_aa_contrast() {
        // Synthetic 32x32 vivid emerald image
        let mut green_img = Vec::with_capacity(32 * 32 * 4);
        for _ in 0..(32 * 32) {
            green_img.extend_from_slice(&[24, 196, 118, 255]);
        }
        let gp = extract_palette_from_rgba(&green_img, 32, 32);
        let gh = rgb_to_oklch(gp.accent).h;
        assert!(gh > 120.0 && gh < 185.0, "expected green hue, got {gh}");
        assert!(contrast_ratio(gp.ink, gp.bg) >= 4.5);
        assert!(contrast_ratio(gp.accent_text, gp.bg) >= 4.5);

        // Synthetic 32x32 crimson/red image
        let mut red_img = Vec::with_capacity(32 * 32 * 4);
        for _ in 0..(32 * 32) {
            red_img.extend_from_slice(&[225, 40, 52, 255]);
        }
        let rp = extract_palette_from_rgba(&red_img, 32, 32);
        let rh = rgb_to_oklch(rp.accent).h;
        assert!(rh < 55.0 || rh > 330.0, "expected red hue, got {rh}");
        assert!(contrast_ratio(rp.ink, rp.bg) >= 4.5);
        assert!(contrast_ratio(rp.accent_text, rp.bg) >= 4.5);

        // Synthetic monochrome image still guarantees AA contrast
        let mut mono = Vec::with_capacity(16 * 16 * 4);
        for _ in 0..(16 * 16) {
            mono.extend_from_slice(&[180, 180, 180, 255]);
        }
        let mp = extract_palette_from_rgba(&mono, 16, 16);
        assert!(contrast_ratio(mp.ink, mp.bg) >= 4.5);
        assert!(contrast_ratio(mp.accent_text, mp.bg) >= 4.5);
    }

    #[test]
    fn formatting_hex_and_oklch() {
        assert_eq!(format_hex((0xd7, 0x19, 0x21)), "#D71921");
        let s = format_oklch((0x4c, 0xc2, 0xff));
        assert!(s.starts_with("oklch(") && s.ends_with(')'), "got {s}");
    }
}
