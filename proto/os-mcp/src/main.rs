//! os-mcp: the LLM-first OS's MCP server (stdio, newline-delimited JSON-RPC).
//! Tools are registered per module (registry.rs): tiles, bulk chores, decks, history, desktop editing,
//! preview, the design guide, OS tools, memory and the attic. When settings.json `lang` changes, the server sends
//! notifications/tools/list_changed, because descriptions and results name the UI language.
//!
//! CLI: `os-mcp desktop-revert <snapshot>` restores a desktop snapshot (the shell's REVERT chip and time
//! scrubber run it); `os-mcp desktop-snapshot auto` takes the shell's snapshot after the desktop changed;
//! `os-mcp tile-revert <id> <version>` restores a tile from its history (the shell's Info view runs it);
//! `os-mcp tile-export <id>` writes ~/Documents/Tiles/<id>.tile; `os-mcp tile-import --plan <path>`
//! prints what a .tile file will do (JSON) and `os-mcp tile-import <path>` brings it in (portable.rs);
//! `os-mcp --caps` prints what this server supports (os-ws reads it); `os-mcp seed-fixed --defs <path>`
//! writes the fixed tiles of the intent workspaces and `os-mcp seed-tiles --defs <path>` the catalog tiles an
//! accepted workspace starts with. `OS_MCP_PROFILE=composer` restricts the tools for
//! workspace compose turns (workspaces.rs). Downloads (media.rs): `os-mcp media-start <audio|video> <url>`,
//! `os-mcp media-cancel <id>` (the shell's download keys), `os-mcp media-jobs` (the download tiles' data)
//! and `os-mcp media-run <id>` (a job's own runner). `os-mcp artifacts-list` is the artifacts tile's data.
#[path = "../../prefix.rs"]
mod prefix;
mod agentstate;
mod artifact;
mod attic;
mod autofix;
mod bays;
mod brief;
mod bulk;
mod catalog;
mod collections;
mod deck;
mod deck_lint;
mod desktop;
mod draft;
mod fsops;
mod history;
mod intents;
mod inbox;
mod kits;
mod lang;
mod layout;
mod media;
mod memory;
mod notes;
mod ostools;
mod patch;
mod paths;
/// The plate ring (os-ui keeps the one list; this crate does not link gpui).
#[path = "../../os-ui/src/plates.rs"]
mod plates;
mod portable;
mod preview;
mod probe;
mod provenance;
mod recipes;
mod registry;
mod rules;
mod scrolls;
mod setext;
mod sizes;
mod spec;
mod taste;
mod tileact;
mod tileform;
mod tiles;
mod timeline;
mod turnlog;
mod video;
mod workspaces;

use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::sync::{Mutex, Once};
use std::time::Duration;

static STDOUT: Mutex<()> = Mutex::new(());

fn send(msg: &Value) {
    let _guard = STDOUT.lock();
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{msg}");
    let _ = out.flush();
}

/// Watches the UI language and tells the client to re-read the tool list when it changes (one watcher per process).
fn watch_lang() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| {
            let mut current = paths::ui_lang();
            loop {
                std::thread::sleep(Duration::from_secs(2));
                let now = paths::ui_lang();
                if now != current {
                    current = now;
                    send(&json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }));
                }
            }
        });
    });
}

fn handle(method: &str, params: &Value) -> Result<Value, (i64, &'static str)> {
    match method {
        "initialize" => {
            watch_lang();
            Ok(json!({
                "protocolVersion": params.get("protocolVersion").cloned().unwrap_or(json!("2025-06-18")),
                "capabilities": { "tools": { "listChanged": true } },
                "serverInfo": { "name": "os", "version": env!("CARGO_PKG_VERSION") }
            }))
        }
        "tools/list" => Ok(json!({ "tools": registry::list() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            Ok(match registry::call(name, &args) {
                Ok(reply) => {
                    let mut content = vec![json!({ "type": "text", "text": reply.text })];
                    if let Some(img) = reply.image {
                        content.push(json!({ "type": "image", "data": img.base64, "mimeType": img.mime }));
                    }
                    json!({ "content": content })
                }
                Err(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": true }),
            })
        }
        "ping" => Ok(json!({})),
        _ => Err((-32601, "method not found")),
    }
}

fn serve() {
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            send(&json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "parse error" } }));
            continue;
        };
        let Some(id) = msg.get("id").cloned() else { continue }; // notifications: no reply
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        match handle(method, &params) {
            Ok(result) => send(&json!({ "jsonrpc": "2.0", "id": id, "result": result })),
            Err((code, message)) => send(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => serve(),
        ["--caps"] => println!("{}", json!(workspaces::CAPS)),
        // The tile catalog with its previews, for the shell's catalog panel (catalog.rs).
        ["catalog"] => println!("{}", catalog::dump()),
        // Read-only facts about the agent for the catalog's agent widgets (agentstate.rs).
        ["agent-state", what] => match agentstate::run(what) {
            Ok(v) => println!("{v}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        },
        // The download tiles' data, and their keys (the shell runs these; media.rs checks everything).
        ["media-jobs"] => println!("{}", media::tile_data(&media::list(), &media::media_dir())),
        ["media-start", kind, url] => match media::Kind::parse(kind).and_then(|k| media::start(url, k, media::Quality::Best)) {
            Ok(job) => println!("{}", job.id),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        ["media-cancel", id] => match media::cancel(id) {
            Ok(job) => println!("{}", job.id),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        ["media-run", id] => {
            if let Err(e) = media::run_job(id) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        // The artifacts tile's data: the documents in the artifacts panel's order (scrolls.rs).
        ["artifacts-list"] => println!("{}", scrolls::tile_data()),
        ["seed-fixed", "--defs", path] => match workspaces::seed_fixed(path) {
            Ok(text) => println!("{text}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        ["seed-tiles", "--defs", path] => match workspaces::seed_tiles(path) {
            Ok(text) => println!("{text}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        ["tile-export", id] => match portable::export(id) {
            Ok(path) => println!("{}", path.display()),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        ["tile-import", "--plan", path] => match portable::read(std::path::Path::new(path)) {
            Ok(doc) => println!("{}", portable::plan(&doc).to_json()),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        // `--as <file name>`: the path is the shell's private copy of the file the user opened.
        ["tile-import", path] | ["tile-import", "--as", _, path] => match portable::import(std::path::Path::new(path), (args.len() == 4).then(|| args[2].as_str())) {
            Ok(text) => println!("{text}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        // The tile edit sheet's form and its edits (tileform.rs); an edit's failure is JSON on stdout too.
        ["tile-form", id] => match tileform::form(id) {
            Ok(v) => println!("{v}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        ["tile-edit", json] => match serde_json::from_str::<Value>(json).map_err(|e| tileform::Failed { error: e.to_string(), field: String::new() }).and_then(|e| tileform::edit(&e)) {
            Ok(v) => println!("{v}"),
            Err(f) => {
                println!("{}", f.to_json());
                std::process::exit(1);
            }
        },
        ["tile-revert", id, version] => match history::restore(id, version.parse().unwrap_or(0)) {
            Ok(text) => println!("{text}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        // One tool from the command line (the shell's action chips): `os-mcp tool <name> '<json args>'`.
        ["tool", name, json] => match registry::call(name, &serde_json::from_str(json).unwrap_or(json!({}))) {
            Ok(reply) => println!("{}", reply.text),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        // The shell's snapshot after the desktop changed (the time scrubber's steps); nothing when unchanged.
        ["desktop-snapshot", "auto"] => match desktop::auto_snapshot() {
            Ok(name) => println!("{}", name.unwrap_or_default()),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        ["desktop-revert", name] => match desktop::revert(name) {
            Ok(text) => println!("{text}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        _ => {
            eprintln!("usage: os-mcp (MCP server on stdio) | os-mcp catalog | os-mcp agent-state <what> | os-mcp desktop-revert <snapshot> | os-mcp tool <name> <json> | os-mcp tile-revert <id> <version> | os-mcp --caps | os-mcp seed-fixed --defs <path> | os-mcp seed-tiles --defs <path>");
            std::process::exit(2);
        }
    }
}
