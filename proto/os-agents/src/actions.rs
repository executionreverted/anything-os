//! Side effects the user asks for: resume a session in a terminal, open its folder, ask the OS agent.
//! Programs run detached (setsid -f) so they outlive the hub. Session files are never modified.
use crate::model::*;
use crate::worker::which;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn spawn_detached(program: &str, args: &[String]) -> std::io::Result<()> {
    let mut child = Command::new("setsid").arg("-f").arg(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    // `setsid -f` forks and exits right away; reap it so no zombie is left.
    child.wait()?;
    Ok(())
}

/// The command that reopens a session interactively, or None when it cannot be resumed here.
pub fn resume_command(s: &Session) -> Option<Vec<String>> {
    if s.cwd.is_empty() || !Path::new(&s.cwd).is_dir() {
        return None;
    }
    let bin = |name: &str| which(name).map(|p| p.to_string_lossy().into_owned());
    match s.harness {
        Harness::Claude => Some(vec![bin("claude")?, "--resume".into(), s.id.clone()]),
        Harness::Codex => Some(vec![bin("codex")?, "resume".into(), s.id.clone()]),
        Harness::OpenCode => Some(vec![bin("opencode")?, "--session".into(), s.id.clone()]),
        // The shell owns this session; a second client on it would fight over the same conversation.
        Harness::Os => None,
    }
}

pub fn resume(s: &Session) -> std::io::Result<()> {
    let cmd = resume_command(s).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "not resumable here"))?;
    log::info!("[resume] {} session {}", s.harness.slug(), s.id);
    let mut args = vec!["--working-directory".to_string(), s.cwd.clone(), "-e".to_string()];
    args.extend(cmd);
    spawn_detached("os-term", &args)
}

pub fn open_folder(dir: &str) -> std::io::Result<()> {
    if dir.is_empty() || !Path::new(dir).is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "folder not found"));
    }
    spawn_detached("os-files", &[dir.to_string()])
}

/// Where the transcript lives, as the agent should be told.
pub fn session_ref(s: &Session) -> String {
    match s.harness {
        Harness::OpenCode | Harness::Os => format!("{} (session {} in {})", s.harness.slug(), s.id, s.source.display()),
        _ => format!("{} {}", s.harness.slug(), s.source.display()),
    }
}

/// Appends a request to the shell's inbox (~/.local/state/os-shell/inbox); the shell forwards it to the agent.
pub fn ask_os_agent(s: &Session) -> std::io::Result<()> {
    let dir = home().join(".local/state/os-shell");
    std::fs::create_dir_all(&dir)?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("inbox"))?;
    log::info!("[ask] {} session {}", s.harness.slug(), s.id);
    writeln!(f, "Summarize this agent session and what's left to do: {}", session_ref(s))
}
