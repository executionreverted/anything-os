//! Deep search under a folder, streamed in batches: names with a parallel walker (`ignore`, which
//! skips .gitignore'd trees such as `target/` and `node_modules/`), contents with `rg`.
//! A newer search cancels the older one through its flag.
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Results stop here; the status line says there may be more.
pub const LIMIT: usize = 5000;

pub struct Search {
    pub cancel: Arc<AtomicBool>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// A batch of matches; an empty batch marks the end.
pub type Batch = Vec<PathBuf>;

pub fn start(root: PathBuf, query: String, content: bool, hidden: bool) -> (Search, UnboundedReceiver<Batch>) {
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = unbounded();
    let c = cancel.clone();
    std::thread::spawn(move || {
        if content {
            by_content(&root, &query, hidden, &c, &tx);
        } else {
            by_name(&root, &query, hidden, &c, &tx);
        }
        let _ = tx.unbounded_send(Vec::new());
    });
    (Search { cancel }, rx)
}

/// Collects matches and sends them in batches of up to 64 (or when the walk ends).
struct Sink<'a> {
    buf: Mutex<Vec<PathBuf>>,
    count: AtomicUsize,
    tx: &'a UnboundedSender<Batch>,
}

impl Sink<'_> {
    /// False once the limit is reached or the receiver is gone.
    fn push(&self, p: PathBuf) -> bool {
        if self.count.fetch_add(1, Ordering::Relaxed) >= LIMIT {
            return false;
        }
        let mut buf = self.buf.lock().unwrap();
        buf.push(p);
        if buf.len() >= 64 {
            return self.tx.unbounded_send(std::mem::take(&mut *buf)).is_ok();
        }
        true
    }

    fn flush(&self) {
        let rest = std::mem::take(&mut *self.buf.lock().unwrap());
        if !rest.is_empty() {
            let _ = self.tx.unbounded_send(rest);
        }
    }
}

fn by_name(root: &Path, query: &str, hidden: bool, cancel: &AtomicBool, tx: &UnboundedSender<Batch>) {
    let needle = query.to_lowercase();
    let sink = Sink { buf: Mutex::new(Vec::new()), count: AtomicUsize::new(0), tx };
    ignore::WalkBuilder::new(root).hidden(!hidden).follow_links(false).threads(4).build_parallel().run(|| {
        Box::new(|entry| {
            if cancel.load(Ordering::Relaxed) {
                return ignore::WalkState::Quit;
            }
            let Ok(entry) = entry else { return ignore::WalkState::Continue };
            if entry.depth() == 0 {
                return ignore::WalkState::Continue;
            }
            let hit = entry.file_name().to_string_lossy().to_lowercase().contains(&needle);
            if hit && !sink.push(entry.into_path()) {
                return ignore::WalkState::Quit;
            }
            ignore::WalkState::Continue
        })
    });
    sink.flush();
}

fn by_content(root: &Path, query: &str, hidden: bool, cancel: &AtomicBool, tx: &UnboundedSender<Batch>) {
    let mut cmd = Command::new("rg");
    cmd.args(["--files-with-matches", "--ignore-case", "--fixed-strings", "--no-messages", "--max-filesize", "50M"]);
    if hidden {
        cmd.arg("--hidden");
    }
    let Ok(mut child) = cmd.arg("--").arg(query).arg(root).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
        return;
    };
    let sink = Sink { buf: Mutex::new(Vec::new()), count: AtomicUsize::new(0), tx };
    if let Some(out) = child.stdout.take() {
        for line in std::io::BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            if cancel.load(Ordering::Relaxed) || !sink.push(PathBuf::from(line)) {
                break;
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    sink.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    #[test]
    fn finds_names_and_streams_an_end_marker() {
        let base = std::env::temp_dir().join(format!("os-files-search-{}", std::process::id()));
        std::fs::create_dir_all(base.join("a/b")).unwrap();
        std::fs::write(base.join("a/b/Report.txt"), "hello").unwrap();
        std::fs::write(base.join("a/other.md"), "").unwrap();
        let (_s, mut rx) = start(base.clone(), "report".into(), false, false);
        let mut found = Vec::new();
        futures::executor::block_on(async {
            while let Some(batch) = rx.next().await {
                if batch.is_empty() {
                    break;
                }
                found.extend(batch);
            }
        });
        assert_eq!(found, vec![base.join("a/b/Report.txt")]);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
