//! Dictation: the microphone key on the orb's rim (lower left, mirroring the recent conversations' key
//! on the lower right). A click records (pw-record, mono 16 kHz WAV under $XDG_RUNTIME_DIR/os); a second
//! click or Enter stops, Esc cancels. The recording is then transcribed off the UI thread and the text
//! goes into the dock input at its caret; nothing is ever sent by itself. The audio file is deleted
//! once it has been read (or the recording was cancelled), and the microphone runs only while the key
//! shows the red stop square.
//!
//! The engine is a setting (~/.config/os/settings.json "dictation": auto | local | cloud | off, and an
//! optional "dictation_model" path):
//! - local: whisper.cpp's `whisper-cli` with a ggml model (the path set, else the best one found in
//!   ~/.local/share/whisper, ~/.local/share/whisper.cpp or /usr/share/whisper.cpp/models);
//! - cloud: an OpenAI-compatible /audio/transcriptions endpoint whose key is in
//!   ~/.config/os/secrets.env (Groq, OpenAI; the agent's own provider first). The key goes only into the
//!   request's Authorization header and is never logged;
//! - auto (the default): local when it is there, else cloud.
//! With none available the key shows its setup state: the tooltip says what to install, a click opens
//! Settings. The language follows the UI language.
use crate::{apps, childenv, home_dir, i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// A recording stops by itself after this long.
const MAX_RECORDING: Duration = Duration::from_secs(180);
/// How long the engine found stays trusted before it is looked up again.
const CHOICE_TTL: Duration = Duration::from_secs(10);
/// WAV bytes below which nothing was recorded: the header plus a quarter second of 16 kHz s16 mono.
const MIN_WAV: u64 = 44 + 16_000 * 2 / 4;
/// The pulse of the recording square (seconds per breath).
const PULSE: f32 = 1.6;

/// Where dictation is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Idle,
    Recording,
    Transcribing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// The key was clicked.
    Press,
    Enter,
    Escape,
    /// The transcription came back (text or an error).
    Finished,
}

/// What a step asks the shell to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    None,
    /// No engine: explain what is missing.
    Setup,
    Start,
    /// Stop recording and transcribe.
    Stop,
    /// Stop recording (or drop a transcription) and discard it.
    Cancel,
    /// Put the transcription into the input.
    Insert,
}

/// The state machine. `ready`: an engine is available (only a press from idle looks at it). Enter
/// while transcribing is taken and does nothing, so the draft is not sent before the text lands.
pub(crate) fn step(phase: Phase, event: Event, ready: bool) -> (Phase, Effect) {
    use {Effect as F, Event as E, Phase as P};
    match (phase, event) {
        (P::Idle, E::Press) if ready => (P::Recording, F::Start),
        (P::Idle, E::Press) => (P::Idle, F::Setup),
        (P::Recording, E::Press | E::Enter) => (P::Transcribing, F::Stop),
        (P::Recording | P::Transcribing, E::Escape) => (P::Idle, F::Cancel),
        (P::Transcribing, E::Finished) => (P::Idle, F::Insert),
        (p, _) => (p, F::None),
    }
}

/// The engine setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pref {
    Auto,
    Local,
    Cloud,
    Off,
}

impl Pref {
    pub fn parse(s: Option<&str>) -> Pref {
        match s {
            Some("local") => Pref::Local,
            Some("cloud") => Pref::Cloud,
            Some("off") => Pref::Off,
            _ => Pref::Auto,
        }
    }
}

/// A transcription engine.
#[derive(Clone, PartialEq)]
pub(crate) enum Engine {
    Local { bin: PathBuf, model: PathBuf },
    Cloud { provider: &'static str, url: &'static str, model: &'static str, key: String },
}

// The key never reaches a log, even through a debug print.
impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Engine::Local { bin, model } => write!(f, "Local({}, {})", bin.display(), model.display()),
            Engine::Cloud { provider, model, .. } => write!(f, "Cloud({provider}, {model})"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Choice {
    Ready(Engine),
    /// Nothing to dictate with: the i18n key of what to install or add.
    Setup(&'static str),
    Off,
}

/// OpenAI-compatible speech-to-text providers: (provider id, key variable, endpoint, model).
const CLOUDS: [(&str, &str, &str, &str); 2] = [
    ("groq", "GROQ_API_KEY", "https://api.groq.com/openai/v1/audio/transcriptions", "whisper-large-v3-turbo"),
    ("openai", "OPENAI_API_KEY", "https://api.openai.com/v1/audio/transcriptions", "whisper-1"),
];

/// The cloud engines with a key (`key` looks one up), the agent's own provider first.
pub(crate) fn clouds(key: impl Fn(&str) -> Option<String>, agent_provider: Option<&str>) -> Vec<Engine> {
    let mut out: Vec<Engine> = CLOUDS
        .iter()
        .filter_map(|(provider, var, url, model)| key(var).filter(|k| !k.trim().is_empty()).map(|k| Engine::Cloud { provider, url, model, key: k.trim().to_string() }))
        .collect();
    out.sort_by_key(|e| !matches!(e, Engine::Cloud { provider, .. } if Some(*provider) == agent_provider));
    out
}

/// Picks the engine: off, then the recorder, then local / cloud as the setting says.
pub(crate) fn choose(pref: Pref, recorder: bool, local: Option<(PathBuf, PathBuf)>, clouds: Vec<Engine>) -> Choice {
    if pref == Pref::Off {
        return Choice::Off;
    }
    if !recorder {
        return Choice::Setup("dict_setup_rec");
    }
    let local = local.map(|(bin, model)| Engine::Local { bin, model });
    let cloud = clouds.into_iter().next();
    let (engine, missing) = match pref {
        Pref::Local => (local, "dict_setup_local"),
        Pref::Cloud => (cloud, "dict_setup_cloud"),
        _ => (local.or(cloud), "dict_setup_any"),
    };
    engine.map_or(Choice::Setup(missing), Choice::Ready)
}

/// Model sizes from the best trade-off for dictation down (whisper.cpp's ggml-<name>.bin).
const MODEL_RANK: [&str; 14] = [
    "large-v3-turbo-q5_0",
    "large-v3-turbo-q8_0",
    "large-v3-turbo",
    "small-q5_1",
    "small-q8_0",
    "small",
    "medium-q5_0",
    "medium",
    "base-q5_1",
    "base",
    "large-v3-q5_0",
    "large-v3",
    "tiny-q5_1",
    "tiny",
];

/// The best model among file names: English-only models (".en") only for English, where they win a tie.
pub(crate) fn pick_model<'a>(names: &[&'a str], english: bool) -> Option<&'a str> {
    let rank = |name: &str| {
        let stem = name.strip_prefix("ggml-")?.strip_suffix(".bin")?;
        let (base, en) = match stem.split_once(".en") {
            Some((b, rest)) => (format!("{b}{rest}"), true),
            None => (stem.to_string(), false),
        };
        if en && !english {
            return None;
        }
        let r = MODEL_RANK.iter().position(|m| *m == base).unwrap_or(MODEL_RANK.len());
        Some((r, !en))
    };
    names.iter().filter_map(|n| rank(n).map(|r| (r, *n))).min().map(|(_, n)| n)
}

/// The value sh would give `name` in an env file such as secrets.env (the last assignment wins).
pub(crate) fn env_value(text: &str, name: &str) -> Option<String> {
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").map(str::trim_start).unwrap_or(line);
        if let Some((n, v)) = line.split_once('=') {
            if n == name {
                found = Some(sh_word(v));
            }
        }
    }
    found
}

/// One sh word: '…' literal, "…" with backslash escapes, \x, concatenated; stops at blank or #.
fn sh_word(v: &str) -> String {
    let mut out = String::new();
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => out.extend(chars.by_ref().take_while(|c| *c != '\'')),
            '"' => {
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => out.extend(chars.next()),
                        c => out.push(c),
                    }
                }
            }
            '\\' => out.extend(chars.next()),
            c if c.is_whitespace() => break,
            '#' if out.is_empty() => break,
            c => out.push(c),
        }
    }
    out
}

/// whisper's output as text: markers like [BLANK_AUDIO] or (music) dropped, whitespace folded.
pub(crate) fn clean(raw: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for c in raw.chars() {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split('\n')
        .map(str::trim)
        .filter(|l| !(l.starts_with('(') && l.ends_with(')')))
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The text to insert between `before` and `after` (the input's text around the caret): a space where
/// it would otherwise run into a word.
pub(crate) fn spaced(before: &str, text: &str, after: &str) -> String {
    let mut s = text.trim().to_string();
    if s.is_empty() {
        return s;
    }
    if before.chars().last().is_some_and(|c| !c.is_whitespace()) {
        s.insert(0, ' ');
    }
    if after.chars().next().is_some_and(|c| !c.is_whitespace() && !",.;:!?)".contains(c)) {
        s.push(' ');
    }
    s
}

/// A multipart/form-data body for /audio/transcriptions.
pub(crate) fn multipart(boundary: &str, fields: &[(&str, &str)], wav: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav.len() + 512);
    for (name, value) in fields {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    }
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend_from_slice(wav);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn lang_code() -> &'static str {
    match i18n::lang() {
        i18n::Lang::En => "en",
        i18n::Lang::Tr => "tr",
    }
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file()))
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| home_dir().join(".cache")).join("os")
}

/// The model to use: the one set in settings.json, else the best found in the usual places.
fn find_model(set: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = set.filter(|p| !p.trim().is_empty()) {
        let p = p.strip_prefix("~/").map_or_else(|| PathBuf::from(p), |rest| home_dir().join(rest));
        return p.is_file().then_some(p);
    }
    let home = home_dir();
    let dirs = [
        home.join(".local/share/whisper"),
        home.join(".local/share/whisper.cpp"),
        home.join(".local/share/whisper.cpp/models"),
        PathBuf::from("/usr/share/whisper.cpp/models"),
        PathBuf::from("/usr/share/whisper/models"),
        PathBuf::from("/usr/local/share/whisper.cpp/models"),
    ];
    let files: Vec<PathBuf> = dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    let names: Vec<&str> = files.iter().filter_map(|p| p.file_name()?.to_str()).collect();
    let best = pick_model(&names, i18n::lang() == i18n::Lang::En)?;
    files.iter().find(|p| p.file_name().and_then(|n| n.to_str()) == Some(best)).cloned()
}

/// Looks the engine up now (a few small files and directory reads).
fn detect() -> Choice {
    let settings: Value = std::fs::read_to_string(home_dir().join(".config/os/settings.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let pref = Pref::parse(settings["dictation"].as_str());
    if pref == Pref::Off {
        return Choice::Off;
    }
    let local = ["whisper-cli", "whisper-cpp"].iter().find_map(|b| which(b)).and_then(|bin| Some((bin, find_model(settings["dictation_model"].as_str())?)));
    // The keys as secrets.env holds them now (the session's environment only when there is no file).
    let secrets = std::fs::read_to_string(home_dir().join(".config/os/secrets.env")).ok();
    let key = |var: &str| match &secrets {
        Some(text) => env_value(text, var),
        None => std::env::var(var).ok(),
    };
    let model = crate::settings::load_prefs().get("model").and_then(Value::as_str).map(str::to_string);
    let clouds = clouds(key, model.as_deref().map(crate::fallback::provider));
    choose(pref, which("pw-record").is_some(), local, clouds)
}

struct Recording {
    child: Child,
    path: PathBuf,
}

impl Recording {
    /// SIGINT lets pw-record finish the WAV header; a recorder that will not stop is killed.
    fn stop(mut self) -> PathBuf {
        if let Ok(pid) = i32::try_from(self.child.id()) {
            unsafe {
                libc::kill(pid, libc::SIGINT);
            }
        }
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return self.path;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.path
    }
}

pub(crate) struct Dictation {
    pub phase: Phase,
    recording: Option<Recording>,
    /// Bumped on every start and cancel: a late result of an older one is dropped.
    gen: u64,
    choice: Option<(Instant, Choice)>,
}

impl Dictation {
    pub fn new() -> Self {
        Dictation { phase: Phase::Idle, recording: None, gen: 0, choice: None }
    }

    pub fn recording(&self) -> bool {
        self.phase == Phase::Recording
    }

    /// The engine, looked up again once `CHOICE_TTL` has passed (or now with `fresh`).
    pub fn choice(&mut self, fresh: bool) -> Choice {
        match &self.choice {
            Some((at, c)) if !fresh && at.elapsed() < CHOICE_TTL => c.clone(),
            _ => {
                let c = detect();
                self.choice = Some((Instant::now(), c.clone()));
                c
            }
        }
    }

    fn start(&mut self) -> bool {
        self.gen += 1;
        let dir = runtime_dir();
        if std::fs::create_dir_all(&dir).is_err() {
            return false;
        }
        let path = dir.join(format!("dictation-{}-{}.wav", std::process::id(), self.gen));
        let mut cmd = Command::new("pw-record");
        childenv::for_app(&mut cmd).args(["--rate", "16000", "--channels", "1", "--format", "s16"]).arg(&path);
        match cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(child) => {
                self.recording = Some(Recording { child, path });
                true
            }
            Err(e) => {
                log::warn!("[dictation] pw-record: {e}");
                false
            }
        }
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        if let Some(r) = self.recording.take() {
            let _ = std::fs::remove_file(r.stop());
        }
    }
}

/// Reads the recording and deletes it, then transcribes it.
fn transcribe(engine: Engine, path: PathBuf) -> Result<String, &'static str> {
    let read = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let result = if read < MIN_WAV {
        Err("dict_nothing")
    } else {
        match engine {
            Engine::Local { bin, model } => local(&bin, &model, &path),
            Engine::Cloud { url, model, key, provider } => {
                let wav = std::fs::read(&path).map_err(|_| "dict_failed");
                wav.and_then(|wav| cloud(url, model, &key, provider, &wav))
            }
        }
    };
    let _ = std::fs::remove_file(&path);
    let text = clean(&result?);
    if text.is_empty() {
        Err("dict_nothing")
    } else {
        Ok(text)
    }
}

fn local(bin: &Path, model: &Path, wav: &Path) -> Result<String, &'static str> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8)).to_string();
    let mut cmd = Command::new(bin);
    childenv::for_app(&mut cmd).arg("-m").arg(model).arg("-f").arg(wav).args(["-l", lang_code(), "-nt", "-np", "-t", &threads]);
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| {
        log::warn!("[dictation] {}: {e}", bin.display());
        "dict_failed"
    })?;
    if !out.status.success() {
        log::warn!("[dictation] whisper exited with {}", out.status);
        return Err("dict_failed");
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn cloud(url: &str, model: &str, key: &str, provider: &str, wav: &[u8]) -> Result<String, &'static str> {
    let boundary = format!("os-dictation-{:x}", crate::wake::unix_ms());
    let body = multipart(&boundary, &[("model", model), ("language", lang_code()), ("response_format", "json")], wav);
    let resp = ureq::post(url)
        .timeout(Duration::from_secs(60))
        .set("Authorization", &format!("Bearer {key}"))
        .set("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
        .send_bytes(&body);
    match resp {
        Ok(r) => r.into_string().ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["text"].as_str().map(str::to_string)).ok_or("dict_failed"),
        // Only the status: neither the request nor the key is ever logged.
        Err(ureq::Error::Status(code, _)) => {
            log::warn!("[dictation] {provider} answered {code}");
            Err("dict_failed")
        }
        Err(_) => {
            log::warn!("[dictation] {provider} unreachable");
            Err("dict_failed")
        }
    }
}

impl Shell {
    /// Enter / Esc while dictating; true when taken.
    pub(crate) fn dictation_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let event = match key {
            "enter" => Event::Enter,
            "escape" => Event::Escape,
            _ => return false,
        };
        if self.dictation.phase == Phase::Idle {
            return false;
        }
        self.dictation_event(event, cx);
        true
    }

    pub(crate) fn dictation_press(&mut self, cx: &mut Context<Self>) {
        self.dictation_event(Event::Press, cx);
    }

    fn dictation_event(&mut self, event: Event, cx: &mut Context<Self>) {
        let choice = if event == Event::Press && self.dictation.phase == Phase::Idle { self.dictation.choice(true) } else { Choice::Off };
        let ready = matches!(choice, Choice::Ready(_));
        let (phase, effect) = step(self.dictation.phase, event, ready);
        self.dictation.phase = phase;
        match effect {
            Effect::Setup => {
                if let Choice::Setup(what) = choice {
                    self.show_caption(i18n::t("dict_label"), i18n::t(what), false, 6.0);
                    match what {
                        "dict_setup_cloud" => apps::spawn("os-settings agent"),
                        "dict_setup_local" | "dict_setup_any" => apps::spawn("os-settings sound"),
                        _ => {}
                    }
                }
            }
            Effect::Start => {
                if self.dictation.start() {
                    self.open_input();
                    self.stop_after(self.dictation.gen, cx);
                } else {
                    self.dictation.phase = Phase::Idle;
                    self.show_caption(i18n::t("dict_label"), i18n::t("dict_no_rec"), true, 4.0);
                }
            }
            Effect::Stop => self.dictation_transcribe(cx),
            Effect::Cancel => {
                self.dictation.gen += 1;
                if let Some(r) = self.dictation.recording.take() {
                    std::thread::spawn(move || {
                        let _ = std::fs::remove_file(r.stop());
                    });
                }
            }
            Effect::None | Effect::Insert => {}
        }
    }

    /// A recording left running stops by itself after `MAX_RECORDING`.
    fn stop_after(&mut self, gen: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MAX_RECORDING).await;
            let _ = this.update(cx, |shell, cx| {
                if shell.dictation.gen == gen && shell.dictation.recording() {
                    shell.dictation_event(Event::Press, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn dictation_transcribe(&mut self, cx: &mut Context<Self>) {
        let gen = self.dictation.gen;
        let Some(rec) = self.dictation.recording.take() else {
            self.dictation.phase = Phase::Idle;
            return;
        };
        let engine = match self.dictation.choice(false) {
            Choice::Ready(e) => Some(e),
            _ => None,
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let path = rec.stop();
                    match engine {
                        Some(engine) => transcribe(engine, path),
                        None => {
                            let _ = std::fs::remove_file(&path);
                            Err("dict_failed")
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |shell, cx| {
                shell.dictation_done(gen, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn dictation_done(&mut self, gen: u64, result: Result<String, &'static str>, cx: &mut Context<Self>) {
        if gen != self.dictation.gen {
            return;
        }
        let (phase, effect) = step(self.dictation.phase, Event::Finished, true);
        self.dictation.phase = phase;
        if effect != Effect::Insert {
            return;
        }
        match result {
            Ok(text) => {
                self.open_input();
                self.with_input(cx, move |input, window, cx| {
                    let sel = input.selection();
                    let all = input.text();
                    let (start, end) = (sel.start.min(all.len()), sel.end.min(all.len()));
                    let s = spaced(all.get(..start).unwrap_or(""), &text, all.get(end..).unwrap_or(""));
                    input.insert_at_caret(&s, window, cx);
                });
            }
            Err(what) => self.show_caption(i18n::t("dict_label"), i18n::t(what), what == "dict_failed", 4.0),
        }
    }

    /// Whether the microphone key shows: while dictating, and with the setting not off while
    /// `wanted` (the closed dock is hovered or the input is open).
    pub(crate) fn mic_key_shown(&mut self, wanted: bool) -> bool {
        self.dictation.phase != Phase::Idle || (wanted && self.dictation.choice(false) != Choice::Off)
    }

    /// The microphone key, `size` px round at (`left`, `top`) in the dock: a mic (faint when there is
    /// no engine yet), a pulsing red stop square while recording, a loader while transcribing.
    pub(crate) fn render_mic_key(&mut self, left: f32, top: f32, size: f32, t: f32, cx: &mut Context<Self>) -> AnyElement {
        use os_ui::icons::{icon, tip, Icon};
        let phase = self.dictation.phase;
        let choice = if phase == Phase::Idle { self.dictation.choice(false) } else { Choice::Off };
        let tooltip = match (phase, &choice) {
            (Phase::Recording, _) => i18n::t("dict_stop"),
            (Phase::Transcribing, _) => i18n::t("dict_busy"),
            (_, Choice::Setup(what)) => i18n::t(what),
            _ => i18n::t("dict_start"),
        };
        let lit = phase != Phase::Idle;
        let face: AnyElement = match phase {
            Phase::Recording => {
                let still = os_ui::look::look().reduce_motion || os_ui::look::look().turbo;
                let pulse = if still { 1.0 } else { 0.6 + 0.4 * (0.5 + 0.5 * (t * std::f32::consts::TAU / PULSE).cos()) };
                div().size(px(7.0)).rounded(px(1.5)).bg(style::red()).opacity(pulse).into_any_element()
            }
            Phase::Transcribing => icon(Icon::Loader, 11.0, style::muted()).into_any_element(),
            Phase::Idle => icon(Icon::Mic, 11.0, if matches!(choice, Choice::Setup(_)) { style::faint() } else { style::text() }).into_any_element(),
        };
        div()
            .id("orb-mic")
            .absolute()
            .left(px(left))
            .top(px(top))
            .size(px(size))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(if lit { style::key_hover() } else { style::key() })
            .border_1()
            .border_color(if lit { style::edge_lit() } else { style::edge() })
            .cursor_pointer()
            .hover(|s| s.border_color(style::edge_lit()))
            .tooltip(tip(tooltip.to_string()))
            .child(face)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.dictation_press(cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_records_stops_and_cancels() {
        use {Effect as F, Event as E, Phase as P};
        assert_eq!(step(P::Idle, E::Press, true), (P::Recording, F::Start));
        assert_eq!(step(P::Idle, E::Press, false), (P::Idle, F::Setup));
        assert_eq!(step(P::Recording, E::Press, true), (P::Transcribing, F::Stop));
        assert_eq!(step(P::Recording, E::Enter, true), (P::Transcribing, F::Stop));
        assert_eq!(step(P::Recording, E::Escape, true), (P::Idle, F::Cancel));
        assert_eq!(step(P::Transcribing, E::Finished, true), (P::Idle, F::Insert));
        assert_eq!(step(P::Transcribing, E::Escape, true), (P::Idle, F::Cancel));
        // Enter while transcribing is swallowed (the draft waits for the text), a second click too.
        assert_eq!(step(P::Transcribing, E::Enter, true), (P::Transcribing, F::None));
        assert_eq!(step(P::Transcribing, E::Press, true), (P::Transcribing, F::None));
        // Idle keys and late results change nothing.
        assert_eq!(step(P::Idle, E::Enter, true), (P::Idle, F::None));
        assert_eq!(step(P::Idle, E::Escape, true), (P::Idle, F::None));
        assert_eq!(step(P::Idle, E::Finished, true), (P::Idle, F::None));
        assert_eq!(step(P::Recording, E::Finished, true), (P::Recording, F::None));
    }

    fn local() -> Option<(PathBuf, PathBuf)> {
        Some((PathBuf::from("/usr/bin/whisper-cli"), PathBuf::from("/m/ggml-small.bin")))
    }

    fn keys(have: &'static [&'static str]) -> impl Fn(&str) -> Option<String> {
        move |var| have.contains(&var).then(|| format!(" secret-{var} "))
    }

    #[test]
    fn the_engine_follows_the_setting() {
        let cloud = || clouds(keys(&["OPENAI_API_KEY"]), None);
        assert!(matches!(choose(Pref::Auto, true, local(), cloud()), Choice::Ready(Engine::Local { .. })));
        assert!(matches!(choose(Pref::Auto, true, None, cloud()), Choice::Ready(Engine::Cloud { provider: "openai", .. })));
        assert_eq!(choose(Pref::Auto, true, None, vec![]), Choice::Setup("dict_setup_any"));
        assert!(matches!(choose(Pref::Cloud, true, local(), cloud()), Choice::Ready(Engine::Cloud { .. })));
        assert_eq!(choose(Pref::Cloud, true, local(), vec![]), Choice::Setup("dict_setup_cloud"));
        assert_eq!(choose(Pref::Local, true, None, cloud()), Choice::Setup("dict_setup_local"));
        assert_eq!(choose(Pref::Off, true, local(), cloud()), Choice::Off);
        assert_eq!(choose(Pref::Auto, false, local(), cloud()), Choice::Setup("dict_setup_rec"));
        assert_eq!(Pref::parse(Some("cloud")), Pref::Cloud);
        assert_eq!(Pref::parse(Some("weird")), Pref::Auto);
        assert_eq!(Pref::parse(None), Pref::Auto);
    }

    #[test]
    fn the_agents_provider_goes_first_and_keys_stay_out_of_debug() {
        let both = keys(&["OPENAI_API_KEY", "GROQ_API_KEY"]);
        let first = |p| match clouds(&both, p).into_iter().next() {
            Some(Engine::Cloud { provider, key, .. }) => (provider, key),
            _ => unreachable!(),
        };
        assert_eq!(first(None).0, "groq");
        assert_eq!(first(Some("openai")), ("openai", "secret-OPENAI_API_KEY".to_string()));
        assert!(clouds(keys(&[]), None).is_empty());
        let shown = format!("{:?}", clouds(&both, None));
        assert!(!shown.contains("secret"), "{shown}");
    }

    #[test]
    fn models_are_ranked_and_english_only_ones_kept_for_english() {
        let names = ["ggml-base.bin", "ggml-small.en.bin", "ggml-large-v3-turbo-q5_0.bin", "notes.txt"];
        assert_eq!(pick_model(&names, false), Some("ggml-large-v3-turbo-q5_0.bin"));
        assert_eq!(pick_model(&["ggml-base.bin", "ggml-small.en.bin"], false), Some("ggml-base.bin"));
        assert_eq!(pick_model(&["ggml-base.bin", "ggml-small.en.bin"], true), Some("ggml-small.en.bin"));
        assert_eq!(pick_model(&["ggml-small.bin", "ggml-small.en.bin"], true), Some("ggml-small.en.bin"));
        assert_eq!(pick_model(&["ggml-small.en.bin"], false), None);
        assert_eq!(pick_model(&["ggml-custom.bin"], false), Some("ggml-custom.bin"));
        assert_eq!(pick_model(&["model.gguf"], true), None);
    }

    #[test]
    fn secrets_are_read_like_sh_reads_them() {
        let text = "# keys\nexport OPENAI_API_KEY='it'\\''s'\nGROQ_API_KEY=\"g\\\"q\" # note\nX=plain\nX=again\nEMPTY=\n";
        assert_eq!(env_value(text, "OPENAI_API_KEY").as_deref(), Some("it's"));
        assert_eq!(env_value(text, "GROQ_API_KEY").as_deref(), Some("g\"q"));
        assert_eq!(env_value(text, "X").as_deref(), Some("again"));
        assert_eq!(env_value(text, "EMPTY").as_deref(), Some(""));
        assert_eq!(env_value(text, "MISSING"), None);
    }

    #[test]
    fn whisper_markers_are_dropped() {
        assert_eq!(clean(" [BLANK_AUDIO]\n"), "");
        assert_eq!(clean(" Hello there.\n And  again.\n"), "Hello there. And again.");
        assert_eq!(clean("(music)\n Merhaba [Müzik] dünya\n"), "Merhaba dünya");
    }

    #[test]
    fn text_lands_at_the_caret_with_spaces_where_words_meet() {
        assert_eq!(spaced("", " hello world ", ""), "hello world");
        assert_eq!(spaced("note:", "buy milk", ""), " buy milk");
        assert_eq!(spaced("note: ", "buy milk", "and eggs"), "buy milk ");
        assert_eq!(spaced("say", "hi", ", then"), " hi");
        assert_eq!(spaced("a\n", "b", " c"), "b");
        assert_eq!(spaced("x", "  ", "y"), "");
    }

    #[test]
    fn the_form_carries_fields_and_the_audio() {
        let body = multipart("B", &[("model", "whisper-1"), ("language", "tr")], b"RIFF");
        let text = String::from_utf8(body).unwrap();
        assert!(text.starts_with("--B\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-1\r\n--B\r\n"));
        assert!(text.contains("name=\"language\"\r\n\r\ntr\r\n"));
        assert!(text.contains("filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\r\n--B--\r\n"));
    }
}
