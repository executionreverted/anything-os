//! Automation rules (os-rules): the agent compiles the user's sentence into a rule and saves it; the
//! shell's engine runs it without a model (rules.rs there watches ~/.config/os/rules and reloads).
//! rule_test is a dry run: when it would trigger next, whether its conditions hold now, what it would do.
//! A rule saved here is the agent's (created_by is always "agent"): one with an agent prompt is saved off
//! and waits for the user to turn it on in Settings > Automations (a quiet notification says so); a
//! change to its trigger, conditions, actions or job turns it off again (os-rules `hold_for_user`).
//! Scheduled jobs are rules too: a time trigger, an agent action and a `job` block (os-rules job.rs:
//! the model class, where the result goes, quiet hours, the context attached); rule_list shows their
//! next run, where the result goes and the day's budget of agent runs.
use crate::inbox;
use crate::ostools::cmd::run;
use crate::paths::{artifacts_dir, home_dir, now_secs, ui_lang};
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use chrono::Local;
use os_rules::ctx::{Snapshot, WsRef};
use os_rules::describe::{self, Lang};
use os_rules::engine::next_run;
use os_rules::model::{hold_for_user, Action};
use os_rules::{store, Rule};
use serde_json::{json, Value};

/// When rules fit, in two lines (the head of rule_create's description).
pub const BRIEF: &str = "\
RULES: anything that should happen again or on an event (\"every weekday at 9…\", \"when battery < 20%…\", \"when I open \
Steam…\", \"when a PDF lands in Downloads…\") is a rule the OS runs by itself, without you; one-off times are reminders.
JOBS: work you should do on a schedule (\"brief me every morning\", \"each Friday summarise my week into a note\") is a rule \
with a time trigger, an agent action and a job block.";

const SCHEMA_HELP: &str = "\
rule: {name, trigger, conditions?, actions, enabled?, job?}. trigger.type: once {at:\"YYYY-MM-DD HH:MM\"} | time {at:\"HH:MM\", days?:\"weekdays\"|\"weekends\"|\"daily\"|[\"mon\",..]} | \
every {minutes} | cron {expr:\"0 9 * * 1-5\"} | app_opened/app_closed {class} | workspace_switched {workspace?} | \
file_created {dir:\"~/Downloads\", glob?:\"*.pdf\"} | collection_changed {name} | battery {below|above: %} | charging {on} | \
network {up} | idle | resume | login | new_day. conditions[].type: time_window {from,to,days?} | days {days} | workspace {is} | \
app_focused {class} | app_running {class} | battery {below|above} | charging {on} | network {up} | expr {expr:\"battery < 30 && \
!charging\"}. actions[].type: notify {text, title?, level?:quiet|normal} | os_ctl {verb: volume up|down|mute, mic mute, \
brightness up|down, media play|next|prev, power lock, shot full|window} | workspace {to} | launch {app: desktop id} | \
tile {op: refresh|open|pin|unpin|retire, id} | move_file/copy_file {to, from?: default the trigger's file; inside home, never \
overwrites} | setting {key: power_profile|dnd|volume|brightness, value} | activity {title, kind?: timer (default; needs \
minutes)|progress|media|call|build|download|custom, minutes?: 1-1440} (a Live Activity in the Island) | agent {prompt} (an \
automation turn on free models; \
at most every 30 min; saved off until the user turns it on). Texts may use {file} {filename} {app} {workspace} {battery} \
{time} {date}; in an agent prompt the outside values ({file} {filename} {app} {workspace}) arrive as quoted data. \
job (a scheduled job: timed trigger + agent action): {task?: automation (default, free models)|background|chat (the \
user's model), deliver?: island (default)|notify|note {target: \"~/Notes/x.md\"; the OS appends your reply}|tile (you keep \
tile job-<id>)|collection {target: name}|scroll (a document the user reads, a new version each run), quiet?: {from:\"22:00\", to:\"07:00\"} (runs then are skipped), with?: \
[calendar, reminders, notifications, weather] (attached as data)}. Missed runs catch up once (same day, within 6 h); \
agent runs share a daily cap the user sets. The morning brief is the job morning-brief.";

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "rule_create",
        describe: || format!("{BRIEF}\nSaves an automation rule; the result says when it runs next and what it does. {SCHEMA_HELP}"),
        schema: || object(json!({ "rule": { "type": "object" } }), &["rule"]),
        run: create,
    },
    Tool {
        name: "rule_list",
        describe: || "Lists the automation rules and scheduled jobs: id, on or off, trigger, next run, last run and result, today's agent runs.".into(),
        schema: || object(json!({}), &[]),
        run: list,
    },
    Tool {
        name: "rule_update",
        describe: || "Changes a rule or job by id: changes holds the fields to replace (name, enabled, trigger, conditions, actions, job).".into(),
        schema: || object(json!({ "id": { "type": "string" }, "changes": { "type": "object" } }), &["id", "changes"]),
        run: update,
    },
    Tool {
        name: "rule_delete",
        describe: || "Deletes an automation rule by id (it goes to the attic).".into(),
        schema: || object(json!({ "id": { "type": "string" } }), &["id"]),
        run: delete,
    },
    Tool {
        name: "rule_test",
        describe: || "Dry run of a saved rule (id) or a draft (rule): when it would trigger next, whether its conditions hold now, what it would do. Runs nothing.".into(),
        schema: || object(json!({ "id": { "type": "string" }, "rule": { "type": "object" } }), &[]),
        run: test,
    },
];

fn errors(e: Vec<String>) -> String {
    format!("The rule is not valid:\n- {}", e.join("\n- "))
}

/// The machine as far as os-mcp can see it: battery from os-power's file, windows from hyprctl.
fn snapshot() -> Snapshot {
    let mut s = Snapshot::default();
    if let Some(line) = std::env::var_os("XDG_RUNTIME_DIR").and_then(|d| std::fs::read_to_string(std::path::Path::new(&d).join("os/power")).ok()) {
        let field = |k: &str| line.split_whitespace().find_map(|w| w.strip_prefix(k)?.strip_prefix('=').map(str::to_string));
        s.battery = field("battery").and_then(|b| b.parse::<u8>().ok());
        s.charging = s.battery.and(field("ac").map(|a| a == "1"));
    }
    let json = |args: &[&str]| run("hyprctl", args).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    if let Some(w) = json(&["activeworkspace", "-j"]) {
        if let Some(id) = w["id"].as_i64() {
            let names = crate::workspaces::defined_at(id).into_iter().map(|n| n.to_lowercase()).collect();
            s.workspace = Some(WsRef { id, names });
        }
    }
    if let Some(c) = json(&["clients", "-j"]) {
        for w in c.as_array().into_iter().flatten() {
            if let Some(class) = w["class"].as_str().filter(|c| !c.is_empty()) {
                s.running.insert(class.to_lowercase());
                if w["focusHistoryID"].as_i64() == Some(0) {
                    s.focused = Some(class.to_lowercase());
                }
            }
        }
    }
    s
}

/// Things the agent should know about a rule it saved or tests: tiles or workspaces that do not exist.
fn warnings(r: &Rule) -> Vec<String> {
    let names = crate::workspaces::defined_names();
    let mut out = Vec::new();
    for a in &r.actions {
        match a {
            Action::Tile { id, .. } if !artifacts_dir().join(id).exists() => out.push(format!("no tile \"{id}\" on the desktop now")),
            Action::Workspace(w) if w.parse::<u8>().map_or(true, |n| !(1..=9).contains(&n)) && !names.iter().any(|n| n.eq_ignore_ascii_case(w)) => {
                out.push(format!("no workspace named \"{w}\" (known: {})", if names.is_empty() { "none".into() } else { names.join(", ") }))
            }
            _ => {}
        }
    }
    out
}

fn explain(r: &Rule) -> String {
    let d = describe::dry_run(r, Some(&snapshot()), &Local::now(), &home_dir());
    let mut text = d.text();
    for w in warnings(r) {
        text.push_str(&format!("\nWarning: {w}."));
    }
    text
}

/// A rule held off for the user: a quiet notification tells them where to turn it on; the agent is told
/// to say so.
fn held(r: &Rule) -> String {
    let tr = ui_lang() == "tr";
    let (title, text) = if tr {
        ("Yeni otomasyon", format!("\"{}\" ajana soruyor, bu yüzden kapalı: Ayarlar > Otomasyonlar'dan aç", r.name))
    } else {
        ("New automation", format!("\"{}\" asks the agent, so it waits for you: enable it in Settings > Automations", r.name))
    };
    let told = inbox::send(&format!("/notify {}", json!({ "title": title, "text": text, "level": "quiet" }))).is_ok();
    format!(
        "\nIt asks the agent, so it is saved OFF until the user enables it in Settings > Automations{}. Tell them so.",
        if told { " (they got a notification)" } else { "" }
    )
}

fn create(args: &Value) -> Outcome {
    let Some(rule) = opt(args, "rule").filter(|v| v.is_object()) else { return Err("rule: the rule as an object (see the description)".into()) };
    let mut v = rule.clone();
    // Whatever the call says: the agent made it.
    v["created_by"] = json!("agent");
    let mut was_held = false;
    let r = store::create_with(&home_dir(), &v, |r| was_held = hold_for_user(None, r)).map_err(errors)?;
    let note = if was_held { held(&r) } else { String::new() };
    ok(format!("Saved rule {} (\"{}\"), {}.{note}\n{}", r.id, r.name, if r.enabled { "on" } else { "off" }, explain(&r)))
}

fn line(r: &Rule) -> String {
    let last = match (r.last_run, &r.last_result) {
        (Some(at), Some(res)) => format!("; last run {} ago: {}", ago(now_secs().saturating_sub(at)), res.chars().take(160).collect::<String>()),
        _ => "; never ran".into(),
    };
    let next = next_run(r, &Local::now()).map(|t| format!("; next {}", t.format("%a %-d %b %H:%M"))).unwrap_or_default();
    let job = r.job.as_ref().map(|j| format!(" [job, {} models: {}]", j.task, describe::job(j, Lang::En))).unwrap_or_default();
    let actions: Vec<String> = r.actions.iter().map(|a| describe::action(a, Lang::En)).collect();
    format!("{} [{}] \"{}\": {} -> {}{job}{next}{last}", r.id, if r.enabled { "on" } else { "off" }, r.name, describe::summary(r, Lang::En), actions.join(", "))
}

fn ago(secs: u64) -> String {
    match secs {
        0..=89 => format!("{secs} s"),
        90..=5399 => format!("{} min", secs / 60),
        5400..=172_799 => format!("{} h", secs / 3600),
        _ => format!("{} days", secs / 86_400),
    }
}

fn list(_: &Value) -> Outcome {
    let l = store::load(&home_dir());
    if l.rules.is_empty() && l.broken.is_empty() {
        return ok("No automation rules yet.");
    }
    let mut out: Vec<String> = l.rules.iter().map(line).collect();
    out.extend(l.broken.iter().map(|(f, e)| format!("{f}: not a valid rule ({e})")));
    let b = store::read_budget(&home_dir());
    out.push(format!("Agent runs from rules today: {} of {}.", b.used_on(Local::now().date_naive()), b.cap));
    ok(out.join("\n"))
}

fn update(args: &Value) -> Outcome {
    let id = arg(args, "id");
    let changes = opt(args, "changes").ok_or("changes: the fields to replace, as an object")?;
    let mut was_held = false;
    let r = store::update_with(&home_dir(), id, changes, |old, new| was_held = hold_for_user(Some(old), new)).map_err(errors)?;
    let note = if was_held { held(&r) } else { String::new() };
    ok(format!("Updated rule {}.{note}\n{}", r.id, explain(&r)))
}

fn delete(args: &Value) -> Outcome {
    let id = arg(args, "id");
    let name = store::get(&home_dir(), id).map(|r| r.name);
    store::delete(&home_dir(), id)?;
    ok(format!("Deleted rule {id} (\"{}\"); it is in the attic.", name.unwrap_or_default()))
}

fn test(args: &Value) -> Outcome {
    let home = home_dir();
    let r = match (opt(args, "rule"), arg(args, "id")) {
        (Some(v), _) => Rule::parse(v, &home).map_err(errors)?,
        (None, id) if !id.is_empty() => store::get(&home, id).ok_or_else(|| format!("no rule \"{id}\" (rule_list shows them)"))?,
        _ => return Err("give id (a saved rule) or rule (a draft)".into()),
    };
    ok(format!("Dry run of \"{}\" (nothing was run):\n{}", r.name, explain(&r)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_are_short_and_name_every_type() {
        let d = (TOOLS[0].describe)();
        for t in os_rules::model::TRIGGERS.iter().chain(&os_rules::model::CONDITIONS).chain(&os_rules::model::ACTIONS) {
            assert!(d.contains(t), "{t}");
        }
        for t in os_rules::job::TASKS.iter().chain(&os_rules::job::DELIVER).chain(&os_rules::job::WITH) {
            assert!(d.contains(t), "{t}");
        }
        assert!(BRIEF.lines().count() <= 3);
        for t in &TOOLS[1..] {
            assert!((t.describe)().len() < 220, "{}", t.name);
        }
    }

    #[test]
    fn draft_dry_run_and_errors() {
        let bad = test(&json!({ "rule": { "name": "x", "trigger": { "type": "time", "at": "9" }, "actions": [] } })).err().unwrap();
        assert!(bad.contains("trigger.at") && bad.contains("actions: at least one"), "{bad}");
        assert!(test(&json!({})).is_err());
        let good = test(&json!({ "rule": { "name": "Evening", "trigger": { "type": "time", "at": "22:00" }, "actions": [ { "type": "notify", "text": "Day done" } ] } })).unwrap();
        assert!(good.text.contains("Every day at 22:00. Next:") && good.text.contains("1. Notify: Day done"), "{}", good.text);
        let job = test(&json!({ "rule": { "name": "Week", "trigger": { "type": "cron", "expr": "0 17 * * fri" }, "actions": [ { "type": "agent", "prompt": "Summarise my week" } ],
                                           "job": { "deliver": "note", "target": "~/Notes/week.md" } } })).unwrap();
        assert!(job.text.contains("a scheduled job") && job.text.contains("~/Notes/week.md"), "{}", job.text);
    }
}
