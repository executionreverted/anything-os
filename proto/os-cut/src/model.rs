//! The edit model: one main track of clips (each a range of a source at a speed) and the effects
//! over the whole cut (aspect, rotation, fades, a title, the sound). Every change goes through `Doc`,
//! which keeps the undo and redo stacks as whole snapshots (a cut is small).
use std::path::PathBuf;

/// The shortest a clip may become, in timeline seconds.
pub const MIN_LEN: f64 = 0.1;
/// The speeds offered (and the range the edit list accepts).
pub const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Place {
    Top,
    #[default]
    Center,
    Bottom,
}

impl Place {
    pub const ALL: [Place; 3] = [Place::Top, Place::Center, Place::Bottom];

    pub fn key(self) -> &'static str {
        match self {
            Place::Top => "top",
            Place::Center => "center",
            Place::Bottom => "bottom",
        }
    }

    pub fn parse(s: &str) -> Option<Place> {
        Place::ALL.into_iter().find(|p| p.key() == s)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Title {
    pub text: String,
    /// Timeline seconds.
    pub start: f64,
    pub duration: f64,
    pub place: Place,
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
    pub title: Option<Title>,
    pub sound: Sound,
}

impl Fx {
    /// Nothing but cuts (the stream copy's first condition, with the sound kept or muted).
    pub fn is_plain(&self) -> bool {
        self.aspect == Aspect::Source && self.rotate == 0 && self.fade_in == 0.0 && self.fade_out == 0.0 && self.title.is_none() && !matches!(self.sound, Sound::Replace(_))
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

    #[test]
    fn aspect_and_place_keys_round_trip() {
        for a in Aspect::ALL {
            assert_eq!(Aspect::parse(a.key()), Some(a));
        }
        for p in Place::ALL {
            assert_eq!(Place::parse(p.key()), Some(p));
        }
        assert_eq!(Aspect::parse("4:3"), None);
    }
}
