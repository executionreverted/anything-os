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
    run_env(fixture, &[], setup)
}

/// `run_with`, with these environment variables set too.
fn run_env(fixture: &str, env: &[(&str, &str)], setup: impl FnOnce(&Path)) -> (Vec<Value>, PathBuf) {
    let home = scratch(fixture);
    setup(&home);
    let input = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(fixture)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_os-mcp"))
        .envs(env.iter().copied())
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
fn notes_tools_stay_in_the_vault() {
    let vault = Path::new(env!("CARGO_TARGET_TMPDIR")).join("stdio-notes.jsonl").join("Notes");
    let (replies, home) = run_env("notes.jsonl", &[("OS_NOTES_VAULT", vault.to_str().unwrap())], |home| {
        std::fs::create_dir_all(home.join("Notes")).unwrap();
    });
    let text = |id: i64| {
        let (t, err) = reply(&replies, id);
        assert!(!err, "request {id}: {t}");
        t
    };
    assert_eq!(text(2), "Created Projects/Garden.md in the vault.");
    assert!(reply(&replies, 3).1, "an existing note is never replaced");
    assert_eq!(text(4), "Added 1 line(s) to Frost dates.md.");
    let hits = text(5);
    assert!(hits.starts_with("- Projects/Garden.md \"Garden\" [#garden]\n    2: Tomatoes go in"), "{hits}");
    let links = text(6);
    assert_eq!(links, "Projects/Garden.md\nLinks to:\n  Frost dates.md\nLinked from:\n  Frost dates.md");
    assert_eq!(text(7), "Frost dates.md\n   1  Last frost: April 20. Back to [[Garden]].\n");
    assert!(reply(&replies, 8).1 && reply(&replies, 9).1, "outside the vault and its hidden folder");
    assert!(text(10).starts_with("Added 1 line(s) to Daily/20"));
    assert!(!home.join("escape.md").exists());
    let garden = std::fs::read_to_string(home.join("Notes/Projects/Garden.md")).unwrap();
    assert_eq!(garden, "# Garden\nTomatoes go in after [[Frost dates]]. #garden\n");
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

/// Fast generation end to end: a kit, a param patch, recall, AutoFix, a spec patch with undo, kits in
/// render_many, a refused patch, and a copy of a kit tile.
#[test]
fn kits_patch_recall_and_autofix() {
    let (replies, home) = run_with("kits.jsonl", |home| {
        let state = home.join(".local/state/os-shell");
        std::fs::create_dir_all(&state).unwrap();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let turn = serde_json::json!({ "kind": "user", "prompt": "make me a habit tracker", "at": now, "agent": "fixture" });
        std::fs::write(state.join("turn.json"), turn.to_string()).unwrap();
    });
    let text = |id: i64| {
        let (t, err) = reply(&replies, id);
        assert!(!err, "request {id}: {t}");
        t
    };
    let view = |id: &str| -> Value { serde_json::from_str(&std::fs::read_to_string(home.join(format!("artifacts/{id}/view.json"))).unwrap()).unwrap() };

    let t = text(2);
    assert!(t.contains("Tile \"habits\" placed") && t.contains("FIXED: kit habits"), "{t}");
    // The replies come first; the files show where the whole fixture left them.
    let first: Value = serde_json::from_str(&std::fs::read_to_string(home.join("artifacts/habits/history/001.json")).unwrap()).unwrap();
    assert_eq!(first["view"]["provenance"]["gen"]["via"], "kit habits");
    assert!(first["view"]["provenance"]["gen"]["ms"].is_u64() && first["view"]["provenance"]["gen"]["bytes"].as_u64().unwrap() > 100);

    let t = text(3);
    assert!(t.starts_with("Patched \"habits\": replace /params/habits, replace /title. Undo: revert {\"id\":\"habits\",\"version\":1}"), "{t}");
    let v = view("habits");
    assert_eq!(v["title"], "Daily");
    assert_eq!(v["kit"]["params"]["habits"], serde_json::json!(["Run", "Read", "Swim"]));
    assert!(v["spec"].to_string().contains("Swim"));
    assert_eq!(v["provenance"]["gen"]["via"], "patch");

    let t = text(4);
    assert!(t.starts_with("- habits \"Daily\" asked \"make me a habit tracker\": {\"kit\":\"habits\""), "{t}");

    let t = text(5);
    assert!(t.contains("FIXED: autofix") && t.contains("Row->Stack") && t.contains("Metrc->Metric"), "{t}");
    let t = text(6);
    assert!(t.contains("Patched \"load\"") && t.contains("\"version\":1"), "{t}");
    let t = text(7);
    assert!(t.contains("back at version"), "{t}");
    // Reverted to the first version (AutoFixed); the patched one is in history.
    let v = view("load");
    assert_eq!(v["size"], "2x1");
    assert_eq!(v["source"]["every"], 10);
    assert_eq!(v["spec"]["children"][1]["props"]["label"], "Memory");
    let patched: Value = serde_json::from_str(&std::fs::read_to_string(home.join("artifacts/load/history/002.json")).unwrap()).unwrap();
    assert_eq!(patched["view"]["spec"]["children"][1]["props"]["label"], "RAM");

    let t = text(8);
    assert!(t.contains("Rendered 2 tiles") && t.contains("kit counter") && t.contains("kit converter"), "{t}");
    assert_eq!(view("water")["kit"]["params"]["goal"], 8.0);
    let st: Value = serde_json::from_str(&std::fs::read_to_string(home.join("artifacts/water/state.json")).unwrap()).unwrap();
    assert_eq!(st["n"], 0);

    let (t, err) = reply(&replies, 9);
    assert!(err && t.contains("no such place"), "{t}");

    let t = text(10);
    assert!(t.contains("copy of \"water\""), "{t}");
    assert_eq!(view("water-2")["kit"]["params"]["label"], "Coffee");
    assert_eq!(view("water")["kit"]["params"]["label"], "Water");

    // A data kit on a collection makes the collection and binds to it.
    let t = text(11);
    assert!(t.contains("Tile \"spend\" placed"), "{t}");
    let v = view("spend");
    assert_eq!(v["source"]["collection"], "expenses");
    assert!(v["spec"].to_string().contains("\"to\":\"@expenses\""));
    assert!(home.join(".local/share/os/collections/expenses.schema.json").exists());

    // A recipe kit's param patch expands the recipe again.
    let t = text(13);
    assert!(t.contains("Patched \"checklist\": add /params/items/-"), "{t}");
    let v = view("checklist");
    assert_eq!(v["kit"]["params"]["items"], serde_json::json!(["Milk", "Bread", "Eggs"]));
    assert!(v["spec"].to_string().contains("Eggs"));
}

/// tile_patch keeps what it does not touch (plate, inverse tone, a recipe's smaller designs), plate is
/// patchable, tile_recall's copy call works as offered, and a refused kit tile makes no collection.
#[test]
fn patch_carries_plate_tone_variants_and_recall_copies() {
    let (replies, home) = run("patch-carry.jsonl");
    let text = |id: i64| {
        let (t, err) = reply(&replies, id);
        assert!(!err, "request {id}: {t}");
        t
    };
    let history = |id: &str, n: u32| -> Value {
        serde_json::from_str(&std::fs::read_to_string(home.join(format!("artifacts/{id}/history/{n:03}.json"))).unwrap()).unwrap()
    };
    let view = |id: &str| -> Value { serde_json::from_str(&std::fs::read_to_string(home.join(format!("artifacts/{id}/view.json"))).unwrap()).unwrap() };
    text(2);
    text(3);
    assert!(text(4).starts_with("Patched \"clk\": replace /title"), "{}", text(4));
    // The title patch's result is the version the plate patch replaced.
    let titled = &history("clk", 3)["view"];
    assert_eq!(titled["title"], "Time");
    assert_eq!(titled["plate"], "mint");
    assert_eq!(titled["tone"], "inverse");
    assert!(titled["variants"].as_object().is_some_and(|v| !v.is_empty()), "{titled}");
    text(5);
    let v = view("clk");
    assert_eq!((v["plate"].as_str(), v["tone"].as_str(), v["recipe"].as_str()), (Some("sky"), Some("inverse"), Some("clock")));
    assert!(v["variants"].as_object().is_some_and(|v| !v.is_empty()));

    text(6);
    let offered = "tile_patch {\"id\":\"<new>\",\"from\":\"notes\"}";
    assert!(text(7).contains(offered), "{}", text(7));
    assert!(text(8).contains("Tile \"notes-2\" placed as a copy of \"notes\"."), "{}", text(8));
    assert_eq!(view("notes-2")["spec"], view("notes")["spec"]);
    let (t, err) = reply(&replies, 9);
    assert!(err && t.contains("ops: 1 to"), "a patch of the tile itself needs ops: {t}");

    let collections = home.join(".local/share/os/collections");
    assert!(reply(&replies, 10).1);
    assert!(!collections.join("bills.schema.json").exists(), "a refused kit tile makes no collection");
    let (t, err) = reply(&replies, 11);
    assert!(err && t.starts_with("Nothing was written"), "{t}");
    assert!(!collections.join("trips.schema.json").exists(), "nothing written means no collection either");
}

/// In the composer, tile_recall's copy call (with the workspace id it asks for) places the copy on that
/// workspace.
#[test]
fn composer_copies_a_recalled_tile() {
    let (replies, home) = run_env("patch-composer.jsonl", &[("OS_MCP_PROFILE", "composer")], |home| {
        let dir = home.join(".local/state/os/workspaces");
        std::fs::create_dir_all(&dir).unwrap();
        let defs = serde_json::json!({ "workspaces": [{ "name": "work", "index": 1, "tiles": { "max": 4 } }] });
        std::fs::write(dir.join("defs.json"), defs.to_string()).unwrap();
    });
    let text = |id: i64| {
        let (t, err) = reply(&replies, id);
        assert!(!err, "request {id}: {t}");
        t
    };
    text(2);
    assert!(text(3).contains("tile_patch {\"id\":\"ws-<workspace>-<name>\",\"from\":\"ws-work-notes\"}"), "{}", text(3));
    assert!(text(4).contains("placed as a copy of \"ws-work-notes\""), "{}", text(4));
    let copy: Value = serde_json::from_str(&std::fs::read_to_string(home.join("artifacts/ws-work-notes-2/view.json")).unwrap()).unwrap();
    assert_eq!(copy["workspace"], "work");
}

#[test]
fn agent_rules_wait_for_the_user_and_keep_out_of_protected_places() {
    let (replies, home) = run("rules.jsonl");
    let text = |id: i64| {
        let r = replies.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("a reply to {id}"));
        (r["result"]["isError"] == Value::Bool(true), r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string())
    };
    let rule = |id: &str| serde_json::from_str::<Value>(&std::fs::read_to_string(home.join(format!(".config/os/rules/{id}.json"))).unwrap()).unwrap();
    // An agent-prompt rule is saved off and marked the agent's, whatever the call said.
    let (err, t) = text(2);
    assert!(!err && t.contains("saved OFF") && t.contains("Settings > Automations"), "{t}");
    assert_eq!((rule("summarise-pdfs")["enabled"].clone(), rule("summarise-pdfs")["created_by"].clone()), (Value::Bool(false), Value::from("agent")));
    let inbox = std::fs::read_to_string(home.join(".local/state/os-shell/inbox")).unwrap_or_default();
    assert!(inbox.contains("/notify") && inbox.contains("Settings > Automations"), "{inbox}");
    // The agent cannot turn it on.
    let (err, t) = text(3);
    assert!(!err && t.contains("saved OFF"), "{t}");
    assert_eq!(rule("summarise-pdfs")["enabled"], Value::Bool(false));
    // Autostart and key copies are refused; nothing is saved.
    for id in [4, 5] {
        let (err, t) = text(id);
        assert!(err && t.contains("hidden or protected"), "{t}");
    }
    assert!(!home.join(".config/os/rules/autostart.json").exists() && !home.join(".config/os/rules/leak.json").exists());
    // A plain rule stays on.
    let (err, t) = text(6);
    assert!(!err && !t.contains("saved OFF"), "{t}");
    assert_eq!(rule("hello")["enabled"], Value::Bool(true));
}

#[test]
fn scrolls_are_written_versioned_shown_and_discarded() {
    let (replies, home) = run("scrolls.jsonl");
    let text = |id: i64| {
        let (t, err) = reply(&replies, id);
        assert!(!err, "request {id}: {t}");
        t
    };
    assert!(text(2).starts_with("Created artifact weekend-research"), "{}", text(2));
    assert!(text(3).contains("v2"), "{}", text(3));
    assert!(text(4).starts_with("- weekend-research: Weekend research (v2"), "{}", text(4));
    assert!(text(5).contains("attic"), "{}", text(5));
    let (refused, err) = reply(&replies, 6);
    assert!(err && refused.contains("not an artifact id"), "{refused}");
    // The shell was told: the list changed, and the new one opens as a scroll.
    let inbox = std::fs::read_to_string(home.join(".local/state/os-shell/inbox")).unwrap();
    assert!(inbox.lines().any(|l| l == "/scroll weekend-research"), "{inbox}");
    assert!(inbox.lines().any(|l| l == "/artifacts-reload"), "{inbox}");
    assert!(!home.join("artifacts/docs/weekend-research").exists());
    let attic: Vec<String> = std::fs::read_dir(home.join("attic")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(attic.iter().any(|n| n.ends_with("scroll-weekend-research")), "{attic:?}");
}

/// tile_act end to end: a kit's tile gets a task through its action, the state changes, each act is one
/// history version that carries the state, and a revert puts the state back.
#[test]
fn tile_act_adds_a_todo() {
    let (replies, home) = run("tileact.jsonl");
    let text = |id: i64| {
        let (t, err) = reply(&replies, id);
        assert!(!err, "request {id}: {t}");
        t
    };
    assert!(text(2).contains("\"todo-1\""), "{}", text(2));
    let t = text(3);
    assert!(t.contains("added \"Meet Ahmet at 18:00\" (1 open)") && t.contains("can undo"), "{t}");
    assert!(text(4).contains("ticked \"Meet Ahmet at 18:00\" (0 open)"), "{}", text(4));
    let (t, err) = reply(&replies, 5);
    assert!(err && t.contains("no action \"drop_tile\"") && t.contains("add(text)"), "{t}");
    assert!(text(6).contains("back at version 2"), "{}", text(6));
    // Version 1 is the tile before the add; 2 before the tick (the task open); the revert went back to 2.
    let dir = home.join("artifacts/todo-1");
    let v2: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("history/002.json")).unwrap()).unwrap();
    assert_eq!(v2["note"], "tile_act toggle");
    assert_eq!(v2["state"]["tasks"][0]["text"], "Meet Ahmet at 18:00");
    let state: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    assert_eq!(state["tasks"].as_array().unwrap().len(), 1);
    assert_ne!(state["tasks"][0]["done"], true, "the revert put the open task back");
    let view: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("view.json")).unwrap()).unwrap();
    assert!(view["acts"]["add"]["list"] == "tasks", "the tile keeps its actions");
    let tools = replies.iter().find(|r| r["id"] == 7).unwrap()["result"]["tools"].as_array().unwrap().clone();
    let remind = tools.iter().find(|t| t["name"] == "remind").unwrap();
    assert!(remind["description"].as_str().unwrap().contains("It shows on the Today tile if one is on the desktop."));
    assert!(tools.iter().any(|t| t["name"] == "tile_act"));
    // An agent's tile declares its actions and its user text in render_ui.
    let (t, err) = reply(&replies, 8);
    assert!(!err, "{t}");
    let memo: Value = serde_json::from_str(&std::fs::read_to_string(home.join("artifacts/memo/view.json")).unwrap()).unwrap();
    assert_eq!((memo["user_text"].clone(), memo["acts"]["set"]["args"].clone()), (serde_json::json!(["memo"]), serde_json::json!({ "text": "text" })));
    assert!(text(9).contains("ran set"), "{}", text(9));
    let state: Value = serde_json::from_str(&std::fs::read_to_string(home.join("artifacts/memo/state.json")).unwrap()).unwrap();
    assert_eq!(state["memo"], "Postgres 16 for X");
}
