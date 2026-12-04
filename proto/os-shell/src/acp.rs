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
    /// Unless the agent policy allows sudo (agentpolicy.rs), the agent starts with no_new_privs: nothing
    /// it runs gains privileges (sudo, pkexec, su and other setuid programs fail), whatever the command.
    /// OpenCode's local server gets a password (`server_env`) and ignores project config in its folder.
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
        command.envs(server_env());
        command.envs(env.iter().map(|(k, v)| (*k, v.as_str())));
        #[cfg(unix)]
        if !crate::agentpolicy::load().sudo {
            no_new_privs(&mut command);
        }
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

/// Sets no_new_privs in the child before it runs the agent (fails the spawn if the kernel refuses).
#[cfg(unix)]
fn no_new_privs(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: prctl is async-signal-safe and touches no memory of the parent.
    unsafe {
        command.pre_exec(|| {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// The environment that locks OpenCode's local HTTP server (it listens on 127.0.0.1 for its own ACP
/// bridge): a random password made once per shell start, never stored or logged, so no other local
/// program (or web page, through DNS rebinding) can drive the agent through it; and no project-level
/// opencode.json, .opencode/ or AGENTS.md from the agent's folder.
fn server_env() -> [(&'static str, String); 2] {
    static PASSWORD: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let password = PASSWORD.get_or_init(random_hex).clone();
    [("OPENCODE_SERVER_PASSWORD", password), ("OPENCODE_DISABLE_PROJECT_CONFIG", "1".into())]
}

/// 32 random bytes as hex (the kernel's CSPRNG); a time-and-pid fallback only where /dev/urandom is missing.
fn random_hex() -> String {
    use std::io::Read;
    let mut buf = [0u8; 32];
    let ok = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut buf)).is_ok();
    if !ok {
        use std::hash::{BuildHasher, Hasher};
        for (i, chunk) in buf.chunks_mut(8).enumerate() {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_usize(i);
            h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
            chunk.copy_from_slice(&h.finish().to_le_bytes());
        }
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        // Reap it (SIGKILL is immediate), so a reconnect or an exited agent leaves no zombie.
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn server_password_is_random_hex_and_stable() {
        let a = super::server_env();
        assert_eq!(a[0].1.len(), 64);
        assert!(a[0].1.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(a[0].1, super::server_env()[0].1);
        assert_ne!(super::random_hex(), super::random_hex());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_new_privs_reaches_the_child() {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", "grep NoNewPrivs /proc/self/status"]);
        super::no_new_privs(&mut c);
        let out = c.output().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains('1'), "{}", String::from_utf8_lossy(&out.stdout));
    }
}
