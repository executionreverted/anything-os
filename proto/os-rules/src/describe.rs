//! Rules in plain words (Settings > Automations, en/tr) and the dry run (`rule_test`): when it would
//! trigger next, whether its conditions hold now, and what each action would do.
use crate::ctx::{condition_holds, Snapshot};
use crate::engine::next_due;
use crate::model::{expand, Action, Condition, Rule, Trigger};
use crate::schedule::{Days, DAY_NAMES};
use chrono::{DateTime, TimeZone};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lang {
    En,
    Tr,
}

/// The phrase table, English and Turkish. `{}` slots are filled in order.
fn t(key: &str, lang: Lang) -> &'static str {
    let (en, tr) = match key {
        "daily" => ("Every day", "Her gün"),
        "weekdays" => ("Weekdays", "Hafta içi"),
        "weekends" => ("Weekends", "Hafta sonu"),
        "at" => ("{} at {}", "{}, saat {}"),
        "every" => ("Every {} min", "{} dakikada bir"),
        "cron" => ("On the schedule {}", "Zamanlama: {}"),
        "app_opened" => ("When {} opens", "{} açılınca"),
        "app_closed" => ("When {} closes", "{} kapanınca"),
        "ws_to" => ("When you switch to the {} workspace", "{} çalışma alanına geçince"),
        "ws_any" => ("When you switch workspaces", "Çalışma alanı değişince"),
        "file" => ("When a file ({}) lands in {}", "{} klasörüne dosya ({}) gelince"),
        "collection" => ("When the {} collection changes", "{} koleksiyonu değişince"),
        "battery_below" => ("When the battery drops below {}%", "Pil %{} altına düşünce"),
        "battery_above" => ("When the battery reaches {}%", "Pil %{} olunca"),
        "plugged" => ("When plugged in", "Şarja takılınca"),
        "unplugged" => ("When unplugged", "Şarjdan çıkınca"),
        "online" => ("When the network comes up", "İnternet gelince"),
        "offline" => ("When the network goes down", "İnternet gidince"),
        "idle" => ("When the computer goes idle", "Bilgisayar boşta kalınca"),
        "resume" => ("When you come back", "Geri dönünce"),
        "login" => ("When you log in", "Oturum açılınca"),
        "new_day" => ("When a new day starts", "Yeni gün başlayınca"),
        "c_window" => ("between {} and {}", "{} ile {} arası"),
        "c_window_days" => ("{}, between {} and {}", "{}, {} ile {} arası"),
        "c_ws" => ("on the {} workspace", "{} çalışma alanındayken"),
        "c_focused" => ("while {} is in front", "{} öndeyken"),
        "c_running" => ("while {} is open", "{} açıkken"),
        "c_battery_below" => ("battery under {}%", "pil %{} altındayken"),
        "c_battery_above" => ("battery at least {}%", "pil en az %{}"),
        "c_charging" => ("while charging", "şarj olurken"),
        "c_not_charging" => ("on battery", "pildeyken"),
        "c_online" => ("while online", "internet varken"),
        "c_offline" => ("while offline", "internet yokken"),
        "c_expr" => ("if {}", "{} ise"),
        "a_notify" => ("Notify: {}", "Bildir: {}"),
        "a_notify_quiet" => ("Notify quietly: {}", "Sessizce bildir: {}"),
        "a_os_ctl" => ("Run: {}", "Çalıştır: {}"),
        "a_workspace" => ("Switch to {}", "{} alanına geç"),
        "a_launch" => ("Open {}", "{} uygulamasını aç"),
        "a_tile" => ("Tile {}: {}", "Kutu {}: {}"),
        "a_move" => ("Move {} to {}", "{} dosyasını {} klasörüne taşı"),
        "a_copy" => ("Copy {} to {}", "{} dosyasını {} klasörüne kopyala"),
        "a_move_it" => ("Move the file to {}", "Dosyayı {} klasörüne taşı"),
        "a_copy_it" => ("Copy the file to {}", "Dosyayı {} klasörüne kopyala"),
        "a_setting" => ("Set {} to {}", "{} ayarını {} yap"),
        "a_agent" => ("Ask the agent: {}", "Ajana sor: {}"),
        "a_activity" => ("Show \"{}\" as a live activity", "\"{}\" canlı etkinliğini göster"),
        "a_activity_for" => ("Count down {} min: \"{}\"", "{} dk geri say: \"{}\""),
        _ => ("", ""),
    };
    if lang == Lang::Tr {
        tr
    } else {
        en
    }
}

fn fill(pattern: &str, args: &[&str]) -> String {
    let mut out = String::new();
    let mut parts = pattern.split("{}");
    if let Some(first) = parts.next() {
        out.push_str(first);
    }
    for (i, p) in parts.enumerate() {
        out.push_str(args.get(i).copied().unwrap_or(""));
        out.push_str(p);
    }
    out
}

const DAY_TR: [&str; 7] = ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"];

pub fn days(d: Days, lang: Lang) -> String {
    match d {
        Days::ALL => t("daily", lang).into(),
        Days::WEEKDAYS => t("weekdays", lang).into(),
        Days::WEEKENDS => t("weekends", lang).into(),
        _ => d
            .list()
            .into_iter()
            .map(|i| if lang == Lang::Tr { DAY_TR[i].to_string() } else { let n = DAY_NAMES[i]; format!("{}{}", n[..1].to_uppercase(), &n[1..]) })
            .collect::<Vec<_>>()
            .join(", "),
    }
}

pub fn trigger(tr: &Trigger, lang: Lang) -> String {
    let p = |k: &str| t(k, lang).to_string();
    match tr {
        Trigger::At { at, days: d } => fill(t("at", lang), &[&days(*d, lang), &at.text()]),
        Trigger::Every { minutes } => fill(t("every", lang), &[&minutes.to_string()]),
        Trigger::Cron(c) => fill(t("cron", lang), &[&c.src]),
        Trigger::AppOpened(c) => fill(t("app_opened", lang), &[c]),
        Trigger::AppClosed(c) => fill(t("app_closed", lang), &[c]),
        Trigger::WorkspaceSwitched(Some(w)) => fill(t("ws_to", lang), &[w]),
        Trigger::WorkspaceSwitched(None) => p("ws_any"),
        Trigger::FileCreated { dir, glob } => match lang {
            Lang::Tr => fill(t("file", lang), &[dir, glob]),
            Lang::En => fill(t("file", lang), &[glob, dir]),
        },
        Trigger::CollectionChanged(n) => fill(t("collection", lang), &[n]),
        Trigger::BatteryBelow(n) => fill(t("battery_below", lang), &[&n.to_string()]),
        Trigger::BatteryAbove(n) => fill(t("battery_above", lang), &[&n.to_string()]),
        Trigger::Charging(on) => p(if *on { "plugged" } else { "unplugged" }),
        Trigger::Network(up) => p(if *up { "online" } else { "offline" }),
        Trigger::Idle => p("idle"),
        Trigger::Resume => p("resume"),
        Trigger::Login => p("login"),
        Trigger::NewDay => p("new_day"),
    }
}

pub fn condition(c: &Condition, lang: Lang) -> String {
    let p = |k: &str| t(k, lang).to_string();
    match c {
        Condition::TimeWindow { from, to, days: d } if *d == Days::ALL => fill(t("c_window", lang), &[&from.text(), &to.text()]),
        Condition::TimeWindow { from, to, days: d } => fill(t("c_window_days", lang), &[&days(*d, lang), &from.text(), &to.text()]),
        Condition::Days(d) => days(*d, lang),
        Condition::Workspace(w) => fill(t("c_ws", lang), &[w]),
        Condition::AppFocused(c) => fill(t("c_focused", lang), &[c]),
        Condition::AppRunning(c) => fill(t("c_running", lang), &[c]),
        Condition::BatteryBelow(n) => fill(t("c_battery_below", lang), &[&n.to_string()]),
        Condition::BatteryAbove(n) => fill(t("c_battery_above", lang), &[&n.to_string()]),
        Condition::Charging(on) => p(if *on { "c_charging" } else { "c_not_charging" }),
        Condition::Network(up) => p(if *up { "c_online" } else { "c_offline" }),
        Condition::Expr(e) => fill(t("c_expr", lang), &[&e.src]),
    }
}

pub fn action(a: &Action, lang: Lang) -> String {
    match a {
        Action::Notify { title, text, quiet } => {
            let shown = title.as_ref().map_or(text.clone(), |ti| format!("{ti}: {text}"));
            fill(t(if *quiet { "a_notify_quiet" } else { "a_notify" }, lang), &[&shown])
        }
        Action::OsCtl(v) => fill(t("a_os_ctl", lang), &[v]),
        Action::Workspace(w) => fill(t("a_workspace", lang), &[w]),
        Action::Launch(app) => fill(t("a_launch", lang), &[app]),
        Action::Tile { op, id } => fill(t("a_tile", lang), &[op, id]),
        Action::MoveFile { from: Some(f), to } => fill(t("a_move", lang), &[f, to]),
        Action::MoveFile { from: None, to } => fill(t("a_move_it", lang), &[to]),
        Action::CopyFile { from: Some(f), to } => fill(t("a_copy", lang), &[f, to]),
        Action::CopyFile { from: None, to } => fill(t("a_copy_it", lang), &[to]),
        Action::Setting { key, value } => fill(t("a_setting", lang), &[key, value]),
        Action::Activity { title, minutes: Some(m), .. } => fill(t("a_activity_for", lang), &[&m.to_string(), title]),
        Action::Activity { title, .. } => fill(t("a_activity", lang), &[title]),
        Action::Agent(p) => fill(t("a_agent", lang), &[p]),
    }
}

/// The rule in one line: trigger, conditions; actions.
pub fn summary(r: &Rule, lang: Lang) -> String {
    let mut s = trigger(&r.trigger, lang);
    if !r.conditions.is_empty() {
        s.push_str(", ");
        s.push_str(&r.conditions.iter().map(|c| condition(c, lang)).collect::<Vec<_>>().join(", "));
    }
    s
}

/// What a dry run found.
#[derive(Clone, Debug, PartialEq)]
pub struct DryRun {
    pub trigger: String,
    /// The next instant of a timed trigger ("Mon 7 Dec 09:00").
    pub next: Option<String>,
    /// Each condition and whether it holds now (None: not known here).
    pub conditions: Vec<(String, Option<bool>)>,
    pub actions: Vec<String>,
    /// Things worth knowing (a missing folder, a file that would exist).
    pub notes: Vec<String>,
}

pub fn dry_run<Tz: TimeZone>(r: &Rule, snap: Option<&Snapshot>, now: &DateTime<Tz>, home: &Path) -> DryRun
where
    Tz::Offset: std::fmt::Display,
{
    let lang = Lang::En;
    let next = next_due(&r.trigger, now).map(|t| t.format("%a %-d %b %Y %H:%M").to_string());
    let conditions = r.conditions.iter().map(|c| (condition(c, lang), snap.and_then(|s| condition_holds(c, s, now)))).collect();
    let mut notes = Vec::new();
    if !r.enabled {
        notes.push("the rule is off: it does not run until it is turned on".into());
    }
    if let Trigger::FileCreated { dir, .. } = &r.trigger {
        if !expand(dir, home).is_dir() {
            notes.push(format!("{dir} does not exist yet: nothing is watched until it does"));
        }
    }
    if r.has_agent() {
        notes.push("the agent prompt runs as an automation turn (free models only unless Settings > Agent > Models by task says otherwise)".into());
    }
    if r.actions.iter().any(|a| matches!(a, Action::MoveFile { .. } | Action::CopyFile { .. })) {
        notes.push("files are never overwritten: a file whose name exists in the target folder stays where it is".into());
    }
    DryRun { trigger: trigger(&r.trigger, lang), next, conditions, actions: r.actions.iter().map(|a| action(a, lang)).collect(), notes }
}

impl DryRun {
    pub fn text(&self) -> String {
        let mut s = format!("Trigger: {}.", self.trigger);
        if let Some(n) = &self.next {
            s.push_str(&format!(" Next: {n}."));
        }
        if !self.conditions.is_empty() {
            let c: Vec<String> = self
                .conditions
                .iter()
                .map(|(c, h)| format!("{c} ({})", match h {
                    Some(true) => "holds now",
                    Some(false) => "does not hold now",
                    None => "unknown now",
                }))
                .collect();
            s.push_str(&format!("\nConditions: {}.", c.join("; ")));
        }
        s.push_str("\nWould do:");
        for (i, a) in self.actions.iter().enumerate() {
            s.push_str(&format!("\n{}. {a}", i + 1));
        }
        for n in &self.notes {
            s.push_str(&format!("\nNote: {n}."));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::testzone::at;
    use serde_json::json;

    fn rule(v: serde_json::Value) -> Rule {
        Rule::parse(&v, Path::new("/home/u")).unwrap()
    }

    #[test]
    fn plain_words_in_both_languages() {
        let r = rule(json!({ "name": "x", "trigger": { "type": "time", "at": "09:00", "days": "weekdays" },
                             "conditions": [ { "type": "battery", "above": 15 } ],
                             "actions": [ { "type": "workspace", "to": "work" } ] }));
        assert_eq!(summary(&r, Lang::En), "Weekdays at 09:00, battery at least 15%");
        assert_eq!(summary(&r, Lang::Tr), "Hafta içi, saat 09:00, pil en az %15");
        let f = Trigger::FileCreated { dir: "~/Downloads".into(), glob: "*.pdf".into() };
        assert_eq!(trigger(&f, Lang::En), "When a file (*.pdf) lands in ~/Downloads");
        assert_eq!(trigger(&f, Lang::Tr), "~/Downloads klasörüne dosya (*.pdf) gelince");
        assert_eq!(days(Days(0b101), Lang::En), "Mon, Wed");
        assert_eq!(days(Days(0b101), Lang::Tr), "Pzt, Çar");
        assert_eq!(action(&Action::MoveFile { from: None, to: "~/Documents/PDF".into() }, Lang::En), "Move the file to ~/Documents/PDF");
        assert_eq!(action(&Action::Activity { kind: "timer".into(), title: "Stretch".into(), minutes: Some(5) }, Lang::En), "Count down 5 min: \"Stretch\"");
        for k in ["daily", "at", "file", "c_expr", "a_agent", "a_move_it", "a_copy_it", "a_activity", "a_activity_for"] {
            assert!(!t(k, Lang::En).is_empty() && !t(k, Lang::Tr).is_empty(), "{k}");
        }
    }

    #[test]
    fn dry_run_says_next_and_what() {
        let r = rule(json!({ "name": "Work", "trigger": { "type": "time", "at": "09:00", "days": "weekdays" },
                             "conditions": [ { "type": "workspace", "is": "home" } ],
                             "actions": [ { "type": "workspace", "to": "work" }, { "type": "agent", "prompt": "Show today's agenda" } ] }));
        let d = dry_run(&r, None, &at(2026, 12, 4, 10, 0), Path::new("/home/u"));
        assert_eq!(d.next.as_deref(), Some("Mon 7 Dec 2026 09:00"));
        let text = d.text();
        assert!(text.contains("Trigger: Weekdays at 09:00. Next: Mon 7 Dec 2026 09:00."), "{text}");
        assert!(text.contains("on the home workspace (unknown now)"), "{text}");
        assert!(text.contains("1. Switch to work\n2. Ask the agent: Show today's agenda"), "{text}");
        assert!(text.contains("free models only"), "{text}");
        let pdf = rule(json!({ "name": "PDF", "trigger": { "type": "file_created", "dir": "~/NoSuchDir", "glob": "*.pdf" }, "actions": [ { "type": "move_file", "to": "~/Documents/PDF" } ] }));
        let d = dry_run(&pdf, Some(&Snapshot::default()), &at(2026, 12, 4, 10, 0), Path::new("/home/u"));
        assert!(d.next.is_none());
        assert!(d.notes.iter().any(|n| n.contains("does not exist yet")) && d.notes.iter().any(|n| n.contains("never overwritten")));
    }
}
