//! The Queue: one inbox for everything the agent needs from the user. The bell (top bar; a right click
//! still opens the notification history), a click on the caption tab while an ask waits, or `/queue`
//! morph a stack of tickets up out of the dock: the Island's top segment (`Top::Queue`), centred, 640 px
//! wide, in the dock's silhouette.
//!
//! Four lanes, each with its count in large numerals on the left rail:
//! - NEEDS (red rail): the agent's permission asks (main.rs keeps every ask that arrives while one is
//!   answered, in order) and critical notifications;
//! - DECIDE: the agent's choice chips (offer_choices), its suggestions (os-mcp suggest: ✓ runs the action,
//!   ✕ lets it go), a ready OS release (os-update auto-check: ✓ updates now, ✕ later, ↗ Settings ›
//!   Updates) and notifications that ask for an action;
//! - DONE: finished scheduled jobs (jobs.rs) and multi-step turns (the Plan Strip's receipt, plan.rs);
//! - FYI: the other unread notifications, one line each.
//!
//! Every ticket ends in four icon keys, ✓ ✕ ↗ and snooze, which are also the number keys 1 to 4 (printed
//! small under each key); the arrow keys walk the stack and Esc closes it. An answered ticket slides out
//! sideways and its lane's counter rolls down. Asks for the same tool on paths under one folder are
//! bundled ("Approve all 3 file writes in ~/notes") and answered together.
//!
//! The surfaces that were scattered over the Island all land here. The inline permission segment stays
//! for the running turn: an ask blocks the agent, and answering it where it appears (Enter, S, A, Esc,
//! without opening anything) is the fastest path; the Queue lists the same ask and answers it the same
//! way. Notification toasts stay too (they are how something new is noticed) but not while the Queue is
//! open, and neither do the choice chips: both are tickets then.
use crate::i18n::{self, Sentence};
use crate::island::Target;
use crate::notifyd::Urgency;
use crate::{style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_ui::icons::{icon, tip, Icon};
use os_ui::look::look;
use std::time::{Duration, Instant};

pub(crate) const W: f32 = 640.0;
const PAD: f32 = 12.0;
const HEAD_H: f32 = 26.0;
const RAIL_W: f32 = 76.0;
const ROW_H: f32 = 52.0;
const FYI_H: f32 = 40.0;
const MORE_H: f32 = 20.0;
const LANE_GAP: f32 = 6.0;
const RAIL_MIN: f32 = 56.0;
const EMPTY_H: f32 = 44.0;
/// Room for the lanes on a tall screen; a short one holds them to the room above the dock (room.rs).
const LANES_MAX_H: f32 = 500.0;
/// The Queue around its lanes: the pads and the header.
const CHROME_H: f32 = 2.0 * PAD + HEAD_H + 8.0;
const NUMERAL: f32 = 30.0;
const KEY_W: f32 = 30.0;
const KEY_H: f32 = 24.0;
/// An answered ticket's slide and its lane counter's roll.
const LEAVE: Duration = Duration::from_millis(240);
pub(crate) const SNOOZE: Duration = Duration::from_secs(3600);
/// Finished jobs and turns kept.
const DONE_KEPT: usize = 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub(crate) enum Lane {
    Needs,
    Decide,
    Done,
    Fyi,
}

pub(crate) const LANES: [Lane; 4] = [Lane::Needs, Lane::Decide, Lane::Done, Lane::Fyi];

impl Lane {
    fn label(self) -> &'static str {
        match self {
            Lane::Needs => "q_needs",
            Lane::Decide => "q_decide",
            Lane::Done => "q_done",
            Lane::Fyi => "q_fyi",
        }
    }

    fn row_h(self) -> f32 {
        crate::room::dense(if self == Lane::Fyi { FYI_H } else { ROW_H })
    }
}

/// What a ticket stands for.
#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Source {
    /// A permission ask, by its sequence number (main.rs `PermissionAsk::seq`).
    Ask(u64),
    /// The agent's choice chips.
    Choices,
    /// A notification in the history; true when it has an action of its own (a key ✓ can run).
    Note(u32, bool),
    /// A finished job or turn (`Queue::done`).
    Done(u64),
    /// An outside coding agent's ring (doorbell.rs), by its ticket id.
    Bell(u64),
    /// A turn a model or its provider failed (modelerr.rs), by its id.
    Model(u64),
    /// A suggestion of the agent's (`Queue::suggestions`).
    Suggest(u64),
    /// A ready OS release (`Queue::update`).
    Update,
}

/// What decides a ticket's lane.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Raw {
    Ask,
    Choices,
    Note { critical: bool, actions: bool },
    Done,
    Suggest,
}

/// The lane a ticket goes to.
pub(crate) fn classify(r: Raw) -> Lane {
    match r {
        Raw::Ask => Lane::Needs,
        Raw::Note { critical: true, .. } => Lane::Needs,
        Raw::Choices | Raw::Suggest | Raw::Note { actions: true, .. } => Lane::Decide,
        Raw::Done => Lane::Done,
        Raw::Note { .. } => Lane::Fyi,
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Ticket {
    pub source: Source,
    pub lane: Lane,
    pub title: String,
    pub detail: String,
    /// The tool kind of an ask (ACP ToolKind), the app of a notification: bundles join only the same.
    pub tool: String,
    pub path: Option<String>,
}

/// One row of the stack: a ticket, or tickets bundled under the folder they share.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Item {
    pub lane: Lane,
    pub tickets: Vec<Ticket>,
    pub dir: Option<String>,
}

impl Item {
    pub(crate) fn bundled(&self) -> bool {
        self.tickets.len() > 1
    }

    pub(crate) fn first(&self) -> &Ticket {
        &self.tickets[0]
    }
}

fn parent(path: &str) -> &str {
    match path.trim_end_matches('/').rfind('/') {
        Some(0) => "/",
        Some(i) => &path[..i],
        None => "",
    }
}

/// The deepest folder two folders share (component by component).
fn common_dir(a: &str, b: &str) -> String {
    let (abs, mut out) = (a.starts_with('/'), Vec::new());
    for (x, y) in a.split('/').filter(|s| !s.is_empty()).zip(b.split('/').filter(|s| !s.is_empty())) {
        if x != y {
            break;
        }
        out.push(x);
    }
    let joined = out.join("/");
    if abs { format!("/{joined}") } else { joined }
}

/// A folder narrow enough to bundle under: not the root, the home folder or /home.
fn narrow(dir: &str, home: &str) -> bool {
    let d = dir.trim_end_matches('/');
    let home = home.trim_end_matches('/');
    !d.is_empty() && d != "~" && d != home && d != parent(home).trim_end_matches('/')
}

/// The folder as the user reads it (the home folder as ~).
pub(crate) fn short_dir(dir: &str, home: &str) -> String {
    let home = home.trim_end_matches('/');
    match dir.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => format!("~{rest}"),
        _ => dir.to_string(),
    }
}

/// The stack: tickets in lane order (stable within a lane); asks and decisions for the same tool on
/// paths under one folder (not the root or the home folder) become one bundle.
pub(crate) fn bundle(tickets: Vec<Ticket>, home: &str) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for t in tickets {
        let path = t.path.clone().filter(|_| matches!(t.lane, Lane::Needs | Lane::Decide) && matches!(t.source, Source::Ask(_)));
        if let Some(p) = path.as_deref() {
            let joins = items.iter_mut().find_map(|it| {
                let first = it.first();
                let dir = it.dir.as_deref()?;
                let same = it.lane == t.lane && first.tool == t.tool && matches!(first.source, Source::Ask(_));
                let common = common_dir(dir, parent(p));
                (same && narrow(&common, home)).then_some((it, common))
            });
            if let Some((it, common)) = joins {
                it.dir = Some(common);
                it.tickets.push(t);
                continue;
            }
        }
        let dir = path.as_deref().map(|p| parent(p).to_string());
        items.push(Item { lane: t.lane, tickets: vec![t], dir });
    }
    items.sort_by_key(|i| i.lane);
    items
}

/// What a ticket's key does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Act {
    Yes,
    No,
    Open,
    Snooze,
}

pub(crate) const ACTS: [Act; 4] = [Act::Yes, Act::No, Act::Open, Act::Snooze];

impl Act {
    fn icon(self) -> Icon {
        match self {
            Act::Yes => Icon::Check,
            Act::No => Icon::Close,
            Act::Open => Icon::ExternalLink,
            Act::Snooze => Icon::Clock,
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Act::Yes => "q_yes",
            Act::No => "q_no",
            Act::Open => "q_open",
            Act::Snooze => "q_snooze",
        }
    }

    /// The number key that presses it (1 to 4, whichever keys a row shows).
    fn digit(self) -> usize {
        ACTS.iter().position(|a| *a == self).unwrap_or(0) + 1
    }
}

/// Whether a ticket offers an act (a row shows only the keys it offers): an ask blocks the agent, so
/// it can't be snoozed; an outside agent is answered in its own window (↗), so it has no ✓; a plain
/// notification (no action of its own) is only read (↗) or dismissed (✕); a finished job is read or
/// let go.
pub(crate) fn offers(item: &Item, act: Act) -> bool {
    match item.first().source {
        Source::Ask(_) => act != Act::Snooze,
        Source::Bell(_) => act != Act::Yes,
        Source::Suggest(_) => act != Act::Open,
        Source::Note(_, acts) => acts || matches!(act, Act::No | Act::Open),
        Source::Done(_) => matches!(act, Act::No | Act::Open),
        Source::Choices => act != Act::Snooze,
        _ => true,
    }
}

/// A key while the Queue is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum QKey {
    Act(Act),
    Move(i32),
    Close,
}

/// A key's tooltip on this ticket: a ready release says what ✓ and ✕ do to it.
pub(crate) fn act_tip(item: &Item, act: Act) -> &'static str {
    match (&item.first().source, act) {
        (Source::Update, Act::Yes) => "q_update_now",
        (Source::Update, Act::No) => "q_update_later",
        _ => act.tip(),
    }
}

/// The Queue's keys: 1 to 4 act on the selected ticket, the arrows walk the stack, Esc closes it.
pub(crate) fn key(k: &str) -> Option<QKey> {
    Some(match k {
        "1" => QKey::Act(Act::Yes),
        "2" => QKey::Act(Act::No),
        "3" => QKey::Act(Act::Open),
        "4" => QKey::Act(Act::Snooze),
        "up" | "left" => QKey::Move(-1),
        "down" | "right" => QKey::Move(1),
        "escape" => QKey::Close,
        _ => return None,
    })
}

/// The selection after a move, inside `n` rows (it stops at the ends).
pub(crate) fn walk(sel: usize, n: usize, d: i32) -> usize {
    if n == 0 {
        return 0;
    }
    (sel as i64 + d as i64).clamp(0, n as i64 - 1) as usize
}

/// The lanes' budget when a panel standing on the dock may be `stand` tall (room.rs).
fn lanes_budget(stand: f32) -> f32 {
    LANES_MAX_H.min(stand - CHROME_H)
}

/// How many rows of each lane show within `budget` px: every lane with tickets gets one, then the
/// lanes fill in order (NEEDS first); a lane with more than it shows gets a "+n more" line.
pub(crate) fn visible(counts: [usize; 4], budget: f32) -> [usize; 4] {
    let mut shown = [0usize; 4];
    let block = |lane: usize, rows: usize| {
        let more = if rows < counts[lane] { MORE_H } else { 0.0 };
        (rows as f32 * LANES[lane].row_h() + more).max(RAIL_MIN)
    };
    let used = |shown: &[usize; 4]| -> f32 {
        (0..4).filter(|&l| counts[l] > 0).map(|l| block(l, shown[l]) + LANE_GAP).sum()
    };
    for l in 0..4 {
        if counts[l] > 0 {
            shown[l] = 1;
        }
    }
    for l in 0..4 {
        while shown[l] < counts[l] {
            shown[l] += 1;
            if used(&shown) > budget {
                shown[l] -= 1;
                break;
            }
        }
    }
    shown
}

/// A finished job or turn, kept for the DONE lane.
#[derive(Clone, Debug)]
pub(crate) struct DoneRec {
    pub id: u64,
    pub title: String,
    pub detail: String,
    pub ok: bool,
}

/// A lane counter as drawn: the count it shows, the one it rolls from and since when.
#[derive(Clone, Copy, Default)]
struct Roll {
    shown: usize,
    from: usize,
    since: Option<Instant>,
}

/// A ticket on its way out sideways: what it showed and where.
struct Leaving {
    item: Item,
    y: f32,
    h: f32,
    since: Instant,
}

/// Suggestions kept at once (the newest).
const SUGGESTIONS_MAX: usize = 5;

/// A suggestion the agent left instead of acting (os-mcp suggest): a question, and the tool call ✓ runs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Suggestion {
    pub id: u64,
    pub text: String,
    pub tool: String,
    pub args: serde_json::Value,
}

impl Suggestion {
    /// From the `/suggest` line; only the tools os-mcp allows a suggestion to run.
    pub(crate) fn parse(v: &serde_json::Value) -> Option<Suggestion> {
        let tool = v["tool"].as_str().filter(|t| ["remind", "day_note", "tile_act"].contains(t))?;
        let text = v["text"].as_str().map(str::trim).filter(|t| !t.is_empty())?;
        let args = v.get("args").filter(|a| a.is_object())?.clone();
        Some(Suggestion { id: 0, text: text.chars().take(120).collect(), tool: tool.to_string(), args })
    }

    /// What ✓ would do, in a few words: "remind 18:00: Call Ahmet".
    pub(crate) fn detail(&self) -> String {
        let s = |k: &str| self.args[k].as_str().unwrap_or("").to_string();
        let what = match self.tool.as_str() {
            "remind" => format!("remind {}: {}", s("at"), s("text")),
            "day_note" => format!("day note {}: {}", s("date"), s("text")),
            _ => {
                let args: Vec<String> = self.args["args"].as_object().into_iter().flatten().filter_map(|(_, v)| v.as_str().map(String::from)).collect();
                format!("{} {} {}", s("id"), s("action"), args.join(" "))
            }
        };
        what.trim().chars().take(80).collect()
    }

    pub(crate) fn ticket(&self) -> Ticket {
        Ticket { source: Source::Suggest(self.id), lane: classify(Raw::Suggest), title: self.text.clone(), detail: self.detail(), tool: String::new(), path: None }
    }
}

/// A ready OS release, from os-update's `/update-offer {"version", "summary"}` line (os-update queue.rs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UpdateOffer {
    pub version: String,
    pub summary: String,
}

impl UpdateOffer {
    /// A version is a release tag's characters only (it is shown, never run).
    pub(crate) fn parse(v: &serde_json::Value) -> Option<UpdateOffer> {
        let version = v["version"].as_str().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 64)?;
        if !version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')) {
            return None;
        }
        let summary = v["summary"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(120).collect::<String>();
        Some(UpdateOffer { version: version.to_string(), summary: summary.trim().to_string() })
    }

    pub(crate) fn ticket(&self) -> Ticket {
        Ticket {
            source: Source::Update,
            lane: Lane::Decide,
            title: i18n::t("q_update_ready").replace("{v}", &self.version),
            detail: self.summary.clone(),
            tool: String::new(),
            path: None,
        }
    }
}

impl Shell {
    /// The update ticket answered (in the Queue or the top bar's updates key): `now` installs, else
    /// "later" only lets the ticket go.
    pub(crate) fn answer_update(&mut self, now: bool) {
        if self.island.queue.update.take().is_some() && now {
            run_update();
        }
    }
}

/// "Update now": os-update installs in its own session (installing may restart the shell) and says how
/// it went in a notification. "Later" only lets the ticket go; the release stays in Settings › Updates.
fn run_update() {
    crate::apps::spawn("os-update apply --now --notify");
}

#[derive(Default)]
pub(crate) struct Queue {
    pub open: bool,
    pub sel: usize,
    snoozed: Vec<(Source, Instant)>,
    pub done: Vec<DoneRec>,
    next_done: u64,
    rolls: [Roll; 4],
    leaving: Vec<Leaving>,
    /// Where each visible row was drawn (source of its first ticket, top, height): an answered one
    /// leaves from there.
    rows: Vec<(Source, f32, f32)>,
    /// The agent's suggestions, oldest first.
    pub suggestions: Vec<Suggestion>,
    next_suggest: u64,
    /// A ready OS release (one at a time: a newer one replaces it).
    pub update: Option<UpdateOffer>,
}

impl Queue {
    /// Keeps a suggestion (one with the same question replaces it; the oldest go past SUGGESTIONS_MAX).
    pub(crate) fn suggest(&mut self, mut s: Suggestion) {
        self.next_suggest += 1;
        s.id = self.next_suggest;
        self.suggestions.retain(|x| x.text != s.text);
        self.suggestions.push(s);
        let over = self.suggestions.len().saturating_sub(SUGGESTIONS_MAX);
        self.suggestions.drain(..over);
    }

    pub(crate) fn push_done(&mut self, title: String, detail: String, ok: bool) {
        self.next_done += 1;
        self.done.insert(0, DoneRec { id: self.next_done, title, detail, ok });
        self.done.truncate(DONE_KEPT);
    }

    pub(crate) fn snoozed(&self, s: &Source, now: Instant) -> bool {
        self.snoozed.iter().any(|(x, until)| x == s && *until > now)
    }

    fn snooze(&mut self, s: Source, now: Instant) {
        self.snoozed.retain(|(x, until)| *x != s && *until > now);
        self.snoozed.push((s, now + SNOOZE));
    }

    /// A slide or a roll is running (the dock needs frames).
    pub(crate) fn moving(&self, now: Instant) -> bool {
        self.leaving.iter().any(|l| now < l.since + LEAVE) || self.rolls.iter().any(|r| r.since.is_some_and(|s| now < s + LEAVE))
    }
}

/// Runs an accepted suggestion's tool call (os-mcp, off the UI thread). Its change shows by itself: the
/// tile reloads, the Today tile reads the reminders.
fn run_suggestion(s: Suggestion) {
    let exe = crate::os_mcp_path();
    std::thread::spawn(move || match std::process::Command::new(&exe).args(["tool", &s.tool, &s.args.to_string()]).output() {
        Ok(o) if o.status.success() => log::info!("[queue] {}: {}", s.tool, String::from_utf8_lossy(&o.stdout).trim()),
        Ok(o) => log::warn!("[queue] {}: {}", s.tool, String::from_utf8_lossy(&o.stderr).trim()),
        Err(e) => log::warn!("[queue] {}: {e}", exe.display()),
    });
}

/// Ease out over a slide's time: 0 at the start, 1 at the end.
fn eased(since: Instant, now: Instant) -> f32 {
    let t = (now.saturating_duration_since(since).as_secs_f32() / LEAVE.as_secs_f32()).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

impl Shell {
    /// Opens or closes the Queue; opening closes what else stands above the dock and takes the keyboard.
    pub(crate) fn toggle_queue(&mut self) {
        let q = &mut self.island.queue;
        q.open = !q.open;
        q.sel = 0;
        if q.open {
            self.close_input();
            self.island.launcher.open = false;
            self.settings_open = false;
            self.island.keysheet.open = false;
            self.island.catalog.open = false;
            self.island.sessions.close();
            self.desk.menu = None;
            self.desk.focus_input = Some(false);
            self.fx(crate::fx::Fx::MenuOpen, None);
        }
    }

    /// Every ticket there is now (snoozed ones left out), lane by lane.
    pub(crate) fn tickets(&self) -> Vec<Ticket> {
        let now = Instant::now();
        let q = &self.island.queue;
        let mut out = Vec::new();
        for ask in self.permission.iter().chain(self.asks_waiting.iter()) {
            out.push(Ticket {
                source: Source::Ask(ask.seq),
                lane: classify(Raw::Ask),
                title: ask.title.clone(),
                detail: ask.path.clone().unwrap_or_else(|| ask.key.clone()),
                tool: ask.kind.clone(),
                path: ask.path.clone(),
            });
        }
        if let Some(c) = self.island.choices.as_ref() {
            let title = if c.title.is_empty() { i18n::t("q_choice").to_string() } else { c.title.clone() };
            out.push(Ticket {
                source: Source::Choices,
                lane: classify(Raw::Choices),
                title,
                detail: c.items.iter().map(|i| i.label.clone()).collect::<Vec<_>>().join(" / "),
                tool: String::new(),
                path: None,
            });
        }
        for n in self.notices.list.iter().rev().filter(|n| !n.read) {
            let actions = n.live && n.actions.iter().any(|(k, l)| k != "default" && !l.is_empty());
            let raw = Raw::Note { critical: n.urgency == Urgency::Critical, actions };
            out.push(Ticket {
                source: Source::Note(n.id, actions || (n.live && n.actions.iter().any(|(k, _)| k == "default"))),
                lane: classify(raw),
                title: n.summary.clone(),
                detail: if n.body.is_empty() { n.app.clone() } else { format!("{} · {}", n.app, n.body.lines().next().unwrap_or("")) },
                tool: n.app.clone(),
                path: None,
            });
        }
        out.extend(q.suggestions.iter().map(Suggestion::ticket));
        out.extend(q.update.iter().map(UpdateOffer::ticket));
        for d in &q.done {
            out.push(Ticket { source: Source::Done(d.id), lane: classify(Raw::Done), title: d.title.clone(), detail: d.detail.clone(), tool: String::new(), path: None });
        }
        out.extend(self.bell_tickets());
        // A model failure the modal did not show (the user was away, or the same cause popped lately),
        // or that NOT NOW did not dismiss (sign-in, billing): NEEDS, ✓ retries, ↗ opens the modal.
        for e in self.model_err.list.iter().filter(|e| self.model_err.open != Some(e.id)) {
            let cause = crate::modelerr::cause_text(e.cause, &e.detail, crate::fallback::provider(&e.model));
            out.push(Ticket {
                source: Source::Model(e.id),
                lane: Lane::Needs,
                title: i18n::t("q_model_error").replace("{model}", &e.name).replace("{cause}", &cause),
                detail: crate::modelerr::affected_text(&e.affected),
                tool: String::new(),
                path: None,
            });
        }
        out.retain(|t| !q.snoozed(&t.source, now));
        out
    }

    /// The lanes' height budget: `LANES_MAX_H`, held to the room above the dock less the Queue's chrome.
    fn lanes_max_h(&self) -> f32 {
        lanes_budget(self.stand_h(false))
    }

    /// The stack as drawn: the bundled items and how many of each lane show.
    fn queue_items(&self) -> (Vec<Item>, [usize; 4], [usize; 4]) {
        let items = bundle(self.tickets(), &crate::home_dir().to_string_lossy());
        let mut counts = [0usize; 4];
        for it in &items {
            counts[it.lane as usize] += it.tickets.len();
        }
        let mut per_lane = [0usize; 4];
        for it in &items {
            per_lane[it.lane as usize] += 1;
        }
        let shown = visible(per_lane, self.lanes_max_h());
        let mut out = Vec::new();
        let mut taken = [0usize; 4];
        for it in items {
            let l = it.lane as usize;
            if taken[l] < shown[l] {
                taken[l] += 1;
                out.push(it);
            }
        }
        // Counts are tickets (a bundle of three counts three); `per_lane` rows decide the heights.
        (out, counts, per_lane)
    }

    /// The Queue as the Island's top segment.
    pub(crate) fn queue_target(&self, vw: f32) -> Option<Target> {
        if !self.island.queue.open {
            return None;
        }
        let (items, _, per_lane) = self.queue_items();
        let h = CHROME_H + lanes_h(&items, per_lane);
        Some(Target::new((vw - 120.0).min(W), h, style::RADIUS_BODY))
    }

    /// A key while the Queue is open. True when it took the key.
    pub(crate) fn queue_key(&mut self, k: QKey) -> bool {
        let (items, _, _) = self.queue_items();
        match k {
            QKey::Close => self.island.queue.open = false,
            QKey::Move(d) => self.island.queue.sel = walk(self.island.queue.sel, items.len(), d),
            QKey::Act(a) => {
                let sel = self.island.queue.sel.min(items.len().saturating_sub(1));
                if let Some(item) = items.get(sel) {
                    self.queue_act(item.clone(), a);
                }
            }
        }
        true
    }

    /// Acts on a row: every ticket of a bundle gets the same answer. The row slides out.
    pub(crate) fn queue_act(&mut self, item: Item, act: Act) {
        if !offers(&item, act) {
            return;
        }
        let now = Instant::now();
        // An ask that just appeared ignores keys for a moment, as the inline one does.
        if let Source::Ask(seq) = item.first().source {
            let fresh = self.permission.as_ref().filter(|a| a.seq == seq).is_some_and(|a| a.since.elapsed() < crate::PERMISSION_KEY_GUARD);
            if fresh && act != Act::Open {
                return;
            }
        }
        let mut leaves = true;
        for t in &item.tickets {
            match (&t.source, act) {
                (_, Act::Snooze) => self.island.queue.snooze(t.source.clone(), now),
                (Source::Ask(seq), Act::Yes | Act::No) => self.answer_ask(*seq, act == Act::Yes),
                // The inline ask has the session-wide answers too.
                (Source::Ask(_), Act::Open) => {
                    self.island.queue.open = false;
                    leaves = false;
                }
                (Source::Choices, Act::Yes) => {
                    let i = self.island.choices.as_ref().and_then(|c| c.items.iter().position(|i| i.primary)).unwrap_or(0);
                    self.pick_choice(i);
                }
                (Source::Choices, Act::No) => self.island.choices = None,
                (Source::Choices, Act::Open) => {
                    self.island.queue.open = false;
                    leaves = false;
                }
                (Source::Note(id, _), Act::Yes) => self.note_accept(*id),
                (Source::Note(id, _), Act::No) => self.note_remove(*id),
                (Source::Note(id, _), Act::Open) => {
                    self.note_read(*id);
                    self.island.queue.open = false;
                    self.open_bar_module(crate::topbar::Module::Bell);
                }
                (Source::Done(id), Act::Open) => {
                    if let Some(d) = self.island.queue.done.iter().find(|d| d.id == *id).cloned() {
                        self.island.queue.open = false;
                        let text = if d.detail.is_empty() { d.title.clone() } else { d.detail.clone() };
                        self.show_caption(&d.title.sentence(), &text, !d.ok, crate::voice::reading_secs(&text));
                    }
                    self.island.queue.done.retain(|d| d.id != *id);
                }
                (Source::Done(id), _) => self.island.queue.done.retain(|d| d.id != *id),
                // ↗ focuses the agent's window; ✕ lets the ticket go.
                (Source::Bell(id), Act::Open) => {
                    self.island.queue.open = false;
                    self.bell_jump(*id);
                }
                (Source::Bell(id), _) => self.bell_dismiss(*id),
                (Source::Model(id), Act::Yes) => self.model_error_act(*id, crate::modelerr::Key::Retry),
                (Source::Model(id), Act::No) => self.model_error_act(*id, crate::modelerr::Key::NotNow),
                (Source::Model(id), Act::Open) => {
                    self.island.queue.open = false;
                    self.model_err.open = Some(*id);
                    self.model_err.details = false;
                    leaves = false;
                }
                // ↗ Settings › Updates; ✓ installs now, ✕ is "later" (snooze is the shared one).
                (Source::Update, Act::Open) => {
                    self.island.queue.open = false;
                    crate::apps::spawn("os-settings updates");
                }
                (Source::Update, act) => self.answer_update(act == Act::Yes),
                (Source::Suggest(id), act) => {
                    let s = self.island.queue.suggestions.iter().position(|s| s.id == *id).map(|i| self.island.queue.suggestions.remove(i));
                    if let (Some(s), Act::Yes) = (s, act) {
                        run_suggestion(s);
                    }
                }
            }
        }
        let q = &mut self.island.queue;
        if leaves && !look().reduce_motion {
            if let Some(&(_, y, h)) = q.rows.iter().find(|(s, _, _)| *s == item.first().source) {
                q.leaving.push(Leaving { item, y, h, since: now });
            }
        }
        self.fx(crate::fx::Fx::MenuSelect, None);
    }

    /// The Queue's content, `w` wide.
    pub(crate) fn render_queue(&mut self, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let now = Instant::now();
        let reduce = look().reduce_motion;
        let (items, counts, per_lane) = self.queue_items();
        let home = crate::home_dir().to_string_lossy().to_string();
        let q = &mut self.island.queue;
        q.sel = q.sel.min(items.len().saturating_sub(1));
        q.leaving.retain(|l| now < l.since + LEAVE);
        for (l, roll) in q.rolls.iter_mut().enumerate() {
            if roll.shown != counts[l] {
                *roll = Roll { shown: counts[l], from: roll.shown, since: (!reduce && q.open).then_some(now) };
            }
        }
        let rolls = q.rolls;
        let sel = q.sel;
        let total: usize = counts.iter().sum();

        let key = |id: &'static str, glyph: Icon, label: &'static str| {
            div()
                .id(id)
                .flex_none()
                .size(px(KEY_H))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(style::RADIUS_KEY))
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .tooltip(tip(i18n::t(label)))
                .child(icon(glyph, 12.0, style::muted()))
        };
        // The title stands as far in as the other panels' heads (sessions, artifacts).
        let head = div()
            .h(px(HEAD_H))
            .pl(px(6.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().font_family(style::mono()).text_size(px(10.0)).text_color(style::text()).child(i18n::t("q_title")))
            .child(div().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(total.to_string()))
            .child(div().flex_1())
            .child(key("queue-history", Icon::Bell, "q_history").on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.island.queue.open = false;
                    this.open_bar_module(crate::topbar::Module::Bell);
                    cx.stop_propagation();
                    cx.notify();
                }),
            ))
            .child(key("queue-close", Icon::Close, "q_close").on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.island.queue.open = false;
                    cx.stop_propagation();
                    cx.notify();
                }),
            ));

        let mut body = div().relative().flex().flex_col().gap(px(LANE_GAP));
        let mut rows_at = Vec::new();
        let mut y = PAD + HEAD_H + 8.0;
        if items.is_empty() {
            body = body.child(
                div().h(px(EMPTY_H)).flex().items_center().justify_center().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(i18n::t("q_empty")),
            );
        }
        let mut index = 0;
        for lane in LANES {
            let mine: Vec<&Item> = items.iter().filter(|i| i.lane == lane).collect();
            if mine.is_empty() {
                continue;
            }
            let l = lane as usize;
            let hidden = per_lane[l] - mine.len();
            let block_h = (mine.len() as f32 * lane.row_h() + if hidden > 0 { MORE_H } else { 0.0 }).max(RAIL_MIN);
            let mut rows = div().flex_1().min_w_0().flex().flex_col();
            let mut row_y = y;
            for it in mine {
                rows_at.push((it.first().source.clone(), row_y, lane.row_h()));
                row_y += lane.row_h();
                rows = rows.child(self.queue_row(index, it, index == sel, &home, cx));
                index += 1;
            }
            if hidden > 0 {
                rows = rows.child(
                    div().h(px(MORE_H)).pl(px(10.0)).font_family(style::mono()).text_size(px(9.0)).text_color(style::faint()).child(crate::plan::fill(i18n::t("q_more"), &[&hidden.to_string()])),
                );
            }
            body = body.child(div().h(px(block_h)).flex().child(rail(lane, rolls[l], now)).child(rows));
            y += block_h + LANE_GAP;
        }
        // Answered tickets slide out to the right over the rows that took their place.
        let mut leaving = Vec::new();
        for lv in &self.island.queue.leaving {
            let e = eased(lv.since, now);
            leaving.push(
                div()
                    .absolute()
                    .top(px(lv.y - PAD - HEAD_H - 8.0))
                    .left(px(RAIL_W + e * (w - RAIL_W)))
                    .w(px(w - 2.0 * PAD - RAIL_W))
                    .h(px(lv.h))
                    .opacity(1.0 - e)
                    .bg(style::key())
                    .rounded(px(style::RADIUS_KEY))
                    .child(ticket_text(&lv.item, &home)),
            );
        }
        self.island.queue.rows = rows_at;
        if self.island.queue.moving(now) {
            self.island.wake();
        }
        div()
            .size_full()
            .p(px(PAD))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(head)
            .child(body.children(leaving))
            .into_any_element()
    }

    /// One row: the ticket's text and the keys it offers (the selected row on the slab).
    fn queue_row(&self, index: usize, item: &Item, selected: bool, home: &str, cx: &mut Context<Self>) -> AnyElement {
        // Only the keys this ticket offers: a plain notification has ↗ and ✕, not four keys.
        let keys = ACTS.into_iter().filter(|act| offers(item, *act)).map(|act| {
            let it = item.clone();
            div()
                .flex_none()
                .w(px(KEY_W))
                .flex()
                .items_center()
                .child(
                    div()
                        .id(("queue-key", index * 4 + act.digit()))
                        .w(px(KEY_W))
                        .h(px(KEY_H))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(style::RADIUS_KEY))
                        .bg(style::key())
                        .cursor_pointer()
                        .hover(|s| s.bg(style::key_hover()))
                        .tooltip(tip(i18n::t(act_tip(&it, act))))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.island.queue.sel = index;
                                this.queue_act(it.clone(), act);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        // Orange: the key that answers yes acts for the user.
                        .child(icon(act.icon(), 12.0, if act == Act::Yes { style::accent() } else { style::text() })),
                )
        });
        div()
            .id(("queue-row", index))
            .h(px(item.lane.row_h()))
            .flex_none()
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(px(style::RADIUS_KEY))
            .when(selected, |d| d.bg(style::key_hover()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.island.queue.sel = index;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(ticket_text(item, home))
            .child(div().flex_none().flex().gap(px(4.0)).children(keys))
            .into_any_element()
    }
}

/// A ticket's words: the title and its detail (one line for FYI), a bundle's summary.
fn ticket_text(item: &Item, home: &str) -> gpui::Div {
    let t = item.first();
    let (title, detail) = if item.bundled() {
        let noun = match t.tool.as_str() {
            "edit" => "q_noun_edit",
            "delete" => "q_noun_delete",
            "execute" => "q_noun_execute",
            "read" => "q_noun_read",
            _ => "q_noun_other",
        };
        let dir = short_dir(item.dir.as_deref().unwrap_or(""), home);
        let title = i18n::t("q_bundle").replace("{n}", &item.tickets.len().to_string()).replace("{what}", i18n::t(noun)).replace("{dir}", &dir);
        let names: Vec<&str> = item.tickets.iter().filter_map(|t| t.path.as_deref()).map(|p| p.rsplit('/').next().unwrap_or(p)).collect();
        (title, names.join(", "))
    } else {
        let detail = match &t.path {
            Some(p) => short_dir(p, home),
            None => t.detail.clone(),
        };
        (t.title.clone(), detail)
    };
    let line = |size: f32, color, text: String, mono: bool| {
        div().min_w_0().truncate().font_family(if mono { style::mono() } else { style::sans() }).text_size(px(size)).text_color(color).child(text)
    };
    if item.lane == Lane::Fyi {
        return div().flex_1().min_w_0().flex().items_center().gap(px(8.0)).child(line(13.0, style::text(), title, false)).child(line(10.0, style::muted(), detail, true));
    }
    div().flex_1().min_w_0().flex().flex_col().gap(px(3.0)).child(line(13.0, style::text(), title, false)).child(line(10.0, style::muted(), detail, true))
}

/// A lane's rail: its count in large numerals (rolling to a new count) and its name;.
fn rail(lane: Lane, roll: Roll, now: Instant) -> gpui::Div {
    let numeral = |n: usize, y: f32| {
        div().absolute().left_0().top(px(y)).h(px(NUMERAL + 4.0)).font_family(style::mono()).text_size(px(NUMERAL)).line_height(px(NUMERAL + 4.0)).text_color(style::text()).child(n.to_string())
    };
    let mut digits = div().relative().h(px(NUMERAL + 4.0)).w_full().overflow_hidden();
    match roll.since.filter(|s| now < *s + LEAVE) {
        Some(s) => {
            // Rolling down: the old count drops out below as the new one comes in from above.
            let e = eased(s, now);
            let h = NUMERAL + 4.0;
            digits = digits.child(numeral(roll.from, e * h)).child(numeral(roll.shown, (e - 1.0) * h));
        }
        None => digits = digits.child(numeral(roll.shown, 0.0)),
    }
    div().relative().flex_none().w(px(RAIL_W)).pl(px(12.0)).py(px(6.0)).flex().flex_col().gap(px(2.0)).child(digits).child(
        div().font_family(style::mono()).text_size(px(9.0)).text_color(if lane == Lane::Needs { style::red() } else { style::muted() }).child(i18n::t(lane.label())),
    )
}

/// The lanes' height for the visible items (`per_lane`: rows each lane has in all).
fn lanes_h(items: &[Item], per_lane: [usize; 4]) -> f32 {
    if items.is_empty() {
        return EMPTY_H;
    }
    let mut h = 0.0;
    let mut lanes = 0;
    for lane in LANES {
        let n = items.iter().filter(|i| i.lane == lane).count();
        if n == 0 {
            continue;
        }
        let more = if per_lane[lane as usize] > n { MORE_H } else { 0.0 };
        h += (n as f32 * lane.row_h() + more).max(RAIL_MIN);
        lanes += 1;
    }
    h + (lanes - 1) as f32 * LANE_GAP
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suggestion_is_a_decide_ticket() {
        let v = serde_json::json!({ "text": "Add 'call Ahmet 18:00' as a reminder?", "tool": "remind", "args": { "at": "18:00", "text": "Call Ahmet", "note": "sticky" } });
        let mut q = Queue::default();
        q.suggest(Suggestion::parse(&v).unwrap());
        q.suggest(Suggestion::parse(&v).unwrap());
        assert_eq!(q.suggestions.len(), 1, "the same question once");
        let t = q.suggestions[0].ticket();
        assert_eq!((t.lane, t.source.clone(), t.title.as_str(), t.detail.as_str()), (Lane::Decide, Source::Suggest(2), "Add 'call Ahmet 18:00' as a reminder?", "remind 18:00: Call Ahmet"));
        let item = Item { lane: t.lane, tickets: vec![t], dir: None };
        assert!(offers(&item, Act::Yes) && offers(&item, Act::No) && offers(&item, Act::Snooze) && !offers(&item, Act::Open));
        let act = Suggestion::parse(&serde_json::json!({ "text": "Add milk?", "tool": "tile_act", "args": { "id": "todo-1", "action": "add", "args": { "text": "Milk" } } })).unwrap();
        assert_eq!(act.detail(), "todo-1 add Milk");
        assert!(Suggestion::parse(&serde_json::json!({ "text": "x", "tool": "run", "args": {} })).is_none(), "only the allowed tools");
        for i in 0..8 {
            q.suggest(Suggestion { id: 0, text: format!("q{i}"), tool: "remind".into(), args: serde_json::json!({}) });
        }
        assert_eq!(q.suggestions.len(), SUGGESTIONS_MAX);
        assert_eq!(q.suggestions.last().unwrap().text, "q7");
    }

    #[test]
    fn a_ready_release_is_a_decide_ticket_with_update_now_and_later() {
        let o = UpdateOffer::parse(&serde_json::json!({ "version": "0.4.0-beta.1", "summary": "Weather glyphs\u{7}" })).unwrap();
        assert_eq!(o, UpdateOffer { version: "0.4.0-beta.1".into(), summary: "Weather glyphs".into() });
        let t = o.ticket();
        assert_eq!((t.lane, t.source.clone(), t.detail.as_str()), (Lane::Decide, Source::Update, "Weather glyphs"));
        assert!(t.title.contains("0.4.0-beta.1"));
        let item = Item { lane: t.lane, tickets: vec![t], dir: None };
        assert!(ACTS.iter().all(|a| offers(&item, *a)));
        assert_eq!((act_tip(&item, Act::Yes), act_tip(&item, Act::No), act_tip(&item, Act::Open)), ("q_update_now", "q_update_later", "q_open"));
        // Only a release tag's characters; no version, no ticket.
        assert!(UpdateOffer::parse(&serde_json::json!({ "version": "1.0; rm -rf ~" })).is_none());
        assert!(UpdateOffer::parse(&serde_json::json!({ "version": " ", "summary": "x" })).is_none());
        assert!(UpdateOffer::parse(&serde_json::json!({ "summary": "x" })).is_none());
        assert_eq!(UpdateOffer::parse(&serde_json::json!({ "version": "1.0.0" })).unwrap().summary, "");
        // Other tickets keep the plain tips.
        let n = note(1, Lane::Decide);
        assert_eq!(act_tip(&Item { lane: Lane::Decide, tickets: vec![n], dir: None }, Act::Yes), "q_yes");
    }

    fn ask(seq: u64, tool: &str, path: Option<&str>) -> Ticket {
        Ticket { source: Source::Ask(seq), lane: Lane::Needs, title: format!("ask {seq}"), detail: String::new(), tool: tool.into(), path: path.map(String::from) }
    }

    fn note(id: u32, lane: Lane) -> Ticket {
        Ticket { source: Source::Note(id, false), lane, title: format!("note {id}"), detail: String::new(), tool: "mail".into(), path: None }
    }

    #[test]
    fn lanes_classify_by_source() {
        assert_eq!(classify(Raw::Ask), Lane::Needs);
        assert_eq!(classify(Raw::Choices), Lane::Decide);
        assert_eq!(classify(Raw::Done), Lane::Done);
        assert_eq!(classify(Raw::Note { critical: false, actions: false }), Lane::Fyi);
        assert_eq!(classify(Raw::Note { critical: false, actions: true }), Lane::Decide);
        assert_eq!(classify(Raw::Note { critical: true, actions: true }), Lane::Needs);
    }

    #[test]
    fn writes_under_one_folder_bundle_and_the_rest_do_not() {
        let home = "/home/u";
        let tickets = vec![
            note(9, Lane::Fyi),
            ask(1, "edit", Some("/home/u/notes/a.md")),
            ask(2, "execute", None),
            ask(3, "edit", Some("/home/u/notes/b.md")),
            ask(4, "edit", Some("/home/u/notes/2026/c.md")),
            // Same tool, but only the home folder in common: its own row.
            ask(5, "edit", Some("/home/u/other.txt")),
            // Same folder, another tool.
            ask(6, "delete", Some("/home/u/notes/d.md")),
        ];
        let items = bundle(tickets, home);
        let rows: Vec<Vec<Source>> = items.iter().map(|i| i.tickets.iter().map(|t| t.source.clone()).collect()).collect();
        assert_eq!(
            rows,
            vec![
                vec![Source::Ask(1), Source::Ask(3), Source::Ask(4)],
                vec![Source::Ask(2)],
                vec![Source::Ask(5)],
                vec![Source::Ask(6)],
                vec![Source::Note(9, false)],
            ]
        );
        assert_eq!(items[0].dir.as_deref(), Some("/home/u/notes"));
        assert!(items[0].bundled() && !items[1].bundled());
        assert_eq!(short_dir("/home/u/notes", home), "~/notes");
        assert_eq!(short_dir("/home/uu/x", home), "/home/uu/x");
        // Nothing narrower than the root or /home bundles.
        let items = bundle(vec![ask(1, "edit", Some("/a.txt")), ask(2, "edit", Some("/b.txt"))], home);
        assert_eq!(items.len(), 2);
        let items = bundle(vec![ask(1, "edit", Some("/tmp/a")), ask(2, "edit", Some("/tmp/b"))], home);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].dir.as_deref(), Some("/tmp"));
    }

    #[test]
    fn keys_map_to_acts_and_walks() {
        assert_eq!(key("1"), Some(QKey::Act(Act::Yes)));
        assert_eq!(key("2"), Some(QKey::Act(Act::No)));
        assert_eq!(key("3"), Some(QKey::Act(Act::Open)));
        assert_eq!(key("4"), Some(QKey::Act(Act::Snooze)));
        assert_eq!(key("5"), None);
        assert_eq!(key("up"), Some(QKey::Move(-1)));
        assert_eq!(key("down"), Some(QKey::Move(1)));
        assert_eq!(key("escape"), Some(QKey::Close));
        assert_eq!(ACTS.map(|a| a.digit()), [1, 2, 3, 4]);
        assert_eq!(walk(0, 3, -1), 0);
        assert_eq!(walk(1, 3, 1), 2);
        assert_eq!(walk(2, 3, 1), 2);
        assert_eq!(walk(5, 0, 1), 0);
        // An ask blocks the agent: it can't be snoozed.
        let item = Item { lane: Lane::Needs, tickets: vec![ask(1, "edit", None)], dir: None };
        assert!(!offers(&item, Act::Snooze) && offers(&item, Act::Yes));
        // A plain notification: read or dismiss, nothing to approve or snooze.
        let item = Item { lane: Lane::Fyi, tickets: vec![note(1, Lane::Fyi)], dir: None };
        assert!(offers(&item, Act::No) && offers(&item, Act::Open) && !offers(&item, Act::Yes) && !offers(&item, Act::Snooze));
        let mut acting = note(2, Lane::Decide);
        acting.source = Source::Note(2, true);
        assert!(ACTS.iter().all(|a| offers(&Item { lane: Lane::Decide, tickets: vec![acting.clone()], dir: None }, *a)));
        // An outside agent: jump, dismiss or snooze, never approve from here.
        let bell = Ticket { source: Source::Bell(1), lane: Lane::Needs, title: String::new(), detail: String::new(), tool: "bell:claude".into(), path: None };
        let item = Item { lane: Lane::Needs, tickets: vec![bell], dir: None };
        assert!(!offers(&item, Act::Yes) && offers(&item, Act::Open) && offers(&item, Act::No) && offers(&item, Act::Snooze));
    }

    #[test]
    fn snoozed_tickets_stay_away_for_an_hour() {
        let mut q = Queue::default();
        let t0 = Instant::now();
        q.snooze(Source::Note(1, false), t0);
        assert!(q.snoozed(&Source::Note(1, false), t0 + Duration::from_secs(60)));
        assert!(!q.snoozed(&Source::Note(1, false), t0 + SNOOZE));
        assert!(!q.snoozed(&Source::Note(2, false), t0));
    }

    #[test]
    fn done_records_keep_the_newest() {
        let mut q = Queue::default();
        for i in 0..25 {
            q.push_done(format!("job {i}"), String::new(), true);
        }
        assert_eq!(q.done.len(), DONE_KEPT);
        assert_eq!(q.done[0].title, "job 24");
    }

    #[test]
    fn lanes_fit_the_room_needs_first() {
        // Plenty of room: everything shows.
        assert_eq!(visible([2, 1, 1, 3], 1000.0), [2, 1, 1, 3]);
        // Tight: every lane keeps a row, NEEDS fills first.
        let v = visible([6, 4, 4, 8], LANES_MAX_H);
        assert!(v.iter().all(|n| *n >= 1));
        assert!(v[0] >= v[1]);
        let used: f32 = (0..4).map(|l| (v[l] as f32 * LANES[l].row_h() + if v[l] < [6, 4, 4, 8][l] { MORE_H } else { 0.0 }).max(RAIL_MIN) + LANE_GAP).sum();
        assert!(used <= LANES_MAX_H, "{used}");
        assert_eq!(visible([0, 0, 0, 0], 100.0), [0, 0, 0, 0]);
    }

    #[test]
    fn the_queue_stays_inside_the_room_above_the_dock() {
        for h in [720.0, 768.0, 800.0, 900.0, 1080.0] {
            for pct in [75, 100, 150] {
                let band = crate::dockscale::zone(crate::dockscale::effective(pct, h));
                let stand = crate::room::stand(crate::room::panel_room(h, band), false);
                let budget = lanes_budget(stand);
                assert!(budget <= LANES_MAX_H && CHROME_H + budget <= stand, "{h} {pct}: {budget}");
                // A full Queue's lanes take no more than the budget.
                let v = visible([6, 4, 4, 8], budget);
                let used: f32 = (0..4).map(|l| (v[l] as f32 * LANES[l].row_h() + if v[l] < [6, 4, 4, 8][l] { MORE_H } else { 0.0 }).max(RAIL_MIN) + LANE_GAP).sum();
                assert!(used <= budget, "{h} {pct}: {used} > {budget}");
            }
        }
    }

    #[test]
    fn every_string_is_translated() {
        for k in [
            "q_title", "q_needs", "q_decide", "q_done", "q_fyi", "q_yes", "q_no", "q_open", "q_snooze", "q_empty", "q_more", "q_history", "q_close", "q_choice",
            "q_bundle", "q_noun_edit", "q_noun_delete", "q_noun_execute", "q_noun_read", "q_noun_other", "q_waiting_tip",
        ] {
            assert!(!i18n::t(k).is_empty() && i18n::t(k) != k, "{k}");
        }
    }
}
