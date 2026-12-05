//! Live Activities: anything long-running lives in the Island (research F5). A producer starts,
//! updates and ends an activity by id through the inbox, `/activity <json>`, written by `os-ctl
//! activity`, os-mcp's `activity` tool and the automations' `activity` action; the shell adds its own
//! for running tile countdowns (tileapps.rs) and the screen recording.
//!
//! `{"op": "start"|"update"|"end"|"expand", "id", "kind", "title", "progress": 0..1, "ends_at": unix
//! seconds | RFC 3339 | "YYYY-MM-DDTHH:MM[:SS]" (local) | "HH:MM" (the next one), "glyph": <Lucide
//! name>, "plate": <plate hue>, "actions": [{"label", "run": "<os-ctl verb>"}]}`. `start` needs kind and
//! title and replaces an activity with the same id; `update` changes the fields it names (an unknown id
//! with kind and title starts it); `expand` opens or closes the Island's details without the pointer.
//!
//! The Island shows the most important activity as a small segment on the dock above the orb (its
//! plate with the glyph, a mono title, a dot countdown or dot progress) and up to two more as dots;
//! hovering morphs it into the details and the activity's action keys; an activity that ends tucks
//! away. The orb's matrix shows the same state (orb.rs `Face`).
//!
//! Priority: recording > call > a timer in its last minute > the agent's turn > progress (timers,
//! builds, downloads, custom) > media; a tie goes to the one ending first, then the newest. A finished
//! timer or a full progress reads DONE for 15 s and leaves; one nobody updates goes stale (30 min; 4 h
//! for media and calls). Nothing here asks for frames: a visible clock wakes the dock once a second.
use crate::i18n::{self, Sentence};
use crate::island::{Slot, Target};
use crate::{dotmatrix, orb, style, AgentState, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_ui::icons::{icon, Icon};
use os_ui::style::Plate;
use serde_json::Value;
use std::time::{Duration, Instant};

/// The agent's turn in the priority order (it is the caption tab and the orb's spinner, not an activity).
pub(crate) const AGENT_TURN: u8 = 3;
/// A finished activity reads DONE this long before it leaves.
const DONE_HOLD: f64 = 15.0;
const STALE: f64 = 30.0 * 60.0;
const STALE_LONG: f64 = 4.0 * 3600.0;
const MAX_ACTIONS: usize = 3;
const MAX_TITLE: usize = 48;
const MAX_LABEL: usize = 16;
/// Activities kept at most (the oldest goes first).
const MAX_LIVE: usize = 12;
/// More activities than the top one, shown as dots.
const MORE_DOTS: usize = 2;

const TAB_H: f32 = 30.0;
const OPEN_W: f32 = 360.0;
/// Advance of a mono 10 px character (estimates widths).
const MONO_10: f32 = 6.2;
/// Characters of the compact title.
const TITLE_CHARS: usize = 18;
const DOT: f32 = 1.6;
const BIG_DOT: f32 = 2.4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Timer,
    Progress,
    Media,
    Call,
    Build,
    Download,
    Recording,
    Custom,
}

impl Kind {
    const ALL: [Kind; 8] = [Kind::Timer, Kind::Progress, Kind::Media, Kind::Call, Kind::Build, Kind::Download, Kind::Recording, Kind::Custom];

    fn key(self) -> &'static str {
        match self {
            Kind::Timer => "timer",
            Kind::Progress => "progress",
            Kind::Media => "media",
            Kind::Call => "call",
            Kind::Build => "build",
            Kind::Download => "download",
            Kind::Recording => "recording",
            Kind::Custom => "custom",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        let s = s.trim().to_ascii_lowercase();
        Kind::ALL.into_iter().find(|k| k.key() == s)
    }

    fn icon(self) -> Icon {
        match self {
            Kind::Timer => Icon::Clock,
            Kind::Progress => Icon::Loader,
            Kind::Media => Icon::Music,
            Kind::Call => Icon::User,
            Kind::Build => Icon::Package,
            Kind::Download => Icon::Download,
            Kind::Recording => Icon::Video,
            Kind::Custom => Icon::Sparkles,
        }
    }

    fn label(self) -> &'static str {
        i18n::t(match self {
            Kind::Timer => "act_timer",
            Kind::Progress => "act_progress",
            Kind::Media => "act_media",
            Kind::Call => "act_call",
            Kind::Build => "act_build",
            Kind::Download => "act_download",
            Kind::Recording => "act_recording",
            Kind::Custom => "act_custom",
        })
    }
}

/// What an action key does.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Run {
    /// `os-ctl` with these arguments (no shell).
    Ctl(Vec<String>),
    /// One of the shell's own commands (a tile countdown's OPEN).
    Command(String),
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Action {
    pub label: String,
    pub run: Run,
}

/// Who keeps the activity: a producer through the inbox, or the shell itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Source {
    Ctl,
    Tile,
    Recording,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Activity {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub progress: Option<f32>,
    /// Unix seconds when it ends (a timer's zero, an ETA).
    pub ends_at: Option<f64>,
    pub glyph: Option<Icon>,
    pub plate: Option<Plate>,
    pub actions: Vec<Action>,
    /// Unix seconds when it started (a countdown's ring runs from here to `ends_at`).
    pub started: f64,
    pub updated: f64,
    pub source: Source,
    /// A frozen count of seconds (a paused recording): no clock ticks.
    pub held: Option<u64>,
}

/// What an activity reads now.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Reading {
    /// Whole seconds left (rounded up).
    Left(u64),
    /// Whole seconds since it started (a recording).
    Elapsed(u64),
    Percent(f32),
    Done,
    /// Nothing to count (media, a call): its kind.
    Live,
}

impl Activity {
    pub fn new(id: &str, kind: Kind, title: &str, now: f64, source: Source) -> Self {
        Self { id: id.to_string(), kind, title: title.to_string(), progress: None, ends_at: None, glyph: None, plate: None, actions: Vec::new(), started: now, updated: now, source, held: None }
    }

    fn left(&self, now: f64) -> Option<f64> {
        self.ends_at.map(|e| (e - now).max(0.0))
    }

    /// When it finished (its end passed, or its progress became full).
    fn finished_at(&self) -> Option<f64> {
        match (self.ends_at, self.progress) {
            (Some(e), _) => Some(e),
            (None, Some(p)) if p >= 1.0 => Some(self.updated),
            _ => None,
        }
    }

    pub fn done(&self, now: f64) -> bool {
        self.finished_at().is_some_and(|t| now >= t)
    }

    /// Higher is more important; the agent's turn sits at `AGENT_TURN`.
    pub fn rank(&self, now: f64) -> u8 {
        match self.kind {
            Kind::Recording => 6,
            Kind::Call => 5,
            Kind::Timer if self.left(now).is_some_and(|l| l < 60.0) => 4,
            Kind::Media => 1,
            _ => 2,
        }
    }

    pub fn reading(&self, now: f64) -> Reading {
        if self.done(now) {
            Reading::Done
        } else if let Some(l) = self.left(now) {
            Reading::Left(l.ceil() as u64)
        } else if let Some(p) = self.progress {
            Reading::Percent(p)
        } else if self.kind == Kind::Recording {
            Reading::Elapsed(self.held.unwrap_or_else(|| (now - self.started).max(0.0) as u64))
        } else {
            Reading::Live
        }
    }

    /// How full its ring is: the share of a countdown left (of its last minute, in that minute), or the
    /// progress.
    pub fn fraction(&self, now: f64) -> Option<f32> {
        if let (Some(e), Some(left)) = (self.ends_at, self.left(now)) {
            let total = if left < 60.0 { 60.0f64.min(e - self.started) } else { e - self.started };
            return (total > 0.0).then(|| (left / total).clamp(0.0, 1.0) as f32);
        }
        self.progress
    }

    pub fn expired(&self, now: f64) -> bool {
        if self.finished_at().is_some_and(|t| now >= t + DONE_HOLD) {
            return true;
        }
        let stale = match self.kind {
            Kind::Recording => return false,
            Kind::Media | Kind::Call => STALE_LONG,
            _ => STALE,
        };
        self.ends_at.is_none() && now - self.updated > stale
    }

    /// It shows a clock that changes every second; the unix second its digits turn on.
    fn tick_anchor(&self, now: f64) -> Option<f64> {
        if self.done(now) {
            return None;
        }
        self.ends_at.or((self.kind == Kind::Recording && self.held.is_none()).then_some(self.started))
    }

    fn icon(&self) -> Icon {
        self.glyph.unwrap_or(self.kind.icon())
    }

    fn apply(&mut self, f: Fields, now: f64) {
        if let Some(k) = f.kind {
            self.kind = k;
        }
        if let Some(t) = f.title {
            self.title = t;
        }
        if f.progress.is_some() {
            self.progress = f.progress;
        }
        if f.ends_at.is_some() {
            self.ends_at = f.ends_at;
        }
        if f.glyph.is_some() {
            self.glyph = f.glyph;
        }
        if f.plate.is_some() {
            self.plate = f.plate;
        }
        if let Some(a) = f.actions {
            self.actions = a;
        }
        self.updated = now;
    }
}

/// The fields a command names.
#[derive(Clone, Default, PartialEq, Debug)]
pub(crate) struct Fields {
    kind: Option<Kind>,
    title: Option<String>,
    progress: Option<f32>,
    ends_at: Option<f64>,
    glyph: Option<Icon>,
    plate: Option<Plate>,
    actions: Option<Vec<Action>>,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Op {
    Start(Activity),
    Update(String, Fields),
    End(String),
    /// Opens or closes the details (of the top activity).
    Expand,
}

fn id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || "_.:#-".contains(c))
}

/// One inbox command (see the module comment).
pub(crate) fn parse(json: &str, now: f64) -> Result<Op, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("not JSON: {e}"))?;
    let op = v["op"].as_str().unwrap_or("start");
    if op == "expand" {
        return Ok(Op::Expand);
    }
    let id = v["id"].as_str().unwrap_or("").trim();
    if !id_ok(id) {
        return Err(format!("id \"{id}\": 1-64 letters, digits or _.:#-"));
    }
    match op {
        "end" => Ok(Op::End(id.to_string())),
        "update" => Ok(Op::Update(id.to_string(), fields(&v, now)?)),
        "start" => {
            let f = fields(&v, now)?;
            let kind = f.kind.ok_or("start needs a kind")?;
            let title = f.title.clone().ok_or("start needs a title")?;
            let mut a = Activity::new(id, kind, &title, now, Source::Ctl);
            a.apply(f, now);
            Ok(Op::Start(a))
        }
        other => Err(format!("op \"{other}\" is not start, update, end or expand")),
    }
}

fn fields(v: &Value, now: f64) -> Result<Fields, String> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let kind = match s("kind") {
        Some(k) => Some(Kind::parse(k).ok_or_else(|| format!("kind \"{k}\" is one of {}", Kind::ALL.map(Kind::key).join(", ")))?),
        None => None,
    };
    let title = s("title").map(|t| t.chars().filter(|c| !c.is_control()).take(MAX_TITLE).collect::<String>());
    let progress = match v.get("progress") {
        None | Some(Value::Null) => None,
        Some(p) => {
            let p = p.as_f64().or_else(|| p.as_str().and_then(|s| s.trim().parse().ok())).ok_or("progress is a number 0..1")?;
            if !(0.0..=1.0).contains(&p) {
                return Err(format!("progress {p} is not within 0..1"));
            }
            Some(p as f32)
        }
    };
    let ends_at = ends_at(v.get("ends_at").unwrap_or(&Value::Null), now)?;
    let glyph = match s("glyph") {
        Some(g) => Some(*Icon::ALL.iter().find(|i| i.name() == g).ok_or_else(|| format!("glyph \"{g}\" is not a Lucide icon the OS ships"))?),
        None => None,
    };
    let plate = match s("plate") {
        Some(p) => Some(Plate::parse(p).ok_or_else(|| format!("plate \"{p}\" is one of {}", Plate::ALL.map(Plate::key).join(", ")))?),
        None => None,
    };
    let actions = match v.get("actions") {
        None | Some(Value::Null) => None,
        Some(Value::Array(list)) if list.len() <= MAX_ACTIONS => Some(list.iter().map(action).collect::<Result<Vec<_>, _>>()?),
        Some(_) => return Err(format!("actions: at most {MAX_ACTIONS} of {{label, run}}")),
    };
    Ok(Fields { kind, title, progress, ends_at, glyph, plate, actions })
}

/// `{"label", "run": "<os-ctl verb and arguments>"}` (a leading "os-ctl" is allowed).
fn action(v: &Value) -> Result<Action, String> {
    let label = v["label"].as_str().map(str::trim).filter(|l| (1..=MAX_LABEL).contains(&l.chars().count())).ok_or(format!("an action's label is 1-{MAX_LABEL} characters"))?;
    let run = v["run"].as_str().unwrap_or("").trim();
    let run = run.strip_prefix("os-ctl ").unwrap_or(run);
    let words: Vec<String> = run.split_whitespace().map(str::to_string).collect();
    let safe = |w: &String| w.chars().all(|c| c.is_ascii_alphanumeric() || "._:+/=@-".contains(c));
    if words.is_empty() || !words.iter().all(safe) {
        return Err(format!("action \"{label}\": run is an os-ctl verb with plain arguments"));
    }
    Ok(Action { label: label.sentence(), run: Run::Ctl(words) })
}

/// Unix seconds from a number, RFC 3339, a local "YYYY-MM-DDTHH:MM[:SS]", or a local "HH:MM" (the next one).
fn ends_at(v: &Value, now: f64) -> Result<Option<f64>, String> {
    use chrono::{Local, NaiveDateTime, NaiveTime, TimeZone};
    let s = match v {
        Value::Null => return Ok(None),
        Value::Number(n) => return n.as_f64().map(Some).ok_or("ends_at".into()),
        Value::String(s) => s.trim(),
        _ => return Err("ends_at is unix seconds or an ISO 8601 time".into()),
    };
    if let Ok(n) = s.parse::<f64>() {
        return Ok(Some(n));
    }
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Ok(Some(t.timestamp_millis() as f64 / 1000.0));
    }
    let local = |t: NaiveDateTime| Local.from_local_datetime(&t).earliest().map(|t| t.timestamp_millis() as f64 / 1000.0);
    for fmt in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Some(t) = NaiveDateTime::parse_from_str(s, fmt).ok().and_then(local) {
            return Ok(Some(t));
        }
    }
    if let Some(time) = NaiveTime::parse_from_str(s, "%H:%M").ok() {
        let today = Local.timestamp_opt(now as i64, 0).single().map(|d| d.date_naive()).ok_or("ends_at: no local date")?;
        for day in [today, today.succ_opt().unwrap_or(today)] {
            if let Some(t) = local(day.and_time(time)).filter(|t| *t > now) {
                return Ok(Some(t));
            }
        }
    }
    Err(format!("ends_at \"{s}\" is unix seconds or an ISO 8601 time"))
}

/// The activities and the Island segment's state.
#[derive(Default)]
pub(crate) struct Activities {
    list: Vec<Activity>,
    /// `os-ctl activity expand`, or a click: the details stay open without the pointer.
    pub pinned: bool,
    pub hover: bool,
    /// What the segment showed: the top activity and whether it was open (a change reveals the
    /// content again while the segment morphs).
    shown: Option<(String, bool)>,
    /// Activities that finished and left, oldest first (the away summary reads them, away.rs).
    finished: Vec<Finished>,
}

/// A finished activity, as the away summary lists it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Finished {
    /// Unix seconds when it finished.
    pub at: f64,
    pub id: String,
    pub title: String,
    /// Its first shell command (a tile countdown's OPEN), where a row of the summary leads.
    pub open: Option<String>,
}

/// Finished activities kept at most.
const FINISHED_KEPT: usize = 24;

impl Finished {
    fn of(a: &Activity, at: f64) -> Self {
        let open = a.actions.iter().find_map(|x| match &x.run {
            Run::Command(c) => Some(c.clone()),
            Run::Ctl(_) => None,
        });
        Finished { at, id: a.id.clone(), title: a.title.clone(), open }
    }
}

impl Activities {
    pub fn apply(&mut self, op: Op, now: f64) -> Result<(), String> {
        match op {
            Op::Start(a) => self.put(a),
            Op::Update(id, f) => match self.list.iter_mut().find(|a| a.id == id) {
                Some(a) => a.apply(f, now),
                None => {
                    let (Some(kind), Some(title)) = (f.kind, f.title.clone()) else { return Err(format!("no activity \"{id}\"")) };
                    let mut a = Activity::new(&id, kind, &title, now, Source::Ctl);
                    a.apply(f, now);
                    self.put(a);
                }
            },
            Op::End(id) => {
                let Some(i) = self.list.iter().position(|a| a.id == id) else { return Err(format!("no activity \"{id}\"")) };
                let a = self.list.remove(i);
                // A producer ending its download or build finished it; a call or a song just stopped.
                if !matches!(a.kind, Kind::Media | Kind::Call | Kind::Recording) {
                    self.log_finished(Finished::of(&a, a.finished_at().unwrap_or(now).min(now)));
                }
            }
            Op::Expand => self.pinned = !self.pinned,
        }
        Ok(())
    }

    fn put(&mut self, a: Activity) {
        self.list.retain(|x| x.id != a.id);
        self.list.push(a);
        if self.list.len() > MAX_LIVE {
            self.list.remove(0);
        }
    }

    /// Replaces the activities the shell keeps for `source`. One that went away right as it finished
    /// stays to read DONE. True when the set changed.
    pub fn sync(&mut self, source: Source, fresh: Vec<Activity>, now: f64) -> bool {
        let ids = |list: &[Activity]| list.iter().filter(|a| a.source == source).map(|a| a.id.clone()).collect::<Vec<_>>();
        let before = ids(&self.list);
        self.list.retain(|a| a.source != source || (a.done(now + 1.5) && !fresh.iter().any(|f| f.id == a.id)));
        for a in fresh {
            self.list.push(a);
        }
        ids(&self.list) != before
    }

    /// Drops what expired. True when something went.
    pub fn prune(&mut self, now: f64) -> bool {
        let n = self.list.len();
        let gone: Vec<Finished> = self.list.iter().filter(|a| a.expired(now)).filter_map(|a| a.finished_at().map(|at| Finished::of(a, at))).collect();
        gone.into_iter().for_each(|f| self.log_finished(f));
        self.list.retain(|a| !a.expired(now));
        if self.list.is_empty() {
            self.pinned = false;
        }
        self.list.len() != n
    }

    fn log_finished(&mut self, f: Finished) {
        self.finished.retain(|x| x.id != f.id);
        self.finished.push(f);
        let excess = self.finished.len().saturating_sub(FINISHED_KEPT);
        self.finished.drain(..excess);
    }

    /// What finished at `since` or later: the ones that left and the ones still reading DONE.
    pub fn finished_since(&self, since: f64) -> Vec<Finished> {
        let mut out: Vec<Finished> = self.finished.iter().filter(|f| f.at >= since).cloned().collect();
        for a in &self.list {
            if let Some(at) = a.finished_at().filter(|at| *at >= since && *at <= os_genui::apps::unix_now()) {
                if !out.iter().any(|f| f.id == a.id) {
                    out.push(Finished::of(a, at));
                }
            }
        }
        out
    }

    /// Most important first.
    pub fn ranked(&self, now: f64) -> Vec<&Activity> {
        let mut v: Vec<&Activity> = self.list.iter().collect();
        v.sort_by(|a, b| {
            b.rank(now)
                .cmp(&a.rank(now))
                .then(a.ends_at.unwrap_or(f64::MAX).total_cmp(&b.ends_at.unwrap_or(f64::MAX)))
                .then(b.started.total_cmp(&a.started))
        });
        v
    }

    pub fn top(&self, now: f64) -> Option<&Activity> {
        self.ranked(now).into_iter().next()
    }

    fn open(&self) -> bool {
        self.hover || self.pinned
    }

    /// The next unix second something changes by itself: one finishes or expires, or (`clocks`) a
    /// shown clock turns.
    fn next_change(&self, now: f64, clocks: bool) -> Option<f64> {
        let shown = if self.open() { self.list.len() } else { 1 };
        let ticks = self.ranked(now).into_iter().take(shown).filter_map(|a| a.tick_anchor(now)).map(|at| {
            let phase = (at - now).rem_euclid(1.0);
            now + if phase < 0.01 { 1.0 } else { phase }
        });
        let ends = self.list.iter().flat_map(|a| {
            let fin = a.finished_at();
            let stale = (a.ends_at.is_none() && a.kind != Kind::Recording).then(|| a.updated + if matches!(a.kind, Kind::Media | Kind::Call) { STALE_LONG } else { STALE });
            [fin, fin.map(|t| t + DONE_HOLD), stale, a.ends_at.map(|e| e - 60.0)]
        });
        ends.flatten().filter(|t| *t > now).chain(ticks.filter(|_| clocks)).min_by(f64::total_cmp)
    }
}

/// Whole percent of a progress (0.42 reads 42, not 41).
fn percent(p: f32) -> u32 {
    (p.clamp(0.0, 1.0) * 100.0 + 1e-3).floor() as u32
}

/// "05:07", "1:02:03".
fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

/// The first letter of a title, as the orb draws it.
fn initial(title: &str) -> Option<char> {
    title.chars().find(|c| c.is_alphanumeric()).and_then(|c| c.to_string().sentence().chars().next()).filter(|c| dotmatrix::body_rows(*c).is_some())
}

/// What the orb's matrix shows for an activity.
pub(crate) fn face(a: &Activity, now: f64) -> orb::Face {
    let mask = match a.reading(now) {
        Reading::Done => orb::Mask::Check,
        Reading::Left(s) if s < 60 => orb::Mask::Digits(s as u8),
        // The leading minute digits of the Island's mm:ss clock (8:51 left reads 8).
        Reading::Left(s) => orb::Mask::Digits((s / 60).min(99) as u8),
        Reading::Percent(p) => orb::Mask::Digits(percent(p).min(99) as u8),
        Reading::Elapsed(_) | Reading::Live => match a.kind {
            Kind::Recording => orb::Mask::Rec,
            Kind::Media => orb::Mask::Note,
            _ => initial(&a.title).map_or(orb::Mask::Blank, orb::Mask::Letter),
        },
    };
    orb::Face { mask, ring: a.fraction(now), red: false }
}

fn now() -> f64 {
    os_genui::apps::unix_now()
}

fn mono(size: f32, color: gpui::Rgba, text: impl Into<gpui::SharedString>) -> gpui::Div {
    div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text.into())
}

/// The activity's plate (its hue, or a key) with its glyph.
fn plate(a: &Activity, size: f32) -> gpui::Div {
    let (bg, ink, edge) = match a.plate {
        Some(p) => (p.fill(), p.ink(), p.fill()),
        None => (style::key(), style::text(), style::edge()),
    };
    div().flex_none().size(px(size)).rounded(px(style::RADIUS_KEY)).bg(bg).border_1().border_color(edge).flex().items_center().justify_center().child(icon(a.icon(), (size * 0.6).round(), ink))
}

/// A row of `n` dots, the share `p` of them lit.
fn dot_bar(p: f32, n: usize, d: f32) -> gpui::Div {
    let lit = (p.clamp(0.0, 1.0) * n as f32).round() as usize;
    div().flex_none().flex().items_center().gap(px(d * 0.8)).children((0..n).map(move |i| div().size(px(d)).rounded_full().bg(if i < lit { style::text() } else { style::dot_off_glass() })))
}

fn dot_bar_w(n: usize, d: f32) -> f32 {
    n as f32 * d + n.saturating_sub(1) as f32 * d * 0.8
}

/// The reading as drawn (a dot clock, dot progress, DONE or the kind), and its width.
fn reading_el(a: &Activity, now: f64, dot: f32, bar: usize) -> (AnyElement, f32) {
    let text = |s: String, color| (mono(10.0, color, s.clone()).into_any_element(), s.chars().count() as f32 * MONO_10);
    match a.reading(now) {
        Reading::Left(s) | Reading::Elapsed(s) => {
            let c = clock(s);
            // Dots land on whole pixels: the width is measured with them rounded up.
            (dotmatrix::dot_text(&c, dot, style::text(), style::dot_off_glass()), dotmatrix::width_for(c.chars().count(), dot.ceil()))
        }
        Reading::Percent(p) => (dot_bar(p, bar, dot * 1.6).into_any_element(), dot_bar_w(bar, dot * 1.6)),
        Reading::Done => text(i18n::t("act_done").to_string(), style::text()),
        Reading::Live => text(a.kind.label().to_string(), style::faint()),
    }
}

/// A short reading in mono (the details' other rows).
fn reading_text(a: &Activity, now: f64) -> String {
    match a.reading(now) {
        Reading::Left(s) | Reading::Elapsed(s) => clock(s),
        Reading::Percent(p) => format!("{}%", percent(p)),
        Reading::Done => i18n::t("act_done").to_string(),
        Reading::Live => a.kind.label().to_string(),
    }
}

fn title_of(a: &Activity, chars: usize) -> String {
    let t = a.title.sentence();
    if t.chars().count() > chars { format!("{}…", t.chars().take(chars - 1).collect::<String>()) } else { t }
}

/// The details' rows: the head, the big reading, the keys; other activities below.
const OPEN_HEAD: f32 = 24.0;
const OPEN_VALUE: f32 = 28.0;
const OPEN_KEYS: f32 = 24.0;
const OPEN_OTHER: f32 = 22.0;
const OPEN_PAD: f32 = 12.0;
const OPEN_GAP: f32 = 8.0;

impl Shell {
    /// `/activity <json>` (see the module comment).
    pub(crate) fn activity_command(&mut self, arg: &str) {
        let now = now();
        if let Err(e) = parse(arg, now).and_then(|op| self.island.activities.apply(op, now)) {
            log::warn!("[activity] {e}: {arg}");
        }
    }

    /// The tile countdowns that run (from tileapps' once-a-second check): (tile, timer key, seconds
    /// left, seconds in all). True when the set of activities changed.
    pub(crate) fn sync_tile_timers(&mut self, running: Vec<(String, String, f64, f64)>) -> bool {
        let now = now();
        let fresh = running
            .into_iter()
            .map(|(tile, key, left, total)| {
                let view = self.canvas.views.get(&tile);
                let title = view.map(|v| v.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| tile.clone());
                let mut a = Activity::new(&format!("tile:{tile}#{key}"), Kind::Timer, &title, now + left - total, Source::Tile);
                a.ends_at = Some(now + left);
                a.plate = view.and_then(|v| v.plate);
                a.actions = vec![Action { label: i18n::t("act_open").to_string(), run: Run::Command(format!("/open {tile}")) }];
                a
            })
            .collect();
        self.island.activities.sync(Source::Tile, fresh, now)
    }

    /// Before the Island lays out: the recording's activity (PAUSE or RESUME, and STOP), and what
    /// expired goes.
    fn sync_activities(&mut self, now: f64) {
        let rec = self.capture.recording.map(|r| {
            let paused = r.paused.is_some();
            let mut a = Activity::new("recording", Kind::Recording, i18n::t(if paused { "act_screen_paused" } else { "act_screen" }), r.since as f64, Source::Recording);
            a.held = r.paused;
            let ctl = |label: &'static str, verb: &str| Action { label: i18n::t(label).to_string(), run: Run::Ctl(vec!["rec".into(), verb.into()]) };
            a.actions = vec![if paused { ctl("act_resume", "resume") } else { ctl("act_pause", "pause") }, ctl("act_stop", "stop")];
            a
        });
        self.island.activities.sync(Source::Recording, rec.into_iter().collect(), now);
        self.island.activities.prune(now);
    }

    /// The activity segment this frame: the top activity compact, or its details while hovered or
    /// pinned. A new top activity or opening reveals the content again as the segment morphs.
    pub(crate) fn activity_target(&mut self, vw: f32) -> Option<Target> {
        let now = now();
        self.sync_activities(now);
        let acts = &self.island.activities;
        let ranked = acts.ranked(now);
        let Some(top) = ranked.first() else {
            self.island.activities.shown = None;
            self.island.activities.hover = false;
            return None;
        };
        let open = acts.open();
        let t = if open {
            let mut h = OPEN_PAD * 2.0 + OPEN_HEAD + OPEN_GAP + OPEN_VALUE;
            if !self.keys_of(top).is_empty() {
                h += OPEN_GAP + OPEN_KEYS;
            }
            h += (ranked.len() - 1) as f32 * (OPEN_OTHER + 2.0) + if ranked.len() > 1 { OPEN_GAP } else { 0.0 };
            Target::new(OPEN_W.min(vw - 120.0), h, style::RADIUS)
        } else {
            let title = title_of(top, TITLE_CHARS).chars().count() as f32 * MONO_10;
            let (_, value) = reading_el(top, now, DOT, 10);
            let more = (ranked.len() - 1).min(MORE_DOTS);
            let dots = if more > 0 { 8.0 + more as f32 * 6.0 + (more - 1) as f32 * 4.0 } else { 0.0 };
            Target::new((8.0 + 20.0 + 8.0 + title + 12.0 + value + dots + 12.0).ceil().max(120.0), TAB_H, style::RADIUS_KEY)
        };
        let key = Some((top.id.clone(), open));
        if self.island.activities.shown != key {
            if self.island.activities.shown.is_some() {
                self.island.recontent(Slot::Activity);
            }
            self.island.activities.shown = key;
        }
        Some(t)
    }

    /// The keys an activity offers: its actions, and END for one a producer keeps.
    fn keys_of(&self, a: &Activity) -> Vec<Action> {
        let mut keys = a.actions.clone();
        if a.source == Source::Ctl {
            keys.push(Action { label: i18n::t("act_end").to_string(), run: Run::Ctl(vec!["activity".into(), "end".into(), a.id.clone()]) });
        }
        keys
    }

    fn run_activity(&mut self, run: Run) {
        match run {
            Run::Ctl(args) if args.first().map(String::as_str) == Some("activity") && args.get(1).map(String::as_str) == Some("end") => {
                let _ = self.island.activities.apply(Op::End(args[2..].join(" ")), now());
            }
            Run::Ctl(args) => {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                if let Err(e) = crate::rules::detach("os-ctl", &args) {
                    log::warn!("[activity] {e}");
                }
            }
            Run::Command(c) => self.command_or_prompt(c),
        }
    }

    /// The segment's content: compact (plate, title, reading, more as dots) or the details.
    pub(crate) fn render_activity(&self, cx: &mut Context<Self>) -> AnyElement {
        let now = now();
        let acts = &self.island.activities;
        let ranked = acts.ranked(now);
        let Some(top) = ranked.first().copied() else { return div().into_any_element() };
        let root = div()
            .id("activity")
            .size_full()
            .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                this.island.activities.hover = *hovered;
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.island.activities.pinned = !this.island.activities.pinned;
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        if !acts.open() {
            let dot = |a: &Activity| div().flex_none().size(px(6.0)).rounded_full().bg(a.plate.map_or(style::faint(), |p| p.fill()));
            return root
                .px(px(8.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(plate(top, 20.0))
                .child(mono(10.0, style::text(), title_of(top, TITLE_CHARS)))
                .child(div().flex_1())
                .child(div().flex_none().child(reading_el(top, now, DOT, 10).0))
                .when(ranked.len() > 1, |d| d.child(div().flex_none().ml(px(4.0)).flex().gap(px(4.0)).children(ranked[1..].iter().take(MORE_DOTS).map(|a| dot(a)))))
                .pr(px(12.0))
                .into_any_element();
        }
        let keys = self.keys_of(top);
        let key_row = (!keys.is_empty()).then(|| {
            div().h(px(OPEN_KEYS)).flex().items_center().gap(px(6.0)).children(keys.into_iter().enumerate().map(|(i, k)| {
                let end = i + 1 == top.actions.len() + 1 && top.source == Source::Ctl;
                div()
                    .id(("act-key", i))
                    .flex_none()
                    .h(px(24.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .rounded(px(style::RADIUS_KEY))
                    .bg(style::key())
                    .border_1()
                    .border_color(style::edge())
                    .cursor_pointer()
                    .hover(|s| s.border_color(style::edge_lit()))
                    .font_family(style::mono())
                    .text_size(px(10.0))
                    .text_color(if end { style::muted() } else { style::text() })
                    .child(k.label.clone())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.run_activity(k.run.clone());
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
            }))
        });
        let big = match top.reading(now) {
            Reading::Percent(p) => div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(dot_bar(p, 24, BIG_DOT * 1.4))
                .child(mono(10.0, style::muted(), format!("{}%", percent(p))))
                .into_any_element(),
            _ => reading_el(top, now, BIG_DOT, 24).0,
        };
        let others = ranked[1..].iter().map(|a| {
            div()
                .h(px(OPEN_OTHER))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(plate(a, 16.0))
                .child(div().flex_1().min_w_0().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(a.title.sentence()))
                .child(mono(10.0, style::text(), reading_text(a, now)))
        });
        root.p(px(OPEN_PAD))
            .flex()
            .flex_col()
            .gap(px(OPEN_GAP))
            .child(
                div()
                    .h(px(OPEN_HEAD))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(plate(top, 24.0))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(top.title.clone()))
                    .child(mono(10.0, style::faint(), top.kind.label())),
            )
            .child(div().h(px(OPEN_VALUE)).flex().items_center().child(big))
            .children(key_row)
            .when(ranked.len() > 1, |d| d.child(div().flex().flex_col().gap(px(2.0)).children(others)))
            .into_any_element()
    }

    /// What the orb shows: its own state, or (by priority) an activity's face or a notification that
    /// needs the user (red).
    pub(crate) fn orb_face(&self, mode: orb::Mode) -> (orb::Mode, Option<orb::Face>) {
        if matches!(mode, orb::Mode::Alert | orb::Mode::Listening) {
            return (mode, None);
        }
        let now = now();
        let top = self.island.activities.top(now);
        let rest = if mode == orb::Mode::Offline { orb::Mode::Offline } else { orb::Mode::Idle };
        if let Some(a) = top.filter(|a| a.rank(now) > AGENT_TURN) {
            return (rest, Some(face(a, now)));
        }
        // The agent's turn (connecting is not one: an activity shows over it).
        if matches!(self.state, AgentState::Thinking) {
            return (mode, None);
        }
        if let Some(c) = self.needs_you() {
            return (rest, Some(orb::Face { mask: orb::Mask::Letter(c), ring: None, red: true }));
        }
        match top {
            Some(a) => (rest, Some(face(a, now))),
            None => (mode, None),
        }
    }

    /// The initial of the newest unread critical notification (it waits for the user).
    fn needs_you(&self) -> Option<char> {
        let n = self.notices.list.iter().rev().find(|n| !n.read && n.urgency == crate::notifyd::Urgency::Critical)?;
        let from = if n.app.trim().is_empty() { &n.summary } else { &n.app };
        Some(initial(from).unwrap_or('!'))
    }

    /// The next moment the activities change by themselves; a shown clock only while the Island can be
    /// seen (not under a fullscreen window, the lock screen or the ambient face, which reads minutes).
    pub(crate) fn activity_wake(&self) -> Option<Instant> {
        let now = now();
        let seen = !self.running.fullscreen() && !self.away.presence.locked() && !self.ambient.covers();
        let at = self.island.activities.next_change(now, seen)?;
        Some(Instant::now() + Duration::from_secs_f64((at - now).max(0.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: f64 = 1_800_000_000.0;

    fn start(json: &str, now: f64) -> Activity {
        match parse(json, now).unwrap() {
            Op::Start(a) => a,
            op => panic!("{op:?}"),
        }
    }

    #[test]
    fn a_start_parses_every_field() {
        let a = start(
            r#"{"op":"start","id":"tea","kind":"timer","title":"Tea","ends_at":1800000300,"glyph":"clock","plate":"mint","actions":[{"label":"+5 min","run":"os-ctl activity update tea"}]}"#,
            T0,
        );
        assert_eq!((a.id.as_str(), a.kind, a.title.as_str(), a.ends_at, a.plate), ("tea", Kind::Timer, "Tea", Some(T0 + 300.0), Some(Plate::Mint)));
        assert_eq!(a.glyph, Some(Icon::Clock));
        assert_eq!(a.actions, vec![Action { label: "+5 min".into(), run: Run::Ctl(vec!["activity".into(), "update".into(), "tea".into()]) }]);
        assert_eq!(a.source, Source::Ctl);
        // RFC 3339 and a progress as text.
        let b = start(r#"{"id":"dl","kind":"download","title":"iso","progress":"0.25","ends_at":"2027-01-15T09:00:00+01:00"}"#, T0);
        assert_eq!((b.progress, b.ends_at), (Some(0.25), Some(T0)));
        // "HH:MM" is the next such time.
        let c = start(r#"{"id":"c","kind":"custom","title":"x","ends_at":"07:30"}"#, T0);
        assert!(c.ends_at.unwrap() > T0 && c.ends_at.unwrap() <= T0 + 86_400.0);
    }

    #[test]
    fn bad_commands_say_why() {
        let err = |j: &str| parse(j, T0).unwrap_err();
        assert!(err(r#"{"id":"a b","kind":"timer","title":"x"}"#).contains("id"));
        assert!(err(r#"{"id":"a","kind":"alarm","title":"x"}"#).contains("kind"));
        assert!(err(r#"{"id":"a","kind":"timer"}"#).contains("title"));
        assert!(err(r#"{"id":"a","kind":"progress","title":"x","progress":1.5}"#).contains("0..1"));
        assert!(err(r#"{"id":"a","kind":"timer","title":"x","plate":"red"}"#).contains("plate"));
        assert!(err(r#"{"id":"a","kind":"timer","title":"x","glyph":"unicorn"}"#).contains("glyph"));
        assert!(err(r#"{"id":"a","kind":"timer","title":"x","actions":[{"label":"x","run":"rec; rm -rf ~"}]}"#).contains("plain"));
        assert!(err(r#"{"id":"a","kind":"timer","title":"x","ends_at":"soon"}"#).contains("ends_at"));
        assert!(err(r#"{"op":"pause","id":"a"}"#).contains("op"));
        assert_eq!(parse(r#"{"op":"expand"}"#, T0).unwrap(), Op::Expand);
    }

    #[test]
    fn update_end_and_unknown_ids() {
        let mut acts = Activities::default();
        acts.apply(parse(r#"{"id":"b","kind":"build","title":"Build"}"#, T0).unwrap(), T0).unwrap();
        acts.apply(parse(r#"{"op":"update","id":"b","progress":0.5,"title":"Build 4/9"}"#, T0 + 5.0).unwrap(), T0 + 5.0).unwrap();
        let b = acts.top(T0 + 5.0).unwrap();
        assert_eq!((b.progress, b.title.as_str(), b.started, b.updated), (Some(0.5), "Build 4/9", T0, T0 + 5.0));
        assert!(acts.apply(parse(r#"{"op":"update","id":"nope","progress":0.1}"#, T0).unwrap(), T0).is_err());
        // An update with kind and title starts it.
        acts.apply(parse(r#"{"op":"update","id":"m","kind":"media","title":"Song"}"#, T0).unwrap(), T0).unwrap();
        assert_eq!(acts.ranked(T0).len(), 2);
        acts.apply(parse(r#"{"op":"end","id":"b"}"#, T0).unwrap(), T0).unwrap();
        assert!(acts.apply(parse(r#"{"op":"end","id":"b"}"#, T0).unwrap(), T0).is_err());
        assert_eq!(acts.top(T0).unwrap().id, "m");
    }

    #[test]
    fn finished_activities_are_logged_for_the_away_summary() {
        let mut acts = Activities::default();
        acts.apply(parse(r#"{"id":"dl","kind":"download","title":"ISO","actions":[{"label":"OPEN","run":"prompt"}]}"#, T0).unwrap(), T0).unwrap();
        acts.apply(parse(r#"{"id":"m","kind":"media","title":"Song"}"#, T0).unwrap(), T0).unwrap();
        let mut tea = Activity::new("tile:tea#t", Kind::Timer, "Tea", T0, Source::Tile);
        tea.ends_at = Some(T0 + 60.0);
        tea.actions = vec![Action { label: "OPEN".into(), run: Run::Command("/open tea".into()) }];
        acts.put(tea);
        acts.apply(Op::End("dl".into()), T0 + 10.0).unwrap();
        acts.apply(Op::End("m".into()), T0 + 10.0).unwrap();
        // The timer reads DONE, then leaves: logged at its end, with its OPEN.
        acts.prune(T0 + 60.0 + DONE_HOLD + 1.0);
        let f = acts.finished_since(T0);
        assert_eq!(f.iter().map(|f| (f.id.as_str(), f.at)).collect::<Vec<_>>(), vec![("dl", T0 + 10.0), ("tile:tea#t", T0 + 60.0)]);
        assert_eq!(f[1].open.as_deref(), Some("/open tea"));
        assert!(acts.finished_since(T0 + 61.0).is_empty());
    }

    #[test]
    fn priority_recording_call_last_minute_turn_progress_media() {
        let mut acts = Activities::default();
        let add = |acts: &mut Activities, j: &str| acts.apply(parse(j, T0).unwrap(), T0).unwrap();
        add(&mut acts, r#"{"id":"song","kind":"media","title":"Song"}"#);
        add(&mut acts, r#"{"id":"dl","kind":"download","title":"iso","progress":0.3}"#);
        add(&mut acts, r#"{"id":"tea","kind":"timer","title":"Tea","ends_at":1800000600}"#);
        let order = |acts: &Activities, now: f64| acts.ranked(now).iter().map(|a| a.id.clone()).collect::<Vec<_>>();
        // A timer with ten minutes left is progress-like; it ends, so it goes before the download.
        assert_eq!(order(&acts, T0), ["tea", "dl", "song"]);
        assert!(acts.top(T0).unwrap().rank(T0) < AGENT_TURN);
        // In its last minute it outranks the agent's turn.
        assert!(acts.top(T0 + 560.0).unwrap().rank(T0 + 560.0) > AGENT_TURN);
        add(&mut acts, r#"{"id":"mom","kind":"call","title":"Mom"}"#);
        assert_eq!(order(&acts, T0 + 560.0)[..2], ["mom", "tea"]);
        let rec = Activity::new("recording", Kind::Recording, "Screen", T0, Source::Recording);
        assert!(acts.sync(Source::Recording, vec![rec], T0));
        assert_eq!(order(&acts, T0)[..2], ["recording", "mom"]);
    }

    #[test]
    fn a_paused_recording_holds_its_time_and_never_ticks() {
        let mut rec = Activity::new("recording", Kind::Recording, "Screen", T0, Source::Recording);
        assert_eq!(rec.reading(T0 + 75.5), Reading::Elapsed(75));
        assert_eq!(rec.tick_anchor(T0 + 1.0), Some(T0));
        rec.held = Some(75);
        assert_eq!(rec.reading(T0 + 500.0), Reading::Elapsed(75));
        assert_eq!(rec.tick_anchor(T0 + 1.0), None);
        assert!(!rec.expired(T0 + 86_400.0));
    }

    #[test]
    fn readings_and_rings() {
        let tea = start(r#"{"id":"tea","kind":"timer","title":"Tea","ends_at":1800000600}"#, T0);
        assert_eq!(tea.reading(T0 + 0.4), Reading::Left(600));
        assert_eq!(tea.fraction(T0 + 300.0), Some(0.5));
        // In the last minute the ring is that minute.
        assert_eq!(tea.fraction(T0 + 570.0), Some(0.5));
        assert_eq!(face(&tea, T0).mask, orb::Mask::Digits(10));
        // Minutes are the Island clock's leading digits: 08:59 left reads 8, 08:51 too.
        assert_eq!(face(&tea, T0 + 1.0).mask, orb::Mask::Digits(9));
        assert_eq!(face(&tea, T0 + 69.0).mask, orb::Mask::Digits(8));
        assert_eq!(clock(531), "08:51");
        assert_eq!(face(&tea, T0 + 69.0).mask, orb::Mask::Digits((531 / 60) as u8));
        // The last minute counts seconds down from 59, as the clock does.
        assert_eq!(face(&tea, T0 + 540.5).mask, orb::Mask::Digits(1));
        assert_eq!(face(&tea, T0 + 541.0).mask, orb::Mask::Digits(59));
        assert_eq!(face(&tea, T0 + 543.4).mask, orb::Mask::Digits(57));
        assert_eq!(face(&tea, T0 + 599.5).mask, orb::Mask::Digits(1));
        assert_eq!(face(&tea, T0 + 555.0).mask, orb::Mask::Digits(45));
        assert_eq!(tea.reading(T0 + 600.0), Reading::Done);
        assert_eq!(face(&tea, T0 + 600.0).mask, orb::Mask::Check);
        let dl = start(r#"{"id":"dl","kind":"download","title":"iso","progress":0.42}"#, T0);
        assert_eq!((dl.reading(T0), dl.fraction(T0), face(&dl, T0).mask), (Reading::Percent(0.42), Some(0.42), orb::Mask::Digits(42)));
        let call = start(r#"{"id":"c","kind":"call","title":"ada lovelace"}"#, T0);
        assert_eq!((face(&call, T0).mask, face(&call, T0).ring), (orb::Mask::Letter('A'), None));
        assert_eq!(clock(65), "01:05");
        assert_eq!(clock(3723), "1:02:03");
    }

    #[test]
    fn expiry_done_hold_and_stale() {
        let mut acts = Activities::default();
        acts.apply(parse(r#"{"id":"tea","kind":"timer","title":"Tea","ends_at":1800000060}"#, T0).unwrap(), T0).unwrap();
        acts.apply(parse(r#"{"id":"dl","kind":"download","title":"iso","progress":0.1}"#, T0).unwrap(), T0).unwrap();
        acts.apply(parse(r#"{"id":"song","kind":"media","title":"Song"}"#, T0).unwrap(), T0).unwrap();
        // The timer reads DONE for the hold, then goes.
        assert!(!acts.prune(T0 + 60.0 + DONE_HOLD - 1.0));
        assert!(acts.prune(T0 + 60.0 + DONE_HOLD));
        assert_eq!(acts.ranked(T0).len(), 2);
        // A full progress holds too, counted from that update.
        acts.apply(parse(r#"{"op":"update","id":"dl","progress":1}"#, T0 + 100.0).unwrap(), T0 + 100.0).unwrap();
        assert_eq!(acts.top(T0 + 101.0).unwrap().reading(T0 + 101.0), Reading::Done);
        assert!(acts.prune(T0 + 100.0 + DONE_HOLD));
        // Media goes stale after hours, not minutes.
        assert!(!acts.prune(T0 + STALE + 1.0));
        assert!(acts.prune(T0 + STALE_LONG + 1.0));
        assert!(acts.ranked(T0).is_empty());
    }

    #[test]
    fn a_tile_timer_that_just_ran_out_stays_done() {
        let mut acts = Activities::default();
        let tile = |left: f64, now: f64| {
            let mut a = Activity::new("tile:tea#t", Kind::Timer, "Tea", now + left - 300.0, Source::Tile);
            a.ends_at = Some(now + left);
            a
        };
        assert!(acts.sync(Source::Tile, vec![tile(2.0, T0)], T0));
        assert!(!acts.sync(Source::Tile, vec![tile(1.0, T0 + 1.0)], T0 + 1.0));
        // The tile stopped it at zero: it stays to read DONE, then expires.
        assert!(!acts.sync(Source::Tile, vec![], T0 + 2.0));
        assert_eq!(acts.top(T0 + 2.0).unwrap().reading(T0 + 2.0), Reading::Done);
        assert!(acts.prune(T0 + 2.0 + DONE_HOLD));
        // Paused with time left: it goes at once.
        acts.sync(Source::Tile, vec![tile(100.0, T0)], T0);
        assert!(acts.sync(Source::Tile, vec![], T0 + 1.0));
    }

    #[test]
    fn clocks_wake_once_a_second_only_when_shown() {
        let mut acts = Activities::default();
        acts.apply(parse(r#"{"id":"tea","kind":"timer","title":"Tea","ends_at":1800000600.5}"#, T0).unwrap(), T0).unwrap();
        let next = acts.next_change(T0, true).unwrap();
        assert!((next - (T0 + 0.5)).abs() < 1e-6, "{next}");
        // Hidden: only the timer's own moments (its last minute, its end, its leaving).
        assert_eq!(acts.next_change(T0, false), Some(T0 + 540.5));
        // A progress without a clock wakes only when it goes stale.
        let mut p = Activities::default();
        p.apply(parse(r#"{"id":"dl","kind":"download","title":"iso","progress":0.1}"#, T0).unwrap(), T0).unwrap();
        assert_eq!(p.next_change(T0, true), Some(T0 + STALE));
    }
}
