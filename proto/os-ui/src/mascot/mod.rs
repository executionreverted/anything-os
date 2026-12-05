//! The companion: the agent drawn as a small dot-matrix character in the dock's orb well (Nib, a critter
//! whose antenna light carries the state, or Oru, a three-eyed alien), or the classic dial (`Orb`,
//! os-shell orb.rs). Settings > Appearance picks it (settings.json `"companion"`), and whether its
//! replies show in a dot speech bubble (`"companion_bubble"`, speech.rs).
//!
//! The art lives in two frame tables (nib.txt, oru.txt) in a small text format:
//!
//! ```text
//! character <name> <width> <height> base=<row>
//! state <name> loop|once [move] still=<frame> accent=agent|action|alert base=ink|faint
//! frame <ms> [tween=<ms>]
//! |<width cells>|            one line per row, <height> rows
//! ```
//!
//! Cells: ` ` no dot, `.` an off dot, `1` `2` `3` the base colour faint / mid / full, `a` `b` `c` the
//! accent colour faint / mid / full. Colour is a role: ink (faint ink when offline) by default, agent blue
//! only while the agent is active, action orange when it needs the user, alert red on an error.
//!
//! A frame shows for `ms` in all; during its last `tween` ms (default 70% of `ms`, at most 120) every
//! dot eases (smoothstep) from its colour to its colour in the next frame, so features move with their
//! intensity spread over neighbouring dots instead of jumping. A `loop` state wraps from its last frame
//! into its first the same way; a `once` state holds its last frame. `still` is the frame shown with
//! reduced motion or turbo. A state change cross-fades from what was on screen over `CROSSFADE`.
//! Every frame of a character has the same grid and its feet on the `base` row, except in states
//! marked `move` (a hop); the tests hold the tables to that.
//!
//! Cost: one quad per dot (at most 156), painted on a grid whose origin and pitch are snapped to device
//! pixels once. The player asks for frames only while a tween or a cross-fade runs (30 fps on Full,
//! 15 on Lean); between tweens it sleeps until the next one starts and a held frame costs nothing.
use crate::look::{look, Tier};
use crate::style;
use gpui::{canvas, fill, point, px, size, Bounds, IntoElement, Rgba, Styled};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

pub mod speech;

/// settings.json keys.
pub const KEY: &str = "companion";
pub const BUBBLE_KEY: &str = "companion_bubble";

/// How long a state change cross-fades.
pub const CROSSFADE: Duration = Duration::from_millis(120);
/// The dot's diameter as a share of the pitch (the bar glyphs' 2 of 3 px).
const DOT: f32 = 0.68;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    Idle,
    Listening,
    Thinking,
    Working,
    Speaking,
    Permission,
    Error,
    Offline,
    Sleeping,
    Done,
}

impl State {
    pub const ALL: [State; 10] = [
        State::Idle,
        State::Listening,
        State::Thinking,
        State::Working,
        State::Speaking,
        State::Permission,
        State::Error,
        State::Offline,
        State::Sleeping,
        State::Done,
    ];

    pub fn key(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Listening => "listening",
            State::Thinking => "thinking",
            State::Working => "working",
            State::Speaking => "speaking",
            State::Permission => "permission",
            State::Error => "error",
            State::Offline => "offline",
            State::Sleeping => "sleeping",
            State::Done => "done",
        }
    }

    pub fn parse(s: &str) -> Option<State> {
        State::ALL.into_iter().find(|st| st.key() == s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accent {
    Agent,
    Action,
    Alert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    Ink,
    Faint,
}

/// One dot: 0 none, 1 off, 2..=4 the base colour faint / mid / full, 5..=7 the accent colour.
pub type Cell = u8;

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub cells: Vec<Cell>,
    pub ms: u32,
    pub tween: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Anim {
    pub frames: Vec<Frame>,
    pub looped: bool,
    pub moves: bool,
    pub still: usize,
    pub accent: Accent,
    pub base: Base,
}

impl Anim {
    pub fn total(&self) -> u64 {
        self.frames.iter().map(|f| f.ms as u64).sum()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sprite {
    pub name: String,
    pub w: usize,
    pub h: usize,
    pub base_row: usize,
    anims: Vec<Anim>,
}

impl Sprite {
    pub fn anim(&self, s: State) -> &Anim {
        &self.anims[s as usize]
    }

    /// Parses a frame table (the format in the module doc). Every state must be there.
    pub fn parse(text: &str) -> Result<Sprite, String> {
        let mut head: Option<(String, usize, usize, usize)> = None;
        let mut anims: Vec<Option<Anim>> = vec![None; State::ALL.len()];
        let mut cur: Option<State> = None;
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim_end();
            let err = |m: &str| format!("line {}: {m}", n + 1);
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(row) = line.strip_prefix('|') {
                let (_, w, h, _) = head.as_ref().ok_or_else(|| err("a row before `character`"))?;
                let row = row.strip_suffix('|').ok_or_else(|| err("a row must end with |"))?;
                let anim = cur.and_then(|s| anims[s as usize].as_mut()).ok_or_else(|| err("a row outside a state"))?;
                let frame = anim.frames.last_mut().ok_or_else(|| err("a row before `frame`"))?;
                if row.chars().count() != *w {
                    return Err(err(&format!("row is {} wide, not {w}", row.chars().count())));
                }
                if frame.cells.len() >= w * h {
                    return Err(err("too many rows"));
                }
                for c in row.chars() {
                    frame.cells.push(match c {
                        ' ' => 0,
                        '.' => 1,
                        '1' => 2,
                        '2' => 3,
                        '3' => 4,
                        'a' => 5,
                        'b' => 6,
                        'c' => 7,
                        _ => return Err(err(&format!("unknown cell {c:?}"))),
                    });
                }
                continue;
            }
            let mut words = line.split_whitespace();
            let kv = |w: &str, key: &str| w.strip_prefix(key).and_then(|v| v.strip_prefix('=')).map(str::to_string);
            match words.next() {
                Some("character") => {
                    let name = words.next().ok_or_else(|| err("no name"))?.to_string();
                    let w: usize = words.next().and_then(|v| v.parse().ok()).ok_or_else(|| err("no width"))?;
                    let h: usize = words.next().and_then(|v| v.parse().ok()).ok_or_else(|| err("no height"))?;
                    let base = words.next().and_then(|v| kv(v, "base")).and_then(|v| v.parse().ok()).ok_or_else(|| err("no base="))?;
                    if w == 0 || h == 0 || base >= h {
                        return Err(err("bad size"));
                    }
                    head = Some((name, w, h, base));
                }
                Some("state") => {
                    let st = words.next().and_then(State::parse).ok_or_else(|| err("unknown state"))?;
                    let mut a = Anim { frames: Vec::new(), looped: false, moves: false, still: 0, accent: Accent::Agent, base: Base::Ink };
                    for w in words {
                        match w {
                            "loop" => a.looped = true,
                            "once" => a.looped = false,
                            "move" => a.moves = true,
                            _ => {
                                if let Some(v) = kv(w, "still") {
                                    a.still = v.parse().map_err(|_| err("bad still="))?;
                                } else if let Some(v) = kv(w, "accent") {
                                    a.accent = match v.as_str() {
                                        "agent" => Accent::Agent,
                                        "action" => Accent::Action,
                                        "alert" => Accent::Alert,
                                        _ => return Err(err("bad accent=")),
                                    };
                                } else if let Some(v) = kv(w, "base") {
                                    a.base = match v.as_str() {
                                        "ink" => Base::Ink,
                                        "faint" => Base::Faint,
                                        _ => return Err(err("bad base=")),
                                    };
                                } else {
                                    return Err(err(&format!("unknown flag {w}")));
                                }
                            }
                        }
                    }
                    if anims[st as usize].is_some() {
                        return Err(err("state twice"));
                    }
                    anims[st as usize] = Some(a);
                    cur = Some(st);
                }
                Some("frame") => {
                    let ms: u32 = words.next().and_then(|v| v.parse().ok()).filter(|m| *m > 0).ok_or_else(|| err("no ms"))?;
                    let tween = match words.next() {
                        Some(w) => kv(w, "tween").and_then(|v| v.parse::<u32>().ok()).ok_or_else(|| err("bad tween="))?,
                        None => (ms * 7 / 10).min(120),
                    };
                    let anim = cur.and_then(|s| anims[s as usize].as_mut()).ok_or_else(|| err("a frame outside a state"))?;
                    anim.frames.push(Frame { cells: Vec::new(), ms, tween: tween.min(ms) });
                }
                _ => return Err(err("unknown line")),
            }
        }
        let (name, w, h, base_row) = head.ok_or("no `character` line")?;
        let mut out = Vec::new();
        for (i, a) in anims.into_iter().enumerate() {
            let a = a.ok_or_else(|| format!("state {} missing", State::ALL[i].key()))?;
            if a.frames.is_empty() || a.frames.iter().any(|f| f.cells.len() != w * h) {
                return Err(format!("state {}: a frame without {h} rows", State::ALL[i].key()));
            }
            if a.still >= a.frames.len() {
                return Err(format!("state {}: still= past its frames", State::ALL[i].key()));
            }
            out.push(a);
        }
        Ok(Sprite { name, w, h, base_row, anims: out })
    }
}

/// The characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Character {
    Nib,
    Oru,
}

pub const NIB_SRC: &str = include_str!("nib.txt");
pub const ORU_SRC: &str = include_str!("oru.txt");

/// A character's frame table, parsed once (the tests hold both tables valid).
pub fn sprite(c: Character) -> &'static Sprite {
    static NIB: OnceLock<Sprite> = OnceLock::new();
    static ORU: OnceLock<Sprite> = OnceLock::new();
    match c {
        Character::Nib => NIB.get_or_init(|| Sprite::parse(NIB_SRC).expect("nib.txt")),
        Character::Oru => ORU.get_or_init(|| Sprite::parse(ORU_SRC).expect("oru.txt")),
    }
}

/// What the dock shows for the agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Companion {
    #[default]
    Nib,
    Oru,
    /// The classic dial (os-shell orb.rs).
    Orb,
}

impl Companion {
    pub const ALL: [Companion; 3] = [Companion::Nib, Companion::Oru, Companion::Orb];

    pub fn key(self) -> &'static str {
        match self {
            Companion::Nib => "nib",
            Companion::Oru => "oru",
            Companion::Orb => "orb",
        }
    }

    pub fn parse(s: &str) -> Option<Companion> {
        Companion::ALL.into_iter().find(|c| c.key() == s)
    }

    pub fn character(self) -> Option<Character> {
        match self {
            Companion::Nib => Some(Character::Nib),
            Companion::Oru => Some(Character::Oru),
            Companion::Orb => None,
        }
    }
}

/// The companion settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prefs {
    pub companion: Companion,
    /// Replies show in the speech bubble (speech.rs) instead of the conversation panel popping up.
    pub bubble: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { companion: Companion::default(), bubble: true }
    }
}

impl Prefs {
    pub fn from_value(v: &Value) -> Prefs {
        Prefs {
            companion: v[KEY].as_str().and_then(Companion::parse).unwrap_or_default(),
            bubble: v[BUBBLE_KEY].as_bool().unwrap_or(true),
        }
    }
}

fn settings_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/os/settings.json"))
}

/// The companion settings, read again only when settings.json changed (one stat per call). A change
/// redraws every window (look.rs `watch`), so the dock follows Settings at once.
pub fn prefs() -> Prefs {
    static CACHE: Mutex<Option<(Option<SystemTime>, Prefs)>> = Mutex::new(None);
    let path = settings_path();
    let stamp = path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((s, p)) = *cache {
        if s == stamp {
            return p;
        }
    }
    let v = path.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let p = Prefs::from_value(&v);
    *cache = Some((stamp, p));
    p
}

pub fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Where an animation is `t` ms after it began.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pos {
    pub frame: usize,
    /// The frame being blended into, and how far (0..1, eased).
    pub next: Option<usize>,
    pub s: f32,
    /// Ms until the picture changes by itself: Some(0) while a tween runs, None when it never will.
    pub wait: Option<u64>,
}

pub fn position(a: &Anim, t: u64) -> Pos {
    position_at(a, t, 0)
}

fn position_at(a: &Anim, t: u64, depth: usize) -> Pos {
    let total = a.total().max(1);
    let n = a.frames.len();
    if !a.looped && t >= total - a.frames[n - 1].ms as u64 {
        return Pos { frame: n - 1, next: None, s: 0.0, wait: None };
    }
    let t = if a.looped { t % total } else { t };
    let mut start = 0u64;
    for (k, f) in a.frames.iter().enumerate() {
        let end = start + f.ms as u64;
        if t < end {
            let u = t - start;
            let tween_at = (f.ms - f.tween) as u64;
            let next = if a.looped { Some((k + 1) % n) } else { (k + 1 < n).then_some(k + 1) };
            // A tween into an identical frame changes nothing: skip to the next change.
            let same = next.map_or(true, |j| a.frames[j].cells == f.cells);
            return if f.tween > 0 && u >= tween_at && !same {
                let s = smoothstep((u - tween_at) as f32 / f.tween as f32);
                Pos { frame: k, next, s, wait: Some(0) }
            } else if u < tween_at && !same {
                Pos { frame: k, next: None, s: 0.0, wait: Some(tween_at - u) }
            } else if !same {
                // No tween: the next frame cuts in at this one's end.
                Pos { frame: k, next: None, s: 0.0, wait: Some(end - t) }
            } else {
                // The next frame is the same picture: the change is the first one after it.
                let after = if next.is_some() && depth < n { position_at(a, if a.looped { end % total } else { end }, depth + 1).wait } else { None };
                Pos { frame: k, next: None, s: 0.0, wait: after.map(|w| w + (end - t)) }
            };
        }
        start = end;
    }
    Pos { frame: n - 1, next: None, s: 0.0, wait: None }
}

/// The colours of the roles, for one animation in the current theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub off: Rgba,
    pub base: Rgba,
    pub accent: Rgba,
}

impl Palette {
    pub fn of(a: &Anim) -> Palette {
        let t = style::tokens();
        Palette {
            off: gpui::rgb(t.dot_off),
            base: gpui::rgb(match a.base {
                Base::Ink => t.ink,
                Base::Faint => t.ink3,
            }),
            accent: gpui::rgb(match a.accent {
                Accent::Agent => t.agent,
                Accent::Action => t.action,
                Accent::Alert => t.needs,
            }),
        }
    }

    pub fn color(&self, c: Cell) -> Rgba {
        const LEVEL: [f32; 3] = [0.33, 0.62, 1.0];
        match c {
            0 => Rgba { a: 0.0, ..self.off },
            1 => self.off,
            2..=4 => mix(self.off, self.base, LEVEL[(c - 2) as usize]),
            _ => mix(self.off, self.accent, LEVEL[(c.min(7) - 5) as usize]),
        }
    }
}

pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    Rgba { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }
}

/// Every dot's colour of `a` at `t` ms (`still`: its reduce-motion frame).
pub fn colors(a: &Anim, t: u64, still: bool) -> Vec<Rgba> {
    colors_in(a, t, still, &Palette::of(a))
}

/// [`colors`] in a palette of the caller's (a tile's own dots: os-genui's tossed coin and dice).
pub fn colors_in(a: &Anim, t: u64, still: bool, pal: &Palette) -> Vec<Rgba> {
    if still {
        return a.frames[a.still].cells.iter().map(|c| pal.color(*c)).collect();
    }
    let p = position(a, t);
    let from = &a.frames[p.frame].cells;
    match p.next {
        Some(j) if p.s > 0.0 => from.iter().zip(&a.frames[j].cells).map(|(x, y)| mix(pal.color(*x), pal.color(*y), p.s)).collect(),
        _ => from.iter().map(|c| pal.color(*c)).collect(),
    }
}

/// How often a frame is drawn while something moves: 30 fps on Full, 15 on Lean.
pub fn frame_period(tier: Tier) -> Duration {
    match tier {
        Tier::Full => Duration::from_millis(33),
        Tier::Lean => Duration::from_millis(66),
    }
}

/// Plays one character: the state's animation from when it began, cross-fading from the last picture
/// on a change.
pub struct Player {
    character: Character,
    state: State,
    since: Instant,
    fade: Option<(Vec<Rgba>, Instant)>,
    last: Vec<Rgba>,
    last_paint: Instant,
}

impl Player {
    pub fn new(character: Character, now: Instant) -> Self {
        Player { character, state: State::Idle, since: now, fade: None, last: Vec::new(), last_paint: now }
    }

    pub fn character(&self) -> Character {
        self.character
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Switches the state (a new one starts from its first frame, faded in from the picture shown).
    pub fn set(&mut self, state: State, now: Instant) {
        if state != self.state {
            if !self.last.is_empty() {
                self.fade = Some((std::mem::take(&mut self.last), now));
            }
            self.state = state;
            self.since = now;
        }
    }

    fn still() -> bool {
        let l = look();
        l.reduce_motion || l.turbo
    }

    /// The picture at `now`.
    pub fn colors(&mut self, now: Instant) -> Vec<Rgba> {
        let still = Self::still();
        let a = sprite(self.character).anim(self.state);
        let t = now.saturating_duration_since(self.since).as_millis() as u64;
        let mut out = colors(a, t, still);
        match &self.fade {
            Some((from, at)) if !still && now.saturating_duration_since(*at) < CROSSFADE && from.len() == out.len() => {
                let s = smoothstep(now.saturating_duration_since(*at).as_secs_f32() / CROSSFADE.as_secs_f32());
                for (o, f) in out.iter_mut().zip(from) {
                    *o = mix(*f, *o, s);
                }
            }
            _ => self.fade = None,
        }
        self.last = out.clone();
        self.last_paint = now;
        out
    }

    /// When the next frame is due (None: the picture holds until the state changes).
    pub fn next_frame(&self, now: Instant) -> Option<Instant> {
        if Self::still() {
            return None;
        }
        let soon = now + Duration::from_millis(1);
        let every = (self.last_paint + frame_period(look().tier)).max(soon);
        if self.fade.as_ref().is_some_and(|(_, at)| now.saturating_duration_since(*at) < CROSSFADE) {
            return Some(every);
        }
        let a = sprite(self.character).anim(self.state);
        let t = now.saturating_duration_since(self.since).as_millis() as u64;
        match position(a, t).wait? {
            0 => Some(every),
            ms => Some((now + Duration::from_millis(ms)).max(soon)),
        }
    }
}

/// The dots of a `w` x `h` sprite centred in a `side` px square (inside its inscribed circle, the well):
/// the pitch and the origin are rounded to device pixels once, so every state sits on the same grid.
pub fn view(w: usize, h: usize, colors: Vec<Rgba>, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b: Bounds<gpui::Pixels>, _, window, _| {
            let s = window.scale_factor();
            let (pitch, dot, ox, oy) = grid(w, h, side * s, f32::from(b.origin.x) * s, f32::from(b.origin.y) * s);
            let r = px(dot / s / 2.0);
            // The well is round: dots whose square corner would leave its face are not drawn.
            let (cx, cy, reach) = (f32::from(b.origin.x) * s + side * s / 2.0, f32::from(b.origin.y) * s + side * s / 2.0, side * s / 2.0 - dot);
            for (i, c) in colors.iter().enumerate() {
                if c.a <= 0.0 {
                    continue;
                }
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let (dx, dy) = (ox + x * pitch + dot / 2.0 - cx, oy + y * pitch + dot / 2.0 - cy);
                if dx * dx + dy * dy > reach * reach {
                    continue;
                }
                let o = point(px((ox + x * pitch) / s), px((oy + y * pitch) / s));
                window.paint_quad(fill(Bounds::new(o, size(px(dot / s), px(dot / s))), *c).corner_radii(r));
            }
        },
    )
    .flex_none()
    .size(px(side))
}

/// Device-pixel grid for a sprite in a square `side` device px wide at (`x`, `y`): (pitch, dot, origin x, origin y).
pub fn grid(w: usize, h: usize, side: f32, x: f32, y: f32) -> (f32, f32, f32, f32) {
    let pitch = (side * 0.84 / w.max(h) as f32).floor().max(2.0);
    let dot = (pitch * DOT).round().max(1.0);
    let span = |n: usize| pitch * (n as f32 - 1.0) + dot;
    ((pitch), dot, (x + (side - span(w)) / 2.0).round(), (y + (side - span(h)) / 2.0).round())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(c: Cell) -> bool {
        c >= 2
    }

    #[test]
    fn both_tables_parse_with_every_state_and_one_grid() {
        for c in [Character::Nib, Character::Oru] {
            let s = sprite(c);
            for st in State::ALL {
                let a = s.anim(st);
                assert!(!a.frames.is_empty(), "{} {}", s.name, st.key());
                for f in &a.frames {
                    assert_eq!(f.cells.len(), s.w * s.h, "{} {}", s.name, st.key());
                    assert!(f.tween <= f.ms);
                }
            }
        }
        assert_eq!((sprite(Character::Nib).w, sprite(Character::Nib).h), (12, 11));
        assert_eq!((sprite(Character::Oru).w, sprite(Character::Oru).h), (12, 13));
    }

    /// The feet stay on the base row and the sprite never slides sideways by more than a dot between
    /// keyframes (a loop's last into its first too), except in states marked `move`.
    #[test]
    fn frames_keep_their_anchor() {
        for c in [Character::Nib, Character::Oru] {
            let s = sprite(c);
            for st in State::ALL {
                let a = s.anim(st);
                let bbox = |f: &Frame| {
                    let pts: Vec<(usize, usize)> = f.cells.iter().enumerate().filter(|(_, c)| lit(**c)).map(|(i, _)| (i % s.w, i / s.w)).collect();
                    let (x0, x1) = (pts.iter().map(|p| p.0).min().unwrap(), pts.iter().map(|p| p.0).max().unwrap());
                    let y1 = pts.iter().map(|p| p.1).max().unwrap();
                    (x0 + x1, y1)
                };
                let boxes: Vec<_> = a.frames.iter().map(bbox).collect();
                if a.moves {
                    continue;
                }
                for (k, (_, base)) in boxes.iter().enumerate() {
                    assert_eq!(*base, s.base_row, "{} {} frame {k}: off the base row", s.name, st.key());
                }
                let n = boxes.len();
                let pairs = (0..n.saturating_sub(1)).map(|k| (k, k + 1)).chain(a.looped.then_some((n - 1, 0)));
                for (i, j) in pairs {
                    let d = boxes[i].0.abs_diff(boxes[j].0);
                    assert!(d <= 2, "{} {} {i}->{j}: the centre moves {} dots", s.name, st.key(), d as f32 / 2.0);
                }
            }
        }
    }

    #[test]
    fn parser_reads_the_format_and_rejects_bad_tables() {
        let mut t = String::from("character t 2 1 base=0\n");
        for st in State::ALL {
            t.push_str(&format!("state {} loop still=0 accent=action base=faint\nframe 100\n|.3|\nframe 50 tween=10\n|a |\n", st.key()));
        }
        let s = Sprite::parse(&t).unwrap();
        let a = s.anim(State::Error);
        assert_eq!(a.frames[0], Frame { cells: vec![1, 4], ms: 100, tween: 70 });
        assert_eq!(a.frames[1], Frame { cells: vec![5, 0], ms: 50, tween: 10 });
        assert_eq!((a.looped, a.accent, a.base), (true, Accent::Action, Base::Faint));
        assert!(Sprite::parse(&t.replace("|.3|", "|.33|")).unwrap_err().contains("wide"));
        assert!(Sprite::parse(&t.replace("|.3|", "|.x|")).unwrap_err().contains("unknown cell"));
        assert!(Sprite::parse(&t.replace("state done", "state idle")).unwrap_err().contains("twice"));
        let missing: String = t.lines().take_while(|l| !l.starts_with("state done")).map(|l| format!("{l}\n")).collect();
        assert!(Sprite::parse(&missing).unwrap_err().contains("done missing"));
    }

    fn anim(looped: bool, frames: &[(u32, u32, u8)]) -> Anim {
        Anim {
            frames: frames.iter().map(|(ms, tw, c)| Frame { cells: vec![*c], ms: *ms, tween: *tw }).collect(),
            looped,
            moves: false,
            still: 0,
            accent: Accent::Agent,
            base: Base::Ink,
        }
    }

    #[test]
    fn position_holds_then_tweens_and_reports_the_next_deadline() {
        let a = anim(true, &[(1000, 100, 2), (200, 100, 4)]);
        // Held: nothing to draw until the tween starts at 900 ms.
        assert_eq!(position(&a, 0), Pos { frame: 0, next: None, s: 0.0, wait: Some(900) });
        assert_eq!(position(&a, 850).wait, Some(50));
        // Tweening: every frame, eased.
        let p = position(&a, 950);
        assert_eq!((p.frame, p.next, p.wait), (0, Some(1), Some(0)));
        assert!((p.s - 0.5).abs() < 1e-6);
        // The loop's last frame blends into the first.
        let p = position(&a, 1150);
        assert_eq!((p.frame, p.next), (1, Some(0)));
        assert_eq!(position(&a, 1200).frame, 0);
        // A once animation rests on its last frame: no more frames.
        let b = anim(false, &[(100, 50, 2), (300, 0, 4)]);
        assert_eq!(position(&b, 60).wait, Some(0));
        assert_eq!(position(&b, 100), Pos { frame: 1, next: None, s: 0.0, wait: None });
        assert_eq!(position(&b, 10_000).wait, None);
        // A tween into an identical frame is no change: wait for the next real one.
        let c = anim(true, &[(500, 100, 2), (500, 100, 2), (100, 50, 4)]);
        assert_eq!(position(&c, 0).wait, Some(900));
    }

    #[test]
    fn idle_rests_between_blinks() {
        // Zero work at rest: the idle animation asks for nothing for seconds at a time.
        for c in [Character::Nib, Character::Oru] {
            let a = sprite(c).anim(State::Idle);
            assert!(position(a, 0).wait.unwrap() > 4000, "{c:?}");
            for st in [State::Permission, State::Error, State::Offline, State::Done] {
                let a = sprite(c).anim(st);
                assert_eq!(position(a, a.total() + 5).wait, None, "{c:?} {st:?} must come to rest");
            }
        }
    }

    #[test]
    fn grid_snaps_once_and_centres() {
        let (pitch, dot, ox, oy) = grid(12, 11, 76.0, 10.3, 20.0);
        assert_eq!((pitch, dot), (5.0, 3.0));
        assert_eq!(ox, ox.round());
        assert_eq!(oy, oy.round());
        // Centred: equal room both sides (within the rounding).
        let span = pitch * 11.0 + dot;
        assert!(((ox - 10.3) - (76.0 - span - (ox - 10.3))).abs() <= 1.0);
        // Device pixels at 2x: twice the pitch, never fractional.
        let (p2, d2, _, _) = grid(12, 13, 152.0, 0.0, 0.0);
        assert_eq!((p2, d2), (9.0, 6.0));
    }

    /// The per-frame work outside the GPU: `cargo test --release -- --ignored paint_cost --nocapture`.
    #[test]
    #[ignore]
    fn paint_cost() {
        for c in [Character::Nib, Character::Oru] {
            let s = sprite(c);
            let a = s.anim(State::Speaking);
            let n = 30_000u64;
            let t0 = std::time::Instant::now();
            let mut lit = 0usize;
            for i in 0..n {
                lit += colors(a, i * 33 % a.total(), false).iter().filter(|c| c.a > 0.0).count();
            }
            let per = t0.elapsed().as_secs_f64() * 1e6 / n as f64;
            println!("{:?}: {:.1} us a frame on the CPU, {} quads a frame", c, per, lit as u64 / n);
        }
    }

    /// Only off dots may fall outside the round well; a lit one never does (at the closed and the open
    /// dock's sizes, 1x and 2x).
    #[test]
    fn lit_dots_stay_inside_the_well() {
        for c in [Character::Nib, Character::Oru] {
            let s = sprite(c);
            for side in [76.0, 44.0, 152.0, 88.0] {
                let (pitch, dot, ox, oy) = grid(s.w, s.h, side, 0.0, 0.0);
                let reach = side / 2.0 - dot;
                for st in State::ALL {
                    for f in &s.anim(st).frames {
                        for (i, cell) in f.cells.iter().enumerate() {
                            let (dx, dy) = (ox + (i % s.w) as f32 * pitch + dot / 2.0 - side / 2.0, oy + (i / s.w) as f32 * pitch + dot / 2.0 - side / 2.0);
                            assert!(!lit(*cell) || dx * dx + dy * dy <= reach * reach, "{} {} at {side}: dot {i} leaves the well", s.name, st.key());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn prefs_read_with_defaults() {
        assert_eq!(Prefs::from_value(&Value::Null), Prefs { companion: Companion::Nib, bubble: true });
        let v = serde_json::json!({ "companion": "oru", "companion_bubble": false });
        assert_eq!(Prefs::from_value(&v), Prefs { companion: Companion::Oru, bubble: false });
        assert_eq!(Prefs::from_value(&serde_json::json!({ "companion": "cat" })).companion, Companion::Nib);
        for c in Companion::ALL {
            assert_eq!(Companion::parse(c.key()), Some(c));
        }
    }
}
