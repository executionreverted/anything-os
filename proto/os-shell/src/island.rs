//! The Island: the dock, the Live Activity (activity.rs), the OSD (volume, brightness, media), caption tab, whisper, choice chips, the
//! capture toast, chip tray and one top segment (permission, dock menu, launcher, settings, the @/$ picker, the window
//! switcher, the keyboard shortcuts or the recent conversations) as one stack of touching segments with a single
//! silhouette (design §6.3).
//!
//! Every segment has a width and a height spring, a gap below it (0 attached, 8 detached) and a content
//! opacity that follows its geometry (os_ui::motion "Morphing containers": content is revealed from
//! 40% of the growth, a closing segment tucks away at once and its content is gone by a third of the
//! way, a top segment switching kind crossfades the old content out). Segments are stacked from the
//! dock upwards on their *current* heights, so the body never tears while it moves. The outline of each attached run is one rounded orthogonal polygon with
//! concave fillets at the joins; the whole Island, with the conversation panel standing on it (voice.rs), is painted as one
//! path fill (plus the agent cast, the same path again), one 1 px path stroke and a bevel quad on the top of each run, on whole device
//! pixels with the stroke just inside the fill, so the edge is equally sharp in every frame. There are no
//! per-segment fills, so a join can never show a doubled-alpha seam. Paths are antialiased
//! analytically by gpui's path tiles (no MSAA needed), so llvmpipe draws the same edges as a GPU.
//!
//! Springs step only while something moves: `animating` reports it and the dock asks for frames;
//! at rest the Island costs nothing.
use gpui::{canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, size, AnyElement, Bounds, PathBuilder, Rgba};
use os_ui::look::{look, Tier};
use os_ui::motion::{conceal, reveal, Animated, Clock, Preset, Spring};
use os_ui::style;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Segments, bottom to top.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Slot {
    Dock,
    /// The most important Live Activity, above the orb (activity.rs).
    Activity,
    Osd,
    Caption,
    Whisper,
    Choices,
    /// A screenshot or recording that was just saved (capture.rs).
    Toast,
    Tray,
    /// The Plan Strip of a multi-step turn, then its receipt (plan.rs). Under the top segment, so a
    /// permission ask stands on the strip whose step it notches.
    Plan,
    Top,
    /// The conversation panel (voice.rs): not one of the Island's springs (it sizes and places itself
    /// on the Island's live top edge), only part of its silhouette, so both read as one body.
    Voice,
}

const ORDER: [Slot; 10] = [Slot::Dock, Slot::Activity, Slot::Osd, Slot::Caption, Slot::Whisper, Slot::Choices, Slot::Toast, Slot::Tray, Slot::Plan, Slot::Top];

/// What the top segment holds (one at a time; switching morphs the segment across).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Top {
    Permission,
    Menu,
    Launcher,
    Settings,
    Picker,
    Switcher,
    Keys,
    /// The recent conversations (sessions.rs).
    Sessions,
    /// While you were away (away.rs).
    Away,
    /// First-run setup (onboardui.rs).
    Onboard,
    /// The tile catalog (catalog.rs).
    Catalog,
    /// The timeline: what the user did, searchable (timeline_ui.rs).
    Timeline,
    /// The desktop time scrubber (scrub.rs).
    Scrub,
    /// Everything the agent needs from the user, as tickets (queue.rs).
    Queue,
    /// The scrolls the agent wrote (artifacts.rs).
    Artifacts,
}

/// A segment's wanted size, corner radius and gap below it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Target {
    pub w: f32,
    pub h: f32,
    pub r: f32,
    pub gap: f32,
}

impl Target {
    pub fn new(w: f32, h: f32, r: f32) -> Self {
        Self { w, h, r, gap: 0.0 }
    }

    pub fn detached(self) -> Self {
        Self { gap: DETACH, ..self }
    }
}

/// A segment as drawn this frame: its current rect and radius (`top_r` for its top corners, eased
/// flat while the conversation panel merges onto it), the size its content is laid out at, and the
/// content's opacity.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Placed {
    pub slot: Slot,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
    pub top_r: f32,
    pub content_w: f32,
    pub content_h: f32,
    pub alpha: f32,
}

/// Gap of a detached segment.
const DETACH: f32 = 8.0;
/// A new segment buds out of the one below as a pill this wide.
pub(crate) const BUD_W: f32 = 96.0;
/// The largest concave fillet at a join.
const FILLET: f32 = 10.0;
/// Bezier handle length for a quarter circle, as a fraction of the radius.
const KAPPA: f32 = 0.5523;

struct Seg {
    w: Spring,
    h: Spring,
    gap: Spring,
    /// The content's opacity this frame.
    alpha: f32,
    target: Option<Target>,
    /// The last wanted target (a closing segment keeps its content laid out at it).
    last: Target,
    live: bool,
    /// Tucking away: its size and its content's opacity when the collapse began.
    closing: Option<((f32, f32), f32)>,
    /// Size when the current move started (the content is revealed over the travel from here).
    from: (f32, f32),
    shown: bool,
}

impl Seg {
    fn new() -> Self {
        Self {
            w: Spring::px(Preset::Pop, 0.0),
            h: Spring::px(Preset::Pop, 0.0),
            gap: Spring::px(Preset::Morph, 0.0),
            alpha: 0.0,
            target: None,
            last: Target::new(0.0, 0.0, 0.0),
            live: false,
            closing: None,
            from: (0.0, 0.0),
            shown: false,
        }
    }

    /// Moves toward `t`: growing on `grow`, shrinking on CLOSE.
    fn retarget(&mut self, t: Target, grow: Preset) {
        let pick = |cur: f32, to: f32| if to < cur { Preset::Close } else { grow };
        self.w.to_with(t.w, pick(self.w.get(), t.w));
        self.h.to_with(t.h, pick(self.h.get(), t.h));
    }

    /// 0 at the start of the current move, 1 at its target.
    fn travel(&self) -> f32 {
        let Some(t) = self.target else { return 1.0 };
        progress(self.from, (t.w, t.h), (self.w.get(), self.h.get()))
    }

    /// Starts tucking away: the shape collapses into a bud on the seam at once (TUCK) while the
    /// content fades over the first third of it.
    fn tuck(&mut self) {
        self.closing = Some(((self.w.get(), self.h.get()), self.alpha));
        self.target = None;
        self.w.to_with(self.last.w.min(BUD_W), Preset::Tuck);
        self.h.to_with(0.0, Preset::Tuck);
    }
}

/// How far a size has come from `from` to `to` (0..1, by its larger axis).
fn progress(from: (f32, f32), to: (f32, f32), now: (f32, f32)) -> f32 {
    let total = (to.0 - from.0).abs().max((to.1 - from.1).abs());
    if total < 1.0 {
        return 1.0;
    }
    (1.0 - (to.0 - now.0).abs().max((to.1 - now.1).abs()) / total).clamp(0.0, 1.0)
}

/// The top segment's previous kind while it fades out after a switch: its content size, the
/// opacity it had at the switch, and its opacity this frame.
#[derive(Clone, Copy)]
struct PrevTop {
    kind: Top,
    target: Target,
    from_alpha: f32,
    alpha: f32,
}

/// The highlight slab shared by menu and launcher rows: one rounded quad that slides to the hovered
/// or selected row (SLAB on Full; hover is instant on Lean).
pub(crate) struct Slab {
    y: Spring,
    row: Option<usize>,
}

impl Slab {
    pub fn new() -> Self {
        Self { y: Spring::px(Preset::Slab, 0.0), row: None }
    }

    /// Moves to `row` at `y` (a slab appearing jumps there; Lean always jumps). True when it starts
    /// sliding (the surface needs frames).
    pub fn to(&mut self, row: Option<usize>, y: f32) -> bool {
        let slide = row.is_some() && self.row.is_some() && look().tier == Tier::Full;
        if slide {
            self.y.to(y);
        } else {
            self.y.snap(y);
        }
        self.row = row;
        slide && !self.y.at_rest()
    }

    pub fn y(&self) -> f32 {
        self.y.get()
    }

    pub fn step(&mut self, dt: f32, reduce: bool) -> bool {
        self.y.step(dt, reduce)
    }
}

/// The slab as an element: `danger` rows get a red left edge (only ever drawn while hovered).
pub(crate) fn slab_el(left: f32, right: f32, y: f32, h: f32, danger: bool) -> gpui::Div {
    div()
        .absolute()
        .left(px(left))
        .right(px(right))
        .top(px(y))
        .h(px(h))
        .rounded(px(10.0))
        .overflow_hidden()
        .bg(style::key_hover())
        .when(danger, |d| d.child(div().absolute().left_0().top_0().bottom_0().w(px(2.0)).bg(style::red()))) // red: DESTRUCTIVE
}

/// The Glyph strip on the Island's top bevel (design §5.5).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Strip {
    Rest,
    /// A tool runs: a 64 px segment ping-pongs every 1.2 s; `t` is seconds since the tool started.
    Tool(f32),
    /// Permission: a red segment, lit or dark for this step.
    Alert(bool),
}

impl Strip {
    /// The alert step schedule: 3 pulses of 300 ms, then static; at 20 s one more dark step.
    pub fn alert(since: Instant) -> Self {
        let t = since.elapsed().as_secs_f32();
        let step = (t / 0.3) as u32;
        let lit = if t < 1.8 { step % 2 == 0 } else { !(20.0..20.3).contains(&t) };
        Strip::Alert(lit)
    }
}

/// A suggestion from the agent, one line in the Island (Tab accepts, Esc dismisses).
pub(crate) struct Whisper {
    pub text: String,
    /// Sent to the agent when accepted.
    pub prompt: String,
    pub since: Instant,
}

/// How long a whisper stays before it hides by itself.
pub(crate) const WHISPER_TTL: Duration = Duration::from_secs(20);

impl Whisper {
    /// `/whisper <text>` or `/whisper {"text": "...", "prompt": "..."}` (the prompt defaults to the text).
    pub fn parse(arg: &str) -> Option<Self> {
        let arg = arg.trim();
        let (text, prompt) = match serde_json::from_str::<serde_json::Value>(arg) {
            Ok(v) if v.is_object() => {
                let text = v["text"].as_str()?.trim().to_string();
                let prompt = v["prompt"].as_str().map(str::trim).filter(|p| !p.is_empty()).unwrap_or(&text).to_string();
                (text, prompt)
            }
            _ => (arg.to_string(), arg.to_string()),
        };
        (!text.is_empty()).then(|| Self { text, prompt, since: Instant::now() })
    }

    pub fn visible(&self) -> bool {
        self.since.elapsed() < WHISPER_TTL
    }
}

/// What a choice chip does.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum ChoiceAction {
    /// Sent to the agent as the user's message.
    Send(String),
    /// A shell command (`/present <id>`, `/desktop-revert <snapshot>`).
    Run(String),
    /// Lets a tile write the file it asked to (tileapps.rs pending write).
    AllowWrite(u64),
    /// Only dismisses the offer.
    Dismiss,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Choice {
    pub label: String,
    pub action: ChoiceAction,
    pub primary: bool,
}

/// Choice chips offered by the agent (os-mcp `offer_choices`, decks, arrange).
pub(crate) struct Choices {
    pub title: String,
    pub items: Vec<Choice>,
    /// The OS's own recovery offer: it goes away when the next turn starts.
    pub transient: bool,
}

impl Choices {
    /// `{"id", "title"?, "choices": [{"key" | "label", "send"? | "run"?, "primary"?}]}`.
    pub fn parse(json: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(json).ok()?;
        let items: Vec<Choice> = v["choices"]
            .as_array()?
            .iter()
            .filter_map(|c| {
                let label = match (c["label"].as_str(), c["key"].as_str()) {
                    (Some(l), _) => l.trim().to_string(),
                    (None, Some(k)) => choice_label(k),
                    _ => return None,
                };
                let action = match (c["send"].as_str(), c["run"].as_str()) {
                    (Some(s), _) => ChoiceAction::Send(s.to_string()),
                    (None, Some(r)) if r.starts_with("/present ") || r.starts_with("/desktop-revert ") => ChoiceAction::Run(r.to_string()),
                    _ => ChoiceAction::Dismiss,
                };
                (!label.is_empty()).then(|| Choice { label, action, primary: c["primary"].as_bool() == Some(true) })
            })
            .take(6)
            .collect();
        (!items.is_empty()).then(|| Self { title: v["title"].as_str().unwrap_or("").trim().to_string(), items, transient: false })
    }

    /// The way out of a silent or stopped agent: switch the model (the agent settings), reconnect.
    pub fn recovery(switch_model: bool) -> Self {
        let chip = |key: &'static str, cmd: &str, primary: bool| Choice { label: crate::i18n::t(key).to_string(), action: ChoiceAction::Run(cmd.to_string()), primary };
        let mut items = Vec::new();
        if switch_model {
            items.push(chip("choice_switch_model", "/settings", true));
        }
        items.push(chip("choice_reconnect", "/connect", !switch_model));
        Self { title: String::new(), items, transient: true }
    }
}

/// The label of a chip that names an i18n key (os-mcp sends keys for its own offers).
fn choice_label(key: &str) -> String {
    let k = match key {
        "build" => "choice_build",
        "shorter" => "choice_shorter",
        "more_data" => "choice_more_data",
        "change_angle" => "choice_change_angle",
        "present" => "choice_present",
        "export_pdf" => "choice_export_pdf",
        "edit_tone" => "choice_edit_tone",
        "keep" => "choice_keep",
        "revert" => "choice_revert",
        other => return other.replace('_', " "),
    };
    crate::i18n::t(k).to_string()
}

/// The agent's current turn, for the caption tab: when it started.
pub(crate) struct Turn {
    pub since: Instant,
}

pub struct Island {
    clock: Clock,
    segs: [Seg; 10],
    top: Option<Top>,
    prev_top: Option<PrevTop>,
    moving: bool,
    /// The app keys' opacity on the dock (they fade with SNAP as the dock opens).
    pub(crate) keys: Spring,
    /// The orb's breath after a submit (px added to its size; the only BREATH use).
    pub(crate) breath: Spring,
    /// The submitted text fading out of the input (the swallow), and when it was sent.
    pub(crate) swallow: Option<(String, Instant)>,
    pub(crate) turn: Option<Turn>,
    pub(crate) whisper: Option<Whisper>,
    pub(crate) choices: Option<Choices>,
    pub(crate) launcher: crate::launcher::Launcher,
    /// The settings panel's measured height (laid out by gpui, read back next frame).
    pub(crate) settings_h: Rc<Cell<f32>>,
    /// The conversation panel above the Island (voice.rs).
    pub(crate) voice: crate::voice::Voice,
    pub(crate) osd: crate::osd::Osd,
    pub(crate) switcher: crate::switcher::Switcher,
    pub(crate) keysheet: crate::keysheet::KeySheet,
    pub(crate) catalog: crate::catalog::Catalog,
    pub(crate) sessions: crate::sessions::Sessions,
    pub(crate) timeline: crate::timeline_ui::TimelineView,
    pub(crate) scrub: crate::scrub::Scrub,
    pub(crate) activities: crate::activity::Activities,
    /// The running turn's steps and the last one's receipt (plan.rs).
    pub(crate) plan: crate::plan::Plan,
    /// The Queue's state: open, selection, snoozes, finished jobs (queue.rs).
    pub(crate) queue: crate::queue::Queue,
}

impl Island {
    pub fn new() -> Self {
        Self {
            clock: Clock::new(),
            segs: std::array::from_fn(|_| Seg::new()),
            top: None,
            prev_top: None,
            moving: false,
            keys: Spring::ratio(Preset::Snap, 1.0),
            breath: Spring::px(Preset::Breath, 0.0),
            swallow: None,
            turn: None,
            whisper: None,
            choices: None,
            launcher: crate::launcher::Launcher::new(),
            settings_h: Rc::new(Cell::new(0.0)),
            voice: crate::voice::Voice::new(),
            osd: crate::osd::Osd::new(),
            switcher: crate::switcher::Switcher::new(),
            keysheet: crate::keysheet::KeySheet::new(),
            catalog: crate::catalog::Catalog::new(),
            sessions: crate::sessions::Sessions::new(),
            timeline: crate::timeline_ui::TimelineView::new(),
            scrub: crate::scrub::Scrub::new(),
            activities: crate::activity::Activities::default(),
            plan: crate::plan::Plan::default(),
            queue: crate::queue::Queue::default(),
        }
    }

    /// True while a segment still moves. The springs step while the dock layer renders; `dt` is unused.
    pub fn animating(&mut self, _dt: f32) -> bool {
        self.moving
    }

    /// Something started moving after this frame's step (a slab retargeted while drawing).
    pub(crate) fn wake(&mut self) {
        self.moving = true;
    }

    /// Sets what a segment wants this frame (None: it closes).
    pub(crate) fn want(&mut self, slot: Slot, t: Option<Target>) {
        let s = &mut self.segs[slot as usize];
        let Some(t) = t else {
            if s.live && s.closing.is_none() {
                s.tuck();
            }
            return;
        };
        if !s.live && slot == Slot::Dock {
            // The dock is there from the first frame.
            s.w.snap(t.w);
            s.h.snap(t.h);
            s.alpha = 1.0;
            s.shown = true;
            s.live = true;
        } else if !s.live {
            // A bud: a pill on the seam that grows into the module (POP).
            let bud = t.w.min(BUD_W);
            s.w.snap(bud);
            s.h.snap(0.0);
            s.alpha = 0.0;
            s.gap.snap(t.gap);
            s.from = (bud, 0.0);
            s.shown = false;
            s.live = true;
            s.retarget(t, Preset::Pop);
        } else if s.closing.is_some() {
            // Wanted again while collapsing: it grows back from where it is.
            s.closing = None;
            s.from = (s.w.get(), s.h.get());
            s.shown = false;
            s.retarget(t, Preset::Pop);
        } else if s.target != Some(t) {
            if !s.shown {
                s.from = (s.w.get(), s.h.get());
            }
            s.retarget(t, Preset::Morph);
        }
        s.gap.to(t.gap);
        s.target = Some(t);
        s.last = t;
    }

    /// The segment's content changed in kind (a Live Activity opened, or another one leads): it is
    /// revealed again over the segment's coming morph, as a new segment's is.
    pub(crate) fn recontent(&mut self, slot: Slot) {
        let s = &mut self.segs[slot as usize];
        if s.live && s.closing.is_none() {
            s.from = (s.w.get(), s.h.get());
            s.shown = false;
            s.alpha = 0.0;
        }
    }

    /// The top segment: another kind morphs the segment across, fading the old content out while the
    /// new one is revealed.
    pub(crate) fn want_top(&mut self, top: Option<(Top, Target)>) {
        match top {
            Some((kind, _)) => {
                let s = &mut self.segs[Slot::Top as usize];
                if let Some(old) = self.top.filter(|old| *old != kind && s.live && s.closing.is_none()) {
                    self.prev_top = (s.alpha > 0.0).then(|| PrevTop { kind: old, target: s.last, from_alpha: s.alpha, alpha: s.alpha });
                    s.from = (s.w.get(), s.h.get());
                    s.shown = false;
                    s.alpha = 0.0;
                }
                self.top = Some(kind);
            }
            None => self.prev_top = None,
        }
        self.want(Slot::Top, top.map(|(_, t)| t));
    }

    /// The kind of content the top segment shows (also while it collapses).
    pub(crate) fn top(&self) -> Option<Top> {
        self.top.filter(|_| self.segs[Slot::Top as usize].live)
    }

    /// The top segment's previous kind fading out after a switch: its content size and opacity.
    pub(crate) fn prev_top(&self) -> Option<(Top, Target, f32)> {
        self.prev_top.map(|p| (p.kind, p.target, p.alpha))
    }

    /// The dock's current width and height.
    pub(crate) fn dock_size(&self) -> (f32, f32) {
        let s = &self.segs[Slot::Dock as usize];
        (s.w.get(), s.h.get())
    }

    /// Advances every spring by the frame's dt and stacks the segments upwards from `base_y` (the
    /// dock's bottom edge), centered on `center_x`. Returns them bottom to top.
    pub(crate) fn step(&mut self, center_x: f32, base_y: f32) -> Vec<Placed> {
        let dt = self.clock.tick();
        self.step_by(dt, center_x, base_y)
    }

    /// `step` by a given `dt` (seconds).
    fn step_by(&mut self, dt: f32, center_x: f32, base_y: f32) -> Vec<Placed> {
        let reduce = look().reduce_motion;
        let mut moving = false;
        for s in self.segs.iter_mut().filter(|s| s.live) {
            moving |= s.w.step(dt, reduce) | s.h.step(dt, reduce) | s.gap.step(dt, reduce);
            if let Some((start, from_alpha)) = s.closing {
                let done = progress(start, (s.w.target(), 0.0), (s.w.get(), s.h.get()));
                s.alpha = from_alpha * conceal(done);
                if s.h.at_rest() {
                    s.live = false;
                    s.closing = None;
                }
                continue;
            }
            s.alpha = if s.shown || reduce { 1.0 } else { reveal(s.travel()) };
            s.shown |= s.alpha >= 1.0;
        }
        // The old kind's content leaves over the first third of the switch's travel.
        let top = &self.segs[Slot::Top as usize];
        self.prev_top = self.prev_top.filter(|_| top.live && top.closing.is_none()).and_then(|mut p| {
            p.alpha = p.from_alpha * conceal(top.travel());
            (p.alpha > 0.0).then_some(p)
        });
        moving |= self.keys.step(dt, reduce) | self.breath.step(dt, reduce) | self.launcher.slab.step(dt, reduce) | self.sessions.slab.step(dt, reduce);
        moving |= self.osd.step(dt, reduce) | self.switcher.step(dt, reduce);
        if !self.segs[Slot::Top as usize].live {
            self.top = None;
        }
        self.moving = moving;
        if !moving {
            self.clock.rest();
        }
        let mut out = Vec::new();
        let mut bottom = base_y;
        for slot in ORDER {
            let s = &self.segs[slot as usize];
            if !s.live {
                continue;
            }
            let (w, h) = (s.w.get().max(0.0), s.h.get().max(0.0));
            bottom -= s.gap.get().max(0.0);
            let y = bottom - h;
            let content = s.target.unwrap_or(s.last);
            let r = s.last.r.min(w / 2.0).min(h / 2.0).max(0.0);
            out.push(Placed {
                slot,
                x: center_x - w / 2.0,
                y,
                w,
                h,
                r,
                top_r: r,
                content_w: content.w,
                content_h: content.h,
                alpha: s.alpha.clamp(0.0, 1.0),
            });
            bottom = y;
        }
        out
    }

    /// Pointer areas: every segment's current rect joined with where it is going, so a click on a
    /// growing segment lands even mid-morph. A segment tucking away takes no clicks (its fading content
    /// is not there any more).
    pub(crate) fn hits(&self, placed: &[Placed], center_x: f32, base_y: f32) -> Vec<(f32, f32, f32, f32)> {
        let mut bottom = base_y;
        let mut out = Vec::new();
        for p in placed {
            let s = &self.segs[p.slot as usize];
            let t = s.target.unwrap_or(Target { w: p.w, h: p.h, r: 0.0, gap: s.gap.get() });
            bottom -= t.gap;
            let (tx, ty) = (center_x - t.w / 2.0, bottom - t.h);
            bottom = ty;
            let (x0, y0) = (p.x.min(tx), p.y.min(ty));
            let (x1, y1) = ((p.x + p.w).max(tx + t.w), (p.y + p.h).max(ty + t.h));
            if s.closing.is_none() && x1 - x0 > 0.5 && y1 - y0 > 0.5 {
                out.push((x0, y0, x1 - x0, y1 - y0));
            }
        }
        out
    }
}

/// One corner of an outline: the sharp vertex and the radius it is rounded with.
type Corner = (f32, f32, f32);

/// The outlines of the stacked segments (bottom to top): one closed contour per attached run, as an
/// orthogonal polygon walked clockwise from the top-left corner. Joins where the width changes get
/// a convex corner on the wider segment and a concave fillet of `min(10, |Δw|/2)` on the narrower one.
#[cfg(test)]
fn outlines(placed: &[Placed]) -> Vec<Vec<Corner>> {
    runs(placed).iter().map(|run| contour(run)).collect()
}

/// The attached runs of drawn segments, each top to bottom.
fn runs(placed: &[Placed]) -> Vec<Vec<&Placed>> {
    let mut runs: Vec<Vec<&Placed>> = Vec::new();
    for p in placed.iter().filter(|p| p.w >= 0.5 && p.h >= 0.5) {
        match runs.last_mut() {
            // Touching the segment below (its top edge is this one's bottom edge).
            Some(run) if (run.last().map_or(f32::MAX, |b| b.y) - (p.y + p.h)).abs() < 0.5 => run.push(p),
            _ => runs.push(vec![p]),
        }
    }
    for run in &mut runs {
        run.reverse();
    }
    runs
}

/// Below this height a segment attached on top lets the lit top edge of the one under it show on
/// its shoulders, fully once it is gone: a segment tucking away hands the top edge back over its last
/// few px instead of the edge popping in when the sliver is dropped.
const SHOULDER_FADE: f32 = 12.0;

/// Where a run's lower segments show the lit top edge beside a short segment sitting on them: per
/// join, the strength (1 with nothing above, 0 from `SHOULDER_FADE` up) and the spans of the
/// contour (`contour`'s vertex indices, walked clockwise) along the exposed shoulders. Each span is
/// (from, to, round `from`'s corner, round `to`'s corner).
fn shoulders(run: &[&Placed]) -> Vec<(f32, Vec<(usize, usize, bool, bool)>)> {
    let n = run.len().saturating_sub(1);
    let mut out = Vec::new();
    for (k, pair) in run.windows(2).enumerate() {
        let (up, down) = (pair[0], pair[1]);
        let strength = 1.0 - (up.h / SHOULDER_FADE).clamp(0.0, 1.0);
        if strength <= 0.0 {
            continue;
        }
        let mut spans = Vec::new();
        // The right side walks down: the fillet, then the lower segment's corner.
        if down.x + down.w > up.x + up.w {
            spans.push((2 + 2 * k, 3 + 2 * k, false, true));
        }
        // The left side walks up (pairs in reverse): the lower segment's corner, then the fillet.
        if down.x < up.x {
            let i = 4 + 2 * n + 2 * (n - 1 - k);
            spans.push((i, i + 1, true, false));
        }
        if !spans.is_empty() {
            out.push((strength, spans));
        }
    }
    out
}

fn contour(run: &[&Placed]) -> Vec<Corner> {
    let mut v: Vec<Corner> = Vec::new();
    let first = run[0];
    let last = run[run.len() - 1];
    v.push((first.x, first.y, first.top_r));
    v.push((first.x + first.w, first.y, first.top_r));
    // Right side, downwards.
    for pair in run.windows(2) {
        let (up, down) = (pair[0], pair[1]);
        let j = down.y;
        let (a, b) = (up.x + up.w, down.x + down.w);
        let f = FILLET.min((a - b).abs() / 2.0);
        if b > a {
            v.push((a, j, f));
            v.push((b, j, down.top_r));
        } else {
            v.push((a, j, up.r));
            v.push((b, j, f));
        }
    }
    v.push((last.x + last.w, last.y + last.h, last.r));
    v.push((last.x, last.y + last.h, last.r));
    // Left side, upwards.
    for pair in run.windows(2).rev() {
        let (up, down) = (pair[0], pair[1]);
        let j = down.y;
        let (a, b) = (down.x, up.x);
        let f = FILLET.min((a - b).abs() / 2.0);
        if a < b {
            v.push((a, j, down.top_r));
            v.push((b, j, f));
        } else {
            v.push((a, j, f));
            v.push((b, j, up.r));
        }
    }
    // A radius never takes more than half of either edge it rounds.
    let n = v.len();
    let len = |i: usize, k: usize| ((v[i].0 - v[k].0).powi(2) + (v[i].1 - v[k].1).powi(2)).sqrt();
    (0..n)
        .map(|i| {
            let (prev, next) = ((i + n - 1) % n, (i + 1) % n);
            let r = v[i].2.min(len(i, prev) / 2.0).min(len(i, next) / 2.0).max(0.0);
            (v[i].0, v[i].1, r)
        })
        .collect()
}

/// Width of the Island's edge and of its lit top edge.
const EDGE: f32 = 1.0;

/// A contour with its vertices on whole device pixels.
fn snapped(mut c: Vec<Corner>, scale: f32) -> Vec<Corner> {
    for k in &mut c {
        k.0 = (k.0 * scale).round() / scale;
        k.1 = (k.1 * scale).round() / scale;
    }
    c
}

/// A contour moved inward by `d`: a stroke 2·d wide traced on it covers exactly the band of the
/// shape within 2·d of its outline. Convex corners lose `d` of their radius and concave ones gain it,
/// so the band keeps one width round the arcs.
fn inset(c: &[Corner], d: f32) -> Vec<Corner> {
    let n = c.len();
    // The unit direction from vertex k to the nearest vertex at another place, walking `step`.
    let toward = |k: usize, step: usize| {
        (1..n).map(|i| (k + i * step) % n).find_map(|j| {
            let (dx, dy) = (c[j].0 - c[k].0, c[j].1 - c[k].1);
            let l = (dx * dx + dy * dy).sqrt();
            (l > 1e-3).then(|| (dx / l, dy / l))
        })
    };
    // Walked clockwise on screen (y down), the inside lies to the right of the direction of travel.
    let inward = |d: (f32, f32)| (-d.1, d.0);
    (0..n)
        .map(|k| {
            let (Some(out), Some(back)) = (toward(k, 1), toward(k, n - 1)) else { return c[k] };
            let into = (-back.0, -back.1);
            let (n1, n2) = (inward(into), inward(out));
            // Both edges move in by d: the vertex moves by the sum of the normals (perpendicular edges)
            // or by one of them (a straight run through a join of equal widths).
            let dot = n1.0 * n2.0 + n1.1 * n2.1;
            let off = (n1.0 + n2.0 - dot * n1.0, n1.1 + n2.1 - dot * n1.1);
            let turn = into.0 * out.1 - into.1 * out.0;
            let r = if turn > 0.0 {
                (c[k].2 - d).max(0.0)
            } else if turn < 0.0 {
                c[k].2 + d
            } else {
                c[k].2
            };
            (c[k].0 + off.0 * d, c[k].1 + off.1 * d, r)
        })
        .collect()
}

/// Adds one rounded contour to a path: straight edges, each corner a cubic quarter circle.
fn trace(b: &mut PathBuilder, c: &[Corner]) {
    let n = c.len();
    if n < 3 {
        return;
    }
    let toward = |i: usize, k: usize| {
        let (dx, dy) = (c[k].0 - c[i].0, c[k].1 - c[i].1);
        let l = (dx * dx + dy * dy).sqrt();
        if l < 1e-3 { (c[i].0, c[i].1) } else { (c[i].0 + dx / l * c[i].2, c[i].1 + dy / l * c[i].2) }
    };
    let at = |p: (f32, f32)| point(px(p.0), px(p.1));
    for i in 0..=n {
        let k = i % n;
        let (prev, next) = ((k + n - 1) % n, (k + 1) % n);
        let (enter, leave) = (toward(k, prev), toward(k, next));
        if i == 0 {
            b.move_to(at(leave));
            continue;
        }
        b.line_to(at(enter));
        if c[k].2 > 0.05 {
            let (vx, vy) = (c[k].0, c[k].1);
            let c1 = (enter.0 + (vx - enter.0) * KAPPA, enter.1 + (vy - enter.1) * KAPPA);
            let c2 = (leave.0 + (vx - leave.0) * KAPPA, leave.1 + (vy - leave.1) * KAPPA);
            b.cubic_bezier_to(at(leave), at(c1), at(c2));
        }
    }
    b.close();
}

/// A 1 px stroke along a contour's top edge, from the top-left corner's side through both top arcs to the
/// top-right corner's side (the corners are walked clockwise from the top-left, as in `trace`).
fn top_edge(c: &[Corner]) -> PathBuilder {
    let mut b = PathBuilder::stroke(px(EDGE));
    span(&mut b, c, 0, 1, true, true);
    b
}

/// Adds the stroke along a contour from corner `i` to the next corner `k`, through `i`'s arc (or from
/// where it ends) and on through `k`'s arc (or up to where it begins).
fn span(b: &mut PathBuilder, c: &[Corner], i: usize, k: usize, arc_i: bool, arc_k: bool) {
    let n = c.len();
    if n < 3 || i >= n || k >= n {
        return;
    }
    let toward = |i: usize, k: usize| {
        let (dx, dy) = (c[k].0 - c[i].0, c[k].1 - c[i].1);
        let l = (dx * dx + dy * dy).sqrt();
        if l < 1e-3 { (c[i].0, c[i].1) } else { (c[i].0 + dx / l * c[i].2, c[i].1 + dy / l * c[i].2) }
    };
    let at = |p: (f32, f32)| point(px(p.0), px(p.1));
    let arc = |b: &mut PathBuilder, k: usize, enter: (f32, f32), leave: (f32, f32)| {
        if c[k].2 > 0.05 {
            let (vx, vy) = (c[k].0, c[k].1);
            let c1 = (enter.0 + (vx - enter.0) * KAPPA, enter.1 + (vy - enter.1) * KAPPA);
            let c2 = (leave.0 + (vx - leave.0) * KAPPA, leave.1 + (vy - leave.1) * KAPPA);
            b.cubic_bezier_to(at(leave), at(c1), at(c2));
        }
    };
    let (enter_i, leave_i) = (toward(i, (i + n - 1) % n), toward(i, k));
    let (enter_k, leave_k) = (toward(k, i), toward(k, (k + 1) % n));
    if arc_i {
        b.move_to(at(enter_i));
        arc(b, i, enter_i, leave_i);
    } else {
        b.move_to(at(leave_i));
    }
    b.line_to(at(enter_k));
    if arc_k {
        arc(b, k, enter_k, leave_k);
    }
}

/// The silhouette as one canvas: one fill (and the agent cast, the same path again), one 1 px stroke,
/// the bevel on the top edge of each run and the Glyph strip on the topmost one.
pub(crate) fn silhouette(placed: &[Placed], agent_active: bool, strip: Strip) -> AnyElement {
    let runs = runs(placed);
    let contours: Vec<Vec<Corner>> = runs.iter().map(|run| contour(run)).collect();
    let shoulders: Vec<_> = runs.iter().map(|run| shoulders(run)).collect();
    let glass = style::g2(look().tier, agent_active);
    canvas(
        move |_, _, _| contours,
        move |_, contours, window, _| {
            if contours.is_empty() {
                return;
            }
            // On whole device pixels, with the 1 px edge on the outermost pixel ring inside the fill (as a
            // div's border lies): the edge is equally sharp in every frame of a morph and at rest. On the
            // springs' fractional values it was smeared over two rows, differently every frame, and the
            // whole outline changed at once when they settled.
            let scale = window.scale_factor();
            let contours: Vec<Vec<Corner>> = contours.into_iter().map(|c| snapped(c, scale)).collect();
            let rings: Vec<Vec<Corner>> = contours.iter().map(|c| inset(c, EDGE / 2.0)).collect();
            let mut fill_path = PathBuilder::fill();
            let mut edge_path = PathBuilder::stroke(px(EDGE));
            for (c, ring) in contours.iter().zip(&rings) {
                trace(&mut fill_path, c);
                trace(&mut edge_path, ring);
            }
            if let Ok(path) = fill_path.build() {
                window.paint_path(path.clone(), glass.fill);
                if let Some(tint) = glass.tint {
                    window.paint_path(path, tint);
                }
            }
            if let Ok(path) = edge_path.build() {
                window.paint_path(path, glass.edge);
            }
            // No material has a lit top edge any more (os-ui style.rs); skip its paths when clear.
            let lit = glass.bevel_l.a > 0.0 || glass.bevel_r.a > 0.0;
            let top_of = |c: &Vec<Corner>| {
                // Walked clockwise from the top-left corner: the first two corners are the top edge.
                let (l, r) = (c[0], c[1]);
                (l.0 + l.2, r.0 - r.2, l.1)
            };
            for (i, c) in contours.iter().enumerate() {
                let (x0, x1, y) = top_of(c);
                if x1 - x0 < 2.0 {
                    continue;
                }
                // The lit top edge runs through both top corners' arcs down to their sides, so it follows the
                // border's radius instead of stopping where the corners begin.
                if let Some(Ok(path)) = lit.then(|| top_edge(&rings[i]).build()) {
                    let shade = linear_gradient(90.0, linear_color_stop(glass.bevel_l, 0.0), linear_color_stop(glass.bevel_r, 1.0));
                    window.paint_path(path, shade);
                }
                if i + 1 == contours.len() {
                    paint_strip(window, strip, x0, x1, y);
                }
            }
            // The lit top edge coming back on the shoulders of a segment under a short one (a bud
            // tucking away into it, or one just budding out of it).
            for (ring, joins) in rings.iter().zip(&shoulders).filter(|_| lit) {
                for (strength, spans) in joins {
                    let mut b = PathBuilder::stroke(px(EDGE));
                    for &(from, to, arc_from, arc_to) in spans {
                        span(&mut b, ring, from, to, arc_from, arc_to);
                    }
                    let dim = |c: Rgba| Rgba { a: c.a * strength, ..c };
                    if let Ok(path) = b.build() {
                        let shade = linear_gradient(90.0, linear_color_stop(dim(glass.bevel_l), 0.0), linear_color_stop(dim(glass.bevel_r), 1.0));
                        window.paint_path(path, shade);
                    }
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

fn paint_strip(window: &mut gpui::Window, strip: Strip, x0: f32, x1: f32, y: f32) {
    let span = x1 - x0;
    let quad = |x: f32, w: f32, color: Rgba| fill(Bounds::new(point(px(x), px(y)), size(px(w), px(2.0))), color);
    match strip {
        Strip::Rest | Strip::Alert(false) => {}
        Strip::Tool(t) => {
            let seg = 64.0f32.min(span);
            let phase = (t / 1.2).fract();
            let tri = if phase < 0.5 { phase * 2.0 } else { 2.0 - phase * 2.0 };
            window.paint_quad(quad(x0 + (span - seg) * tri, seg, style::glyph()));
        }
        Strip::Alert(true) => window.paint_quad(quad(x0, span, style::red())), // red: NEEDS-YOU
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(slot: Slot, x: f32, y: f32, w: f32, h: f32, r: f32) -> Placed {
        Placed { slot, x, y, w, h, r, top_r: r, content_w: w, content_h: h, alpha: 1.0 }
    }

    #[test]
    fn the_conversation_panel_on_the_tab_is_one_body_with_the_dock() {
        // Dock, the narrower RUNNING tab on it, the wider conversation panel standing on the tab.
        let dock = seg(Slot::Dock, 0.0, 100.0, 400.0, 90.0, 24.0);
        let tab = seg(Slot::Caption, 100.0, 70.0, 200.0, 30.0, 12.0);
        let panel = seg(Slot::Voice, 20.0, 0.0, 360.0, 70.0, 8.0);
        let out = outlines(&[dock, tab, panel]);
        assert_eq!(out.len(), 1, "one contour: no gap between the panel and the Island");
        let c = &out[0];
        assert_eq!(c.len(), 12);
        assert_eq!((c[0].0, c[0].1), (20.0, 0.0));
        // Right side: the panel's corner, then a concave fillet into the tab, as between any two segments.
        assert_eq!(c[2], (380.0, 70.0, 8.0));
        assert_eq!(c[3], (300.0, 70.0, 10.0));
        // Left side, walking up: the tab's fillet out to the panel's corner.
        assert_eq!(c[10], (100.0, 70.0, 10.0));
        assert_eq!(c[11], (20.0, 70.0, 8.0));
    }

    #[test]
    fn a_panel_as_wide_as_the_dock_meets_it_on_a_flat_seam() {
        // The input with its top corners flattened, the conversation panel on it at its full width.
        let mut dock = seg(Slot::Dock, 0.0, 100.0, 640.0, 68.0, 24.0);
        dock.top_r = 0.0;
        let panel = seg(Slot::Voice, 0.0, 0.0, 640.0, 100.0, 8.0);
        let out = outlines(&[dock, panel]);
        assert_eq!(out.len(), 1);
        let c = &out[0];
        // The join's corners all have no radius: one straight side, no notch, no inner edge.
        for k in c.iter().filter(|k| (k.1 - 100.0).abs() < 1e-3) {
            assert_eq!(k.2, 0.0, "{k:?}");
        }
        // The panel's top corners and the dock's bottom corners keep theirs.
        assert_eq!(c[0].2, 8.0);
        assert!(c.iter().any(|k| k.1 == 168.0 && k.2 == 24.0));
    }

    #[test]
    fn a_budding_panel_rounds_the_dock_with_its_eased_top_radius() {
        // A bud on the dock: the dock's top corners take `top_r`, not its bottom radius.
        let mut dock = seg(Slot::Dock, 0.0, 100.0, 640.0, 68.0, 24.0);
        dock.top_r = 12.0;
        let panel = seg(Slot::Voice, 272.0, 90.0, 96.0, 10.0, 8.0);
        let c = &outlines(&[dock, panel])[0];
        assert_eq!(c[3], (640.0, 100.0, 12.0));
        assert_eq!(c[c.len() - 2], (0.0, 100.0, 12.0));
        assert!(c.iter().any(|k| k.1 == 168.0 && k.2 == 24.0));
    }

    #[test]
    fn a_narrower_tab_on_the_dock_is_one_contour_with_fillets() {
        let dock = seg(Slot::Dock, 0.0, 100.0, 400.0, 90.0, 24.0);
        let tab = seg(Slot::Caption, 100.0, 70.0, 200.0, 30.0, 12.0);
        let out = outlines(&[dock, tab]);
        assert_eq!(out.len(), 1);
        let c = &out[0];
        assert_eq!(c.len(), 8);
        // Top-left of the tab, then its top-right.
        assert_eq!((c[0].0, c[0].1), (100.0, 70.0));
        assert_eq!((c[1].0, c[1].1), (300.0, 70.0));
        // The join on the right: the tab's corner meets the dock with a concave fillet of 10.
        assert_eq!(c[2], (300.0, 100.0, 10.0));
        assert_eq!(c[3], (400.0, 100.0, 24.0));
        // The radii never exceed half an edge (the tab is 30 tall: 12 fits).
        assert!(c.iter().all(|k| k.2 <= 24.0));
    }

    #[test]
    fn the_edge_ring_lies_half_a_pixel_inside_the_outline() {
        let dock = seg(Slot::Dock, 0.0, 100.0, 400.0, 90.0, 24.0);
        let tab = seg(Slot::Caption, 100.0, 70.0, 200.0, 30.0, 12.0);
        let c = &outlines(&[dock, tab])[0];
        let ring = inset(c, 0.5);
        // The tab's top-left: in by half a pixel on both edges, its convex radius half a pixel smaller.
        assert_eq!(ring[0], (100.5, 70.5, 11.5));
        // The concave join on the right: the dock's top edge moves down, the tab's side moves left.
        assert_eq!(ring[2], (299.5, 100.5, 10.5));
        assert_eq!(ring[3], (399.5, 100.5, 23.5));
        // The dock's bottom-left.
        assert_eq!(ring[5], (0.5, 189.5, 23.5));
    }

    #[test]
    fn equal_widths_keep_a_straight_edge_ring() {
        let dock = seg(Slot::Dock, 0.0, 100.0, 400.0, 90.0, 24.0);
        let tray = seg(Slot::Tray, 0.0, 60.0, 400.0, 40.0, 14.0);
        let ring = inset(&outlines(&[dock, tray])[0], 0.5);
        assert!(ring[2..4].iter().all(|k| k.0 == 399.5 && k.1 == 100.0));
    }

    #[test]
    fn snapping_puts_vertices_on_device_pixels() {
        let c = snapped(vec![(10.3, 20.6, 4.0), (110.49, 20.6, 4.0)], 2.0);
        assert_eq!(c, vec![(10.5, 20.5, 4.0), (110.5, 20.5, 4.0)]);
    }

    #[test]
    fn a_detached_segment_is_its_own_contour() {
        let dock = seg(Slot::Dock, 0.0, 100.0, 400.0, 90.0, 24.0);
        let panel = seg(Slot::Top, 0.0, 0.0, 400.0, 92.0, 24.0);
        assert_eq!(outlines(&[dock, panel]).len(), 2);
    }

    #[test]
    fn equal_widths_join_without_a_step() {
        let dock = seg(Slot::Dock, 0.0, 100.0, 400.0, 90.0, 24.0);
        let tray = seg(Slot::Tray, 0.0, 60.0, 400.0, 40.0, 14.0);
        let c = &outlines(&[dock, tray])[0];
        // The join corners have no room to round (zero-length step edges).
        assert!(c[2..4].iter().all(|k| k.2 == 0.0));
    }

    #[test]
    fn a_bud_grows_and_settles_and_a_closed_segment_goes_away() {
        let mut island = Island::new();
        island.want(Slot::Dock, Some(Target::new(400.0, 90.0, 24.0)));
        island.want(Slot::Caption, Some(Target::new(200.0, 30.0, 12.0)));
        let mut placed = island.step(500.0, 900.0);
        assert_eq!(placed.len(), 2);
        assert!(placed[1].h < 30.0);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(2));
            placed = island.step(500.0, 900.0);
        }
        assert!((placed[1].h - 30.0).abs() < 0.5 && (placed[1].y - 780.0).abs() < 0.5);
        assert!(placed[1].alpha > 0.99);
        island.want(Slot::Caption, None);
        let start = Instant::now();
        while island.segs[Slot::Caption as usize].live && start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(2));
            island.step(500.0, 900.0);
        }
        assert!(!island.segs[Slot::Caption as usize].live);
    }

    #[test]
    fn every_segment_stays_centred_while_the_dock_morphs_open() {
        let mut island = Island::new();
        let dt = 1.0 / 60.0;
        island.want(Slot::Dock, Some(Target::new(400.0, 56.0, 24.0)));
        island.want(Slot::Caption, Some(Target::new(200.0, 30.0, 12.0)));
        for _ in 0..60 {
            island.step_by(dt, 960.0, 1056.0);
        }
        island.want(Slot::Dock, Some(Target::new(640.0, 68.0, 24.0)));
        for _ in 0..90 {
            for p in island.step_by(dt, 960.0, 1056.0) {
                assert!((p.x + p.w / 2.0 - 960.0).abs() < 1e-3, "{:?} centre {}", p.slot as usize, p.x + p.w / 2.0);
            }
        }
    }

    /// How strongly the dock's lit top edge is drawn on its shoulders this frame (1 when nothing sits on it).
    fn dock_edge(placed: &[Placed]) -> f32 {
        for run in runs(placed) {
            let Some(at) = run.iter().position(|p| p.slot == Slot::Dock) else { continue };
            if at == 0 {
                return 1.0;
            }
            // `shoulders` lists only joins with something showing, in run order; the dock's join is the last.
            let joins = shoulders(&run);
            let up = run[at - 1];
            return if up.h >= SHOULDER_FADE { 0.0 } else { joins.last().map_or(0.0, |j| j.0) };
        }
        0.0
    }

    #[test]
    fn the_docks_top_edge_comes_back_smoothly_as_a_segment_tucks_away() {
        let mut island = Island::new();
        let dt = 1.0 / 60.0;
        island.want(Slot::Dock, Some(Target::new(400.0, 56.0, 24.0)));
        island.want(Slot::Top, Some(Target::new(360.0, 300.0, 20.0)));
        for _ in 0..120 {
            island.step_by(dt, 500.0, 900.0);
        }
        // Open: the panel's own top edge is lit, the dock's shoulders under it are not.
        let open = island.step_by(dt, 500.0, 900.0);
        assert_eq!(open.len(), 2);
        assert_eq!(dock_edge(&open), 0.0);
        island.want(Slot::Top, None);
        let mut last = 0.0;
        let mut frames = 0;
        while island.segs[Slot::Top as usize].live {
            let placed = island.step_by(dt, 500.0, 900.0);
            let edge = dock_edge(&placed);
            // The edge never pops in: no frame-to-frame jump, at 60 fps and as the bud is dropped.
            assert!(edge - last <= 0.5, "the dock's top edge jumped from {last} to {edge} at frame {frames}");
            assert!(edge >= last, "the dock's top edge dimmed while the segment tucked away");
            last = edge;
            frames += 1;
            assert!(frames < 120, "the segment never finished tucking away");
        }
        assert_eq!(last, 1.0);
        // Done within the tuck (TUCK settles in well under half a second), not a beat later.
        assert!(frames as f32 * dt < 0.5, "{frames} frames");
    }

    #[test]
    fn shoulders_light_only_beside_a_short_segment() {
        let dock = seg(Slot::Dock, 0.0, 100.0, 400.0, 56.0, 24.0);
        let bud = seg(Slot::Top, 152.0, 94.0, 96.0, 6.0, 20.0);
        let placed = [dock, bud];
        let all = runs(&placed);
        let run = &all[0];
        let s = shoulders(run);
        assert_eq!(s.len(), 1);
        assert!((s[0].0 - 0.5).abs() < 1e-6);
        // Right: the fillet then the dock's top-right corner; left: the dock's top-left corner then the fillet.
        let c = contour(run);
        let (r, l) = (s[0].1[0], s[0].1[1]);
        assert_eq!(((c[r.0].0, c[r.0].1), (c[r.1].0, c[r.1].1)), ((248.0, 100.0), (400.0, 100.0)));
        assert_eq!(((c[l.0].0, c[l.0].1), (c[l.1].0, c[l.1].1)), ((0.0, 100.0), (152.0, 100.0)));
        // A full-height tab: the shoulders stay dark (the look at rest is unchanged).
        let tab = seg(Slot::Caption, 100.0, 70.0, 200.0, 30.0, 12.0);
        assert!(shoulders(&runs(&[dock, tab])[0]).is_empty());
    }

    #[test]
    fn whisper_and_choices_parse() {
        let w = Whisper::parse("Summarize the open PDF?").unwrap();
        assert_eq!(w.prompt, "Summarize the open PDF?");
        let w = Whisper::parse(r#"{"text": "Tidy the desktop?", "prompt": "Tidy my desktop tiles."}"#).unwrap();
        assert_eq!((w.text.as_str(), w.prompt.as_str()), ("Tidy the desktop?", "Tidy my desktop tiles."));
        assert!(Whisper::parse("  ").is_none());
        let c = Choices::parse(
            r#"{"id":"a","title":"Deck","choices":[{"label":"Yes","send":"Yes"},{"key":"revert","run":"/desktop-revert 3"},{"label":"X","run":"rm -rf /"}]}"#,
        )
        .unwrap();
        assert_eq!(c.title, "Deck");
        assert_eq!(c.items[0].action, ChoiceAction::Send("Yes".into()));
        assert_eq!(c.items[1].action, ChoiceAction::Run("/desktop-revert 3".into()));
        assert_eq!(c.items[2].action, ChoiceAction::Dismiss);
    }
}
