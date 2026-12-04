//! Minimal ACP (Agent Client Protocol) client: spawns the agent as a child process and talks
//! newline-delimited JSON-RPC over stdio. Reading happens on a separate thread; the UI drains
//! events every frame with `try_recv`.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::thread;

pub enum Event {
    /// Reply to one of our requests.
    Response { id: u64, result: Option<Value>, error: Option<Value> },
    /// Notification from the agent (session/update etc.).
    Notification { method: String, params: Value },
    /// Request from the agent to us (session/request_permission etc.); expects a reply.
    Request { id: Value, method: String, params: Value },
    /// The agent process exited.
    Exited,
}

pub struct Client {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Event>,
    next_id: u64,
}

impl Client {
    /// `env` is added to the agent's environment; `cwd` is its working folder (default: the shell's).
    pub fn spawn(cmd: &str, env: &[(&str, String)], cwd: Option<&std::path::Path>) -> std::io::Result<Self> {
        let mut command = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", cmd]);
            c
        } else {
            let mut c = Command::new("sh");
            // The user's API keys as they are now; CLIs installed with npm live in ~/.npm-global/bin.
            c.args(["-c", &format!("{} export PATH=\"$HOME/.npm-global/bin:$PATH\"; exec {cmd}", crate::childenv::LOAD_SECRETS)]);
            crate::childenv::for_agent(&mut c);
            c
        };
        command.envs(env.iter().map(|(k, v)| (*k, v.as_str())));
        if let Some(dir) = cwd {
            command.current_dir(dir);
        }
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command.spawn()?;
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = crate::wake::channel();

        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                let method = msg.get("method").and_then(|m| m.as_str()).map(str::to_string);
                let event = match (msg.get("id"), method) {
                    (Some(id), Some(method)) => Event::Request {
                        id: id.clone(),
                        method,
                        params: msg.get("params").cloned().unwrap_or(Value::Null),
                    },
                    (None, Some(method)) => Event::Notification {
                        method,
                        params: msg.get("params").cloned().unwrap_or(Value::Null),
                    },
                    (Some(id), None) => Event::Response {
                        id: id.as_u64().unwrap_or(0),
                        result: msg.get("result").cloned(),
                        error: msg.get("error").cloned(),
                    },
                    (None, None) => continue,
                };
                if tx.send(event).is_err() {
                    return;
                }
            }
            let _ = tx.send(Event::Exited);
        });

        Ok(Self { child, stdin, rx, next_id: 1 })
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

    /// Fire-and-forget notification (e.g. session/cancel).
    pub fn notify(&mut self, method: &str, params: Value) {
        self.write(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    pub fn respond(&mut self, id: Value, result: Value) {
        self.write(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    pub fn try_recv(&self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        // Reap it (SIGKILL is immediate), so a reconnect or an exited agent leaves no zombie.
        let _ = self.child.wait();
    }
}
