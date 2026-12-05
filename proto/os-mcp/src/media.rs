//! Media from the web with yt-dlp (YouTube, SoundCloud, Bandcamp and the many sites it knows):
//! `media_info` reads what a link holds without downloading it, `media_download` saves its audio or
//! video into the media folder (XDG_DOWNLOAD_DIR/Media, else ~/Downloads/Media) as a background job,
//! and `media_jobs` shows the jobs' progress and cancels one.
//!
//! yt-dlp runs safely: argv only (no shell), only http(s) links of at most 2048 characters given after
//! `--`, the user's config files and plugins ignored (`--ignore-config`, `--no-plugin-dirs`) and no
//! `--exec` (`--no-exec`), one item of a playlist, and info reads end after [`INFO_TIMEOUT`].
//!
//! A job is a file in the shell's state folder (`media/<id>.json`) written by its runner, `os-mcp
//! media-run <id>`: a process of its own (its own process group, so cancelling stops yt-dlp and its
//! ffmpeg too) that outlives the tool call. Cancelling leaves `<id>.cancel` beside it; the runner sees
//! it within a moment. Tiles read the jobs with `os-mcp media-jobs` and start and stop them through the
//! shell (`os-mcp media-start <audio|video> <url>`, `os-mcp media-cancel <id>`; os-genui ops.rs
//! `download` and `cancel_download`): the user's press is the ask, while the agent's media_download
//! asks first (opencode.json `os_media_download`).
use crate::fsops::write_atomic;
use crate::inbox;
use crate::paths::{home_dir, now_secs, shell_state_dir};
use crate::registry::{arg, object, ok, Outcome, Tool};
use crate::spec::ops::{job_id_ok, media_url};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long a `media_info` read may take.
const INFO_TIMEOUT: Duration = Duration::from_secs(45);
/// The most of yt-dlp's JSON an info read keeps (a long playlist's dump is megabytes).
const INFO_MAX: usize = 8 * 1024 * 1024;
/// Jobs kept on file (the oldest finished ones go).
const JOBS_KEPT: usize = 30;
/// How often a running job's file is written at most.
const SAVE_EVERY: Duration = Duration::from_millis(800);
/// Marks on the lines yt-dlp prints for the runner (its progress template and prints).
const PROGRESS: &str = "OSPROG";
const TITLE: &str = "OSTITLE";
const FILE: &str = "OSFILE";

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "media_info",
        describe: || {
            "What a media link holds (YouTube, SoundCloud, Bandcamp, Vimeo and most video and audio sites, via \
             yt-dlp): title, uploader, duration and the audio and video formats. Reads only, downloads nothing."
                .into()
        },
        schema: || object(json!({ "url": { "type": "string", "description": "an http(s) link" } }), &["url"]),
        run: info,
    },
    Tool {
        name: "media_download",
        describe: || {
            "Downloads a link's audio (kind audio: the best audio stream, converted to a file a player opens) or \
             video into ~/Downloads/Media as a background job (the user is asked first); returns at once with the \
             job id. media_jobs shows its progress and cancels it; the user also sees it on a Downloads tile."
                .into()
        },
        schema: || {
            object(
                json!({
                    "url": { "type": "string", "description": "an http(s) link" },
                    "kind": { "type": "string", "enum": ["audio", "video"], "description": "default audio" },
                    "quality": { "type": "string", "enum": ["best", "medium", "low"], "description": "default best (video: medium 720p, low 480p)" }
                }),
                &["url"],
            )
        },
        run: download,
    },
    Tool {
        name: "media_jobs",
        describe: || "The download jobs, newest first: state, progress, title and the saved file. cancel: a job id stops it.".into(),
        schema: || object(json!({ "cancel": { "type": "string", "description": "a running job's id" } }), &[]),
        run: jobs,
    },
];

// ---------------------------------------------------------------------------------------------
// What to download and how
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Audio,
    Video,
}

impl Kind {
    pub fn parse(s: &str) -> Result<Kind, String> {
        match s.trim() {
            "" | "audio" => Ok(Kind::Audio),
            "video" => Ok(Kind::Video),
            other => Err(format!("kind is audio or video, got \"{other}\"")),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Audio => "audio",
            Kind::Video => "video",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    Best,
    Medium,
    Low,
}

impl Quality {
    pub fn parse(s: &str) -> Result<Quality, String> {
        match s.trim() {
            "" | "best" => Ok(Quality::Best),
            "medium" => Ok(Quality::Medium),
            "low" => Ok(Quality::Low),
            other => Err(format!("quality is best, medium or low, got \"{other}\"")),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Quality::Best => "best",
            Quality::Medium => "medium",
            Quality::Low => "low",
        }
    }
}

/// What every yt-dlp run starts with: no config file, plugin or `--exec` of the user's, one item.
fn safe_args() -> Vec<String> {
    ["--ignore-config", "--no-plugin-dirs", "--no-exec", "--no-batch-file", "--no-playlist"].iter().map(|s| s.to_string()).collect()
}

/// The link last, after `--`: whatever it holds, yt-dlp never reads it as an option.
fn with_url(mut args: Vec<String>, url: &str) -> Vec<String> {
    args.push("--".into());
    args.push(url.to_string());
    args
}

/// yt-dlp's arguments for reading a link's facts (JSON on stdout, nothing downloaded).
pub fn info_args(url: &str) -> Result<Vec<String>, String> {
    let url = media_url(url)?;
    let mut a = safe_args();
    a.extend(["--skip-download", "--dump-json", "--no-warnings"].iter().map(|s| s.to_string()));
    Ok(with_url(a, &url))
}

/// yt-dlp's arguments for downloading a link into `dir`: progress and the title and file it saved as
/// marked lines ([`parse_line`]), the name from the title and id.
pub fn download_args(url: &str, kind: Kind, quality: Quality, dir: &Path) -> Result<Vec<String>, String> {
    let url = media_url(url)?;
    let mut a = safe_args();
    let template = format!("download:{PROGRESS} %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s %(progress.speed)s %(progress.eta)s");
    for x in [
        "--newline",
        "--progress",
        "--progress-template",
        &template,
        "--print",
        &format!("before_dl:{TITLE} %(title)s"),
        "--print",
        &format!("after_move:{FILE} %(filepath)s"),
        "--no-simulate",
        "--no-mtime",
        "-P",
        &dir.to_string_lossy(),
        "-o",
        "%(title).120B [%(id)s].%(ext)s",
    ] {
        a.push(x.to_string());
    }
    match kind {
        Kind::Audio => {
            let q = match quality {
                Quality::Best => "0",
                Quality::Medium => "5",
                Quality::Low => "9",
            };
            a.extend(["-f", "ba/b", "-x", "--audio-quality", q].iter().map(|s| s.to_string()));
        }
        Kind::Video => {
            a.extend(["-f", "bv*+ba/b"].iter().map(|s| s.to_string()));
            match quality {
                Quality::Best => {}
                Quality::Medium => a.extend(["-S".to_string(), "res:720".to_string()]),
                Quality::Low => a.extend(["-S".to_string(), "res:480".to_string()]),
            }
        }
    }
    Ok(with_url(a, &url))
}

/// The media folder: XDG_DOWNLOAD_DIR (from `user_dirs`, the text of ~/.config/user-dirs.dirs) when it
/// is a folder inside `home`, else ~/Downloads; then Media.
pub fn media_dir_in(home: &Path, user_dirs: &str) -> PathBuf {
    let xdg = user_dirs.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR=")).map(|v| v.trim().trim_matches('"').replacen("$HOME", &home.to_string_lossy(), 1));
    let base = xdg
        .map(PathBuf::from)
        .map(|p| crate::paths::normalize(&p))
        .filter(|p| p.is_absolute() && p.starts_with(home) && p != home)
        .unwrap_or_else(|| home.join("Downloads"));
    base.join("Media")
}

pub fn media_dir() -> PathBuf {
    let home = home_dir();
    let dirs = std::fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
    media_dir_in(&home, &dirs)
}

// ---------------------------------------------------------------------------------------------
// yt-dlp's lines
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// Percent done (None while the size is unknown), bytes a second, seconds left.
    Progress { pct: Option<f64>, speed: Option<f64>, eta: Option<u64> },
    Title(String),
    File(String),
    /// ffmpeg is converting or merging what was downloaded.
    Converting,
    Error(String),
    Other,
}

/// One line of yt-dlp's output, as the runner's template and prints mark it.
pub fn parse_line(line: &str) -> Line {
    let line = line.trim_end_matches(['\r', '\n']);
    let num = |s: &str| s.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0);
    if let Some(rest) = line.trim_start().strip_prefix(PROGRESS).and_then(|r| r.strip_prefix(' ')) {
        let f: Vec<&str> = rest.split_whitespace().collect();
        if f.len() != 5 {
            return Line::Other;
        }
        let done = num(f[0]);
        let total = num(f[1]).or_else(|| num(f[2])).filter(|t| *t > 0.0);
        let pct = done.zip(total).map(|(d, t)| (d * 100.0 / t).clamp(0.0, 100.0));
        return Line::Progress { pct, speed: num(f[3]), eta: num(f[4]).map(|e| e as u64) };
    }
    if let Some(t) = line.strip_prefix(TITLE).and_then(|r| r.strip_prefix(' ')) {
        return Line::Title(one_line(t, 200));
    }
    if let Some(f) = line.strip_prefix(FILE).and_then(|r| r.strip_prefix(' ')) {
        return Line::File(f.trim().to_string());
    }
    if let Some(e) = line.strip_prefix("ERROR:") {
        return Line::Error(one_line(e, 240));
    }
    if ["[ExtractAudio]", "[Merger]", "[VideoConvertor]", "[FixupM3u8]"].iter().any(|p| line.starts_with(p)) {
        return Line::Converting;
    }
    Line::Other
}

fn one_line(s: &str, n: usize) -> String {
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(n).collect()
}

// ---------------------------------------------------------------------------------------------
// Jobs
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// yt-dlp started.
    Start,
    /// A line of progress (or a title, a file).
    Progress,
    /// yt-dlp exited, well or not.
    Exit { ok: bool },
    /// The user (or the agent) stopped it.
    Cancel,
    /// Its runner is gone (the machine restarted, it was killed).
    Lost,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Queued => "queued",
            State::Running => "running",
            State::Done => "done",
            State::Failed => "failed",
            State::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> State {
        match s {
            "running" => State::Running,
            "done" => State::Done,
            "failed" => State::Failed,
            "cancelled" => State::Cancelled,
            _ => State::Queued,
        }
    }

    pub fn finished(self) -> bool {
        matches!(self, State::Done | State::Failed | State::Cancelled)
    }

    /// Where an event takes a job; None: the event does not apply (a finished job stays finished).
    pub fn next(self, e: Event) -> Option<State> {
        match (self, e) {
            (State::Queued, Event::Start) => Some(State::Running),
            (State::Queued | State::Running, Event::Cancel) => Some(State::Cancelled),
            (State::Queued | State::Running, Event::Lost) => Some(State::Failed),
            (State::Running, Event::Progress) => Some(State::Running),
            (State::Running, Event::Exit { ok: true }) => Some(State::Done),
            (State::Running, Event::Exit { ok: false }) => Some(State::Failed),
            _ => None,
        }
    }
}

/// A download job as its file keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub id: String,
    pub url: String,
    pub kind: Kind,
    pub quality: Quality,
    pub state: State,
    pub pct: Option<f64>,
    pub converting: bool,
    pub title: String,
    pub file: String,
    pub error: String,
    pub created: u64,
    pub ended: u64,
    /// The runner's process id (0 before it starts).
    pub pid: u32,
}

impl Job {
    fn new(id: String, url: String, kind: Kind, quality: Quality, now: u64) -> Job {
        Job { id, url, kind, quality, state: State::Queued, pct: None, converting: false, title: String::new(), file: String::new(), error: String::new(), created: now, ended: 0, pid: 0 }
    }

    /// Moves the job on by `e`; false when it does not apply.
    pub fn on(&mut self, e: Event) -> bool {
        match self.state.next(e) {
            Some(s) => {
                self.state = s;
                if s.finished() {
                    self.ended = now_secs();
                }
                true
            }
            None => false,
        }
    }

    /// A line of yt-dlp's output.
    pub fn read(&mut self, line: &Line) {
        match line {
            Line::Progress { pct, .. } => {
                if self.on(Event::Progress) {
                    self.pct = pct.or(self.pct);
                    self.converting = false;
                }
            }
            Line::Title(t) => self.title = t.clone(),
            Line::File(f) => self.file = f.clone(),
            Line::Converting => self.converting = true,
            Line::Error(e) => self.error = e.clone(),
            Line::Other => {}
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id, "url": self.url, "kind": self.kind.name(), "quality": self.quality.name(), "state": self.state.name(),
            "pct": self.pct, "converting": self.converting, "title": self.title, "file": self.file, "error": self.error,
            "created": self.created, "ended": self.ended, "pid": self.pid,
        })
    }

    pub fn from_json(v: &Value) -> Option<Job> {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let id = s("id");
        if !job_id_ok(&id) {
            return None;
        }
        Some(Job {
            id,
            url: s("url"),
            kind: Kind::parse(&s("kind")).ok()?,
            quality: Quality::parse(&s("quality")).unwrap_or(Quality::Best),
            state: State::parse(&s("state")),
            pct: v["pct"].as_f64(),
            converting: v["converting"].as_bool().unwrap_or(false),
            title: s("title"),
            file: s("file"),
            error: s("error"),
            created: v["created"].as_u64().unwrap_or(0),
            ended: v["ended"].as_u64().unwrap_or(0),
            pid: v["pid"].as_u64().unwrap_or(0) as u32,
        })
    }

    /// What a row shows: the title, else the file's name, else the link's host and path.
    pub fn name(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        if let Some(f) = Path::new(&self.file).file_name() {
            return f.to_string_lossy().into_owned();
        }
        let bare = self.url.split_once("://").map_or(self.url.as_str(), |(_, r)| r);
        bare.trim_start_matches("www.").chars().take(60).collect()
    }
}

/// Where the jobs live (the tests use one of their own).
fn jobs_dir() -> PathBuf {
    #[cfg(test)]
    if let Some(d) = tests::DIR.with(|d| d.borrow().clone()) {
        return d;
    }
    shell_state_dir().join("media")
}

fn job_path(id: &str) -> PathBuf {
    jobs_dir().join(format!("{id}.json"))
}

fn cancel_path(id: &str) -> PathBuf {
    jobs_dir().join(format!("{id}.cancel"))
}

fn save(job: &Job) -> Result<(), String> {
    write_atomic(&job_path(&job.id), job.to_json().to_string().as_bytes())
}

pub fn load(id: &str) -> Result<Job, String> {
    if !job_id_ok(id) {
        return Err(format!("\"{id}\" is not a download's id"));
    }
    let text = std::fs::read_to_string(job_path(id)).map_err(|_| format!("no download {id} (media_jobs lists them)"))?;
    serde_json::from_str::<Value>(&text).ok().and_then(|v| Job::from_json(&v)).ok_or_else(|| format!("download {id}: its file is damaged"))
}

/// A new job's id: the time in milliseconds and this process, in base 36.
fn new_id() -> String {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let mut n = ms * 100_000 + u128::from(std::process::id() % 100_000);
    let mut s = String::new();
    while n > 0 {
        let d = (n % 36) as u32;
        s.insert(0, std::char::from_digit(d, 36).unwrap_or('0'));
        n /= 36;
    }
    format!("m{s}")
}

/// A runner that is gone (no such process, or one that is not os-mcp any more).
fn runner_gone(pid: u32) -> bool {
    if pid == 0 || !cfg!(target_os = "linux") {
        return false;
    }
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    !String::from_utf8_lossy(&cmdline).contains("media-run")
}

/// Every job, newest first; a running job whose runner is gone is failed now. The oldest finished
/// jobs past [`JOBS_KEPT`] are forgotten.
pub fn list() -> Vec<Job> {
    let mut jobs: Vec<Job> = std::fs::read_dir(jobs_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let id = name.strip_suffix(".json")?;
            load(id).ok()
        })
        .collect();
    jobs.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.id.cmp(&a.id)));
    for j in jobs.iter_mut() {
        if j.state == State::Running && runner_gone(j.pid) && j.on(Event::Lost) {
            j.error = "interrupted".into();
            let _ = save(j);
        }
    }
    let mut kept = 0;
    jobs.retain(|j| {
        kept += 1;
        if kept > JOBS_KEPT && j.state.finished() {
            let _ = std::fs::remove_file(job_path(&j.id));
            let _ = std::fs::remove_file(cancel_path(&j.id));
            return false;
        }
        true
    });
    jobs
}

/// Files a new job and starts its runner; returns the job.
pub fn start(url: &str, kind: Kind, quality: Quality) -> Result<Job, String> {
    let url = media_url(url)?;
    let job = Job::new(new_id(), url, kind, quality, now_secs());
    save(&job)?;
    if !cfg!(test) {
        spawn_runner(&job.id)?;
    }
    Ok(job)
}

/// `os-mcp media-run <id>` on its own, in its own process group, with nothing attached.
fn spawn_runner(id: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = Command::new(exe);
    c.args(["media-run", id]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    own_group(&mut c);
    let mut child = c.spawn().map_err(|e| format!("could not start the download: {e}"))?;
    // The MCP server lives on: it reaps the runner when it ends. A CLI start exits first.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(unix)]
fn own_group(c: &mut Command) {
    use std::os::unix::process::CommandExt;
    c.process_group(0);
}

#[cfg(not(unix))]
fn own_group(_: &mut Command) {}

/// Stops a job: its runner sees the mark within a moment (a queued one never starts).
pub fn cancel(id: &str) -> Result<Job, String> {
    let job = load(id)?;
    if job.state.finished() {
        return Err(format!("download {id} is already {}", job.state.name()));
    }
    write_atomic(&cancel_path(id), b"")?;
    Ok(job)
}

/// Stops yt-dlp and whatever it started (its process group).
fn stop(child: &mut Child) {
    let pid = child.id().to_string();
    let group = format!("-{pid}");
    let _ = Command::new("kill").args(["-TERM", "--", &group]).stderr(Stdio::null()).status();
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = Command::new("kill").args(["-KILL", "--", &group]).stderr(Stdio::null()).status();
    let _ = child.kill();
}

/// `os-mcp media-run <id>`: runs the job's download to its end and keeps its file up to date.
pub fn run_job(id: &str) -> Result<(), String> {
    let mut job = load(id)?;
    if job.state != State::Queued {
        return Err(format!("download {id} is {}", job.state.name()));
    }
    job.pid = std::process::id();
    if cancel_path(id).exists() {
        job.on(Event::Cancel);
        let _ = std::fs::remove_file(cancel_path(id));
        return save(&job);
    }
    let dir = media_dir();
    let args = download_args(&job.url, job.kind, job.quality, &dir)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut c = Command::new("yt-dlp");
    c.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    own_group(&mut c);
    let mut child = match c.spawn() {
        Ok(c) => c,
        Err(_) => {
            job.on(Event::Start);
            job.error = "yt-dlp is not installed".into();
            job.on(Event::Exit { ok: false });
            save(&job)?;
            return Err(job.error);
        }
    };
    job.on(Event::Start);
    save(&job)?;
    let (tx, rx) = mpsc::channel::<String>();
    let read = |pipe: Option<Box<dyn Read + Send>>, tx: mpsc::Sender<String>| {
        std::thread::spawn(move || {
            if let Some(p) = pipe {
                for line in BufReader::new(p).lines().map_while(Result::ok) {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            }
        })
    };
    read(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>), tx.clone());
    read(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>), tx);
    let (mut saved, mut dirty, mut cancelled) = (Instant::now(), false, false);
    let status = loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(line) => {
                job.read(&parse_line(&line));
                dirty = true;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !cancelled && cancel_path(id).exists() {
            cancelled = true;
            stop(&mut child);
        }
        if let Ok(Some(status)) = child.try_wait() {
            break status;
        }
        if dirty && saved.elapsed() >= SAVE_EVERY {
            save(&job)?;
            (saved, dirty) = (Instant::now(), false);
        }
    };
    for line in rx.try_iter() {
        job.read(&parse_line(&line));
    }
    if cancelled {
        job.on(Event::Cancel);
        let _ = std::fs::remove_file(cancel_path(id));
    } else {
        job.on(Event::Exit { ok: status.success() });
        if job.state == State::Failed && job.error.is_empty() {
            job.error = format!("yt-dlp stopped ({status})");
        }
    }
    save(&job)?;
    let (title, text) = match job.state {
        State::Done => ("Downloaded", job.name()),
        State::Failed => ("Download failed", format!("{}: {}", job.name(), job.error)),
        _ => return Ok(()),
    };
    let _ = inbox::send(&format!("/notify {}", json!({ "title": title, "text": text, "level": "normal" })));
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The tiles' data
// ---------------------------------------------------------------------------------------------

/// What the download tiles show (`os-mcp media-jobs`): the jobs under way with their percent and a ×
/// that cancels them, then the finished ones (a row opens the file; a failed one says so), the folder,
/// and how many are under way and done.
pub fn tile_data(jobs: &[Job], dir: &Path) -> Value {
    let mut rows = Vec::new();
    for j in jobs.iter().filter(|j| !j.state.finished()) {
        let pct = match (j.state, j.converting, j.pct) {
            (State::Queued, _, _) => "…".to_string(),
            (_, true, _) => "100%".to_string(),
            (_, _, Some(p)) => format!("{}%", p.floor() as u64),
            _ => "…".to_string(),
        };
        rows.push(json!({ "id": j.id, "name": j.name(), "pct": pct, "remove": { "cancel_download": j.id } }));
    }
    let active = rows.len();
    for j in jobs.iter().filter(|j| matches!(j.state, State::Done | State::Failed)) {
        let mut row = json!({ "id": j.id, "name": j.name(), "ts": j.ended });
        if j.state == State::Done && Path::new(&j.file).is_absolute() {
            row["file"] = json!(j.file);
        } else {
            row["pct"] = json!("failed");
        }
        rows.push(row);
    }
    let done = jobs.iter().filter(|j| j.state == State::Done).count();
    let newest = jobs.first().map(Job::name).unwrap_or_default();
    json!({ "active": active, "done": done, "rows": rows, "dir": dir.to_string_lossy(), "newest": newest })
}

// ---------------------------------------------------------------------------------------------
// The tools
// ---------------------------------------------------------------------------------------------

/// Runs yt-dlp with `args`, at most `timeout`: its stdout, or why not.
fn run_timed(args: &[String], timeout: Duration) -> Result<String, String> {
    let mut child = Command::new("yt-dlp")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "yt-dlp is not installed on this system (pacman -S yt-dlp).".to_string())?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(p) = pipe {
                let _ = p.take(INFO_MAX as u64).read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let until = Instant::now() + timeout;
    let status = loop {
        if let Ok(Some(s)) = child.try_wait() {
            break s;
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("yt-dlp took longer than {} s; try again later.", timeout.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let out = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
    let err = String::from_utf8_lossy(&err.join().unwrap_or_default()).into_owned();
    if status.success() {
        Ok(out)
    } else {
        let why = err.lines().find_map(|l| l.strip_prefix("ERROR:")).map(|e| one_line(e, 240)).unwrap_or_else(|| one_line(&err, 240));
        Err(format!("yt-dlp could not read it: {why}"))
    }
}

/// "3:45" or "1:02:03".
fn duration_text(secs: f64) -> String {
    let s = secs.round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// What media_info answers for yt-dlp's JSON of one item.
pub fn describe_info(v: &Value) -> String {
    let s = |k: &str| v[k].as_str().map(str::trim).filter(|x| !x.is_empty());
    let title = s("title").map(|t| one_line(t, 200)).unwrap_or_else(|| "(no title)".into());
    let mut head = format!("\"{title}\"");
    if let Some(u) = s("uploader").or_else(|| s("channel")).or_else(|| s("artist")) {
        head.push_str(&format!(" by {}", one_line(u, 80)));
    }
    let mut facts = Vec::new();
    if let Some(d) = v["duration"].as_f64() {
        facts.push(duration_text(d));
    }
    if let Some(site) = s("extractor_key").or_else(|| s("extractor")) {
        facts.push(one_line(site, 40));
    }
    if v["is_live"].as_bool() == Some(true) {
        facts.push("live now".into());
    }
    if !facts.is_empty() {
        head.push_str(&format!(" ({})", facts.join(", ")));
    }
    let formats = v["formats"].as_array().cloned().unwrap_or_default();
    let none = |f: &Value, k: &str| f[k].as_str() == Some("none");
    let exts = |list: &[&Value]| {
        let mut e: Vec<String> = list.iter().filter_map(|f| f["ext"].as_str().map(str::to_string)).collect();
        e.sort();
        e.dedup();
        e.truncate(4);
        e.join(", ")
    };
    let audio: Vec<&Value> = formats.iter().filter(|f| none(f, "vcodec") && !none(f, "acodec")).collect();
    let video: Vec<&Value> = formats.iter().filter(|f| f["height"].as_u64().is_some() && !none(f, "vcodec")).collect();
    let mut lines = vec![head];
    if !audio.is_empty() {
        let best = audio.iter().filter_map(|f| f["abr"].as_f64()).fold(0.0, f64::max);
        let rate = if best > 0.0 { format!(" up to {} kbps", best.round()) } else { String::new() };
        lines.push(format!("Audio: {} formats{rate} ({}).", audio.len(), exts(&audio)));
    }
    if !video.is_empty() {
        let mut heights: Vec<u64> = video.iter().filter_map(|f| f["height"].as_u64()).collect();
        heights.sort_unstable();
        heights.dedup();
        let span = match (heights.first(), heights.last()) {
            (Some(a), Some(b)) if a != b => format!("{a}p to {b}p"),
            (Some(a), _) => format!("{a}p"),
            _ => String::new(),
        };
        lines.push(format!("Video: {} formats, {span} ({}).", video.len(), exts(&video)));
    }
    if audio.is_empty() && video.is_empty() {
        lines.push(format!("{} formats.", formats.len()));
    }
    lines.push("Nothing was downloaded; media_download saves it.".into());
    lines.join("\n")
}

fn info(args: &Value) -> Outcome {
    let a = info_args(arg(args, "url"))?;
    let out = run_timed(&a, INFO_TIMEOUT)?;
    // One item (--no-playlist); a playlist page still prints one JSON per line: the first.
    let first = out.lines().find(|l| l.trim_start().starts_with('{')).ok_or("yt-dlp found nothing to read there.")?;
    let v: Value = serde_json::from_str(first).map_err(|e| format!("yt-dlp's answer: {e}"))?;
    ok(describe_info(&v))
}

fn download(args: &Value) -> Outcome {
    let kind = Kind::parse(arg(args, "kind"))?;
    let quality = Quality::parse(arg(args, "quality"))?;
    let job = start(arg(args, "url"), kind, quality)?;
    ok(format!(
        "Downloading the {} of {} in the background as job {} into {}. media_jobs shows its progress; media_jobs {{cancel: \"{}\"}} stops it.",
        kind.name(),
        job.url,
        job.id,
        media_dir().display(),
        job.id
    ))
}

fn job_line(j: &Job) -> String {
    let mut s = format!("{} {} {}", j.id, j.state.name(), j.kind.name());
    if j.state == State::Running {
        s.push_str(&match (j.converting, j.pct) {
            (true, _) => " converting".to_string(),
            (_, Some(p)) => format!(" {}%", p.floor()),
            _ => String::new(),
        });
    }
    s.push_str(&format!(" \"{}\"", j.name()));
    if !j.file.is_empty() {
        s.push_str(&format!(" -> {}", j.file));
    }
    if !j.error.is_empty() {
        s.push_str(&format!(" ({})", j.error));
    }
    s
}

fn jobs(args: &Value) -> Outcome {
    let id = arg(args, "cancel");
    if !id.is_empty() {
        let j = cancel(id)?;
        return ok(format!("Stopping {} \"{}\".", j.id, j.name()));
    }
    let list = list();
    if list.is_empty() {
        return ok("No downloads.");
    }
    ok(list.iter().take(12).map(job_line).collect::<Vec<_>>().join("\n"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        pub(crate) static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }

    fn with_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-mcp-media-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        DIR.with(|r| *r.borrow_mut() = Some(d.clone()));
        d
    }

    #[test]
    fn only_http_links_of_a_sane_length_are_taken() {
        for good in ["https://www.youtube.com/watch?v=dQw4w9WgXcQ", "http://soundcloud.com/a/b", "HTTPS://Example.org"] {
            assert!(info_args(good).is_ok(), "{good}");
        }
        for bad in ["", "youtube.com/watch?v=x", "file:///etc/passwd", "ftp://x.org/a", "-o/tmp/x", "--exec=sh", "https://", "https://a.org/b c", "https://a.org/\nb", "javascript:alert(1)"] {
            assert!(info_args(bad).is_err(), "{bad:?}");
        }
        assert!(info_args(&format!("https://a.org/{}", "x".repeat(3000))).unwrap_err().contains("2048"));
        assert!(Kind::parse("music").is_err() && Quality::parse("4k").is_err());
        assert_eq!((Kind::parse("").unwrap(), Quality::parse("").unwrap()), (Kind::Audio, Quality::Best));
    }

    /// The link is always the last argument, after `--`; the user's config, plugins and --exec never
    /// apply; nothing in the link becomes an argument of its own.
    #[test]
    fn arguments_are_a_fixed_vector_with_the_link_last() {
        let dir = Path::new("/home/u/Downloads/Media");
        let tricky = "https://x.org/watch?v=1&a=--exec;rm%20-rf%20~|$(id)";
        for a in [info_args(tricky).unwrap(), download_args(tricky, Kind::Audio, Quality::Best, dir).unwrap(), download_args(tricky, Kind::Video, Quality::Low, dir).unwrap()] {
            let n = a.len();
            assert_eq!((a[n - 2].as_str(), a[n - 1].as_str()), ("--", tricky));
            assert_eq!(a.iter().filter(|x| x.as_str() == "--").count(), 1);
            for must in ["--ignore-config", "--no-plugin-dirs", "--no-exec", "--no-playlist"] {
                assert!(a[..n - 2].iter().any(|x| x == must), "{must} in {a:?}");
            }
            for never in ["--exec", "--config-locations", "--batch-file", "-a", "--load-info-json", "--cookies-from-browser"] {
                assert!(!a.iter().any(|x| x == never), "{never} in {a:?}");
            }
        }
        let audio = download_args(tricky, Kind::Audio, Quality::Medium, dir).unwrap();
        assert!(audio.windows(2).any(|w| w == ["-x", "--audio-quality"]) && audio.windows(2).any(|w| w == ["--audio-quality", "5"]));
        assert!(audio.windows(2).any(|w| w == ["-P", "/home/u/Downloads/Media"]));
        let video = download_args(tricky, Kind::Video, Quality::Medium, dir).unwrap();
        assert!(video.windows(2).any(|w| w == ["-S", "res:720"]) && !video.iter().any(|x| x == "-x"));
        assert!(!download_args(tricky, Kind::Video, Quality::Best, dir).unwrap().iter().any(|x| x == "-S"));
        assert!(info_args(tricky).unwrap().contains(&"--skip-download".to_string()));
    }

    #[test]
    fn the_media_folder_is_the_download_folder_s() {
        let home = Path::new("/home/u");
        assert_eq!(media_dir_in(home, ""), Path::new("/home/u/Downloads/Media"));
        assert_eq!(media_dir_in(home, "XDG_DOWNLOAD_DIR=\"$HOME/İndirilenler\"\n"), Path::new("/home/u/İndirilenler/Media"));
        // Outside the home folder, or the home folder itself: ~/Downloads.
        for odd in ["XDG_DOWNLOAD_DIR=\"/etc\"", "XDG_DOWNLOAD_DIR=\"$HOME/../x\"", "XDG_DOWNLOAD_DIR=\"$HOME\"", "XDG_DOWNLOAD_DIR=\"$HOME/\""] {
            assert_eq!(media_dir_in(home, odd), Path::new("/home/u/Downloads/Media"), "{odd}");
        }
    }

    /// yt-dlp's lines as the runner's template and prints mark them (a fixture of a real run).
    #[test]
    fn progress_lines_are_read() {
        let fixture = "[youtube] Extracting URL: https://www.youtube.com/watch?v=x\n\
                       OSTITLE Blue in Green (2023 Remaster)\n\
                       [info] x: Downloading 1 format(s): 251\n\
                       OSPROG 1024 4096 NA 51200.5 3\n\
                       OSPROG 2048 NA 8192 NA NA\n\
                       OSPROG 1024 NA NA 100 NA\n\
                       OSPROG 9000 4096 NA 0 0\n\
                       [ExtractAudio] Destination: /home/u/Downloads/Media/Blue in Green [x].opus\n\
                       OSFILE /home/u/Downloads/Media/Blue in Green [x].opus\n\
                       ERROR: [youtube] y: Video unavailable\r\n\
                       OSPROG garbage";
        let lines: Vec<Line> = fixture.lines().map(parse_line).collect();
        assert_eq!(lines[0], Line::Other);
        assert_eq!(lines[1], Line::Title("Blue in Green (2023 Remaster)".into()));
        assert_eq!(lines[3], Line::Progress { pct: Some(25.0), speed: Some(51200.5), eta: Some(3) });
        assert_eq!(lines[4], Line::Progress { pct: Some(25.0), speed: None, eta: None }, "the estimate when the size is unknown");
        assert_eq!(lines[5], Line::Progress { pct: None, speed: Some(100.0), eta: None });
        assert_eq!(lines[6], Line::Progress { pct: Some(100.0), speed: Some(0.0), eta: Some(0) }, "never past 100");
        assert_eq!(lines[7], Line::Converting);
        assert_eq!(lines[8], Line::File("/home/u/Downloads/Media/Blue in Green [x].opus".into()));
        assert_eq!(lines[9], Line::Error("[youtube] y: Video unavailable".into()));
        assert_eq!(lines[10], Line::Other);
        // A job reads them in order.
        let mut j = Job::new("m1".into(), "https://youtu.be/x".into(), Kind::Audio, Quality::Best, 1);
        j.on(Event::Start);
        for l in &lines[..9] {
            j.read(l);
        }
        assert_eq!((j.pct, j.converting, j.title.as_str()), (Some(100.0), true, "Blue in Green (2023 Remaster)"));
        assert!(j.file.ends_with(".opus"));
    }

    #[test]
    fn the_job_state_machine() {
        use Event::*;
        use State::*;
        assert_eq!(Queued.next(Start), Some(Running));
        assert_eq!(Queued.next(Cancel), Some(Cancelled));
        assert_eq!(Queued.next(Progress), None, "no progress before it starts");
        assert_eq!(Running.next(Progress), Some(Running));
        assert_eq!(Running.next(Exit { ok: true }), Some(Done));
        assert_eq!(Running.next(Exit { ok: false }), Some(Failed));
        assert_eq!(Running.next(Cancel), Some(Cancelled));
        assert_eq!(Running.next(Lost), Some(Failed));
        for end in [Done, Failed, Cancelled] {
            for e in [Start, Progress, Exit { ok: true }, Exit { ok: false }, Cancel, Lost] {
                assert_eq!(end.next(e), None, "{end:?} stays");
            }
            assert!(end.finished());
        }
        // A job keeps its file name across a save and a load; progress after the end changes nothing.
        let _d = with_dir("states");
        let mut j = start("https://soundcloud.com/a/b", Kind::Audio, Quality::Low).unwrap();
        assert_eq!(j.state, Queued);
        assert!(j.on(Start) && j.on(Exit { ok: true }) && j.ended > 0);
        j.read(&Line::Progress { pct: Some(3.0), speed: None, eta: None });
        assert_eq!((j.state, j.pct), (Done, None));
        save(&j).unwrap();
        assert_eq!(load(&j.id).unwrap(), j);
        assert!(cancel(&j.id).unwrap_err().contains("already done"));
        assert!(load("../x").is_err());
    }

    #[test]
    fn jobs_are_listed_newest_first_and_cancelled_by_mark() {
        let d = with_dir("list");
        let a = start("https://youtu.be/a", Kind::Audio, Quality::Best).unwrap();
        let mut b = Job::new("mzzz".into(), "https://youtu.be/b".into(), Kind::Video, Quality::Best, a.created + 5);
        b.on(Event::Start);
        b.read(&Line::Title("Bee".into()));
        b.read(&Line::Progress { pct: Some(42.7), speed: None, eta: None });
        save(&b).unwrap();
        let mut c = Job::new("mccc".into(), "https://youtu.be/c".into(), Kind::Audio, Quality::Best, a.created - 5);
        c.on(Event::Start);
        c.read(&Line::File("/home/u/Downloads/Media/Sea.opus".into()));
        c.on(Event::Exit { ok: true });
        save(&c).unwrap();
        let ids: Vec<String> = list().iter().map(|j| j.id.clone()).collect();
        assert_eq!(ids, ["mzzz".to_string(), a.id.clone(), "mccc".to_string()]);
        // The tiles' rows: under way first (a × cancels), then the done ones (a press opens the file).
        let data = tile_data(&list(), Path::new("/home/u/Downloads/Media"));
        assert_eq!((data["active"].as_u64(), data["done"].as_u64()), (Some(2), Some(1)));
        let rows = data["rows"].as_array().unwrap();
        assert_eq!(rows[0]["name"], "Bee");
        assert_eq!(rows[0]["pct"], "42%");
        assert_eq!(rows[0]["remove"], json!({ "cancel_download": "mzzz" }));
        assert_eq!(rows[1]["name"], "youtu.be/a");
        assert_eq!(rows[2]["file"], "/home/u/Downloads/Media/Sea.opus");
        assert!(rows[2].get("remove").is_none() && rows[2]["ts"].as_u64().unwrap() > 0);
        assert!(rows.iter().all(|r| crate::spec::ops::parse_row(r.get("remove").unwrap_or(&json!({ "copy": "x" }))).is_ok()));
        cancel(&a.id).unwrap();
        assert!(cancel_path(&a.id).exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn info_is_summarised_from_the_json() {
        let v = json!({
            "title": "Blue in Green", "uploader": "Miles Davis", "duration": 337.4, "extractor_key": "Youtube",
            "formats": [
                { "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 129.5 },
                { "ext": "webm", "vcodec": "none", "acodec": "opus", "abr": 160.0 },
                { "ext": "mp4", "vcodec": "avc1", "acodec": "none", "height": 1080 },
                { "ext": "webm", "vcodec": "vp9", "acodec": "none", "height": 360 },
                { "ext": "mhtml", "vcodec": "none", "acodec": "none" }
            ]
        });
        let t = describe_info(&v);
        assert!(t.starts_with("\"Blue in Green\" by Miles Davis (5:37, Youtube)"), "{t}");
        assert!(t.contains("Audio: 2 formats up to 160 kbps (m4a, webm)."), "{t}");
        assert!(t.contains("Video: 2 formats, 360p to 1080p (mp4, webm)."), "{t}");
        assert!(t.contains("Nothing was downloaded"));
        assert_eq!(duration_text(3723.0), "1:02:03");
    }
}
