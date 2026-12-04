//! The engine: given the rules, a snapshot, the events that came in and the time, which rules run now.
//! Pure: it executes nothing (the shell's runtime does) and reads no clock (the caller passes `now`), so a
//! fake event stream and a fake clock test it completely.
//!
//! - Time triggers sit on a timer wheel: each enabled timed rule has its next instant; `next_wake` says
//!   when to look again. A run missed by up to CATCH_UP (the machine slept through 09:00) still happens
//!   on waking; an older one is skipped and the next instant is set.
//! - The first step is the login; a change of local date is a new day.
//! - Conditions are checked when the trigger fires; a rule whose conditions do not hold is `Held`.
//! - Loop guard: a rule runs at most GUARD_PER_MIN times in any 60 seconds (a rule that moves files into
//!   the folder it watches, a flapping battery reading); further firings are `Guarded`.
use crate::ctx::{condition_holds, observe, trigger_matches, Event, Snapshot, Vars};
use crate::model::{Action, Rule, Trigger};
use crate::schedule::{next_at, next_cron};
use chrono::{DateTime, Duration, NaiveDate, TimeZone};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;

pub const GUARD_PER_MIN: usize = 3;
/// A timed run missed by at most this many seconds still happens.
pub const CATCH_UP: i64 = 1800;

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
    /// The loop guard stopped it.
    Guarded { id: String, cause: String },
    /// A timed run the machine missed by more than CATCH_UP.
    Missed { id: String, at: i64 },
}

impl Outcome {
    pub fn id(&self) -> &str {
        match self {
            Outcome::Fire(f) => &f.id,
            Outcome::Held { id, .. } | Outcome::Guarded { id, .. } | Outcome::Missed { id, .. } => id,
        }
    }
}

#[derive(Default)]
pub struct Engine {
    pub rules: Vec<Rule>,
    home: PathBuf,
    /// Next instant (unix seconds) of each enabled timed rule.
    due: HashMap<String, i64>,
    /// Recent run times per rule (the loop guard).
    fired: HashMap<String, VecDeque<i64>>,
    prev: Option<Snapshot>,
    day: Option<NaiveDate>,
}

/// The next instant of a timed trigger after `now`.
pub fn next_due<Tz: TimeZone>(t: &Trigger, now: &DateTime<Tz>) -> Option<DateTime<Tz>> {
    match t {
        Trigger::At { at, days } => next_at(now, *at, *days),
        Trigger::Every { minutes } => Some(now.clone() + Duration::minutes(*minutes as i64)),
        Trigger::Cron(c) => next_cron(now, c),
        _ => None,
    }
}

impl Engine {
    pub fn new(home: PathBuf) -> Self {
        Engine { home, ..Default::default() }
    }

    /// Replaces the rules. A timed rule whose trigger did not change keeps its next instant (an
    /// interval does not restart because another rule was saved).
    pub fn set_rules<Tz: TimeZone>(&mut self, rules: Vec<Rule>, now: &DateTime<Tz>) {
        let old: HashMap<String, Trigger> = self.rules.iter().map(|r| (r.id.clone(), r.trigger.clone())).collect();
        let mut due = HashMap::new();
        for r in rules.iter().filter(|r| r.enabled && r.trigger.is_timed()) {
            let kept = (old.get(&r.id) == Some(&r.trigger)).then(|| self.due.get(&r.id).copied()).flatten();
            if let Some(at) = kept.or_else(|| next_due(&r.trigger, now).map(|t| t.timestamp())) {
                due.insert(r.id.clone(), at);
            }
        }
        self.due = due;
        self.fired.retain(|id, _| rules.iter().any(|r| r.id == *id));
        self.rules = rules;
    }

    /// When a timed rule is due next (unix seconds).
    pub fn next_wake(&self) -> Option<i64> {
        self.due.values().copied().min()
    }

    pub fn due_of(&self, id: &str) -> Option<i64> {
        self.due.get(id).copied()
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
            match next_due(&self.rules[i].trigger, now) {
                Some(n) => self.due.insert(id.clone(), n.timestamp()),
                None => self.due.remove(&id),
            };
            if t - at > CATCH_UP {
                out.push(Outcome::Missed { id, at });
                continue;
            }
            let cause = now.timezone().timestamp_opt(at, 0).single().map(|d| d.naive_local().format("%H:%M").to_string()).unwrap_or_default();
            out.push(self.attempt(i, Vars::default(), cause, &snap, now, true));
        }
        self.prev = Some(snap);
        out
    }

    /// "Run now": the actions without the trigger or the conditions (the loop guard still counts).
    pub fn run_now<Tz: TimeZone>(&mut self, id: &str, now: &DateTime<Tz>) -> Option<Outcome> {
        let i = self.rules.iter().position(|r| r.id == id)?;
        let snap = self.prev.clone().unwrap_or_default();
        Some(self.attempt(i, Vars::default(), "run now".into(), &snap, now, false))
    }

    fn attempt<Tz: TimeZone>(&mut self, i: usize, vars: Vars, cause: String, snap: &Snapshot, now: &DateTime<Tz>, check: bool) -> Outcome {
        let r = &self.rules[i];
        if check {
            if let Some(ci) = r.conditions.iter().position(|c| condition_holds(c, snap, now) != Some(true)) {
                return Outcome::Held { id: r.id.clone(), cause, condition: ci };
            }
        }
        let t = now.timestamp();
        let recent = self.fired.entry(r.id.clone()).or_default();
        while recent.front().map_or(false, |at| t - at >= 60) {
            recent.pop_front();
        }
        if recent.len() >= GUARD_PER_MIN {
            return Outcome::Guarded { id: r.id.clone(), cause };
        }
        recent.push_back(t);
        Outcome::Fire(Firing { id: r.id.clone(), name: r.name.clone(), actions: r.actions.clone(), cause, vars })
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
                Outcome::Missed { id, .. } => format!("missed {id}"),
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
        assert_eq!(e.due_of("work-mornings"), Some(at(2026, 12, 7, 9, 0).timestamp()), "Friday: next is Monday");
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
    fn loop_guard() {
        let t0 = at(2026, 12, 4, 12, 0);
        let mut e = engine(vec![rule(json!({ "name": "PDFs", "trigger": { "type": "file_created", "dir": "~/Downloads" }, "actions": [ { "type": "notify", "text": "x" } ] }))], &t0);
        e.step(Snapshot::default(), vec![], &t0);
        let file = |n: &str| vec![Event::FileCreated(format!("/home/u/Downloads/{n}").into())];
        let mut got = Vec::new();
        for (i, n) in ["a", "b", "c", "d", "e"].iter().enumerate() {
            got.extend(ids(&e.step(Snapshot::default(), file(n), &(t0.clone() + Duration::seconds(i as i64 * 5)))));
        }
        assert_eq!(got.iter().filter(|g| g.starts_with("fire")).count(), GUARD_PER_MIN);
        assert_eq!(got.iter().filter(|g| g.starts_with("guarded")).count(), 2);
        // A minute after the first run, it may run again.
        assert!(ids(&e.step(Snapshot::default(), file("f"), &(t0.clone() + Duration::seconds(61))))[0].starts_with("fire"));
        // Run now counts too: at +75 only the run at +61 is recent.
        let later = t0.clone() + Duration::seconds(75);
        assert!(matches!(e.run_now("pdfs", &later), Some(Outcome::Fire(_))));
        assert!(matches!(e.run_now("pdfs", &later), Some(Outcome::Fire(_))));
        assert!(matches!(e.run_now("pdfs", &later), Some(Outcome::Guarded { .. })));
        assert!(e.run_now("nope", &later).is_none());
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
        assert_eq!(e.due_of("tick"), Some(at(2026, 12, 4, 21, 30).timestamp()));
        // Asleep from 21:20 until 22:20: the evening rule (20 min late) runs; the interval missed 21:30 by
        // 50 min and is skipped, then continues.
        let out = ids(&e.step(Snapshot::default(), vec![], &at(2026, 12, 4, 22, 20)));
        assert_eq!(out, vec!["missed tick", "fire evening (22:00)"]);
        assert_eq!(e.due_of("tick"), Some(at(2026, 12, 4, 22, 35).timestamp()));
        assert_eq!(e.due_of("evening"), Some(at(2026, 12, 5, 22, 0).timestamp()));
        // A disabled rule leaves the wheel.
        let mut off = rule(json!({ "name": "Evening", "trigger": { "type": "time", "at": "22:00" }, "actions": [ { "type": "notify", "text": "x" } ] }));
        off.enabled = false;
        e.set_rules(vec![off], &at(2026, 12, 4, 22, 30));
        assert_eq!(e.next_wake(), None);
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
