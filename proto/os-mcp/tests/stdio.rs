//! End-to-end over stdio: feeds the JSON-RPC lines of a fixture (tests/fixtures/*.jsonl) to the
//! os-mcp binary, with HOME in a scratch folder, and checks the replies and what landed on disk.
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("stdio-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs a fixture; returns the replies by request id, and the scratch HOME.
fn run(fixture: &str) -> (Vec<Value>, PathBuf) {
    run_with(fixture, |_| {})
}

/// `run`, after `setup` prepared the scratch HOME.
fn run_with(fixture: &str, setup: impl FnOnce(&Path)) -> (Vec<Value>, PathBuf) {
    let home = scratch(fixture);
    setup(&home);
    let input = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(fixture)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_os-mcp"))
        .env("HOME", &home)
        .env("OS_LANG", "en")
        .env_remove("OS_ARTIFACTS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    let replies = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v.get("id").is_some())
        .collect();
    (replies, home)
}

fn call_result(replies: &[Value]) -> (&Value, String) {
    let reply = replies.iter().find(|r| r["id"] == 2).expect("a reply to the render_ui call");
    let result = &reply["result"];
    (result, result["content"][0]["text"].as_str().unwrap_or("").to_string())
}

#[test]
fn media_tile_is_accepted() {
    let (replies, home) = run("media-tile.jsonl");
    let (result, text) = call_result(&replies);
    assert_ne!(result["isError"], Value::Bool(true), "{text}");
    assert!(text.contains("Tile \"now-playing\" placed"), "{text}");
    assert!(!text.contains("LINT: DENSITY") && !text.contains("UNSOURCED"), "{text}");
    let view: Value = serde_json::from_str(&std::fs::read_to_string(home.join("artifacts/now-playing/view.json")).unwrap()).unwrap();
    assert_eq!(view["source"]["media"], Value::Bool(true));
    assert_eq!(view["spec"]["children"][0]["props"]["tone"], "color");
    let keys = &view["spec"]["children"][1]["children"][4]["children"];
    assert_eq!(keys[1]["props"]["run"], serde_json::json!(["playerctl", "play-pause"]));
}

#[test]
fn dangerous_action_is_rejected() {
    let (replies, home) = run("dangerous-action.jsonl");
    let (result, text) = call_result(&replies);
    assert_eq!(result["isError"], Value::Bool(true), "{text}");
    assert!(text.contains("not an allowed program"), "{text}");
    assert!(!home.join("artifacts/cleanup/view.json").exists());
}

#[test]
fn bulk_retire_then_restore_batch() {
    let (replies, home) = run("bulk-retire.jsonl");
    let text = |id: i64| {
        let reply = replies.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("a reply to request {id}"));
        assert_ne!(reply["result"]["isError"], Value::Bool(true), "{}", reply["result"]["content"][0]["text"]);
        reply["result"]["content"][0]["text"].as_str().unwrap_or("").to_string()
    };
    assert!(text(2).contains("Rendered 2 tiles"));
    assert!(text(3).contains("Retired 2 tiles to the attic as batch retire-"));
    // The fixture runs every request before these checks, so the retired state is asserted through reply 3.
    assert!(text(4).contains("Restored 2 tiles from batch retire-"));
    assert!(home.join("artifacts/alpha/view.json").exists());
    assert!(home.join("artifacts/beta/view.json").exists());
    assert!(text(5).contains("alpha") && text(5).contains("beta"));
    let leftovers = std::fs::read_dir(home.join("attic"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().join(".batch.json").exists())
        .count();
    assert_eq!(leftovers, 0);
}

/// The text of reply `id`, and whether it is an error.
fn reply(replies: &[Value], id: i64) -> (String, bool) {
    let r = replies.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("a reply to request {id}"));
    (r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string(), r["result"]["isError"] == Value::Bool(true))
}

#[test]
fn memory_tools_round_trip() {
    let (replies, home) = run("memory.jsonl");
    let text = |id: i64| {
        let (t, err) = reply(&replies, id);
        assert!(!err, "request {id}: {t}");
        t
    };
    assert_eq!(text(2), "Remembered as m1.");
    assert!(text(3).starts_with("m1 said nearly the same"), "{}", text(3));
    assert_eq!(text(4), "Remembered as m2.");
    let (refused, err) = reply(&replies, 5);
    assert!(err && refused.starts_with("Refused"), "{refused}");
    assert!(text(6).starts_with("- m1 preference: User prefers dark themes and short replies [ui]"), "{}", text(6));
    assert_eq!(text(7), "- m2 plan, due 2026-12-05 10:30: Dentist appointment at the clinic.");
    assert_eq!(text(8), "Updated: m2 plan, pinned: Dentist appointment at the clinic.");
    assert!(text(9).starts_with("Forgot m1"));
    assert!(reply(&replies, 10).1, "forgetting twice is an error");
    let names: Vec<&str> = replies.iter().find(|r| r["id"] == 11).unwrap()["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for name in ["memory_save", "memory_search", "memory_update", "memory_forget"] {
        assert!(names.contains(&name), "{name} listed");
    }
    let store = std::fs::read_to_string(home.join(".local/share/os/memory/memories.jsonl")).unwrap();
    let lines: Vec<Value> = store.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 1);
    assert_eq!((lines[0]["id"].as_str(), lines[0]["pinned"].as_bool(), lines[0].get("due")), (Some("m2"), Some(true), None));
}

#[test]
fn memory_off_refuses() {
    let (replies, home) = run_with("memory-off.jsonl", |home| {
        std::fs::create_dir_all(home.join(".config/os")).unwrap();
        std::fs::write(home.join(".config/os/settings.json"), r#"{"agent_memory": false}"#).unwrap();
    });
    for id in [2, 3] {
        let (text, err) = reply(&replies, id);
        assert!(err && text.starts_with("Memory is off"), "request {id}: {text}");
    }
    assert!(!home.join(".local/share/os/memory").exists());
}

#[test]
fn collection_tools_and_tiles_share_one_store() {
    let (replies, home) = run("collections.jsonl");
    let text = |id: i64| {
        let (t, err) = reply(&replies, id);
        assert!(!err, "request {id}: {t}");
        t
    };
    let error = |id: i64| {
        let (t, err) = reply(&replies, id);
        assert!(err, "request {id} should fail: {t}");
        t
    };
    assert!(text(2).starts_with("Made collection \"expenses\": amount number*, note text, date date"), "{}", text(2));
    assert!(text(3).starts_with("Added record ") && text(3).contains("\"amount\":12.5"), "{}", text(3));
    let refused = error(4);
    assert!(refused.contains("colour: no such field") && refused.contains("amount: \"a lot\" is not a number"), "{refused}");
    assert!(text(5).starts_with("Added record rent"), "{}", text(5));
    let q = text(6);
    assert!(q.starts_with("1 of 2 records match; sum: amount 900") && q.contains("\"id\":\"rent\""), "{q}");
    assert!(text(7).contains("Tile \"expense-add\" placed"), "{}", text(7));
    let month = text(8);
    assert!(month.contains("Tile \"expense-month\" placed") && !month.contains("UNBOUND"), "{month}");
    assert!(error(9).contains("field key \"price\" is not in \"expenses\""), "{}", error(9));
    assert!(text(10).starts_with("Deleted record rent"), "{}", text(10));
    assert!(error(11).contains("has no record \"rent\""));
    assert!(text(12).starts_with("- expenses (1 records): amount number*, note text, date date
"), "{}", text(12));
    let names: Vec<&str> = replies.iter().find(|r| r["id"] == 13).unwrap()["result"]["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    for name in ["collection_create", "collection_query", "collection_upsert", "collection_delete"] {
        assert!(names.contains(&name), "{name} listed");
    }
    let dir = home.join(".local/share/os/collections");
    let records = std::fs::read_to_string(dir.join("expenses.jsonl")).unwrap();
    assert_eq!(records.lines().count(), 1);
    let view: Value = serde_json::from_str(&std::fs::read_to_string(home.join("artifacts/expense-month/view.json")).unwrap()).unwrap();
    assert_eq!(view["source"]["collection"], "expenses");
    let journal = std::fs::read_to_string(dir.join(".journal.jsonl")).unwrap();
    assert_eq!(journal.lines().count(), 4, "create, two inserts and a delete: {journal}");
}
