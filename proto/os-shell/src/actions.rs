//! Direct actions: a Button's `run` argv (checked against os_genui::action's allowlist) runs here,
//! off the UI thread, without the agent. Control commands (playerctl, wpctl...) are waited for with
//! a timeout; apps (os-term, xdg-open...) are started detached. When a run ends, the tile's data
//! source is refreshed at once so the tile shows the new state (playing / paused...).
//!
//! [`run_with_timeout`] is shared with the command data sources (datasrc.rs).
use crate::wake::{channel, Sender};
use os_genui::action::{self, Run};
use os_genui::RunState;
use std::collections::HashMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// How long a failed key keeps its NEEDS-YOU red.
const FAILED_FOR: Duration = Duration::from_secs(3);

/// A finished run: (artifact, button key, error).
type Done = (String, String, Option<String>);

pub struct Actions {
    states: HashMap<String, (RunState, Instant)>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    /// Tiles whose run failed since the shell last looked (their error cue, cue.rs).
    pub failed: Vec<String>,
}

/// Runs `cmd`, killing it after `timeout`. Returns stdout on a zero exit, else stderr (or why).
pub fn run_with_timeout(cmd: Command, timeout: Duration) -> Result<Vec<u8>, String> {
    let (ok, stdout, why) = run_capture(cmd, timeout)?;
    if ok {
        Ok(stdout)
    } else {
        Err(why)
    }
}

/// Runs `cmd`, killing it after `timeout`: (zero exit, stdout, stderr or the exit code when it said
/// nothing). Err when it could not start or timed out.
pub fn run_capture(mut cmd: Command, timeout: Duration) -> Result<(bool, Vec<u8>, String), String> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    // Drain the pipes on their own threads so a chatty child never blocks on a full pipe.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("timed out after {} s", timeout.as_secs_f32()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    let why = String::from_utf8_lossy(&stderr).trim().to_string();
    let why = if why.is_empty() && !status.success() { format!("exit {}", status.code().unwrap_or(-1)) } else { why };
    Ok((status.success(), stdout, why))
}

/// Starts an app detached from the shell (its own session), so it outlives it. Reaped off the UI thread.
fn launch(argv: &[String]) -> Result<(), String> {
    let mut cmd = Command::new(&argv[0]);
    crate::childenv::for_app(&mut cmd).args(&argv[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn execute(run: &Run) -> Result<(), String> {
    // Checked again here: view.json is a file on disk, not only what os-mcp accepted.
    let run = action::check(&run.argv)?;
    if run.detach {
        return launch(&run.argv);
    }
    // A media key that names no player goes to the one the media tile shows (the playing one).
    let argv = if run.argv[0] == "playerctl" { crate::media::aim(&run.argv, crate::media::active_player()) } else { run.argv };
    let mut cmd = Command::new(&argv[0]);
    crate::childenv::for_app(&mut cmd).args(&argv[1..]);
    run_with_timeout(cmd, Duration::from_millis(action::TIMEOUT_MS)).map(|_| ())
}

impl Actions {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self { states: HashMap::new(), tx, rx, failed: Vec::new() }
    }

    /// Starts a run for button `key` of `artifact`. A key that is still running ignores the press.
    pub fn start(&mut self, artifact: String, key: String, run: Run) {
        if matches!(self.states.get(&key), Some((RunState::Pending, _))) {
            return;
        }
        log::info!("[run] {artifact}: {}", run.argv.join(" "));
        self.states.insert(key.clone(), (RunState::Pending, Instant::now()));
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let error = execute(&run).err();
            let _ = tx.send((artifact, key, error));
        });
    }

    /// Marks a key of `artifact` failed without a run (a tile app's operations were refused).
    pub fn fail(&mut self, artifact: &str, key: String, why: String) {
        self.states.insert(key, (RunState::Failed(why), Instant::now()));
        self.failed.push(artifact.to_string());
    }

    pub fn state(&self, key: &str) -> RunState {
        match self.states.get(key) {
            Some((RunState::Failed(_), at)) if at.elapsed() >= FAILED_FOR => RunState::Idle,
            Some((st, _)) => st.clone(),
            None => RunState::Idle,
        }
    }

    /// When a failed key's red runs out (a deadline of the state loop).
    pub fn wake_at(&self) -> Option<Instant> {
        self.states.values().filter(|(st, _)| matches!(st, RunState::Failed(_))).map(|(_, at)| *at + FAILED_FOR).min()
    }

    /// Collects finished runs. Returns the artifacts whose source should refresh now, and whether a
    /// key changed its look (a run ended, or a failure's red ran out).
    pub fn tick(&mut self) -> (Vec<String>, bool) {
        let mut refresh = Vec::new();
        let mut changed = false;
        while let Ok((artifact, key, error)) = self.rx.try_recv() {
            match error {
                Some(why) => {
                    log::warn!("[run] {artifact} {key}: {why}");
                    self.states.insert(key, (RunState::Failed(why), Instant::now()));
                    self.failed.push(artifact.clone());
                }
                None => {
                    self.states.remove(&key);
                }
            }
            refresh.push(artifact);
            changed = true;
        }
        let before = self.states.len();
        self.states.retain(|_, (st, at)| !matches!(st, RunState::Failed(_)) || at.elapsed() < FAILED_FOR);
        changed |= self.states.len() != before;
        (refresh, changed)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn timeout_kills_and_output_returns() {
        let mut sleepy = Command::new("sleep");
        sleepy.arg("5");
        let t = Instant::now();
        assert!(run_with_timeout(sleepy, Duration::from_millis(200)).unwrap_err().contains("timed out"));
        assert!(t.elapsed() < Duration::from_secs(2));
        let mut echo = Command::new("echo");
        echo.arg("hi");
        assert_eq!(run_with_timeout(echo, Duration::from_secs(2)).unwrap(), b"hi\n");
        assert!(run_with_timeout(Command::new("false"), Duration::from_secs(2)).is_err());
    }

    #[test]
    fn refused_runs_fail_without_running() {
        let mut a = Actions::new();
        a.start("t".into(), "k".into(), Run { argv: vec!["sh".into(), "-c".into(), "true".into()], detach: false });
        for _ in 0..100 {
            if a.tick().1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(a.state("k"), RunState::Failed(why) if why.contains("not an allowed program")));
    }
}
