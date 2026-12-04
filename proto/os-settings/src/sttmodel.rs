//! Dictation's speech models (os_stt::catalog): their state in ~/.local/share/os/whisper and the
//! one-time download from the ggerganov/whisper.cpp repository on Hugging Face over HTTPS. The file is
//! written as <name>.part, hashed while it arrives, and gets its name only when its size and SHA-256
//! match the catalog. Downloading a model is the only network use of dictation: speech is transcribed
//! on this computer (os-stt).
use os_stt::catalog::Model;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// A download in progress, shared between the worker and the UI.
pub struct Download {
    pub model: &'static Model,
    pub done: AtomicU64,
    pub cancel: AtomicBool,
    pub verifying: AtomicBool,
}

impl Download {
    pub fn new(model: &'static Model) -> Self {
        Download { model, done: AtomicU64::new(0), cancel: AtomicBool::new(false), verifying: AtomicBool::new(false) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Installed,
    Missing,
    Downloading { done: u64, total: u64 },
    Verifying,
}

pub fn state(model: &Model, installed: bool, dl: Option<&Download>) -> State {
    match dl.filter(|d| d.model.id == model.id) {
        Some(d) if d.verifying.load(Ordering::Relaxed) => State::Verifying,
        Some(d) => State::Downloading { done: d.done.load(Ordering::Relaxed), total: model.size },
        None if installed => State::Installed,
        None => State::Missing,
    }
}

pub fn percent(done: u64, total: u64) -> u64 {
    if total == 0 {
        0
    } else {
        (done.min(total) * 100 / total).min(100)
    }
}

/// Why a download stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    Failed(String),
}

fn failed(e: impl std::fmt::Display) -> Failure {
    Failure::Failed(e.to_string())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Fetches `dl.model` into the models directory (blocking; run it off the UI thread).
pub fn download(home: &Path, dl: &Download) -> Result<(), Failure> {
    let model = dl.model;
    let (path, part) = (model.path(home), model.part_path(home));
    std::fs::create_dir_all(path.parent().expect("the models directory")).map_err(failed)?;
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(60)).user_agent("os-settings").build();
    let resp = agent.get(&model.url()).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => Failure::Failed(format!("HTTP {code}")),
        e => failed(e),
    })?;
    if let Some(len) = resp.header("Content-Length").and_then(|v| v.trim().parse::<u64>().ok()) {
        if len != model.size {
            return Err(Failure::Failed(format!("the server offers {len} bytes, expected {}", model.size)));
        }
    }
    let result = (|| {
        let mut file = std::fs::File::create(&part).map_err(failed)?;
        let mut reader = resp.into_reader();
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 256 * 1024];
        let mut got = 0u64;
        loop {
            if dl.cancel.load(Ordering::Relaxed) {
                return Err(Failure::Cancelled);
            }
            let n = reader.read(&mut buf).map_err(failed)?;
            if n == 0 {
                break;
            }
            got += n as u64;
            if got > model.size {
                return Err(Failure::Failed(format!("more than the expected {} bytes", model.size)));
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(failed)?;
            dl.done.store(got, Ordering::Relaxed);
        }
        dl.verifying.store(true, Ordering::Relaxed);
        file.sync_all().map_err(failed)?;
        model.verify(got, &hex(&hasher.finalize())).map_err(failed)?;
        std::fs::rename(&part, &path).map_err(failed)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Deletes a downloaded model (and any leftover partial file).
pub fn remove(home: &Path, model: &Model) -> Result<(), String> {
    let _ = std::fs::remove_file(model.part_path(home));
    match std::fs::remove_file(model.path(home)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_stt::catalog::{by_id, MODELS};

    #[test]
    fn the_state_follows_the_disk_and_the_download() {
        let (small, large) = (by_id("small-q5_1").unwrap(), by_id("large-v3-turbo-q5_0").unwrap());
        assert_eq!(state(small, true, None), State::Installed);
        assert_eq!(state(small, false, None), State::Missing);
        let dl = Download::new(small);
        dl.done.store(1000, Ordering::Relaxed);
        assert_eq!(state(small, false, Some(&dl)), State::Downloading { done: 1000, total: small.size });
        // Another model's download does not change this one's state.
        assert_eq!(state(large, false, Some(&dl)), State::Missing);
        dl.verifying.store(true, Ordering::Relaxed);
        assert_eq!(state(small, false, Some(&dl)), State::Verifying);
        assert_eq!((percent(0, 0), percent(50, 200), percent(300, 200)), (0, 25, 100));
    }

    #[test]
    fn hashes_are_lowercase_hex_like_the_catalog() {
        let empty = hex(&Sha256::digest(b""));
        assert_eq!(empty, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert!(MODELS.iter().all(|m| m.verify(m.size, &empty).is_err()));
    }

    #[test]
    fn removing_a_missing_model_is_fine() {
        let home = std::env::temp_dir().join(format!("os-settings-stt-{}", std::process::id()));
        assert_eq!(remove(&home, &MODELS[0]), Ok(()));
    }
}
