//! The backdrop's dot modes beside the heartbeat field: a flowing dithered gradient and small
//! scenes (aquarium, jellyfish, a blob, the dotOS mark, a penguin, a turning object, a star field,
//! constellations, an oscilloscope, Life, a contour map, a wave surface, a clock and the agent's
//! pulse), all drawn into
//! one fixed grid of cells. The grid's pitch is whole device px and every threshold is fixed in grid
//! space, so nothing shimmers: a still scene gives the same cells in every frame. An unturned grid
//! is anchored at the screen's top left on whole device px; a turned one (the Rose print) is centred.
//!
//! A scene writes cells; field.wgsl (`scene_dot`) and still.rs (`scene_px`) draw them as dots (in the
//! grid's `Shape`) or line glyphs over the desk, or over the mode's own ground (a named palette's
//! paper, the jellyfish's night water), under the crop marks and the edge light, which keep working.
//! Settings (settings.json, re-read on change): `backdrop_mode`, `backdrop_motion` (0..100; 0 holds
//! still), `backdrop_palette` (theme | ocean | rose | sunset, the gradient's inks and print) and
//! `backdrop_tone` (auto | light | dark: every mode prints on a white or a black ground; auto
//! follows the theme, theme.rs resolves it).
//!
//! Full animates at `Mode::fps` (at most 30). Lean (a CPU rasteriser) animates as stop-motion at
//! `Mode::lean_fps` (1-2 fps): each frame a larger, slower step, and the scenes keep their ground
//! still there (`Engine::lean`), so a frame changes few cells and render.rs redraws only those. The
//! still tier, turbo and reduce motion draw one frame of the scene (`Engine::still`).

mod aquarium;
mod blob;
mod clock;
mod compose;
mod gradient;
mod jelly;
mod life;
mod mark;
pub mod pulse;
pub mod scope;
mod sky;
mod spin;
mod topo;
mod wave;

use os_fx::color::{hex, oklab, srgb, Palette};

/// Scene cell pitch in logical px (whole device px after scaling).
pub const PITCH: f32 = 6.0;
/// The open ring's outer radius and stroke, in cells: at size 0, and added at size 1 (field.wgsl
/// `RING_R`, `RING_W`).
pub const RING_R: [f32; 2] = [0.30, 0.19];
pub const RING_W: [f32; 2] = [0.05, 0.27];
/// The scene time of the one frame Lean, turbo and reduce motion show.
pub const STILL_T: f32 = 9.0;
/// Longest simulation step: a pause (cover, lock) resumes without a jump.
const MAX_DT: f32 = 0.1;
/// Lean: the most scene time one frame may cover (in `MAX_DT` steps), and how fast its scene time
/// runs against Full's: slower, so each stop-motion step stays a small move.
const LEAN_MAX_DT: f32 = 1.5;
pub const LEAN_PACE: f32 = 0.7;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    /// The light field (params.rs), today's backdrop.
    #[default]
    Heartbeat,
    Gradient,
    Aquarium,
    Jellyfish,
    Blob,
    Logo,
    Penguin,
    Spin,
    Stars,
    Constellations,
    Oscilloscope,
    Life,
    Topography,
    Wave,
    Clock,
    Agent,
}

impl Mode {
    pub const ALL: [Mode; 16] = [
        Mode::Heartbeat,
        Mode::Gradient,
        Mode::Aquarium,
        Mode::Jellyfish,
        Mode::Blob,
        Mode::Logo,
        Mode::Penguin,
        Mode::Spin,
        Mode::Stars,
        Mode::Constellations,
        Mode::Oscilloscope,
        Mode::Life,
        Mode::Topography,
        Mode::Wave,
        Mode::Clock,
        Mode::Agent,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Mode::Heartbeat => "heartbeat",
            Mode::Gradient => "gradient",
            Mode::Aquarium => "aquarium",
            Mode::Jellyfish => "jellyfish",
            Mode::Blob => "blob",
            Mode::Logo => "logo",
            Mode::Penguin => "penguin",
            Mode::Spin => "spin",
            Mode::Stars => "stars",
            Mode::Constellations => "constellations",
            Mode::Oscilloscope => "oscilloscope",
            Mode::Life => "life",
            Mode::Topography => "topography",
            Mode::Wave => "wave",
            Mode::Clock => "clock",
            Mode::Agent => "agent",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == s.trim().to_ascii_lowercase())
    }

    /// The frame rate this mode animates at on Full: the gentle ones slower, the turning object at
    /// the cap.
    pub fn fps(self) -> f32 {
        match self {
            Mode::Heartbeat => 0.0,
            Mode::Topography => 6.0,
            Mode::Gradient | Mode::Logo | Mode::Penguin | Mode::Stars | Mode::Constellations | Mode::Life | Mode::Clock => 10.0,
            Mode::Wave => 12.0,
            Mode::Blob | Mode::Aquarium | Mode::Jellyfish | Mode::Agent => 15.0,
            Mode::Oscilloscope => 20.0,
            Mode::Spin => 30.0,
        }
    }

    /// The frame rate this mode animates at on Lean (llvmpipe): stop-motion, about one frame a
    /// second; the turning object and the oscilloscope, whose frames say little alone, at two.
    pub fn lean_fps(self) -> f32 {
        match self {
            Mode::Heartbeat => 0.0,
            Mode::Spin | Mode::Oscilloscope => 2.0,
            _ => 1.0,
        }
    }

    /// The scene time of the one still frame: the gradient's rest frame is its card and the
    /// jellyfish's is their composed layout (time 0); the other scenes are run a while first so they
    /// are under way.
    pub fn still_t(self) -> f32 {
        if matches!(self, Mode::Gradient | Mode::Jellyfish) { 0.0 } else { STILL_T }
    }
}

/// The gradient's inks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Inks {
    /// The colour theme's own: desk to ink.
    #[default]
    Theme,
    Ocean,
    Rose,
    Sunset,
}

impl Inks {
    pub const ALL: [Inks; 4] = [Inks::Theme, Inks::Ocean, Inks::Rose, Inks::Sunset];

    pub fn key(self) -> &'static str {
        match self {
            Inks::Theme => "theme",
            Inks::Ocean => "ocean",
            Inks::Rose => "rose",
            Inks::Sunset => "sunset",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == s.trim().to_ascii_lowercase())
    }

    /// A named palette's stops, paper first.
    pub fn stops(self) -> Option<[u32; 5]> {
        use os_fx::color::named;
        match self {
            Inks::Theme => None,
            Inks::Ocean => Some(named::OCEAN),
            Inks::Rose => Some(named::ROSE),
            Inks::Sunset => Some(named::SUNSET),
        }
    }
}

/// The backdrop's tone: every mode on a white ground or a black one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tone {
    /// The theme's: light on paper, dark on graphite and signal.
    #[default]
    Auto,
    Light,
    Dark,
}

impl Tone {
    pub const ALL: [Tone; 3] = [Tone::Auto, Tone::Light, Tone::Dark];

    pub fn key(self) -> &'static str {
        match self {
            Tone::Auto => "auto",
            Tone::Light => "light",
            Tone::Dark => "dark",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == s.trim().to_ascii_lowercase())
    }

    /// The palette the backdrop draws with under colour theme `theme`: the theme's own on auto,
    /// paper for light, and for dark the theme's own dark palette (graphite under paper).
    pub fn apply(self, theme: crate::heartbeat::Palette) -> crate::heartbeat::Palette {
        use crate::heartbeat::Palette as P;
        match (self, theme) {
            (Tone::Auto, t) => t,
            (Tone::Light, _) => P::Paper,
            (Tone::Dark, P::Paper) => P::Graphite,
            (Tone::Dark, t) => t,
        }
    }
}

/// The light tone's ground: the paper theme's raised sheet (os-ui style.rs `raised`), a step whiter
/// than its desk, which becomes the unlit dot.
pub const LIGHT_GROUND: u32 = 0xF7F6F2;
/// The dark tone's ground: the paper theme's ink halfway to the shadow's black (style.rs `ink`
/// #151513, `shadow` #000000), a step blacker than the dark desks, which become the unlit dot.
pub const DARK_GROUND: u32 = 0x0B0B0A;

/// The settings.json keys this module reads, and their defaults.
pub const MODE_KEY: &str = "backdrop_mode";
pub const MOTION_KEY: &str = "backdrop_motion";
pub const INKS_KEY: &str = "backdrop_palette";
pub const TONE_KEY: &str = "backdrop_tone";
pub const MOTION_DEFAULT: f32 = 50.0;

/// What settings.json asks of the backdrop's mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setting {
    pub mode: Mode,
    /// 0..1 (the setting's 0..100): speed and amplitude; 0 holds still.
    pub motion: f32,
    pub inks: Inks,
    pub tone: Tone,
}

impl Default for Setting {
    fn default() -> Self {
        Self { mode: Mode::Heartbeat, motion: MOTION_DEFAULT / 100.0, inks: Inks::Theme, tone: Tone::Auto }
    }
}

impl Setting {
    pub fn from_settings(v: &serde_json::Value) -> Self {
        let mode = v.get(MODE_KEY).and_then(|m| m.as_str()).and_then(Mode::parse).unwrap_or_default();
        let motion = v.get(MOTION_KEY).and_then(|m| m.as_f64()).map_or(MOTION_DEFAULT, |m| m as f32).clamp(0.0, 100.0) / 100.0;
        let inks = v.get(INKS_KEY).and_then(|m| m.as_str()).and_then(Inks::parse).unwrap_or_default();
        let tone = v.get(TONE_KEY).and_then(|m| m.as_str()).and_then(Tone::parse).unwrap_or_default();
        Self { mode, motion, inks, tone }
    }
}

/// The backdrop's palette (the theme's, through the tone: `Tone::apply`) as the scenes need it: the
/// ground they print on, the unlit grid dot, ink, agent (os-ui style tokens, as heartbeat.rs
/// `Palette::hex`). The ground is a step outside the theme's desk, toward white on paper
/// (`LIGHT_GROUND`) and toward black in the dark (`DARK_GROUND`); the desk itself becomes the unlit
/// dot, so the faint grid keeps the theme's own step of contrast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tones {
    /// The ground (every fade goes toward it).
    pub desk: [f32; 3],
    pub dot: [f32; 3],
    pub ink: [f32; 3],
    pub agent: [f32; 3],
    /// The light tone.
    pub paper: bool,
}

impl Tones {
    pub fn of(p: crate::heartbeat::Palette) -> Self {
        let [desk, _, ink, agent] = p.hex().map(hex);
        let paper = p == crate::heartbeat::Palette::Paper;
        let ground = hex(if paper { LIGHT_GROUND } else { DARK_GROUND });
        Self { desk: ground, dot: desk, ink, agent, paper }
    }

    /// A scene colour made calm for this theme: in the dark themes its lightness is held to a soft
    /// 0.62..0.80 and its chroma to 0.11; on paper it is printed darker (0.40..0.55) so it reads as ink.
    pub fn tint(&self, c: u32) -> [f32; 3] {
        let [l, a, b] = oklab(hex(c));
        let chroma = (a * a + b * b).sqrt();
        let k = if chroma > 0.11 { 0.11 / chroma } else { 1.0 };
        let l = if self.paper { l.clamp(0.40, 0.55) } else { l.clamp(0.62, 0.80) };
        srgb([l, a * k, b * k])
    }

    /// `c` moved `k` of the way toward the desk.
    pub fn fade(&self, c: [f32; 3], k: f32) -> [f32; 3] {
        [0, 1, 2].map(|i| c[i] + (self.desk[i] - c[i]) * k.clamp(0.0, 1.0))
    }

    /// The gradient's palette: the theme's desk to its ink, or a named one. On the light theme a
    /// named palette prints as on its card, on its own paper (`ground`); in the dark themes it is
    /// reversed and its paper stop is the desk, so the desk stays dark.
    pub fn inks(&self, inks: Inks) -> Palette {
        match inks.stops() {
            Some(stops) if self.paper => Palette::from_hex(&stops),
            Some(mut stops) => {
                stops.reverse();
                let mut p = Palette::from_hex(&stops);
                p.stops[0] = oklab(self.desk);
                p
            }
            None => {
                let to = |c: [f32; 3]| oklab(c);
                let (d, i) = (to(self.desk), to(self.ink));
                let mix = |k: f32| [d[0] + (i[0] - d[0]) * k, d[1] + (i[1] - d[1]) * k, d[2] + (i[2] - d[2]) * k];
                Palette { stops: vec![d, to(self.dot), mix(0.3), mix(0.55), mix(0.8)] }
            }
        }
    }

    /// What the gradient prints on: a named palette's own paper in the light tone, else the ground.
    pub fn ground(&self, inks: Inks) -> [f32; 3] {
        inks.stops().filter(|_| self.paper).map_or(self.desk, |s| hex(s[0]))
    }
}

/// What a cell draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    /// A round dot (a square in the gradient).
    Dot,
    /// A fine line through the cell: `|`, `/`, `\`.
    Bar,
    Slash,
    Backslash,
}

/// How the grid draws its dot cells (field.wgsl `scene_dot`). The size byte is the dot's diameter
/// (round), side (square), the ring's weight (ring: outer radius and stroke grow with it, `RING_R`,
/// `RING_W`) or the diamond's radius (diamond: up to the whole pitch, so neighbours meet at 0.5 and
/// leave paper holes above).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Shape {
    #[default]
    Round,
    Square,
    Ring,
    Diamond,
}

impl Shape {
    /// The shader's code for the shape (`u.scene.z`).
    pub fn index(self) -> f32 {
        match self {
            Shape::Round => 0.0,
            Shape::Square => 1.0,
            Shape::Ring => 2.0,
            Shape::Diamond => 3.0,
        }
    }
}

/// The grid of cells a scene writes: colour (sRGB 8-bit) and a fourth byte packing the glyph (top
/// two bits) and its size (0..63, of the cell).
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub cols: u32,
    pub rows: u32,
    /// Device px per cell.
    pub pitch: u32,
    pub cells: Vec<[u8; 4]>,
    pub shape: Shape,
    /// The grid's turn (radians, clockwise on screen); 0 anchors it at the top left.
    pub angle: f32,
    /// The mode's own ground under its cells (sRGB 0..1); None: the desk.
    pub ground: Option<[f32; 3]>,
    /// The device size the grid covers.
    pub screen: (u32, u32),
}

pub fn pack(rgb: [f32; 3], size: f32, glyph: Glyph) -> [u8; 4] {
    let g = match glyph {
        Glyph::Dot => 0u8,
        Glyph::Bar => 1,
        Glyph::Slash => 2,
        Glyph::Backslash => 3,
    };
    let s = (size.clamp(0.0, 1.0) * 63.0).round() as u8;
    let c = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    [c[0], c[1], c[2], g << 6 | s]
}

/// The size (0..1) and glyph of a packed cell.
pub fn unpack(cell: [u8; 4]) -> (f32, Glyph) {
    let glyph = match cell[3] >> 6 {
        0 => Glyph::Dot,
        1 => Glyph::Bar,
        2 => Glyph::Slash,
        _ => Glyph::Backslash,
    };
    ((cell[3] & 63) as f32 / 63.0, glyph)
}

impl Grid {
    pub fn new(w: u32, h: u32, pitch: u32) -> Self {
        Self::turned(w, h, pitch, 0.0)
    }

    /// A grid turned by `angle` about the screen's centre, large enough to cover the whole screen.
    pub fn turned(w: u32, h: u32, pitch: u32, angle: f32) -> Self {
        let pitch = pitch.max(3);
        let (cols, rows) = if angle == 0.0 {
            (w.div_ceil(pitch).max(1), h.div_ceil(pitch).max(1))
        } else {
            let (c, s) = (angle.cos().abs(), angle.sin().abs());
            let (bw, bh) = (w as f32 * c + h as f32 * s, w as f32 * s + h as f32 * c);
            ((bw / pitch as f32).ceil() as u32 + 2, (bh / pitch as f32).ceil() as u32 + 2)
        };
        Self { cols, rows, pitch, cells: vec![[0; 4]; (cols * rows) as usize], shape: Shape::Round, angle, ground: None, screen: (w, h) }
    }

    /// A device pixel position in grid space (px; cell (i, j) spans i·pitch..(i + 1)·pitch).
    pub fn to_grid(&self, x: f32, y: f32) -> (f32, f32) {
        if self.angle == 0.0 {
            return (x, y);
        }
        let (dx, dy) = (x - self.screen.0 as f32 * 0.5, y - self.screen.1 as f32 * 0.5);
        let (c, s) = (self.angle.cos(), self.angle.sin());
        let p = self.pitch as f32;
        (c * dx + s * dy + self.cols as f32 * p * 0.5, c * dy - s * dx + self.rows as f32 * p * 0.5)
    }

    /// The device position of cell (x, y)'s centre (`to_grid` inverted).
    pub fn centre(&self, x: f32, y: f32) -> (f32, f32) {
        let p = self.pitch as f32;
        let (qx, qy) = ((x + 0.5) * p, (y + 0.5) * p);
        if self.angle == 0.0 {
            return (qx, qy);
        }
        let (gx, gy) = (qx - self.cols as f32 * p * 0.5, qy - self.rows as f32 * p * 0.5);
        let (c, s) = (self.angle.cos(), self.angle.sin());
        (c * gx - s * gy + self.screen.0 as f32 * 0.5, s * gx + c * gy + self.screen.1 as f32 * 0.5)
    }

    /// Writes a cell if it lies on the grid and is at least as large as what is there.
    pub fn put(&mut self, x: i32, y: i32, rgb: [f32; 3], size: f32, glyph: Glyph) {
        if x < 0 || y < 0 || x >= self.cols as i32 || y >= self.rows as i32 {
            return;
        }
        let i = (y as u32 * self.cols + x as u32) as usize;
        let new = pack(rgb, size, glyph);
        if (new[3] & 63) >= (self.cells[i][3] & 63) || glyph != Glyph::Dot {
            self.cells[i] = new;
        }
    }

    /// Overwrites a cell (backgrounds).
    pub fn set(&mut self, x: u32, y: u32, cell: [u8; 4]) {
        let i = (y * self.cols + x) as usize;
        self.cells[i] = cell;
    }

    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        self.cells[(y * self.cols + x) as usize]
    }
}

/// A small, fixed-seed generator (xorshift32): scenes are the same on every run.
#[derive(Clone, Debug)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    pub fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next()
    }
}

/// Value noise on a fixed lattice (smooth, 0..1).
pub fn noise(x: f32, y: f32) -> f32 {
    fn hash(x: f32, y: f32) -> f32 {
        let h = (x as i32 as u32).wrapping_mul(0x27d4_eb2d) ^ (y as i32 as u32).wrapping_mul(0x1656_67b1);
        let h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
        let h = h ^ (h >> 13);
        (h & 0xffff) as f32 / 65535.0
    }
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (ux, uy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let a = hash(ix, iy);
    let b = hash(ix + 1.0, iy);
    let c = hash(ix, iy + 1.0);
    let d = hash(ix + 1.0, iy + 1.0);
    a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy
}

/// A fixed hash of a cell in some frame (0..1).
pub fn hash(x: i32, y: i32, s: u32) -> f32 {
    let h = (x as u32).wrapping_mul(0x27d4_eb2d) ^ (y as u32).wrapping_mul(0x1656_67b1) ^ s.wrapping_mul(0x9e37_79b9);
    let h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
    ((h ^ (h >> 13)) & 0xffff) as f32 / 65535.0
}

/// `a` moved `k` of the way to `b`.
pub fn mix(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k.clamp(0.0, 1.0))
}

pub fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One scene's state; each steps in grid units (cells) and seconds.
enum State {
    None,
    Gradient(gradient::Gradient),
    Aquarium(aquarium::Aquarium),
    Jelly(jelly::Jellies),
    Blob(blob::Blob),
    Mark(mark::Mark),
    Spin(spin::Spin),
    Stars(sky::Stars),
    Constellations(sky::Constellations),
    Scope(scope::Scope),
    Life(life::Life),
    Topo(topo::Topo),
    Wave(wave::Wave),
    Clock(clock::Clock),
    Pulse(pulse::Pulse),
}

/// A fixed wall time for tests (the clock reads it in place of the system's).
#[cfg(test)]
pub const TEST_WALL: f64 = 1_800_000_030.0;

/// The scene engine: owns the grid and the scene, steps and draws it.
pub struct Engine {
    pub setting: Setting,
    pub tones: Tones,
    grid: Grid,
    state: State,
    /// Scene clock: advanced by the wall clock times the motion setting.
    clock: f32,
    last: Option<f32>,
    /// Device size and px per logical px.
    size: (u32, u32),
    scale: f32,
    /// The agent's activity (the pulse; kept across rebuilds).
    agent: pulse::Activity,
    /// Wall time in place of the system's (tests), for the clock.
    pub wall: Option<f64>,
    /// The minute the clock last drew, so a held clock is redrawn when it turns.
    drawn_minute: Option<i64>,
    /// The oscilloscope's tap on the output, while it moves on screen.
    tap: Option<crate::audio::Tap>,
    /// Lean: stop-motion at `Mode::lean_fps`, the ground held still (`Engine` doc in the module).
    pub lean: bool,
}

impl Engine {
    pub fn new(setting: Setting, tones: Tones) -> Self {
        #[cfg(test)]
        let wall = Some(TEST_WALL);
        #[cfg(not(test))]
        let wall = None;
        let mut e = Self {
            setting,
            tones,
            grid: Grid::new(1, 1, 6),
            state: State::None,
            clock: 0.0,
            last: None,
            size: (1920, 1080),
            scale: 1.0,
            agent: pulse::Activity::Idle,
            wall,
            drawn_minute: None,
            tap: None,
            lean: false,
        };
        e.rebuild();
        e
    }

    /// Device px per cell for a scale.
    pub fn pitch(scale: f32) -> u32 {
        (PITCH * scale).round().max(3.0) as u32
    }

    pub fn resize(&mut self, w: u32, h: u32, scale: f32) {
        if (w, h, scale) != (self.size.0, self.size.1, self.scale) {
            self.size = (w.max(1), h.max(1));
            self.scale = scale;
            self.rebuild();
        }
    }

    pub fn set(&mut self, setting: Setting, tones: Tones) {
        let rebuild = setting.mode != self.setting.mode || tones != self.tones || setting.inks != self.setting.inks;
        self.setting = setting;
        self.tones = tones;
        if rebuild {
            self.rebuild();
        }
    }

    /// Device px per cell for a pitch in logical px.
    pub fn pitch_of(logical: f32, scale: f32) -> u32 {
        (logical * scale).round().max(3.0) as u32
    }

    fn rebuild(&mut self) {
        let (w, h) = self.size;
        let print = gradient::Print::of(self.setting.inks);
        self.grid = match self.setting.mode {
            Mode::Gradient => {
                let mut g = Grid::turned(w, h, Self::pitch_of(print.pitch, self.scale), print.angle);
                g.shape = print.shape;
                g.ground = Some(self.tones.ground(self.setting.inks));
                g
            }
            Mode::Jellyfish => {
                let mut g = Grid::new(w, h, Self::pitch_of(jelly::PITCH, self.scale));
                g.shape = Shape::Square;
                g.ground = Some(jelly::Water::of(self.tones.paper).ground);
                g
            }
            _ => {
                let mut g = Grid::new(w, h, Self::pitch(self.scale));
                g.ground = Some(self.tones.desk);
                g
            }
        };
        let (c, r) = (self.grid.cols as f32, self.grid.rows as f32);
        self.state = match self.setting.mode {
            Mode::Heartbeat => State::None,
            Mode::Gradient => State::Gradient(gradient::Gradient::new(print, &self.tones, self.setting.inks)),
            Mode::Aquarium => State::Aquarium(aquarium::Aquarium::new(c, r)),
            Mode::Jellyfish => State::Jelly(jelly::Jellies::new(c, r, self.tones.paper)),
            Mode::Blob => State::Blob(blob::Blob::new(c, r)),
            Mode::Logo => State::Mark(mark::Mark::new(mark::Kind::Logo)),
            Mode::Penguin => State::Mark(mark::Mark::new(mark::Kind::Penguin)),
            Mode::Spin => State::Spin(spin::Spin::new()),
            Mode::Stars => State::Stars(sky::Stars::new(c, r)),
            Mode::Constellations => State::Constellations(sky::Constellations::new(c, r)),
            Mode::Oscilloscope => State::Scope(scope::Scope),
            Mode::Life => State::Life(life::Life::new(c, r)),
            Mode::Topography => State::Topo(topo::Topo::new()),
            Mode::Wave => State::Wave(wave::Wave),
            Mode::Clock => State::Clock(clock::Clock),
            Mode::Agent => State::Pulse(pulse::Pulse::default()),
        };
        self.clock = 0.0;
        self.last = None;
    }

    /// The mode draws cells (not the light field).
    pub fn on(&self) -> bool {
        !matches!(self.state, State::None)
    }

    /// Frames per second wanted while it moves (on Lean its stop-motion rate); 0 when it holds
    /// still (the agent's pulse while the agent is idle, too).
    pub fn fps(&self) -> f32 {
        let idle = self.setting.mode == Mode::Agent && self.agent == pulse::Activity::Idle;
        if self.setting.motion <= 0.0 || idle {
            0.0
        } else if self.lean {
            self.setting.mode.lean_fps()
        } else {
            self.setting.mode.fps()
        }
    }

    /// The agent's activity changed: true when the pulse shows it (its cells and rate are owed).
    pub fn set_agent(&mut self, act: pulse::Activity) -> bool {
        let changed = act != self.agent;
        self.agent = act;
        changed && self.setting.mode == Mode::Agent
    }

    /// The oscilloscope listens to the output only while `on` (it moves on screen).
    pub fn listen(&mut self, on: bool) {
        let on = on && self.setting.mode == Mode::Oscilloscope;
        if on && self.tap.is_none() {
            self.tap = crate::audio::Tap::start();
        } else if !on {
            self.tap = None;
        }
    }

    fn wall_now(&self) -> f64 {
        self.wall.unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()))
    }

    /// A held clock shows a minute that has gone: draw it again.
    pub fn stale(&self) -> bool {
        self.setting.mode == Mode::Clock && self.drawn_minute != Some((self.wall_now() / 60.0).floor() as i64)
    }

    /// How long until a held clock must be drawn again (the next minute), for the loop's timer.
    pub fn refresh_in(&self) -> Option<std::time::Duration> {
        (self.setting.mode == Mode::Clock).then(|| std::time::Duration::from_secs_f64(60.0 - self.wall_now().rem_euclid(60.0) + 0.05))
    }

    /// Steps the scene to wall time `t` (scene time runs at the motion setting) and draws it.
    pub fn frame(&mut self, t: f32) -> &Grid {
        let max = if self.lean { LEAN_MAX_DT } else { MAX_DT };
        let dt = self.last.map_or(0.0, |l| (t - l).clamp(0.0, max));
        self.last = Some(t);
        let speed = (0.25 + 1.5 * self.setting.motion) * if self.lean { LEAN_PACE } else { 1.0 };
        // A Lean frame covers a second or so: stepped in Full's small steps, so the simulations
        // (steering, the jellies' strokes) behave the same.
        if self.lean && matches!(self.state, State::Life(_)) {
            // Lean shows Life one generation a frame: a second one would pass unseen.
            self.step(dt * speed);
        } else {
            let mut left = dt;
            while left > 0.0 {
                let d = left.min(MAX_DT);
                self.step(d * speed);
                left -= d;
            }
        }
        self.draw();
        &self.grid
    }

    /// The uniforms the shaders draw the cells with: `scene` (pitch, on, shape, angle) and `ground`
    /// (params.rs `Uniforms`); zeros when the light field shows.
    pub fn uniforms(&self) -> ([f32; 4], [f32; 4]) {
        if !self.on() {
            return ([0.0; 4], [0.0; 4]);
        }
        let g = &self.grid;
        let ground = g.ground.map_or([0.0; 4], |c| [c[0], c[1], c[2], 1.0]);
        ([g.pitch as f32, 1.0, g.shape.index(), g.angle], ground)
    }

    /// The one frame shown when the scene does not move: the scene run to its still time
    /// (`Mode::still_t`) in fixed steps.
    pub fn still(&mut self) -> &Grid {
        self.rebuild();
        let step = 1.0 / 15.0;
        let n = (self.setting.mode.still_t() / step).round() as u32;
        for _ in 0..n {
            self.step(step);
        }
        self.draw();
        &self.grid
    }

    fn step(&mut self, dt: f32) {
        self.clock += dt;
        let (c, r) = (self.grid.cols as f32, self.grid.rows as f32);
        match &mut self.state {
            State::Aquarium(a) => a.step(dt, c, r),
            State::Jelly(j) => j.step(dt, c, r),
            State::Life(l) if self.lean => l.step_once(dt),
            State::Life(l) => l.step(dt),
            _ => {}
        }
    }

    fn draw(&mut self) {
        let (t, tones, amp) = (self.clock, self.tones, 0.5 + self.setting.motion);
        // The light drifting through the water touches every cell: Lean holds it still.
        let light = if self.lean { self.setting.mode.still_t() } else { t };
        match &mut self.state {
            State::None => {}
            State::Gradient(g) => g.draw(&mut self.grid, t, amp),
            State::Jelly(j) => j.draw(&mut self.grid, t, light, self.lean),
            State::Aquarium(a) => a.draw(&mut self.grid, t, light, &tones),
            State::Blob(b) => b.draw(&mut self.grid, t, &tones, self.lean),
            State::Mark(m) => m.draw(&mut self.grid, t, &tones),
            State::Spin(s) => s.draw(&mut self.grid, t, &tones),
            State::Stars(s) => s.draw(&mut self.grid, t, &tones),
            State::Constellations(s) => s.draw(&mut self.grid, t, &tones),
            State::Scope(s) => {
                let sound = self.tap.as_ref().and_then(|tap| tap.sound());
                s.draw(&mut self.grid, t, &tones, sound.as_ref());
            }
            // Lean shows each generation whole: a cross-fade sampled once a second only flickers.
            State::Life(l) => l.draw(&mut self.grid, &tones, self.lean),
            State::Topo(m) => m.draw(&mut self.grid, t, &tones),
            State::Wave(w) => w.draw(&mut self.grid, t, &tones),
            State::Clock(c) => {
                let wall = self.wall.unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()));
                c.draw(&mut self.grid, wall, &tones);
                self.drawn_minute = Some((wall / 60.0).floor() as i64);
            }
            State::Pulse(p) => p.draw(&mut self.grid, t, &tones, self.agent, self.lean),
        }
    }

    pub fn grid(&self) -> &Grid {
        &self.grid
    }
}

/// Whether a dot mode moves: on Full and Lean (`drawn`: wgpu draws frames; the still tier does not),
/// never in turbo or with reduce motion, and not at motion 0 (`fps` 0). Everything else shows
/// `Engine::still`.
pub fn animates(drawn: bool, turbo: bool, reduce: bool, on: bool, fps: f32) -> bool {
    drawn && !turbo && !reduce && on && fps > 0.0
}

/// The background shared by the scenes: the theme's unlit dot on every cell, its brightness moved a
/// little by slow noise (light through water), fixed in grid space.
pub fn backdrop(grid: &mut Grid, t: f32, tones: &Tones, glow: [f32; 3], amount: f32) {
    let base = pack(tones.dot, 0.30, Glyph::Dot);
    if amount <= 0.0 {
        grid.cells.fill(base);
        return;
    }
    // The noise is smooth over many cells: it is evaluated on a lattice of every third cell and
    // interpolated in between, which keeps a frame cheap.
    const S: u32 = 3;
    let lw = grid.cols / S + 2;
    let lattice: Vec<f32> = (0..grid.rows / S + 2)
        .flat_map(|j| (0..lw).map(move |i| ((i * S) as f32, (j * S) as f32)))
        .map(|(x, y)| noise(x * 0.045 + t * 0.03, y * 0.06 - t * 0.02) * 0.65 + noise(x * 0.11 - t * 0.05, y * 0.09) * 0.35)
        .collect();
    for y in 0..grid.rows {
        let (j, fy) = ((y / S) as usize, (y % S) as f32 / S as f32);
        let (r0, r1) = (&lattice[j * lw as usize..], &lattice[(j + 1) * lw as usize..]);
        for x in 0..grid.cols {
            let (i, fx) = ((x / S) as usize, (x % S) as f32 / S as f32);
            let top = r0[i] + (r0[i + 1] - r0[i]) * fx;
            let n = top + (r1[i] + (r1[i + 1] - r1[i]) * fx - top) * fy;
            let k = smooth(0.55, 0.85, n) * amount;
            if k <= 0.02 {
                grid.set(x, y, base);
            } else {
                let c = [0, 1, 2].map(|i| tones.dot[i] + (glow[i] - tones.dot[i]) * k);
                grid.set(x, y, pack(c, 0.30 + 0.12 * k, Glyph::Dot));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heartbeat::Palette as Theme;

    fn engine(mode: Mode) -> Engine {
        let mut e = Engine::new(Setting { mode, motion: 0.5, inks: Inks::Theme, tone: Tone::Auto }, Tones::of(Theme::Graphite));
        e.resize(960, 540, 1.0);
        e
    }

    #[test]
    fn settings_round_trip() {
        for mode in Mode::ALL {
            for inks in Inks::ALL {
                let v = serde_json::json!({ MODE_KEY: mode.key(), MOTION_KEY: 30, INKS_KEY: inks.key() });
                let s = Setting::from_settings(&v);
                assert_eq!((s.mode, s.inks), (mode, inks));
                assert!((s.motion - 0.3).abs() < 1e-6);
            }
        }
        for tone in Tone::ALL {
            assert_eq!(Setting::from_settings(&serde_json::json!({ TONE_KEY: tone.key() })).tone, tone);
            assert_eq!(Tone::parse(&format!(" {} ", tone.key().to_uppercase())), Some(tone));
        }
        let d = Setting::from_settings(&serde_json::json!({ MODE_KEY: "lava", MOTION_KEY: 400, TONE_KEY: "sepia" }));
        assert_eq!((d.mode, d.motion, d.inks, d.tone), (Mode::Heartbeat, 1.0, Inks::Theme, Tone::Auto));
        assert_eq!(Setting::from_settings(&serde_json::Value::Null), Setting::default());
    }

    #[test]
    fn rates_stay_under_the_cap() {
        for m in Mode::ALL {
            assert!(m.fps() <= 30.0, "{m:?}");
        }
        assert!(Mode::Gradient.fps() <= 15.0 && Mode::Logo.fps() <= 15.0);
        let held = Engine::new(Setting { mode: Mode::Spin, motion: 0.0, inks: Inks::Theme, tone: Tone::Auto }, Tones::of(Theme::Paper));
        assert_eq!(held.fps(), 0.0, "motion 0 holds still");
    }

    #[test]
    fn every_scene_draws_on_the_whole_grid_and_is_deterministic() {
        for m in Mode::ALL.into_iter().filter(|m| *m != Mode::Heartbeat) {
            let mut a = engine(m);
            let mut b = engine(m);
            for i in 0..30 {
                let t = i as f32 / 15.0;
                assert_eq!(a.frame(t), b.frame(t), "{m:?} frame {i}");
            }
            let g = a.grid();
            let want = if m == Mode::Jellyfish { (80, 45, 12) } else { (160, 90, 6) };
            assert_eq!((g.cols, g.rows, g.pitch), want, "{m:?}");
            assert!(g.cells.iter().all(|c| c[3] & 63 > 0), "{m:?}: every cell carries a dot");
            assert_eq!(a.still(), b.still(), "{m:?} still");
        }
    }

    #[test]
    fn every_palette_and_theme_draws_deterministically() {
        for theme in [Theme::Paper, Theme::Graphite, Theme::Signal] {
            for inks in Inks::ALL {
                let s = Setting { mode: Mode::Gradient, motion: 0.5, inks, tone: Tone::Auto };
                let (mut a, mut b) = (Engine::new(s, Tones::of(theme)), Engine::new(s, Tones::of(theme)));
                a.resize(960, 540, 1.0);
                b.resize(960, 540, 1.0);
                for i in 0..20 {
                    assert_eq!(a.frame(i as f32 / 10.0), b.frame(i as f32 / 10.0), "{theme:?} {inks:?} frame {i}");
                }
                // The still frame is the rest frame, and the first moving frame starts from it.
                let still = a.still().clone();
                let mut c = Engine::new(s, Tones::of(theme));
                c.resize(960, 540, 1.0);
                assert_eq!(c.frame(0.0), &still, "{theme:?} {inks:?}");
                let (scene, ground) = a.uniforms();
                assert_eq!(scene[0], Engine::pitch_of(gradient::Print::of(inks).pitch, 1.0) as f32);
                assert_eq!(scene[2], gradient::Print::of(inks).shape.index());
                let want = Tones::of(theme).ground(inks);
                assert_eq!(ground, [want[0], want[1], want[2], 1.0], "{theme:?} {inks:?}: the gradient brings its ground");
            }
        }
    }

    /// The budget: on Full a scene's CPU work (stepping and writing the cells) stays under 1.5% of
    /// one core at its own rate on a 1920 × 1080 screen. Timing: run in release,
    /// `cargo test --release -- --ignored scenes_stay_in_budget --nocapture`.
    #[test]
    #[ignore]
    fn scenes_stay_in_budget() {
        let mut over = Vec::new();
        for m in Mode::ALL.into_iter().filter(|m| *m != Mode::Heartbeat) {
            for inks in if m == Mode::Gradient { Inks::ALL.to_vec() } else { vec![Inks::Theme] } {
                let mut e = Engine::new(Setting { mode: m, motion: 1.0, inks, tone: Tone::Auto }, Tones::of(Theme::Paper));
                e.resize(1920, 1080, 1.0);
                e.set_agent(pulse::Activity::Tool);
                let fps = m.fps();
                e.frame(0.0);
                let n = 120;
                let start = std::time::Instant::now();
                for i in 1..=n {
                    e.frame(i as f32 / fps);
                }
                let ms = start.elapsed().as_secs_f64() * 1000.0 / n as f64;
                let share = ms * fps as f64 / 1000.0 * 100.0;
                println!("{:9} {:6}: {ms:.3} ms/frame at {fps} fps = {share:.2}% of a core", m.key(), inks.key());
                if share >= 1.5 {
                    over.push(format!("{m:?} {inks:?}: {share:.2}%"));
                }
            }
        }
        assert!(over.is_empty(), "over 1.5% of a core: {over:?}");
    }

    #[test]
    fn uniforms_follow_the_mode() {
        let mut e = engine(Mode::Heartbeat);
        assert_eq!(e.uniforms(), ([0.0; 4], [0.0; 4]), "the light field draws no cells");
        e.set(Setting { mode: Mode::Jellyfish, motion: 0.5, inks: Inks::Theme, tone: Tone::Auto }, Tones::of(Theme::Paper));
        let (scene, ground) = e.uniforms();
        assert_eq!((scene[1], scene[2], scene[3]), (1.0, Shape::Square.index(), 0.0));
        let pale = jelly::Water::of(true).ground;
        assert_eq!(ground, [pale[0], pale[1], pale[2], 1.0], "the pale sea in the light tone");
        e.set(Setting { mode: Mode::Jellyfish, motion: 0.5, inks: Inks::Theme, tone: Tone::Dark }, Tones::of(Theme::Graphite));
        let night = jelly::Water::of(false).ground;
        assert_eq!(e.uniforms().1, [night[0], night[1], night[2], 1.0], "the night water in the dark tone");
        // Every other scene prints on the tone's ground.
        for (theme, want) in [(Theme::Paper, LIGHT_GROUND), (Theme::Graphite, DARK_GROUND), (Theme::Signal, DARK_GROUND)] {
            e.set(Setting { mode: Mode::Aquarium, motion: 0.5, inks: Inks::Theme, tone: Tone::Auto }, Tones::of(theme));
            let c = hex(want);
            assert_eq!(e.uniforms().1, [c[0], c[1], c[2], 1.0], "{theme:?}");
        }
    }

    /// The least ink-to-ground contrast a mode may print with: the OKLab lightness step between its
    /// ground and its strongest ink (the 99.9th percentile pixel, so a stray speck does not count, yet
    /// a sparse star field does).
    /// The light field is a quiet grille by design and is held to its own, lower bar.
    const MIN_CONTRAST: f32 = 0.30;
    const MIN_CONTRAST_FIELD: f32 = 0.05;

    /// A CPU still of `mode` in a tone (the palette the tone gives over `theme`), as `shot --cpu`.
    fn still_rgb(mode: Mode, inks: Inks, palette: Theme) -> (Vec<[f32; 3]>, [f32; 3]) {
        use crate::params::Field;
        let (w, h) = (480u32, 270u32);
        let mut field = Field::new(crate::tier::Tier::Still).with_paper(palette == Theme::Paper);
        field.resize(w as f32, h as f32);
        let mut u = field.uniforms(1.0, 1.0);
        let mut e = Engine::new(Setting { mode, motion: 0.5, inks, tone: Tone::Auto }, Tones::of(palette));
        e.resize(w, h, 1.0);
        // The pulse is measured as it shows work (idle it is a faint glow by design).
        e.set_agent(pulse::Activity::Tool);
        e.still();
        (u.scene, u.ground) = e.uniforms();
        let mut canvas = vec![0u8; (w * h * 4) as usize];
        crate::still::paint(&u, None, Some(e.grid()), &mut canvas, w as usize, h as usize);
        let px: Vec<[f32; 3]> = canvas.chunks_exact(4).map(|p| [p[2], p[1], p[0]].map(|v| v as f32 / 255.0)).collect();
        // The ground: the mode's own, or (the light field) the most common pixel.
        let ground = e.grid().ground.filter(|_| e.on()).unwrap_or_else(|| {
            let mut seen = std::collections::HashMap::new();
            for c in canvas.chunks_exact(4) {
                *seen.entry([c[0], c[1], c[2]]).or_insert(0u32) += 1;
            }
            let top = seen.into_iter().max_by_key(|(_, n)| *n).unwrap().0;
            [top[2], top[1], top[0]].map(|v| v as f32 / 255.0)
        });
        (px, ground)
    }

    fn contrast(px: &[[f32; 3]], ground: [f32; 3]) -> f32 {
        let g = oklab(ground)[0];
        let mut d: Vec<f32> = px.iter().map(|c| (oklab(*c)[0] - g).abs()).collect();
        d.sort_by(f32::total_cmp);
        d[d.len() * 999 / 1000]
    }

    #[test]
    fn every_mode_reads_in_both_tones() {
        let mut low = Vec::new();
        for mode in Mode::ALL {
            let inks: &[Inks] = if mode == Mode::Gradient { &Inks::ALL } else { &[Inks::Theme] };
            for &inks in inks {
                for palette in [Theme::Paper, Theme::Graphite, Theme::Signal] {
                    let (px, ground) = still_rgb(mode, inks, palette);
                    let c = contrast(&px, ground);
                    let min = if mode == Mode::Heartbeat { MIN_CONTRAST_FIELD } else { MIN_CONTRAST };
                    println!("{:9} {:6} {palette:?}: contrast {c:.3}", mode.key(), inks.key());
                    if c < min {
                        low.push(format!("{mode:?} {inks:?} {palette:?}: {c:.3} under {min}"));
                    }
                    // The ground is white territory in the light tone and black in the dark one.
                    let l = oklab(ground)[0];
                    assert!(if palette == Theme::Paper { l > 0.88 } else { l < 0.25 }, "{mode:?} {inks:?} {palette:?}: ground lightness {l}");
                }
            }
        }
        assert!(low.is_empty(), "too little ink on the ground: {low:?}");
    }

    #[test]
    fn every_mode_draws_deterministically_in_both_tones() {
        for mode in Mode::ALL.into_iter().filter(|m| *m != Mode::Heartbeat) {
            for palette in [Theme::Paper, Theme::Graphite] {
                let s = Setting { mode, motion: 0.5, inks: Inks::Rose, tone: Tone::Auto };
                let (mut a, mut b) = (Engine::new(s, Tones::of(palette)), Engine::new(s, Tones::of(palette)));
                a.resize(640, 360, 1.0);
                b.resize(640, 360, 1.0);
                for i in 0..20 {
                    assert_eq!(a.frame(i as f32 / 10.0), b.frame(i as f32 / 10.0), "{mode:?} {palette:?} frame {i}");
                }
                assert_eq!(a.still(), b.still(), "{mode:?} {palette:?} still");
                assert_eq!(still_rgb(mode, Inks::Rose, palette).0, still_rgb(mode, Inks::Rose, palette).0, "{mode:?} {palette:?} painted");
            }
        }
    }

    #[test]
    fn the_pulse_moves_only_while_the_agent_works() {
        let mut e = engine(Mode::Agent);
        assert_eq!(e.fps(), 0.0, "idle holds still");
        assert!(e.set_agent(pulse::Activity::Working));
        assert!(e.fps() > 0.0);
        assert!(!e.set_agent(pulse::Activity::Working), "no change, nothing owed");
        let mut other = engine(Mode::Stars);
        assert!(!other.set_agent(pulse::Activity::Tool), "other modes ignore the agent");
    }

    #[test]
    fn a_held_clock_asks_to_be_redrawn_when_the_minute_turns() {
        let mut e = engine(Mode::Clock);
        e.still();
        assert!(!e.stale());
        let left = e.refresh_in().unwrap().as_secs_f64();
        assert!(left > 0.0 && left <= 60.1, "{left}");
        e.wall = Some(TEST_WALL + 60.0);
        assert!(e.stale());
        assert!(engine(Mode::Stars).refresh_in().is_none());
    }

    #[test]
    fn the_tone_picks_the_palette() {
        for theme in [Theme::Paper, Theme::Graphite, Theme::Signal] {
            assert_eq!(Tone::Auto.apply(theme), theme);
            assert_eq!(Tone::Light.apply(theme), Theme::Paper);
            assert_ne!(Tone::Dark.apply(theme), Theme::Paper);
        }
        assert_eq!(Tone::Dark.apply(Theme::Signal), Theme::Signal, "a dark theme keeps its own accent");
        // The grounds sit outside the theme's desks: whiter than paper's, blacker than the dark ones.
        let l = |c: u32| oklab(hex(c))[0];
        assert!(l(LIGHT_GROUND) > l(Theme::Paper.hex()[0]));
        assert!(l(DARK_GROUND) < l(Theme::Graphite.hex()[0]) && l(DARK_GROUND) < l(Theme::Signal.hex()[0]));
    }

    fn lean(mode: Mode) -> Engine {
        let mut e = engine(mode);
        e.lean = true;
        e
    }

    #[test]
    fn lean_is_stop_motion_at_about_a_frame_a_second() {
        for m in Mode::ALL.into_iter().filter(|m| *m != Mode::Heartbeat) {
            let mut e = lean(m);
            e.set_agent(pulse::Activity::Tool);
            assert!(e.fps() > 0.0 && e.fps() <= 2.0, "{m:?}: {}", e.fps());
            assert_eq!(e.fps(), m.lean_fps());
            e.lean = false;
            assert_eq!(e.fps(), m.fps(), "{m:?}: Full keeps its rate");
        }
        assert_eq!(lean(Mode::Agent).fps(), 0.0, "the idle pulse holds on Lean too");
        let mut held = Engine::new(Setting { mode: Mode::Stars, motion: 0.0, inks: Inks::Theme, tone: Tone::Auto }, Tones::of(Theme::Paper));
        held.lean = true;
        assert_eq!(held.fps(), 0.0, "motion 0 holds still");
    }

    #[test]
    fn a_lean_frame_covers_its_second_in_small_steps() {
        let speed = 0.25 + 1.5 * 0.5;
        let mut e = lean(Mode::Aquarium);
        e.frame(0.0);
        e.frame(1.0);
        assert!((e.clock - speed * LEAN_PACE).abs() < 1e-4, "{}", e.clock);
        e.frame(60.0);
        assert!((e.clock - speed * LEAN_PACE * (1.0 + LEAN_MAX_DT)).abs() < 1e-3, "a pause resumes without a jump: {}", e.clock);
        let mut full = engine(Mode::Aquarium);
        full.frame(0.0);
        full.frame(1.0);
        assert!((full.clock - speed * MAX_DT).abs() < 1e-4, "Full is unchanged: {}", full.clock);
        // Deterministic, and every cell still carries a dot.
        let (mut a, mut b) = (lean(Mode::Jellyfish), lean(Mode::Jellyfish));
        for i in 0..10 {
            assert_eq!(a.frame(i as f32), b.frame(i as f32), "frame {i}");
        }
        assert!(a.grid().cells.iter().all(|c| c[3] & 63 > 0));
    }

    #[test]
    fn lean_frames_change_few_cells() {
        // The ground holds still on Lean, so a frame redraws what moves (render.rs redraws only
        // changed cells). Life's first generations out of the soup and the jellies' big cells move most.
        for m in Mode::ALL.into_iter().filter(|m| *m != Mode::Heartbeat) {
            let mut e = lean(m);
            e.set_agent(pulse::Activity::Tool);
            let mut most = 0;
            let mut last = e.frame(0.0).cells.clone();
            for i in 1..20 {
                let now = e.frame(i as f32 / e.fps()).cells.clone();
                most = most.max(now.iter().zip(&last).filter(|(a, b)| a != b).count());
                last = now;
            }
            let share = most as f32 / last.len() as f32;
            let cap = if matches!(m, Mode::Life | Mode::Jellyfish) { 0.40 } else { 0.15 };
            assert!(share < cap, "{m:?}: {:.0}% of the cells changed in a frame", share * 100.0);
        }
    }

    #[test]
    fn tiers_fall_back_to_a_still_frame() {
        assert!(animates(true, false, false, true, 15.0), "Full and Lean move");
        assert!(!animates(false, false, false, true, 15.0), "the still tier holds one frame");
        assert!(!animates(true, true, false, true, 15.0), "turbo holds");
        assert!(!animates(true, false, true, true, 15.0), "reduce motion holds");
        assert!(!animates(true, false, false, true, 0.0), "motion 0 holds");
        assert!(!animates(true, false, false, false, 15.0), "the light field is not a scene");
        // The held frame is one fixed frame: the same on every call, whatever the clock did before.
        let mut e = engine(Mode::Aquarium);
        let first = e.still().clone();
        for i in 0..40 {
            e.frame(i as f32 * 0.25);
        }
        assert_eq!(e.still(), &first);
    }

    #[test]
    fn the_grid_follows_whole_device_pixels() {
        assert_eq!(Engine::pitch(1.0), 6);
        assert_eq!(Engine::pitch(1.25), 8);
        assert_eq!(Engine::pitch(2.0), 12);
        let g = Grid::new(1920, 1080, Engine::pitch(1.5));
        assert_eq!((g.cols, g.rows), (214, 120));
    }

    #[test]
    fn cells_pack_and_unpack() {
        for glyph in [Glyph::Dot, Glyph::Bar, Glyph::Slash, Glyph::Backslash] {
            let c = pack([0.2, 0.4, 0.6], 0.5, glyph);
            let (s, g) = unpack(c);
            assert_eq!(g, glyph);
            assert!((s - 0.5).abs() < 0.01);
        }
    }

    #[test]
    fn tints_stay_calm() {
        for theme in [Theme::Paper, Theme::Graphite, Theme::Signal] {
            let t = Tones::of(theme);
            for c in [0xff00ff, 0x00ff00, 0xff3b4e, 0x2ee6ff] {
                let [l, a, b] = oklab(t.tint(c));
                assert!((a * a + b * b).sqrt() <= 0.115, "{theme:?} {c:06x}: chroma");
                assert!(if t.paper { l <= 0.56 } else { l >= 0.61 }, "{theme:?} {c:06x}: lightness {l}");
            }
        }
    }
}
