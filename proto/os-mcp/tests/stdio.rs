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
    let home = scratch(fixture);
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
