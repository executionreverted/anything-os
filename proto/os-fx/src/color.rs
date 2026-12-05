//! Colour maths for the effects and the backdrop's dot modes: sRGB and OKLab, multi-stop palettes
//! mixed in OKLab, and the OS's ordered dither (os-ui dither.rs's Bayer 8 × 8; its top-left quarter
//! divided by four is the Bayer 4 × 4). Thresholds are fixed in screen space, so a still input gives
//! the same dots in every frame (no shimmer).

#[path = "../../os-ui/src/dither.rs"]
#[allow(dead_code)]
mod ui_dither;

pub use ui_dither::BAYER8;

/// The Bayer 4 × 4 index matrix (0..16).
pub const BAYER4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// The 4 × 4 threshold of cell (x, y), in (0, 1).
pub fn bayer4(x: i64, y: i64) -> f32 {
    (BAYER4[y.rem_euclid(4) as usize][x.rem_euclid(4) as usize] as f32 + 0.5) / 16.0
}

/// The 8 × 8 threshold of cell (x, y), in (0, 1).
pub fn bayer8(x: i64, y: i64) -> f32 {
    (BAYER8[y.rem_euclid(8) as usize][x.rem_euclid(8) as usize] as f32 + 0.5) / 64.0
}

/// 0xRRGGBB to sRGB 0..1.
pub const fn hex(c: u32) -> [f32; 3] {
    [((c >> 16) & 0xff) as f32 / 255.0, ((c >> 8) & 0xff) as f32 / 255.0, (c & 0xff) as f32 / 255.0]
}

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// sRGB (0..1) to OKLab.
pub fn oklab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(to_linear);
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_99 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// OKLab to sRGB (0..1, clamped).
pub fn srgb(lab: [f32; 3]) -> [f32; 3] {
    let [ll, a, b] = lab;
    let l = (ll + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (ll - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (ll - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
    .map(to_srgb)
}

/// A palette of stops from paper (0) to the deepest ink (1), kept in OKLab so mixes stay even.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub stops: Vec<[f32; 3]>,
}

impl Palette {
    pub fn from_hex(stops: &[u32]) -> Self {
        Self { stops: stops.iter().map(|c| oklab(hex(*c))).collect() }
    }

    /// The smooth colour at `v` (0..1), sRGB.
    pub fn at(&self, v: f32) -> [f32; 3] {
        let n = self.stops.len();
        if n == 1 {
            return srgb(self.stops[0]);
        }
        let x = v.clamp(0.0, 1.0) * (n - 1) as f32;
        let i = (x.floor() as usize).min(n - 2);
        let f = x - i as f32;
        let (a, b) = (self.stops[i], self.stops[i + 1]);
        srgb([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f])
    }

    /// The stop a cell prints for tone `v` (0..1) at threshold `th`: the two stops around `v`,
    /// ordered-dithered between, so the cell is always one of the palette's own inks.
    pub fn dithered(&self, v: f32, th: f32) -> usize {
        let n = self.stops.len();
        let x = v.clamp(0.0, 1.0) * (n - 1) as f32;
        let i = (x.floor() as usize).min(n - 2);
        if x - i as f32 > th { i + 1 } else { i }
    }

    /// Every stop as sRGB 0..255.
    pub fn rgb8(&self) -> Vec<[u8; 3]> {
        self.stops.iter().map(|s| srgb(*s).map(|c| (c * 255.0).round() as u8)).collect()
    }
}

/// The named palettes taken from the owner's examples (gr8r color lab cards): paper first.
pub mod named {
    /// "Ocean Dither": Bayer 4 × 4, 6 px cells.
    pub const OCEAN: [u32; 5] = [0xEFF8F9, 0xB8E2E6, 0x4FB3BF, 0x1B6F7E, 0x0A2A33];
    /// "Rose Ring".
    pub const ROSE: [u32; 5] = [0xFDF1F2, 0xF5C6CC, 0xE07C8B, 0xA33A52, 0x3A0F1C];
    /// "Sunset Diamond".
    pub const SUNSET: [u32; 5] = [0xFFF6E5, 0xFFD38A, 0xF59E3B, 0xC2410C, 0x3B1305];
    /// "Abyss", the jellyfish's night water (the owner's jellyfish example): water, the unlit grid
    /// dot, light through the water, its brighter haze, a spark. Water first, light last.
    pub const ABYSS: [u32; 5] = [0x05060F, 0x121A3D, 0x3A5BA0, 0x8FA6E8, 0xEEF1FF];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_round_trips() {
        for c in [0x000000, 0xffffff, 0x2f5bff, 0x4fb3bf, 0xc2410c, 0x191918] {
            let rgb = hex(c);
            let back = srgb(oklab(rgb));
            for k in 0..3 {
                assert!((rgb[k] - back[k]).abs() < 2e-3, "{c:06x}: {rgb:?} vs {back:?}");
            }
        }
        // White is L = 1, a = b = 0.
        let w = oklab([1.0; 3]);
        assert!((w[0] - 1.0).abs() < 1e-3 && w[1].abs() < 1e-3 && w[2].abs() < 1e-3);
    }

    #[test]
    fn bayer4_is_the_top_left_of_bayer8() {
        let mut seen = [false; 16];
        for y in 0..4 {
            for x in 0..4 {
                assert_eq!(BAYER4[y][x], BAYER8[y][x] / 4);
                seen[BAYER4[y][x] as usize] = true;
            }
        }
        assert!(seen.iter().all(|s| *s));
    }

    #[test]
    fn dithered_tone_covers_in_proportion() {
        let p = Palette::from_hex(&named::OCEAN);
        // Halfway between stop 1 and 2: half the cells of a 4 × 4 tile take each.
        let v = 1.5 / 4.0;
        let deep = (0..4).flat_map(|y| (0..4).map(move |x| (x, y))).filter(|(x, y)| p.dithered(v, bayer4(*x, *y)) == 2).count();
        assert_eq!(deep, 8);
        assert_eq!(p.dithered(0.0, 0.03), 0);
        assert_eq!(p.dithered(1.0, 0.97), 4);
    }
}
