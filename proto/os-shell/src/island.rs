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
use gpui::{canvas, div, linear_color_stop, linear_gradient, point, prelude::*, px, AnyElement, PathBuilder, Rgba};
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
    /// The Tape: the day as tracks, and the desktop's past (tape_ui.rs).
    Tape,
    /// Everything the agent needs from the user, as tickets (queue.rs).
    Queue,
    /// The scrolls the agent wrote (artifacts.rs).
    Artifacts,
    /// A model or its provider failed a turn (modelerr.rs).
    ModelError,
}

/// A segment's wanted size, corner radius and gap below it. `column`: it keeps its width instead of
/// snapping to the panel size scale (it is as wide as the column the dock opens into, dock.rs `column`,
/// or needs its own width, `own_width`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Target {
    pub w: f32,
    pub h: f32,
    pub r: f32,
    pub gap: f32,
    pub column: bool,
}

impl Target {
    pub fn new(w: f32, h: f32, r: f32) -> Self {
        Self { w, h, r, gap: 0.0, column: false }
    }

    /// Stands on the column: as wide as the open input under it, one silhouette with no ledge.
    pub fn column(self) -> Self {
        Self { column: true, ..self }
    }

    /// Keeps the width it asks for instead of snapping to the scale (whose widest step is twice the
    /// dock): the catalog must hold its widest card beside its categories.
    pub fn own_width(self) -> Self {
        Self { column: true, ..self }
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

/// The one preset every panel above the dock grows, morphs and resizes on (a close tucks on TUCK).
pub(crate) const PANEL_MORPH: Preset = Preset::Morph;

/// Gap of a detached segment.
pub(crate) const DETACH: f32 = 8.0;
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

    /// Moves toward `t` on `p`, width and height on the one preset (they move together, so every
    /// switch between panels has the same feel).
    fn retarget(&mut self, t: Target, p: Preset) {
        self.w.to_with(t.w, p);
        self.h.to_with(t.h, p);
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

/// The content a panel had before it morphed into another one (a top segment switching kind, or one
/// panel handing its shape to the next): what it was, where it was laid out, the opacity it had at the
/// switch, and its opacity this frame. It fades out over the start of `host`'s travel.
#[derive(Clone, Copy)]
struct PrevTop {
    /// The segment that now holds the shape (the old content is drawn in it).
    host: Slot,
    /// What the old content was: its slot, and its kind when that was the top segment.
    slot: Slot,
    kind: Option<Top>,
    target: Target,
    from_alpha: f32,
    alpha: f32,
}

/// What may hold the one panel above the dock. Only one shows at a time (the owner: "if one is up
/// the others close; they change by morphing"); opening another morphs the shape into it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Panel {
    Seg(Slot),
    Top(Top),
    /// The conversation panel (voice.rs).
    Voice,
}

impl Panel {
    /// The Island segment that draws it (None: the conversation panel draws itself).
    pub(crate) fn slot(self) -> Option<Slot> {
        match self {
            Panel::Seg(s) => Some(s),
            Panel::Top(_) => Some(Slot::Top),
            Panel::Voice => None,
        }
    }

    /// How much it may take the place: ambient status (the caption tab, a Live Activity) only when
    /// nothing else wants it; a transient hint (the OSD, a toast, a whisper) never evicts what the user
    /// has open; everything the user opened or is reading ranks above both.
    fn rank(self) -> u8 {
        match self {
            Panel::Seg(Slot::Activity | Slot::Caption) => 0,
            Panel::Seg(Slot::Osd | Slot::Toast | Slot::Whisper) => 1,
            _ => 2,
        }
    }
}

/// The panels that want to show this frame for `Stage::pick`, bottom to top: the conversation, the
/// segments with a target (Island order), the top segment's kind.
pub(crate) fn stage_wants(voice: bool, segs: &[(Slot, Option<Target>)], top: Option<Top>) -> Vec<Panel> {
    let mut v: Vec<Panel> = Vec::new();
    if voice {
        v.push(Panel::Voice);
    }
    v.extend(segs.iter().filter(|(_, t)| t.is_some()).map(|(s, _)| Panel::Seg(*s)));
    v.extend(top.map(Panel::Top));
    v
}

/// Picks the one panel above the dock: of the highest rank wanted, the one that came last (the one
/// just triggered). When it goes, the newest one still wanted comes back (the conversation, if it is
/// still being read); a hint skipped meanwhile is not queued (it was about its moment).
#[derive(Default)]
pub(crate) struct Stage {
    /// The wanted panels and the frame each started wanting to show.
    since: Vec<(Panel, u64)>,
    frame: u64,
    winner: Option<Panel>,
}

impl Stage {
    /// `wanted`: the panels that want to show this frame, bottom to top (of two that start together,
    /// the later one wins). Returns the one that shows.
    pub(crate) fn pick(&mut self, wanted: &[Panel]) -> Option<Panel> {
        self.frame += 1;
        self.since.retain(|(p, _)| wanted.contains(p));
        for p in wanted {
            if !self.since.iter().any(|(q, _)| q == p) {
                self.since.push((*p, self.frame));
            }
        }
        // `max_by_key` keeps the last of equal keys: the later in `wanted`.
        self.winner = self.since.iter().max_by_key(|(p, at)| (p.rank(), *at)).map(|(p, _)| *p);
        self.winner
    }

    /// The panel that shows (as of the last pick).
    pub(crate) fn winner(&self) -> Option<Panel> {
        self.winner
    }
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

/// The slab as an element: the hovered row's backing.
pub(crate) fn slab_el(left: f32, right: f32, y: f32, h: f32) -> gpui::Div {
    div()
        .absolute()
        .left(px(left))
        .right(px(right))
        .top(px(y))
        .h(px(h))
        .rounded(px(10.0))
        .overflow_hidden()
        .bg(style::key_hover())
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
    /// The one panel above the dock (`Stage`).
    pub(crate) stage: Stage,
    /// The panel size scale: base width and the widest panel (`set_scale`).
    scale: (f32, f32),
    /// How high the stack may rise above the dock's bottom edge (room.rs `reach`; 0: unbounded).
    reach: f32,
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
    pub(crate) tape: crate::tape_ui::Tape,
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
            stage: Stage::default(),
            scale: (0.0, 0.0),
            reach: 0.0,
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
            tape: crate::tape_ui::Tape::new(),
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

    /// The panel size scale's base (the closed dock's width) and the widest a panel may be (the
    /// screen's room), set by the dock each frame.
    pub(crate) fn set_scale(&mut self, base: f32, max: f32) {
        self.scale = (base, max);
    }

    /// How high the stack may rise above the dock's bottom edge (room.rs `reach`), set by the dock each
    /// frame from the screen it is on.
    pub(crate) fn set_reach(&mut self, reach: f32) {
        self.reach = reach;
    }

    /// `t` at its standard size (`os_ui::style::panel_size`) with the dock's corner radius. Without a
    /// scale yet (no dock laid out) it stays as asked.
    fn standard(&self, t: Target) -> Target {
        standard_of(t, self.scale)
    }

    /// `t` held to what is left of the reach above the segments standing under `slot` (their targets),
    /// on the grid, so no segment rises into the top bar. A panel sizes its content to the room itself
    /// (room.rs `Shell::stand_h`); this keeps a stack of several inside it.
    fn fit(&self, slot: Slot, t: Target) -> Target {
        if self.reach <= 0.0 {
            return t;
        }
        let below: f32 = ORDER
            .iter()
            .take_while(|s| **s != slot)
            .map(|s| &self.segs[*s as usize])
            .filter(|s| s.live && s.closing.is_none())
            .map(|s| s.last.h + s.last.gap)
            .sum();
        Target { h: fit_h(t.h, self.reach - below - t.gap), ..t }
    }

    /// Sets what a segment wants this frame (None: it closes).
    pub(crate) fn want(&mut self, slot: Slot, t: Option<Target>) {
        // A panel above the dock takes a standard size (os_ui::style::panel_size) and the dock's corners,
        // inside the room above the dock.
        let t = t.map(|t| if slot == Slot::Dock { t } else { self.fit(slot, self.standard(t)) });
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
            // A bud: a pill on the seam that grows into the panel (PANEL_MORPH, as every panel move).
            let bud = t.w.min(BUD_W);
            s.w.snap(bud);
            s.h.snap(0.0);
            s.alpha = 0.0;
            s.gap.snap(t.gap);
            s.from = (bud, 0.0);
            s.shown = false;
            s.live = true;
            s.retarget(t, PANEL_MORPH);
        } else if s.closing.is_some() {
            // Wanted again while collapsing: it grows back from where it is.
            s.closing = None;
            s.from = (s.w.get(), s.h.get());
            s.shown = false;
            s.retarget(t, PANEL_MORPH);
        } else if s.target != Some(t) {
            if !s.shown {
                s.from = (s.w.get(), s.h.get());
            }
            if slot == Slot::Dock {
                // The dock opening into the input grows on MORPH and closes without a bounce.
                let pick = |cur: f32, to: f32| if to < cur { Preset::Close } else { Preset::Morph };
                s.w.to_with(t.w, pick(s.w.get(), t.w));
                s.h.to_with(t.h, pick(s.h.get(), t.h));
            } else {
                s.retarget(t, PANEL_MORPH);
            }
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
                    self.prev_top = (s.alpha > 0.0).then(|| PrevTop { host: Slot::Top, slot: Slot::Top, kind: Some(old), target: s.last, from_alpha: s.alpha, alpha: s.alpha });
                    s.from = (s.w.get(), s.h.get());
                    s.shown = false;
                    s.alpha = 0.0;
                }
                self.top = Some(kind);
            }
            None => self.prev_top = self.prev_top.filter(|p| p.host != Slot::Top),
        }
        self.want(Slot::Top, top.map(|(_, t)| t));
    }

    /// The one panel moves from segment `from` to segment `to` (`to_top`: the kind it will hold when
    /// `to` is the top segment): `to` takes over `from`'s shape where it is now and morphs on to its own
    /// size, `from`'s content fading out inside it, so two panels never stand on each other and nothing
    /// buds from nothing. Nothing happens unless `from` is up and `to` is not.
    pub(crate) fn hand_over(&mut self, from: Slot, to: Slot, to_top: Option<Top>) {
        if from == to || from == Slot::Dock || to == Slot::Dock {
            return;
        }
        let (f, t) = (from as usize, to as usize);
        if !self.segs[f].live || self.segs[f].closing.is_some() || (self.segs[t].live && self.segs[t].closing.is_none()) {
            return;
        }
        let old_kind = if from == Slot::Top { self.top } else { None };
        let (w, h, gap, alpha, last) = {
            let s = &self.segs[f];
            (s.w.get(), s.h.get(), s.gap.get(), s.alpha, s.last)
        };
        let s = &mut self.segs[f];
        s.live = false;
        s.closing = None;
        s.target = None;
        s.alpha = 0.0;
        s.w.snap(0.0);
        s.h.snap(0.0);
        let s = &mut self.segs[t];
        s.w.snap(w);
        s.h.snap(h);
        s.gap.snap(gap);
        s.from = (w, h);
        s.alpha = 0.0;
        s.shown = false;
        s.closing = None;
        s.target = None;
        s.live = true;
        if to == Slot::Top {
            self.top = to_top;
        }
        self.prev_top = (alpha > 0.0).then(|| PrevTop { host: to, slot: from, kind: old_kind, target: last, from_alpha: alpha, alpha });
    }

    /// The kind of content the top segment shows (also while it collapses).
    pub(crate) fn top(&self) -> Option<Top> {
        self.top.filter(|_| self.segs[Slot::Top as usize].live)
    }

    /// The content a panel had before it morphed into `host`, fading out: what it was (its slot, and
    /// its kind for the top segment), its size and its opacity.
    pub(crate) fn prev_in(&self, host: Slot) -> Option<(Slot, Option<Top>, Target, f32)> {
        self.prev_top.filter(|p| p.host == host).map(|p| (p.slot, p.kind, p.target, p.alpha))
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
        self.step_in(dt, os_ui::motion::mode(), center_x, base_y)
    }

    /// `step_by` in a given motion mode. On Lean no frame steps the springs more than
    /// `os_ui::reveal::LEAN_DT`: a slow frame (llvmpipe while Hyprland slides a workspace) shows a step
    /// of a morph, never its end in one jump.
    fn step_in(&mut self, dt: f32, mode: os_ui::motion::Mode, center_x: f32, base_y: f32) -> Vec<Placed> {
        let reduce = mode.reduce;
        let dt = os_ui::reveal::paced(dt, mode);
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
        // The old content leaves over the first third of the switch's travel.
        let segs = &self.segs;
        self.prev_top = self.prev_top.filter(|p| segs[p.host as usize].live && segs[p.host as usize].closing.is_none()).and_then(|mut p| {
            p.alpha = p.from_alpha * conceal(segs[p.host as usize].travel());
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
            let t = s.target.unwrap_or(Target { w: p.w, h: p.h, r: 0.0, gap: s.gap.get(), column: false });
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

/// `t` at its standard size on the scale `(base, max)` (see `Island::standard`). A column panel keeps
/// its width (the column's, whole pixels) and only its height snaps to the grid.
fn standard_of(t: Target, (base, max): (f32, f32)) -> Target {
    if base <= 0.0 {
        return t;
    }
    let (w, h) = style::panel_size(t.w, t.h, base, max);
    let w = if t.column { t.w.round() } else { w };
    Target { w, h, r: style::RADIUS_STACK, ..t }
}

/// A segment's height `h` held to `room`, in whole grid steps.
fn fit_h(h: f32, room: f32) -> f32 {
    h.min((room.max(0.0) / style::GRID).floor() * style::GRID)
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

/// The first run's contour of `placed` (bottom to top), for tests elsewhere in the crate.
#[cfg(test)]
pub(crate) fn contour_for_test(placed: &[Placed]) -> Vec<(f32, f32, f32)> {
    contour(&runs(placed)[0])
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
/// the bevel on the top edge of each run.
pub(crate) fn silhouette(placed: &[Placed], agent_active: bool) -> AnyElement {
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
                let (x0, x1, _) = top_of(c);
                if x1 - x0 < 2.0 {
                    continue;
                }
                // The lit top edge runs through both top corners' arcs down to their sides, so it follows the
                // border's radius instead of stopping where the corners begin.
                if let Some(Ok(path)) = lit.then(|| top_edge(&rings[i]).build()) {
                    let shade = linear_gradient(90.0, linear_color_stop(glass.bevel_l, 0.0), linear_color_stop(glass.bevel_r, 1.0));
                    window.paint_path(path, shade);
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

    const FULL: os_ui::motion::Mode = os_ui::motion::Mode { lean: false, reduce: false };
    const LEAN: os_ui::motion::Mode = os_ui::motion::Mode { lean: true, reduce: false };

    #[test]
    fn one_panel_at_a_time_the_newest_wins() {
        let mut st = Stage::default();
        let conv = Panel::Voice;
        let switcher = Panel::Top(Top::Switcher);
        let tray = Panel::Seg(Slot::Tray);
        assert_eq!(st.pick(&[]), None);
        assert_eq!(st.pick(&[conv]), Some(conv));
        // The switcher opened over the conversation: it takes the place.
        assert_eq!(st.pick(&[conv, switcher]), Some(switcher));
        // The tray comes after it: the newest wins, the others stand down.
        assert_eq!(st.pick(&[conv, tray, switcher]), Some(tray));
        // Two starting together: the later one in the stack.
        let mut st = Stage::default();
        assert_eq!(st.pick(&stage_wants(true, &[(Slot::Tray, Some(Target::new(1.0, 1.0, 0.0)))], None)), Some(tray));
    }

    #[test]
    fn a_hint_never_evicts_what_the_user_has_open() {
        let mut st = Stage::default();
        let conv = Panel::Voice;
        let osd = Panel::Seg(Slot::Osd);
        assert_eq!(st.pick(&[conv]), Some(conv));
        assert_eq!(st.pick(&[conv, osd]), Some(conv), "the OSD is skipped");
        assert_eq!(st.pick(&[conv, osd, Panel::Seg(Slot::Toast)]), Some(conv));
        // Alone it shows; the caption tab (ambient) gives way to it.
        let mut st = Stage::default();
        assert_eq!(st.pick(&[Panel::Seg(Slot::Caption)]), Some(Panel::Seg(Slot::Caption)));
        assert_eq!(st.pick(&[Panel::Seg(Slot::Caption), osd]), Some(osd));
        // A skipped hint is not queued: when the conversation goes, the hint is gone too.
        let mut st = Stage::default();
        st.pick(&[conv]);
        st.pick(&[conv, osd]);
        assert_eq!(st.pick(&[]), None);
    }

    #[test]
    fn closing_the_newest_returns_to_the_previous_one_while_it_is_still_wanted() {
        let mut st = Stage::default();
        let conv = Panel::Voice;
        let picker = Panel::Top(Top::Picker);
        st.pick(&[conv]);
        assert_eq!(st.pick(&[conv, picker]), Some(picker));
        // The picker closes: the conversation is still being read, it comes back.
        assert_eq!(st.pick(&[conv]), Some(conv));
        // A kind switch of the top segment is a new trigger.
        st.pick(&[conv, Panel::Top(Top::Menu)]);
        assert_eq!(st.pick(&[conv, Panel::Top(Top::Launcher)]), Some(Panel::Top(Top::Launcher)));
        // The conversation was dismissed meanwhile: nothing comes back.
        assert_eq!(st.pick(&[]), None);
    }

    fn settle(island: &mut Island, mode: os_ui::motion::Mode) -> Vec<Placed> {
        let mut placed = island.step_in(1.0 / 60.0, mode, 500.0, 900.0);
        for _ in 0..240 {
            if !island.moving {
                break;
            }
            placed = island.step_in(1.0 / 60.0, mode, 500.0, 900.0);
        }
        placed
    }

    /// `settle` on a dock whose bottom edge is at `base`.
    fn settle_at(island: &mut Island, base: f32) -> Vec<Placed> {
        let mut placed = island.step_in(1.0 / 60.0, FULL, 500.0, base);
        for _ in 0..600 {
            if !island.moving {
                break;
            }
            placed = island.step_in(1.0 / 60.0, FULL, 500.0, base);
        }
        placed
    }

    #[test]
    fn one_panel_morphs_into_the_next_instead_of_stacking() {
        let mut island = Island::new();
        island.set_scale(400.0, 1600.0);
        island.want(Slot::Dock, Some(Target::new(400.0, 56.0, 24.0)));
        island.want(Slot::Osd, Some(Target::new(300.0, 36.0, 4.0)));
        let placed = settle(&mut island, FULL);
        let osd = *placed.iter().find(|p| p.slot == Slot::Osd).unwrap();
        // The choices replace it: the shape is handed over where it is and morphs on.
        island.hand_over(Slot::Osd, Slot::Choices, None);
        island.want(Slot::Osd, None);
        island.want(Slot::Choices, Some(Target::new(700.0, 58.0, 14.0)));
        let first = island.step_in(1.0 / 60.0, FULL, 500.0, 900.0);
        let above: Vec<&Placed> = first.iter().filter(|p| p.slot != Slot::Dock).collect();
        assert_eq!(above.len(), 1, "one panel above the dock");
        assert_eq!(above[0].slot, Slot::Choices);
        assert!(above[0].w >= osd.w && above[0].w < 600.0, "it starts from the OSD's shape: {}", above[0].w);
        assert!(island.prev_in(Slot::Choices).is_some_and(|(slot, _, _, a)| slot == Slot::Osd && a > 0.0), "the old content fades inside it");
        let placed = settle(&mut island, FULL);
        let c = placed.iter().find(|p| p.slot == Slot::Choices).unwrap();
        assert_eq!((c.w, c.h), (800.0, 64.0), "a standard size: 2x the dock, the height on the grid");
    }

    #[test]
    fn every_panel_takes_a_standard_size_and_the_same_morph() {
        let mut island = Island::new();
        island.set_scale(420.0, 2000.0);
        let steps = os_ui::style::PANEL_STEPS.map(|s| (s * 420.0f32).round());
        for (slot, w, h) in [(Slot::Osd, 300.0, 36.0), (Slot::Choices, 500.0, 42.0), (Slot::Tray, 640.0, 40.0), (Slot::Top, 760.0, 333.0), (Slot::Toast, 900.0, 64.0)] {
            island.want(slot, Some(Target::new(w, h, 6.0)));
            let t = island.segs[slot as usize].target.unwrap();
            assert!(steps.contains(&t.w), "{slot:?}: {}", t.w);
            assert_eq!(t.h % os_ui::style::GRID, 0.0, "{slot:?}: {}", t.h);
            assert_eq!(t.r, os_ui::style::RADIUS_STACK);
            let s = &island.segs[slot as usize];
            assert_eq!((s.w.preset(), s.h.preset()), (PANEL_MORPH, PANEL_MORPH), "{slot:?} grows on the one preset");
        }
        // A resize between two sizes: both axes on the same preset, whichever way they go.
        settle(&mut island, FULL);
        island.want(Slot::Top, Some(Target::new(300.0, 500.0, 6.0)));
        let s = &island.segs[Slot::Top as usize];
        assert_eq!((s.w.preset(), s.h.preset()), (PANEL_MORPH, PANEL_MORPH));
    }

    #[test]
    fn a_width_change_while_shown_glides_on_lean_too() {
        for mode in [FULL, LEAN] {
            let mut island = Island::new();
            island.set_scale(400.0, 1600.0);
            island.want(Slot::Dock, Some(Target::new(400.0, 56.0, 24.0)));
            island.want(Slot::Osd, Some(Target::new(300.0, 36.0, 4.0)));
            settle(&mut island, mode);
            // The next workspace's hint is wider: the shown segment morphs across.
            island.want(Slot::Osd, Some(Target::new(500.0, 36.0, 4.0)));
            // A slow compositor frame (a quarter second) on Lean is a step, never the whole way.
            let dt = if mode.lean { 0.25 } else { 1.0 / 60.0 };
            let mut widths = vec![];
            for _ in 0..40 {
                let w = island.step_in(dt, mode, 500.0, 900.0).iter().find(|p| p.slot == Slot::Osd).unwrap().w;
                widths.push(w);
                if !island.moving {
                    break;
                }
            }
            let between = widths.iter().filter(|w| **w > 401.0 && **w < 599.0).count();
            assert!(between >= 3, "{mode:?}: {widths:?}");
            assert_eq!(*widths.last().unwrap(), 600.0);
        }
    }

    #[test]
    fn no_segment_rises_into_the_top_bar() {
        use crate::{dockscale, room};
        for h in [720.0, 768.0, 800.0, 900.0, 1080.0] {
            for pct in [75, 100, 150] {
                let pct = dockscale::effective(pct, h);
                let d = dockscale::Dims::new(pct);
                let band = dockscale::zone(pct);
                let room = room::panel_room(h, band);
                let mut island = Island::new();
                island.set_scale(420.0, 1600.0);
                island.set_reach(room::reach(room, band));
                island.want(Slot::Dock, Some(Target::new(420.0, d.closed_h, d.r)));
                // A panel asking for more than the screen has, alone and on a Plan Strip.
                for plan in [false, true] {
                    island.want(Slot::Plan, plan.then(|| Target::new(640.0, 317.0, 24.0).column()));
                    island.want_top(Some((Top::Settings, Target::new(560.0, 2000.0, 24.0).detached())));
                    let base = h - dockscale::DOCK_MARGIN;
                    let placed = settle_at(&mut island, base);
                    let top = placed.iter().map(|p| p.y).fold(f32::MAX, f32::min);
                    assert!(top >= room::BAR_GAP + crate::topbar::BAR_H, "{h} {pct} {plan}: the stack's top at {top}");
                    let seg = placed.iter().find(|p| p.slot == Slot::Top).unwrap();
                    assert!(seg.h <= room::stand(room, true), "{h} {pct} {plan}: {}", seg.h);
                    assert_eq!(seg.h % style::GRID, 0.0);
                }
            }
        }
        // A panel that fits keeps its height.
        let mut island = Island::new();
        island.set_scale(420.0, 1600.0);
        island.set_reach(room::reach(room::panel_room(768.0, 112.0), 112.0));
        island.want(Slot::Dock, Some(Target::new(420.0, 92.0, 24.0)));
        island.want_top(Some((Top::Queue, Target::new(560.0, 300.0, 24.0))));
        assert_eq!(island.segs[Slot::Top as usize].target.unwrap().h, 304.0);
    }

    #[test]
    fn a_column_panel_is_as_wide_as_the_column_on_every_screen() {
        // The @ picker stands on the open input: never wider (or narrower) than it, at any width and key count.
        for vw in [800.0, 1024.0, 1280.0, 1366.0, 1600.0, 1920.0] {
            for slots in 4..=10 {
                let c = crate::dock::column(vw, slots, None);
                let mut island = Island::new();
                island.set_scale(c.closed, vw - 120.0);
                island.want(Slot::Dock, Some(Target::new(c.w, 56.0, style::RADIUS_BODY)));
                island.want_top(Some((Top::Picker, Target::new(c.w, 12.0 + 30.0 + 3.0 * 36.0, style::RADIUS).column())));
                let placed = settle(&mut island, FULL);
                let pick = placed.iter().find(|p| p.slot == Slot::Top).unwrap();
                let dock = placed.iter().find(|p| p.slot == Slot::Dock).unwrap();
                assert_eq!(pick.w, c.w.round(), "{vw} / {slots}");
                assert_eq!(pick.content_w, c.w.round(), "{vw} / {slots}: content laid out at the column");
                assert!((pick.x + pick.w / 2.0 - (dock.x + dock.w / 2.0)).abs() < 0.01, "{vw} / {slots}: centred on the input");
                assert_eq!(pick.h % style::GRID, 0.0);
                assert_eq!(pick.r, style::RADIUS_STACK);
            }
        }
    }
}
