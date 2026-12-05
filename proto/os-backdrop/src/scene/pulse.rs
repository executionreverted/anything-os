//! The agent's pulse: the backdrop shows what the agent is doing. Idle it is still, a faint glow
//! resting over the dock. While the agent works, soft rings of dots radiate from the dock at a
//! steady beat, in the agent's colour; while a tool runs they come quicker and brighter. The state
//! is the one the shell already sends the backdrop over its socket (ipc.rs `State`).

use super::{backdrop, mix, pack, Glyph, Grid, Tones};

/// What the agent is doing, as the pulse shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Activity {
    #[default]
    Idle,
    Working,
    Tool,
}

impl Activity {
    /// The shell's agent state (ipc.rs) as the pulse reads it.
    pub fn of(mode: crate::ipc::Mode) -> Self {
        use crate::ipc::Mode;
        match mode {
            Mode::Thinking | Mode::Listening | Mode::Reply => Activity::Working,
            Mode::Tool => Activity::Tool,
            Mode::Idle | Mode::Alert | Mode::Offline | Mode::Stage => Activity::Idle,
        }
    }

    /// Beat (s), ring speed (of the screen's height per second) and strength.
    pub fn beat(self) -> Option<(f32, f32, f32)> {
        match self {
            Activity::Idle => None,
            Activity::Working => Some((2.0, 0.26, 0.6)),
            Activity::Tool => Some((1.3, 0.34, 1.0)),
        }
    }
}

/// The rings reach this far (of the screen's height) before they are gone.
const REACH: f32 = 1.05;
/// The resting glow's radius (of the height).
const GLOW: f32 = 0.22;

/// A ring's profile across its width (phase 0..`width`): a smooth bump, 0 at both ends, 1 between.
fn bump(phase: f32, width: f32) -> f32 {
    if phase >= width {
        return 0.0;
    }
    let x = phase / width;
    16.0 * x * x * (1.0 - x) * (1.0 - x)
}

/// The fixed part of a dot's light at distance `d`: the resting glow and how much a ring there
/// keeps of its strength.
fn reach_of(d: f32, rows: f32) -> (f32, f32) {
    let rest = (1.0 - d / (rows * GLOW)).max(0.0).powi(2) * 0.3;
    let fade = (1.0 - d / (rows * REACH)).max(0.0).powf(0.8);
    (rest, fade)
}

/// The pulse; it keeps each dot's distance from the dock per grid size, so a frame is a phase and a
/// bump per dot.
#[derive(Default)]
pub struct Pulse {
    /// Cell index, distance, resting glow, ring fade, for every dot within reach.
    dots: Vec<(u32, f32, f32, f32)>,
    key: (u32, u32),
}

impl Pulse {
    /// The dock: the bottom edge's middle, a little below the screen (cells).
    pub fn source(cols: f32, rows: f32) -> (f32, f32) {
        (cols * 0.5, rows + 2.0)
    }

    /// How lit a dot at distance `d` (cells) is at time `t` (0..1): the rings, fading with distance,
    /// and the resting glow under them.
    #[cfg(test)]
    pub fn light(d: f32, t: f32, rows: f32, act: Activity) -> f32 {
        let (rest, fade) = reach_of(d, rows);
        Self::lit(d, rest, fade, t, rows, act)
    }

    fn lit(d: f32, rest: f32, fade: f32, t: f32, rows: f32, act: Activity) -> f32 {
        let Some((beat, speed, strength)) = act.beat() else { return rest };
        if fade <= 0.0 {
            return rest;
        }
        // Rings leave every `beat`; the one at distance d left d / v ago.
        let phase = (t / beat - d / (rows * speed * beat)).rem_euclid(1.0);
        rest.max(bump(phase, 0.4) * fade * strength)
    }

    pub fn draw(&mut self, grid: &mut Grid, t: f32, tones: &Tones, act: Activity) {
        backdrop(grid, t, tones, tones.dot, 0.0);
        let (cols, rows) = (grid.cols as f32, grid.rows as f32);
        if self.key != (grid.cols, grid.rows) {
            self.key = (grid.cols, grid.rows);
            let (sx, sy) = Self::source(cols, rows);
            self.dots = (0..grid.rows * grid.cols)
                .filter_map(|i| {
                    let d = ((i % grid.cols) as f32 - sx).hypot((i / grid.cols) as f32 - sy);
                    let (rest, fade) = reach_of(d, rows);
                    (rest > 0.0 || fade > 0.0).then_some((i, d, rest, fade))
                })
                .collect();
        }
        let lit: Vec<[u8; 4]> = (0..=24).map(|k| k as f32 / 24.0).map(|a| pack(mix(tones.dot, tones.agent, a), 0.30 + 0.34 * a, Glyph::Dot)).collect();
        let idle = act.beat().is_none();
        for &(i, d, rest, fade) in &self.dots {
            if idle && rest <= 0.0 {
                continue;
            }
            let a = Self::lit(d, rest, fade, t, rows, act);
            if a > 0.02 {
                grid.cells[i as usize] = lit[(a.min(1.0) * 24.0).round() as usize];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heartbeat::Palette as Theme;

    #[test]
    fn idle_is_still_and_work_pulses() {
        let tones = Tones::of(Theme::Graphite);
        let (mut a, mut b) = (Grid::new(960, 540, 6), Grid::new(960, 540, 6));
        Pulse::default().draw(&mut a, 1.0, &tones, Activity::Idle);
        Pulse::default().draw(&mut b, 7.3, &tones, Activity::Idle);
        assert_eq!(a, b, "idle does not move");
        Pulse::default().draw(&mut b, 1.0, &tones, Activity::Working);
        assert_ne!(a, b, "work shows rings");
        // A tool's rings are brighter than thinking's.
        let peak = |act| (0..200).map(|i| Pulse::light(40.0, i as f32 * 0.05, 90.0, act)).fold(0.0, f32::max);
        assert!(peak(Activity::Tool) > peak(Activity::Working) * 1.4);
        // Soft: at 15 fps no dot's light jumps more than a third between frames.
        for d in [5.0, 30.0, 70.0] {
            for i in 0..300 {
                let t = i as f32 / 15.0;
                let j = (Pulse::light(d, t + 1.0 / 15.0, 90.0, Activity::Tool) - Pulse::light(d, t, 90.0, Activity::Tool)).abs();
                assert!(j < 0.45, "{d} {t}: {j}");
            }
        }
    }

    #[test]
    fn the_shells_states_map() {
        use crate::ipc::Mode;
        assert_eq!(Activity::of(Mode::Thinking), Activity::Working);
        assert_eq!(Activity::of(Mode::Tool), Activity::Tool);
        assert_eq!(Activity::of(Mode::Idle), Activity::Idle);
        assert_eq!(Activity::of(Mode::Offline), Activity::Idle);
    }
}
