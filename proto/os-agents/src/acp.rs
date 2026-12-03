//! Minimal ACP (Agent Client Protocol) client for the in-app chat: spawns a harness's ACP agent
//! (`opencode acp`, `claude-code-acp`, `codex-acp`) and talks newline-delimited JSON-RPC over stdio. A
//! reader thread turns stdout lines into events on an async channel, so the UI wakes only when the agent
//! says something. The child is killed and reaped when the client is dropped.
use crate::model::Harness;
use crate::worker::which;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

pub enum Event {
    /// Reply to one of our requests.
    Response { id: u64, result: Option<Value>, error: Option<Value> },
    /// Notification from the agent (session/update).
    Notification { method: String, params: Value },
    /// Request from the agent (session/request_permission, fs/*); expects a reply.
    Request { id: Value, method: String, params: Value },
    /// The agent process exited.
    Exited,
}

/// The ACP agent program of a harness and its arguments, when installed. The OS agent's sessions belong
/// to the shell, so they have none here.
pub fn command(h: Harness) -> Option<(PathBuf, Vec<&'static str>)> {
    match h {
        Harness::OpenCode => which("opencode").map(|p| (p, vec!["acp"])),
        Harness::Claude => which("claude-code-acp").or_else(|| which("claude-agent-acp")).map(|p| (p, vec![])),
        Harness::Codex => which("codex-acp").map(|p| (p, vec![])),
        Harness::Os => None,
    }
}

/// The user's API keys as they are now (the same file the shell loads for its agent).
const LOAD_SECRETS: &str = "f=\"$HOME/.config/os/secrets.env\"; [ -f \"$f\" ] && { set -a; . \"$f\"; set +a; }; unset f; export PATH=\"$HOME/.npm-global/bin:$HOME/.local/bin:$PATH\";";

pub struct Client {
    child: Child,
    stdin: ChildStdin,
    next_id: u64,
}

impl Client {
    /// Starts the agent in `cwd`; its events arrive on the returned channel.
    pub fn spawn(program: &Path, args: &[&str], cwd: &Path) -> std::io::Result<(Self, async_channel::Receiver<Event>)> {
        let mut child = Command::new("sh")
            .arg("-c")
            .arg(format!("{LOAD_SECRETS} exec \"$0\" \"$@\""))
            .arg(program)
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| std::io::Error::other("no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| std::io::Error::other("no stdout"))?;
        let (tx, rx) = async_channel::unbounded();
        std::thread::Builder::new().name("os-agents-acp".into()).spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                let method = msg.get("method").and_then(|m| m.as_str()).map(str::to_string);
                let params = || msg.get("params").cloned().unwrap_or(Value::Null);
                let event = match (msg.get("id"), method) {
                    (Some(id), Some(method)) => Event::Request { id: id.clone(), method, params: params() },
                    (None, Some(method)) => Event::Notification { method, params: params() },
                    (Some(id), None) => Event::Response { id: id.as_u64().unwrap_or(0), result: msg.get("result").cloned(), error: msg.get("error").cloned() },
                    (None, None) => continue,
                };
                if tx.send_blocking(event).is_err() {
                    return;
                }
            }
            let _ = tx.send_blocking(Event::Exited);
        })?;
        Ok((Self { child, stdin, next_id: 1 }, rx))
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn write(&mut self, msg: Value) {
        let _ = writeln!(self.stdin, "{msg}");
        let _ = self.stdin.flush();
    }

    pub fn request(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.write(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        id
    }

    pub fn notify(&mut self, method: &str, params: Value) {
        self.write(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    pub fn respond(&mut self, id: Value, result: Value) {
        self.write(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    pub fn respond_error(&mut self, id: Value, message: &str) {
        self.write(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": message } }));
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
