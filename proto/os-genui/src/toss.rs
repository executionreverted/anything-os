//! A tossed coin and rolled dice, drawn in dots (a Cells element with `toss`, cells.rs).
//!
//!   {"type": "Cells", "props": {"toss": "coin", "face": "H", "word": "Heads", "at": "{{state.at}}"}}
//!   {"type": "Cells", "props": {"toss": "dice", "face": "{{= [state.a, state.b]}}", "at": "{{state.at}}"}}
//!
//! `at` is when the toss happened (unix seconds, the key's `=now`); from then the coin spins edge-on
//! and back a few times, slowing down, and lands on `face` (a letter drawn on it), and a die tumbles
//! (faces and quarter turns) until its pips settle on `face` (1-6, or a list: one die each). The word
//! under the coin resolves out of its off dots once it lands. The frames are a mascot animation
//! (os-ui mascot: a fixed grid, smoothstep in-betweens between key frames); a toss is the same on every
//! draw for the same `at`. With reduce motion, off screen or long after `at`, the result shows at once.
use os_ui::mascot::{Accent, Anim, Base, Cell, Frame};

pub const COIN: usize = 15;
pub const DIE: usize = 9;
/// Columns between two dice.
const DICE_GAP: usize = 2;
/// The word under a landed coin resolves over this long.
pub const REVEAL_MS: u64 = 280;

/// Dots: none, off, faint, mid, full (mascot cells).
const OFF: Cell = 1;
const FAINT: Cell = 2;
const MID: Cell = 3;
const FULL: Cell = 4;

/// What is tossed.
#[derive(Clone, Debug, PartialEq)]
pub enum Toss {
    /// A coin showing this letter.
    Coin(char),
    /// Dice showing these faces (1-6).
    Dice(Vec<u8>),
}

impl Toss {
    /// The grid's (cols, rows), the dice side by side.
    pub fn size(&self) -> (usize, usize) {
        self.size_in(false)
    }

    /// The grid's (cols, rows); `stacked`: dice one above the other (a tall box).
    pub fn size_in(&self, stacked: bool) -> (usize, usize) {
        match self {
            Toss::Coin(_) => (COIN, COIN),
            Toss::Dice(d) if stacked => (DIE, d.len() * DIE + d.len().saturating_sub(1) * DICE_GAP),
            Toss::Dice(d) => (d.len() * DIE + d.len().saturating_sub(1) * DICE_GAP, DIE),
        }
    }
}

/// A small deterministic generator (the same toss draws the same frames on every redraw).
struct Rng(u64);

impl Rng {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n.max(1)
    }
}

/// An ellipse `sx` (1 round, 0 edge-on) as wide as it is tall: its rim full, its face faint, the
/// letter (if any, only when round) full.
fn coin_frame(sx: f32, mark: Option<char>) -> Vec<Cell> {
    let n = COIN;
    let c = (n as f32 - 1.0) / 2.0;
    let r = c + 0.45;
    let mut out = vec![OFF; n * n];
    if sx < 0.12 {
        // Edge-on: a bar one dot wide, full height less the rounding.
        for y in 1..n - 1 {
            out[y * n + n / 2] = FULL;
        }
        return out;
    }
    let rx = (r * sx).max(0.6);
    let inside = |x: f32, y: f32, rx: f32, ry: f32| (x / rx).powi(2) + (y / ry).powi(2) <= 1.0;
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 - c, y as f32 - c);
            if !inside(dx, dy, rx, r) {
                continue;
            }
            let rim = !inside(dx, dy, (rx - 1.15).max(0.01), r - 1.15);
            // Spinning, the coin reads as a solid disc; landed, its face is the rim and the letter.
            out[y * n + x] = if rim { FULL } else if mark.is_some() { OFF } else { FAINT };
        }
    }
    if let Some(rows) = mark.and_then(os_ui::dotmatrix::body_rows) {
        let (x0, y0) = ((n - 5) / 2, (n - 7) / 2);
        for (j, row) in rows.iter().enumerate() {
            for i in 0..5 {
                if row & (1 << (4 - i)) != 0 {
                    out[(y0 + j) * n + x0 + i] = FULL;
                }
            }
        }
    }
    out
}

/// Pip places on a 9x9 die (1-based face).
fn pips(face: u8) -> &'static [(usize, usize)] {
    const L: usize = 2;
    const M: usize = 4;
    const R: usize = 6;
    match face {
        1 => &[(M, M)],
        2 => &[(L, L), (R, R)],
        3 => &[(L, L), (M, M), (R, R)],
        4 => &[(L, L), (R, L), (L, R), (R, R)],
        5 => &[(L, L), (R, L), (M, M), (L, R), (R, R)],
        _ => &[(L, L), (R, L), (L, M), (R, M), (L, R), (R, R)],
    }
}

/// A die face up: a rounded square outline (mid) and its pips (full).
fn die_face(face: u8) -> Vec<Cell> {
    let n = DIE;
    let mut out = vec![OFF; n * n];
    for i in 1..n - 1 {
        for (x, y) in [(i, 0), (i, n - 1), (0, i), (n - 1, i)] {
            out[y * n + x] = MID;
        }
    }
    for &(x, y) in pips(face) {
        out[y * n + x] = FULL;
    }
    out
}

/// A die on its corner, half way through a quarter turn: a diamond outline with a pip or two.
fn die_turn(rng: &mut Rng) -> Vec<Cell> {
    let n = DIE as i32;
    let c = n / 2;
    let mut out = vec![OFF; DIE * DIE];
    for y in 0..n {
        for x in 0..n {
            if (x - c).abs() + (y - c).abs() == c {
                out[(y * n + x) as usize] = MID;
            }
        }
    }
    for _ in 0..1 + rng.next(2) {
        let (x, y) = (c - 1 + rng.next(3) as i32, c - 1 + rng.next(3) as i32);
        out[(y * n + x) as usize] = FULL;
    }
    out
}

/// Dice on one grid: side by side, or one above the other (`stacked`).
fn lay(dice: &[Vec<Cell>], stacked: bool) -> Vec<Cell> {
    let long = dice.len() * DIE + dice.len().saturating_sub(1) * DICE_GAP;
    let w = if stacked { DIE } else { long };
    let mut out = vec![OFF; long * DIE];
    for (k, d) in dice.iter().enumerate() {
        let (x0, y0) = if stacked { (0, k * (DIE + DICE_GAP)) } else { (k * (DIE + DICE_GAP), 0) };
        for y in 0..DIE {
            let at = (y0 + y) * w + x0;
            out[at..at + DIE].copy_from_slice(&d[y * DIE..(y + 1) * DIE]);
        }
    }
    out
}

/// Eased frame lengths: quick at first, slowing to a stop (ease-out), `n` frames from `fast` to `slow` ms.
fn slowing(n: usize, fast: f32, slow: f32) -> Vec<u32> {
    (0..n)
        .map(|i| {
            let t = if n > 1 { i as f32 / (n - 1) as f32 } else { 1.0 };
            (fast + (slow - fast) * t * t) as u32
        })
        .collect()
}

fn frame(cells: Vec<Cell>, ms: u32) -> Frame {
    // In-betweens over most of each frame: the dots ease from one key frame into the next.
    Frame { cells, ms, tween: ms * 6 / 10 }
}

/// The toss as a mascot animation (played once; its last frame, held, is the result).
pub fn anim(toss: &Toss, seed: u64) -> Anim {
    anim_in(toss, seed, false)
}

/// The toss as an animation, dice stacked one above the other when `stacked` (the same rolls).
pub fn anim_in(toss: &Toss, seed: u64, stacked: bool) -> Anim {
    let mut rng = Rng(seed ^ 0x5DEE_CE66);
    let mut frames = Vec::new();
    match toss {
        Toss::Coin(mark) => {
            // Five half turns: round, narrowing, edge-on, widening, round... then the face lands.
            const TURN: [f32; 4] = [1.0, 0.55, 0.0, 0.55];
            let steps = 5 * TURN.len();
            let ms = slowing(steps, 36.0, 120.0);
            for (i, ms) in ms.into_iter().enumerate() {
                frames.push(frame(coin_frame(TURN[i % TURN.len()], None), ms));
            }
            frames.push(frame(coin_frame(1.0, Some(*mark)), 400));
        }
        Toss::Dice(faces) => {
            // Faces and quarter turns, slowing, then the pips settle.
            let steps = 10;
            let ms = slowing(steps, 50.0, 140.0);
            for (i, ms) in ms.into_iter().enumerate() {
                let dice: Vec<Vec<Cell>> = faces.iter().map(|_| if i % 2 == 1 { die_turn(&mut rng) } else { die_face(1 + rng.next(6) as u8) }).collect();
                frames.push(frame(lay(&dice, stacked), ms));
            }
            frames.push(frame(lay(&faces.iter().map(|f| die_face(*f)).collect::<Vec<_>>(), stacked), 400));
        }
    }
    let still = frames.len() - 1;
    Anim { frames, looped: false, moves: false, still, accent: Accent::Action, base: Base::Ink }
}

/// When the toss has landed (ms after `at`): the start of its last frame.
pub fn landed_ms(a: &Anim) -> u64 {
    a.total() - a.frames.last().map_or(0, |f| f.ms as u64)
}

/// The toss of a Cells element's props, None when it has no `toss`.
pub fn of(toss: &str, face: &serde_json::Value) -> Option<Toss> {
    match toss {
        "coin" => Some(Toss::Coin(crate::props::display(face).chars().next().map_or('-', |c| c.to_ascii_uppercase()))),
        "dice" | "die" => {
            let one = |v: &serde_json::Value| crate::props::as_num(v).map_or(1, |n| n.clamp(1.0, 6.0) as u8);
            let faces: Vec<u8> = match face {
                serde_json::Value::Array(a) => a.iter().take(4).map(one).collect(),
                v => vec![one(v)],
            };
            Some(Toss::Dice(if faces.is_empty() { vec![1] } else { faces }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_ui::mascot::position;
    use serde_json::json;

    #[test]
    fn a_coin_spins_and_lands_on_its_face() {
        let t = of("coin", &json!("H")).unwrap();
        let a = anim(&t, 7);
        assert!(a.frames.iter().all(|f| f.cells.len() == COIN * COIN && f.tween <= f.ms));
        // It goes edge-on (one column lit) and lands on the lettered face, which is held.
        assert!(a.frames.iter().any(|f| f.cells.iter().enumerate().all(|(i, c)| *c <= OFF || i % COIN == COIN / 2)));
        assert_eq!(a.frames.last().unwrap().cells, coin_frame(1.0, Some('H')));
        let land = landed_ms(&a);
        assert!((600..1600).contains(&land), "{land} ms");
        assert_eq!(position(&a, land + 5000).wait, None, "at rest nothing moves");
        assert!(position(&a, 10).wait.is_some(), "while it spins frames are due");
        // Slowing down: each frame is at least as long as the one before.
        assert!(a.frames.windows(2).take(a.frames.len() - 2).all(|w| w[1].ms >= w[0].ms));
    }

    #[test]
    fn dice_tumble_the_same_way_for_the_same_toss_and_settle() {
        let t = of("dice", &json!([3, 6])).unwrap();
        assert_eq!(t.size(), (2 * DIE + DICE_GAP, DIE));
        let (a, b) = (anim(&t, 42), anim(&t, 42));
        assert_eq!(a, b, "a redraw draws the same frames");
        assert_ne!(a.frames[0], anim(&t, 43).frames[0], "another toss tumbles differently");
        let last = &a.frames.last().unwrap().cells;
        let lit = |x0: usize| (0..DIE).flat_map(|y| (0..DIE).map(move |x| (x, y))).filter(|(x, y)| last[y * t.size().0 + x0 + x] == FULL).count();
        assert_eq!((lit(0), lit(DIE + DICE_GAP)), (3, 6), "the pips settle on the faces");
        assert_eq!(of("dice", &json!(9)), Some(Toss::Dice(vec![6])), "faces are 1-6");
        assert_eq!(of("dice", &json!("…")), Some(Toss::Dice(vec![1])));
        assert_eq!(of("nope", &json!(1)), None);
    }
}
