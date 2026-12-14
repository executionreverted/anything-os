//! The idle screen's picture: a platter of dots, seen a little from above, turning very slowly.
//! The dots sit still on a grid (the backdrops' dot matrix); what turns is the data under them.
//! Each track holds sectors that are either written or blank, and the written share matches the
//! filesystem's used share. A dot fades between sectors as they pass, so nothing flickers.
//! Monochrome: blank sectors are off dots, written ones a step of the secondary ink.
use gpui::{fill, point, px, size, Bounds, Pixels, Rgba, Window};
use os_ui::style;
use std::f32::consts::TAU;

/// The grid (cells) and its pitch (px).
pub const COLS: u32 = 57;
pub const ROWS: u32 = 31;
pub const PITCH: f32 = 8.0;
/// The platter's radii (cells): wide and short, a disk seen at a slant.
const RX: f32 = 27.6;
const RY: f32 = 14.6;
/// The spindle and the clamp gap around it (share of the radius); the data starts at `DATA`.
const SPINDLE: f32 = 0.09;
const DATA: f32 = 0.24;
const TRACKS: u32 = 6;
/// Turns per second: one turn in two minutes.
pub const SPEED: f32 = 1.0 / 120.0;
/// The share of a sector over which it fades into the next.
const SOFT: f32 = 0.4;
/// Frames per second while the idle screen is shown (the platter barely moves between them).
pub const FPS: u64 = 12;
/// The scene time of the still frame (reduce motion, the lean tier, the shots).
pub const STILL: f32 = 18.0;

/// One drawn dot: its cell, its ink (0 off .. 1 written) and its diameter (share of the pitch).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub x: u32,
    pub y: u32,
    pub level: f32,
    pub size: f32,
}

/// A sector's state: a hash of (track, sector) under the used share.
fn written(track: u32, sector: u32, used: f32) -> bool {
    let mut h = track.wrapping_mul(0x9E37_79B9) ^ sector.wrapping_mul(0x85EB_CA6B) ^ 0x27D4_EB2F;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h as f32 / u32::MAX as f32) < used
}

/// Sectors on a track: more toward the rim, as on a real platter.
pub fn sectors(track: u32) -> u32 {
    14 + track * 7
}

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The platter at scene time `t` (seconds) for a filesystem `used` full (0..1): only the dots
/// on the platter, row by row. Pure, so a frame is the same everywhere.
pub fn frame(t: f32, used: f32) -> Vec<Dot> {
    let used = if used.is_finite() { used.clamp(0.0, 1.0) } else { 0.5 };
    let (cx, cy) = ((COLS - 1) as f32 / 2.0, (ROWS - 1) as f32 / 2.0);
    let turn = (t * SPEED).rem_euclid(1.0);
    let mut out = Vec::with_capacity((COLS * ROWS) as usize);
    for y in 0..ROWS {
        for x in 0..COLS {
            let (u, v) = ((x as f32 - cx) / RX, (y as f32 - cy) / RY);
            let r = (u * u + v * v).sqrt();
            if r > 1.0 || (r > SPINDLE && r < DATA) {
                continue;
            }
            // The near half (below the spindle) a touch larger: depth without shading.
            let near = 1.0 + 0.08 * v;
            if r <= SPINDLE {
                out.push(Dot { x, y, level: 0.7, size: 0.6 * near });
                continue;
            }
            let k = (((r - DATA) / (1.0 - DATA)) * TRACKS as f32).floor().min((TRACKS - 1) as f32) as u32;
            let n = sectors(k);
            // Where this dot is on the turning track, in sectors (each track starts somewhere else).
            let a = (v.atan2(u) / TAU).rem_euclid(1.0);
            let s = (a - turn + k as f32 * 0.137).rem_euclid(1.0) * n as f32;
            let (j, f) = (s.floor() as u32 % n, s.fract());
            let here = written(k, j, used) as u32 as f32;
            let next = written(k, (j + 1) % n, used) as u32 as f32;
            let level = here + (next - here) * smooth(1.0 - SOFT, 1.0, f);
            // Every other track a step lighter, so the tracks read as rings.
            let ink = if k % 2 == 0 { 0.85 } else { 0.66 };
            out.push(Dot { x, y, level: ink * level, size: (0.36 + 0.22 * level) * near });
        }
    }
    out
}

/// The picture's size in px.
pub fn extent() -> (f32, f32) {
    (COLS as f32 * PITCH, ROWS as f32 * PITCH)
}

/// Paints a frame into `b` (centred), off dots in `off`, written ones toward `ink`. A box smaller than
/// `extent()` (a narrow window) shrinks the grid to fit, so no dot is drawn outside `b`.
pub fn paint(window: &mut Window, b: Bounds<Pixels>, dots: &[Dot], off: Rgba, ink: Rgba) {
    let pitch = PITCH * fit(f32::from(b.size.width), f32::from(b.size.height));
    let ox = b.origin.x + (b.size.width - px(COLS as f32 * pitch)) / 2.0;
    let oy = b.origin.y + (b.size.height - px(ROWS as f32 * pitch)) / 2.0;
    for d in dots {
        let diam = (d.size * pitch).max(1.0);
        let c = pitch * 0.5;
        let at = point(ox + px(d.x as f32 * pitch + c - diam / 2.0), oy + px(d.y as f32 * pitch + c - diam / 2.0));
        window.paint_quad(fill(Bounds::new(at, size(px(diam), px(diam))), style::blend(off, ink, d.level)).corner_radii(px(diam / 2.0)));
    }
}

/// The grid's scale for a box of `bw` x `bh` px: 1 when the whole grid fits, smaller when it does not.
pub fn fit(bw: f32, bh: f32) -> f32 {
    let (w, h) = extent();
    (bw / w).min(bh / h).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_shrinks_only_when_needed() {
        let (w, h) = extent();
        assert_eq!(fit(w * 2.0, h * 2.0), 1.0);
        assert!((fit(w / 2.0, h * 2.0) - 0.5).abs() < 1e-6);
        assert!((fit(w, h / 4.0) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn a_frame_is_the_same_every_time() {
        for t in [0.0, STILL, 61.5, 3600.0] {
            assert_eq!(frame(t, 0.4), frame(t, 0.4));
        }
    }

    #[test]
    fn dots_stay_on_the_grid_and_in_range() {
        for t in [0.0, 7.3, STILL, 1e5] {
            for used in [0.0, 0.37, 1.0, f32::NAN, 4.0] {
                let f = frame(t, used);
                assert!(!f.is_empty());
                for d in &f {
                    assert!(d.x < COLS && d.y < ROWS);
                    assert!((0.0..=1.0).contains(&d.level), "{d:?}");
                    assert!(d.size > 0.0 && d.size <= 0.7, "{d:?}");
                }
            }
        }
        // The platter is the same shape at any time: only the levels change.
        let (a, b) = (frame(0.0, 0.5), frame(40.0, 0.5));
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(p, q)| (p.x, p.y) == (q.x, q.y)));
    }

    #[test]
    fn it_turns_slowly_and_without_flicker() {
        // One frame apart, no dot steps by more than a soft fade allows.
        let dt = 1.0 / FPS as f32;
        for k in 0..60 {
            let t = k as f32 * 2.9;
            let (a, b) = (frame(t, 0.55), frame(t + dt, 0.55));
            let worst = a.iter().zip(&b).map(|(p, q)| (p.level - q.level).abs()).fold(0.0, f32::max);
            assert!(worst < 0.25, "{worst} at {t}");
        }
        // But it does move.
        let (a, b) = (frame(0.0, 0.55), frame(10.0, 0.55));
        assert!(a.iter().zip(&b).any(|(p, q)| (p.level - q.level).abs() > 0.5));
    }

    #[test]
    fn the_written_share_follows_the_used_share() {
        for used in [0.1, 0.5, 0.9] {
            let (mut on, mut all) = (0, 0);
            for k in 0..TRACKS {
                for j in 0..sectors(k) {
                    all += 1;
                    on += written(k, j, used) as u32;
                }
            }
            let share = on as f32 / all as f32;
            assert!((share - used).abs() < 0.12, "{share} for {used}");
        }
        assert!(frame(STILL, 0.0).iter().all(|d| d.level == 0.0 || d.level == 0.7));
    }
}
