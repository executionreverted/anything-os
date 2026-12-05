//! Conway's Life on the dot grid, slow and faint: one generation every `GEN` seconds on a board that
//! wraps at the edges, each cell easing in as it is born and out as it dies, so nothing blinks. When
//! the board stagnates (it repeats itself with a period of 1 to 3 generations, as the shell's Life
//! tile checks) or runs nearly empty, a few patches of fresh soup are sown into it, and they too
//! fade in.

use super::{mix, pack, smooth, Glyph, Grid, Rng, Tones};

/// Seconds per generation, and the part of it a birth or a death takes to fade.
pub const GEN: f32 = 0.9;
const FADE: f32 = 0.6;
/// Soup density at the start and in a sown patch, the patch side (cells) and how many are sown.
const SOUP: f32 = 0.28;
const PATCH: u32 = 14;
const PATCHES: usize = 6;

pub struct Life {
    w: u32,
    h: u32,
    cur: Vec<u8>,
    prev: Vec<u8>,
    /// Seconds into the current generation.
    acc: f32,
    rng: Rng,
    /// The last three boards' hashes (newest first), for the stagnation check.
    history: [u64; 3],
    /// Generations run and reseeds so far.
    pub generation: u64,
    pub reseeds: u32,
}

fn board_hash(b: &[u8]) -> u64 {
    // FNV-1a over the live cells' bytes.
    b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &v| (h ^ v as u64).wrapping_mul(0x0100_0000_01b3))
}

impl Life {
    pub fn new(cols: f32, rows: f32) -> Self {
        let (w, h) = (cols.max(3.0) as u32, rows.max(3.0) as u32);
        let mut rng = Rng::new(0x11fe_0b0a);
        let cur: Vec<u8> = (0..w * h).map(|_| u8::from(rng.next() < SOUP)).collect();
        Self { w, h, prev: cur.clone(), cur, acc: GEN, rng, history: [0; 3], generation: 0, reseeds: 0 }
    }

    pub fn population(&self) -> usize {
        self.cur.iter().filter(|&&c| c == 1).count()
    }

    pub fn step(&mut self, dt: f32) {
        self.acc += dt;
        while self.acc >= GEN {
            self.acc -= GEN;
            self.advance();
        }
    }

    /// Lean's stop-motion: at most one generation per frame, so each frame shows one.
    pub fn step_once(&mut self, dt: f32) {
        self.acc = (self.acc + dt).min(GEN);
        if self.acc >= GEN {
            self.acc = 0.0;
            self.advance();
        }
    }

    /// One generation, then the stagnation check.
    pub fn advance(&mut self) {
        let (w, h) = (self.w as i32, self.h as i32);
        let mut next = vec![0u8; self.cur.len()];
        for y in 0..h {
            let (up, down) = ((y - 1).rem_euclid(h) * w, (y + 1).rem_euclid(h) * w);
            let row = y * w;
            for x in 0..w {
                let (l, r) = ((x - 1).rem_euclid(w), (x + 1).rem_euclid(w));
                let c = &self.cur;
                let n = c[(up + l) as usize] + c[(up + x) as usize] + c[(up + r) as usize] + c[(row + l) as usize] + c[(row + r) as usize] + c[(down + l) as usize] + c[(down + x) as usize] + c[(down + r) as usize];
                let alive = c[(row + x) as usize] == 1;
                next[(row + x) as usize] = u8::from(n == 3 || (alive && n == 2));
            }
        }
        self.prev = std::mem::replace(&mut self.cur, next);
        self.generation += 1;
        let hash = board_hash(&self.cur);
        let stagnant = self.history.contains(&hash);
        self.history = [hash, self.history[0], self.history[1]];
        if stagnant || self.population() * 50 < self.cur.len() {
            self.sow();
        }
    }

    /// Fresh soup in a few patches; the rest of the board carries on.
    fn sow(&mut self) {
        self.reseeds += 1;
        for _ in 0..PATCHES {
            let (px, py) = ((self.rng.next() * self.w as f32) as u32, (self.rng.next() * self.h as f32) as u32);
            for dy in 0..PATCH.min(self.h) {
                for dx in 0..PATCH.min(self.w) {
                    let i = (((py + dy) % self.h) * self.w + (px + dx) % self.w) as usize;
                    self.cur[i] = u8::from(self.rng.next() < SOUP);
                }
            }
        }
        self.history = [board_hash(&self.cur), 0, 0];
    }

    /// `whole`: show the generation without the cross-fade (Lean's stop-motion).
    pub fn draw(&self, grid: &mut Grid, tones: &Tones, whole: bool) {
        let f = if whole { 1.0 } else { smooth(0.0, FADE, self.acc / GEN) };
        let alive = tones.fade(tones.ink, 0.5);
        let base = pack(tones.dot, 0.30, Glyph::Dot);
        // The fade has few distinct steps: pack each level once.
        let lit: Vec<[u8; 4]> = (0..=16).map(|k| k as f32 / 16.0).map(|a| pack(mix(tones.dot, alive, a), 0.30 + 0.24 * a, Glyph::Dot)).collect();
        for y in 0..grid.rows.min(self.h) {
            for x in 0..grid.cols.min(self.w) {
                let i = (y * self.w + x) as usize;
                let (p, c) = (self.prev[i], self.cur[i]);
                let cell = match (p, c) {
                    (0, 0) => base,
                    (1, 1) => lit[16],
                    (0, _) => lit[(f * 16.0).round() as usize],
                    _ => lit[((1.0 - f) * 16.0).round() as usize],
                };
                grid.set(x, y, cell);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lean_runs_at_most_one_generation_a_step() {
        let mut l = Life::new(40.0, 30.0);
        l.step_once(5.0);
        assert_eq!(l.generation, 1, "a long frame still shows one generation");
        l.step_once(GEN * 0.5);
        assert_eq!(l.generation, 1);
        l.step_once(GEN * 0.5);
        assert_eq!(l.generation, 2);
    }

    fn board(w: u32, h: u32, live: &[(u32, u32)]) -> Life {
        let mut l = Life::new(w as f32, h as f32);
        l.cur = vec![0; (w * h) as usize];
        for &(x, y) in live {
            l.cur[(y * w + x) as usize] = 1;
        }
        l.prev = l.cur.clone();
        l.history = [0; 3];
        l
    }

    #[test]
    fn the_rules_and_the_wrap() {
        // A blinker turns; a glider crossing the edge comes back on the other side.
        // (Small boards, so the few live cells do not count as a board run empty.)
        let mut b = board(8, 8, &[(3, 3), (4, 3), (5, 3)]);
        b.advance();
        assert!(b.cur[2 * 8 + 4] == 1 && b.cur[4 * 8 + 4] == 1 && b.cur[3 * 8 + 3] == 0);
        let mut g = board(12, 12, &[(10, 9), (11, 10), (9, 11), (10, 11), (11, 11)]);
        for _ in 0..8 {
            g.advance();
        }
        assert_eq!(g.population(), 5, "the glider survives the wrap");
    }

    #[test]
    fn stagnation_of_period_one_to_three_is_resown() {
        // A block (period 1) and a blinker (period 2) alone: the board is resown within a few
        // generations, not left frozen.
        for live in [vec![(5, 5), (6, 5), (5, 6), (6, 6)], vec![(10, 10), (11, 10), (12, 10)]] {
            let mut b = board(60, 60, &live);
            for _ in 0..4 {
                b.advance();
            }
            assert!(b.reseeds >= 1, "{live:?}");
        }
        // A busy soup is left alone for a while.
        let mut s = Life::new(120.0, 80.0);
        for _ in 0..20 {
            s.advance();
        }
        assert_eq!(s.reseeds, 0);
    }

    #[test]
    fn cells_fade_rather_than_blink() {
        use crate::heartbeat::Palette as Theme;
        let tones = Tones::of(Theme::Graphite);
        let mut l = Life::new(80.0, 45.0);
        let mut grid = Grid::new(480, 270, 6);
        l.step(GEN);
        let mut last = {
            l.draw(&mut grid, &tones, false);
            grid.clone()
        };
        // At 10 fps no cell's size jumps more than a fifth of the cell between frames.
        for _ in 0..40 {
            l.step(0.1);
            l.draw(&mut grid, &tones, false);
            let jump = grid.cells.iter().zip(&last.cells).map(|(a, b)| ((a[3] & 63) as i32 - (b[3] & 63) as i32).abs()).max().unwrap();
            assert!(jump <= 13, "a cell jumped {jump} sizes");
            last = grid.clone();
        }
        assert!(grid.cells.iter().all(|c| c[3] & 63 > 0));
    }
}
