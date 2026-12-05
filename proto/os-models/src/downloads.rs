//! The download queue: pulls run one at a time, in the order asked for; the rest wait. A pull can be
//! paused (its connection is dropped; Ollama keeps the bytes it has, and the next pull of the same
//! model goes on from there), resumed (back in the queue), or removed. Before a pull starts, and again
//! once Ollama has said how big it is, the free space of the models folder is checked; a pull that
//! would not fit stops with the sizes in its line instead of filling the disk.
//!
//! Waiting and paused pulls outlive the window: the list is kept in
//! ~/.local/state/os/models-downloads.json (`[{"model", "completed", "total"}]`) and comes back paused
//! the next time the app opens. Closing the window while a pull runs asks first.
//!
//! This file is the queue's state machine only; main.rs starts and stops the threads it asks for.
use crate::ollama::Progress;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Room kept free on the models disk beyond the download itself.
pub const MARGIN: u64 = 1 << 30;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Queued,
    Running,
    Paused,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub model: String,
    pub state: State,
    /// The last progress seen (kept while paused, so the bar stays where it stopped).
    pub progress: Progress,
    /// The download size the library knew before the pull started (0: unknown).
    pub size_hint: u64,
    /// The free-space check against Ollama's own total was done for this run.
    pub space_checked: bool,
}

/// How a running pull ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done,
    /// Its connection was dropped on purpose (pause, remove, closing).
    Stopped,
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Queue {
    pub items: Vec<Item>,
}

impl Queue {
    fn find(&mut self, model: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.model == model)
    }

    pub fn get(&self, model: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.model == model)
    }

    pub fn contains(&self, model: &str) -> bool {
        self.get(model).is_some()
    }

    /// Asks for a pull; one already in the list is resumed instead. Returns whether anything changed.
    pub fn add(&mut self, model: &str, size_hint: u64) -> bool {
        if let Some(i) = self.find(model) {
            return match i.state {
                State::Paused | State::Failed(_) => {
                    i.state = State::Queued;
                    true
                }
                _ => false,
            };
        }
        self.items.push(Item { model: model.to_string(), state: State::Queued, progress: Progress::default(), size_hint, space_checked: false });
        true
    }

    pub fn running(&self) -> usize {
        self.items.iter().filter(|i| i.state == State::Running).count()
    }

    /// Waiting or running: what closing the window would stop.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn active(&self) -> usize {
        self.items.iter().filter(|i| matches!(i.state, State::Running | State::Queued)).count()
    }

    /// The next pull to start: the first waiting one, when none runs.
    pub fn next_to_start(&self) -> Option<String> {
        if self.running() > 0 {
            return None;
        }
        self.items.iter().find(|i| i.state == State::Queued).map(|i| i.model.clone())
    }

    pub fn started(&mut self, model: &str) {
        if let Some(i) = self.find(model) {
            i.state = State::Running;
            i.space_checked = false;
        }
    }

    /// Pauses a waiting or running pull. Returns whether a running one must be stopped.
    pub fn pause(&mut self, model: &str) -> bool {
        match self.find(model) {
            Some(i) if i.state == State::Running => {
                i.state = State::Paused;
                true
            }
            Some(i) if i.state == State::Queued => {
                i.state = State::Paused;
                false
            }
            _ => false,
        }
    }

    pub fn resume(&mut self, model: &str) -> bool {
        match self.find(model) {
            Some(i) if matches!(i.state, State::Paused | State::Failed(_)) => {
                i.state = State::Queued;
                true
            }
            _ => false,
        }
    }

    /// Takes a pull off the list. Returns whether it was running (its thread must be stopped).
    pub fn remove(&mut self, model: &str) -> bool {
        let running = self.get(model).is_some_and(|i| i.state == State::Running);
        self.items.retain(|i| i.model != model);
        running
    }

    /// Stops a running pull with a reason (the disk check): it stays in the list, failed.
    pub fn fail(&mut self, model: &str, why: String) -> bool {
        match self.find(model) {
            Some(i) => {
                let was_running = i.state == State::Running;
                i.state = State::Failed(why);
                was_running
            }
            None => false,
        }
    }

    /// A running pull's thread ended. A finished one leaves the list; one stopped on purpose keeps the
    /// state the user gave it (paused, failed, or already removed).
    pub fn finished(&mut self, model: &str, outcome: Outcome) {
        match outcome {
            Outcome::Done => self.items.retain(|i| i.model != model),
            Outcome::Stopped => {}
            Outcome::Failed(e) => {
                if let Some(i) = self.find(model).filter(|i| i.state == State::Running) {
                    i.state = State::Failed(e);
                }
            }
        }
    }

    pub fn set_progress(&mut self, model: &str, p: Progress) {
        if let Some(i) = self.find(model) {
            i.progress = p;
        }
    }

    /// Everything still to do, for the state file: each pull as it will come back (paused).
    pub fn to_json(&self) -> Value {
        Value::Array(self.items.iter().map(|i| json!({ "model": i.model, "completed": i.progress.completed(), "total": i.progress.total().max(i.size_hint) })).collect())
    }

    /// The state file's list, every pull paused (bad names are dropped).
    pub fn from_json(v: &Value) -> Queue {
        let mut q = Queue::default();
        for e in v.as_array().into_iter().flatten() {
            let Some(model) = e["model"].as_str().filter(|m| crate::names::model_ok(m)) else { continue };
            if q.contains(model) {
                continue;
            }
            let (done, total) = (e["completed"].as_u64().unwrap_or(0), e["total"].as_u64().unwrap_or(0));
            let mut progress = Progress::default();
            if total > 0 {
                progress.layers.push(("saved".into(), done.min(total), total));
            }
            q.items.push(Item { model: model.to_string(), state: State::Paused, progress, size_hint: total, space_checked: false });
        }
        q
    }
}

/// Whether `remaining` bytes fit in `free` with the margin kept.
pub fn fits(free: u64, remaining: u64) -> bool {
    free >= remaining.saturating_add(MARGIN)
}

/// Free bytes on the file system of `path` (its nearest existing parent when it is missing or
/// unreadable, as /var/lib/ollama is for the session user).
pub fn free_bytes(path: &Path) -> Option<u64> {
    let mut p = Some(path);
    while let Some(dir) = p {
        if let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) {
            let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
            if unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0 {
                return Some(s.f_bavail as u64 * s.f_frsize as u64);
            }
        }
        p = dir.parent();
    }
    None
}

/// Ollama's network errors in plain words (it reports Go's dial errors as they are).
pub fn friendly(e: &str) -> Option<&'static str> {
    let e = e.to_ascii_lowercase();
    if ["no such host", "network is unreachable", "dial tcp", "i/o timeout", "connection refused", "tls handshake timeout", "temporary failure in name resolution"].iter().any(|k| e.contains(k)) {
        Some("no_network")
    } else if e.contains("no space left") {
        Some("no_space")
    } else if e.contains("file does not exist") || e.contains("manifest unknown") || e.contains("not found") {
        Some("no_such_model")
    } else {
        None
    }
}

pub fn state_path() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| {
        std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp")).join(".local/state")
    });
    state.join("os/models-downloads.json")
}

pub fn load(path: &Path) -> Queue {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).map(|v| Queue::from_json(&v)).unwrap_or_default()
}

/// Writes the list (an empty list removes the file).
pub fn save(path: &Path, q: &Queue) {
    if q.items.is_empty() {
        let _ = std::fs::remove_file(path);
        return;
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, q.to_json().to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ollama::PullEvent;

    fn states(q: &Queue) -> Vec<(String, State)> {
        q.items.iter().map(|i| (i.model.clone(), i.state.clone())).collect()
    }

    #[test]
    fn one_at_a_time_in_order() {
        let mut q = Queue::default();
        assert!(q.add("a:1", 0) && q.add("b:1", 5) && q.add("c:1", 0));
        assert!(!q.add("a:1", 0), "already waiting");
        assert_eq!(q.next_to_start().as_deref(), Some("a:1"));
        q.started("a:1");
        assert_eq!(q.next_to_start(), None, "one runs");
        assert_eq!((q.running(), q.active()), (1, 3));
        q.finished("a:1", Outcome::Done);
        assert!(!q.contains("a:1"));
        assert_eq!(q.next_to_start().as_deref(), Some("b:1"));
    }

    #[test]
    fn pause_resume_remove() {
        let mut q = Queue::default();
        q.add("a:1", 0);
        q.add("b:1", 0);
        q.started("a:1");
        assert!(q.pause("a:1"), "a running pull must be stopped");
        // Its thread ends after the stop: the pause stays.
        q.finished("a:1", Outcome::Stopped);
        assert_eq!(q.get("a:1").unwrap().state, State::Paused);
        assert_eq!(q.next_to_start().as_deref(), Some("b:1"));
        assert!(!q.pause("b:1"), "a waiting pull has no thread");
        assert_eq!(q.next_to_start(), None);
        assert!(q.resume("a:1") && !q.resume("a:1"));
        assert_eq!(q.next_to_start().as_deref(), Some("a:1"));
        q.started("a:1");
        assert!(q.remove("a:1"));
        q.finished("a:1", Outcome::Stopped);
        assert_eq!(states(&q), vec![("b:1".into(), State::Paused)]);
        assert!(!q.remove("b:1") && q.items.is_empty());
    }

    #[test]
    fn failures_and_retries() {
        let mut q = Queue::default();
        q.add("a:1", 0);
        q.started("a:1");
        q.finished("a:1", Outcome::Failed("pull model manifest: file does not exist".into()));
        assert!(matches!(q.get("a:1").unwrap().state, State::Failed(_)));
        assert_eq!(q.next_to_start(), None);
        // Asking again retries it.
        assert!(q.add("a:1", 0));
        assert_eq!(q.next_to_start().as_deref(), Some("a:1"));
        q.started("a:1");
        assert!(q.fail("a:1", "no room".into()), "the disk check stops a running pull");
        q.finished("a:1", Outcome::Failed("cancelled".into()));
        assert_eq!(q.get("a:1").unwrap().state, State::Failed("no room".into()), "the first reason stays");
    }

    #[test]
    fn the_state_file_comes_back_paused() {
        let mut q = Queue::default();
        q.add("qwen3:8b", 5_200_000_000);
        q.add("llama3.2:3b", 0);
        q.started("qwen3:8b");
        let mut p = Progress::default();
        p.apply(PullEvent::Layer { digest: "sha256:x".into(), completed: 2_000_000_000, total: 5_000_000_000 }, 0.0);
        q.set_progress("qwen3:8b", p);
        let v = q.to_json();
        assert_eq!(v, json!([{ "model": "qwen3:8b", "completed": 2_000_000_000u64, "total": 5_200_000_000u64 }, { "model": "llama3.2:3b", "completed": 0, "total": 0 }]));
        let back = Queue::from_json(&v);
        assert_eq!(states(&back), vec![("qwen3:8b".into(), State::Paused), ("llama3.2:3b".into(), State::Paused)]);
        assert!((back.get("qwen3:8b").unwrap().progress.fraction() - 0.3846).abs() < 0.01);
        assert_eq!(back.next_to_start(), None);
        // Bad names and duplicates are dropped.
        let odd = Queue::from_json(&json!([{ "model": "a b" }, { "model": "x:1" }, { "model": "x:1" }, 7]));
        assert_eq!(odd.items.len(), 1);
        assert!(Queue::from_json(&json!({})).items.is_empty());
        // Through a file.
        let path = std::env::temp_dir().join(format!("os-models-dl-{}/os/models-downloads.json", std::process::id()));
        save(&path, &q);
        assert_eq!(load(&path).items.len(), 2);
        save(&path, &Queue::default());
        assert!(!path.exists());
        assert!(load(&path).items.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn disk_space() {
        const GB: u64 = 1_000_000_000;
        assert!(fits(10 * GB, 5 * GB));
        assert!(!fits(5 * GB, 5 * GB), "the margin is kept");
        assert!(!fits(0, 1));
        assert!(fits(u64::MAX, u64::MAX - MARGIN));
        assert!(free_bytes(Path::new("/")).is_some_and(|b| b > 0));
        // A missing folder answers for its nearest parent.
        assert_eq!(free_bytes(Path::new("/no/such/folder/here")).is_some(), true);
    }

    #[test]
    fn errors_in_plain_words() {
        assert_eq!(friendly("pull model manifest: Get \"https://registry.ollama.ai/v2/library/x/manifests/latest\": dial tcp: lookup registry.ollama.ai: no such host"), Some("no_network"));
        assert_eq!(friendly("write /var/lib/ollama/blobs/sha256-x-partial: no space left on device"), Some("no_space"));
        assert_eq!(friendly("pull model manifest: file does not exist"), Some("no_such_model"));
        assert_eq!(friendly("something else"), None);
    }
}
