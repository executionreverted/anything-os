//! The OSD: a transient Island segment on the dock for the hardware keys (volume, microphone,
//! brightness, media). `os-ctl` changes the value (wpctl, brightnessctl, playerctl) and writes
//! `/osd ...` into the inbox; the segment buds out of the dock, its level glides to each new value while
//! the key repeats, and it collapses `SHOW` after the last press. Nothing moves while it is hidden.
//!
//! `/osd volume <percent> <muted 0|1>`, `/osd mic <muted 0|1>`, `/osd brightness <percent>`,
//! `/osd media`: the player is read off the UI thread a moment later (the next track lands late).
//!
//! A workspace switch that did not come from the bar's tabs (keys, a window raised elsewhere) shows the
//! workspace's glyph on its plate hue, its name, its counts and a chevron on the side it slid in from,
//! for `HINT` (the tab already says it after a click).
use crate::i18n::{self, Sentence};
use crate::island::Target;
use crate::{style, Shell};
use gpui::{div, prelude::*, px, relative, AnyElement};
use os_ui::icons::{icon, Icon};
use os_ui::motion::{conceal, reveal, Animated, Preset, Spring, REVEAL_SHIFT};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the OSD stays after the last key press, and a workspace hint after its switch.
const SHOW: Duration = Duration::from_millis(1600);
const HINT: Duration = Duration::from_millis(900);
/// The player is read this long after a media key.
const MEDIA_DELAY: Duration = Duration::from_millis(250);
const OSD_H: f32 = 36.0;
const LEVEL_W: f32 = 300.0;
/// Advance of a mono 10 and 11 px character and a sans 13 px one (estimates a segment's width).
const MONO_10: f32 = 6.2;
pub(crate) const MONO_11: f32 = 6.8;
const SANS_13: f32 = 7.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Volume,
    Mic,
    Brightness,
    Media,
    Workspace,
}

/// The workspace a hint shows: its glyph (None: its number as text), name and counts.
#[derive(Clone, PartialEq, Debug)]
struct WsHint {
    mark: Option<crate::bar::ui::Rows>,
    hue: Option<os_ui::style::Plate>,
    /// The direction of travel: +1 toward a higher number (the chevron points right).
    dir: f32,
    index: i64,
    name: String,
    /// Windows and tiles as count chips (bar/ui.rs `count_chip`).
    counts: Vec<(Icon, usize)>,
}

/// One `/osd` line.
#[derive(Clone, PartialEq, Debug)]
enum Event {
    Volume { pct: u32, muted: bool },
    Mic { muted: bool },
    Brightness { pct: u32 },
    Media,
}

fn parse(arg: &str) -> Option<Event> {
    let mut words = arg.split_whitespace();
    let flag = |w: Option<&str>| w == Some("1");
    let pct = |w: Option<&str>| w.and_then(|p| p.trim_end_matches('%').parse::<u32>().ok()).map(|p| p.min(150));
    Some(match words.next()? {
        "volume" => Event::Volume { pct: pct(words.next())?, muted: flag(words.next()) },
        "mic" => Event::Mic { muted: flag(words.next()) },
        "brightness" => Event::Brightness { pct: pct(words.next())? },
        "media" => Event::Media,
        _ => return None,
    })
}

/// What the player shows.
#[derive(Clone, PartialEq, Debug)]
struct Track {
    title: String,
    artist: String,
    playing: bool,
}

pub(crate) struct Osd {
    kind: Kind,
    /// The level, 0..1 (volume past 100% fills the bar).
    level: Spring,
    pct: u32,
    muted: bool,
    track: Option<Track>,
    hint: Option<WsHint>,
    /// The hint shown before a switch while the next one is up, and the width it was laid out at: it
    /// slides out against the travel as the new one slides in from it (`swap`, MORPH 0 → 1, with the
    /// segment's own width morph), so the name never jumps.
    prev_hint: Option<(WsHint, f32)>,
    swap: Spring,
    until: Option<Instant>,
    /// A media read finished on its thread.
    read: Arc<Mutex<Option<Track>>>,
}

impl Osd {
    pub fn new() -> Self {
        Self {
            kind: Kind::Volume,
            level: Spring::ratio(Preset::Data, 0.0),
            pct: 0,
            muted: false,
            track: None,
            hint: None,
            prev_hint: None,
            swap: Spring::ratio(Preset::Morph, 1.0),
            until: None,
            read: Arc::default(),
        }
    }

    /// Shows the workspace hint `h`. A hint already up hands over: it slides out as `h` slides in.
    fn show_hint(&mut self, h: WsHint) {
        let shown = self.visible() && self.kind == Kind::Workspace;
        match self.hint.take().filter(|old| shown && *old != h) {
            Some(old) => {
                let w = hint_w(&old, f32::MAX);
                self.prev_hint = Some((old, w));
                self.swap.snap(0.0);
                self.swap.to(1.0);
            }
            None if shown => {}
            None => {
                self.prev_hint = None;
                self.swap.snap(1.0);
            }
        }
        self.hint = Some(h);
        self.kind = Kind::Workspace;
        self.until = Some(Instant::now() + HINT);
    }

    pub fn visible(&self) -> bool {
        self.until.map_or(false, |u| Instant::now() < u)
    }

    /// When it hides by itself (the dock wakes then).
    pub fn until(&self) -> Option<Instant> {
        self.until
    }

    pub fn step(&mut self, dt: f32, reduce: bool) -> bool {
        let swapping = self.swap.step(dt, reduce);
        if !swapping {
            self.prev_hint = None;
        }
        self.level.step(dt, reduce) | swapping
    }

    fn apply(&mut self, e: Event) {
        let kind = kind_of(&e);
        let glide = self.visible() && self.kind == kind;
        let level = |this: &mut Self, pct: u32| {
            let v = (pct as f32 / 100.0).min(1.0);
            // A level that appears with its segment starts there; a shown one glides.
            if glide {
                this.level.to(v);
            } else {
                this.level.snap(v);
            }
        };
        match e {
            Event::Volume { pct, muted } => {
                level(self, pct);
                (self.pct, self.muted) = (pct, muted);
            }
            Event::Mic { muted } => self.muted = muted,
            Event::Brightness { pct } => {
                level(self, pct);
                (self.pct, self.muted) = (pct, false);
            }
            Event::Media => {}
        }
        self.kind = kind;
        self.until = Some(Instant::now() + SHOW);
    }

    /// Takes a finished media read. True when the OSD changed.
    pub fn tick(&mut self) -> bool {
        let Some(track) = self.read.lock().unwrap_or_else(|e| e.into_inner()).take() else { return false };
        self.track = Some(track);
        self.kind = Kind::Media;
        self.until = Some(Instant::now() + SHOW);
        true
    }

    /// Reads the player on a worker thread after the key had its effect.
    fn read_player(&self) {
        let read = self.read.clone();
        std::thread::spawn(move || {
            std::thread::sleep(MEDIA_DELAY);
            let v = crate::media::now_playing(None).unwrap_or_default();
            let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
            let track = Track { title: s("title"), artist: s("artist"), playing: v["playing"].as_bool() == Some(true) };
            *read.lock().unwrap_or_else(|e| e.into_inner()) = Some(track);
            crate::wake::poke();
        });
    }
}

fn kind_of(e: &Event) -> Kind {
    match e {
        Event::Volume { .. } => Kind::Volume,
        Event::Mic { .. } => Kind::Mic,
        Event::Brightness { .. } => Kind::Brightness,
        Event::Media => Kind::Media,
    }
}

impl Shell {
    /// `/osd ...` from os-ctl (a hardware key changed something).
    pub(crate) fn osd(&mut self, arg: &str) {
        let Some(e) = parse(arg) else {
            log::warn!("[inbox] /osd: cannot read {arg:?}");
            return;
        };
        if e == Event::Media {
            // Until the player answers, the last track (if any) stands in.
            self.island.osd.read_player();
            if self.island.osd.track.is_none() {
                return;
            }
        }
        self.island.osd.apply(e);
    }

    pub(crate) fn osd_target(&self, vw: f32) -> Option<Target> {
        let o = &self.island.osd;
        if !o.visible() {
            return None;
        }
        let w = match o.kind {
            Kind::Volume | Kind::Brightness => LEVEL_W,
            Kind::Mic => 14.0 * 2.0 + 14.0 + 10.0 + self.mic_word().chars().count() as f32 * MONO_10,
            Kind::Media => {
                let t = o.track.as_ref()?;
                let text = t.title.chars().count() as f32 * SANS_13 + t.artist.chars().count().min(32) as f32 * MONO_10;
                (14.0 * 2.0 + 14.0 + 12.0 * 2.0 + text).clamp(LEVEL_W, (vw - 120.0).min(520.0))
            }
            Kind::Workspace => hint_w(o.hint.as_ref()?, vw),
        };
        Some(Target::new(w, OSD_H, style::RADIUS_KEY))
    }

    /// Shows the workspace just switched to (from `from`), unless a click in the bar's tabs switched to it.
    pub(crate) fn workspace_hint(&mut self, from: Option<i64>) {
        let Some(id) = self.ws.active.id.filter(|id| *id > 0) else { return };
        if crate::hyprws::clicked(id) {
            return;
        }
        let tab = self.ws_tabs().into_iter().find(|t| t.index == id);
        let (mark, name) = match &tab {
            Some(t) => (crate::bar::wstabs::mark_of(&t.icon, &t.name, id), t.label.sentence()),
            None => (crate::bar::wstabs::mark_of("", "", id), format!("{} {id}", i18n::t("workspace"))),
        };
        let windows = self.ws.active.view().on(id).len();
        let tiles = self.shown_on(&self.canvas.order, Some(id)).len();
        let (hue, dir) = (tab.as_ref().and_then(|t| t.hue), if from.is_some_and(|f| f > id) { -1.0 } else { 1.0 });
        self.island.osd.show_hint(WsHint { mark, hue, dir, index: id, name, counts: crate::bar::wstabs::counts(windows, tiles) });
    }

    fn mic_word(&self) -> String {
        i18n::t(if self.island.osd.muted { "osd_mic_off" } else { "osd_mic_on" }).to_string()
    }

    /// The level bar (volume, brightness), the microphone state or the track.
    pub(crate) fn render_osd(&self, w: f32) -> AnyElement {
        let o = &self.island.osd;
        let row = div().size_full().px(px(14.0)).flex().items_center().gap(px(12.0));
        let mono = |color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(10.0)).text_color(color).child(text);
        match o.kind {
            Kind::Volume | Kind::Brightness => {
                let glyph = match (o.kind, o.muted, o.pct) {
                    (Kind::Brightness, _, p) if p < 50 => Icon::SunDim,
                    (Kind::Brightness, _, _) => Icon::Sun,
                    (_, true, _) | (_, _, 0) => Icon::VolumeOff,
                    (_, _, p) if p < 50 => Icon::VolumeLow,
                    _ => Icon::Volume,
                };
                let ink = if o.muted { style::faint() } else { style::text() };
                let value = if o.muted { i18n::t("osd_muted").to_string() } else { format!("{}", o.pct) };
                let track = div()
                    .relative()
                    .flex_1()
                    .h(px(2.0))
                    .rounded(px(1.0))
                    .bg(style::segment_future())
                    .child(div().absolute().left_0().top_0().h_full().rounded(px(1.0)).w(relative(o.level.get().clamp(0.0, 1.0))).bg(ink));
                row.child(icon(glyph, 14.0, ink))
                    .child(track)
                    .child(div().w(px(36.0)).flex().justify_end().child(mono(if o.muted { style::muted() } else { style::text() }, value)))
                    .into_any_element()
            }
            Kind::Mic => {
                let (glyph, ink) = if o.muted { (Icon::MicOff, style::muted()) } else { (Icon::Mic, style::text()) };
                row.child(icon(glyph, 14.0, ink)).child(mono(ink, self.mic_word())).into_any_element()
            }
            Kind::Media => {
                let Some(t) = o.track.as_ref() else { return div().into_any_element() };
                row.child(icon(if t.playing { Icon::Play } else { Icon::Pause }, 14.0, style::text()))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(t.title.clone()))
                    .when(!t.artist.is_empty(), |r| r.child(mono(style::muted(), t.artist.sentence()).max_w(px(32.0 * MONO_10)).truncate()))
                    .into_any_element()
            }
            Kind::Workspace => {
                let Some(h) = o.hint.as_ref() else { return div().into_any_element() };
                let s = o.swap.get();
                let Some((old, old_w)) = o.prev_hint.as_ref().filter(|_| s < 1.0) else { return hint_row(h) };
                // A switch while the hint is up: the old name leaves against the travel, the new one
                // comes in from it (the chevron's side), each at its own width, centred in the segment.
                let (out, inn) = (hint_slide(s, h.dir), (1.0 - reveal(s)) * h.dir * REVEAL_SHIFT);
                div()
                    .relative()
                    .w(px(w))
                    .h(px(OSD_H))
                    .child(div().absolute().top_0().h_full().w(px(*old_w)).left(px((w - old_w) / 2.0 + out)).opacity(conceal(s)).child(hint_row(old)))
                    .child(div().absolute().top_0().h_full().w(px(w)).left(px(inn)).opacity(reveal(s)).child(hint_row(h)))
                    .into_any_element()
            }
        }
    }
}

/// How far the old hint has slid at swap progress `s` (against the travel `dir`).
fn hint_slide(s: f32, dir: f32) -> f32 {
    -dir * (1.0 - conceal(s)) * REVEAL_SHIFT
}

/// A workspace hint's width: padding, the glyph on its key, the chevron, three gaps and the text.
fn hint_w(h: &WsHint, vw: f32) -> f32 {
    // Each chip: its icon, the gap, its digits; the chips a gap apart (EMPTY without any).
    let chips: f32 = if h.counts.is_empty() {
        i18n::t("ws_empty").chars().count() as f32 * MONO_10
    } else {
        h.counts.iter().map(|(_, n)| crate::bar::ui::CHIP_ICON + crate::bar::ui::CHIP_GAP + n.to_string().len() as f32 * MONO_10 + 8.0).sum()
    };
    let text = (h.name.chars().count() as f32 * MONO_11 + chips).min(vw - 200.0);
    14.0 * 2.0 + crate::bar::ui::GLYPH + 8.0 + 14.0 + 12.0 * 3.0 + text
}

/// One workspace hint: the chevron on the side it slid in from, the glyph, the name, the counts.
fn hint_row(h: &WsHint) -> AnyElement {
    let mono = |color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(10.0)).text_color(color).child(text);
    // The glyph on a key of the workspace's plate (plain ink on a neutral one).
    let (fill, ink) = h.hue.map_or((None, style::text()), |p| (Some(p.fill()), p.ink()));
    let glyph = match h.mark {
        Some(rows) => crate::bar::ui::glyph(rows, rows, ink, crate::bar::ui::dim()).into_any_element(),
        None => mono(ink, h.index.to_string()).into_any_element(),
    };
    let mark = div().flex_none().p(px(4.0)).rounded(px(style::RADIUS_KEY)).when_some(fill, |d, f| d.bg(f)).child(glyph);
    let chevron = |d: f32| (h.dir == d).then(|| icon(if d < 0.0 { Icon::ChevronLeft } else { Icon::ChevronRight }, 14.0, style::muted()));
    div()
        .size_full()
        .px(px(14.0))
        .flex()
        .items_center()
        .gap(px(12.0))
        .children(chevron(-1.0))
        .child(mark)
        .child(div().flex_1().min_w_0().truncate().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(h.name.clone()))
        .child(crate::bar::wstabs::counts_el(&h.counts, style::muted()))
        .children(chevron(1.0))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osd_lines() {
        assert_eq!(parse("volume 45 0"), Some(Event::Volume { pct: 45, muted: false }));
        assert_eq!(parse("volume 120 1"), Some(Event::Volume { pct: 120, muted: true }));
        assert_eq!(parse("volume 900"), Some(Event::Volume { pct: 150, muted: false }));
        assert_eq!(parse("mic 1"), Some(Event::Mic { muted: true }));
        assert_eq!(parse("brightness 60%"), Some(Event::Brightness { pct: 60 }));
        assert_eq!(parse("media"), Some(Event::Media));
        assert_eq!(parse("volume x"), None);
        assert_eq!(parse("disk 3"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn repeated_presses_glide_and_the_osd_hides_by_itself() {
        let mut o = Osd::new();
        assert!(!o.visible());
        o.apply(Event::Volume { pct: 40, muted: false });
        assert!(o.visible());
        assert_eq!(o.level.get(), 0.4);
        o.apply(Event::Volume { pct: 45, muted: false });
        // Shown: the level glides toward the new value instead of jumping.
        assert_eq!(o.level.target(), 0.45);
        assert!(o.level.get() < 0.45);
        // Another kind starts at its own value.
        o.apply(Event::Brightness { pct: 80 });
        assert_eq!(o.level.get(), 0.8);
        o.until = Some(Instant::now() - Duration::from_millis(1));
        assert!(!o.visible());
    }

    fn hint(index: i64, name: &str, dir: f32) -> WsHint {
        WsHint { mark: None, hue: None, dir, index, name: name.into(), counts: vec![] }
    }

    #[test]
    fn a_hint_shown_hands_over_to_the_next_with_a_slide() {
        let mut o = Osd::new();
        o.show_hint(hint(1, "Mail", 1.0));
        assert!(o.prev_hint.is_none(), "the first hint just appears with its segment");
        o.show_hint(hint(2, "Research notes", 1.0));
        let (old, w) = o.prev_hint.clone().unwrap();
        assert_eq!(old.name, "Mail");
        assert_eq!(w, hint_w(&old, f32::MAX));
        assert_eq!(o.swap.get(), 0.0);
        // The old one leaves against the travel (left when going right), and is gone by a third.
        let mut last = 0.0;
        while o.step(1.0 / 60.0, false) {
            let x = hint_slide(o.swap.get(), 1.0);
            assert!(x <= last + 1e-4, "it keeps leaving: {x}");
            last = x;
        }
        assert!(o.prev_hint.is_none() && o.swap.get() == 1.0);
        assert!(last < 0.0 && last >= -REVEAL_SHIFT - 1e-4);
        assert!(hint_slide(0.5, -1.0) > 0.0, "going left, it leaves to the right");
        // Reduce motion: the swap lands at once.
        o.show_hint(hint(3, "Mail", -1.0));
        assert!(o.prev_hint.is_some());
        assert!(!o.step(1.0 / 60.0, true));
        assert!(o.prev_hint.is_none());
    }
}
