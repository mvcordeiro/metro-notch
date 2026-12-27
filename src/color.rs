//! Colour formatting for the colour snippets widget.

pub type Rgb = (u8, u8, u8);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklch {
    pub l: f32, // 0.0 ..= 1.0
    pub c: f32, // 0.0 .. ~0.4
    pub h: f32, // 0.0 .. 360.0 degrees
}

fn srgb_to_linear(u: u8) -> f32 {
    let x = u as f32 / 255.0;
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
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

pub fn format_hex((r, g, b): Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", r, g, b)
}

pub fn format_oklch(rgb: Rgb) -> String {
    let o = rgb_to_oklch(rgb);
    format!("oklch({:.1}% {:.3} {:.1})", o.l * 100.0, o.c, o.h)
}
