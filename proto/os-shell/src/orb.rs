//! Orb: the agent's dial. A flat round gauge: 60 radial ticks on the rim and a thin track inside
//! them. Each agent state is a reading of the dial, not an animation for its own sake:
//!   idle       one blue tick at twelve o'clock
//!   listening  the ticks lengthen inward like a radial VU meter (dictation records; no input level
//!              is known, so a gentle pattern stands in for it)
//!   thinking   a short blue comet of lit ticks sweeps round, faster as the answer streams in; the
//!              track fills as the turn's elapsed time (one lap a minute), `0:14` in the centre
//!   tools      each tool call of the turn leaves a permanent orange tick after twelve o'clock, so the
//!              steps can be counted; they stay until the next turn starts
//!   needs you  a red wedge from eleven to one o'clock that dips three times, then holds
//!   offline    dashed, half-dim ticks
//!
//! The base ticks are faint ink on the key; nothing glows. The dial draws with stroked paths (ticks,
//! track) and quads (a face's dots), and asks for frames only while its reading moves: about 30 fps on
//! Full and 8 fps on Lean (`next_frame`), none at rest. Reduced motion and turbo hold a static reading:
//! no sweep, no pulse, the elapsed time once a second.
//!
//! The top bar's agent key draws the same dial at 16 px with 12 ticks (bar/agentkey.rs).
//!
//! Faces: at rest the dial can show real state instead (a `Face`, chosen by activity.rs): a timer's
//! minutes (its seconds in the last minute) and the track filled with what is left, a progress with
//! its percent, a check when something finished, a recording's dot, a caller's initial, or the initial
//! of a notification that needs the user (the only red face). The face fades in and out on MORPH.
use gpui::{canvas, div, fill, point, prelude::*, px, AnyElement, Bounds, Canvas, PathBuilder, Pixels, Rgba, Window};
use os_ui::look::{look, Tier};
use os_ui::motion::{Animated, Preset, Spring};
use os_ui::style;
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Idle,
    Thinking,
    Tool,
    Listening,
    Alert,
    Offline,
}

/// What the dial reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Idle,
    Listening,
    Thinking,
    Alert,
    Offline,
}

impl Mode {
    pub fn phase(self) -> Phase {
        match self {
            Mode::Idle => Phase::Idle,
            Mode::Thinking | Mode::Tool => Phase::Thinking,
            Mode::Listening => Phase::Listening,
            Mode::Alert => Phase::Alert,
            Mode::Offline => Phase::Offline,
        }
    }
}

/// The dial's reading: its phase, the tool calls of the current (or last) turn, and the turn's
/// elapsed whole seconds while it runs.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Reading {
    pub phase: Phase,
    pub tools: usize,
    pub secs: Option<u32>,
}

impl Reading {
    /// The reading in words (the hover): "Thinking · 14 s · 3 tools".
    pub fn words(&self) -> String {
        use crate::i18n::{t, tf};
        let mut parts = vec![t(match self.phase {
            Phase::Idle => "dial_idle",
            Phase::Listening => "dial_listening",
            Phase::Thinking => "dial_thinking",
            Phase::Alert => "dial_needs_you",
            Phase::Offline => "dial_offline",
        })
        .to_string()];
        if let Some(s) = self.secs.filter(|_| matches!(self.phase, Phase::Thinking | Phase::Alert)) {
            parts.push(tf("dial_secs", s));
        }
        match self.tools {
            0 => {}
            1 => parts.push(t("dial_tool").to_string()),
            n => parts.push(tf("dial_tools", n)),
        }
        parts.join(" · ")
    }

    /// The centre's label: the turn's elapsed time while it thinks.
    pub fn label(&self) -> Option<String> {
        self.secs.filter(|_| self.phase == Phase::Thinking).map(clock)
    }
}

/// `m:ss`.
pub fn clock(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// The moving parts of a reading at one moment; `still` (reduced motion, turbo) holds them.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Motion {
    /// The comet's head, in turns clockwise from twelve.
    pub head: f32,
    /// Seconds, for the listening pattern.
    pub t: f32,
    /// Seconds since the phase began (the alert's pulse).
    pub since: f32,
    /// The turn's elapsed seconds (the track's arc).
    pub elapsed: f32,
    pub still: bool,
}

/// The ink of a mark: the semantic tokens.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Ink {
    /// The dial's own faint ticks.
    Base,
    /// Agent blue.
    Agent,
    /// Action orange (a tool call).
    Action,
    /// Alert red (needs you).
    Alert,
}

impl Ink {
    fn color(self) -> Rgba {
        match self {
            Ink::Base => style::text(),
            Ink::Agent => style::agent(),
            Ink::Action => style::accent(),
            Ink::Alert => style::red(), // red: NEEDS-YOU (a permission ask or a notification waits)
        }
    }
}

/// One tick: its ink, length (share of the longest) and opacity (0: not drawn).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tick {
    pub ink: Ink,
    pub len: f32,
    pub alpha: f32,
}

/// One arc on the inner track, in turns clockwise from twelve (`from` may be negative).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Arc {
    pub from: f32,
    pub to: f32,
    pub ink: Ink,
    pub alpha: f32,
}

/// The alert: 3 dips of 600 ms, then the wedge holds.
pub const PULSES: usize = 3;
const PULSE_PERIOD: f32 = 0.6;
/// The base ticks' opacity.
const BASE_ALPHA: f32 = 0.22;

/// The wedge's opacity `since` seconds into the alert: lit, three dips, then lit for as long as the
/// ask waits (still: lit at once).
pub fn wedge_alpha(since: f32, still: bool) -> f32 {
    if still || since >= PULSES as f32 * PULSE_PERIOD || since < 0.0 {
        return 1.0;
    }
    let ph = (since / PULSE_PERIOD).fract();
    0.25 + 0.75 * (0.5 + 0.5 * (ph * TAU).cos())
}

/// A listening tick's length: a slow interference of two waves round the rim (0.3..0.9).
pub fn listen_len(i: usize, n: usize, t: f32) -> f32 {
    let a = i as f32 / n as f32 * TAU;
    let w = 0.5 + 0.5 * ((a * 3.0 + t * 2.2).sin() * (a * 5.0 - t * 1.4).sin());
    0.3 + 0.6 * w
}

/// The comet's speed in turns per second: a slow constant, faster with the streaming rate (chars/s).
pub fn comet_speed(rate: f32) -> f32 {
    0.5 + (rate / 300.0).clamp(0.0, 1.0) * 0.75
}

/// The comet's tail, in ticks.
fn trail(n: usize) -> usize {
    (n / 12).max(3)
}

/// The ticks of a reading, `n` round the rim clockwise from twelve.
pub fn ticks(r: &Reading, m: &Motion, n: usize) -> Vec<Tick> {
    let major = (n / 12).max(1);
    let mut out: Vec<Tick> = (0..n).map(|i| Tick { ink: Ink::Base, len: if i % major == 0 { 0.55 } else { 0.35 }, alpha: BASE_ALPHA }).collect();
    let tools = |out: &mut Vec<Tick>| {
        for t in out.iter_mut().take(r.tools.min(n - 1) + 1).skip(1) {
            *t = Tick { ink: Ink::Action, len: 0.8, alpha: 1.0 };
        }
    };
    match r.phase {
        Phase::Offline => {
            for (i, t) in out.iter_mut().enumerate() {
                *t = Tick { ink: Ink::Base, len: 0.45, alpha: if i % 2 == 0 { 0.5 } else { 0.0 } };
            }
        }
        Phase::Idle => {
            out[0] = Tick { ink: Ink::Agent, len: 1.0, alpha: 1.0 };
            tools(&mut out);
        }
        Phase::Listening => {
            for (i, t) in out.iter_mut().enumerate() {
                *t = Tick { ink: Ink::Agent, len: listen_len(i, n, if m.still { 0.0 } else { m.t }), alpha: 0.85 };
            }
        }
        Phase::Thinking => {
            let head = (m.head.rem_euclid(1.0) * n as f32) as usize % n;
            let len = trail(n);
            for k in (0..len).rev() {
                let i = (head + n - k) % n;
                out[i] = Tick { ink: Ink::Agent, len: if k == 0 { 1.0 } else { 0.85 }, alpha: 1.0 - k as f32 / len as f32 };
            }
            tools(&mut out);
        }
        Phase::Alert => {
            tools(&mut out);
            let a = wedge_alpha(m.since, m.still);
            for k in 0..=major {
                for i in [k, (n - k) % n] {
                    out[i] = Tick { ink: Ink::Alert, len: 1.0, alpha: a };
                }
            }
        }
    }
    out
}

/// The track's arcs: the dim ring, then the elapsed time while it thinks (one lap a minute), the
/// wedge's span when it needs you, or a face's ring at rest.
pub fn arcs(r: &Reading, m: &Motion, face: Option<&Face>) -> Vec<Arc> {
    let mut out = Vec::new();
    if r.phase == Phase::Offline {
        return out;
    }
    out.push(Arc { from: 0.0, to: 1.0, ink: Ink::Base, alpha: BASE_ALPHA * 0.8 });
    match r.phase {
        Phase::Thinking if r.secs.is_some() => {
            let lap = (m.elapsed / 60.0).fract();
            if lap > 0.0 {
                out.push(Arc { from: 0.0, to: lap, ink: Ink::Agent, alpha: 1.0 });
            }
        }
        Phase::Alert => out.push(Arc { from: -1.0 / 12.0, to: 1.0 / 12.0, ink: Ink::Alert, alpha: wedge_alpha(m.since, m.still) }),
        _ => {
            if let Some(f) = face {
                if let Some(ring) = f.ring.filter(|r| *r > 0.0) {
                    out.push(Arc { from: 0.0, to: ring.min(1.0), ink: if f.red { Ink::Alert } else { Ink::Base }, alpha: 1.0 });
                }
            }
        }
    }
    out
}

/// The dial's measures in a box of `size` px.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Geometry {
    pub n: usize,
    pub r_out: f32,
    pub max_len: f32,
    /// 0: no track (the 16 px key).
    pub track_r: f32,
    pub width: f32,
}

pub fn geometry(size: f32) -> Geometry {
    if size < 32.0 {
        Geometry { n: 12, r_out: size * 0.47, max_len: size * 0.22, track_r: 0.0, width: (size / 16.0).max(1.0) }
    } else {
        Geometry { n: 60, r_out: size * 0.46, max_len: size * 0.15, track_r: size * 0.27, width: (size / 48.0).clamp(1.0, 2.0) }
    }
}

/// A point at `r` from the centre of a `size` box, `turn` clockwise from twelve.
fn polar(size: f32, r: f32, turn: f32) -> (f32, f32) {
    let (s, c) = (turn * TAU).sin_cos();
    (size / 2.0 + s * r, size / 2.0 - c * r)
}

/// Tick `i`'s outer and inner ends, for a tick `len` of the longest.
pub fn tick_line(g: &Geometry, size: f32, i: usize, len: f32) -> ((f32, f32), (f32, f32)) {
    let turn = i as f32 / g.n as f32;
    (polar(size, g.r_out, turn), polar(size, g.r_out - g.max_len * len.clamp(0.0, 1.0), turn))
}

/// A face's dot pitch inside the track.
fn face_pitch(size: f32) -> f32 {
    (size * 0.04).round().max(1.0)
}

/// Everything the dial paints: stroked polylines (points, width, colour) and round dots (centre,
/// diameter, colour), in the box's coordinates.
#[derive(Default)]
struct Marks {
    lines: Vec<(Vec<(f32, f32)>, f32, Rgba)>,
    dots: Vec<(f32, f32, f32, Rgba)>,
}

/// The marks of a reading; `face` with its opacity, `flash` the answer's flash (0..1).
fn marks(r: &Reading, m: &Motion, size: f32, face: Option<(Face, f32)>, flash: f32) -> Marks {
    let g = geometry(size);
    let mut out = Marks::default();
    for (i, t) in ticks(r, m, g.n).into_iter().enumerate() {
        // The answer arrived: the faint ticks flash and fade.
        let alpha = if t.ink == Ink::Base && t.alpha > 0.0 { t.alpha + flash * (1.0 - t.alpha) } else { t.alpha };
        if alpha <= 0.0 {
            continue;
        }
        let (a, b) = tick_line(&g, size, i, t.len);
        out.lines.push((vec![a, b], g.width, Rgba { a: alpha, ..t.ink.color() }));
    }
    if g.track_r <= 0.0 {
        return out;
    }
    let amount = face.map_or(0.0, |(_, a)| a);
    let resting = !matches!(r.phase, Phase::Thinking | Phase::Alert);
    for (k, arc) in arcs(r, m, face.as_ref().map(|(f, _)| f)).into_iter().enumerate() {
        // A face's ring fades with the face.
        let alpha = if k > 0 && resting { arc.alpha * amount } else { arc.alpha };
        let steps = (((arc.to - arc.from) * 96.0).ceil() as usize).max(2);
        let pts = (0..=steps).map(|s| polar(size, g.track_r, arc.from + (arc.to - arc.from) * s as f32 / steps as f32)).collect();
        out.lines.push((pts, (g.width * 0.75).max(1.0), Rgba { a: alpha, ..arc.ink.color() }));
    }
    if let Some((f, amount)) = face.filter(|(_, a)| *a > 0.0) {
        let ink = if f.red { Ink::Alert } else { Ink::Base }.color();
        let pitch = face_pitch(size);
        let d = (pitch * 0.8).max(1.0);
        let c = size / 2.0;
        for (i, j) in f.mask.cells() {
            out.dots.push(((c + i as f32 * pitch).round(), (c + j as f32 * pitch).round(), d, Rgba { a: amount, ..ink }));
        }
    }
    out
}

/// A canvas `size` px square painting a reading (the bar's agent key).
pub fn dial_canvas(r: Reading, m: Motion, size: f32) -> Canvas<()> {
    paint(marks(&r, &m, size, None, 0.0), size)
}

fn paint(marks: Marks, size: f32) -> Canvas<()> {
    canvas(
        |_, _, _| {},
        move |b: Bounds<Pixels>, _, window: &mut Window, _| {
            let (ox, oy) = (f32::from(b.origin.x), f32::from(b.origin.y));
            // One path per width and colour.
            let mut groups: Vec<(f32, Rgba, PathBuilder)> = Vec::new();
            for (pts, w, color) in &marks.lines {
                let at = match groups.iter().position(|(gw, gc, _)| gw == w && gc == color) {
                    Some(at) => at,
                    None => {
                        groups.push((*w, *color, PathBuilder::stroke(px(*w))));
                        groups.len() - 1
                    }
                };
                let pb = &mut groups[at].2;
                pb.move_to(point(px(ox + pts[0].0), px(oy + pts[0].1)));
                for p in &pts[1..] {
                    pb.line_to(point(px(ox + p.0), px(oy + p.1)));
                }
            }
            for (_, color, pb) in groups {
                if let Ok(path) = pb.build() {
                    window.paint_path(path, color);
                }
            }
            for (x, y, d, color) in &marks.dots {
                let bounds = Bounds::new(point(px(ox + x - d / 2.0), px(oy + y - d / 2.0)), gpui::size(px(*d), px(*d)));
                window.paint_quad(fill(bounds, *color).corner_radii(px(d / 2.0)));
            }
        },
    )
    .size(px(size))
    .flex_none()
}

/// What the face's middle shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mask {
    /// 0-99 (one digit centered).
    Digits(u8),
    /// A 5×7 letter (dotmatrix).
    Letter(char),
    /// A recording: a solid dot.
    Rec,
    /// Media: a note.
    Note,
    /// Finished.
    Check,
    /// Only the ring.
    Blank,
}

/// The dial showing state (module comment): its middle, the track filled clockwise from 12 o'clock
/// (None: the plain track), and red only when it needs the user.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Face {
    pub mask: Mask,
    pub ring: Option<f32>,
    pub red: bool,
}

/// A note, 5×7 (bit 4 is the leftmost dot).
const NOTE: [u8; 7] = [0b00110, 0b00101, 0b00100, 0b00100, 0b01100, 0b11100, 0b11000];

/// A character's 5×7 rows (the dock keys' dot font).
fn glyph(c: char) -> [u8; 7] {
    crate::dotmatrix::body_rows(c).unwrap_or([0; 7])
}

impl Mask {
    /// The lit cells, as (column, row) offsets from the middle.
    fn cells(self) -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        let mut put = |rows: &[u8], width: i32, x0: i32, y0: i32| {
            for (r, bits) in rows.iter().enumerate() {
                for c in 0..width {
                    if bits & (1 << (width - 1 - c)) != 0 {
                        out.push((x0 + c, y0 + r as i32));
                    }
                }
            }
        };
        match self {
            Mask::Digits(n) if n < 10 => put(&glyph(char::from(b'0' + n)), 5, -2, -3),
            Mask::Digits(n) => {
                let n = n.min(99);
                put(&glyph(char::from(b'0' + n / 10)), 5, -5, -3);
                put(&glyph(char::from(b'0' + n % 10)), 5, 1, -3);
            }
            Mask::Letter(c) => put(&glyph(c), 5, -2, -3),
            Mask::Note => put(&NOTE, 5, -2, -3),
            Mask::Rec => out.extend((-3..=3).flat_map(|j| (-3..=3).map(move |i| (i, j))).filter(|(i, j)| i * i + j * j <= 10)),
            Mask::Check => out.extend([(-5, 0), (-4, 1), (-3, 2), (-2, 3), (-1, 2), (0, 1), (1, 0), (2, -1), (3, -2), (4, -3)]),
            Mask::Blank => {}
        }
        out
    }
}

/// How long a dial frame shows while its reading moves: about 30 fps on Full, 8 on Lean.
pub fn frame_period(tier: Tier) -> Duration {
    match tier {
        Tier::Full => Duration::from_millis(33),
        Tier::Lean => Duration::from_millis(125),
    }
}

/// The tool calls of a turn: counted from the first call of a turn, kept after it ends, cleared when
/// the next turn starts.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Steps {
    pub count: usize,
    /// When the running turn began (None: no turn runs).
    pub turn: Option<Instant>,
}

impl Steps {
    /// The agent's state: a working phase starts a turn (clearing the last turn's calls); idle and
    /// offline end it. Listening and an ask leave it as it is.
    pub fn track(&mut self, phase: Phase, now: Instant) {
        match phase {
            Phase::Thinking if self.turn.is_none() => *self = Steps { count: 0, turn: Some(now) },
            Phase::Idle | Phase::Offline => self.turn = None,
            _ => {}
        }
    }

    /// A tool call (one that comes before the shell saw the turn start begins it).
    pub fn tool(&mut self, now: Instant) {
        if self.turn.is_none() {
            *self = Steps { count: 0, turn: Some(now) };
        }
        self.count += 1;
    }
}

pub struct Orb {
    /// The mode drawn.
    mode: Mode,
    mode_since: Instant,
    last: Instant,
    /// The comet's head, in turns.
    head: f32,
    steps: Steps,
    /// The answer's chunks of the last 2 s (when, chars): the streaming rate.
    chunks: VecDeque<(Instant, usize)>,
    flash: Option<Instant>,
    /// 1 = the dial shows `face`.
    face_amt: Spring,
    /// The face shown (kept while it fades away).
    face: Option<Face>,
}

impl Orb {
    pub fn new() -> Self {
        Self {
            mode: Mode::Idle,
            mode_since: Instant::now(),
            last: Instant::now(),
            head: 0.0,
            steps: Steps::default(),
            chunks: VecDeque::new(),
            flash: None,
            face_amt: Spring::ratio(Preset::Morph, 0.0),
            face: None,
        }
    }

    /// The answer arrived: the dial's ticks flash once.
    pub fn pulse_ring(&mut self) {
        if look().turbo {
            return;
        }
        self.flash = Some(Instant::now());
    }

    /// A tool call of the turn: one more orange tick.
    pub fn note_tool(&mut self) {
        self.steps.tool(Instant::now());
    }

    /// A streamed chunk of the answer (`chars` long): the comet speeds up with the rate.
    pub fn note_chunk(&mut self, chars: usize) {
        let now = Instant::now();
        self.chunks.push_back((now, chars));
        self.prune(now);
    }

    fn prune(&mut self, now: Instant) {
        while self.chunks.front().is_some_and(|(at, _)| now.saturating_duration_since(*at) > Duration::from_secs(2)) {
            self.chunks.pop_front();
        }
    }

    /// The tool calls of the current (or last) turn.
    pub fn tools(&self) -> usize {
        self.steps.count
    }

    /// The agent's own mode (before a face replaces it): turns start and end with it.
    pub fn track(&mut self, mode: Mode) {
        self.steps.track(mode.phase(), Instant::now());
    }

    /// The reading drawn last, now.
    pub fn reading(&self) -> Reading {
        Reading { phase: self.mode.phase(), tools: self.steps.count, secs: self.steps.turn.map(|t| t.elapsed().as_secs() as u32) }
    }

    fn still() -> bool {
        let l = look();
        l.reduce_motion || l.turbo
    }

    /// The reading moves by itself (a sweep, the VU, the alert's dips).
    fn moving(&self) -> bool {
        if Self::still() {
            return false;
        }
        match self.mode.phase() {
            Phase::Thinking | Phase::Listening => true,
            Phase::Alert => self.mode_since.elapsed().as_secs_f32() < PULSES as f32 * PULSE_PERIOD,
            Phase::Idle | Phase::Offline => false,
        }
    }

    /// True while a short gesture needs every frame: a face fading, the answer's flash.
    pub fn animating(&mut self, _dt: f32) -> bool {
        !self.face_amt.at_rest() || self.flash.is_some_and(|r| r.elapsed().as_secs_f32() < 0.36)
    }

    /// When the dial's next frame is due (None: its reading is still): capped while it moves, once a
    /// second for a still dial's clock.
    pub fn next_frame(&self) -> Option<Instant> {
        let soon = Instant::now() + Duration::from_millis(1);
        if self.moving() {
            return Some((self.last + frame_period(look().tier)).max(soon));
        }
        let turn = self.steps.turn.filter(|_| self.mode.phase() == Phase::Thinking)?;
        Some((turn + Duration::from_secs(turn.elapsed().as_secs() + 1)).max(soon))
    }

    /// The dial `size` px square in `mode` (the one shown; `track` took the agent's own), showing
    /// `face` at rest, with the turn's time in the centre.
    pub fn dial(&mut self, mode: Mode, size: f32, face: Option<Face>) -> AnyElement {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.2);
        self.last = now;
        if mode != self.mode {
            self.mode = mode;
            self.mode_since = now;
        }
        let still = Self::still();
        self.prune(now);
        let phase = mode.phase();
        if phase != Phase::Thinking {
            self.head = 0.0;
        } else if !still {
            let rate = self.chunks.iter().map(|(_, n)| *n).sum::<usize>() as f32 / 2.0;
            self.head = (self.head + dt * comet_speed(rate)).fract();
        }

        match face {
            Some(f) => {
                self.face = Some(f);
                self.face_amt.to(1.0);
            }
            None => self.face_amt.to(0.0),
        }
        // The first step after rest is one frame long, not the time spent resting.
        let spring_dt = if self.face_amt.at_rest() { 1.0 / 60.0 } else { dt.min(0.1) };
        self.face_amt.step(spring_dt, look().reduce_motion);
        if face.is_none() && self.face_amt.at_rest() {
            self.face = None;
        }

        let elapsed = self.steps.turn.map_or(0.0, |t| (now - t).as_secs_f32());
        let since = (now - self.mode_since).as_secs_f32();
        let motion = Motion { head: self.head, t: since, since, elapsed: if still { elapsed.floor() } else { elapsed }, still };
        // The answer's flash: 3 steps of 120 ms, fading.
        let flash = match self.flash.map(|r| (r.elapsed().as_secs_f32() / 0.12) as usize) {
            Some(step) if step < 3 => [0.6, 0.35, 0.15][step],
            Some(_) => {
                self.flash = None;
                0.0
            }
            None => 0.0,
        };
        let reading = self.reading();
        let shown = self.face.map(|f| (f, self.face_amt.get().clamp(0.0, 1.0)));
        let label = reading.label().filter(|_| size >= 40.0 && shown.is_none());
        let canvas = paint(marks(&reading, &motion, size, shown, flash), size);
        div()
            .relative()
            .size(px(size))
            .flex_none()
            .child(canvas)
            .when_some(label, |d, l| {
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(style::mono())
                        .text_size(px((size * 0.15).max(8.0)))
                        .text_color(style::text())
                        .child(l),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(phase: Phase, tools: usize) -> Reading {
        Reading { phase, tools, secs: Some(14) }
    }

    fn lit(ticks: &[Tick]) -> Vec<(usize, Ink)> {
        ticks.iter().enumerate().filter(|(_, t)| t.ink != Ink::Base && t.alpha > 0.0).map(|(i, t)| (i, t.ink)).collect()
    }

    #[test]
    fn modes_read_as_phases() {
        assert_eq!(Mode::Idle.phase(), Phase::Idle);
        assert_eq!(Mode::Thinking.phase(), Phase::Thinking);
        assert_eq!(Mode::Tool.phase(), Phase::Thinking);
        assert_eq!(Mode::Listening.phase(), Phase::Listening);
        assert_eq!(Mode::Alert.phase(), Phase::Alert);
        assert_eq!(Mode::Offline.phase(), Phase::Offline);
    }

    #[test]
    fn idle_is_one_blue_tick_at_twelve() {
        let t = ticks(&reading(Phase::Idle, 0), &Motion::default(), 60);
        assert_eq!(lit(&t), vec![(0, Ink::Agent)]);
        assert_eq!(t[0].len, 1.0);
        // Nothing else stands out: the rest are the faint base ticks.
        assert!(t[1..].iter().all(|t| t.ink == Ink::Base && t.alpha <= BASE_ALPHA && t.len < 1.0));
        assert_eq!(arcs(&reading(Phase::Idle, 0), &Motion::default(), None).len(), 1);
    }

    #[test]
    fn thinking_is_a_comet_that_sweeps() {
        let r = reading(Phase::Thinking, 0);
        let at = |head: f32| ticks(&r, &Motion { head, ..Default::default() }, 60);
        let t = at(0.25);
        let comet = lit(&t);
        assert_eq!(comet.len(), 5);
        assert!(comet.iter().all(|(_, ink)| *ink == Ink::Agent));
        // The head is brightest and the tail fades behind it (counter-clockwise).
        assert_eq!((t[15].alpha, t[15].len), (1.0, 1.0));
        assert!(t[14].alpha > t[13].alpha && t[13].alpha > t[11].alpha && t[11].alpha > 0.0);
        assert_eq!(t[16].ink, Ink::Base);
        // It wraps past twelve.
        let w = at(0.0);
        assert_eq!(lit(&w).iter().map(|(i, _)| *i).collect::<Vec<_>>(), vec![0, 56, 57, 58, 59]);
        assert_ne!(lit(&at(0.5)), comet);
    }

    #[test]
    fn listening_is_a_radial_vu() {
        let r = reading(Phase::Listening, 2);
        let t = ticks(&r, &Motion { t: 1.0, ..Default::default() }, 60);
        assert!(t.iter().all(|t| t.ink == Ink::Agent && (0.3..=0.9).contains(&t.len)));
        // The lengths vary round the rim and over time; still, it holds one pattern.
        let lens = |m: Motion| ticks(&r, &m, 60).iter().map(|t| t.len).collect::<Vec<_>>();
        let a = lens(Motion { t: 1.0, ..Default::default() });
        assert!(a.iter().cloned().fold(0.0, f32::max) - a.iter().cloned().fold(1.0, f32::min) > 0.2);
        assert_ne!(a, lens(Motion { t: 1.5, ..Default::default() }));
        assert_eq!(lens(Motion { t: 1.0, still: true, ..Default::default() }), lens(Motion { t: 9.0, still: true, ..Default::default() }));
    }

    #[test]
    fn needs_you_is_a_red_wedge_from_eleven_to_one() {
        let t = ticks(&reading(Phase::Alert, 0), &Motion { since: 5.0, ..Default::default() }, 60);
        let red: Vec<usize> = lit(&t).into_iter().filter(|(_, ink)| *ink == Ink::Alert).map(|(i, _)| i).collect();
        assert_eq!(red, vec![0, 1, 2, 3, 4, 5, 55, 56, 57, 58, 59]);
        assert!(lit(&t).iter().all(|(_, ink)| *ink == Ink::Alert));
        // The 16 px key: one tick either side of twelve.
        let small = ticks(&reading(Phase::Alert, 0), &Motion::default(), 12);
        assert_eq!(lit(&small).iter().map(|(i, _)| *i).collect::<Vec<_>>(), vec![0, 1, 11]);
    }

    #[test]
    fn offline_is_dashed_and_half_dim() {
        let t = ticks(&reading(Phase::Offline, 3), &Motion::default(), 60);
        assert!(lit(&t).is_empty());
        assert!(t.iter().step_by(2).all(|t| t.alpha == 0.5));
        assert!(t.iter().skip(1).step_by(2).all(|t| t.alpha == 0.0));
        assert!(arcs(&reading(Phase::Offline, 0), &Motion::default(), None).is_empty());
    }

    #[test]
    fn tool_calls_leave_orange_ticks_after_twelve() {
        let m = Motion { head: 0.5, ..Default::default() };
        let t = ticks(&reading(Phase::Thinking, 3), &m, 60);
        let orange: Vec<usize> = lit(&t).into_iter().filter(|(_, ink)| *ink == Ink::Action).map(|(i, _)| i).collect();
        assert_eq!(orange, vec![1, 2, 3]);
        // The comet passing over them leaves them orange.
        let over = ticks(&reading(Phase::Thinking, 3), &Motion { head: 3.0 / 60.0, ..Default::default() }, 60);
        assert!((1..=3).all(|i| over[i].ink == Ink::Action));
        // Kept at rest after the turn; never more than the rim holds.
        assert_eq!(lit(&ticks(&reading(Phase::Idle, 2), &m, 60)), vec![(0, Ink::Agent), (1, Ink::Action), (2, Ink::Action)]);
        assert_eq!(lit(&ticks(&reading(Phase::Idle, 500), &m, 12)).len(), 12);
    }

    #[test]
    fn the_step_counter_clears_at_the_next_turn() {
        let t0 = Instant::now();
        let mut s = Steps::default();
        s.track(Phase::Idle, t0);
        s.track(Phase::Thinking, t0);
        assert_eq!(s, Steps { count: 0, turn: Some(t0) });
        s.tool(t0);
        s.tool(t0);
        // An ask or a dictation within the turn keeps it.
        s.track(Phase::Alert, t0);
        s.track(Phase::Listening, t0);
        s.track(Phase::Thinking, t0 + Duration::from_secs(3));
        s.tool(t0);
        assert_eq!(s, Steps { count: 3, turn: Some(t0) });
        // The turn ends: the calls stay to be counted.
        s.track(Phase::Idle, t0);
        assert_eq!(s, Steps { count: 3, turn: None });
        // The next turn clears them.
        let t1 = t0 + Duration::from_secs(60);
        s.track(Phase::Thinking, t1);
        assert_eq!(s, Steps { count: 0, turn: Some(t1) });
        // A tool call the shell saw before the turn's state starts the turn itself.
        let mut s = Steps { count: 7, turn: None };
        s.tool(t1);
        s.track(Phase::Thinking, t1);
        assert_eq!(s, Steps { count: 1, turn: Some(t1) });
    }

    #[test]
    fn the_wedge_dips_three_times_then_holds() {
        let samples: Vec<f32> = (0..500).map(|k| wedge_alpha(k as f32 * 0.01, false)).collect();
        let dips = samples.windows(2).filter(|w| w[0] >= 0.5 && w[1] < 0.5).count();
        assert_eq!(dips, PULSES);
        assert_eq!(wedge_alpha(0.0, false), 1.0);
        assert!(samples[200..].iter().all(|a| *a == 1.0));
        // Still: held at once.
        assert!((0..300).all(|k| wedge_alpha(k as f32 * 0.01, true) == 1.0));
    }

    #[test]
    fn tick_geometry() {
        for size in [76.0, 44.0, 16.0] {
            let g = geometry(size);
            let c = size / 2.0;
            // Tick 0 points straight up; a quarter of the rim on is three o'clock.
            let ((x0, y0), (x1, y1)) = tick_line(&g, size, 0, 1.0);
            assert!((x0 - c).abs() < 1e-3 && (x1 - c).abs() < 1e-3);
            assert!((y0 - (c - g.r_out)).abs() < 1e-3 && y1 > y0);
            assert!((y1 - y0 - g.max_len).abs() < 1e-3);
            let ((x0, y0), (x1, _)) = tick_line(&g, size, g.n / 4, 1.0);
            assert!((y0 - c).abs() < 1e-3 && (x0 - (c + g.r_out)).abs() < 1e-3 && x1 < x0);
            // Length scales inward; every tick stays in the box and outside the track.
            let r = |p: (f32, f32)| ((p.0 - c).powi(2) + (p.1 - c).powi(2)).sqrt();
            for i in 0..g.n {
                for len in [0.0, 0.5, 1.0] {
                    let (a, b) = tick_line(&g, size, i, len);
                    assert!((r(a) - g.r_out).abs() < 1e-3);
                    assert!((r(a) - r(b) - g.max_len * len).abs() < 1e-3);
                    assert!(r(b) > g.track_r + g.width);
                    assert!([a.0, a.1, b.0, b.1].iter().all(|v| *v >= 0.0 && *v <= size));
                }
            }
        }
        assert_eq!(geometry(76.0).n, 60);
        assert_eq!(geometry(16.0).n, 12);
        assert_eq!(geometry(16.0).track_r, 0.0);
    }

    #[test]
    fn the_track_shows_the_turns_time() {
        let r = reading(Phase::Thinking, 0);
        let a = arcs(&r, &Motion { elapsed: 15.0, ..Default::default() }, None);
        assert_eq!(a.len(), 2);
        assert_eq!((a[1].from, a[1].to, a[1].ink), (0.0, 0.25, Ink::Agent));
        // One lap a minute.
        assert_eq!(arcs(&r, &Motion { elapsed: 75.0, ..Default::default() }, None)[1].to, 0.25);
        assert_eq!(r.label().as_deref(), Some("0:14"));
        assert_eq!(clock(754), "12:34");
        assert_eq!(reading(Phase::Idle, 0).label(), None);
        // The wedge's span on the track.
        let w = arcs(&reading(Phase::Alert, 0), &Motion { since: 9.0, ..Default::default() }, None);
        assert_eq!((w[1].from, w[1].to, w[1].ink, w[1].alpha), (-1.0 / 12.0, 1.0 / 12.0, Ink::Alert, 1.0));
    }

    #[test]
    fn the_reading_in_words() {
        if crate::i18n::lang() != crate::i18n::Lang::En {
            return;
        }
        assert_eq!(Reading { phase: Phase::Thinking, tools: 3, secs: Some(14) }.words(), "Thinking · 14 s · 3 tools");
        assert_eq!(Reading { phase: Phase::Thinking, tools: 1, secs: Some(2) }.words(), "Thinking · 2 s · 1 tool");
        assert_eq!(Reading { phase: Phase::Idle, tools: 0, secs: None }.words(), "Idle");
        assert_eq!(Reading { phase: Phase::Idle, tools: 4, secs: None }.words(), "Idle · 4 tools");
        assert_eq!(Reading { phase: Phase::Alert, tools: 0, secs: Some(30) }.words(), "Needs you · 30 s");
    }

    #[test]
    fn the_comet_follows_the_stream() {
        assert_eq!(comet_speed(0.0), 0.5);
        assert!(comet_speed(150.0) > comet_speed(0.0));
        assert_eq!(comet_speed(10_000.0), comet_speed(300.0));
    }

    #[test]
    fn frame_caps() {
        assert!(frame_period(Tier::Full) >= Duration::from_millis(1000 / 31));
        assert!(frame_period(Tier::Lean) >= Duration::from_millis(1000 / 8));
    }

    #[test]
    fn rest_asks_for_no_frames() {
        let mut orb = Orb::new();
        orb.track(Mode::Idle);
        let _ = orb.dial(Mode::Idle, 76.0, None);
        assert!(!orb.animating(1.0 / 60.0));
        assert_eq!(orb.next_frame(), None);
        let _ = orb.dial(Mode::Offline, 76.0, None);
        assert_eq!(orb.next_frame(), None);
        // Working: frames on the dial's own capped pace (or once a second when still), never vsync.
        orb.track(Mode::Thinking);
        let _ = orb.dial(Mode::Thinking, 76.0, None);
        assert!(!orb.animating(1.0 / 60.0));
        let next = orb.next_frame().expect("a thinking dial moves");
        assert!(next > Instant::now() && next <= Instant::now() + Duration::from_secs(1));
    }

    #[test]
    fn every_face_fits_inside_the_track() {
        let size = 76.0;
        let g = geometry(size);
        let pitch = face_pitch(size);
        for mask in [Mask::Digits(88), Mask::Digits(7), Mask::Letter('M'), Mask::Letter('W'), Mask::Rec, Mask::Note, Mask::Check] {
            let cells = mask.cells();
            assert!(!cells.is_empty(), "{mask:?}");
            for (i, j) in cells {
                let d = ((i as f32 * pitch).powi(2) + (j as f32 * pitch).powi(2)).sqrt();
                assert!(d + pitch < g.track_r, "{mask:?} ({i}, {j}) runs into the track");
            }
        }
        // Two digits side by side with a column between them.
        assert!(Mask::Digits(10).cells().iter().all(|(i, _)| *i != 0));
    }

    #[test]
    fn a_face_fills_the_track_and_only_a_needs_you_face_is_red() {
        let face = Face { mask: Mask::Blank, ring: Some(0.4), red: false };
        let a = arcs(&reading(Phase::Idle, 0), &Motion::default(), Some(&face));
        assert_eq!((a[1].to, a[1].ink), (0.4, Ink::Base));
        let red = arcs(&reading(Phase::Idle, 0), &Motion::default(), Some(&Face { red: true, ..face }));
        assert_eq!(red[1].ink, Ink::Alert);
    }

    #[test]
    fn a_still_face_asks_for_no_frames() {
        let mut orb = Orb::new();
        let face = Face { mask: Mask::Digits(25), ring: Some(0.4), red: false };
        let _ = orb.dial(Mode::Idle, 76.0, Some(face));
        assert!(orb.animating(1.0 / 60.0));
        for _ in 0..40 {
            orb.last -= Duration::from_millis(100);
            let _ = orb.dial(Mode::Idle, 76.0, Some(face));
        }
        assert!(!orb.animating(1.0 / 60.0));
        assert_eq!(orb.next_frame(), None);
        // A new digit steps in place without frames.
        let _ = orb.dial(Mode::Idle, 76.0, Some(Face { mask: Mask::Digits(24), ..face }));
        assert!(!orb.animating(1.0 / 60.0));
    }
}
