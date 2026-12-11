//! Dictation: the microphone key on the orb's rim (lower left, mirroring the recent conversations' key
//! on the lower right). A click records (pw-record, mono 16 kHz WAV under $XDG_RUNTIME_DIR/os); a second
//! click or Enter stops, Esc cancels. The recording is then transcribed off the UI thread and the text
//! goes into the dock input at its caret; nothing is ever sent by itself. The audio file is deleted
//! once it has been read (or the recording was cancelled), and the microphone runs only while the key
//! shows the red stop square.
//!
//! Transcription is on this computer only: os-stt (proto/os-stt, whisper.cpp on the CPU) with a model
//! from ~/.local/share/os/whisper that Settings > Sound downloads. No audio and no text ever leaves the
//! machine. Recording starts the os-stt server (it loads the model while the user speaks and keeps it
//! for the next dictations); without it the recording is transcribed by a one-shot run.
//!
//! The setting (~/.config/os/settings.json): "dictation" on | off (older auto / local / cloud read as
//! on) and "dictation_model", a catalog id (os_stt::catalog). With something missing the key shows its
//! setup state: the tooltip says what, a click opens Settings > Sound. The language follows the UI
//! language.
use crate::{apps, childenv, home_dir, i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
use os_stt::{client, wire};
use serde_json::Value;
use std::path::PathBuf;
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

/// The "dictation" setting: only "off" turns it off (the older auto / local / cloud mean on: there is
/// no engine but the local one any more).
pub(crate) fn enabled(setting: Option<&str>) -> bool {
    setting != Some("off")
}

/// The local engine: the os-stt binary and the model file.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Engine {
    pub bin: PathBuf,
    pub model: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Choice {
    Ready(Engine),
    /// Something is missing: the i18n key of what.
    Setup(&'static str),
    Off,
}

/// Picks the state: off, then the recorder, the engine and the model.
pub(crate) fn choose(on: bool, recorder: bool, bin: Option<PathBuf>, model: Option<PathBuf>) -> Choice {
    if !on {
        return Choice::Off;
    }
    match (recorder, bin, model) {
        (false, _, _) => Choice::Setup("dict_setup_rec"),
        (_, None, _) => Choice::Setup("dict_setup_engine"),
        (_, _, None) => Choice::Setup("dict_setup_model"),
        (true, Some(bin), Some(model)) => Choice::Ready(Engine { bin, model }),
    }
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

/// Looks the engine up now (settings.json, PATH and one stat of the model).
fn detect() -> Choice {
    let settings: Value = std::fs::read_to_string(home_dir().join(".config/os/settings.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    if !enabled(settings["dictation"].as_str()) {
        return Choice::Off;
    }
    // The user's own model file counts as set up too (os-stt's own reading of the settings).
    let home = home_dir();
    let model = os_stt::settings::load(&home).model_path(&home);
    choose(true, which("pw-record").is_some(), which("os-stt"), model)
}

fn prep(cmd: &mut Command) {
    childenv::for_app(cmd);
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

/// Transcribes the recording with os-stt, then deletes it.
fn transcribe(engine: Engine, path: PathBuf) -> Result<String, &'static str> {
    let read = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let result = if read < MIN_WAV {
        Err("dict_nothing")
    } else {
        let req = wire::Request { lang: lang_code().to_string(), model: engine.model, wav: path.clone() };
        client::transcribe(&engine.bin, &req, &prep).map_err(|e| {
            log::warn!("[dictation] {e}");
            "dict_failed"
        })
    };
    let _ = std::fs::remove_file(&path);
    let text = clean(&result?);
    if text.is_empty() {
        Err("dict_nothing")
    } else {
        Ok(text)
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
                    if matches!(what, "dict_setup_model" | "dict_setup_engine") {
                        apps::spawn("os-settings sound");
                    }
                }
            }
            Effect::Start => {
                // The server loads the model while the user speaks.
                if let Choice::Ready(Engine { bin, model }) = &choice {
                    let (bin, model) = (bin.clone(), model.clone());
                    std::thread::spawn(move || client::warm(&bin, &model, &prep));
                }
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
            Phase::Transcribing => icon(Icon::Loader, (size * 0.55).round(), style::muted()).into_any_element(),
            Phase::Idle => icon(Icon::Mic, (size * 0.55).round(), if matches!(choice, Choice::Setup(_)) { style::faint() } else { style::text() }).into_any_element(),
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

    #[test]
    fn the_engine_is_local_and_says_what_is_missing() {
        let bin = || Some(PathBuf::from("/usr/bin/os-stt"));
        let model = || Some(PathBuf::from("/h/.local/share/os/whisper/ggml-small-q5_1.bin"));
        assert_eq!(
            choose(true, true, bin(), model()),
            Choice::Ready(Engine { bin: "/usr/bin/os-stt".into(), model: "/h/.local/share/os/whisper/ggml-small-q5_1.bin".into() })
        );
        assert_eq!(choose(true, true, bin(), None), Choice::Setup("dict_setup_model"));
        assert_eq!(choose(true, true, None, model()), Choice::Setup("dict_setup_engine"));
        assert_eq!(choose(true, false, bin(), model()), Choice::Setup("dict_setup_rec"));
        assert_eq!(choose(false, true, bin(), model()), Choice::Off);
    }

    #[test]
    fn only_off_turns_it_off() {
        assert!(!enabled(Some("off")));
        for on in [None, Some("on"), Some("auto"), Some("local"), Some("cloud"), Some("weird")] {
            assert!(enabled(on), "{on:?}");
        }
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
}
