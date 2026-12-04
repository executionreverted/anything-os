//! The optional backdrop photo (epic §7, the dither pipeline): settings.json `"backdrop_photo"` names
//! a picture (`~` allowed). It is cropped to cover the screen, reduced to one sample per print dot
//! (`DOT` logical px) and dithered once on the CPU with the OS's one Bayer 8 × 8 (os-ui dither.rs),
//! so it prints in the field's own ink: a coverage mask, 255 where the ink prints. In the dark themes
//! the ink is the light dot tone, so the picture is printed from its negative and stays a positive.
//! It is printed again when the theme changes. Both tiers lay
//! it over the base light, under the grille and the marks, at `INK` strength, so tiles still read
//! on top. Nothing animates it: it is decoded again only when the setting or the size changes.
// Shared with os-ui by path: its two-tone print (os-genui images) is not used here.
#[path = "../../os-ui/src/dither.rs"]
#[allow(dead_code)]
mod dither;

use std::path::PathBuf;

/// One print dot, in logical px.
pub const DOT: f32 = 2.0;
/// How much of the ink a printed dot lays down (paper, graphite): a light print the tiles stand on.
pub const INK: [f32; 2] = [0.20, 0.14];
/// The largest picture file read.
const MAX_BYTES: u64 = 40 * 1024 * 1024;

/// The dithered photo: `w` × `h` dots, row-major, 255 where the ink prints.
#[derive(Clone, Debug, PartialEq)]
pub struct Print {
    pub w: u32,
    pub h: u32,
    pub mask: Vec<u8>,
}

/// The `backdrop_photo` setting, `~` expanded; None when unset or empty.
pub fn setting(settings: &serde_json::Value) -> Option<PathBuf> {
    let p = settings.get("backdrop_photo")?.as_str()?.trim();
    if p.is_empty() {
        return None;
    }
    Some(match p.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var_os("HOME")?).join(rest),
        None => PathBuf::from(p),
    })
}

/// The dot grid for a logical size.
pub fn dots(logical: (f32, f32)) -> (u32, u32) {
    ((logical.0 / DOT).ceil().max(1.0) as u32, (logical.1 / DOT).ceil().max(1.0) as u32)
}

/// The source rectangle (x, y, w, h) of a `sw` × `sh` picture that covers a `dw` × `dh` target:
/// the largest centred crop with the target's aspect.
pub fn cover(sw: u32, sh: u32, dw: u32, dh: u32) -> (u32, u32, u32, u32) {
    let (sw64, sh64, dw64, dh64) = (sw as u64, sh as u64, dw.max(1) as u64, dh.max(1) as u64);
    if sw64 * dh64 > sh64 * dw64 {
        let w = ((sh64 * dw64) / dh64).max(1) as u32;
        ((sw - w) / 2, 0, w, sh)
    } else {
        let h = ((sw64 * dh64) / dw64).max(1) as u32;
        (0, (sh - h) / 2, sw, h)
    }
}

/// Prints a luminance picture (`sw` × `sh`, row-major) on a `dw` × `dh` dot grid: cover crop, box
/// filter down to the grid, contrast stretch, ordered dither. `light_ink`: the ink is lighter than
/// the surface (the dark themes), so the light parts print.
pub fn print(lum: &[u8], sw: u32, sh: u32, dw: u32, dh: u32, light_ink: bool) -> Print {
    let (cx, cy, cw, ch) = cover(sw, sh, dw, dh);
    let mut small = Vec::with_capacity((dw * dh) as usize);
    for y in 0..dh {
        let (y0, y1) = (cy + y * ch / dh, (cy + (y + 1) * ch / dh).max(cy + y * ch / dh + 1).min(sh));
        for x in 0..dw {
            let (x0, x1) = (cx + x * cw / dw, (cx + (x + 1) * cw / dw).max(cx + x * cw / dw + 1).min(sw));
            let (mut sum, mut n) = (0u64, 0u64);
            for yy in y0..y1 {
                let row = (yy * sw) as usize;
                for xx in x0..x1 {
                    sum += lum[row + xx as usize] as u64;
                    n += 1;
                }
            }
            let l = (sum / n.max(1)) as u8;
            small.push(if light_ink { 255 - l } else { l });
        }
    }
    dither::stretch(&mut small);
    let mask = dither::mask(&small, dw as usize, dh as usize).into_iter().map(|m| if m { 255 } else { 0 }).collect();
    Print { w: dw, h: dh, mask }
}

/// Reads and prints the picture at `path` for a logical size; None (logged) when it cannot be read.
pub fn load(path: &std::path::Path, logical: (f32, f32), light_ink: bool) -> Option<Print> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_BYTES {
        log::warn!("photo: {} is larger than {MAX_BYTES} bytes", path.display());
        return None;
    }
    let img = match image::ImageReader::open(path).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string()).and_then(|r| r.decode().map_err(|e| e.to_string())) {
        Ok(i) => i.into_luma8(),
        Err(e) => {
            log::warn!("photo: {}: {e}", path.display());
            return None;
        }
    };
    let (dw, dh) = dots(logical);
    Some(print(img.as_raw(), img.width(), img.height(), dw, dh, light_ink))
}

/// The ink coverage (0..1) of the print at logical point (x, y); 0 without a print.
pub fn ink_at(print: Option<&Print>, x: f32, y: f32) -> f32 {
    let Some(p) = print else { return 0.0 };
    let (dx, dy) = ((x / DOT) as u32, (y / DOT) as u32);
    if dx >= p.w || dy >= p.h {
        return 0.0;
    }
    p.mask[(dy * p.w + dx) as usize] as f32 / 255.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_crop_covers_the_screen_and_keeps_its_aspect() {
        // A wide picture on a 16:10 screen loses its sides; a tall one its top and bottom.
        assert_eq!(cover(4000, 1000, 1600, 1000), (1200, 0, 1600, 1000));
        assert_eq!(cover(1000, 4000, 1600, 1000), (0, 1687, 1000, 625));
        assert_eq!(cover(1600, 1000, 1600, 1000), (0, 0, 1600, 1000));
    }

    #[test]
    fn a_picture_prints_in_two_tones_with_its_light_and_dark() {
        // Left half black, right half white: ink on the left, paper on the right.
        let (sw, sh) = (64u32, 32u32);
        let lum: Vec<u8> = (0..sw * sh).map(|i| if i % sw < sw / 2 { 0 } else { 255 }).collect();
        let p = print(&lum, sw, sh, 16, 8, false);
        assert_eq!((p.w, p.h, p.mask.len()), (16, 8, 128));
        assert!(p.mask.iter().all(|&m| m == 0 || m == 255));
        assert!((0..8).all(|y| p.mask[y * 16] == 255 && p.mask[y * 16 + 15] == 0));
        assert_eq!(ink_at(Some(&p), 0.5, 0.5), 1.0);
        assert_eq!(ink_at(Some(&p), 31.0, 0.5), 0.0);
        assert_eq!(ink_at(None, 0.5, 0.5), 0.0);
        assert_eq!(ink_at(Some(&p), 400.0, 0.5), 0.0);
        // Light ink (the dark themes) prints the white half.
        let light = print(&lum, sw, sh, 16, 8, true);
        assert!((0..8).all(|y| light.mask[y * 16] == 0 && light.mask[y * 16 + 15] == 255));
    }

    #[test]
    fn the_setting_names_a_file_or_nothing() {
        assert_eq!(setting(&json!({})), None);
        assert_eq!(setting(&json!({ "backdrop_photo": " " })), None);
        assert_eq!(setting(&json!({ "backdrop_photo": "/srv/a.jpg" })), Some(PathBuf::from("/srv/a.jpg")));
        assert_eq!(dots((1600.0, 1001.0)), (800, 501));
    }
}
