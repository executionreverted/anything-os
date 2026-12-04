//! The one ordered-dither pipeline for every bitmap the OS shows (tile images, cover art, the
//! backdrop photo): Bayer 8 × 8 to two tones, the surface's ink and the surface itself (on a plate:
//! the plate's ink and the plate). A picture becomes printed matter, mono-safe, in the system's
//! own dots.
//!
//! Plain std on purpose: os-backdrop (no gpui) includes this file by path.

/// The 8 × 8 Bayer index matrix (0..64), recursively built from the 2 × 2 one.
pub const BAYER8: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

/// The threshold at pixel (x, y), in (0, 1).
pub fn threshold(x: usize, y: usize) -> f32 {
    (BAYER8[y % 8][x % 8] as f32 + 0.5) / 64.0
}

/// Is pixel (x, y) of luminance `l` (0 = black, 1 = white) printed in ink?
pub fn is_ink(l: f32, x: usize, y: usize) -> bool {
    l <= threshold(x, y)
}

/// Contrast stretch: maps the darkest and lightest luminance (ignoring the outer 2%) to 0 and 255,
/// so a dull picture still uses the whole ramp. Flat pictures are left as they are.
pub fn stretch(lum: &mut [u8]) {
    if lum.is_empty() {
        return;
    }
    let mut hist = [0usize; 256];
    for &l in lum.iter() {
        hist[l as usize] += 1;
    }
    let cut = lum.len() / 50;
    let (mut lo, mut acc) = (0usize, 0usize);
    while lo < 255 && acc + hist[lo] <= cut {
        acc += hist[lo];
        lo += 1;
    }
    let (mut hi, mut acc) = (255usize, 0usize);
    while hi > 0 && acc + hist[hi] <= cut {
        acc += hist[hi];
        hi -= 1;
    }
    if hi <= lo + 8 {
        return;
    }
    let span = (hi - lo) as f32;
    for l in lum.iter_mut() {
        *l = (((*l as f32 - lo as f32) / span).clamp(0.0, 1.0) * 255.0).round() as u8;
    }
}

/// The ink mask of a `w` × `h` luminance image (row-major): true where the ink prints.
pub fn mask(lum: &[u8], w: usize, h: usize) -> Vec<bool> {
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            out.push(is_ink(lum[y * w + x] as f32 / 255.0, x, y));
        }
    }
    out
}

/// The picture in two tones, RGBA8 row-major: `ink` where the mask prints, `paper` elsewhere. Pass a
/// transparent `paper` to let the surface (the tile, the plate) show through.
pub fn two_tone(lum: &[u8], w: usize, h: usize, ink: [u8; 4], paper: [u8; 4]) -> Vec<u8> {
    mask(lum, w, h).into_iter().flat_map(|m| if m { ink } else { paper }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_matrix_holds_every_level_once() {
        let mut seen = [false; 64];
        for row in BAYER8 {
            for v in row {
                assert!(!seen[v as usize], "{v} twice");
                seen[v as usize] = true;
            }
        }
        // Neighbours differ by half the range on the first level: the finest checkerboard first.
        assert_eq!(BAYER8[0][1] - BAYER8[0][0], 32);
    }

    #[test]
    fn black_is_all_ink_and_white_none() {
        let (w, h) = (16, 16);
        assert!(mask(&vec![0; w * h], w, h).into_iter().all(|m| m));
        assert!(mask(&vec![255; w * h], w, h).into_iter().all(|m| !m));
    }

    #[test]
    fn coverage_follows_luminance() {
        // Over a whole 8 × 8 tile, a flat grey prints ink on (1 - l) of the pixels, within one level.
        for level in [0u8, 32, 64, 128, 191, 230, 255] {
            let m = mask(&[level; 64], 8, 8);
            let ink = m.iter().filter(|&&b| b).count() as f32 / 64.0;
            let want = 1.0 - level as f32 / 255.0;
            assert!((ink - want).abs() <= 1.0 / 64.0 + 0.01, "level {level}: {ink} vs {want}");
        }
    }

    #[test]
    fn mid_grey_is_a_checkerboard() {
        let m = mask(&[128; 64], 8, 8);
        for y in 0..8 {
            for x in 0..8 {
                assert_ne!(m[y * 8 + x], m[y * 8 + (x + 1) % 8], "({x},{y})");
            }
        }
    }

    #[test]
    fn two_tone_uses_only_the_two_inks() {
        let lum: Vec<u8> = (0..64).map(|i| (i * 4) as u8).collect();
        let (ink, paper) = ([20, 20, 19, 255], [0, 0, 0, 0]);
        let px = two_tone(&lum, 8, 8, ink, paper);
        assert_eq!(px.len(), 64 * 4);
        assert!(px.chunks(4).all(|p| p == ink || p == paper));
        assert!(px.chunks(4).any(|p| p == ink) && px.chunks(4).any(|p| p == paper));
    }

    #[test]
    fn stretch_uses_the_whole_ramp() {
        let mut lum: Vec<u8> = (0..100).map(|i| 100 + i as u8).collect();
        stretch(&mut lum);
        assert!(lum.iter().min() <= Some(&5) && lum.iter().max() >= Some(&250), "{lum:?}");
        let mut flat = vec![77u8; 50];
        stretch(&mut flat);
        assert!(flat.iter().all(|&l| l == 77));
    }
}
