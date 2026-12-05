//! The engine: given the rules, a snapshot, the events that came in and the time, which rules run now.
//! Pure: it executes nothing (the shell's runtime does) and reads no clock (the caller passes `now`), so a
//! fake event stream and a fake clock test it completely.
//!
//! - Time triggers sit on a timer wheel: each enabled timed rule has its next instant; `next_wake` says
//!   when to look again. A run missed by up to its grace (CATCH_UP; an interval's own length when that is
//!   longer; a scheduled job up to JOB_CATCH_UP on the same day) still happens once; an older one is
//!   reported as missed and the next instant is set. However many instants were missed, at most one
//!   catch-up run happens: the next instant is always counted from now.
//! - Across restarts a schedule picks up from the rule's saved last run (or last look): a 09:00 rule on a
//!   machine booted at 09:10 still runs, an interval keeps its rhythm instead of starting over.
//! - The first step is the login; a change of local date is a new day.
//! - Conditions are checked when the trigger fires; a rule whose conditions do not hold is `Held`.
//! - A rule with an agent prompt runs at most once in AGENT_MIN_EVERY minutes, whatever sets it off;
//!   further firings are `Guarded`. Agent runs share a daily budget (job.rs `Budget`): a run past the
//!   cap is `Capped` (RUN NOW is counted, never refused). A job's run in its quiet hours is `Quiet`.
//! - On battery (`on_battery`, the session's power mode) a scheduled agent run that is not chat work (a job
//!   for the automation or background models, a timed rule's agent prompt) waits for AC: it is `Deferred`
//!   once, keeps its instant, and runs when the machine is plugged in, or anyway when its catch-up window
//!   is about to close (DEFER_MARGIN before). RUN NOW and event triggers are never deferred.
//! - Loop stop: a rule that ran LOOP_RUNS times within LOOP_WINDOW (a rule that feeds its own trigger) is
//!   turned off (`Stopped`). For a file_created rule only arrivals of the same file count: a hundred new
//!   PDFs are work, the same file coming back again and again is a loop.
use crate::ctx::{condition_holds, observe, trigger_matches, Event, Snapshot, Vars};
use crate::job::{Budget, JOB_CATCH_UP};
use crate::model::{Action, Rule, Trigger, AGENT_MIN_EVERY};
use crate::schedule::{next_at, next_cron, resolve, wall};
use chrono::{DateTime, Duration, NaiveDate, TimeZone};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;

/// A rule that runs this many times within LOOP_WINDOW seconds is turned off.
pub const LOOP_RUNS: usize = 10;
pub const LOOP_WINDOW: i64 = 600;
/// A timed run missed by at most this many seconds still happens.
pub const CATCH_UP: i64 = 1800;
/// A run deferred on battery still happens this long before its catch-up window closes.
pub const DEFER_MARGIN: i64 = 15 * 60;
/// A rule with an agent prompt runs at most once in this many seconds.
pub const AGENT_EVERY: i64 = AGENT_MIN_EVERY as i64 * 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Firing {
    pub id: String,
    pub name: String,
    pub actions: Vec<Action>,
    pub cause: String,
    pub vars: Vars,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Fire(Firing),
    /// The trigger fired but a condition did not hold (its index), or could not be known.
    Held { id: String, cause: String, condition: usize },
    /// Its agent prompt ran less than AGENT_EVERY ago.
    Guarded { id: String, cause: String },
    /// It ran LOOP_RUNS times within LOOP_WINDOW and is now off (the caller saves that).
    Stopped { id: String, cause: String },
    /// A timed run the machine missed by more than its grace.
    Missed { id: String, at: i64 },
    /// A scheduled job due inside its quiet hours.
    Quiet { id: String, cause: String },
    /// The day's budget of agent runs is spent.
    Capped { id: String, cause: String },
    /// On battery: waits for AC, at most until `until` (unix seconds). Reported once per instant.
    Deferred { id: String, cause: String, until: i64 },
}

impl Outcome {
    pub fn id(&self) -> &str {
        match self {
            Outcome::Fire(f) => &f.id,
            Outcome::Held { id, .. }
            | Outcome::Guarded { id, .. }
            | Outcome::Stopped { id, .. }
            | Outcome::Missed { id, .. }
            | Outcome::Quiet { id, .. }
            | Outcome::Capped { id, .. }
            | Outcome::Deferred { id, .. } => id,
        }
    }
}

#[derive(Default)]
pub struct Engine {
    pub rules: Vec<Rule>,
    home: PathBuf,
    /// Next instant (unix seconds) of each enabled timed rule.
    due: HashMap<String, i64>,
    /// Recent runs per rule, with the file that set each off (the loop stop).
    fired: HashMap<String, VecDeque<(i64, Option<PathBuf>)>>,
    /// The last run of each rule with an agent prompt.
    agent_last: HashMap<String, i64>,
    prev: Option<Snapshot>,
    day: Option<NaiveDate>,
    /// Agent runs today against the cap (the caller loads and saves it).
    pub budget: Budget,
    /// The machine runs on battery (the caller sets it before each step).
    pub on_battery: bool,
    /// Timed runs waiting for AC: rule id → the latest moment they wait until.
    deferred: HashMap<String, i64>,
}

/// The next instant of a timed trigger after `now`.
pub fn next_due<Tz: TimeZone>(t: &Trigger, now: &DateTime<Tz>) -> Option<DateTime<Tz>> {
    match t {
        Trigger::Once(at) => resolve(&now.timezone(), *at).filter(|t| t > now),
        Trigger::At { at, days } => next_at(now, *at, *days),
        Trigger::Every { minutes } => Some(now.clone() + Duration::minutes(*minutes as i64)),
        Trigger::Cron(c) => next_cron(now, c),
        _ => None,
    }
}

/// When a rule runs next, for showing (Settings, rule_list): the next instant of its schedule after
/// `now` (an interval counted on from its last run), past a job's quiet hours. None: off, not timed,
/// or a one-off that is done.
pub fn next_run<Tz: TimeZone>(r: &Rule, now: &DateTime<Tz>) -> Option<DateTime<Tz>> {
    if !r.enabled || !r.trigger.is_timed() {
        return None;
    }
    let mut t = match r.trigger {
        Trigger::Every { minutes } => {
            let step = minutes as i64 * 60;
            let n = now.timestamp();
            let next = match r.last_run.max(r.last_seen).map(|a| a as i64).filter(|a| *a <= n) {
                Some(a) => a + ((n - a) / step + 1) * step,
                None => n + step,
            };
            now.timezone().timestamp_opt(next, 0).single()?
        }
        _ => next_due(&r.trigger, now)?,
    };
    // A job's quiet hours skip runs (an hourly job's night); a day has at most 1440 minutes of them.
    for _ in 0..1500 {
        if !r.job.as_ref().is_some_and(|j| j.quiet_at(wall(&t).0)) {
            return Some(t);
        }
        t = next_due(&r.trigger, &t)?;
    }
    None
}

/// How late a timed run may still happen: CATCH_UP, or an interval's own length when that is longer (a
/// daily interval late by three hours still runs); a scheduled job JOB_CATCH_UP.
fn grace(r: &Rule) -> i64 {
    match r.trigger {
        Trigger::Every { minutes } => CATCH_UP.max(minutes as i64 * 60),
        _ if r.job.is_some() => JOB_CATCH_UP,
        _ => CATCH_UP,
    }
}

/// Whether a run due at `at` may still happen at `now`: within the grace; a job's catch-up past
/// CATCH_UP only on the day it was due (a morning brief runs at ten, not after midnight).
fn late_ok<Tz: TimeZone>(r: &Rule, at: i64, now: &DateTime<Tz>) -> bool {
    let late = now.timestamp() - at;
    if late <= CATCH_UP {
        return true;
    }
    let same_day = now.timezone().timestamp_opt(at, 0).single().is_some_and(|d| d.naive_local().date() == now.naive_local().date());
    late <= grace(r) && (r.job.is_none() || matches!(r.trigger, Trigger::Every { .. }) || same_day)
}

/// Scheduled agent work that may wait for AC: an agent prompt that does not run as chat.
fn deferrable(r: &Rule) -> bool {
    r.has_agent() && r.job.as_ref().is_none_or(|j| j.task != "chat")
}

/// Until when a run due at `at` may wait on battery: DEFER_MARGIN before the last moment it may still
/// run (`late_ok`); `at` itself when there is no room.
fn defer_until<Tz: TimeZone>(r: &Rule, at: i64, now: &DateTime<Tz>) -> i64 {
    let mut last = at + grace(r);
    if r.job.is_some() && !matches!(r.trigger, Trigger::Every { .. }) {
        // A job's catch-up past CATCH_UP holds only on the day it was due.
        let midnight = now
            .timezone()
            .timestamp_opt(at, 0)
            .single()
            .and_then(|d| d.date_naive().succ_opt())
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .and_then(|d| now.timezone().from_local_datetime(&d).earliest())
            .map(|d| d.timestamp() - 1);
        if let Some(m) = midnight {
            last = last.min(m.max(at + CATCH_UP));
        }
    }
    (last - DEFER_MARGIN).max(at)
}

/// The first instant of a rule seen for the first time (the shell started): picked up from when the
/// engine last dealt with it. An instant passed within the grace comes back as due now (one catch-up
/// run); one passed long ago comes back too, and `step` reports it missed. No anchor: after `now`.
fn first_due<Tz: TimeZone>(r: &Rule, now: &DateTime<Tz>) -> Option<i64> {
    let seen = r.last_run.max(r.last_seen).map(|a| a as i64);
    // Once: due until the engine has dealt with it (ran, missed or skipped), even if it passed.
    if let Trigger::Once(at) = &r.trigger {
        let t = resolve(&now.timezone(), *at)?.timestamp();
        return seen.map_or(true, |s| s < t).then_some(t);
    }
    let anchor = seen.and_then(|a| now.timezone().timestamp_opt(a, 0).single()).filter(|a| a < now);
    let Some(anchor) = anchor else { return next_due(&r.trigger, now).map(|t| t.timestamp()) };
    if let Trigger::Every { minutes } = r.trigger {
        return Some(anchor.timestamp() + minutes as i64 * 60);
    }
    let window = now.clone() - Duration::seconds(grace(r));
    let from = if window > anchor { window } else { anchor.clone() };
    match next_due(&r.trigger, &from) {
        Some(t) if t <= *now => Some(t.timestamp()),
        _ => next_due(&r.trigger, &anchor).filter(|t| t <= now).or_else(|| next_due(&r.trigger, now)).map(|t| t.timestamp()),
    }
}

impl Engine {
    pub fn new(home: PathBuf) -> Self {
        Engine { home, ..Default::default() }
    }

    /// Replaces the rules. A timed rule whose trigger did not change keeps its next instant (an
    /// interval does not restart because another rule was saved); a rule seen for the first time picks
    /// up from its saved state.
    pub fn set_rules<Tz: TimeZone>(&mut self, rules: Vec<Rule>, now: &DateTime<Tz>) {
        let old: HashMap<String, Trigger> = self.rules.iter().map(|r| (r.id.clone(), r.trigger.clone())).collect();
        let mut due = HashMap::new();
        for r in rules.iter().filter(|r| r.enabled && r.trigger.is_timed()) {
            let at = match old.get(&r.id) {
                Some(t) if *t == r.trigger => self.due.get(&r.id).copied().or_else(|| next_due(&r.trigger, now).map(|t| t.timestamp())),
                Some(_) => next_due(&r.trigger, now).map(|t| t.timestamp()),
                None => first_due(r, now),
            };
            if let Some(at) = at {
                due.insert(r.id.clone(), at);
            }
        }
        for r in rules.iter().filter(|r| r.has_agent() && !old.contains_key(&r.id)) {
            if let Some(t) = r.last_run {
                self.agent_last.entry(r.id.clone()).or_insert(t as i64);
            }
        }
        self.due = due;
        self.fired.retain(|id, _| rules.iter().any(|r| r.id == *id));
        self.agent_last.retain(|id, _| rules.iter().any(|r| r.id == *id));
        self.rules = rules;
    }

    /// When a timed rule is due next (unix seconds); a deferred one when its wait ends (plugging in
    /// wakes the caller anyway).
    pub fn next_wake(&self) -> Option<i64> {
        self.due.iter().map(|(id, at)| self.deferred.get(id).copied().unwrap_or(*at)).min()
    }

    /// One step: the snapshot as it is now and the events from outside (files, collections, idle).
    pub fn step<Tz: TimeZone>(&mut self, snap: Snapshot, external: Vec<Event>, now: &DateTime<Tz>) -> Vec<Outcome> {
        let mut events = Vec::new();
        let today = now.naive_local().date();
        match self.day {
            None => events.push(Event::Login),
            Some(d) if d != today => events.push(Event::NewDay),
            _ => {}
        }
        self.day = Some(today);
        if let Some(prev) = &self.prev {
            events.extend(observe(prev, &snap));
        }
        events.extend(external);
        if !self.on_battery {
            self.deferred.clear();
        }
        let mut out = Vec::new();
        for e in &events {
            for i in 0..self.rules.len() {
                let r = &self.rules[i];
                if !r.enabled {
                    continue;
                }
                if let Some(vars) = trigger_matches(&r.trigger, e, &self.home) {
                    out.push(self.attempt(i, vars, e.cause(), &snap, now, true));
                }
            }
        }
        let t = now.timestamp();
        let mut due: Vec<(String, i64)> = self.due.iter().filter(|(_, at)| **at <= t).map(|(id, at)| (id.clone(), *at)).collect();
        due.sort_by_key(|(_, at)| *at);
        for (id, at) in due {
            let Some(i) = self.rules.iter().position(|r| r.id == id) else { continue };
            if self.on_battery && deferrable(&self.rules[i]) {
                let until = defer_until(&self.rules[i], at, now);
                if t < until {
                    if self.deferred.insert(id.clone(), until).is_none() {
                        let cause = now.timezone().timestamp_opt(at, 0).single().map(|d| d.naive_local().format("%H:%M").to_string()).unwrap_or_default();
                        out.push(Outcome::Deferred { id, cause, until });
                    }
                    continue;
                }
            }
            self.deferred.remove(&id);
            match next_due(&self.rules[i].trigger, now) {
                Some(n) => self.due.insert(id.clone(), n.timestamp()),
                None => self.due.remove(&id),
            };
            if !late_ok(&self.rules[i], at, now) {
                out.push(Outcome::Missed { id, at });
                continue;
            }
            let cause = now.timezone().timestamp_opt(at, 0).single().map(|d| d.naive_local().format("%H:%M").to_string()).unwrap_or_default();
            out.push(self.attempt(i, Vars::default(), cause, &snap, now, true));
        }
        self.prev = Some(snap);
        out
    }

    /// "Run now": the actions without the trigger or the conditions (the agent pace and the loop stop
    /// still count).
    pub fn run_now<Tz: TimeZone>(&mut self, id: &str, now: &DateTime<Tz>) -> Option<Outcome> {
        let i = self.rules.iter().position(|r| r.id == id)?;
        let snap = self.prev.clone().unwrap_or_default();
        Some(self.attempt(i, Vars::default(), "run now".into(), &snap, now, false))
    }

    fn attempt<Tz: TimeZone>(&mut self, i: usize, vars: Vars, cause: String, snap: &Snapshot, now: &DateTime<Tz>, check: bool) -> Outcome {
        let r = &self.rules[i];
        if check {
            if r.job.as_ref().is_some_and(|j| j.quiet_at(wall(now).0)) {
                return Outcome::Quiet { id: r.id.clone(), cause };
            }
            if let Some(ci) = r.conditions.iter().position(|c| condition_holds(c, snap, now) != Some(true)) {
                return Outcome::Held { id: r.id.clone(), cause, condition: ci };
            }
        }
        let t = now.timestamp();
        let (id, agent) = (r.id.clone(), r.has_agent());
        if agent && self.agent_last.get(&id).is_some_and(|last| t - last < AGENT_EVERY) {
            return Outcome::Guarded { id, cause };
        }
        let today = now.naive_local().date();
        if agent && check && !self.budget.left(today) {
            return Outcome::Capped { id, cause };
        }
        let recent = self.fired.entry(id.clone()).or_default();
        while recent.front().is_some_and(|(at, _)| t - at >= LOOP_WINDOW) {
            recent.pop_front();
        }
        if recent.iter().filter(|(_, f)| vars.file.is_none() || *f == vars.file).count() >= LOOP_RUNS {
            self.rules[i].enabled = false;
            self.due.remove(&id);
            self.fired.remove(&id);
            return Outcome::Stopped { id, cause };
        }
        recent.push_back((t, vars.file.clone()));
        if agent {
            self.agent_last.insert(id.clone(), t);
            self.budget.spend(today);
        }
        let r = &self.rules[i];
        Outcome::Fire(Firing { id, name: r.name.clone(), actions: r.actions.clone(), cause, vars })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctx::WsRef;
    use crate::schedule::testzone::{at, Cet};
    use serde_json::json;
    use std::path::Path;

    fn rule(v: serde_json::Value) -> Rule {
        Rule::parse(&v, Path::new("/home/u")).unwrap_or_else(|e| panic!("{e:?}"))
    }

    fn ids(out: &[Outcome]) -> Vec<String> {
        out.iter()
            .map(|o| match o {
                Outcome::Fire(f) => format!("fire {} ({})", f.id, f.cause),
                Outcome::Held { id, condition, .. } => format!("held {id} #{condition}"),
                Outcome::Guarded { id, .. } => format!("guarded {id}"),
                Outcome::Stopped { id, .. } => format!("stopped {id}"),
                Outcome::Missed { id, .. } => format!("missed {id}"),
                Outcome::Quiet { id, .. } => format!("quiet {id}"),
                Outcome::Capped { id, .. } => format!("capped {id}"),
                Outcome::Deferred { id, .. } => format!("deferred {id}"),
            })
            .collect()
    }

    fn engine(rules: Vec<Rule>, now: &DateTime<Cet>) -> Engine {
        let mut e = Engine::new("/home/u".into());
        e.set_rules(rules, now);
        e
    }

    fn ws(id: i64, name: &str) -> Option<WsRef> {
        Some(WsRef { id, names: vec![name.into()] })
    }

    #[test]
    fn fake_event_stream() {
        let start = at(2026, 12, 4, 8, 58);
        let rules = vec![
            rule(json!({ "name": "Work mornings", "trigger": { "type": "time", "at": "09:00", "days": "weekdays" },
                         "actions": [ { "type": "workspace", "to": "work" }, { "type": "agent", "prompt": "agenda" } ] })),
            rule(json!({ "name": "Steam fun", "trigger": { "type": "app_opened", "class": "steam" }, "actions": [ { "type": "workspace", "to": "fun" } ] })),
            rule(json!({ "name": "Low battery", "trigger": { "type": "battery", "below": 20 }, "conditions": [ { "type": "charging", "on": false } ],
                         "actions": [ { "type": "setting", "key": "power_profile", "value": "power-saver" }, { "type": "notify", "text": "low" } ] })),
            rule(json!({ "name": "PDFs", "trigger": { "type": "file_created", "dir": "~/Downloads", "glob": "*.pdf" },
                         "actions": [ { "type": "move_file", "to": "~/Documents/PDF" } ] })),
            rule(json!({ "name": "Hello", "trigger": { "type": "login" }, "actions": [ { "type": "notify", "text": "hi" } ] })),
            rule(json!({ "name": "Morning", "trigger": { "type": "new_day" }, "actions": [ { "type": "notify", "text": "new day" } ] })),
            rule(json!({ "name": "Off", "enabled": false, "trigger": { "type": "login" }, "actions": [ { "type": "notify", "text": "never" } ] })),
        ];
        let mut e = engine(rules, &start);
        assert_eq!(e.next_wake(), Some(at(2026, 12, 4, 9, 0).timestamp()));
        let mut s = Snapshot { workspace: ws(1, "work"), battery: Some(40), charging: Some(false), online: Some(true), ..Default::default() };
        // First step: login.
        assert_eq!(ids(&e.step(s.clone(), vec![], &start)), vec!["fire hello (login)"]);
        // Nothing changed: nothing runs.
        assert!(e.step(s.clone(), vec![], &at(2026, 12, 4, 8, 59)).is_empty());
        // 09:00: the timed rule.
        assert_eq!(ids(&e.step(s.clone(), vec![], &at(2026, 12, 4, 9, 0))), vec!["fire work-mornings (09:00)"]);
        assert_eq!(e.due.get("work-mornings").copied(), Some(at(2026, 12, 7, 9, 0).timestamp()), "Friday: next is Monday");
        // Steam opens.
        s.running.insert("steam".into());
        let out = e.step(s.clone(), vec![], &at(2026, 12, 4, 9, 5));
        assert_eq!(ids(&out), vec!["fire steam-fun (steam opened)"]);
        let Outcome::Fire(f) = &out[0] else { unreachable!() };
        assert_eq!(f.vars.app.as_deref(), Some("steam"));
        // Battery: 25 -> 19 on battery fires once; 19 -> 18 does not; plugged in and dropping again is held.
        s.battery = Some(25);
        e.step(s.clone(), vec![], &at(2026, 12, 4, 10, 0));
        s.battery = Some(19);
        assert_eq!(ids(&e.step(s.clone(), vec![], &at(2026, 12, 4, 10, 1))), vec!["fire low-battery (battery 19%)"]);
        s.battery = Some(18);
        assert!(e.step(s.clone(), vec![], &at(2026, 12, 4, 10, 2)).is_empty());
        s.battery = Some(30);
        s.charging = Some(true);
        e.step(s.clone(), vec![], &at(2026, 12, 4, 10, 3));
        s.battery = Some(15);
        assert_eq!(ids(&e.step(s.clone(), vec![], &at(2026, 12, 4, 10, 4))), vec!["held low-battery #0"]);
        // A PDF lands; a text file does not match.
        let out = e.step(
            s.clone(),
            vec![Event::FileCreated("/home/u/Downloads/a.pdf".into()), Event::FileCreated("/home/u/Downloads/b.txt".into())],
            &at(2026, 12, 4, 11, 0),
        );
        assert_eq!(ids(&out), vec!["fire pdfs (a.pdf arrived)"]);
        // Midnight: a new day.
        assert_eq!(ids(&e.step(s.clone(), vec![], &at(2026, 12, 5, 0, 0))), vec!["fire morning (new day)"]);
    }

    #[test]
    fn loop_stop() {
        let t0 = at(2026, 12, 4, 12, 0);
        let mut e = engine(
            vec![
                rule(json!({ "name": "PDFs", "trigger": { "type": "file_created", "dir": "~/Downloads" }, "actions": [ { "type": "notify", "text": "x" } ] })),
                rule(json!({ "name": "Flap", "trigger": { "type": "charging", "on": true }, "actions": [ { "type": "notify", "text": "x" } ] })),
            ],
            &t0,
        );
        e.step(Snapshot::default(), vec![], &t0);
        let file = |n: &str| vec![Event::FileCreated(format!("/home/u/Downloads/{n}").into())];
        // Many different files: work, not a loop.
        for i in 0..30 {
            let out = ids(&e.step(Snapshot::default(), file(&format!("f{i}.pdf")), &(t0.clone() + Duration::seconds(i))));
            assert_eq!(out.len(), 1);
            assert!(out[0].starts_with("fire"), "{out:?}");
        }
        // The same file coming back: the tenth return stops the rule, and it stays off.
        let mut got = Vec::new();
        for i in 0..12 {
            got.extend(ids(&e.step(Snapshot::default(), file("same.pdf"), &(t0.clone() + Duration::seconds(40 + i)))));
        }
        assert_eq!(got.iter().filter(|g| g.starts_with("fire")).count(), LOOP_RUNS);
        assert_eq!(got[LOOP_RUNS], "stopped pdfs");
        assert_eq!(got.len(), LOOP_RUNS + 1, "an off rule does not fire again");
        assert!(!e.rules.iter().find(|r| r.id == "pdfs").unwrap().enabled);
        // A flapping charger: ten runs in ten minutes, then off.
        let mut got = Vec::new();
        for i in 0..24 {
            let s = Snapshot { charging: Some(i % 2 == 0), ..Default::default() };
            got.extend(ids(&e.step(s, vec![], &(t0.clone() + Duration::seconds(100 + i * 20)))));
        }
        assert_eq!(got.iter().filter(|g| g.starts_with("fire flap")).count(), LOOP_RUNS);
        assert_eq!(got.last().map(String::as_str), Some("stopped flap"));
        assert!(e.run_now("nope", &t0).is_none());
    }

    #[test]
    fn spread_out_runs_never_stop() {
        let t0 = at(2026, 12, 4, 12, 0);
        let mut e = engine(vec![rule(json!({ "name": "Note", "trigger": { "type": "idle" }, "actions": [ { "type": "notify", "text": "x" } ] }))], &t0);
        e.step(Snapshot::default(), vec![], &t0);
        for i in 0..40 {
            let out = ids(&e.step(Snapshot::default(), vec![Event::Idle], &(t0.clone() + Duration::seconds(i * 70))));
            assert_eq!(out, vec!["fire note (idle)"], "run {i}");
        }
    }

    #[test]
    fn agent_prompts_run_at_most_every_half_hour_for_any_trigger() {
        let t0 = at(2026, 12, 4, 12, 0);
        let notes = rule(json!({ "name": "Notes", "trigger": { "type": "collection_changed", "name": "notes" }, "actions": [ { "type": "agent", "prompt": "Show the newest note" } ] }));
        let mut e = engine(vec![notes.clone()], &t0);
        e.step(Snapshot::default(), vec![], &t0);
        let changed = || vec![Event::CollectionChanged("notes".into())];
        assert_eq!(ids(&e.step(Snapshot::default(), changed(), &t0)), vec!["fire notes (collection notes changed)"]);
        // The agent's turn writes notes 30 s later, and again: skipped, not run.
        assert_eq!(ids(&e.step(Snapshot::default(), changed(), &(t0.clone() + Duration::seconds(30)))), vec!["guarded notes"]);
        assert!(matches!(e.run_now("notes", &(t0.clone() + Duration::minutes(10))), Some(Outcome::Guarded { .. })));
        assert_eq!(ids(&e.step(Snapshot::default(), changed(), &(t0.clone() + Duration::minutes(31)))), vec!["fire notes (collection notes changed)"]);
        // A restart remembers: the saved last run holds the next one back.
        let mut saved = notes;
        saved.last_run = Some((t0.clone() + Duration::minutes(31)).timestamp() as u64);
        let mut e = engine(vec![saved], &(t0.clone() + Duration::minutes(40)));
        e.step(Snapshot::default(), vec![], &(t0.clone() + Duration::minutes(40)));
        assert_eq!(ids(&e.step(Snapshot::default(), changed(), &(t0.clone() + Duration::minutes(41)))), vec!["guarded notes"]);
    }

    #[test]
    fn restarts_pick_up_from_the_saved_state() {
        let ran = |r: &mut Rule, t: DateTime<Cet>| r.last_run = Some(t.timestamp() as u64);
        let mut nine = rule(json!({ "name": "Nine", "trigger": { "type": "time", "at": "09:00" }, "actions": [ { "type": "notify", "text": "x" } ] }));
        ran(&mut nine, at(2026, 12, 3, 9, 0));
        // Booted at 09:10: the 09:00 run still happens, once.
        let boot = at(2026, 12, 4, 9, 10);
        let mut e = engine(vec![nine.clone()], &boot);
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &boot)), vec!["fire nine (09:00)"]);
        assert!(e.step(Snapshot::default(), vec![], &at(2026, 12, 4, 9, 11)).is_empty());
        assert_eq!(e.due.get("nine").copied(), Some(at(2026, 12, 5, 9, 0).timestamp()));
        // Booted at 12:00: reported missed (once), then tomorrow.
        let mut e = engine(vec![nine.clone()], &at(2026, 12, 4, 12, 0));
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 4, 12, 0))), vec!["missed nine"]);
        assert_eq!(e.due.get("nine").copied(), Some(at(2026, 12, 5, 9, 0).timestamp()));
        // Ran today already: a restart does not run it again.
        ran(&mut nine, at(2026, 12, 4, 9, 0));
        let mut e = engine(vec![nine.clone()], &boot);
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &boot)), Vec::<String>::new());
        // A daily interval keeps its rhythm: due at 08:00 from yesterday's run, booted at 10:00, runs once.
        let mut daily = rule(json!({ "name": "Daily", "trigger": { "type": "every", "minutes": 1440 }, "actions": [ { "type": "notify", "text": "x" } ] }));
        ran(&mut daily, at(2026, 12, 3, 8, 0));
        let mut e = engine(vec![daily.clone()], &at(2026, 12, 4, 10, 0));
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 4, 10, 0))), vec!["fire daily (08:00)"]);
        assert_eq!(e.due.get("daily").copied(), Some(at(2026, 12, 5, 10, 0).timestamp()));
        // Not due yet after a restart: it waits for its time instead of starting over.
        ran(&mut daily, at(2026, 12, 4, 8, 0));
        let e = engine(vec![daily], &at(2026, 12, 4, 10, 0));
        assert_eq!(e.due.get("daily").copied(), Some(at(2026, 12, 5, 8, 0).timestamp()));
        // A held run counts as seen: no second look at the same 09:00.
        let mut held = nine.clone();
        held.last_run = None;
        held.last_seen = Some(at(2026, 12, 4, 9, 0).timestamp() as u64);
        let mut e = engine(vec![held], &boot);
        assert!(e.step(Snapshot::default(), vec![], &boot).is_empty());
    }

    #[test]
    fn intervals_catch_up_and_kept_schedules() {
        let t0 = at(2026, 12, 4, 21, 0);
        let every = rule(json!({ "name": "Tick", "trigger": { "type": "every", "minutes": 15 }, "actions": [ { "type": "notify", "text": "x" } ] }));
        let evening = rule(json!({ "name": "Evening", "trigger": { "type": "time", "at": "22:00" }, "actions": [ { "type": "agent", "prompt": "Summarise my day" } ] }));
        let mut e = engine(vec![every.clone(), evening.clone()], &t0);
        e.step(Snapshot::default(), vec![], &t0);
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 4, 21, 15))), vec!["fire tick (21:15)"]);
        // Saving the rules again does not restart the interval.
        e.set_rules(vec![every, evening], &at(2026, 12, 4, 21, 20));
        assert_eq!(e.due.get("tick").copied(), Some(at(2026, 12, 4, 21, 30).timestamp()));
        // Asleep from 21:20 until 22:20: the evening rule (20 min late) runs; the interval missed 21:30 by
        // 50 min and is skipped, then continues.
        let out = ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 4, 22, 20)));
        assert_eq!(out, vec!["missed tick", "fire evening (22:00)"]);
        assert_eq!(e.due.get("tick").copied(), Some(at(2026, 12, 4, 22, 35).timestamp()));
        assert_eq!(e.due.get("evening").copied(), Some(at(2026, 12, 5, 22, 0).timestamp()));
        // A disabled rule leaves the wheel.
        let mut off = rule(json!({ "name": "Evening", "trigger": { "type": "time", "at": "22:00" }, "actions": [ { "type": "notify", "text": "x" } ] }));
        off.enabled = false;
        e.set_rules(vec![off], &at(2026, 12, 4, 22, 30));
        assert_eq!(e.next_wake(), None);
    }

    fn job(trigger: serde_json::Value, extra: serde_json::Value) -> Rule {
        let mut v = json!({ "name": "Brief", "trigger": trigger, "actions": [ { "type": "agent", "prompt": "Brief me" } ], "job": {} });
        if let Some(m) = extra.as_object() {
            for (k, x) in m {
                v["job"][k] = x.clone();
            }
        }
        rule(v)
    }

    #[test]
    fn jobs_catch_up_once_on_the_same_day() {
        let brief = || job(json!({ "type": "time", "at": "08:30", "days": "weekdays" }), json!({}));
        let ran = |t: DateTime<Cet>| {
            let mut r = brief();
            r.last_run = Some(t.timestamp() as u64);
            r
        };
        // Thursday's brief ran; the machine was off until Friday 10:45: Friday's brief runs once, late.
        let boot = at(2026, 12, 4, 10, 45);
        let mut e = engine(vec![ran(at(2026, 12, 3, 8, 30))], &boot);
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &boot)), vec!["fire brief (08:30)"]);
        assert!(e.step(Snapshot::default(), vec![], &at(2026, 12, 4, 10, 46)).is_empty(), "once");
        assert_eq!(e.due.get("brief").copied(), Some(at(2026, 12, 7, 8, 30).timestamp()));
        // Off for three weekdays (Mon-Wed), booted Wednesday 09:00: one run, not three.
        let boot = at(2026, 12, 9, 9, 0);
        let mut e = engine(vec![ran(at(2026, 12, 4, 8, 30))], &boot);
        let out = ids(&e.step(Snapshot::default(), vec![], &boot));
        assert_eq!(out, vec!["fire brief (08:30)"]);
        // Booted after the job's grace (more than 6 h late): missed, once, then the next weekday.
        let boot = at(2026, 12, 4, 15, 0);
        let mut e = engine(vec![ran(at(2026, 12, 3, 8, 30))], &boot);
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &boot)), vec!["missed brief"]);
        assert_eq!(e.due.get("brief").copied(), Some(at(2026, 12, 7, 8, 30).timestamp()));
        // Asleep across midnight: an evening job does not run the next morning.
        let late = job(json!({ "type": "time", "at": "23:00" }), json!({}));
        let t0 = at(2026, 12, 4, 22, 0);
        let mut e = engine(vec![late], &t0);
        e.step(Snapshot::default(), vec![], &t0);
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 5, 2, 0))), vec!["missed brief"]);
        // A plain rule keeps the short grace: 40 minutes late is missed.
        let mut nine = rule(json!({ "name": "Nine", "trigger": { "type": "time", "at": "09:00" }, "actions": [ { "type": "notify", "text": "x" } ] }));
        nine.last_run = Some(at(2026, 12, 3, 9, 0).timestamp() as u64);
        let mut e = engine(vec![nine], &at(2026, 12, 4, 9, 40));
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 4, 9, 40))), vec!["missed nine"]);
    }

    #[test]
    fn on_battery_scheduled_agent_work_waits_for_power() {
        let s = || Snapshot::default();
        let brief = || job(json!({ "type": "time", "at": "08:30" }), json!({ "task": "background" }));
        let t0 = at(2026, 12, 4, 8, 0);
        let mut e = engine(vec![brief()], &t0);
        e.step(s(), vec![], &t0);
        e.on_battery = true;
        assert_eq!(ids(&e.step(s(), vec![], &at(2026, 12, 4, 8, 30))), vec!["deferred brief"]);
        assert!(e.step(s(), vec![], &at(2026, 12, 4, 8, 40)).is_empty(), "reported once, still waiting");
        // The wait ends 15 minutes before the 6 h catch-up closes.
        assert_eq!(e.next_wake(), Some(at(2026, 12, 4, 14, 15).timestamp()));
        e.on_battery = false;
        assert_eq!(ids(&e.step(s(), vec![], &at(2026, 12, 4, 9, 10))), vec!["fire brief (08:30)"], "plugged in: it runs");
        assert_eq!(e.next_wake(), Some(at(2026, 12, 5, 8, 30).timestamp()), "then the next day as usual");
        // On battery all day: it runs anyway before its window closes.
        let mut e = engine(vec![brief()], &t0);
        e.step(s(), vec![], &t0);
        e.on_battery = true;
        e.step(s(), vec![], &at(2026, 12, 4, 8, 30));
        assert!(e.step(s(), vec![], &at(2026, 12, 4, 14, 14)).is_empty());
        assert_eq!(ids(&e.step(s(), vec![], &at(2026, 12, 4, 14, 15))), vec!["fire brief (08:30)"]);
        // An evening job's window closes at midnight: it waits until 23:44:59 at most.
        let late = job(json!({ "type": "time", "at": "23:00" }), json!({}));
        let t0 = at(2026, 12, 4, 22, 0);
        let mut e = engine(vec![late], &t0);
        e.step(s(), vec![], &t0);
        e.on_battery = true;
        assert_eq!(ids(&e.step(s(), vec![], &at(2026, 12, 4, 23, 0))), vec!["deferred brief"]);
        assert_eq!(e.next_wake(), Some(at(2026, 12, 4, 23, 45).timestamp() - 1));
        // Chat jobs and rules without an agent are never deferred.
        let chat = job(json!({ "type": "time", "at": "08:30" }), json!({ "task": "chat" }));
        let mut e = engine(vec![chat], &t0);
        e.on_battery = true;
        assert_eq!(ids(&e.step(s(), vec![], &at(2026, 12, 5, 8, 30))), vec!["fire brief (08:30)"]);
        let plain = rule(json!({ "name": "Nine", "trigger": { "type": "time", "at": "09:00" }, "actions": [ { "type": "notify", "text": "x" } ] }));
        let t1 = at(2026, 12, 4, 8, 0);
        let mut e = engine(vec![plain], &t1);
        e.on_battery = true;
        e.step(s(), vec![], &t1);
        assert_eq!(ids(&e.step(s(), vec![], &at(2026, 12, 4, 9, 0))), vec!["fire nine (09:00)"]);
    }

    #[test]
    fn once_jobs_run_once_even_when_late() {
        let once = job(json!({ "type": "once", "at": "2026-12-05 09:00" }), json!({}));
        let t0 = at(2026, 12, 4, 12, 0);
        let mut e = engine(vec![once.clone()], &t0);
        e.step(Snapshot::default(), vec![], &t0);
        assert_eq!(e.next_wake(), Some(at(2026, 12, 5, 9, 0).timestamp()));
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 5, 9, 0))), vec!["fire brief (09:00)"]);
        assert_eq!(e.next_wake(), None, "done");
        // Off at 09:00, booted at 11:00 the same day: it still runs; with it seen, never again.
        let boot = at(2026, 12, 5, 11, 0);
        let mut e = engine(vec![once.clone()], &boot);
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &boot)), vec!["fire brief (09:00)"]);
        let mut seen = once;
        seen.last_seen = Some(at(2026, 12, 5, 11, 0).timestamp() as u64);
        let e = engine(vec![seen.clone()], &at(2026, 12, 5, 12, 0));
        assert_eq!(e.next_wake(), None);
        assert!(next_run(&seen, &at(2026, 12, 5, 12, 0)).is_none());
    }

    #[test]
    fn quiet_hours_and_the_daily_cap() {
        let t0 = at(2026, 12, 4, 6, 0);
        let hourly = job(json!({ "type": "every", "minutes": 60 }), json!({ "quiet": { "from": "22:00", "to": "07:00" } }));
        let mut e = engine(vec![hourly.clone()], &t0);
        e.step(Snapshot::default(), vec![], &t0);
        // 07:00 is outside the quiet hours; 06:30 would not be.
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 4, 7, 0))), vec!["fire brief (07:00)"]);
        let mut e = engine(vec![hourly.clone()], &at(2026, 12, 4, 21, 30));
        e.step(Snapshot::default(), vec![], &at(2026, 12, 4, 21, 30));
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 4, 22, 30))), vec!["quiet brief"]);
        // next_run skips the night: from 22:30, the first hour outside it.
        let mut r = hourly.clone();
        r.last_run = Some(at(2026, 12, 4, 21, 0).timestamp() as u64);
        assert_eq!(next_run(&r, &at(2026, 12, 4, 21, 30)).map(|t| t.naive_local().format("%d %H:%M").to_string()).as_deref(), Some("05 07:00"));
        // The cap: two agent runs a day; the third is capped; RUN NOW is counted but never refused; the
        // next day starts over.
        let a = job(json!({ "type": "every", "minutes": 30 }), json!({}));
        let t0 = at(2026, 12, 4, 9, 0);
        let mut e = engine(vec![a], &t0);
        e.budget.cap = 2;
        e.step(Snapshot::default(), vec![], &t0);
        let mut got = Vec::new();
        for m in [30, 60, 90] {
            got.extend(ids(&e.step(Snapshot::default(), vec![], &(t0.clone() + Duration::minutes(m)))));
        }
        assert_eq!(got, vec!["fire brief (09:30)", "fire brief (10:00)", "capped brief"]);
        assert!(matches!(e.run_now("brief", &(t0.clone() + Duration::minutes(125))), Some(Outcome::Fire(_))));
        assert_eq!(e.budget.used_on(t0.naive_local().date()), 3);
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 5, 9, 0))), vec!["missed brief"], "asleep overnight");
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 5, 9, 30))), vec!["fire brief (09:30)"]);
        // Plain rules without an agent are never capped.
        let mut e = engine(vec![rule(json!({ "name": "Tick", "trigger": { "type": "every", "minutes": 1 }, "actions": [ { "type": "notify", "text": "x" } ] }))], &t0);
        e.budget.cap = 0;
        e.step(Snapshot::default(), vec![], &t0);
        assert_eq!(ids(&e.step(Snapshot::default(), vec![], &(t0.clone() + Duration::minutes(1)))), vec!["fire tick (09:01)"]);
    }

    #[test]
    fn next_runs_for_display_are_local_and_dst_safe() {
        // Weekdays 08:30 across the spring change (Sunday 29 March 2026): Monday 08:30 local.
        let brief = job(json!({ "type": "time", "at": "08:30", "days": "weekdays" }), json!({}));
        let n = next_run(&brief, &at(2026, 3, 27, 9, 0)).unwrap();
        assert_eq!(n.naive_local().format("%a %d %H:%M").to_string(), "Mon 30 08:30");
        assert_eq!(n.offset().local_minus_utc(), 7200, "summer time");
        // Every 2 hours from a run at 00:00 on the night of the change: 04:00 local is three hours later.
        let mut two = job(json!({ "type": "every", "minutes": 120 }), json!({}));
        two.last_run = Some(at(2026, 3, 29, 0, 0).timestamp() as u64);
        let n = next_run(&two, &at(2026, 3, 29, 1, 0)).unwrap();
        assert_eq!(n.naive_local().format("%H:%M").to_string(), "03:00", "two real hours, the clock jumped");
        let mut off = brief;
        off.enabled = false;
        assert!(next_run(&off, &at(2026, 3, 27, 9, 0)).is_none());
    }

    #[test]
    fn workspace_and_conditions() {
        let t0 = at(2026, 12, 4, 10, 0);
        let r = rule(json!({ "name": "Fun focus", "trigger": { "type": "workspace_switched", "workspace": "fun" },
                             "conditions": [ { "type": "time_window", "from": "09:00", "to": "17:00", "days": "weekdays" } ],
                             "actions": [ { "type": "setting", "key": "dnd", "value": "on" } ] }));
        let mut e = engine(vec![r], &t0);
        e.step(Snapshot { workspace: ws(1, "work"), ..Default::default() }, vec![], &t0);
        assert_eq!(ids(&e.step(Snapshot { workspace: ws(3, "fun"), ..Default::default() }, vec![], &at(2026, 12, 4, 10, 1))), vec!["fire fun-focus (workspace fun)"]);
        e.step(Snapshot { workspace: ws(1, "work"), ..Default::default() }, vec![], &at(2026, 12, 4, 18, 0));
        assert_eq!(ids(&e.step(Snapshot { workspace: ws(3, "fun"), ..Default::default() }, vec![], &at(2026, 12, 4, 18, 1))), vec!["held fun-focus #0"]);
    }
}
