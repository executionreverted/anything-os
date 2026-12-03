//! Thumbnails per the freedesktop thumbnail spec: `~/.cache/thumbnails/{large,x-large}/<md5(uri)>.png`
//! with `Thumb::URI` and `Thumb::MTime`, shared with every other spec-following app. Images are
//! decoded with `image`, PDFs rendered with `pdftoppm`, videos grabbed with `ffmpeg`. Two worker
//! threads take the newest request first (what is on screen now); failures are remembered in
//! `fail/os-files` so a broken file is not retried until it changes.
use crate::fsops::{self, Entry, Kind};
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use md5::{Digest, Md5};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::UNIX_EPOCH;

/// Grid cells and list rows use LARGE (256); the preview pane uses X_LARGE (512).
pub const LARGE: u32 = 256;
pub const X_LARGE: u32 = 512;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Pending,
    Ready(PathBuf),
    Failed,
}

struct Job {
    path: PathBuf,
    size: u32,
    mtime: u64,
    kind: Kind,
}

pub struct Done {
    pub path: PathBuf,
    pub size: u32,
    pub state: State,
}

type Queue = Arc<(Mutex<Vec<Job>>, Condvar)>;

pub struct Thumbs {
    map: HashMap<(PathBuf, u32), State>,
    queue: Queue,
}

fn cache_root() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| fsops::home().join(".cache"))
        .join("thumbnails")
}

fn md5_hex(text: &str) -> String {
    Md5::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn size_dir(size: u32) -> &'static str {
    if size > LARGE {
        "x-large"
    } else {
        "large"
    }
}

impl Thumbs {
    /// The cache and its two workers; finished thumbnails arrive on the receiver.
    pub fn new() -> (Thumbs, UnboundedReceiver<Done>) {
        let (tx, rx) = unbounded();
        let queue: Queue = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        for _ in 0..2 {
            let (q, tx) = (queue.clone(), tx.clone());
            std::thread::spawn(move || worker(q, tx));
        }
        (Thumbs { map: HashMap::new(), queue }, rx)
    }

    /// The thumbnail of `e` at `size` if it is ready; otherwise it is requested once.
    pub fn get(&mut self, e: &Entry, size: u32) -> Option<PathBuf> {
        if !e.kind.has_thumb() || e.is_dir {
            return None;
        }
        // SVGs are drawn by GPUI directly (vector, small).
        if fsops::ext_of(&e.name) == "svg" {
            return (e.size < 2 << 20).then(|| e.path.clone());
        }
        let key = (e.path.clone(), size);
        match self.map.get(&key) {
            Some(State::Ready(p)) => Some(p.clone()),
            Some(_) => None,
            None => {
                self.map.insert(key, State::Pending);
                let mtime = e.modified.and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                let (lock, cv) = &*self.queue;
                lock.lock().unwrap().push(Job { path: e.path.clone(), size, mtime, kind: e.kind });
                cv.notify_one();
                None
            }
        }
    }

    pub fn apply(&mut self, d: Done) {
        self.map.insert((d.path, d.size), d.state);
    }

    /// Drops queued work (after leaving a folder) and forgets anything not finished, so items
    /// that come back on screen are asked for again.
    pub fn cancel_pending(&mut self) {
        self.queue.0.lock().unwrap().clear();
        self.map.retain(|_, s| *s != State::Pending);
    }

    /// Forgets one file (it changed on disk).
    pub fn invalidate(&mut self, path: &Path) {
        self.map.retain(|(p, _), _| p != path);
    }
}

fn worker(queue: Queue, tx: UnboundedSender<Done>) {
    loop {
        let job = {
            let (lock, cv) = &*queue;
            let mut q = lock.lock().unwrap();
            while q.is_empty() {
                q = cv.wait(q).unwrap();
            }
            q.pop().expect("the queue is not empty")
        };
        let state = thumbnail(&job);
        if tx.unbounded_send(Done { path: job.path, size: job.size, state }).is_err() {
            return;
        }
    }
}

/// The cached thumbnail if its MTime matches, else a new one (or a remembered failure).
fn thumbnail(job: &Job) -> State {
    let uri = fsops::file_uri(&job.path);
    let name = format!("{}.png", md5_hex(&uri));
    let root = cache_root();
    let out = root.join(size_dir(job.size)).join(&name);
    let fail = root.join("fail/os-files").join(&name);
    if stored_mtime(&out) == Some(job.mtime) {
        return State::Ready(out);
    }
    if stored_mtime(&fail) == Some(job.mtime) {
        return State::Failed;
    }
    match render(job).and_then(|img| write_png(&out, &img, &uri, job.mtime)) {
        Ok(()) => State::Ready(out),
        Err(e) => {
            log::info!("[thumb] {}: {e}", job.path.display());
            let _ = write_png(&fail, &image::RgbaImage::new(1, 1), &uri, job.mtime);
            State::Failed
        }
    }
}

fn stored_mtime(png_path: &Path) -> Option<u64> {
    let file = std::fs::File::open(png_path).ok()?;
    let reader = png::Decoder::new(std::io::BufReader::new(file)).read_info().ok()?;
    let info = reader.info();
    info.uncompressed_latin1_text.iter().find(|c| c.keyword == "Thumb::MTime").and_then(|c| c.text.trim().parse().ok())
}

type Error = Box<dyn std::error::Error>;

fn render(job: &Job) -> Result<image::RgbaImage, Error> {
    let s = job.size;
    let img = match job.kind {
        Kind::Image => {
            let mut reader = image::ImageReader::open(&job.path)?.with_guessed_format()?;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(512 << 20);
            reader.limits(limits);
            reader.decode()?
        }
        Kind::Pdf => {
            let tmp = std::env::temp_dir().join(format!("os-files-thumb-{}-{}", std::process::id(), md5_hex(&job.path.to_string_lossy())));
            let status = Command::new("pdftoppm")
                .args(["-png", "-singlefile", "-f", "1", "-l", "1", "-scale-to", &s.to_string()])
                .arg(&job.path)
                .arg(&tmp)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?;
            let png = tmp.with_extension("png");
            let img = if status.success() { image::open(&png).map_err(Error::from) } else { Err("pdftoppm failed".into()) };
            let _ = std::fs::remove_file(&png);
            img?
        }
        Kind::Video => {
            let tmp = std::env::temp_dir().join(format!("os-files-thumb-{}-{}.png", std::process::id(), md5_hex(&job.path.to_string_lossy())));
            let scale = format!("scale={s}:{s}:force_original_aspect_ratio=decrease");
            // A few seconds in skips black intros; very short clips fall back to the first frame.
            let grab = |at: &str| {
                Command::new("ffmpeg")
                    .args(["-v", "error", "-y", "-ss", at, "-i"])
                    .arg(&job.path)
                    .args(["-frames:v", "1", "-vf", &scale])
                    .arg(&tmp)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map(|st| st.success() && tmp.is_file())
                    .unwrap_or(false)
            };
            let ok = grab("3") || grab("0");
            let img = if ok { image::open(&tmp).map_err(Error::from) } else { Err("ffmpeg failed".into()) };
            let _ = std::fs::remove_file(&tmp);
            img?
        }
        _ => return Err("no thumbnailer".into()),
    };
    // Fit inside s×s; small pictures are kept at their own size (the spec never upscales).
    let img = if img.width() > s || img.height() > s { img.thumbnail(s, s) } else { img };
    Ok(img.to_rgba8())
}

/// Writes the PNG with the spec's text chunks: to a temp file next to it, then renamed (0600).
fn write_png(out: &Path, img: &image::RgbaImage, uri: &str, mtime: u64) -> Result<(), Error> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = out.parent().ok_or("no parent")?;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let tmp = dir.join(format!(".{}.{}.tmp", out.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    {
        let file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width(), img.height());
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.add_text_chunk("Thumb::URI".into(), uri.into())?;
        enc.add_text_chunk("Thumb::MTime".into(), mtime.to_string())?;
        enc.add_text_chunk("Software".into(), "os-files".into())?;
        let mut w = enc.write_header()?;
        w.write_image_data(img.as_raw())?;
        w.finish()?;
    }
    std::fs::rename(&tmp, out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_name_and_round_trip() {
        // The spec's own example: file:///home/jens/photos/me.png
        assert_eq!(md5_hex("file:///home/jens/photos/me.png"), "c6ee772d9e49320e97ec29a7eb5b1697");
        let base = std::env::temp_dir().join(format!("os-files-thumbs-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let src = base.join("p.png");
        image::RgbaImage::from_pixel(600, 300, image::Rgba([200, 10, 10, 255])).save(&src).unwrap();
        std::env::set_var("XDG_CACHE_HOME", base.join("cache"));
        let job = Job { path: src.clone(), size: LARGE, mtime: 42, kind: Kind::Image };
        let State::Ready(out) = thumbnail(&job) else { panic!("no thumbnail") };
        assert_eq!(stored_mtime(&out), Some(42));
        let t = image::open(&out).unwrap();
        assert_eq!((t.width(), t.height()), (256, 128));
        // A second request is served from the cache.
        assert_eq!(thumbnail(&job), State::Ready(out));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
