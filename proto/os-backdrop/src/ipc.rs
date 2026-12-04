//! The NDJSON socket at `$XDG_RUNTIME_DIR/os/backdrop.sock` (design §3.7) and the `ctl` client.
//! Accepting and reading run on their own threads and feed the render loop through a calloop
//! channel, so a busy or stalled renderer never blocks a client.

use crate::Event;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Idle,
    Listening,
    Thinking,
    Tool,
    Reply,
    Alert,
    Offline,
    Stage,
}

/// A message from a client; the `t` field picks the variant.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum ClientMsg {
    State { mode: Mode },
    /// The tile the agent works on: centre and size as fractions of the output; null clears it.
    Focus { x: Option<f32>, y: Option<f32>, w: Option<f32>, h: Option<f32> },
    /// The shell's tile grid, in logical px, so the crop marks sit on its gutter crossings.
    Grid(Grid),
    Ring { x: f32, y: f32 },
    Light { preset: String, intensity: Option<f32>, ttl_s: Option<f32> },
    Stage { on: bool, floor_y: Option<f32> },
    Lock { locked: bool },
    /// A moment on the edge light: `done` (a reply arrived) or `error` (edge.rs).
    Edge { flash: String },
    /// The pointer over the desktop, as fractions of the output (parallax); null is the centre.
    Pointer { x: Option<f32>, y: Option<f32> },
    Ping { id: Value },
    /// The heartbeat (heartbeat.rs) in place of the light field: on fades it in, off fades its dots
    /// out and hands back to the field.
    Heartbeat { on: bool },
}

/// Crop-mark geometry: the mark of column `c`, row `r` sits at `(x + c·dx, y + r·dy)` rounded to
/// whole px, for `c` in `0..=cols`, `r ≥ 0`, and only where that y is at least `top`. `cols` 0 hides
/// the marks; `edit` brightens them (the desktop's edit mode).
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Grid {
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    pub cols: u32,
    pub top: f32,
    pub edit: bool,
}

/// A connected client's write half, used for `hello` and `pong`.
pub struct Reply(UnixStream);

impl Reply {
    pub fn send(&mut self, msg: &Value) {
        let mut line = msg.to_string();
        line.push('\n');
        if let Err(e) = self.0.write_all(line.as_bytes()) {
            log::debug!("ipc: reply dropped: {e}");
        }
    }
}

pub fn socket_path(runtime: &Path) -> PathBuf {
    runtime.join("os").join("backdrop.sock")
}

/// Binds the socket and serves clients on background threads. `hello` is sent to every client
/// as soon as it connects.
pub fn serve(path: &Path, hello: Value, events: Sender<Event>) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::thread::Builder::new().name("ipc-accept".into()).spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => client(stream, &hello, events.clone()),
                Err(e) => log::warn!("ipc: accept: {e}"),
            }
        }
    })?;
    Ok(())
}

fn client(stream: UnixStream, hello: &Value, events: Sender<Event>) {
    let Ok(write) = stream.try_clone() else { return };
    let mut reply = Reply(write);
    reply.send(hello);
    let spawned = std::thread::Builder::new().name("ipc-client".into()).spawn(move || {
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<ClientMsg>(&line) {
                Ok(msg) => {
                    let reply = match msg {
                        ClientMsg::Ping { .. } => reply.0.try_clone().ok().map(Reply),
                        _ => None,
                    };
                    if events.send(Event::Msg(msg, reply)).is_err() {
                        break;
                    }
                }
                Err(e) => log::warn!("ipc: bad message {line:?}: {e}"),
            }
        }
    });
    if let Err(e) = spawned {
        log::warn!("ipc: client thread: {e}");
    }
}

// ---- `os-backdrop ctl` ------------------------------------------------------------------

/// Positional fields per message kind, so `ctl light center 1.0` and `ctl ring 0.5 0.95` work.
fn positional(kind: &str) -> &'static [&'static str] {
    match kind {
        "state" => &["mode"],
        "focus" => &["x", "y", "w", "h"],
        "ring" => &["x", "y"],
        "grid" => &["x", "y", "dx", "dy", "cols", "top", "edit"],
        "light" => &["preset", "intensity", "ttl_s"],
        "stage" => &["on", "floor_y"],
        "lock" => &["locked"],
        "edge" => &["flash"],
        "pointer" => &["x", "y"],
        "ping" => &["id"],
        "heartbeat" => &["on"],
        _ => &[],
    }
}

fn scalar(s: &str) -> Value {
    match s {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        "null" => Value::Null,
        // Whole numbers stay integers, so they also fill integer fields (`grid` cols).
        _ => match s.parse::<i64>() {
            Ok(n) => Value::from(n),
            Err(_) => s
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map_or_else(|| Value::String(s.to_string()), Value::Number),
        },
    }
}

/// Builds a message from `ctl` arguments: either one raw JSON object, or a kind followed by
/// positional values and `key value` pairs (`ctl light center intensity 1.0`).
pub fn ctl_message(args: &[String]) -> Result<Value, String> {
    let Some(kind) = args.first() else {
        return Err("usage: os-backdrop ctl <json> | <kind> [values] [key value]...".into());
    };
    if kind.starts_with('{') {
        return serde_json::from_str(kind).map_err(|e| format!("bad json: {e}"));
    }
    let names = positional(kind);
    if names.is_empty() {
        return Err(format!("unknown message kind: {kind}"));
    }
    let mut obj = Map::new();
    obj.insert("t".into(), json!(kind));
    let mut rest = args[1..].iter();
    let mut next_positional = names.iter();
    while let Some(arg) = rest.next() {
        if names.contains(&arg.as_str()) && !obj.contains_key(arg.as_str()) {
            if let Some(value) = rest.next() {
                obj.insert(arg.clone(), scalar(value));
                continue;
            }
        }
        let name = next_positional.find(|n| !obj.contains_key(**n));
        let Some(name) = name else { return Err(format!("unexpected argument: {arg}")) };
        obj.insert((*name).into(), scalar(arg));
    }
    if kind == "ping" && !obj.contains_key("id") {
        obj.insert("id".into(), json!(1));
    }
    Ok(Value::Object(obj))
}

/// Sends one message; for `ping`, waits up to 1 s for the matching `pong` and prints it with the
/// round-trip time. Exit code 0 on success.
pub fn ctl(path: &Path, args: &[String]) -> i32 {
    let msg = match ctl_message(args) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("os-backdrop ctl: {e}");
            return 2;
        }
    };
    let mut stream = match UnixStream::connect(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("os-backdrop ctl: {}: {e}", path.display());
            return 1;
        }
    };
    let started = Instant::now();
    let line = format!("{msg}\n");
    if let Err(e) = stream.write_all(line.as_bytes()) {
        eprintln!("os-backdrop ctl: send: {e}");
        return 1;
    }
    if msg["t"] != "ping" {
        return 0;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if v["t"] == "pong" && v["id"] == msg["id"] {
            println!("{line} {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
            return 0;
        }
    }
    eprintln!("os-backdrop ctl: no pong within 1 s");
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn ctl_shorthand() {
        let m = ctl_message(&args("light center intensity 1.0")).unwrap();
        assert_eq!(m, json!({"t":"light","preset":"center","intensity":1.0}));
        let m = ctl_message(&args("ring 0.5 0.95")).unwrap();
        assert_eq!(m, json!({"t":"ring","x":0.5,"y":0.95}));
        let m = ctl_message(&args("grid 93 69 222 182 6")).unwrap();
        assert_eq!(m, json!({"t":"grid","x":93,"y":69,"dx":222,"dy":182,"cols":6}));
        let m = ctl_message(&args("ping")).unwrap();
        assert_eq!(m["id"], 1);
        assert!(ctl_message(&args("nope 1")).is_err());
    }

    #[test]
    fn messages_parse() {
        let m: ClientMsg = serde_json::from_str(r#"{"t":"state","mode":"thinking"}"#).unwrap();
        assert_eq!(m, ClientMsg::State { mode: Mode::Thinking });
        let m: ClientMsg = serde_json::from_str(r#"{"t":"focus","x":null}"#).unwrap();
        assert_eq!(m, ClientMsg::Focus { x: None, y: None, w: None, h: None });
        let m: ClientMsg =
            serde_json::from_str(r#"{"t":"grid","x":93,"y":69,"dx":222,"dy":182,"cols":6,"top":60}"#).unwrap();
        assert_eq!(m, ClientMsg::Grid(Grid { x: 93.0, y: 69.0, dx: 222.0, dy: 182.0, cols: 6, top: 60.0, edit: false }));
        let m: ClientMsg =
            serde_json::from_str(r#"{"t":"light","preset":"top","intensity":0.5,"ttl_s":60}"#).unwrap();
        assert!(matches!(m, ClientMsg::Light { ttl_s: Some(t), .. } if t == 60.0));
        let m: ClientMsg = serde_json::from_str(r#"{"t":"pointer","x":0.25,"y":0.75}"#).unwrap();
        assert_eq!(m, ClientMsg::Pointer { x: Some(0.25), y: Some(0.75) });
        let m: ClientMsg = serde_json::from_str(&ctl_message(&args("heartbeat true")).unwrap().to_string()).unwrap();
        assert_eq!(m, ClientMsg::Heartbeat { on: true });
        let m: ClientMsg = serde_json::from_str(&ctl_message(&args("edge done")).unwrap().to_string()).unwrap();
        assert_eq!(m, ClientMsg::Edge { flash: "done".into() });
    }
}
