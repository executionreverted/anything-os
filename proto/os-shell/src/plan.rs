//! The Plan Strip: a multi-step turn you can read. When the agent works through steps, the Island grows
//! a wide segment (`Slot::Plan`, same silhouette and radius) out of its middle:
//! - the top line is the user's request, with the step count and the stop key on the right;
//! - the middle is a row of step cells: a tool icon, a mono verb (`RUN cargo test`, `EDIT tile.rs +12 −3`)
//!   and the step's state: done (✓ and its duration), current (an orange 2 px bar along the bottom and a
//!   live elapsed counter), upcoming (a dashed outline), needs permission (a red corner notch);
//! - the bottom is three lines of 11 px mono: the running step's output, or once the agent writes its
//!   reply (no step runs since), the reply as it streams. Either follows its newest line; a wheel up
//!   stops following, back at the bottom it follows again (follow.rs). A click on a finished cell
//!   opens its full output there instead (a second click closes it). With the speech bubble on, the
//!   reply is the bubble's (companion.rs) and the strip keeps the step's output.
//!
//! Where the cells come from (ACP `session/update`): a `plan` update lists the agent's entries with their
//! status (pending, in_progress, completed); when the agent sends one, there is one cell per entry, and the
//! tool calls made while an entry runs belong to it. Without a plan the cells are the turn's tool calls
//! (`tool_call` / `tool_call_update`: kind, title, rawInput, locations, content, status) as they happen,
//! and nothing is upcoming. A `session/request_permission` names its tool call: that cell gets the notch
//! until the ask is answered. The strip shows only for the user's own turns with a plan or two tool
//! calls or more (the agent's bookkeeping calls, its todo list, are not steps); single answers keep the
//! caption tab. ACP has no way to skip, edit or pause a step, so upcoming cells take no clicks and the
//! only key is stop (`session/cancel`).
//!
//! When the turn ends the strip folds back into a one-line receipt above the dock that tucks away after
//! `RECEIPT_TTL`, and the turn becomes a DONE ticket in the Queue (queue.rs). While the Queue is open the
//! strip stands aside: the Queue takes the room above the dock.
use crate::follow::TailScroll;
use crate::i18n;
use crate::island::{Slot, Target};
use crate::{style, AgentState, Shell};
use gpui::{canvas, div, point, prelude::*, px, AnyElement, Context, MouseButton, PathBuilder};
use os_ui::icons::{icon, tip, Icon};
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub(crate) const CELL_W: f32 = 140.0;
const CELL_H: f32 = 62.0;
const CELL_GAP: f32 = 6.0;
const PAD_X: f32 = 14.0;
const PAD_Y: f32 = 12.0;
const ROW_GAP: f32 = 8.0;
const HEAD_H: f32 = 20.0;
/// Output lines: 11 px mono on 15 px lines; three for the current step, up to twelve when a cell is open.
const OUT_LINE: f32 = 15.0;
const OUT_LINES: usize = 3;
const OPEN_LINES: usize = 12;
/// The strip's width: as wide as its cells (at least the open input's 640 px), at most 1100 px and never
/// closer than 60 px to the screen's edges. The open input and the conversation panel widen to it.
const STRIP_MIN_W: f32 = 640.0;
const STRIP_MAX_W: f32 = 1100.0;
/// The stop key and the step count, right of the request.
const KEY: f32 = 26.0;
const RECEIPT_H: f32 = 30.0;
/// How long the receipt stays above the dock.
pub(crate) const RECEIPT_TTL: Duration = Duration::from_secs(6);
/// Output lines kept per tool call.
const OUTPUT_KEPT: usize = 400;
/// The red notch on a cell that waits for permission.
const NOTCH: f32 = 12.0;
/// Advance of a mono 10 px character.
const MONO_10: f32 = 6.2;
/// Advance of a mono 11 px character (the output lines).
const MONO_11: f32 = 6.6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Status {
    Upcoming,
    Current,
    Done,
    Failed,
}

impl Status {
    /// An ACP status (tool calls: pending, in_progress, completed, failed; plan entries: pending,
    /// in_progress, completed). A pending tool call has started as far as the user is concerned.
    fn of_call(s: &str) -> Option<Self> {
        match s {
            "pending" | "in_progress" => Some(Status::Current),
            "completed" => Some(Status::Done),
            "failed" => Some(Status::Failed),
            _ => None,
        }
    }

    fn of_entry(s: &str) -> Self {
        match s {
            "in_progress" => Status::Current,
            "completed" => Status::Done,
            _ => Status::Upcoming,
        }
    }

    fn finished(self) -> bool {
        matches!(self, Status::Done | Status::Failed)
    }
}

/// What a step does (ACP ToolKind), for its icon and its verb.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Run,
    Edit,
    Read,
    Find,
    Fetch,
    Delete,
    Move,
    Think,
    Other,
    /// A plan entry no tool call has worked on yet.
    Step,
}

impl Kind {
    fn parse(s: &str) -> Self {
        match s {
            "execute" => Kind::Run,
            "edit" => Kind::Edit,
            "read" => Kind::Read,
            "search" => Kind::Find,
            "fetch" => Kind::Fetch,
            "delete" => Kind::Delete,
            "move" => Kind::Move,
            "think" => Kind::Think,
            _ => Kind::Other,
        }
    }

    /// The mono verb (an i18n key).
    pub(crate) fn verb(self) -> &'static str {
        match self {
            Kind::Run => "plan_run",
            Kind::Edit => "plan_edit",
            Kind::Read => "plan_read",
            Kind::Find => "plan_find",
            Kind::Fetch => "plan_fetch",
            Kind::Delete => "plan_delete",
            Kind::Move => "plan_move",
            Kind::Think => "plan_think",
            Kind::Other | Kind::Step => "plan_other",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Kind::Run => Icon::Terminal,
            Kind::Edit => Icon::Rename,
            Kind::Read => Icon::FileText,
            Kind::Find => Icon::Search,
            Kind::Fetch => Icon::Download,
            Kind::Delete => Icon::Trash,
            Kind::Move => Icon::ArrowRight,
            Kind::Think => Icon::Sparkles,
            Kind::Other => Icon::Wand,
            Kind::Step => Icon::List,
        }
    }
}

/// A tool call of the turn.
#[derive(Clone, Debug)]
pub(crate) struct Call {
    pub id: String,
    pub kind: Kind,
    /// What it works on: the command, the file (with its +/− line counts), the pattern, the host.
    pub arg: String,
    pub status: Status,
    pub started: Instant,
    pub ended: Option<Instant>,
    pub output: Vec<String>,
    /// A permission ask for it waits.
    pub needs: bool,
    /// The plan entry it ran under.
    pub entry: Option<usize>,
    /// The agent's own bookkeeping (its todo list): never a step.
    pub chore: bool,
}

/// An entry of the agent's plan, with when it was seen start and finish.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub content: String,
    pub status: Status,
    pub started: Option<Instant>,
    pub ended: Option<Instant>,
}

/// A step cell as drawn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cell {
    pub kind: Kind,
    /// The verb line (`RUN cargo test`), or `STEP n` for a plan entry no call works on now.
    pub head: String,
    /// The second line: the call's argument, or the plan entry's text.
    pub body: String,
    pub status: Status,
    pub needs: bool,
    pub started: Option<Instant>,
    pub ended: Option<Instant>,
}

impl Cell {
    /// Done or failed: how long it took (none when it was never seen running).
    pub(crate) fn took(&self) -> Option<Duration> {
        match (self.started, self.ended) {
            (Some(s), Some(e)) if e > s => Some(e - s),
            _ => None,
        }
    }
}

/// The one line left above the dock when the strip folds back.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Receipt {
    pub ok: bool,
    pub done: usize,
    pub total: usize,
    pub took: Duration,
    pub request: String,
    pub at: Instant,
}

impl Receipt {
    pub(crate) fn text(&self) -> String {
        let time = clock(self.took);
        if self.ok {
            fill(i18n::t("plan_receipt_done"), &[&self.total.to_string(), &time])
        } else {
            fill(i18n::t("plan_receipt_stopped"), &[&self.done.to_string(), &self.total.to_string()])
        }
    }

    fn visible(&self, now: Instant) -> bool {
        now < self.at + RECEIPT_TTL
    }
}

/// `{}` placeholders filled in order.
pub(crate) fn fill(template: &str, args: &[&str]) -> String {
    let mut out = template.to_string();
    for a in args {
        out = out.replacen("{}", a, 1);
    }
    out
}

/// A duration as the strip reads it: `0.8s`, `12s`, `1:42`.
pub(crate) fn clock(d: Duration) -> String {
    let s = d.as_secs_f32();
    if s < 10.0 {
        format!("{s:.1}s")
    } else if s < 60.0 {
        format!("{}s", s as u64)
    } else {
        let s = s as u64;
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Lines added and removed from `old` to `new` (a multiset comparison: moved lines count as unchanged).
pub(crate) fn diff_counts(old: &str, new: &str) -> (usize, usize) {
    let mut pool: HashMap<&str, i64> = HashMap::new();
    for l in old.lines() {
        *pool.entry(l).or_default() += 1;
    }
    let mut added = 0;
    for l in new.lines() {
        match pool.get_mut(l) {
            Some(n) if *n > 0 => *n -= 1,
            _ => added += 1,
        }
    }
    (added, pool.values().filter(|n| **n > 0).sum::<i64>() as usize)
}

/// One output line: no terminal colour codes, no carriage returns, tabs as spaces.
fn clean_line(l: &str) -> String {
    let mut out = String::with_capacity(l.len());
    let mut chars = l.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => {
                // CSI: ESC [ params final-byte.
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
            }
            '\r' => {}
            '\t' => out.push_str("  "),
            c => out.push(c),
        }
    }
    out.trim_end().to_string()
}

fn base(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

fn host(url: &str) -> &str {
    let rest = url.split("://").nth(1).unwrap_or(url);
    rest.split('/').next().unwrap_or(rest)
}

fn one_line(s: &str) -> String {
    s.lines().next().unwrap_or("").trim().to_string()
}

/// The path a tool call works on (its first location, else its input's path).
pub(crate) fn call_path(u: &Value) -> Option<String> {
    let input = &u["rawInput"];
    u.pointer("/locations/0/path")
        .and_then(Value::as_str)
        .or_else(|| ["filePath", "file_path", "path"].iter().find_map(|k| input[*k].as_str()))
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(String::from)
}

/// The line counts of a call's diffs, when it has any.
fn diff_of(u: &Value) -> Option<(usize, usize)> {
    let diffs: Vec<&Value> = u["content"].as_array()?.iter().filter(|c| c["type"].as_str() == Some("diff")).collect();
    if diffs.is_empty() {
        return None;
    }
    Some(diffs.iter().fold((0, 0), |(a, r), d| {
        let (da, dr) = diff_counts(d["oldText"].as_str().unwrap_or(""), d["newText"].as_str().unwrap_or(""));
        (a + da, r + dr)
    }))
}

/// What a call works on, from what this update tells (empty: nothing new).
fn describe(kind: Kind, u: &Value) -> String {
    let input = &u["rawInput"];
    let s = |k: &str| input[k].as_str().map(str::trim).filter(|v| !v.is_empty());
    let title = u["title"].as_str().map(str::trim).filter(|t| !t.is_empty());
    let path = call_path(u);
    let named = path.as_deref().map(base);
    let out = match kind {
        Kind::Run => s("command").or(title).map(one_line),
        Kind::Edit => {
            let name = named.or(title).map(String::from);
            match (name, diff_of(u)) {
                (Some(n), Some((a, r))) => Some(format!("{n} +{a} −{r}")),
                (n, _) => n,
            }
        }
        Kind::Read | Kind::Delete | Kind::Move => named.or(title).map(String::from),
        Kind::Find => s("pattern").or(s("query")).or(title).map(one_line),
        Kind::Fetch => s("url").map(host).or(title).map(String::from),
        Kind::Think | Kind::Other | Kind::Step => title.map(one_line),
    };
    out.unwrap_or_default()
}

/// A call's output lines, from its content (text blocks; a diff gives its new lines), else its raw output.
fn output_of(u: &Value) -> Option<Vec<String>> {
    let mut lines = Vec::new();
    let mut any = false;
    if let Some(content) = u["content"].as_array() {
        for c in content {
            match c["type"].as_str() {
                Some("content") => {
                    if let Some(t) = c.pointer("/content/text").and_then(Value::as_str) {
                        any = true;
                        lines.extend(t.lines().map(clean_line));
                    }
                }
                Some("diff") => {
                    any = true;
                    let old: std::collections::HashSet<&str> = c["oldText"].as_str().unwrap_or("").lines().collect();
                    lines.extend(c["newText"].as_str().unwrap_or("").lines().filter(|l| !old.contains(l)).map(|l| format!("+ {}", clean_line(l))));
                }
                _ => {}
            }
        }
    }
    if !any {
        let raw = &u["rawOutput"];
        let text = raw.as_str().or_else(|| ["output", "stdout", "content", "stderr"].iter().find_map(|k| raw[*k].as_str()));
        if let Some(t) = text {
            any = true;
            lines.extend(t.lines().map(clean_line));
        }
    }
    if !any {
        return None;
    }
    let excess = lines.len().saturating_sub(OUTPUT_KEPT);
    lines.drain(..excess);
    Some(lines)
}

/// The agent keeping its own todo list (OpenCode's todowrite and todoread): not a step of the work.
fn chore(u: &Value) -> bool {
    let t = u["title"].as_str().unwrap_or("").to_lowercase();
    t.starts_with("todo") || t.contains("todowrite") || t.contains("todoread")
}

/// The plan of the running turn and the receipt of the last one.
#[derive(Default)]
pub(crate) struct Plan {
    /// Following a user turn (background turns never show the strip).
    pub tracking: bool,
    pub request: String,
    pub since: Option<Instant>,
    pub entries: Vec<Entry>,
    pub calls: Vec<Call>,
    /// The cell whose full output is open.
    pub open: Option<usize>,
    pub receipt: Option<Receipt>,
    /// The segment shows the strip (false: the receipt), as of the last frame.
    drawn_strip: bool,
    /// The output area, following its newest line.
    pub out: TailScroll,
}

impl Plan {
    /// A prompt goes out: `request` is the user's words for their own turn, None for a background one.
    pub(crate) fn begin(&mut self, request: Option<String>, now: Instant) {
        *self = Plan {
            tracking: request.is_some(),
            request: request.unwrap_or_default(),
            since: Some(now),
            receipt: self.receipt.take(),
            drawn_strip: self.drawn_strip,
            ..Plan::default()
        };
    }

    /// A `session/update` of the running turn. True when the strip changed.
    pub(crate) fn on_update(&mut self, u: &Value, now: Instant) -> bool {
        if !self.tracking {
            return false;
        }
        match u["sessionUpdate"].as_str() {
            Some("plan") => {
                let entries = u["entries"].as_array().cloned().unwrap_or_default();
                self.on_plan(&entries, now);
                true
            }
            Some("tool_call") | Some("tool_call_update") => self.on_call(u, now),
            _ => false,
        }
    }

    fn on_plan(&mut self, entries: &[Value], now: Instant) {
        // An entry seen finished without being seen running started when the step before it ended.
        let mut last = self.entries.iter().filter_map(|e| e.ended).max().or(self.since).unwrap_or(now);
        let mut next = Vec::with_capacity(entries.len());
        for (i, e) in entries.iter().enumerate() {
            let content = e["content"].as_str().unwrap_or("").trim().to_string();
            let status = Status::of_entry(e["status"].as_str().unwrap_or(""));
            // The same entry as before: by its text (the list may be rewritten), else at the same place.
            let prev = self.entries.iter().find(|p| p.content == content).or_else(|| self.entries.get(i));
            let (mut started, mut ended) = prev.map_or((None, None), |p| (p.started, p.ended));
            match status {
                Status::Current => {
                    started.get_or_insert(now);
                    ended = None;
                }
                Status::Done | Status::Failed => {
                    started.get_or_insert(last);
                    let end = *ended.get_or_insert(now);
                    last = last.max(end);
                }
                Status::Upcoming => (started, ended) = (None, None),
            }
            next.push(Entry { content, status, started, ended });
        }
        self.entries = next;
    }

    /// The plan entry a new call belongs to: the running one, else the next one to run.
    fn entry_now(&self) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        self.entries
            .iter()
            .position(|e| e.status == Status::Current)
            .or_else(|| self.entries.iter().position(|e| e.status == Status::Upcoming))
            .or(Some(self.entries.len() - 1))
    }

    fn on_call(&mut self, u: &Value, now: Instant) -> bool {
        let Some(id) = u["toolCallId"].as_str() else { return false };
        let i = match self.calls.iter().position(|c| c.id == id) {
            Some(i) => i,
            None => {
                let entry = self.entry_now();
                self.calls.push(Call {
                    id: id.to_string(),
                    kind: Kind::Other,
                    arg: String::new(),
                    status: Status::Current,
                    started: now,
                    ended: None,
                    output: Vec::new(),
                    needs: false,
                    entry,
                    chore: false,
                });
                self.calls.len() - 1
            }
        };
        let c = &mut self.calls[i];
        if let Some(k) = u["kind"].as_str() {
            c.kind = Kind::parse(k);
        }
        c.chore |= chore(u);
        let arg = describe(c.kind, u);
        if !arg.is_empty() {
            c.arg = arg;
        }
        if let Some(s) = u["status"].as_str().and_then(Status::of_call) {
            c.status = s;
            if s.finished() {
                c.ended.get_or_insert(now);
                c.needs = false;
            }
        }
        if let Some(lines) = output_of(u) {
            c.output = lines;
        }
        true
    }

    /// A permission ask for a tool call: its cell gets the notch (a call not seen yet joins the turn).
    pub(crate) fn on_permission(&mut self, tool: &Value, now: Instant) {
        if !self.tracking {
            return;
        }
        let Some(id) = tool["toolCallId"].as_str() else { return };
        if !self.calls.iter().any(|c| c.id == id) {
            self.on_call(tool, now);
        }
        if let Some(c) = self.calls.iter_mut().find(|c| c.id == id) {
            c.needs = true;
        }
    }

    /// The ask for tool call `id` was answered.
    pub(crate) fn answered(&mut self, id: &str) {
        if let Some(c) = self.calls.iter_mut().find(|c| c.id == id) {
            c.needs = false;
        }
    }

    /// The steps that count (the agent's todo bookkeeping does not).
    fn steps(&self) -> impl Iterator<Item = (usize, &Call)> {
        self.calls.iter().enumerate().filter(|(_, c)| !c.chore)
    }

    /// The strip shows: a user turn with a plan, or with two tool calls or more.
    pub(crate) fn shows(&self) -> bool {
        self.tracking && (!self.entries.is_empty() || self.steps().count() >= 2)
    }

    /// The cells: one per plan entry when the agent sent a plan, else one per tool call.
    pub(crate) fn cells(&self) -> Vec<Cell> {
        if self.entries.is_empty() {
            return self
                .steps()
                .map(|(_, c)| Cell {
                    kind: c.kind,
                    head: i18n::t(c.kind.verb()).to_string(),
                    body: c.arg.clone(),
                    status: c.status,
                    needs: c.needs,
                    started: Some(c.started),
                    ended: c.ended,
                })
                .collect();
        }
        self.entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let mine = || self.steps().map(|(_, c)| c).filter(move |c| c.entry == Some(i));
                let last = mine().last();
                let running = mine().filter(|c| c.status == Status::Current).last();
                let head = match running.filter(|_| e.status == Status::Current) {
                    Some(c) if c.arg.is_empty() => i18n::t(c.kind.verb()).to_string(),
                    Some(c) => format!("{} {}", i18n::t(c.kind.verb()), c.arg),
                    // No running call: the verb of the last one it ran, else nothing (the count is in the head).
                    None => last.map(|c| i18n::t(c.kind.verb()).to_string()).unwrap_or_default(),
                };
                Cell {
                    kind: last.map_or(Kind::Step, |c| c.kind),
                    head,
                    body: e.content.clone(),
                    status: e.status,
                    needs: mine().any(|c| c.needs),
                    started: e.started,
                    ended: e.ended,
                }
            })
            .collect()
    }

    /// The cell the strip follows: one waiting for permission, else the latest running one.
    pub(crate) fn current(cells: &[Cell]) -> Option<usize> {
        cells.iter().position(|c| c.needs).or_else(|| cells.iter().rposition(|c| c.status == Status::Current))
    }

    /// The calls a cell stands for.
    fn calls_of(&self, cell: usize) -> Vec<&Call> {
        if self.entries.is_empty() {
            self.steps().map(|(_, c)| c).nth(cell).into_iter().collect()
        } else {
            self.steps().map(|(_, c)| c).filter(|c| c.entry == Some(cell)).collect()
        }
    }

    /// The step the output area shows: the one running now with output, else the latest with output.
    fn live_call(&self) -> Option<&Call> {
        let running = self.steps().map(|(_, c)| c).filter(|c| c.status == Status::Current && !c.output.is_empty()).last();
        running.or_else(|| self.steps().map(|(_, c)| c).filter(|c| !c.output.is_empty()).last())
    }

    /// That step's output lines (blank ones left out).
    pub(crate) fn live_output(&self) -> Vec<String> {
        self.live_call().map_or_else(Vec::new, |c| c.output.iter().filter(|l| !l.trim().is_empty()).cloned().collect())
    }

    /// The last `OUT_LINES` of them (what the area shows while it follows).
    pub(crate) fn tail(&self) -> Vec<String> {
        let lines = self.live_output();
        lines[lines.len().saturating_sub(OUT_LINES)..].to_vec()
    }

    /// A cell's full output: each of its calls' verb line and output.
    pub(crate) fn full_output(&self, cell: usize) -> Vec<String> {
        let calls = self.calls_of(cell);
        let several = calls.len() > 1;
        let mut out = Vec::new();
        for c in calls {
            if several {
                out.push(format!("› {} {}", i18n::t(c.kind.verb()), c.arg));
            }
            out.extend(c.output.iter().cloned());
        }
        out
    }

    /// Opens a finished cell's full output (closes it when it is the open one). Running and upcoming
    /// cells take no click: ACP has no way to skip or edit a step.
    pub(crate) fn toggle_open(&mut self, cell: usize) -> bool {
        let cells = self.cells();
        if !cells.get(cell).is_some_and(|c| c.status.finished()) {
            return false;
        }
        self.open = if self.open == Some(cell) { None } else { Some(cell) };
        true
    }

    /// The turn ended (`ok`: the agent finished it; else it was stopped, refused or failed). Returns
    /// the receipt when the strip was up.
    pub(crate) fn finish(&mut self, ok: bool, now: Instant) -> Option<Receipt> {
        if !self.tracking {
            return None;
        }
        let shown = self.shows();
        // A call the agent never reported finished ends with the turn.
        for c in self.calls.iter_mut().filter(|c| !c.status.finished()) {
            c.status = if ok { Status::Done } else { Status::Failed };
            c.ended = Some(now);
            c.needs = false;
        }
        let cells = self.cells();
        self.tracking = false;
        self.open = None;
        if !shown {
            return None;
        }
        let receipt = Receipt {
            ok,
            done: cells.iter().filter(|c| c.status == Status::Done).count(),
            total: cells.len(),
            took: self.since.map_or(Duration::ZERO, |s| now.saturating_duration_since(s)),
            request: self.request.clone(),
            at: now,
        };
        self.receipt = Some(receipt.clone());
        Some(receipt)
    }

    /// The receipt while it shows.
    pub(crate) fn receipt_now(&self, now: Instant) -> Option<&Receipt> {
        self.receipt.as_ref().filter(|r| r.visible(now))
    }
}

/// How far the current step's bar is along: it eases toward the end over the steps' usual duration
/// (the done ones', else 8 s) and never quite gets there.
pub(crate) fn progress(elapsed: Duration, cells: &[Cell]) -> f32 {
    let took: Vec<f32> = cells.iter().filter_map(|c| c.took()).map(|d| d.as_secs_f32()).collect();
    let usual = if took.is_empty() { 8.0 } else { (took.iter().sum::<f32>() / took.len() as f32).max(1.0) };
    (1.0 - (-elapsed.as_secs_f32() / usual).exp()).clamp(0.0, 0.95)
}

/// What the output area shows this frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Out {
    /// A finished cell's full output, opened by a click.
    Open(usize),
    /// The reply the agent writes now (no step has started since it began).
    Reply(String),
    /// The running (else the latest) step's output.
    Step,
}

/// The output area's subject: an open cell wins, then the reply being written, then the step's output.
pub(crate) fn out_of(open: Option<usize>, reply: Option<&str>) -> Out {
    match (open, reply.map(str::trim).filter(|r| !r.is_empty())) {
        (Some(i), _) => Out::Open(i),
        (None, Some(r)) => Out::Reply(r.to_string()),
        (None, None) => Out::Step,
    }
}

/// The reply as output lines `w` px wide (11 px mono, word-wrapped).
fn reply_lines(text: &str, w: f32) -> Vec<String> {
    let cols = ((w / MONO_11).floor() as usize).max(8);
    os_ui::mascot::speech::wrap(text, cols)
}

/// The strip's width for `cells` cells on a screen `vw` wide (the column above the dock widens to it:
/// dock.rs `column`).
pub(crate) fn strip_w(cells: usize, vw: f32) -> f32 {
    let fit = cells as f32 * (CELL_W + CELL_GAP) - CELL_GAP + 2.0 * PAD_X;
    let max = (vw - 120.0).min(STRIP_MAX_W);
    fit.max(STRIP_MIN_W).min(max).max(CELL_W + 2.0 * PAD_X)
}

/// A step cell's width in a strip `w` wide: when every cell fits they share the row (no empty end
/// beside the last one), else the standard width.
fn cell_w(w: f32, cells: usize, fit: usize) -> f32 {
    if cells == 0 || cells > fit {
        return CELL_W;
    }
    let n = cells as f32;
    ((w - 2.0 * PAD_X - (n - 1.0) * CELL_GAP) / n).floor().clamp(CELL_W, 2.0 * CELL_W)
}

/// The strip's height with `lines` output lines.
fn strip_h(lines: usize) -> f32 {
    2.0 * PAD_Y + HEAD_H + ROW_GAP + CELL_H + ROW_GAP + lines as f32 * OUT_LINE
}

fn mono(size: f32, color: gpui::Rgba, text: impl Into<gpui::SharedString>) -> gpui::Div {
    div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text.into())
}

impl Shell {
    /// The strip is up (the Queue takes the room above the dock while it is open).
    pub(crate) fn plan_up(&self) -> bool {
        self.island.plan.shows() && !self.island.queue.open
    }

    /// The Plan segment: the strip while a multi-step turn runs, then its receipt for a moment.
    pub(crate) fn plan_target(&self, vw: f32) -> Option<Target> {
        if self.island.queue.open {
            return None;
        }
        let plan = &self.island.plan;
        if plan.shows() {
            let lines = match plan.open {
                Some(i) => 1 + plan.full_output(i).len().clamp(1, OPEN_LINES),
                None => OUT_LINES,
            };
            // The column's width (dock.rs `column`): the input under it and the panel on it are as wide.
            if let Some(w) = Some(self.desk.dock_full_w).filter(|w| *w > 0.0) {
                return Some(Target::new(w, strip_h(lines), style::RADIUS_BODY).column());
            }
            return Some(Target::new(strip_w(plan.cells().len(), vw), strip_h(lines), style::RADIUS_BODY));
        }
        let r = plan.receipt_now(Instant::now())?;
        let chars = r.text().chars().count() + r.request.chars().count().min(48) + 3;
        let w = (chars as f32 * MONO_10 + 2.0 * PAD_X + 20.0).clamp(220.0, (vw - 120.0).min(640.0));
        Some(Target::new(w, RECEIPT_H, RECEIPT_H / 2.0))
    }

    /// The Plan segment this frame. The strip folding into its receipt (or a receipt giving way to a new
    /// strip) reveals the new content over the segment's morph.
    /// The Plan Strip's wanted target this frame (the dock's one-panel stage decides whether it shows).
    pub(crate) fn want_plan(&mut self, vw: f32) -> Option<crate::island::Target> {
        let target = self.plan_target(vw);
        let strip = self.island.plan.shows();
        if target.is_some() && strip != self.island.plan.drawn_strip {
            self.island.recontent(Slot::Plan);
        }
        self.island.plan.drawn_strip = strip;
        target
    }

    /// When the strip changes by itself: the current step's counter at the next whole second, the
    /// receipt's end.
    pub(crate) fn plan_wake(&self) -> Option<Instant> {
        let plan = &self.island.plan;
        let now = Instant::now();
        if plan.shows() {
            let cells = plan.cells();
            let start = Plan::current(&cells).and_then(|i| cells[i].started)?;
            let ms = now.saturating_duration_since(start).as_millis() as u64;
            return Some(now + Duration::from_millis(1000 - ms % 1000));
        }
        plan.receipt_now(now).map(|r| r.at + RECEIPT_TTL)
    }

    /// A finished multi-step turn as a DONE ticket: its request, and the outcome with the reply's first line.
    pub(crate) fn queue_receipt(&mut self, r: &Receipt, reply: &str) {
        let first = reply.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        let detail = if first.is_empty() { r.text() } else { format!("{} · {}", r.text(), first.replace("**", "")) };
        self.island.queue.push_done(r.request.clone(), detail, r.ok);
    }

    /// The stop key: the turn is cancelled (ACP `session/cancel`; asks waiting for an answer are
    /// answered as cancelled, as the protocol wants). The harness ends the turn with stopReason cancelled.
    pub(crate) fn stop_turn(&mut self) {
        if !matches!(self.state, AgentState::Thinking | AgentState::Permission) {
            return;
        }
        self.cancel_asks();
        if let (Some(agent), Some(sid)) = (self.agent.as_mut(), self.session_id.clone()) {
            agent.notify("session/cancel", serde_json::json!({ "sessionId": sid }));
        }
        self.show_caption(i18n::t("plan_stopping"), "", false, 2.0);
    }

    /// The reply of the user's turn while the agent writes it (the text since its last tool call), for
    /// the strip's output area. None while the speech bubble owns the reply (companion.rs).
    pub(crate) fn plan_reply(&self) -> Option<(usize, String)> {
        if !matches!(self.state, AgentState::Thinking | AgentState::Permission) || self.current_kind != crate::PromptKind::User || self.bubble_owns_reply() {
            return None;
        }
        let i = self.streaming?;
        let text = self.messages.get(i)?.1.replace("**", "");
        Some((i, os_ui::turns::plain(&text)))
    }

    /// The Plan segment's content, `w` wide.
    pub(crate) fn render_plan(&mut self, w: f32, cx: &mut Context<Self>) -> AnyElement {
        if !self.island.plan.shows() {
            return self.render_receipt(cx);
        }
        let reply = self.plan_reply();
        let out = out_of(self.island.plan.open, reply.as_ref().map(|(_, r)| r.as_str()));
        // The area follows the newest line of what it shows; another subject starts at its end.
        let subject = match (&out, &reply) {
            (Out::Open(i), _) => format!("open:{i}"),
            (Out::Reply(_), Some((i, _))) => format!("reply:{i}"),
            _ => format!("step:{}", self.island.plan.live_call().map_or("", |c| c.id.as_str())),
        };
        self.island.plan.out.pin(&subject);
        let plan = &self.island.plan;
        let now = Instant::now();
        let cells = plan.cells();
        let cur = Plan::current(&cells);
        // As many cells as fit; the window keeps the current one in view with one done cell before it.
        let fit = (((w - 2.0 * PAD_X + CELL_GAP) / (CELL_W + CELL_GAP)).floor() as usize).max(1);
        let anchor = cur.or_else(|| cells.iter().rposition(|c| c.status != Status::Upcoming)).unwrap_or(0);
        let start = if cells.len() <= fit { 0 } else { anchor.saturating_sub(1).min(cells.len() - fit) };
        let done = cells.iter().filter(|c| c.status == Status::Done).count();

        let stop = div()
            .id("plan-stop")
            .flex_none()
            .size(px(KEY))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(style::RADIUS_KEY))
            .bg(style::key())
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .tooltip(tip(i18n::t("plan_stop")))
            .child(icon(Icon::Stop, 12.0, style::text()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.stop_turn();
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        let head = div()
            .h(px(HEAD_H))
            .flex()
            .items_center()
            .gap(px(10.0))
            // Blue: the agent's work.
            .child(icon(Icon::Sparkles, 12.0, style::agent()))
            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(plan.request.clone()))
            .child(mono(10.0, style::muted(), format!("{done}/{}", cells.len())))
            .child(stop);

        let mut row = div().h(px(CELL_H)).flex().items_center().gap(px(CELL_GAP));
        let cell_w = cell_w(w, cells.len(), fit);
        for (i, c) in cells.iter().enumerate().skip(start).take(fit) {
            row = row.child(self.plan_cell(i, c, cur == Some(i), plan.open == Some(i), &cells, now, cell_w, cx));
        }

        // The reply reads in the text colour, a step's output muted.
        let (lines, label, ink) = match &out {
            Out::Open(i) => {
                let all = plan.full_output(*i);
                let label = format!("{} · {}", i18n::t("plan_output"), cells.get(*i).map_or(String::new(), |c| format!("{} {}", c.head, c.body)));
                (all, Some(label), style::muted())
            }
            Out::Reply(r) => (reply_lines(r, w - 2.0 * PAD_X), None, style::text()),
            Out::Step => (plan.live_output(), None, style::muted()),
        };
        let out_h = match label {
            Some(_) => lines.len().clamp(1, OPEN_LINES) as f32 * OUT_LINE,
            None => OUT_LINES as f32 * OUT_LINE,
        };
        let line_el = |l: &str, color| div().h(px(OUT_LINE)).flex_none().truncate().font_family(style::mono()).text_size(px(11.0)).text_color(color).child(l.to_string());
        let body: Vec<gpui::Div> = if lines.is_empty() {
            vec![line_el(i18n::t("plan_no_output"), style::faint())]
        } else {
            lines.iter().map(|l| line_el(l, ink)).collect()
        };
        let output = div()
            .flex()
            .flex_col()
            .when_some(label, |d, label| d.child(line_el(&label, style::text())))
            .child(
                div()
                    .id("plan-output")
                    .h(px(out_h))
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&plan.out.handle)
                    .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, _w, cx| {
                        this.island.plan.out.wheel(e);
                        cx.notify();
                    }))
                    .children(body),
            );

        div()
            .size_full()
            .px(px(PAD_X))
            .py(px(PAD_Y))
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .child(head)
            .child(row)
            .child(output)
            .into_any_element()
    }

    /// One step cell (the strip's step count says how many there are when they don't all fit).
    #[allow(clippy::too_many_arguments)]
    fn plan_cell(&self, i: usize, c: &Cell, current: bool, open: bool, cells: &[Cell], now: Instant, cell_w: f32, cx: &mut Context<Self>) -> AnyElement {
        let status: AnyElement = match c.status {
            Status::Done => div()
                .flex()
                .items_center()
                .gap(px(3.0))
                .child(icon(Icon::Check, 10.0, style::text()))
                .children(c.took().map(|d| mono(9.0, style::muted(), clock(d))))
                .into_any_element(),
            Status::Failed => div()
                .flex()
                .items_center()
                .gap(px(3.0))
                .child(icon(Icon::Close, 10.0, style::muted()))
                .child(mono(9.0, style::muted(), i18n::t("plan_failed")))
                .into_any_element(),
            Status::Current => {
                let secs = c.started.map_or(0, |s| now.saturating_duration_since(s).as_secs());
                mono(9.0, style::text(), format!("{}:{:02}", secs / 60, secs % 60)).into_any_element()
            }
            Status::Upcoming => div().into_any_element(),
        };
        let ink = if c.status == Status::Upcoming { style::muted() } else { style::text() };
        // Blue marks the step the agent works on now.
        let glyph = if c.status == Status::Current { style::agent() } else { style::muted() };
        let mut cell = div()
            .id(("plan-cell", i))
            .relative()
            .flex_none()
            .w(px(cell_w))
            .h(px(CELL_H))
            .rounded(px(style::RADIUS_KEY))
            .overflow_hidden()
            .px(px(8.0))
            .py(px(7.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(icon(c.kind.icon(), 12.0, glyph))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::mono()).text_size(px(9.0)).text_color(style::muted()).child(c.head.clone()))
                    .child(status),
            )
            .child(div().line_clamp(2).font_family(style::mono()).text_size(px(10.0)).line_height(px(13.0)).text_color(ink).child(c.body.clone()));
        cell = match c.status {
            Status::Upcoming => cell.border_1().border_dashed().border_color(style::edge()),
            _ if open => cell.bg(style::key()).border_1().border_color(style::text()),
            _ => cell.bg(style::key()).border_1().border_color(style::edge()),
        };
        if c.status.finished() {
            cell = cell.cursor_pointer().hover(|s| s.bg(style::key_hover())).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.island.plan.toggle_open(i);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        }
        if current && c.status == Status::Current {
            let p = c.started.map_or(0.0, |s| progress(now.saturating_duration_since(s), cells));
            // Orange: the step in progress.
            cell = cell.child(div().absolute().left_0().bottom_0().h(px(2.0)).w(px(cell_w * p)).bg(style::accent()));
        }
        if c.needs {
            // Red: a permission ask waits for this step.
            cell = cell.child(
                canvas(
                    |_, _, _| {},
                    |b, _, window, _| {
                        let (x, y, w) = (b.origin.x, b.origin.y, b.size.width);
                        let mut path = PathBuilder::fill();
                        path.move_to(point(x + w - px(NOTCH), y));
                        path.line_to(point(x + w, y));
                        path.line_to(point(x + w, y + px(NOTCH)));
                        path.close();
                        if let Ok(path) = path.build() {
                            window.paint_path(path, style::red());
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }
        cell.into_any_element()
    }

    /// The receipt: a check (or the stop glyph), the outcome and the request. A click dismisses it.
    fn render_receipt(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(r) = self.island.plan.receipt.as_ref() else { return div().into_any_element() };
        div()
            .id("plan-receipt")
            .size_full()
            .px(px(PAD_X))
            .flex()
            .items_center()
            .gap(px(8.0))
            .cursor_pointer()
            .child(icon(if r.ok { Icon::Check } else { Icon::Stop }, 12.0, style::text()))
            .child(mono(10.0, style::text(), r.text()))
            .child(div().flex_1().min_w_0().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(r.request.clone()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.island.plan.receipt = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    fn tracking(t0: Instant) -> Plan {
        let mut p = Plan::default();
        p.begin(Some("Ship fix-timer".into()), t0);
        p
    }

    #[test]
    fn tool_calls_become_cells_and_the_strip_shows_from_the_second() {
        let t0 = Instant::now();
        let mut p = tracking(t0);
        p.on_update(&json!({"sessionUpdate": "tool_call", "toolCallId": "a", "kind": "execute", "title": "bash", "status": "pending", "rawInput": {"command": "cargo test\n--quiet"}}), at(t0, 10));
        assert!(!p.shows(), "one call is a single answer");
        let cells = p.cells();
        assert_eq!((cells[0].kind, cells[0].body.as_str(), cells[0].status), (Kind::Run, "cargo test", Status::Current));
        p.on_update(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "running 3 tests\n\u{1b}[32mok\u{1b}[0m\r\n"}}]}), at(t0, 3210));
        p.on_update(
            &json!({"sessionUpdate": "tool_call", "toolCallId": "b", "kind": "edit", "title": "edit", "locations": [{"path": "/src/tile.rs"}],
                "content": [{"type": "diff", "path": "/src/tile.rs", "oldText": "a\nb\nc\nd", "newText": "a\nB\nc\nd\ne"}]}),
            at(t0, 3300),
        );
        assert!(p.shows());
        let cells = p.cells();
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0].status, Status::Done);
        assert_eq!(cells[0].took(), Some(Duration::from_millis(3200)));
        assert_eq!(cells[1].body, "tile.rs +2 −1");
        assert_eq!(Plan::current(&cells), Some(1));
        // The running edit's output is its new lines; the finished run's is clean of colour codes and CRs.
        assert_eq!(p.tail(), vec!["+ B".to_string(), "+ e".to_string()]);
        assert_eq!(p.full_output(0), vec!["running 3 tests".to_string(), "ok".to_string()]);
    }

    #[test]
    fn a_plan_gives_one_cell_per_entry_and_upcoming_steps() {
        let t0 = Instant::now();
        let mut p = tracking(t0);
        let plan = |a: &str, b: &str, c: &str| json!({"sessionUpdate": "plan", "entries": [
            {"content": "Run the tests", "priority": "high", "status": a},
            {"content": "Open the PR", "priority": "medium", "status": b},
            {"content": "Ask Deniz to review", "priority": "low", "status": c}]});
        p.on_update(&plan("in_progress", "pending", "pending"), at(t0, 0));
        assert!(p.shows(), "a plan shows the strip at once");
        p.on_update(&json!({"sessionUpdate": "tool_call", "toolCallId": "t", "kind": "execute", "status": "in_progress", "rawInput": {"command": "cargo test"}}), at(t0, 100));
        let cells = p.cells();
        assert_eq!(cells.iter().map(|c| c.status).collect::<Vec<_>>(), vec![Status::Current, Status::Upcoming, Status::Upcoming]);
        assert_eq!(cells[0].head, format!("{} cargo test", i18n::t("plan_run")));
        assert_eq!(cells[0].body, "Run the tests");
        assert_eq!(cells[1].head, "", "an entry with no call yet has no kicker");
        assert_eq!(cells[2].kind, Kind::Step);
        // The entry finishes, the next runs: the call stays with the entry it ran under.
        p.on_update(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "status": "completed"}), at(t0, 2000));
        p.on_update(&plan("completed", "in_progress", "pending"), at(t0, 2100));
        let cells = p.cells();
        assert_eq!(cells[0].status, Status::Done);
        assert_eq!(cells[0].took(), Some(Duration::from_millis(2100)));
        assert_eq!(cells[0].kind, Kind::Run);
        assert_eq!(cells[1].status, Status::Current);
        assert_eq!(Plan::current(&cells), Some(1));
    }

    #[test]
    fn cell_status_transitions() {
        let t0 = Instant::now();
        let mut p = tracking(t0);
        let call = |status: &str| json!({"sessionUpdate": "tool_call_update", "toolCallId": "x", "status": status});
        p.on_update(&json!({"sessionUpdate": "tool_call", "toolCallId": "x", "kind": "read", "locations": [{"path": "/a/b.md"}], "status": "pending"}), t0);
        assert_eq!(p.calls[0].status, Status::Current);
        assert_eq!(p.calls[0].arg, "b.md");
        p.on_update(&call("in_progress"), at(t0, 5));
        assert_eq!(p.calls[0].status, Status::Current);
        p.on_update(&call("failed"), at(t0, 50));
        assert_eq!(p.calls[0].status, Status::Failed);
        assert_eq!(p.calls[0].ended, Some(at(t0, 50)));
        // A later update never moves the end.
        p.on_update(&call("failed"), at(t0, 90));
        assert_eq!(p.calls[0].ended, Some(at(t0, 50)));
        // Entries: pending -> in_progress -> completed, and an entry seen done at once starts where the last ended.
        let entries = |s: [&str; 2]| json!({"sessionUpdate": "plan", "entries": [{"content": "A", "status": s[0]}, {"content": "B", "status": s[1]}]});
        p.on_update(&entries(["pending", "pending"]), at(t0, 100));
        assert!(p.entries.iter().all(|e| e.status == Status::Upcoming && e.started.is_none()));
        p.on_update(&entries(["in_progress", "pending"]), at(t0, 200));
        assert_eq!(p.entries[0].started, Some(at(t0, 200)));
        p.on_update(&entries(["completed", "pending"]), at(t0, 700));
        p.on_update(&entries(["completed", "completed"]), at(t0, 900));
        assert_eq!((p.entries[0].started, p.entries[0].ended), (Some(at(t0, 200)), Some(at(t0, 700))));
        assert_eq!((p.entries[1].started, p.entries[1].ended), (Some(at(t0, 700)), Some(at(t0, 900))));
    }

    #[test]
    fn a_permission_ask_notches_its_cell_until_answered() {
        let t0 = Instant::now();
        let mut p = tracking(t0);
        p.on_update(&json!({"sessionUpdate": "tool_call", "toolCallId": "a", "kind": "read", "status": "completed"}), t0);
        // The ask names a call not seen yet: it joins the turn with the notch.
        p.on_permission(&json!({"toolCallId": "w", "kind": "edit", "title": "write notes.md", "locations": [{"path": "/home/u/notes/a.md"}]}), at(t0, 10));
        let cells = p.cells();
        assert_eq!(cells.len(), 2);
        assert!(cells[1].needs && !cells[0].needs);
        assert_eq!(Plan::current(&cells), Some(1));
        p.answered("w");
        assert!(!p.cells()[1].needs);
        // Finished calls lose the notch too.
        p.on_permission(&json!({"toolCallId": "a"}), at(t0, 20));
        p.on_update(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "completed"}), at(t0, 30));
        assert!(!p.cells()[0].needs);
    }

    #[test]
    fn background_turns_and_todo_bookkeeping_never_show_the_strip() {
        let t0 = Instant::now();
        let mut p = Plan::default();
        p.begin(None, t0);
        for id in ["a", "b", "c"] {
            assert!(!p.on_update(&json!({"sessionUpdate": "tool_call", "toolCallId": id, "kind": "read"}), t0));
        }
        assert!(!p.shows());
        let mut p = tracking(t0);
        p.on_update(&json!({"sessionUpdate": "tool_call", "toolCallId": "t", "title": "todowrite", "kind": "other"}), t0);
        p.on_update(&json!({"sessionUpdate": "tool_call", "toolCallId": "r", "kind": "read"}), t0);
        assert!(!p.shows(), "the todo list is not a step");
        assert_eq!(p.cells().len(), 1);
    }

    #[test]
    fn the_strip_folds_into_a_receipt() {
        let t0 = Instant::now();
        let mut p = tracking(t0);
        assert_eq!(p.finish(true, at(t0, 10)), None, "no strip, no receipt");
        let mut p = tracking(t0);
        for id in ["a", "b", "c"] {
            p.on_update(&json!({"sessionUpdate": "tool_call", "toolCallId": id, "kind": "execute"}), t0);
        }
        p.on_update(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "completed"}), at(t0, 500));
        let r = p.finish(false, at(t0, 102_000)).unwrap();
        assert_eq!((r.ok, r.done, r.total), (false, 1, 3));
        assert_eq!(r.took, Duration::from_secs(102));
        assert!(!p.shows());
        assert!(p.receipt_now(at(t0, 103_000)).is_some());
        assert!(p.receipt_now(at(t0, 102_000) + RECEIPT_TTL).is_none());
        // The next turn starts clean, with the receipt still fading.
        p.begin(Some("next".into()), at(t0, 103_000));
        assert!(p.calls.is_empty() && p.receipt.is_some());
    }

    #[test]
    fn finished_cells_open_their_full_output() {
        let t0 = Instant::now();
        let mut p = tracking(t0);
        p.on_update(&json!({"sessionUpdate": "tool_call", "toolCallId": "a", "kind": "execute", "status": "completed", "rawOutput": {"output": "1\n2\n3\n4\n5"}}), t0);
        p.on_update(&json!({"sessionUpdate": "tool_call", "toolCallId": "b", "kind": "execute", "status": "in_progress"}), t0);
        assert!(!p.toggle_open(1), "a running step takes no click");
        assert!(p.toggle_open(0));
        assert_eq!(p.full_output(0).len(), 5);
        assert!(p.toggle_open(0));
        assert_eq!(p.open, None);
    }

    #[test]
    fn verbs_and_durations_read_well() {
        assert_eq!(diff_counts("a\nb", "a\nb"), (0, 0));
        assert_eq!(diff_counts("", "x\ny"), (2, 0));
        assert_eq!(describe(Kind::Fetch, &json!({"rawInput": {"url": "https://example.org/a/b"}})), "example.org");
        assert_eq!(describe(Kind::Find, &json!({"rawInput": {"pattern": "fn main"}})), "fn main");
        assert_eq!(clock(Duration::from_millis(800)), "0.8s");
        assert_eq!(clock(Duration::from_secs(42)), "42s");
        assert_eq!(clock(Duration::from_secs(102)), "1:42");
        assert_eq!(fill("{} of {}", &["1", "3"]), "1 of 3");
        let p = progress(Duration::from_secs(1000), &[]);
        assert!(p <= 0.95 && p > 0.9);
        // The strip fits its cells between the input's width and 1100 px.
        assert_eq!(strip_w(3, 1920.0), STRIP_MIN_W);
        assert_eq!(strip_w(6, 1920.0), 6.0 * (CELL_W + CELL_GAP) - CELL_GAP + 2.0 * PAD_X);
        assert_eq!(strip_w(20, 1920.0), STRIP_MAX_W);
        assert_eq!(strip_w(20, 1000.0), 880.0);
    }

    #[test]
    fn cells_that_all_fit_share_the_row() {
        // Four cells in the 640 px column fill it; more than fit keep the standard width.
        let w = cell_w(640.0, 4, 4);
        let used = 4.0 * w + 3.0 * CELL_GAP + 2.0 * PAD_X;
        assert!(used <= 640.0 && used > 636.0, "{used}");
        assert_eq!(cell_w(640.0, 9, 4), CELL_W);
        // One step alone does not stretch past twice the standard width.
        assert_eq!(cell_w(640.0, 1, 4), 2.0 * CELL_W);
    }

    #[test]
    fn the_output_area_follows_the_reply_once_the_agent_writes() {
        let t0 = Instant::now();
        let mut p = tracking(t0);
        for id in ["a", "b"] {
            p.on_update(&json!({"sessionUpdate": "tool_call", "toolCallId": id, "kind": "fetch", "status": "completed", "rawOutput": {"output": "page 1\npage 2\npage 3\npage 4"}}), t0);
        }
        // No reply yet: the latest step's output, all of it (the area follows its end).
        assert_eq!(out_of(None, None), Out::Step);
        assert_eq!(p.live_output().len(), 4);
        assert_eq!(p.tail(), vec!["page 2", "page 3", "page 4"]);
        // The agent writes: the reply takes the area, wrapped to its width; an open cell still wins.
        assert_eq!(out_of(None, Some("  ")), Out::Step);
        assert_eq!(out_of(None, Some("Here is what I found")), Out::Reply("Here is what I found".into()));
        assert_eq!(out_of(Some(1), Some("Here is what I found")), Out::Open(1));
        let lines = reply_lines(&"finding ".repeat(60), 600.0);
        assert!(lines.len() > OUT_LINES, "a long reply overflows the three lines and scrolls");
        assert!(lines.iter().all(|l| l.chars().count() as f32 * MONO_11 <= 600.0));
    }

    #[test]
    fn every_string_is_translated() {
        for k in [
            "plan_run", "plan_edit", "plan_read", "plan_find", "plan_fetch", "plan_delete", "plan_move", "plan_think", "plan_other",
            "plan_stop", "plan_stopping", "plan_output", "plan_failed", "plan_no_output", "plan_receipt_done", "plan_receipt_stopped",
        ] {
            assert!(!i18n::t(k).is_empty() && i18n::t(k) != k, "{k}");
        }
    }
}
