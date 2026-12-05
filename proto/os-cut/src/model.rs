//! The edit model: one main track of clips (each a range of a source at a speed) and the effects
//! over the whole cut (aspect, rotation, fades, the texts over the picture, the sound). Every change goes through `Doc`,
//! which keeps the undo and redo stacks as whole snapshots (a cut is small).
use std::path::PathBuf;

/// The shortest a clip may become, in timeline seconds.
pub const MIN_LEN: f64 = 0.1;
/// The speed range the edit list accepts (the meter steps through it).
pub const SPEED_MIN: f64 = 0.5;
pub const SPEED_MAX: f64 = 2.0;
/// The longest fade, in seconds.
pub const FADE_MAX: f64 = 10.0;
/// Undo steps kept.
const UNDO_KEPT: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    /// Stable across edits (the timeline animates clips by it).
    pub id: u64,
    /// Index into the editor's sources.
    pub source: usize,
    /// The source range, in source seconds.
    pub src_in: f64,
    pub src_out: f64,
    pub speed: f64,
}

impl Clip {
    /// Its length on the timeline.
    pub fn len(&self) -> f64 {
        (self.src_out - self.src_in) / self.speed
    }

    /// The source time at an offset into the clip (timeline seconds).
    pub fn source_at(&self, offset: f64) -> f64 {
        (self.src_in + offset * self.speed).clamp(self.src_in, self.src_out)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Aspect {
    #[default]
    Source,
    Wide,
    Tall,
    Square,
}

impl Aspect {
    pub const ALL: [Aspect; 4] = [Aspect::Source, Aspect::Wide, Aspect::Tall, Aspect::Square];

    /// Width : height, or none for the source's own.
    pub fn ratio(self) -> Option<(u32, u32)> {
        match self {
            Aspect::Source => None,
            Aspect::Wide => Some((16, 9)),
            Aspect::Tall => Some((9, 16)),
            Aspect::Square => Some((1, 1)),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Aspect::Source => "source",
            Aspect::Wide => "16:9",
            Aspect::Tall => "9:16",
            Aspect::Square => "1:1",
        }
    }

    pub fn parse(s: &str) -> Option<Aspect> {
        Aspect::ALL.into_iter().find(|a| a.key() == s)
    }
}

/// The shortest a text may stay on screen, in timeline seconds.
pub const TEXT_MIN_LEN: f64 = 0.2;
/// A text's size: its font size as a share of the frame's short side.
pub const TEXT_SIZE_MIN: f64 = 0.03;
pub const TEXT_SIZE_MAX: f64 = 0.25;
pub const TEXT_SIZE: f64 = 0.075;
/// A text's own fades, at most.
pub const TEXT_FADE_MAX: f64 = 3.0;
pub const TEXT_FADE: f64 = 0.3;
/// How long a new text stays, at most.
pub const TEXT_LEN: f64 = 3.0;
/// The safe margin: the share of the frame kept clear at each side (texts snap to it).
pub const SAFE: f64 = 0.05;
/// The backing plate's padding around the words, as a share of the font size.
pub const PLATE_PAD: f64 = 0.3;
/// The longest text, in characters (the edit list's limit too).
pub const TEXT_MAX: usize = 120;

/// A text's colour: a small set that does not follow the theme (it is burned into the picture).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Ink {
    #[default]
    White,
    Black,
    Yellow,
    Red,
    Blue,
}

impl Ink {
    pub const ALL: [Ink; 5] = [Ink::White, Ink::Black, Ink::Yellow, Ink::Red, Ink::Blue];

    pub fn rgb(self) -> u32 {
        match self {
            Ink::White => 0xffffff,
            Ink::Black => 0x111111,
            Ink::Yellow => 0xffd23f,
            Ink::Red => 0xff4b3e,
            Ink::Blue => 0x3d8bff,
        }
    }

    /// The plate behind it: black, or white behind black words.
    pub fn plate(self) -> (u32, f64) {
        match self {
            Ink::Black => (0xffffff, 0.8),
            _ => (0x000000, 0.55),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Ink::White => "white",
            Ink::Black => "black",
            Ink::Yellow => "yellow",
            Ink::Red => "red",
            Ink::Blue => "blue",
        }
    }

    pub fn parse(s: &str) -> Option<Ink> {
        Ink::ALL.into_iter().find(|i| i.key() == s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Weight {
    #[default]
    Regular,
    Medium,
    Bold,
}

impl Weight {
    pub const ALL: [Weight; 3] = [Weight::Regular, Weight::Medium, Weight::Bold];

    /// Also fontconfig's name for it (the export asks fontconfig for the face).
    pub fn key(self) -> &'static str {
        match self {
            Weight::Regular => "regular",
            Weight::Medium => "medium",
            Weight::Bold => "bold",
        }
    }

    pub fn parse(s: &str) -> Option<Weight> {
        Weight::ALL.into_iter().find(|w| w.key() == s)
    }
}

/// Which side of the words sits on the anchor: the left edge, the middle or the right edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

impl Align {
    pub const ALL: [Align; 3] = [Align::Left, Align::Center, Align::Right];

    /// The share of the words' width left of the anchor.
    pub fn factor(self) -> f64 {
        match self {
            Align::Left => 0.0,
            Align::Center => 0.5,
            Align::Right => 1.0,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
        }
    }

    pub fn parse(s: &str) -> Option<Align> {
        Align::ALL.into_iter().find(|a| a.key() == s)
    }
}

/// One text over the picture: a clip on the title lane.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    /// Stable across edits (shared with the clips' ids).
    pub id: u64,
    pub text: String,
    /// Timeline seconds.
    pub start: f64,
    pub duration: f64,
    /// The anchor in the frame, 0..1 each way: x is where `align` puts the words, y their middle.
    pub x: f64,
    pub y: f64,
    /// The font size as a share of the frame's short side.
    pub size: f64,
    pub ink: Ink,
    pub weight: Weight,
    pub align: Align,
    /// A backing plate behind the words.
    pub plate: bool,
    pub fade_in: f64,
    pub fade_out: f64,
}

/// Where a text lands in a `w`×`h` frame, in that frame's pixels. The viewer and the export both
/// use it, so the preview matches the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The font size.
    pub font: f64,
    /// The anchor.
    pub x: f64,
    pub y: f64,
    /// The share of the words' width left of the anchor.
    pub ax: f64,
    /// The plate's padding around the words.
    pub pad: f64,
}

impl Overlay {
    /// A text with the defaults, not yet on a timeline (id 0).
    pub fn new(text: impl Into<String>, start: f64, duration: f64, x: f64, y: f64) -> Self {
        Self { id: 0, text: text.into(), start, duration, x, y, size: TEXT_SIZE, ink: Ink::White, weight: Weight::Medium, align: Align::Center, plate: false, fade_in: TEXT_FADE, fade_out: TEXT_FADE }
    }

    pub fn end(&self) -> f64 {
        self.start + self.duration
    }

    /// On screen at timeline time `t`.
    pub fn shows_at(&self, t: f64) -> bool {
        t >= self.start && t <= self.end()
    }

    /// Every value within its range (the time within a cut `total` long, when known).
    pub fn clamp(&mut self, total: Option<f64>) {
        self.text = clean_text(&self.text);
        self.x = finite(self.x, 0.5).clamp(0.0, 1.0);
        self.y = finite(self.y, 0.5).clamp(0.0, 1.0);
        self.size = finite(self.size, TEXT_SIZE).clamp(TEXT_SIZE_MIN, TEXT_SIZE_MAX);
        self.duration = finite(self.duration, TEXT_LEN).max(TEXT_MIN_LEN);
        self.start = finite(self.start, 0.0).max(0.0);
        if let Some(total) = total.filter(|t| *t > 0.0) {
            self.duration = self.duration.min(total.max(TEXT_MIN_LEN));
            self.start = self.start.min((total - self.duration).max(0.0));
        }
        self.fade_in = finite(self.fade_in, 0.0).clamp(0.0, TEXT_FADE_MAX);
        self.fade_out = finite(self.fade_out, 0.0).clamp(0.0, TEXT_FADE_MAX);
        // Both fades together fit the text's time.
        if self.fade_in + self.fade_out > self.duration {
            let k = self.duration / (self.fade_in + self.fade_out);
            self.fade_in *= k;
            self.fade_out *= k;
        }
    }

    pub fn place(&self, w: f64, h: f64) -> Placement {
        let font = self.size * w.min(h);
        Placement { font, x: self.x * w, y: self.y * h, ax: self.align.factor(), pad: font * PLATE_PAD }
    }

    /// Its opacity at timeline time `t` (its fades; 0 off screen). The export's alpha expression is
    /// the same arithmetic (graph.rs).
    pub fn alpha_at(&self, t: f64) -> f64 {
        if !self.shows_at(t) {
            return 0.0;
        }
        let mut a: f64 = 1.0;
        if self.fade_in > 0.0 {
            a = a.min((t - self.start) / self.fade_in);
        }
        if self.fade_out > 0.0 {
            a = a.min((self.end() - t) / self.fade_out);
        }
        a.clamp(0.0, 1.0)
    }
}

fn finite(v: f64, or: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        or
    }
}

/// One line of words: no control characters, at most `TEXT_MAX` characters.
pub fn clean_text(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(TEXT_MAX).collect()
}

/// The title lane's rows: each text goes in the first row free at its start (by start time), so
/// texts that overlap in time sit on rows of their own. Returns each text's row (in `texts` order)
/// and how many rows there are (at least one).
pub fn text_rows(texts: &[Overlay]) -> (Vec<usize>, usize) {
    let mut order: Vec<usize> = (0..texts.len()).collect();
    order.sort_by(|a, b| texts[*a].start.total_cmp(&texts[*b].start).then(texts[*a].id.cmp(&texts[*b].id)));
    let mut ends: Vec<f64> = Vec::new();
    let mut rows = vec![0; texts.len()];
    for i in order {
        let o = &texts[i];
        let r = match ends.iter().position(|e| *e <= o.start + 1e-9) {
            Some(r) => r,
            None => {
                ends.push(0.0);
                ends.len() - 1
            }
        };
        ends[r] = o.end();
        rows[i] = r;
    }
    (rows, ends.len().max(1))
}

/// What a text box snapped to while it is dragged on the viewer.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Snap {
    /// The shift that puts the box on its guide, in shares of the frame.
    pub dx: f64,
    pub dy: f64,
    /// The guide lines it sits on (shares of the frame), to draw.
    pub gx: Option<f64>,
    pub gy: Option<f64>,
}

/// Snaps a box (left, top, width, height, in shares of the frame) to the centre lines and the safe
/// margins: its middle to the middle, its sides to the margins, within `tol` (x, y) of them.
pub fn snap_box(b: [f64; 4], tol: (f64, f64)) -> Snap {
    let [l, t, w, h] = b;
    let pick = |cands: [(f64, f64); 3], tol: f64| -> Option<(f64, f64)> {
        // (where the box's point is, the guide it goes to)
        cands.into_iter().map(|(at, guide)| (guide - at, guide)).filter(|(d, _)| d.abs() <= tol).min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
    };
    let sx = pick([(l + w / 2.0, 0.5), (l, SAFE), (l + w, 1.0 - SAFE)], tol.0);
    let sy = pick([(t + h / 2.0, 0.5), (t, SAFE), (t + h, 1.0 - SAFE)], tol.1);
    Snap { dx: sx.map_or(0.0, |s| s.0), dy: sy.map_or(0.0, |s| s.0), gx: sx.map(|s| s.1), gy: sy.map(|s| s.1) }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Sound {
    #[default]
    Keep,
    Mute,
    /// Another file's sound under the whole cut (from its start, cut to the cut's length).
    Replace(PathBuf),
}

/// Effects over the whole cut.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Fx {
    pub aspect: Aspect,
    /// Clockwise quarter turns in degrees: 0, 90, 180, 270.
    pub rotate: u32,
    pub fade_in: f64,
    pub fade_out: f64,
    /// The texts over the picture, in the order they were added (later ones draw on top).
    pub texts: Vec<Overlay>,
    pub sound: Sound,
}

impl Fx {
    /// Nothing but cuts (the stream copy's first condition, with the sound kept or muted).
    pub fn is_plain(&self) -> bool {
        self.aspect == Aspect::Source && self.rotate == 0 && self.fade_in == 0.0 && self.fade_out == 0.0 && self.texts.is_empty() && !matches!(self.sound, Sound::Replace(_))
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Timeline {
    pub clips: Vec<Clip>,
    pub fx: Fx,
    next_id: u64,
}

impl Timeline {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a source's whole length; returns the clip's id.
    pub fn add(&mut self, source: usize, src_in: f64, src_out: f64, speed: f64) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.clips.push(Clip { id, source, src_in, src_out, speed: speed.clamp(SPEED_MIN, SPEED_MAX) });
        id
    }

    pub fn duration(&self) -> f64 {
        self.clips.iter().map(Clip::len).fold(0.0, |a, b| a + b)
    }

    /// Where each clip starts on the timeline.
    pub fn starts(&self) -> Vec<f64> {
        let mut t = 0.0;
        self.clips
            .iter()
            .map(|c| {
                let s = t;
                t += c.len();
                s
            })
            .collect()
    }

    /// Every boundary: 0, each cut, the end.
    pub fn edges(&self) -> Vec<f64> {
        let mut e = self.starts();
        e.push(self.duration());
        e
    }

    /// The clip under timeline time `t` and the offset into it (the end belongs to the last clip).
    pub fn locate(&self, t: f64) -> Option<(usize, f64)> {
        let mut start = 0.0;
        for (i, c) in self.clips.iter().enumerate() {
            let end = start + c.len();
            if t < end || i + 1 == self.clips.len() {
                return Some((i, (t - start).clamp(0.0, c.len())));
            }
            start = end;
        }
        None
    }

    /// The source and source time shown at timeline time `t`.
    pub fn source_at(&self, t: f64) -> Option<(usize, f64)> {
        let (i, off) = self.locate(t)?;
        let c = &self.clips[i];
        Some((c.source, c.source_at(off)))
    }

    fn index_of(&self, id: u64) -> Option<usize> {
        self.clips.iter().position(|c| c.id == id)
    }

    /// Splits the clip under `t` in two there. False on an edge or too near one.
    pub fn split(&mut self, t: f64) -> bool {
        let Some((i, off)) = self.locate(t) else {
            return false;
        };
        let c = self.clips[i].clone();
        if off < MIN_LEN || c.len() - off < MIN_LEN {
            return false;
        }
        let cut = c.source_at(off);
        self.clips[i].src_out = cut;
        self.next_id += 1;
        let second = Clip { id: self.next_id, src_in: cut, ..c };
        self.clips.insert(i + 1, second);
        true
    }

    /// Moves a clip's in point (source seconds), kept at least `MIN_LEN` long.
    pub fn trim_in(&mut self, i: usize, src_in: f64) -> bool {
        let Some(c) = self.clips.get_mut(i) else {
            return false;
        };
        let v = src_in.clamp(0.0, c.src_out - MIN_LEN * c.speed);
        let changed = v != c.src_in;
        c.src_in = v;
        changed
    }

    /// Moves a clip's out point (source seconds), within the source's length.
    pub fn trim_out(&mut self, i: usize, src_out: f64, src_len: f64) -> bool {
        let Some(c) = self.clips.get_mut(i) else {
            return false;
        };
        let v = src_out.clamp(c.src_in + MIN_LEN * c.speed, src_len.max(c.src_in + MIN_LEN * c.speed));
        let changed = v != c.src_out;
        c.src_out = v;
        changed
    }

    /// Moves clip `from` to position `to` (in the list without it).
    pub fn move_clip(&mut self, from: usize, to: usize) -> bool {
        if from >= self.clips.len() {
            return false;
        }
        let to = to.min(self.clips.len() - 1);
        if from == to {
            return false;
        }
        let c = self.clips.remove(from);
        self.clips.insert(to, c);
        true
    }

    pub fn delete(&mut self, i: usize) -> bool {
        if i < self.clips.len() {
            self.clips.remove(i);
            true
        } else {
            false
        }
    }

    /// Removes timeline range `a..b` (the marks): splits at both ends and drops what lies between.
    pub fn delete_range(&mut self, a: f64, b: f64) -> bool {
        let (a, b) = (a.min(b).max(0.0), a.max(b).min(self.duration()));
        if b - a < MIN_LEN / 2.0 {
            return false;
        }
        self.split(a);
        self.split(b);
        let starts = self.starts();
        let before = self.clips.len();
        let eps = 1e-6;
        let keep: Vec<Clip> = self.clips.iter().zip(&starts).filter(|(c, s)| !(**s >= a - eps && **s + c.len() <= b + eps)).map(|(c, _)| c.clone()).collect();
        self.clips = keep;
        self.clips.len() != before
    }

    pub fn set_speed(&mut self, i: usize, speed: f64) -> bool {
        let Some(c) = self.clips.get_mut(i) else {
            return false;
        };
        let s = speed.clamp(SPEED_MIN, SPEED_MAX);
        let changed = s != c.speed;
        c.speed = s;
        changed
    }

    /// Fades kept within the cut (both together at most its length, each at most `FADE_MAX`).
    pub fn set_fades(&mut self, fade_in: f64, fade_out: f64) -> bool {
        let d = self.duration();
        let fi = fade_in.clamp(0.0, FADE_MAX).min(d);
        let fo = fade_out.clamp(0.0, FADE_MAX).min((d - fi).max(0.0));
        let changed = (fi, fo) != (self.fx.fade_in, self.fx.fade_out);
        self.fx.fade_in = fi;
        self.fx.fade_out = fo;
        changed
    }

    /// The clip with this id, by index.
    pub fn find(&self, id: u64) -> Option<usize> {
        self.index_of(id)
    }

    // ------------------------------------------------------------------ texts

    /// Puts a text on the cut (its values clamped); returns its id.
    pub fn add_text(&mut self, mut o: Overlay) -> u64 {
        self.next_id += 1;
        o.id = self.next_id;
        o.clamp(Some(self.duration()));
        self.fx.texts.push(o);
        self.next_id
    }

    pub fn text(&self, id: u64) -> Option<&Overlay> {
        self.fx.texts.iter().find(|o| o.id == id)
    }

    /// Changes a text through `f`, then keeps its values in range. False when nothing changed.
    pub fn edit_text(&mut self, id: u64, f: impl FnOnce(&mut Overlay)) -> bool {
        let total = self.duration();
        let Some(o) = self.fx.texts.iter_mut().find(|o| o.id == id) else {
            return false;
        };
        let before = o.clone();
        f(o);
        o.clamp(Some(total));
        *o != before
    }

    pub fn remove_text(&mut self, id: u64) -> bool {
        let n = self.fx.texts.len();
        self.fx.texts.retain(|o| o.id != id);
        self.fx.texts.len() != n
    }

    /// A copy of a text, a little down and right of it (up and left near the far edges); its id.
    pub fn duplicate_text(&mut self, id: u64) -> Option<u64> {
        let mut o = self.text(id)?.clone();
        const STEP: f64 = 0.04;
        o.x += if o.x + STEP <= 1.0 - SAFE { STEP } else { -STEP };
        o.y += if o.y + STEP <= 1.0 - SAFE { STEP } else { -STEP };
        Some(self.add_text(o))
    }

    /// Moves a text's anchor (shares of the frame).
    pub fn move_text(&mut self, id: u64, x: f64, y: f64) -> bool {
        self.edit_text(id, |o| {
            o.x = x;
            o.y = y;
        })
    }

    pub fn scale_text(&mut self, id: u64, size: f64) -> bool {
        self.edit_text(id, |o| o.size = size)
    }

    /// Sets when a text shows, kept on the cut and at least `TEXT_MIN_LEN` long.
    pub fn time_text(&mut self, id: u64, start: f64, duration: f64) -> bool {
        self.edit_text(id, |o| {
            o.start = start;
            o.duration = duration;
        })
    }
}

/// A ripple's effect on a time `t` (a text's start, a mark): from the edit point `at` on, it moves
/// by `delta`, never before `floor` (where what was inside a closed span lands).
pub fn ripple_shift(t: f64, at: f64, delta: f64, floor: f64) -> f64 {
    if t >= at - 1e-9 {
        (t + delta).max(floor)
    } else {
        t
    }
}

/// A ripple trim's result: the timeline, the edit point and how far what follows it moved.
#[derive(Clone, Debug, PartialEq)]
pub struct Ripple {
    pub tl: Timeline,
    pub at: f64,
    pub delta: f64,
    /// The earliest a moved time lands: the clip's start for its in point (what was in the trimmed
    /// head lands there), the new end for its out point.
    pub floor: f64,
}

impl Timeline {
    /// A ripple trim, from the timeline as it was when the trim started (`self`): clip `i`'s in
    /// point (`trim_in`) or out point moves to `src` (source seconds), and everything after the edit
    /// follows the change, closing or opening the gap: the later clips (the track has no gaps) and
    /// the texts from the edit point on. The edit point is the clip's start for its in point (its
    /// own texts ride with its pictures) and its end for its out point. None for no such clip.
    pub fn ripple_trim(&self, i: usize, trim_in: bool, src: f64, src_len: f64) -> Option<Ripple> {
        let start = *self.starts().get(i)?;
        let len0 = self.clips[i].len();
        let mut tl = self.clone();
        if trim_in {
            tl.trim_in(i, src);
        } else {
            tl.trim_out(i, src, src_len);
        }
        let delta = tl.clips[i].len() - len0;
        let at = if trim_in { start } else { start + len0 };
        let floor = if trim_in { start } else { start + len0 + delta };
        let total = tl.duration();
        for o in &mut tl.fx.texts {
            o.start = ripple_shift(o.start, at, delta, floor);
            o.clamp(Some(total));
        }
        let (fi, fo) = (tl.fx.fade_in, tl.fx.fade_out);
        tl.set_fades(fi, fo);
        Some(Ripple { tl, at, delta, floor })
    }
}

/// `t` pulled to the nearest target within `tolerance` (timeline seconds), if any.
pub fn snap(t: f64, targets: &[f64], tolerance: f64) -> f64 {
    targets.iter().copied().filter(|x| (x - t).abs() <= tolerance).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs())).unwrap_or(t)
}

/// The timeline with its history.
#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub tl: Timeline,
    undo: Vec<Timeline>,
    redo: Vec<Timeline>,
    /// The state before a gesture (a trim drag) started.
    pending: Option<Timeline>,
}

impl Doc {
    pub fn new(tl: Timeline) -> Self {
        Self { tl, ..Default::default() }
    }

    /// One undoable change; `f` returns whether it changed anything.
    pub fn edit(&mut self, f: impl FnOnce(&mut Timeline) -> bool) -> bool {
        // A gesture still open (typing a text) is its own step, before this one.
        self.end();
        let before = self.tl.clone();
        if f(&mut self.tl) && self.tl != before {
            self.push(before);
            true
        } else {
            self.tl = before;
            false
        }
    }

    /// A gesture starts: live changes follow without history until `end`.
    pub fn begin(&mut self) {
        if self.pending.is_none() {
            self.pending = Some(self.tl.clone());
        }
    }

    /// The gesture ends: one undo step if it changed anything.
    pub fn end(&mut self) {
        if let Some(before) = self.pending.take() {
            if before != self.tl {
                self.push(before);
            }
        }
    }

    pub fn in_gesture(&self) -> bool {
        self.pending.is_some()
    }

    /// The timeline as it was when the open gesture started.
    pub fn gesture_base(&self) -> Option<&Timeline> {
        self.pending.as_ref()
    }

    fn push(&mut self, before: Timeline) {
        self.undo.push(before);
        if self.undo.len() > UNDO_KEPT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        self.end();
        match self.undo.pop() {
            Some(prev) => {
                self.redo.push(std::mem::replace(&mut self.tl, prev));
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        self.end();
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(&mut self.tl, next));
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three clips of 4 s (0..4, 4..8, 8..12) and texts at 1, 5 and 9 s.
    fn rippled() -> Timeline {
        let mut t = Timeline::new();
        t.add(0, 0.0, 4.0, 1.0);
        t.add(1, 0.0, 4.0, 1.0);
        t.add(2, 2.0, 6.0, 2.0); // 2 s of source at 2× would be 1 s: 4 s of source here is 2 s
        t.clips[2].src_out = 10.0; // 8 s of source at 2×: 4 s on the timeline
        for s in [1.0, 5.0, 9.0] {
            let mut o = Overlay::new("x", s, 1.0, 0.5, 0.5);
            o.fade_in = 0.0;
            o.fade_out = 0.0;
            t.add_text(o);
        }
        t
    }

    fn text_starts(t: &Timeline) -> Vec<f64> {
        t.fx.texts.iter().map(|o| (o.start * 1000.0).round() / 1000.0).collect()
    }

    #[test]
    fn a_ripple_trim_moves_what_follows() {
        let base = rippled();
        assert_eq!(base.edges(), vec![0.0, 4.0, 8.0, 12.0]);

        // The middle clip's out point 1 s earlier: the gap closes, the last clip and its text move
        // back; the texts before the edit stay.
        let r = base.ripple_trim(1, false, 3.0, 4.0).unwrap();
        assert_eq!((r.at, r.delta), (8.0, -1.0));
        assert_eq!(r.tl.edges(), vec![0.0, 4.0, 7.0, 11.0]);
        assert_eq!(text_starts(&r.tl), vec![1.0, 5.0, 8.0]);
        // The same trim the other way opens it (within the source).
        let r = base.ripple_trim(0, false, 6.0, 5.0).unwrap();
        assert_eq!((r.at, r.delta), (4.0, 1.0));
        assert_eq!(text_starts(&r.tl), vec![1.0, 6.0, 10.0]);
        assert_eq!(r.tl.duration(), 13.0);

        // The in point: the edit point is the clip's start, its own texts ride with its pictures.
        let r = base.ripple_trim(1, true, 1.5, 4.0).unwrap();
        assert_eq!((r.at, r.delta), (4.0, -1.5));
        assert_eq!(r.tl.edges(), vec![0.0, 4.0, 6.5, 10.5]);
        assert_eq!(text_starts(&r.tl), vec![1.0, 4.0, 7.5]);
        // At 2× a second of source is half a second here.
        let r = base.ripple_trim(2, true, 4.0, 10.0).unwrap();
        assert_eq!((r.at, r.delta), (8.0, -1.0));
        assert_eq!(text_starts(&r.tl), vec![1.0, 5.0, 8.0]);

        // A text inside the span a trim closes lands on the edit point, and never past the cut.
        let r = base.ripple_trim(0, true, 2.0, 4.0).unwrap();
        assert_eq!(text_starts(&r.tl), vec![0.0, 3.0, 7.0]);
        let r = base.ripple_trim(2, false, 2.0, 10.0).unwrap();
        assert!(r.tl.fx.texts.iter().all(|o| o.end() <= r.tl.duration() + 1e-9));

        // Clamped like a normal trim: never shorter than MIN_LEN; the result starts from the base
        // each time, so dragging back restores it exactly.
        let r = base.ripple_trim(1, false, -5.0, 4.0).unwrap();
        assert!((r.tl.clips[1].len() - MIN_LEN).abs() < 1e-9);
        assert_eq!(base.ripple_trim(1, false, 4.0, 4.0).unwrap().tl, base);
        assert!(base.ripple_trim(9, false, 1.0, 4.0).is_none());

        // Marks follow the same rule.
        assert_eq!(ripple_shift(3.0, 4.0, -1.0, 4.0), 3.0);
        assert_eq!(ripple_shift(9.0, 8.0, -1.5, 6.5), 7.5);
        assert_eq!(ripple_shift(7.5, 8.0, -1.5, 6.5), 7.5);
        assert_eq!(ripple_shift(4.5, 4.0, -1.0, 4.0), 4.0);
        assert_eq!(ripple_shift(4.0, 4.0, 2.0, 4.0), 6.0);
    }

    #[test]
    fn a_ripple_trim_is_one_undo_step() {
        let mut d = Doc::new(rippled());
        d.begin();
        for src in [3.5, 3.0, 2.5] {
            let base = d.gesture_base().unwrap().clone();
            d.tl = base.ripple_trim(1, false, src, 4.0).unwrap().tl;
        }
        d.end();
        assert_eq!(text_starts(&d.tl), vec![1.0, 5.0, 7.5]);
        assert!(d.undo());
        assert_eq!(d.tl, rippled());
        assert!(!d.can_undo());
        assert!(d.redo());
        assert_eq!(text_starts(&d.tl), vec![1.0, 5.0, 7.5]);
    }

    fn tl() -> Timeline {
        let mut t = Timeline::new();
        t.add(0, 0.0, 6.0, 1.0);
        t.add(1, 0.0, 4.0, 1.0);
        t
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn duration_starts_and_locate() {
        let t = tl();
        assert_eq!(t.duration(), 10.0);
        assert_eq!(t.starts(), vec![0.0, 6.0]);
        assert_eq!(t.edges(), vec![0.0, 6.0, 10.0]);
        assert_eq!(t.locate(7.5), Some((1, 1.5)));
        assert_eq!(t.locate(10.0), Some((1, 4.0)));
        assert_eq!(t.source_at(2.0), Some((0, 2.0)));
        assert_eq!(Timeline::new().locate(0.0), None);
    }

    #[test]
    fn split_makes_two_clips_with_the_same_length() {
        let mut t = tl();
        assert!(t.split(2.5));
        assert_eq!(t.clips.len(), 3);
        assert_eq!((t.clips[0].src_in, t.clips[0].src_out), (0.0, 2.5));
        assert_eq!((t.clips[1].src_in, t.clips[1].src_out), (2.5, 6.0));
        assert_ne!(t.clips[0].id, t.clips[1].id);
        assert_eq!(t.duration(), 10.0);
        // On an edge or too near one: nothing.
        assert!(!t.split(2.5));
        assert!(!t.split(2.55));
        assert!(!t.split(0.0));
    }

    #[test]
    fn split_respects_speed() {
        let mut t = Timeline::new();
        t.add(0, 1.0, 5.0, 2.0); // 2 s on the timeline
        assert!(t.split(1.0));
        assert!(close(t.clips[0].src_out, 3.0));
        assert!(close(t.duration(), 2.0));
    }

    #[test]
    fn trims_clamp_to_the_source_and_a_minimum() {
        let mut t = tl();
        assert!(t.trim_in(0, 1.5));
        assert_eq!(t.clips[0].src_in, 1.5);
        assert!(t.trim_in(0, -3.0));
        assert_eq!(t.clips[0].src_in, 0.0);
        t.trim_in(0, 99.0);
        assert!(close(t.clips[0].src_in, 6.0 - MIN_LEN));
        let mut t = tl();
        assert!(t.trim_out(1, 3.0, 4.0));
        assert_eq!(t.clips[1].src_out, 3.0);
        t.trim_out(1, 50.0, 4.0);
        assert_eq!(t.clips[1].src_out, 4.0);
        t.trim_out(1, -1.0, 4.0);
        assert!(close(t.clips[1].src_out, MIN_LEN));
        assert!(!t.trim_in(9, 1.0));
    }

    #[test]
    fn reorder_and_delete() {
        let mut t = tl();
        t.split(3.0);
        let ids: Vec<u64> = t.clips.iter().map(|c| c.id).collect();
        assert!(t.move_clip(0, 2));
        assert_eq!(t.clips.iter().map(|c| c.id).collect::<Vec<_>>(), vec![ids[1], ids[2], ids[0]]);
        assert!(!t.move_clip(1, 1));
        assert!(!t.move_clip(7, 0));
        assert!(t.delete(1));
        assert_eq!(t.clips.len(), 2);
        assert!(!t.delete(5));
    }

    #[test]
    fn delete_range_ripples() {
        let mut t = tl();
        assert!(t.delete_range(5.0, 7.0));
        assert!(close(t.duration(), 8.0));
        assert_eq!(t.clips.len(), 2);
        assert_eq!((t.clips[0].src_in, t.clips[0].src_out), (0.0, 5.0));
        assert_eq!((t.clips[1].src_in, t.clips[1].src_out), (1.0, 4.0));
        // Reversed marks work too.
        let mut t = tl();
        assert!(t.delete_range(9.0, 1.0));
        assert!(close(t.duration(), 2.0));
    }

    #[test]
    fn speed_clamps() {
        let mut t = tl();
        assert!(t.set_speed(0, 2.0));
        assert_eq!(t.duration(), 7.0);
        t.set_speed(0, 9.0);
        assert_eq!(t.clips[0].speed, SPEED_MAX);
        t.set_speed(0, 0.1);
        assert_eq!(t.clips[0].speed, SPEED_MIN);
    }

    #[test]
    fn fades_fit_the_cut() {
        let mut t = Timeline::new();
        t.add(0, 0.0, 3.0, 1.0);
        t.set_fades(2.0, 2.0);
        assert_eq!((t.fx.fade_in, t.fx.fade_out), (2.0, 1.0));
        t.set_fades(30.0, 0.0);
        assert_eq!(t.fx.fade_in, 3.0);
    }

    #[test]
    fn snapping_picks_the_nearest_within_tolerance() {
        let targets = [0.0, 2.0, 2.3, 6.0];
        assert_eq!(snap(2.2, &targets, 0.25), 2.3);
        assert_eq!(snap(2.1, &targets, 0.25), 2.0);
        assert_eq!(snap(4.0, &targets, 0.25), 4.0);
    }

    #[test]
    fn undo_and_redo_walk_the_history() {
        let mut d = Doc::new(tl());
        let start = d.tl.clone();
        assert!(d.edit(|t| t.split(2.0)));
        let split = d.tl.clone();
        assert!(d.edit(|t| t.delete(0)));
        assert!(!d.edit(|t| t.split(0.0)), "no change, no step");
        assert!(d.undo());
        assert_eq!(d.tl, split);
        assert!(d.undo());
        assert_eq!(d.tl, start);
        assert!(!d.undo());
        assert!(d.redo());
        assert_eq!(d.tl, split);
        // A new edit drops the redo branch.
        assert!(d.edit(|t| t.set_speed(0, 2.0)));
        assert!(!d.can_redo());
    }

    #[test]
    fn a_gesture_is_one_step() {
        let mut d = Doc::new(tl());
        let start = d.tl.clone();
        d.begin();
        for i in 1..10 {
            d.tl.trim_in(0, i as f64 * 0.1);
        }
        d.end();
        assert!(d.undo());
        assert_eq!(d.tl, start);
        assert!(!d.can_undo());
        // A gesture that changed nothing leaves no step.
        d.begin();
        d.end();
        assert!(!d.can_undo());
    }

    fn text_at(start: f64, duration: f64) -> Overlay {
        Overlay::new("Hello", start, duration, 0.5, 0.8)
    }

    #[test]
    fn many_texts_each_with_its_own_id() {
        let mut d = Doc::new(tl());
        let a = d.tl.add_text(text_at(1.0, 3.0));
        let b = d.tl.add_text(text_at(1.0, 3.0));
        assert_ne!(a, b);
        assert_eq!(d.tl.fx.texts.len(), 2);
        // Ids never collide with the clips'.
        assert!(d.tl.clips.iter().all(|c| c.id != a && c.id != b));
        assert!(!d.tl.fx.is_plain());
    }

    #[test]
    fn text_values_are_kept_in_range() {
        let mut t = tl();
        let mut o = text_at(9.5, 3.0);
        o.x = 1.4;
        o.y = f64::NAN;
        o.size = 9.0;
        o.text = "two\nlines".into();
        o.fade_in = 2.0;
        o.fade_out = 2.0;
        let id = t.add_text(o);
        let o = t.text(id).unwrap();
        assert_eq!((o.x, o.y, o.size), (1.0, 0.5, TEXT_SIZE_MAX));
        assert_eq!(o.text, "twolines");
        // On the cut: it ends with the cut at the latest.
        assert!(close(o.end(), 10.0) && close(o.start, 7.0));
        // The fades share its time.
        assert!(close(o.fade_in + o.fade_out, 3.0));
        assert!(t.time_text(id, -4.0, 0.0));
        let o = t.text(id).unwrap();
        assert_eq!((o.start, o.duration), (0.0, TEXT_MIN_LEN));
    }

    #[test]
    fn move_scale_delete_and_duplicate() {
        let mut t = tl();
        let id = t.add_text(text_at(0.0, 2.0));
        assert!(t.move_text(id, 0.25, 0.3));
        assert!(!t.move_text(id, 0.25, 0.3), "the same place is no change");
        assert_eq!((t.text(id).unwrap().x, t.text(id).unwrap().y), (0.25, 0.3));
        assert!(t.scale_text(id, 0.1));
        assert_eq!(t.text(id).unwrap().size, 0.1);
        assert!(t.scale_text(id, 0.0));
        assert_eq!(t.text(id).unwrap().size, TEXT_SIZE_MIN);
        let copy = t.duplicate_text(id).unwrap();
        assert_ne!(copy, id);
        let (a, b) = (t.text(id).unwrap().clone(), t.text(copy).unwrap().clone());
        assert!(close(b.x, a.x + 0.04) && close(b.y, a.y + 0.04));
        assert_eq!((b.text.as_str(), b.start, b.size), (a.text.as_str(), a.start, a.size));
        // Near the far edges the copy goes the other way.
        t.move_text(id, 0.95, 0.95);
        let back = t.duplicate_text(id).unwrap();
        assert!(close(t.text(back).unwrap().x, 0.91));
        assert!(t.remove_text(id));
        assert!(!t.remove_text(id));
        assert!(t.text(id).is_none() && t.text(copy).is_some());
        assert_eq!(t.duplicate_text(999), None);
    }

    #[test]
    fn every_text_op_undoes() {
        let mut d = Doc::new(tl());
        let start = d.tl.clone();
        let mut id = 0;
        d.edit(|t| {
            id = t.add_text(text_at(1.0, 2.0));
            true
        });
        let added = d.tl.clone();
        assert!(d.edit(|t| t.move_text(id, 0.1, 0.1)));
        assert!(d.edit(|t| t.scale_text(id, 0.2)));
        assert!(d.edit(|t| t.duplicate_text(id).is_some()));
        assert!(d.edit(|t| t.time_text(id, 3.0, 1.0)));
        assert!(d.edit(|t| t.remove_text(id)));
        for _ in 0..5 {
            assert!(d.undo());
        }
        assert_eq!(d.tl, added);
        assert!(d.undo());
        assert_eq!(d.tl, start);
        for _ in 0..6 {
            assert!(d.redo());
        }
        assert!(d.tl.text(id).is_none() && d.tl.fx.texts.len() == 1);
    }

    #[test]
    fn typing_is_one_step_and_an_edit_closes_it() {
        let mut d = Doc::new(tl());
        let start = d.tl.clone();
        // Adding a text and typing into it: one gesture.
        d.begin();
        let id = d.tl.add_text(text_at(0.0, 2.0));
        for s in ["H", "Hi", "Hi!"] {
            d.tl.edit_text(id, |o| o.text = s.into());
        }
        // An edit while it is open ends it first: two steps.
        assert!(d.edit(|t| t.scale_text(id, 0.2)));
        assert!(!d.in_gesture());
        assert!(d.undo());
        assert_eq!(d.tl.text(id).unwrap().text, "Hi!");
        assert!(d.undo());
        assert_eq!(d.tl, start);
    }

    #[test]
    fn overlapping_texts_stack_into_rows() {
        let mut t = tl();
        let a = t.add_text(text_at(0.0, 3.0));
        let b = t.add_text(text_at(1.0, 3.0));
        let c = t.add_text(text_at(2.0, 3.0));
        let d = t.add_text(text_at(3.0, 1.0));
        let e = t.add_text(text_at(6.0, 1.0));
        let (rows, n) = text_rows(&t.fx.texts);
        let row = |id: u64| rows[t.fx.texts.iter().position(|o| o.id == id).unwrap()];
        assert_eq!((row(a), row(b), row(c)), (0, 1, 2));
        // a ends at 3, where d starts: d takes a's row.
        assert_eq!(row(d), 0);
        assert_eq!(row(e), 0);
        assert_eq!(n, 3);
        assert_eq!(text_rows(&[]), (vec![], 1));
    }

    #[test]
    fn texts_fade_in_and_out() {
        let mut o = text_at(2.0, 2.0);
        o.fade_in = 0.5;
        o.fade_out = 1.0;
        assert_eq!(o.alpha_at(1.9), 0.0);
        assert!(close(o.alpha_at(2.25), 0.5));
        assert_eq!(o.alpha_at(3.0), 1.0);
        assert!(close(o.alpha_at(3.5), 0.5));
        assert_eq!(o.alpha_at(4.1), 0.0);
        o.fade_in = 0.0;
        assert_eq!(o.alpha_at(2.0), 1.0);
    }

    #[test]
    fn boxes_snap_to_the_centre_and_the_safe_margins() {
        let tol = (0.02, 0.02);
        // A box whose middle is a little right of the centre: pulled onto it, with the guide.
        let s = snap_box([0.41, 0.2, 0.2, 0.1], tol);
        assert!(close(s.dx, -0.01) && s.gx == Some(0.5));
        assert_eq!((s.dy, s.gy), (0.0, None));
        // Its left side near the safe margin, its bottom near the lower one.
        let s = snap_box([0.06, 0.84, 0.2, 0.1], tol);
        assert!(close(s.dx, -0.01) && s.gx == Some(SAFE));
        assert!(close(s.dy, 0.01) && s.gy == Some(1.0 - SAFE));
        // Far from every guide: no pull.
        assert_eq!(snap_box([0.2, 0.3, 0.1, 0.1], tol), Snap::default());
        // The nearer of two guides wins.
        let s = snap_box([0.4, 0.04, 0.2, 0.92], (0.02, 0.02));
        assert_eq!(s.gx, Some(0.5));
        assert!(close(s.dy, 0.0) && s.gy.is_some());
    }

    #[test]
    fn placement_scales_with_the_frame() {
        let mut o = text_at(0.0, 1.0);
        o.x = 0.25;
        o.y = 0.75;
        o.align = Align::Right;
        let a = o.place(1280.0, 720.0);
        assert_eq!((a.font, a.x, a.y, a.ax), (54.0, 320.0, 540.0, 1.0));
        let b = o.place(640.0, 360.0);
        assert!(close(b.font * 2.0, a.font) && close(b.x * 2.0, a.x) && close(b.y * 2.0, a.y) && close(b.pad * 2.0, a.pad));
        // The short side sets the size, also for a tall frame.
        assert_eq!(o.place(720.0, 1280.0).font, 54.0);
    }

    #[test]
    fn keys_round_trip() {
        for a in Aspect::ALL {
            assert_eq!(Aspect::parse(a.key()), Some(a));
        }
        for i in Ink::ALL {
            assert_eq!(Ink::parse(i.key()), Some(i));
        }
        for w in Weight::ALL {
            assert_eq!(Weight::parse(w.key()), Some(w));
        }
        for a in Align::ALL {
            assert_eq!(Align::parse(a.key()), Some(a));
        }
        assert_eq!(Aspect::parse("4:3"), None);
    }
}
