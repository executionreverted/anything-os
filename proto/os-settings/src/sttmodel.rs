//! Dictation's speech models (os_stt::catalog): their state in ~/.local/share/os/whisper, the download
//! from the ggerganov/whisper.cpp repository on Hugging Face over HTTPS, and the user's own model file.
//!
//! A download is written as <name>.part, hashed while it arrives and gets its name only when its size
//! and SHA-256 match the catalog. It resumes: a .part left by a cancelled or failed download is hashed
//! again and continued with a Range request (a server that ignores the range starts it over). Only a
//! file that fails its check is deleted. The download needs the model's size plus a margin free on the
//! disk (the OS may run from a USB stick). Downloading a model is the only network use of dictation:
//! speech is transcribed on this computer (os-stt).
//!
//! A custom model is checked, never trusted: the file's header (os_stt::model) and, when os-stt is
//! installed, a real load by `os-stt --check` with a timeout. The file is only ever read as data.
use os_stt::catalog::Model;
use os_stt::model::{self, Info};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

/// Kept free on the disk beyond the model itself.
pub const MARGIN: u64 = 100_000_000;
/// How long `os-stt --check` may take to load a model.
const CHECK_SECS: u64 = 90;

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

// ---------------------------------------------------------------------------------------------
// The transfer: resumable, over a transport that tests replace.

/// What is fetched and where it goes.
#[derive(Clone, Debug)]
pub struct Target {
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub dest: PathBuf,
    pub part: PathBuf,
}

impl Target {
    pub fn of(model: &Model, home: &Path) -> Target {
        Target { url: model.url(), size: model.size, sha256: model.sha256.to_string(), dest: model.path(home), part: model.part_path(home) }
    }
}

/// The server's answer to a GET.
pub struct Reply {
    /// 200 (the whole file), 206 (from the offset asked for) or 416 (the offset is past its end).
    pub status: u16,
    /// The first byte a 206 carries (Content-Range).
    pub range_start: Option<u64>,
    /// Content-Length: the bytes this answer carries.
    pub length: Option<u64>,
    pub body: Box<dyn Read + Send>,
}

pub trait Transport {
    /// GET `url` from byte `from` (a Range header when it is not 0). Any other status is an error.
    fn get(&self, url: &str, from: u64) -> Result<Reply, String>;
}

/// HTTPS through ureq.
pub struct Https;

impl Transport for Https {
    fn get(&self, url: &str, from: u64) -> Result<Reply, String> {
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(60)).user_agent("os-settings").build();
        let mut req = agent.get(url);
        if from > 0 {
            req = req.set("Range", &format!("bytes={from}-"));
        }
        let resp = match req.call() {
            Ok(r) => r,
            Err(ureq::Error::Status(416, r)) => r,
            Err(ureq::Error::Status(code, _)) => return Err(format!("HTTP {code}")),
            Err(e) => return Err(e.to_string()),
        };
        let range_start = resp.header("Content-Range").and_then(|v| v.trim().strip_prefix("bytes ")).and_then(|v| v.split('-').next()).and_then(|v| v.trim().parse().ok());
        let length = resp.header("Content-Length").and_then(|v| v.trim().parse().ok());
        Ok(Reply { status: resp.status(), range_start, length, body: Box::new(resp.into_reader()) })
    }
}

/// Progress of a transfer, shared with the UI.
pub struct Progress<'a> {
    pub done: &'a AtomicU64,
    pub cancel: &'a AtomicBool,
    pub verifying: &'a AtomicBool,
}

/// Hashes what an earlier run left in `part` (the first `len` bytes of it).
fn hash_prefix(part: &Path, len: u64, hasher: &mut Sha256, p: &Progress) -> Result<(), Failure> {
    let mut f = std::fs::File::open(part).map_err(failed)?.take(len);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if p.cancel.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        let n = f.read(&mut buf).map_err(failed)?;
        if n == 0 {
            return Ok(());
        }
        hasher.update(&buf[..n]);
    }
}

/// Fetches `t` into its .part file and renames it to its name once its size and SHA-256 match.
/// Cancelling or a network failure keeps the .part for the next try; a file that fails its check is
/// deleted.
pub fn fetch(transport: &dyn Transport, t: &Target, p: &Progress) -> Result<(), Failure> {
    if let Some(dir) = t.part.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    let mut have = std::fs::metadata(&t.part).map(|m| m.len()).unwrap_or(0);
    if have > t.size {
        let _ = std::fs::remove_file(&t.part);
        have = 0;
    }
    let mut hasher = Sha256::new();
    if have > 0 {
        hash_prefix(&t.part, have, &mut hasher, p)?;
    }
    p.done.store(have, Ordering::Relaxed);
    if have < t.size {
        let mut file;
        let mut reply = transport.get(&t.url, have).map_err(failed)?;
        if reply.status == 416 && have > 0 {
            // The partial file does not fit the server's: start over.
            let _ = std::fs::remove_file(&t.part);
            have = 0;
            hasher = Sha256::new();
            reply = transport.get(&t.url, 0).map_err(failed)?;
        }
        match reply.status {
            206 if reply.range_start == Some(have) => {
                if reply.length.is_some_and(|l| l != t.size - have) {
                    return Err(Failure::Failed(format!("the server offers {} bytes, expected {}", reply.length.unwrap_or(0), t.size - have)));
                }
                file = std::fs::OpenOptions::new().append(true).open(&t.part).map_err(failed)?;
            }
            200 => {
                // The whole file, whatever was asked for.
                if reply.length.is_some_and(|l| l != t.size) {
                    return Err(Failure::Failed(format!("the server offers {} bytes, expected {}", reply.length.unwrap_or(0), t.size)));
                }
                have = 0;
                hasher = Sha256::new();
                file = std::fs::File::create(&t.part).map_err(failed)?;
            }
            s => return Err(Failure::Failed(format!("unexpected answer ({s}) from the server"))),
        }
        let mut got = have;
        p.done.store(got, Ordering::Relaxed);
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            if p.cancel.load(Ordering::Relaxed) {
                let _ = file.flush();
                return Err(Failure::Cancelled);
            }
            let n = match reply.body.read(&mut buf) {
                Ok(n) => n,
                Err(e) => {
                    let _ = file.flush();
                    return Err(failed(e));
                }
            };
            if n == 0 {
                break;
            }
            got += n as u64;
            if got > t.size {
                let _ = std::fs::remove_file(&t.part);
                return Err(Failure::Failed(format!("more than the expected {} bytes", t.size)));
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(failed)?;
            p.done.store(got, Ordering::Relaxed);
        }
        file.sync_all().map_err(failed)?;
        have = got;
    }
    p.verifying.store(true, Ordering::Relaxed);
    let checked = os_stt::catalog::verify(t.size, &t.sha256, have, &hex(&hasher.finalize()));
    if let Err(e) = checked {
        // A file that is whole but wrong (or cut short by the server) is not resumed.
        let _ = std::fs::remove_file(&t.part);
        return Err(failed(e));
    }
    std::fs::rename(&t.part, &t.dest).map_err(failed)
}

// ---------------------------------------------------------------------------------------------
// Disk space

/// Available bytes in the output of `df -P -B1 <dir>`.
pub fn parse_df(out: &str) -> Option<u64> {
    out.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()
}

/// Free bytes on the disk holding `dir` (None when df cannot say).
pub fn free_bytes(dir: &Path) -> Option<u64> {
    let dir = dir.ancestors().find(|d| d.exists())?;
    crate::sys::run("df", &["-P", "-B1", &dir.to_string_lossy()]).ok().and_then(|o| parse_df(&o))
}

/// What a download still needs on the disk: the part that is not there yet and the margin.
pub fn needed(size: u64, have: u64) -> u64 {
    size.saturating_sub(have) + MARGIN
}

/// Refuses a download that does not fit.
pub fn room(size: u64, have: u64, free: Option<u64>) -> Result<(), String> {
    match free {
        Some(f) if f < needed(size, have) => Err(format!("not enough free space: {} MB needed, {} MB free", os_stt::catalog::mb(needed(size, have)), os_stt::catalog::mb(f))),
        _ => Ok(()),
    }
}

/// Fetches `dl.model` into the models directory (blocking; run it off the UI thread).
pub fn download(home: &Path, dl: &Download) -> Result<(), Failure> {
    let target = Target::of(dl.model, home);
    if let Some(dir) = target.part.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    let have = std::fs::metadata(&target.part).map(|m| m.len()).unwrap_or(0).min(target.size);
    room(target.size, have, target.part.parent().and_then(free_bytes)).map_err(Failure::Failed)?;
    fetch(&Https, &target, &Progress { done: &dl.done, cancel: &dl.cancel, verifying: &dl.verifying })
}

/// Deletes a downloaded model (and any leftover partial file).
pub fn remove(home: &Path, model: &Model) -> Result<(), String> {
    let _ = std::fs::remove_file(model.part_path(home));
    match std::fs::remove_file(model.path(home)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------------------------------------
// The user's own model

/// The path as typed: spaces, quotes (a dragged path), file:// and ~/ are tolerated; it must be absolute.
pub fn clean_path(typed: &str, home: &Path) -> Result<PathBuf, String> {
    let t = typed.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    let t = t.strip_prefix("file://").unwrap_or(t);
    if t.is_empty() {
        return Err("type the path of the model file".into());
    }
    if t.contains(['\0', '\n', '\r', '\t']) {
        return Err("the path has a control character in it".into());
    }
    let path = match t.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(t),
    };
    if !path.is_absolute() {
        return Err("give the full path (starting with / or ~/)".into());
    }
    Ok(path)
}

/// A model that passed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub path: PathBuf,
    pub info: Info,
    /// True when os-stt loaded it for real; false when only its header was checked (os-stt not installed).
    pub loaded: bool,
}

/// Checks the file the user named: its header and size, then a load by os-stt (with a timeout) when
/// os-stt is installed. The error says why it was refused.
pub fn check_custom(typed: &str, home: &Path) -> Result<Checked, String> {
    let path = clean_path(typed, home)?;
    let info = model::inspect(&path).map_err(|e| e.to_string())?;
    let Some(engine) = crate::sys::which("os-stt") else {
        return Ok(Checked { path, info, loaded: false });
    };
    match crate::sys::run_for(&engine.to_string_lossy(), &["--check", &path.to_string_lossy()], CHECK_SECS) {
        Ok(_) => Ok(Checked { path, info, loaded: true }),
        Err(e) => Err(format!("whisper.cpp could not load it: {}", e.text())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_stt::catalog::{by_id, MODELS};
    use std::cell::RefCell;
    use std::io::Cursor;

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
        let home = std::env::temp_dir().join(format!("os-settings-stt-rm-{}", std::process::id()));
        assert_eq!(remove(&home, &MODELS[0]), Ok(()));
    }

    // -- the resumable transfer, over a fake server

    /// Serves `data`; `honours_range` false answers 200 with everything; `cut` ends the body early
    /// with an error after that many bytes (a dropped connection).
    struct Fake {
        data: Vec<u8>,
        honours_range: bool,
        cut: Option<usize>,
        asked: RefCell<Vec<u64>>,
    }

    struct Cut(Cursor<Vec<u8>>, usize);

    impl Read for Cut {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0.position() as usize >= self.1 {
                return Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "connection reset"));
            }
            let room = self.1 - self.0.position() as usize;
            let n = room.min(buf.len());
            self.0.read(&mut buf[..n])
        }
    }

    impl Fake {
        fn new(data: &[u8]) -> Fake {
            Fake { data: data.to_vec(), honours_range: true, cut: None, asked: RefCell::new(Vec::new()) }
        }
    }

    impl Transport for Fake {
        fn get(&self, _url: &str, from: u64) -> Result<Reply, String> {
            self.asked.borrow_mut().push(from);
            let from = if self.honours_range { from as usize } else { 0 };
            if from > self.data.len() {
                return Ok(Reply { status: 416, range_start: None, length: None, body: Box::new(Cursor::new(Vec::new())) });
            }
            let body = self.data[from..].to_vec();
            let length = Some(body.len() as u64);
            let reader: Box<dyn Read + Send> = match self.cut {
                Some(n) => Box::new(Cut(Cursor::new(body), n)),
                None => Box::new(Cursor::new(body)),
            };
            let partial = self.honours_range && from > 0;
            Ok(Reply { status: if partial { 206 } else { 200 }, range_start: partial.then_some(from as u64), length, body: reader })
        }
    }

    fn data() -> Vec<u8> {
        (0..3_000_000u32).map(|i| (i % 251) as u8).collect()
    }

    fn target(name: &str, data: &[u8]) -> Target {
        let dir = std::env::temp_dir().join(format!("os-settings-stt-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Target { url: "https://example.invalid/m.bin".into(), size: data.len() as u64, sha256: hex(&Sha256::digest(data)), dest: dir.join("m.bin"), part: dir.join("m.bin.part") }
    }

    fn run(f: &dyn Transport, t: &Target) -> (Result<(), Failure>, u64) {
        let (done, cancel, verifying) = (AtomicU64::new(0), AtomicBool::new(false), AtomicBool::new(false));
        let r = fetch(f, t, &Progress { done: &done, cancel: &cancel, verifying: &verifying });
        (r, done.load(Ordering::Relaxed))
    }

    #[test]
    fn a_whole_download_lands_under_its_name() {
        let d = data();
        let t = target("whole", &d);
        let (r, done) = run(&Fake::new(&d), &t);
        assert_eq!(r, Ok(()));
        assert_eq!(done, d.len() as u64);
        assert_eq!(std::fs::read(&t.dest).unwrap(), d);
        assert!(!t.part.exists());
    }

    #[test]
    fn a_dropped_connection_keeps_the_part_and_the_next_try_resumes_it() {
        let d = data();
        let t = target("resume", &d);
        let mut broken = Fake::new(&d);
        broken.cut = Some(1_200_000);
        let (r, done) = run(&broken, &t);
        assert!(matches!(r, Err(Failure::Failed(ref e)) if e.contains("connection reset")), "{r:?}");
        assert_eq!(done, 1_200_000);
        assert_eq!(std::fs::metadata(&t.part).unwrap().len(), 1_200_000);
        assert!(!t.dest.exists());
        let ok = Fake::new(&d);
        let (r, _) = run(&ok, &t);
        assert_eq!(r, Ok(()));
        // It asked for the rest only.
        assert_eq!(*ok.asked.borrow(), [1_200_000]);
        assert_eq!(std::fs::read(&t.dest).unwrap(), d);
    }

    #[test]
    fn a_server_that_ignores_the_range_starts_over() {
        let d = data();
        let t = target("norange", &d);
        std::fs::create_dir_all(t.part.parent().unwrap()).unwrap();
        std::fs::write(&t.part, &d[..500_000]).unwrap();
        let mut f = Fake::new(&d);
        f.honours_range = false;
        let (r, _) = run(&f, &t);
        assert_eq!(r, Ok(()));
        assert_eq!(std::fs::read(&t.dest).unwrap(), d);
    }

    #[test]
    fn a_part_that_is_not_the_files_prefix_fails_its_check_and_is_deleted() {
        let d = data();
        let t = target("badpart", &d);
        std::fs::create_dir_all(t.part.parent().unwrap()).unwrap();
        std::fs::write(&t.part, vec![7u8; 400_000]).unwrap();
        let (r, _) = run(&Fake::new(&d), &t);
        assert_eq!(r, Err(Failure::Failed("SHA-256 does not match".into())));
        assert!(!t.part.exists() && !t.dest.exists());
        // The next try starts clean and succeeds.
        assert_eq!(run(&Fake::new(&d), &t).0, Ok(()));
    }

    #[test]
    fn a_sha_mismatch_is_rejected_and_nothing_gets_the_name() {
        let d = data();
        let mut t = target("sha", &d);
        t.sha256 = "0".repeat(64);
        let (r, _) = run(&Fake::new(&d), &t);
        assert_eq!(r, Err(Failure::Failed("SHA-256 does not match".into())));
        assert!(!t.dest.exists() && !t.part.exists());
        // The right size but other bytes.
        let t = target("sha2", &d);
        let mut other = d.clone();
        other[1000] ^= 1;
        assert_eq!(run(&Fake::new(&other), &t).0, Err(Failure::Failed("SHA-256 does not match".into())));
        assert!(!t.dest.exists());
    }

    #[test]
    fn a_short_or_long_answer_is_rejected() {
        let d = data();
        let t = target("short", &d);
        assert_eq!(run(&Fake::new(&d[..d.len() - 10]), &t).0, Err(Failure::Failed(format!("the server offers {} bytes, expected {}", d.len() - 10, d.len()))));
        assert!(!t.dest.exists());
    }

    #[test]
    fn a_stale_offset_is_retried_from_the_start() {
        let d = data();
        let t = target("416", &d);
        std::fs::create_dir_all(t.part.parent().unwrap()).unwrap();
        // A part that is not larger than the file, but the server answers 416 for it.
        struct Past(Fake);
        impl Transport for Past {
            fn get(&self, url: &str, from: u64) -> Result<Reply, String> {
                if from > 0 {
                    self.0.asked.borrow_mut().push(from);
                    return Ok(Reply { status: 416, range_start: None, length: None, body: Box::new(Cursor::new(Vec::new())) });
                }
                self.0.get(url, 0)
            }
        }
        std::fs::write(&t.part, &d[..100]).unwrap();
        assert_eq!(run(&Past(Fake::new(&d)), &t).0, Ok(()));
        assert_eq!(std::fs::read(&t.dest).unwrap(), d);
    }

    #[test]
    fn cancelling_keeps_the_part() {
        let d = data();
        let t = target("cancel", &d);
        let (done, cancel, verifying) = (AtomicU64::new(0), AtomicBool::new(true), AtomicBool::new(false));
        let r = fetch(&Fake::new(&d), &t, &Progress { done: &done, cancel: &cancel, verifying: &verifying });
        assert_eq!(r, Err(Failure::Cancelled));
        assert!(!t.dest.exists());
    }

    // -- free space

    #[test]
    fn df_output_is_read_and_a_download_that_does_not_fit_is_refused() {
        let out = "Filesystem     1-blocks        Used   Available Capacity Mounted on\n/dev/sda1 64000000000 50000000000 14000000000      79% /\n";
        assert_eq!(parse_df(out), Some(14_000_000_000));
        assert_eq!(parse_df("nonsense"), None);
        assert_eq!(room(190_000_000, 0, Some(14_000_000_000)), Ok(()));
        assert_eq!(room(190_000_000, 0, None), Ok(()));
        let e = room(574_000_000, 0, Some(600_000_000)).unwrap_err();
        assert!(e.contains("not enough free space") && e.contains("674 MB needed") && e.contains("600 MB free"), "{e}");
        // What a part already holds is not needed again.
        assert_eq!(room(574_000_000, 500_000_000, Some(600_000_000)), Ok(()));
        assert_eq!(needed(100, 500), MARGIN);
    }

    // -- the custom model path

    #[test]
    fn a_typed_path_is_cleaned_not_trusted() {
        let home = Path::new("/home/u");
        assert_eq!(clean_path("  \"/mnt/usb/ggml-small.bin\" ", home), Ok("/mnt/usb/ggml-small.bin".into()));
        assert_eq!(clean_path("file:///mnt/a b.bin", home), Ok("/mnt/a b.bin".into()));
        assert_eq!(clean_path("~/models/x.bin", home), Ok("/home/u/models/x.bin".into()));
        assert!(clean_path("", home).is_err());
        assert!(clean_path("models/x.bin", home).unwrap_err().contains("full path"));
        assert!(clean_path("/a\nb", home).is_err());
    }

    #[test]
    fn a_custom_model_is_refused_with_the_reason() {
        let home = std::env::temp_dir().join(format!("os-settings-stt-custom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let typed = |p: &Path| p.to_string_lossy().into_owned();
        assert_eq!(check_custom(&typed(&home.join("none.bin")), &home), Err("no such file".into()));
        assert!(check_custom(&typed(&home), &home).unwrap_err().contains("not a file"));
        let junk = home.join("junk.bin");
        let f = std::fs::File::create(&junk).unwrap();
        f.set_len(30_000_000).unwrap();
        assert!(check_custom(&typed(&junk), &home).unwrap_err().contains("ggml"));
        let small = home.join("small.bin");
        std::fs::write(&small, b"ggml").unwrap();
        assert!(check_custom(&typed(&small), &home).unwrap_err().contains("too small"));
        let _ = std::fs::remove_dir_all(&home);
    }
}
