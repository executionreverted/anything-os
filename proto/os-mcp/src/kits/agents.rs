//! Widgets about the AI agent itself: what it does now, its automation budget, which model each kind
//! of turn uses, the jobs it runs on a schedule, what it remembers, what it did today and which coding
//! agents run on the machine. Every one reads `os-mcp agent-state <what>` (agentstate.rs): small
//! read-only JSON from files the OS already keeps, never a key, token or prompt.
use super::{col, el, row, Cx, Kit};
use serde_json::{json, Value};

pub const KITS: &[Kit] = &[
    Kit { id: "agentnow", about: "the agent now: working or idle, context, last action", params: &[], sizes: &["2x2", "2x1"], build: now },
    Kit { id: "agentbudget", about: "agent runs from automations today against the cap", params: &[], sizes: &["2x2", "2x1"], build: budget },
    Kit { id: "agentmodels", about: "the model each kind of turn uses", params: &[], sizes: &["2x2", "2x1"], build: models },
    Kit { id: "agentjobs", about: "the next scheduled automations", params: &[], sizes: &["2x2", "2x1"], build: jobs },
    Kit { id: "agentmemory", about: "what the agent remembers, the newest", params: &[], sizes: &["2x2", "2x1"], build: memory },
    Kit { id: "agentledger", about: "what the agent did today, and what can be undone", params: &[], sizes: &["2x2", "2x1"], build: ledger },
    Kit { id: "agentsessions", about: "Claude Code, Codex and OpenCode running now", params: &[], sizes: &["2x2", "2x1"], build: sessions },
    Kit { id: "localmodel", about: "the local model in memory, its VRAM and speed", params: &[], sizes: &["2x1", "2x2"], build: local },
];

/// The widgets whose source is the `os-mcp agent-state` command.
pub const IDS: &[&str] = &["agentnow", "agentbudget", "agentmodels", "agentjobs", "agentmemory", "agentledger", "agentsessions", "localmodel"];

fn source(what: &str, every: u64) -> Value {
    let mut s = json!({ "command": format!("os-mcp agent-state {what}"), "every": every });
    // Event tiles (a job ran, a memory was kept, an action logged, an agent started) bloom softly
    // when they change in the shell (bloom.rs); the meters (now, budget, models) do not.
    if ["jobs", "memory", "ledger", "sessions"].contains(&what) {
        s["bloom"] = json!(true);
    }
    s
}

fn kv(key: &str, value: &str) -> Value {
    json!({ "key": key, "value": value })
}

fn metric(key: &str, label: &str, value: &str) -> Value {
    el("Metric", json!({ "key": key, "label": label, "value": value }))
}

// ---------------------------------------------------------------------------------------------
// Now
// ---------------------------------------------------------------------------------------------

fn now(cx: &Cx) -> Result<Value, String> {
    let state = format!("{{{{= data.state == 'working' ? '{}' : data.state == 'idle' ? '{}' : '{}'}}}}", cx.t("Working", "Çalışıyor"), cx.t("Idle", "Boşta"), cx.t("Offline", "Kapalı"));
    let doing = format!("{{{{= data.doing == '' ? '{}' : data.doing}}}}", cx.t("No action yet today", "Bugün henüz işlem yok"));
    let body = if cx.rows() == 1 {
        row(vec![(5, metric("state", cx.t("Agent", "Ajan"), &state)), (7, el("Text", json!({ "key": "doing", "text": doing })))])
    } else {
        // No session has a context yet (the agent is offline): no empty ring and no "0 / 0".
        let ring = el("Ring", json!({ "key": "context", "value": "{{pct}}", "max": 100, "unit": "%", "warn": 90, "label": cx.t("Context", "Bağlam"), "when": "data.has_context" }));
        let facts = el(
            "KeyValue",
            json!({ "key": "facts", "items": [
                kv(cx.t("State", "Durum"), &state),
                kv(cx.t("Context", "Bağlam"), "{{= data.has_context ? data.used + ' / ' + data.size : '-'}}"),
                kv(cx.t("Last action", "Son işlem"), "{{= data.doing == '' ? '-' : data.doing}}"),
            ] }),
        );
        col(vec![ring, facts])
    };
    Ok(json!({ "title": cx.t("Agent now", "Ajan şimdi"), "spec": body, "source": source("now", 10) }))
}

// ---------------------------------------------------------------------------------------------
// Budget: today's agent runs from automations against their cap.
// ---------------------------------------------------------------------------------------------

fn budget(cx: &Cx) -> Result<Value, String> {
    let body = if cx.rows() == 1 {
        row(vec![(6, metric("used", cx.t("Runs today", "Bugün"), "{{used}} / {{cap}}")), (6, metric("left", cx.t("Left", "Kalan"), "{{left}}"))])
    } else {
        let ring = el("Ring", json!({ "key": "runs", "value": "{{pct}}", "max": 100, "unit": "%", "warn": 90, "label": cx.t("Of the cap", "Sınırın") }));
        let facts = el(
            "KeyValue",
            json!({ "key": "facts", "items": [
                kv(cx.t("Runs today", "Bugün"), "{{used}} / {{cap}}"),
                kv(cx.t("Left", "Kalan"), "{{left}}"),
                kv(cx.t("Session cost", "Oturum"), "{{= data.cost == '' ? '-' : data.cost + ' ' + data.currency}}"),
            ] }),
        );
        col(vec![ring, facts])
    };
    Ok(json!({ "title": cx.t("Agent budget", "Ajan bütçesi"), "spec": body, "source": source("budget", 60) }))
}

// ---------------------------------------------------------------------------------------------
// Models by task
// ---------------------------------------------------------------------------------------------

fn models(cx: &Cx) -> Result<Value, String> {
    let item = |i: usize, en: &'static str, tr: &'static str| kv(cx.t(en, tr), &format!("{{{{rows[{i}].value}}}}"));
    if cx.rows() == 1 {
        // Two rows fit a strip: the chat's model and the one background turns use.
        let two = el("KeyValue", json!({ "key": "models", "items": [item(0, "Chat", "Sohbet"), item(1, "Background", "Arka plan")] }));
        return Ok(json!({ "title": cx.t("Agent models", "Ajan modelleri"), "spec": two, "source": source("models", 300) }));
    }
    let tasks = el("KeyValue", json!({ "key": "models", "items": [item(0, "Chat", "Sohbet"), item(1, "Background", "Arka plan"), item(2, "Automation", "Otomasyon")] }));
    let head = el("Heading", json!({ "key": "head", "text": cx.t("Fallback order", "Yedek sırası"), "level": 3 }));
    let chain = el("List", json!({ "key": "chain", "items": "{{chain|take:3}}", "empty": cx.t("No providers on", "Açık sağlayıcı yok") }));
    Ok(json!({ "title": cx.t("Agent models", "Ajan modelleri"), "spec": col(vec![tasks, head, chain]), "source": source("models", 300) }))
}

// ---------------------------------------------------------------------------------------------
// Jobs
// ---------------------------------------------------------------------------------------------

fn jobs(cx: &Cx) -> Result<Value, String> {
    let next = "{{= data.next == '' ? '-' : data.next}}";
    let body = if cx.rows() == 1 {
        row(vec![
            (5, metric("next", cx.t("Next run", "Sıradaki"), next)),
            (7, el("Text", json!({ "key": "name", "text": format!("{{{{= data.name == '' ? '{}' : data.name}}}}", cx.t("No scheduled jobs", "Zamanlı iş yok")) }))),
        ])
    } else {
        col(vec![
            // Nothing scheduled: the list's empty state alone, not a "-" and a 0 above it.
            {
                let mut head = row(vec![(6, metric("next", cx.t("Next run", "Sıradaki"), next)), (6, metric("count", cx.t("Scheduled", "Zamanlı"), "{{count}}"))]);
                head["props"]["when"] = json!("data.count > 0");
                head
            },
            el("List", json!({ "key": "jobs", "items": "{{items|take:4}}", "empty": cx.t("No scheduled jobs", "Zamanlı iş yok") })),
        ])
    };
    Ok(json!({ "title": cx.t("Scheduled jobs", "Zamanlı işler"), "spec": body, "source": source("jobs", 60) }))
}

// ---------------------------------------------------------------------------------------------
// Memory
// ---------------------------------------------------------------------------------------------

fn memory(cx: &Cx) -> Result<Value, String> {
    let empty = format!("{{{{= data.on ? '{}' : '{}'}}}}", cx.t("Nothing remembered yet", "Henüz bir şey hatırlamıyor"), cx.t("Memory is off in Settings", "Hafıza Ayarlar içinde kapalı"));
    let body = if cx.rows() == 1 {
        row(vec![
            (5, metric("count", cx.t("Memories", "Anı"), "{{count}}")),
            (7, el("KeyValue", json!({ "key": "facts", "items": [kv(cx.t("Pinned", "Sabit"), "{{pinned}}"), kv(cx.t("Due in a week", "Bu hafta"), "{{due}}")] }))),
        ])
    } else {
        col(vec![
            row(vec![(6, metric("count", cx.t("Memories", "Anı"), "{{count}}")), (6, metric("due", cx.t("Due in a week", "Bu hafta"), "{{due}}"))]),
            el("List", json!({ "key": "recent", "items": "{{items|take:4}}", "empty": empty })),
        ])
    };
    Ok(json!({ "title": cx.t("Agent memory", "Ajan hafızası"), "spec": body, "source": source("memory", 60) }))
}

// ---------------------------------------------------------------------------------------------
// Ledger
// ---------------------------------------------------------------------------------------------

fn ledger(cx: &Cx) -> Result<Value, String> {
    let body = if cx.rows() == 1 {
        row(vec![(6, metric("count", cx.t("Actions today", "Bugün"), "{{count}}")), (6, metric("undo", cx.t("Can undo", "Geri alınır"), "{{undoable}}"))])
    } else {
        col(vec![
            row(vec![(6, metric("count", cx.t("Actions today", "Bugün"), "{{count}}")), (6, metric("undo", cx.t("Can undo", "Geri alınır"), "{{undoable}}"))]),
            el("List", json!({ "key": "actions", "items": "{{items|take:4}}", "empty": cx.t("Nothing yet today", "Bugün henüz bir şey yok") })),
        ])
    };
    Ok(json!({ "title": cx.t("Agent actions", "Ajan işlemleri"), "spec": body, "source": source("ledger", 10) }))
}

// ---------------------------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------------------------

fn sessions(cx: &Cx) -> Result<Value, String> {
    let each = el("KeyValue", json!({ "key": "each", "items": [kv("Claude Code", "{{claude}}"), kv("Codex", "{{codex}}"), kv("OpenCode", "{{opencode}}")] }));
    let body = if cx.rows() == 1 {
        // The strip: two figures, Claude Code's sessions and the others' (three rows would not fit).
        row(vec![
            (6, el("Metric", json!({ "key": "claude", "label": "Claude Code", "value": "{{claude}}" }))),
            (6, el("Metric", json!({ "key": "others", "label": "Codex, OpenCode", "value": "{{= data.codex + data.opencode}}" }))),
        ])
    } else {
        col(vec![el("Display", json!({ "key": "total", "label": cx.t("Agents running", "Çalışan ajan"), "value": "{{total}}" })), each])
    };
    Ok(json!({ "title": cx.t("Coding agents", "Kodlama ajanları"), "spec": body, "source": source("sessions", 15) }))
}

// ---------------------------------------------------------------------------------------------
// The local model (os-models' engine)
// ---------------------------------------------------------------------------------------------

fn local(cx: &Cx) -> Result<Value, String> {
    let facts = |with_size: bool| {
        let mut items = vec![kv(cx.t("Model", "Model"), "{{model}}"), kv(cx.t("Vram", "Vram"), "{{vram}}")];
        // A strip holds two rows.
        if with_size {
            items.push(kv(cx.t("On GPU", "GPU'da"), "{{gpu}}%"));
            items.push(kv(cx.t("Loaded", "Yüklü"), "{{count}}"));
        }
        el("KeyValue", json!({ "key": "facts", "items": items }))
    };
    let body = if cx.rows() == 1 {
        row(vec![(4, metric("tps", cx.t("Tokens/s", "Jeton/sn"), "{{tps}}")), (8, facts(false))])
    } else {
        col(vec![el("Display", json!({ "key": "tps", "label": cx.t("Tokens per second", "Saniyede jeton"), "value": "{{tps}}" })), facts(true)])
    };
    Ok(json!({ "title": cx.t("Local model", "Yerel model"), "spec": body, "source": source("local", 15) }))
}

// ---------------------------------------------------------------------------------------------
// Previews: what `os-mcp agent-state` answers, for the catalog.
// ---------------------------------------------------------------------------------------------

pub fn now_preview(tr: bool) -> Value {
    json!({
        "state": "working", "doing": if tr { "14:02  Karo yapıldı Saat" } else { "14:02  Tile made Clock" },
        "used": "84K", "size": "200K", "pct": 42, "has_context": true, "cost": "0.37", "currency": "USD", "turn": "1.2K / 340",
    })
}

pub fn budget_preview(_: bool) -> Value {
    json!({ "used": 5, "cap": 12, "left": 7, "pct": 41, "cost": "0.37", "currency": "USD" })
}

pub fn models_preview(tr: bool) -> Value {
    let (chat, bg, auto) = if tr { ("Sohbet", "Arka plan", "Otomasyon") } else { ("Chat", "Background", "Automation") };
    json!({ "rows": [{ "key": chat, "value": "claude-sonnet" }, { "key": bg, "value": "gpt-oss-free" }, { "key": auto, "value": "gpt-oss-free" }], "first": "claude-sonnet", "chain": ["1  claude-sonnet", "2  gpt-oss-free"] })
}

pub fn jobs_preview(tr: bool) -> Value {
    let items: Vec<&str> = if tr {
        vec!["07:30  Sabah özeti", "18:00  Akşam özeti", "Cum 09:00  Haftalık temizlik", "Paz 20:00  Yedek kontrolü"]
    } else {
        vec!["07:30  Morning brief", "18:00  Evening summary", "Fri 09:00  Weekly tidy", "Sun 20:00  Backup check"]
    };
    json!({ "count": 4, "agent": 3, "next": "07:30", "name": if tr { "Sabah özeti" } else { "Morning brief" }, "items": items })
}

pub fn memory_preview(tr: bool) -> Value {
    let items: Vec<&str> = if tr {
        vec!["Koyu grafit temayı sever", "İstanbul'dan çalışıyor", "Cuma 10:00 diş hekimi", "Arka plan istemleri ücretsiz modelle"]
    } else {
        vec!["Prefers the dark graphite theme", "Works from Istanbul", "Dentist on Friday at 10:00", "Background prompts use free models"]
    };
    json!({ "on": true, "count": 23, "pinned": 4, "due": 2, "items": items })
}

pub fn ledger_preview(tr: bool) -> Value {
    let items: Vec<&str> = if tr {
        vec!["14:02  Karo yapıldı Saat", "13:40  Ayar tema", "11:15  Hatırlatma Toplantı", "09:30  Anı kaydetti"]
    } else {
        vec!["14:02  Tile made Clock", "13:40  Setting theme", "11:15  Reminder Standup", "09:30  Remembered"]
    };
    json!({ "count": 9, "undoable": 6, "undone": 1, "items": items })
}

pub fn sessions_preview(_: bool) -> Value {
    json!({ "claude": 2, "codex": 0, "opencode": 1, "total": 3 })
}

pub fn local_preview(_: bool) -> Value {
    json!({ "on": true, "count": 1, "model": "llama3.2:3b", "size": "3.5 GB", "vram": "3.5 GB", "gpu": 100, "tps": "84.6" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_agent_widget_reads_a_known_agent_state() {
        assert_eq!(KITS.len(), IDS.len());
        for kit in KITS {
            assert!(IDS.contains(&kit.id), "{}", kit.id);
            let args = super::super::expand_in(kit, None, "", false).unwrap().args;
            let cmd = args["source"]["command"].as_str().unwrap();
            let what = cmd.strip_prefix("os-mcp agent-state ").unwrap_or_else(|| panic!("{}: {cmd}", kit.id));
            assert!(crate::agentstate::KINDS.contains(&what), "{}: {what}", kit.id);
            assert!(super::super::is_command(kit.id));
        }
    }
}
