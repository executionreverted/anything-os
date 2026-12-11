//! First-run setup in the Island (the model is onboard.rs): a detached top segment that buds out of the
//! dock a moment after the shell starts, one step at a time. Choices apply at once (the language and
//! the theme switch live); the work that takes time (a key saved and tested by os-settings, the starter
//! workspaces by starter.rs) runs on a thread and reports back. The workspaces step edits Home and the
//! picked workspaces before anything is written (starter.rs `Draft`): ↑↓ picks a row, typing renames it,
//! ←→ changes its logo, Tab its hue, Ctrl+N adds a workspace, Delete removes one; Enter writes them. While setup is open the session's
//! first prompt is held; when it ends the orb greets once (a System turn, so the System messages model
//! rule picks its model).
use crate::fx::Fx;
use crate::i18n::{self, Lang, Sentence};
use crate::island::Target;
use crate::onboard::{self, Progress, Seen, Start, Step, PHASES, TOUR};
use crate::bar::wstabs::pick_el;
use crate::starter::{self, Draft, HomeNow, Origin, INTENTS};
use crate::wake::{channel, Sender};
use crate::{style, AgentState, PromptKind, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, FontWeight, MouseButton, Rgba};
use os_ui::icons::{icon, tip, Icon};
use os_ui::look::Theme;
use os_ui::perf::Performance;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// The panel buds out of the dock this long after the shell starts (the orb shows first).
const DELAY: Duration = Duration::from_millis(900);
/// A tour key that was pressed shows its check this long before the next one.
const HIT_HOLD: Duration = Duration::from_millis(1200);
const MAX_W: f32 = 620.0;
const PAD: f32 = 22.0;
const HEAD_H: f32 = 20.0;
const TITLE_H: f32 = 64.0;
const FOOT_H: f32 = 30.0;
const GAP: f32 = 18.0;
/// Air between the title and the step's controls.
const BODY_TOP: f32 = 16.0;
/// Intent chips per row.
const COLS: usize = 4;
/// A row of the workspaces step, the gap between rows, and a cell of its logo grid.
const WS_ROW: f32 = 34.0;
const WS_GAP: f32 = 6.0;
const LOGO_CELL: f32 = 28.0;
/// The morning brief's time unless the user moves it (08:30), and the step of the arrows.
const BRIEF_AT: u32 = 8 * 60 + 30;
const BRIEF_STEP: u32 = 15;
/// Rows the keyboard and time zone lists show, one of them, and the gap between rows.
const LIST_ROWS: usize = 5;
const LIST_ROW: f32 = 28.0;
const LIST_GAP: f32 = 4.0;
/// A search or test field of the region steps.
const FIELD_H: f32 = 40.0;

/// Providers a key can be pasted for: (OpenCode's provider id, its name).
pub(crate) const PAID: [(&str, &str); 5] = [("anthropic", "Anthropic"), ("openai", "OpenAI"), ("openrouter", "OpenRouter"), ("google", "Gemini"), ("opencode-go", "OpenCode Go")];

/// A line under a step's controls: what is happening or what happened.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tone {
    Muted,
    Ok,
    Bad,
}

/// Work done off the UI thread.
enum Msg {
    /// os-settings wrote the key (the model it put first in the provider list, if it found one).
    KeySaved(Result<String, String>),
    /// The one-request check: its round trip in ms.
    KeyTested(Result<u64, String>),
    Applied(Result<starter::Made, String>),
    /// os-settings applied a region choice (what, the result).
    Region(&'static str, Result<String, String>),
    /// The time zone the network reported.
    Detected(Result<String, String>),
    /// The password helper is done.
    Password(crate::onboardpw::Outcome),
}

/// The password step: whether the account has one, and the two masked fields that set the first one
/// right here (never in a terminal: setup covers the whole screen, a window would open behind it).
#[derive(Default)]
struct PwStep {
    /// The account has a password (it had one, or it was just set here).
    has: bool,
    /// It was set in this step.
    set: bool,
    new: os_ui::keyfield::KeyField,
    again: os_ui::keyfield::KeyField,
    /// Typing goes to the second field.
    on_again: bool,
    busy: bool,
}

impl PwStep {
    /// The fields still type (no password yet, nothing running).
    fn open(&self) -> bool {
        !self.has && !self.busy
    }

    fn clear(&mut self) {
        self.new.clear();
        self.again.clear();
        self.on_again = false;
    }
}

pub(crate) struct Onboard {
    pub open: bool,
    opened_at: Instant,
    /// The panel has been asked for (the delay after opening is over).
    shown: bool,
    step: Step,
    paid: bool,
    /// The highlighted option of a choice step (language, theme, agent; the intent cursor).
    sel: usize,
    name: os_ui::keyfield::KeyField,
    /// The name saved as a pinned memory.
    name_saved: Option<String>,
    /// The pasted key: never drawn, cleared once it is handed to os-settings.
    key: os_ui::keyfield::KeyField,
    provider: usize,
    /// Saving or testing the key is under way.
    key_busy: bool,
    /// The key works (its test answered).
    key_ok: bool,
    /// A provider whose key was saved in this run (the agent restarts to read it).
    key_saved: Option<String>,
    picked: Vec<usize>,
    /// The workspaces step's rows (Home, the picked intents, the user's own).
    drafts: Vec<Draft>,
    /// The rows were written as they are now (an edit after that writes them again).
    ws_applied: bool,
    applying: bool,
    /// The workspaces setup made (their labels).
    made: Vec<String>,
    /// The morning brief's time (minutes after midnight) and whether setup made it.
    brief_at: u32,
    brief_made: bool,
    note: Option<(String, Tone)>,
    /// When the key the tour waits for was pressed.
    hit: Option<Instant>,
    /// The password step.
    pw: PwStep,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    /// The region steps: xkb layouts (code, name) and tz zones, loaded when their step opens.
    layouts: Vec<(String, String)>,
    zones: Vec<String>,
    /// The search typed into the keyboard or time zone list.
    query: os_ui::keyfield::KeyField,
    /// The keyboard step's test field, and whether typing goes there (Tab) instead of the search.
    kb_test: os_ui::keyfield::KeyField,
    kb_testing: bool,
    /// The layout in use before the step previewed another one (restored if the step is skipped).
    kb_before: Option<String>,
    /// The theme step's pick, not yet given to os-theme (its palette goes out when the step is left:
    /// one reload, not one per arrow).
    theme_picked: Option<Theme>,
    detecting: bool,
    /// The session's first OS prompt, held while setup is open.
    held: Option<Held>,
    /// The greeting goes with the next session prompt (setup restarted the agent for a new key);
    /// whether setup was skipped.
    greet_due: Option<bool>,
}

/// A session's first prompt.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Held {
    /// A new session: the boot prompt.
    Boot,
    /// A session loaded after a restart.
    Restart,
}

impl Onboard {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            open: false,
            opened_at: Instant::now(),
            shown: false,
            step: Step::Lang,
            paid: false,
            sel: 0,
            name: os_ui::keyfield::KeyField::new(),
            name_saved: None,
            key: os_ui::keyfield::KeyField::masked(),
            provider: 0,
            key_busy: false,
            key_ok: false,
            key_saved: None,
            picked: Vec::new(),
            drafts: Vec::new(),
            ws_applied: false,
            applying: false,
            made: Vec::new(),
            brief_at: BRIEF_AT,
            brief_made: false,
            note: None,
            hit: None,
            pw: PwStep::default(),
            layouts: Vec::new(),
            zones: Vec::new(),
            query: os_ui::keyfield::KeyField::new(),
            kb_test: os_ui::keyfield::KeyField::new(),
            kb_testing: false,
            kb_before: None,
            theme_picked: None,
            detecting: false,
            tx,
            rx,
            held: None,
            greet_due: None,
        }
    }

    fn progress(&self) -> Progress {
        Progress { step: self.step, paid: self.paid, made: self.made.clone(), key: self.key_saved.clone() }
    }

    /// The option a choice step starts on: what is in use now.
    fn default_sel(&self, step: Step) -> usize {
        match step {
            Step::Lang => usize::from(i18n::lang() == Lang::Tr),
            Step::Theme => Theme::ALL.iter().position(|t| *t == os_ui::look::theme()).unwrap_or(0),
            Step::Speed => {
                let p = onboard::speed_default(onboard::chosen_performance(), &os_ui::perf::Machine::read());
                usize::from(p == Performance::Turbo)
            }
            Step::Agent => usize::from(self.paid),
            Step::Keyboard => {
                let cur = onboard::current_layout();
                self.layouts.iter().position(|(c, _)| *c == cur).unwrap_or(0)
            }
            Step::Zone => {
                let cur = onboard::current_zone();
                self.zones.iter().position(|z| *z == cur).unwrap_or(0)
            }
            _ => 0,
        }
    }

    /// Loads what a region step lists (once) and clears its search and test fields.
    fn prepare(&mut self, step: Step) {
        self.query.clear();
        self.kb_test.clear();
        self.kb_testing = false;
        self.detecting = false;
        match step {
            Step::Keyboard if self.layouts.is_empty() => self.layouts = onboard::layouts(),
            Step::Zone if self.zones.is_empty() => self.zones = onboard::zones(),
            _ => {}
        }
    }

    /// The labels the search runs over: "code name" for layouts, the zone for zones.
    fn region_labels(&self) -> Vec<String> {
        match self.step {
            Step::Keyboard => self.layouts.iter().map(|(c, n)| format!("{c} {n}")).collect(),
            Step::Zone => self.zones.clone(),
            _ => Vec::new(),
        }
    }

    /// The entries the search keeps (indices into the layouts or zones).
    fn region_hits(&self) -> Vec<usize> {
        onboard::search(&self.region_labels(), self.query.text())
    }

    /// The highlighted entry's index into the layouts or zones.
    fn region_pick(&self) -> Option<usize> {
        self.region_hits().get(self.sel).copied()
    }
}

/// Sets the compositor's keyboard layout now (the preview of the keyboard step; nothing is saved).
fn preview_layout(layout: &str) {
    if !layout.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-' || b == b',') {
        return;
    }
    let lua = format!("hl.config({{ input = {{ kb_layout = \"{layout}\" }} }})");
    std::thread::spawn(move || {
        let _ = std::process::Command::new("hyprctl").args(["eval", &lua]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    });
}

/// os-settings: OS_SETTINGS_PATH, else next to the shell, else the installed one.
fn settings_bin() -> std::path::PathBuf {
    std::env::var_os("OS_SETTINGS_PATH")
        .map(std::path::PathBuf::from)
        .or_else(|| Some(std::env::current_exe().ok()?.parent()?.join("os-settings")).filter(|p| p.exists()))
        .unwrap_or_else(|| crate::prefix::bin("os-settings").into())
}

/// Runs `os-settings ARGS` with `input` on stdin: its first stdout line, or its error.
fn run_settings(args: &[&str], input: Option<String>) -> Result<String, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(settings_bin())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("os-settings: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        if let Some(text) = input {
            let _ = stdin.write_all(text.as_bytes());
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let first = |b: &[u8]| String::from_utf8_lossy(b).lines().next().unwrap_or("").trim().to_string();
    if out.status.success() {
        Ok(first(&out.stdout))
    } else {
        Err(Some(first(&out.stderr)).filter(|e| !e.is_empty()).unwrap_or_else(|| "os-settings failed".into()))
    }
}

fn mono(size: f32, color: Rgba, text: impl Into<String>) -> gpui::Div {
    div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text.into())
}

fn sans(size: f32, color: Rgba, text: impl Into<String>) -> gpui::Div {
    div().font_family(style::sans()).text_size(px(size)).text_color(color).child(text.into())
}

/// An option key: chosen ones carry an ink ring.
fn option(chosen: bool) -> gpui::Div {
    div()
        .flex()
        .rounded(px(style::RADIUS))
        .bg(if chosen { style::key_hover() } else { style::key() })
        .border_1()
        .border_color(if chosen { style::text() } else { style::edge() })
        .cursor_pointer()
}

fn caret() -> gpui::Div {
    div().flex_none().w(px(2.0)).h(px(22.0)).bg(style::text())
}

/// The words for what setting the password came to.
fn password_words(o: crate::onboardpw::Outcome) -> &'static str {
    use crate::onboardpw::Outcome;
    match o {
        Outcome::Done => "ob_pw_done",
        Outcome::Mismatch => "ob_pw_mismatch",
        Outcome::BadInput => "ob_pw_bad",
        Outcome::NoPermission => "ob_pw_no_permission",
        Outcome::HasOne => "ob_pw_has",
        Outcome::Failed => "ob_pw_failed",
    }
}

/// The height of a region list.
fn list_h() -> f32 {
    LIST_ROWS as f32 * LIST_ROW + (LIST_ROWS - 1) as f32 * LIST_GAP
}

impl Shell {
    /// At start: setup opens on a fresh system and resumes an interrupted one.
    pub(crate) fn start_onboarding(&mut self) {
        let used_before = onboard::used_before(&crate::home_dir());
        let progress = match onboard::start(&onboard::state_dir(), used_before) {
            Start::No => return,
            Start::Fresh => Progress::new(),
            Start::Resume(p) => p,
        };
        self.open_onboarding(progress);
    }

    /// `/onboarding` (Settings > About "Run setup again", `os-ctl onboarding`): from the first step.
    pub(crate) fn restart_onboarding(&mut self) {
        if self.onboard.open {
            return;
        }
        let _ = std::fs::remove_file(onboard::state_dir().join("onboarded"));
        self.open_onboarding(Progress::new());
    }

    /// Shots: setup on its password step with what was typed and the note `note` (an i18n key; bad
    /// when `bad`). `has` shows the step of an account that has a password.
    #[cfg(test)]
    pub(crate) fn shot_password(&mut self, has: bool, new: &str, again: &str, note: Option<(&'static str, bool)>) {
        self.restart_onboarding();
        self.onboard_go(Some(Step::Password));
        let o = &mut self.onboard;
        o.pw = PwStep { has, ..PwStep::default() };
        o.pw.new.set_text(new);
        o.pw.again.set_text(again);
        o.pw.on_again = !new.is_empty();
        o.note = note.map(|(k, bad)| (i18n::t(k).to_string(), if bad { Tone::Bad } else { Tone::Ok }));
    }

    fn open_onboarding(&mut self, p: Progress) {
        let o = &mut self.onboard;
        o.open = true;
        o.opened_at = Instant::now();
        o.shown = false;
        o.step = p.step;
        o.paid = p.paid;
        o.made = p.made;
        o.key_saved = p.key;
        o.picked.clear();
        o.drafts.clear();
        o.ws_applied = false;
        o.note = None;
        o.hit = None;
        o.prepare(o.step);
        o.sel = o.default_sel(o.step);
        onboard::save(&onboard::state_dir(), &o.progress());
        log::info!("[onboard] open at {}", o.step.id());
        if self.onboard.step == Step::Workspaces {
            // Resumed here: Home's row (the picks of the interrupted run are not kept).
            self.sync_ws_drafts();
        }
    }

    /// A session's first prompt, written when it goes out (setup may have changed the language meanwhile).
    fn held_text(&self, h: Held) -> String {
        match h {
            Held::Boot => self.boot_prompt(),
            Held::Restart => Self::restart_prompt(),
        }
    }

    /// The session's first OS prompt (the boot greeting, or the one after a restart): held while setup
    /// is open; the greeting setup owes goes with it.
    pub(crate) fn session_prompt(&mut self, h: Held) {
        if self.onboard.open {
            self.onboard.held = Some(h);
            self.state = AgentState::Idle;
            return;
        }
        let mut text = self.held_text(h);
        if let Some(skipped) = self.onboard.greet_due.take() {
            text = format!("{text}\n\n{}", self.greeting(skipped));
        }
        self.send_prompt(PromptKind::Os, &text);
    }

    /// A message the user sends while setup holds the session's first prompt: that prompt goes first.
    pub(crate) fn release_held(&mut self) {
        if let Some(h) = self.onboard.held.take() {
            let text = self.held_text(h);
            self.queue.push_back((PromptKind::Os, text));
        }
    }

    /// The orb's one greeting after setup: what setup did, and one thing to try.
    fn greeting(&self, skipped: bool) -> String {
        let o = &self.onboard;
        let mut facts = Vec::new();
        if skipped {
            facts.push("The user skipped the first-run setup.".to_string());
        } else {
            facts.push("The user just finished the first-run setup.".to_string());
        }
        if let Some(n) = &o.name_saved {
            facts.push(format!("They want to be called {n} (saved as a pinned memory)."));
        }
        if !o.made.is_empty() {
            facts.push(format!(
                "Setup made the intent workspaces {} with starter tiles, and an example automation that is off (Settings > Automations).",
                o.made.join(" and ")
            ));
        }
        format!(
            "[OS event] {} Greet them once, by name if you know it, in one or two short sentences in {}, and point at \
             one concrete thing to try now (asking you for a tile, a workspace setup made, or a shortcut such as \
             Super+Space). No tiles for this.",
            facts.join(" "),
            i18n::lang_name()
        )
    }

    /// Ends setup (`skipped`: SKIP SETUP): the marker, the panel tucks away, the orb greets once.
    fn finish_onboarding(&mut self, skipped: bool) {
        if let Some(before) = self.onboard.kb_before.take() {
            preview_layout(&before);
        }
        self.apply_theme_palette();
        onboard::mark_done(&onboard::state_dir());
        // Home's starter, now that the language is chosen (a desktop in use before gets nothing).
        crate::starter::seed_home(crate::os_mcp_path(), if i18n::lang() == i18n::Lang::Tr { "tr" } else { "en" });
        self.onboard.open = false;
        self.onboard.key.clear();
        log::info!("[onboard] done (skipped: {skipped})");
        self.fx(Fx::MenuSelect, None);
        if self.onboard.key_saved.take().is_some() && self.agent.is_some() {
            // The agent reads keys when it starts: reconnect, and greet with the session's first prompt.
            self.onboard.held = None;
            self.onboard.greet_due = Some(skipped);
            self.command_or_prompt("/connect".into());
            return;
        }
        let greeting = self.greeting(skipped);
        let text = match self.onboard.held.take() {
            Some(h) => format!("{}\n\n{greeting}", self.held_text(h)),
            None => greeting,
        };
        self.queue.push_back((PromptKind::Os, text));
    }

    fn onboard_go(&mut self, to: Option<Step>) {
        // Leaving the keyboard step without choosing: the layout it previewed goes back.
        if let Some(before) = self.onboard.kb_before.take() {
            preview_layout(&before);
        }
        self.apply_theme_palette();
        let Some(step) = to else { return self.finish_onboarding(false) };
        let o = &mut self.onboard;
        o.step = step;
        o.prepare(step);
        o.sel = o.default_sel(step);
        o.note = None;
        o.hit = None;
        // The password fields never outlive their step.
        o.pw.clear();
        if step == Step::Password && !o.pw.busy {
            o.pw = PwStep { has: crate::onboardpw::has_password(), ..PwStep::default() };
        }
        onboard::save(&onboard::state_dir(), &o.progress());
        if step == Step::Workspaces {
            self.sync_ws_drafts();
        }
        self.fx(Fx::MenuSelect, None);
    }

    /// Home as defs.json has it now (None: os-ws has not listed it).
    fn home_now(&self) -> Option<HomeNow> {
        self.ws.defs.iter().find(|d| d.name == starter::HOME).map(|d| HomeNow { label: d.label().to_string(), icon: d.icon.clone(), hue: d.hue.map(|h| h.key().to_string()), kind: d.kind })
    }

    /// The workspaces step's rows follow the picks (edits made before stay).
    fn sync_ws_drafts(&mut self) {
        let home = self.home_now();
        let o = &mut self.onboard;
        let before = o.drafts.clone();
        starter::sync_drafts(&mut o.drafts, &o.picked, home.as_ref(), i18n::lang() == Lang::Tr);
        if o.drafts != before {
            o.ws_applied = false;
        }
        o.sel = o.sel.min(o.drafts.len().saturating_sub(1));
    }

    /// Writes the workspaces step's rows: Home's changes with `os-ws set`, the others as definitions with
    /// their starter tiles (starter.rs). Nothing to write: on to the next step.
    fn apply_workspaces(&mut self) {
        if self.onboard.applying {
            return;
        }
        let home = self.home_now();
        let listed: Vec<(String, i64)> = os_wsfiles::listed().into_iter().map(|(n, i, _, _)| (n, i)).collect();
        let o = &mut self.onboard;
        let plan = starter::plan_drafts(&o.drafts, &listed, home.as_ref(), i18n::lang() == Lang::Tr);
        if plan.is_empty() {
            o.ws_applied = true;
            let paid = o.paid;
            return self.onboard_go(onboard::after(Step::Workspaces, paid));
        }
        o.applying = true;
        o.note = Some((i18n::t("ob_making").to_string(), Tone::Muted));
        let tx = o.tx.clone();
        let (home, mcp) = (crate::home_dir(), crate::os_mcp_path());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Applied(starter::apply(&plan, &home, &mcp)));
        });
    }

    /// An edit of the workspaces step's rows: they are written again on Enter.
    fn ws_edit(&mut self, f: impl FnOnce(&mut Onboard)) {
        let o = &mut self.onboard;
        if o.applying {
            return;
        }
        f(o);
        o.ws_applied = false;
        o.note = None;
        o.sel = o.sel.min(o.drafts.len().saturating_sub(1));
    }

    fn ws_add(&mut self) {
        self.ws_edit(|o| {
            let n = o.drafts.iter().filter(|d| d.origin == Origin::Own).count() + 1;
            match starter::add_own(&mut o.drafts, i18n::tf("ob_ws_new", n)) {
                Some(i) => o.sel = i,
                None => o.note = Some((i18n::t("ob_ws_full").to_string(), Tone::Muted)),
            }
        });
    }

    fn ws_remove(&mut self, i: usize) {
        self.ws_edit(|o| {
            if let Some(Origin::Intent(k)) = starter::remove(&mut o.drafts, i) {
                o.picked.retain(|p| *p != k);
            }
        });
    }

    /// Keys of the workspaces step.
    fn onboard_ws_key(&mut self, key: &str, typed: Option<&str>, ctrl: bool) {
        let o = &mut self.onboard;
        let n = o.drafts.len();
        match key {
            "up" => o.sel = o.sel.saturating_sub(1),
            "down" => o.sel = (o.sel + 1).min(n.saturating_sub(1)),
            "left" | "right" => {
                let step = if key == "left" { -1 } else { 1 };
                self.ws_edit(|o| {
                    let sel = o.sel;
                    if let Some(d) = o.drafts.get_mut(sel) {
                        d.cycle_logo(step);
                    }
                });
            }
            "tab" => self.ws_edit(|o| {
                let sel = o.sel;
                if let Some(d) = o.drafts.get_mut(sel) {
                    d.cycle_hue();
                }
            }),
            "n" if ctrl => self.ws_add(),
            // Tiles or apps for the row.
            "t" if ctrl => self.ws_edit(|o| {
                let sel = o.sel;
                if let Some(d) = o.drafts.get_mut(sel) {
                    d.toggle_kind();
                }
            }),
            "delete" => {
                let sel = o.sel;
                self.ws_remove(sel);
            }
            "backspace" => self.ws_edit(|o| {
                let sel = o.sel;
                if let Some(d) = o.drafts.get_mut(sel) {
                    d.edit(if ctrl { Some("") } else { None });
                }
            }),
            _ => {
                if let Some(t) = typed.filter(|_| !ctrl) {
                    let t = t.to_string();
                    self.ws_edit(|o| {
                        let sel = o.sel;
                        if let Some(d) = o.drafts.get_mut(sel) {
                            d.edit(Some(&t));
                        }
                    });
                }
            }
        }
    }

    /// Enter: the step's own action, else on to the next step.
    fn onboard_next(&mut self) {
        let step = self.onboard.step;
        match step {
            Step::Lang => self.apply_region("locale", if self.onboard.sel == 1 { "tr" } else { "en" }.to_string()),
            Step::Keyboard => match self.onboard.region_pick().and_then(|i| self.onboard.layouts.get(i)).map(|(c, _)| c.clone()) {
                Some(code) => {
                    // Chosen: the preview stays (os-settings saves and applies the same layout).
                    self.onboard.kb_before = None;
                    self.apply_region("keyboard", code);
                }
                None => return,
            },
            Step::Zone => match self.onboard.region_pick().and_then(|i| self.onboard.zones.get(i)).cloned() {
                Some(zone) => self.apply_region("zone", zone),
                None => return,
            },
            Step::Name => self.save_name(),
            Step::Speed => self.apply_speed(),
            Step::Password if self.onboard.pw.busy => return,
            Step::Password if !self.onboard.pw.has => return self.password_enter(),
            Step::Agent => self.onboard.paid = self.onboard.sel == 1,
            Step::Key if !self.onboard.key_ok => return self.save_key(),
            Step::Workspaces if !self.onboard.ws_applied => return self.apply_workspaces(),
            Step::Brief if self.onboard.sel == 0 => self.make_brief(),
            Step::Tour(_) if self.onboard.hit.is_none() => return,
            _ => {}
        }
        if self.onboard.key_busy || self.onboard.applying {
            return;
        }
        let paid = self.onboard.paid;
        self.onboard_go(onboard::after(step, paid));
    }

    /// Esc: the step is left as it is (nothing saved) and setup goes on.
    /// Enter in the password step: on to the second field while it is empty, else the two go to the
    /// helper (off the UI thread); the fields are cleared at once.
    fn password_enter(&mut self) {
        use crate::onboardpw::{precheck, Outcome};
        let o = &mut self.onboard;
        if !o.pw.on_again && !o.pw.new.text().is_empty() && o.pw.again.text().is_empty() {
            o.pw.on_again = true;
            return;
        }
        match precheck(o.pw.new.text(), o.pw.again.text()) {
            Err(Outcome::BadInput) if o.pw.new.text().is_empty() => {
                o.pw.on_again = false;
                o.note = Some((i18n::t("ob_pw_empty").to_string(), Tone::Bad));
                return;
            }
            Err(e) => {
                o.note = Some((i18n::t(password_words(e)).to_string(), Tone::Bad));
                o.pw.again.clear();
                o.pw.on_again = true;
                return;
            }
            Ok(()) => {}
        }
        let (new, again) = (o.pw.new.text().to_string(), o.pw.again.text().to_string());
        o.pw.clear();
        o.pw.busy = true;
        o.note = Some((i18n::t("ob_pw_setting").to_string(), Tone::Muted));
        let tx = o.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Password(crate::onboardpw::set(new, again)));
        });
    }

    fn onboard_skip(&mut self) {
        let o = &mut self.onboard;
        if o.key_busy || o.applying {
            return;
        }
        o.key.clear();
        o.name.clear();
        let (step, paid) = (o.step, o.paid);
        self.onboard_go(onboard::after(step, paid));
    }

    fn onboard_back(&mut self) {
        let (step, paid) = (self.onboard.step, self.onboard.paid);
        if let Some(prev) = onboard::before(step, paid) {
            self.onboard_go(Some(prev));
        }
    }

    /// Hands a region choice to os-settings (`os-settings region <what> <value>`: settings.json, then
    /// localectl or timedatectl through polkit); setup goes on meanwhile, a failure is logged.
    fn apply_region(&mut self, what: &'static str, value: String) {
        log::info!("[onboard] {what} {value}");
        let tx = self.onboard.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Region(what, run_settings(&["region", what, &value], None)));
        });
    }

    /// Asks the network for the time zone (only when the user presses Tab or DETECT).
    fn detect_zone(&mut self) {
        let o = &mut self.onboard;
        if o.detecting {
            return;
        }
        o.detecting = true;
        o.note = Some((i18n::t("ob_zone_detecting").to_string(), Tone::Muted));
        let tx = o.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Detected(run_settings(&["region", "detect"], None)));
        });
    }

    /// Tab on the keyboard step: typing moves between the search and the test field; the test field
    /// previews the highlighted layout, the search goes back to the one in use.
    fn toggle_kb_test(&mut self) {
        let o = &mut self.onboard;
        let Some(code) = o.region_pick().and_then(|i| o.layouts.get(i)).map(|(c, _)| c.clone()) else { return };
        o.kb_testing = !o.kb_testing;
        if o.kb_testing {
            if o.kb_before.is_none() {
                o.kb_before = Some(onboard::current_layout());
            }
            preview_layout(&code);
        } else if let Some(before) = o.kb_before.take() {
            preview_layout(&before);
        }
    }

    /// Up and down in a region list (the keyboard step previews the new layout while testing).
    fn region_move(&mut self, down: bool) {
        let o = &mut self.onboard;
        let n = o.region_hits().len();
        if n == 0 {
            return;
        }
        o.sel = if down { (o.sel + 1).min(n - 1) } else { o.sel.saturating_sub(1) };
        if o.step == Step::Keyboard && o.kb_testing {
            if let Some((code, _)) = o.region_pick().and_then(|i| o.layouts.get(i)) {
                preview_layout(code);
            }
        }
    }

    /// Picks a row of a region list with the pointer.
    fn region_click(&mut self, i: usize) {
        let o = &mut self.onboard;
        o.sel = i;
        if o.step == Step::Keyboard && o.kb_testing {
            if let Some((code, _)) = o.region_pick().and_then(|i| o.layouts.get(i)) {
                preview_layout(code);
            }
        }
    }

    /// Typing on a region step: the test field while testing, else the search (back to its first hit).
    fn region_key(&mut self, key: &str, typed: Option<&str>, m: &gpui::Modifiers, cx: &mut gpui::App) {
        let o = &mut self.onboard;
        let field = if o.step == Step::Keyboard && o.kb_testing { &mut o.kb_test } else { &mut o.query };
        field.set_max_chars(Some(60));
        if crate::field::key(field, key, typed, m, cx) != os_ui::keyfield::Keyed::Changed {
            return;
        }
        if !(o.step == Step::Keyboard && o.kb_testing) {
            o.sel = 0;
        }
    }

    fn pick_lang(&mut self, i: usize) {
        let lang = if i == 1 { Lang::Tr } else { Lang::En };
        self.onboard.sel = i;
        i18n::set_lang(lang);
        if let Err(e) = onboard::set_setting("lang", serde_json::json!(if i == 1 { "tr" } else { "en" })) {
            log::warn!("[onboard] language: {e}");
        }
    }

    fn pick_theme(&mut self, i: usize) {
        let Some(theme) = Theme::ALL.get(i).copied() else { return };
        self.onboard.sel = i;
        match onboard::set_setting("theme", serde_json::json!(theme.key())) {
            Ok(()) => {
                os_ui::look::invalidate();
                self.onboard.theme_picked = Some(theme);
            }
            Err(e) => log::warn!("[onboard] theme: {e}"),
        }
    }

    /// The theme picked on the theme step, for everything outside the GPUI surfaces (Hyprland's borders,
    /// the lock screen, the launcher, GTK light or dark): `os-settings theme`, as Settings > Appearance
    /// does it. Runs when the step is left, whichever way.
    fn apply_theme_palette(&mut self) {
        let Some(theme) = self.onboard.theme_picked.take() else { return };
        let tx = self.onboard.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Region("theme", run_settings(&["theme", theme.key()], None)));
        });
    }

    /// Writes the performance mode the step shows (Enter is the consent; Esc leaves it as it was), then
    /// Hyprland reloads to take it (hyprland.lua reads it) and every surface follows the look.
    fn apply_speed(&mut self) {
        let p = Performance::ALL[self.onboard.sel.min(1)];
        match onboard::set_setting(os_ui::perf::KEY, serde_json::json!(p.key())) {
            Ok(()) => {
                log::info!("[onboard] performance {}", p.key());
                os_ui::look::invalidate();
                std::thread::spawn(|| {
                    let _ = std::process::Command::new("hyprctl")
                        .args(["reload", "config-only"])
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                });
            }
            Err(e) => log::warn!("[onboard] performance: {e}"),
        }
    }

    /// The name as a pinned memory (the consent is the SAVE key; Esc saves nothing).
    fn save_name(&mut self) {
        let name: String = self.onboard.name.text().trim().chars().take(40).collect();
        if name.is_empty() {
            return;
        }
        if !os_memory::enabled() {
            self.onboard.note = Some((i18n::t("ob_memory_off").to_string(), Tone::Muted));
            return;
        }
        let store = os_memory::Store::open();
        let now = os_memory::now_secs();
        let draft = os_memory::Draft {
            text: format!("The user's name is {name}; call them {name}."),
            kind: os_memory::Kind::Preference,
            tags: vec!["name".into()],
            due: None,
            source: os_memory::Source::User,
            origin: None,
        };
        let saved = store.save(draft, now).and_then(|s| {
            let id = match s {
                os_memory::Saved::New(id) | os_memory::Saved::Updated(id) => id,
            };
            store.update(&id, os_memory::Patch { pinned: Some(true), ..Default::default() }, now)
        });
        match saved {
            Ok(_) => self.onboard.name_saved = Some(name),
            Err(e) => log::warn!("[onboard] name: {e}"),
        }
    }

    /// Hands the key to os-settings (stdin, never argv), which writes secrets.env (0600) and puts the
    /// provider first; then its one-request check.
    fn save_key(&mut self) {
        let o = &mut self.onboard;
        let key = o.key.text().trim().to_string();
        o.key.clear();
        if key.is_empty() || o.key_busy {
            return;
        }
        let provider = PAID[o.provider].0;
        o.key_busy = true;
        o.note = Some((i18n::t("ob_key_saving").to_string(), Tone::Muted));
        let tx = o.tx.clone();
        std::thread::spawn(move || {
            let saved = run_settings(&["key-set", provider], Some(key + "\n"));
            let ok = saved.is_ok();
            let _ = tx.send(Msg::KeySaved(saved));
            if ok {
                let tested = run_settings(&["key-test", provider], None).and_then(|ms| ms.parse::<u64>().map_err(|_| ms));
                let _ = tx.send(Msg::KeyTested(tested));
            }
        });
    }

    /// The morning brief as a scheduled job (the user's, so it is on); one setup made before is moved
    /// to the new time and turned on.
    fn make_brief(&mut self) {
        use os_rules::job::{morning_brief, BRIEF_ID};
        let at = os_rules::schedule::Clock { h: (self.onboard.brief_at / 60) as u8, m: (self.onboard.brief_at % 60) as u8 };
        let home = crate::home_dir();
        let v = morning_brief(at);
        let made = if os_rules::store::exists(&home, BRIEF_ID) {
            os_rules::store::update(&home, BRIEF_ID, &serde_json::json!({ "trigger": v["trigger"], "enabled": true })).map(|_| ())
        } else {
            os_rules::store::create(&home, &v).map(|_| ())
        };
        match made {
            Ok(()) => self.onboard.brief_made = true,
            Err(e) => log::warn!("[onboard] morning brief: {}", e.join("; ")),
        }
    }

    /// The brief's time moves by a quarter of an hour, within the day.
    fn nudge_brief(&mut self, later: bool) {
        let o = &mut self.onboard;
        o.sel = 0;
        o.brief_at = if later { (o.brief_at + BRIEF_STEP) % 1440 } else { (o.brief_at + 1440 - BRIEF_STEP) % 1440 };
    }

    fn toggle_intent(&mut self, i: usize) {
        let o = &mut self.onboard;
        if o.applying || !o.made.is_empty() {
            return;
        }
        o.sel = i;
        match o.picked.iter().position(|p| *p == i) {
            Some(at) => {
                o.picked.remove(at);
            }
            None if o.picked.len() < starter::MAX_WORKSPACES => o.picked.push(i),
            // A third pick replaces the second.
            None => {
                o.picked.pop();
                o.picked.push(i);
            }
        }
    }

    /// The user did what the tour waits for (a command from the compositor's bind, a workspace switch,
    /// or the key on the shell's own surface).
    pub(crate) fn onboard_seen(&mut self, seen: Seen) {
        let o = &mut self.onboard;
        if o.open && o.hit.is_none() && onboard::answers(o.step, seen) {
            log::info!("[onboard] tour: {seen:?}");
            o.hit = Some(Instant::now());
            self.fx(Fx::MenuSelect, None);
        }
    }

    /// A tour key pressed on the shell's own surface (no compositor bind took it: the dev window, a
    /// cage): does what the bind would, and counts. True when it was taken.
    pub(crate) fn onboard_tour_key(&mut self, key: &str, super_key: bool, shift: bool) -> bool {
        let o = &self.onboard;
        if !o.open || !matches!(o.step, Step::Tour(_)) {
            return false;
        }
        let Some(seen) = onboard::seen_key(key, super_key, shift) else { return false };
        match seen {
            Seen::Launcher => self.command_or_prompt("/launcher".into()),
            Seen::Ask => self.command_or_prompt("/prompt".into()),
            Seen::Overview => self.command_or_prompt("/overview".into()),
            Seen::Conversations => self.command_or_prompt("/sessions".into()),
            Seen::Workspace => {
                let next = self.ws.active.id.map_or(1, |id| id % 9 + 1);
                crate::hyprws::focus(next);
                self.onboard_seen(Seen::Workspace);
            }
        }
        true
    }

    /// Results from the threads, the panel's first appearance and the tour's pause after a hit. True
    /// when something visible changed.
    pub(crate) fn tick_onboard(&mut self) -> bool {
        let mut changed = false;
        while let Ok(msg) = self.onboard.rx.try_recv() {
            changed = true;
            let o = &mut self.onboard;
            match msg {
                Msg::KeySaved(Ok(_)) => {
                    o.key_saved = Some(PAID[o.provider].0.to_string());
                    o.note = Some((i18n::t("ob_key_testing").to_string(), Tone::Muted));
                    onboard::save(&onboard::state_dir(), &o.progress());
                }
                Msg::KeySaved(Err(e)) => {
                    o.key_busy = false;
                    o.note = Some((e, Tone::Bad));
                }
                Msg::KeyTested(r) => {
                    o.key_busy = false;
                    o.key_ok = r.is_ok();
                    o.note = Some(match r {
                        Ok(ms) => (i18n::tf("ob_key_works", ms), Tone::Ok),
                        Err(e) => (i18n::tf("ob_key_failed", e), Tone::Bad),
                    });
                }
                Msg::Applied(Ok(made)) => {
                    o.applying = false;
                    o.ws_applied = true;
                    let rule = made.rule.as_deref().map(|r| i18n::tf("ob_made_rule", r)).unwrap_or_default();
                    o.note = Some(if made.workspaces.is_empty() {
                        (i18n::t("ob_ws_saved").to_string(), Tone::Ok)
                    } else {
                        (format!("{}{rule}", i18n::tf("ob_made", format!("{} · {}", made.workspaces.join(" + "), i18n::tf("ob_tiles", made.tiles)))), Tone::Ok)
                    });
                    for w in made.workspaces {
                        if !o.made.contains(&w) {
                            o.made.push(w);
                        }
                    }
                    onboard::save(&onboard::state_dir(), &o.progress());
                }
                Msg::Applied(Err(e)) => {
                    o.applying = false;
                    log::warn!("[onboard] starter workspaces: {e}");
                    o.note = Some((i18n::tf("ob_make_failed", e), Tone::Bad));
                }
                Msg::Password(r) => {
                    use crate::onboardpw::Outcome;
                    o.pw.busy = false;
                    if matches!(r, Outcome::Done | Outcome::HasOne) {
                        o.pw.has = true;
                        o.pw.set = r == Outcome::Done;
                    }
                    if o.step == Step::Password {
                        let tone = match r {
                            Outcome::Done => Tone::Ok,
                            Outcome::HasOne => Tone::Muted,
                            _ => Tone::Bad,
                        };
                        o.note = Some((i18n::t(password_words(r)).to_string(), tone));
                    }
                }
                Msg::Region(what, Ok(v)) => log::info!("[onboard] {what} applied: {v}"),
                Msg::Region(what, Err(e)) => log::warn!("[onboard] {what}: {e}"),
                Msg::Detected(r) => {
                    o.detecting = false;
                    match r {
                        Ok(zone) if o.step == Step::Zone => {
                            o.query.clear();
                            o.sel = o.zones.iter().position(|z| *z == zone).unwrap_or(o.sel);
                            o.note = Some((i18n::tf("ob_zone_detected", zone.replace('_', " ")), Tone::Ok));
                        }
                        Ok(_) => {}
                        Err(e) => {
                            log::info!("[onboard] zone detect: {e}");
                            if o.step == Step::Zone {
                                o.note = Some((i18n::tf("ob_zone_failed", e), Tone::Bad));
                            }
                        }
                    }
                }
            }
        }
        let o = &mut self.onboard;
        if o.open && !o.shown && o.opened_at.elapsed() >= DELAY {
            o.shown = true;
            changed = true;
        }
        if o.open && o.hit.is_some_and(|h| h.elapsed() >= HIT_HOLD) {
            let (step, paid) = (o.step, o.paid);
            self.onboard_go(onboard::after(step, paid));
            changed = true;
        }
        changed
    }

    /// When setup next changes by itself: its panel's first appearance, the tour's pause after a hit.
    pub(crate) fn onboard_wake(&self) -> Option<Instant> {
        let o = &self.onboard;
        let shown = (o.open && !o.shown).then(|| o.opened_at + DELAY);
        let hit = o.hit.filter(|_| o.open).map(|h| h + HIT_HOLD);
        shown.into_iter().chain(hit).min()
    }

    /// Setup has the keyboard: it is the top segment (no other panel is open) and the input is closed.
    pub(crate) fn onboard_has_keys(&self) -> bool {
        self.onboard.open && self.onboard.shown && !self.desk.typing && matches!(self.island.top(), Some(crate::island::Top::Onboard))
    }

    /// Keys while setup has them. Text steps type into their field; choice steps move with the arrows;
    /// Enter goes on, Esc skips the step, Alt+Left goes back.
    pub(crate) fn onboard_key(&mut self, key: &str, typed: Option<&str>, m: &gpui::Modifiers, cx: &mut Context<Self>) {
        let (ctrl, alt) = (m.control, m.alt);
        let step = self.onboard.step;
        match key {
            "enter" => return self.onboard_next(),
            "escape" => return self.onboard_skip(),
            "left" if alt => return self.onboard_back(),
            _ => {}
        }
        if step == Step::Workspaces {
            return self.onboard_ws_key(key, typed, ctrl);
        }
        if matches!(step, Step::Keyboard | Step::Zone) {
            return match key {
                "up" | "down" => self.region_move(key == "down"),
                "tab" if step == Step::Keyboard => self.toggle_kb_test(),
                "tab" => self.detect_zone(),
                _ => self.region_key(key, typed, m, cx),
            };
        }
        let o = &mut self.onboard;
        let n = match step {
            Step::Lang => 2,
            Step::Theme => Theme::ALL.len(),
            Step::Agent | Step::Brief | Step::Speed => 2,
            Step::Intents => INTENTS.len(),
            _ => 0,
        };
        let moved = match (key, step) {
            ("left", _) if n > 0 => Some(o.sel.saturating_sub(1)),
            ("right", _) if n > 0 => Some((o.sel + 1).min(n - 1)),
            ("up", Step::Intents) => Some(o.sel.saturating_sub(COLS)),
            ("down", Step::Intents) => Some((o.sel + COLS).min(n - 1)),
            _ => None,
        };
        if let Some(i) = moved {
            match step {
                Step::Lang => self.pick_lang(i),
                Step::Theme => self.pick_theme(i),
                _ => self.onboard.sel = i,
            }
            return;
        }
        match step {
            Step::Brief if key == "up" || key == "down" => self.nudge_brief(key == "up"),
            Step::Intents if key == "space" => {
                let i = self.onboard.sel;
                self.toggle_intent(i);
            }
            Step::Key if key == "tab" => o.provider = (o.provider + 1) % PAID.len(),
            Step::Password if o.pw.open() => {
                if key == "tab" {
                    o.pw.on_again = !o.pw.on_again;
                    return;
                }
                // A password is never copied or cut out of its field.
                if (m.control || m.platform) && matches!(key, "c" | "x") {
                    return;
                }
                let field = if o.pw.on_again { &mut o.pw.again } else { &mut o.pw.new };
                field.set_max_chars(Some(128));
                crate::field::key(field, key, typed, m, cx);
                if matches!(o.note, Some((_, Tone::Bad))) {
                    o.note = None;
                }
            }
            Step::Name | Step::Key => {
                let field = if step == Step::Name { &mut o.name } else { &mut o.key };
                field.set_max_chars(Some(if step == Step::Name { 40 } else { 400 }));
                crate::field::key(field, key, typed, m, cx);
                if step == Step::Key {
                    o.key_ok = false;
                    o.note = None;
                }
            }
            _ => {}
        }
    }

    fn body_h(&self) -> f32 {
        match self.onboard.step {
            Step::Lang => 52.0,
            Step::Keyboard => FIELD_H + 8.0 + list_h() + 8.0 + FIELD_H,
            Step::Zone => FIELD_H + 8.0 + list_h() + 8.0 + 36.0,
            Step::Theme => 100.0,
            Step::Speed => 146.0,
            Step::Name => 96.0,
            Step::Password => 96.0,
            Step::Agent => 146.0,
            Step::Key => 132.0,
            Step::Intents => 146.0,
            Step::Workspaces => {
                let n = self.onboard.drafts.len().max(1) as f32;
                // The keys line under the logo grid wraps to three lines in Turkish.
                n * WS_ROW + (n - 1.0) * WS_GAP + 10.0 + LOGO_CELL + 10.0 + 58.0
            }
            Step::Brief => 146.0,
            Step::Tour(_) => 74.0,
            Step::Finish => 72.0,
        }
    }

    /// A region step's field: its text with the caret when typing goes there, else its hint.
    fn region_field(&self, text: &os_ui::keyfield::KeyField, hint: &str, focused: bool, ic: Icon) -> gpui::Div {
        let inner = if text.is_empty() {
            div().flex().items_center().gap(px(6.0)).children(focused.then(caret)).child(sans(14.0, style::faint(), hint.to_string()))
        } else {
            crate::field::view(text, style::sans(), 14.0, style::text(), focused.then(|| caret().into_any_element()))
        };
        div()
            .h(px(FIELD_H))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(px(style::RADIUS))
            .bg(style::key())
            .border_1()
            .border_color(if focused { style::edge_lit() } else { style::edge() })
            .child(icon(ic, 13.0, style::faint()))
            .child(inner)
    }

    /// The keyboard or time zone list: LIST_ROWS rows around the highlighted one.
    fn region_list(&self, cx: &mut Context<Self>) -> gpui::Div {
        let o = &self.onboard;
        let hits = o.region_hits();
        let start = o.sel.saturating_sub(LIST_ROWS / 2).min(hits.len().saturating_sub(LIST_ROWS));
        let list = div().h(px(list_h())).flex().flex_col().gap(px(LIST_GAP));
        if hits.is_empty() {
            return list.child(div().h(px(LIST_ROW)).px(px(12.0)).flex().items_center().child(sans(13.0, style::faint(), i18n::t("ob_none_found"))));
        }
        list.children(hits.iter().enumerate().skip(start).take(LIST_ROWS).map(|(row, &i)| {
            let (code, name) = match o.step {
                Step::Keyboard => o.layouts.get(i).map(|(c, n)| (c.to_uppercase(), n.clone())).unwrap_or_default(),
                _ => {
                    let z = o.zones.get(i).cloned().unwrap_or_default();
                    match z.rsplit_once('/') {
                        Some((area, city)) => (area.replace('_', " ").sentence(), city.replace('_', " ")),
                        None => (String::new(), z),
                    }
                }
            };
            option(row == o.sel)
                .id(("ob-region", row))
                .h(px(LIST_ROW))
                .px(px(12.0))
                .items_center()
                .gap(px(12.0))
                .child(div().w(px(110.0)).flex_none().overflow_hidden().child(mono(10.0, style::muted(), code)))
                .child(sans(13.0, style::text(), name))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.region_click(row);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        }))
    }

    pub(crate) fn onboard_target(&self, vw: f32) -> Option<Target> {
        let o = &self.onboard;
        if !o.open || !o.shown {
            return None;
        }
        let h = PAD * 2.0 + HEAD_H + GAP + TITLE_H + BODY_TOP + self.body_h() + GAP + FOOT_H;
        Some(Target::new((vw - 120.0).min(MAX_W), h, style::RADIUS_PANEL).detached())
    }

    /// A key in the footer; `primary` is the view's one ceramic key.
    fn foot_key(&self, id: &'static str, label: String, cap: Option<&str>, primary: bool, cx: &mut Context<Self>, act: fn(&mut Shell)) -> AnyElement {
        let (fill, edge, ink) = if primary {
            let c = style::ceramic();
            (c.fill, c.edge, style::ceramic_ink())
        } else {
            (style::key(), style::edge(), style::text())
        };
        div()
            .id(id)
            .flex_none()
            .h(px(28.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(style::RADIUS))
            .bg(fill)
            .border_1()
            .border_color(edge)
            .cursor_pointer()
            .child(mono(10.0, ink, label))
            .children(cap.map(|c| mono(10.0, if primary { ink } else { style::faint() }, c.to_string())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    act(this);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// The header: SETUP, one segment per phase, SKIP SETUP.
    fn onboard_head(&self, cx: &mut Context<Self>) -> gpui::Div {
        let phase = self.onboard.step.phase();
        let segs = div().flex().items_center().gap(px(3.0)).children((0..PHASES).map(|p| {
            let c = if p == phase { style::segment_current() } else if p < phase { style::segment_past() } else { style::segment_future() };
            div().w(px(if p == phase { 18.0 } else { 6.0 })).h(px(3.0)).bg(c)
        }));
        let skip = div()
            .id("ob-skip-all")
            .flex_none()
            .cursor_pointer()
            .child(mono(10.0, style::faint(), i18n::t("ob_skip_all").sentence()))
            .hover(|s| s.opacity(0.7))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.finish_onboarding(true);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        div()
            .h(px(HEAD_H))
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(icon(Icon::Sparkles, 13.0, style::agent()))
            .child(mono(10.0, style::muted(), i18n::t("ob_setup").sentence()))
            .child(segs)
            .child(div().flex_1())
            .child(skip)
    }

    /// The step's title and line.
    fn onboard_title(&self) -> (String, String) {
        let o = &self.onboard;
        let t = |k: &'static str| i18n::t(k).to_string();
        match o.step {
            Step::Lang => (t("ob_lang_title"), t("ob_lang_text")),
            Step::Keyboard => (t("ob_kb_title"), t("ob_kb_text")),
            Step::Zone => (t("ob_zone_title"), t("ob_zone_text")),
            Step::Theme => (t("ob_theme_title"), t("ob_theme_text")),
            Step::Speed => (t("ob_speed_title"), t("ob_speed_text")),
            Step::Name => (t("ob_name_title"), t("ob_name_text")),
            Step::Password => (t("ob_pw_title"), t("ob_pw_text")),
            Step::Agent => (t("ob_agent_title"), t("ob_agent_text")),
            Step::Key => (t("ob_key_title"), t("ob_key_text")),
            Step::Intents => (t("ob_intents_title"), t("ob_intents_text")),
            Step::Workspaces => (t("ob_ws_title"), t("ob_ws_text")),
            Step::Brief => (t("ob_brief_title"), t("ob_brief_text")),
            Step::Tour(i) => (t(TOUR[i].title), t(TOUR[i].text)),
            Step::Finish => match &o.name_saved {
                Some(n) => (i18n::tf("ob_finish_title_name", n), t("ob_finish_text")),
                None => (t("ob_finish_title"), t("ob_finish_text")),
            },
        }
    }

    /// The step's controls.
    fn onboard_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let o = &self.onboard;
        match o.step {
            Step::Lang => div()
                .flex()
                .gap(px(10.0))
                .children([("EN", "English"), ("TR", "Türkçe")].into_iter().enumerate().map(|(i, (code, name))| {
                    option(o.sel == i)
                        .id(("ob-lang", i))
                        .w(px(180.0))
                        .h(px(52.0))
                        .px(px(14.0))
                        .items_center()
                        .gap(px(12.0))
                        .child(mono(10.0, style::muted(), code))
                        .child(sans(16.0, style::text(), name))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.pick_lang(i);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                }))
                .into_any_element(),
            Step::Keyboard => div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(self.region_field(&o.query, i18n::t("ob_kb_search"), !o.kb_testing, Icon::Search))
                .child(self.region_list(cx))
                .child(self.region_field(&o.kb_test, i18n::t("ob_kb_test"), o.kb_testing, Icon::Keyboard))
                .into_any_element(),
            Step::Zone => {
                let detect = div()
                    .id("ob-detect")
                    .flex_none()
                    .h(px(28.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(style::RADIUS))
                    .bg(style::key())
                    .border_1()
                    .border_color(style::edge())
                    .cursor_pointer()
                    .child(mono(10.0, style::text(), i18n::t("ob_zone_detect").sentence()))
                    .child(mono(10.0, style::faint(), "TAB"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.detect_zone();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    );
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(self.region_field(&o.query, i18n::t("ob_zone_search"), true, Icon::Search))
                    .child(self.region_list(cx))
                    .child(div().h(px(36.0)).flex().items_start().gap(px(12.0)).child(detect).child(self.note_line("").flex_1().min_w(px(0.0))))
                    .into_any_element()
            }
            Step::Theme => div()
                .flex()
                .gap(px(10.0))
                .children(Theme::ALL.into_iter().enumerate().map(|(i, theme)| {
                    let tk = style::tokens_of(theme);
                    let c = gpui::rgb;
                    // A miniature of the theme: its desk, a panel with ink lines, the action and agent roles.
                    let mini = div()
                        .w_full()
                        .h(px(58.0))
                        .rounded(px(4.0))
                        .bg(c(tk.desk))
                        .border_1()
                        .border_color(c(tk.seam))
                        .p(px(8.0))
                        .flex()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_1()
                                .rounded(px(3.0))
                                .bg(c(tk.panel))
                                .border_1()
                                .border_color(c(tk.seam))
                                .p(px(6.0))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(div().w(px(42.0)).h(px(4.0)).bg(c(tk.ink)))
                                .child(div().w(px(28.0)).h(px(3.0)).bg(c(tk.ink3))),
                        )
                        .child(div().flex().flex_col().gap(px(5.0)).child(div().size(px(10.0)).rounded_full().bg(c(tk.action))).child(div().size(px(10.0)).rounded_full().bg(c(tk.agent))));
                    option(o.sel == i)
                        .id(("ob-theme", i))
                        .flex_1()
                        .h(px(100.0))
                        .p(px(8.0))
                        .flex_col()
                        .gap(px(8.0))
                        .child(mini)
                        .child(mono(10.0, style::text(), theme.key().sentence()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.pick_theme(i);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                }))
                .into_any_element(),
            Step::Speed => {
                let card = |i: usize, tag: &'static str, title: &'static str, text: &'static str| {
                    option(o.sel == i)
                        .id(("ob-speed", i))
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(116.0))
                        .p(px(14.0))
                        .flex_col()
                        .gap(px(6.0))
                        .child(mono(10.0, style::muted(), i18n::t(tag).sentence()))
                        .child(sans(15.0, style::text(), i18n::t(title)).font_weight(FontWeight::MEDIUM))
                        .child(sans(12.0, style::muted(), i18n::t(text)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.onboard.sel = i;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                };
                // Turbo was preselected because the machine looked slow (not chosen before).
                let guessed = onboard::chosen_performance().is_none() && !os_ui::perf::slow_reasons(&os_ui::perf::Machine::read()).is_empty();
                let note = if !guessed { i18n::t("ob_speed_later").to_string() } else { i18n::t("ob_speed_slow").to_string() };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .gap(px(10.0))
                            .child(card(0, "ob_balanced_tag", "ob_balanced_title", "ob_balanced_text"))
                            .child(card(1, "ob_turbo_tag", "ob_turbo_title", "ob_turbo_text")),
                    )
                    .child(div().flex().items_center().gap(px(8.0)).child(icon(Icon::Info, 13.0, style::faint())).child(sans(12.0, style::muted(), note).flex_1().min_w(px(0.0))))
                    .into_any_element()
            }
            Step::Name => {
                let field = if o.name.is_empty() {
                    div().flex().items_center().gap(px(6.0)).child(caret()).child(sans(20.0, style::faint(), i18n::t("ob_name_hint")))
                } else {
                    crate::field::view(&o.name, style::sans(), 20.0, style::text(), Some(caret().into_any_element()))
                };
                let consent = match &o.note {
                    Some((n, _)) => n.clone(),
                    None => i18n::t("ob_name_consent").to_string(),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(div().h(px(48.0)).px(px(14.0)).flex().items_center().rounded(px(style::RADIUS)).bg(style::key()).border_1().border_color(style::edge_lit()).child(field))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(8.0))
                            .child(icon(Icon::Database, 13.0, style::faint()))
                            .child(sans(12.0, style::muted(), consent).flex_1().min_w(px(0.0))),
                    )
                    .into_any_element()
            }
            Step::Password if o.pw.has => {
                let line = |ic: Icon, key: &'static str| div().flex().items_center().gap(px(10.0)).child(icon(ic, 13.0, style::muted())).child(sans(13.0, style::text(), i18n::t(key)));
                div().flex().flex_col().gap(px(8.0)).child(line(Icon::Lock, "ob_pw_lock")).child(self.note_line(i18n::t("ob_pw_has"))).into_any_element()
            }
            Step::Password => {
                // Two masked fields side by side: dots for what was typed, the caret in the one typing.
                let pw = &o.pw;
                let field = |again: bool| {
                    let f = if again { &pw.again } else { &pw.new };
                    let on = pw.on_again == again && !pw.busy;
                    let n = f.text().chars().count();
                    let inner = div().flex().items_center().gap(px(6.0)).min_w(px(0.0)).overflow_hidden();
                    let inner = if n == 0 {
                        inner.when(on, |d| d.child(caret())).child(sans(14.0, style::faint(), i18n::t(if again { "ob_pw_again_hint" } else { "ob_pw_new_hint" })))
                    } else {
                        inner.child(mono(14.0, style::text(), "•".repeat(n.min(40)))).when(on, |d| d.child(caret()))
                    };
                    div()
                        .id(("ob-pw", again as usize))
                        .flex_1()
                        .min_w(px(0.0))
                        .h(px(46.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .rounded(px(style::RADIUS))
                        .bg(style::key())
                        .border_1()
                        .border_color(if on { style::edge_lit() } else { style::edge() })
                        .cursor_text()
                        .child(inner)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.onboard.pw.on_again = again;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(div().flex().gap(px(10.0)).child(field(false)).child(field(true)))
                    .child(self.note_line(i18n::t("ob_pw_none")))
                    .into_any_element()
            }
            Step::Agent => {
                let card = |i: usize, tag: &'static str, title: &'static str, text: &'static str| {
                    option(o.sel == i)
                        .id(("ob-agent", i))
                        .flex_1().min_w(px(0.0))
                        .h(px(116.0))
                        .p(px(14.0))
                        .flex_col()
                        .gap(px(6.0))
                        .child(mono(10.0, if i == 0 { style::agent_text() } else { style::muted() }, i18n::t(tag).sentence()))
                        .child(sans(15.0, style::text(), i18n::t(title)).font_weight(FontWeight::MEDIUM))
                        .child(sans(12.0, style::muted(), i18n::t(text)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.onboard.sel = i;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                };
                // Either choice needs the network (a laptop's Wi-Fi is not joined yet on a first boot).
                let (ic, line) = if onboard::online() { (Icon::Info, "ob_background_free") } else { (Icon::Wifi, "ob_offline") };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(div().flex().gap(px(10.0)).child(card(0, "ob_free_tag", "ob_free_title", "ob_free_text")).child(card(1, "ob_paid_tag", "ob_paid_title", "ob_paid_text")))
                    .child(div().flex().items_center().gap(px(8.0)).child(icon(ic, 13.0, style::faint())).child(sans(12.0, style::muted(), i18n::t(line)).flex_1().min_w(px(0.0))))
                    .into_any_element()
            }
            Step::Key => {
                let chips = div().flex().gap(px(6.0)).children(PAID.iter().enumerate().map(|(i, (_, name))| {
                    option(o.provider == i)
                        .id(("ob-provider", i))
                        .h(px(28.0))
                        .px(px(10.0))
                        .items_center()
                        .child(mono(10.0, style::text(), *name))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.onboard.provider = i;
                                this.onboard.key_ok = false;
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                }));
                // The key is never drawn: dots for what was pasted, and how long it is.
                let n = o.key.text().chars().count();
                let field = if n == 0 {
                    div().flex().items_center().gap(px(6.0)).child(caret()).child(sans(14.0, style::faint(), i18n::t("ob_key_hint")))
                } else {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(mono(14.0, style::text(), "•".repeat(n.min(28))))
                        .child(caret())
                        .child(div().flex_1())
                        .child(mono(10.0, style::faint(), i18n::tf("ob_key_len", n)))
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(chips)
                    .child(div().h(px(46.0)).px(px(14.0)).flex().items_center().rounded(px(style::RADIUS)).bg(style::key()).border_1().border_color(style::edge_lit()).child(field))
                    .child(self.note_line(i18n::t("ob_key_where")))
                    .into_any_element()
            }
            Step::Intents => {
                let rows = INTENTS.chunks(COLS).enumerate().map(|(r, row)| {
                    div().flex().gap(px(8.0)).children(row.iter().enumerate().map(|(c, it)| {
                        let i = r * COLS + c;
                        let order = o.picked.iter().position(|p| *p == i);
                        let plate = os_ui::style::Plate::parse(it.hue);
                        let (fill, ink) = match (order, plate) {
                            (Some(_), Some(p)) => (p.fill(), p.ink()),
                            _ => (style::key(), style::text()),
                        };
                        let cursor = o.sel == i;
                        div()
                            .id(("ob-intent", i))
                            .flex_1()
                            .h(px(40.0))
                            .px(px(12.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .rounded(px(style::RADIUS))
                            .bg(fill)
                            .border_1()
                            .border_color(if cursor { style::text() } else { style::edge() })
                            .cursor_pointer()
                            .child(icon(it.icon, 14.0, ink))
                            .child(sans(13.0, ink, it.label(i18n::lang() == Lang::Tr)).flex_1())
                            .children(order.map(|k| mono(10.0, ink, (k + 1).to_string())))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.toggle_intent(i);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                    }))
                });
                let preview = match o.picked.first() {
                    _ if o.note.is_some() => self.note_line(""),
                    None => self.note_line(i18n::t("ob_intents_none")),
                    Some(_) => {
                        let tr = i18n::lang() == Lang::Tr;
                        let parts: Vec<String> = o
                            .picked
                            .iter()
                            .filter_map(|i| INTENTS.get(*i))
                            .map(|it| format!("{}: {}", it.label(tr), it.tiles.iter().map(|t| if tr { t.title.1 } else { t.title.0 }).collect::<Vec<_>>().join(", ")))
                            .collect();
                        self.note_line(&parts.join("  ·  "))
                    }
                };
                div().flex().flex_col().gap(px(8.0)).children(rows).child(div().h(px(4.0))).child(preview).into_any_element()
            }
            Step::Workspaces => self.ws_body(cx),
            Step::Brief => {
                let time = format!("{:02}:{:02}", o.brief_at / 60, o.brief_at % 60);
                let nudge = |id: &'static str, glyph: Icon, later: bool| {
                    div()
                        .id(id)
                        .size(px(26.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(style::RADIUS_KEY))
                        .bg(style::key())
                        .border_1()
                        .border_color(style::edge())
                        .cursor_pointer()
                        .child(icon(glyph, 12.0, style::text()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.nudge_brief(later);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                };
                let yes = option(o.sel == 0)
                    .id(("ob-brief", 0usize))
                    .flex_1()
                    .min_w(px(0.0))
                    .h(px(116.0))
                    .p(px(14.0))
                    .flex_col()
                    .gap(px(6.0))
                    .child(mono(10.0, style::agent_text(), i18n::t("ob_brief_yes").sentence()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(sans(15.0, style::text(), i18n::t("ob_brief_weekdays")).font_weight(FontWeight::MEDIUM))
                            .child(div().flex_1())
                            .child(nudge("ob-brief-earlier", Icon::Minus, false))
                            .child(mono(20.0, style::text(), time))
                            .child(nudge("ob-brief-later", Icon::Plus, true)),
                    )
                    .child(sans(12.0, style::muted(), i18n::t("ob_brief_what")))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.onboard.sel = 0;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    );
                let no = option(o.sel == 1)
                    .id(("ob-brief", 1usize))
                    .w(px(190.0))
                    .h(px(116.0))
                    .p(px(14.0))
                    .flex_col()
                    .gap(px(6.0))
                    .child(mono(10.0, style::muted(), i18n::t("ob_brief_no").sentence()))
                    .child(sans(15.0, style::text(), i18n::t("ob_brief_no_title")).font_weight(FontWeight::MEDIUM))
                    .child(sans(12.0, style::muted(), i18n::t("ob_brief_later")))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.onboard.sel = 1;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    );
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(div().flex().gap(px(10.0)).child(yes).child(no))
                    .child(div().flex().items_center().gap(px(8.0)).child(icon(Icon::Info, 13.0, style::faint())).child(sans(12.0, style::muted(), i18n::t("ob_brief_note")).flex_1().min_w(px(0.0))))
                    .into_any_element()
            }
            Step::Tour(i) => {
                let k = &TOUR[i];
                let hit = o.hit.is_some();
                let caps = div().flex().items_center().gap(px(8.0)).children(k.caps.iter().enumerate().flat_map(|(j, c)| {
                    let plus = (j > 0).then(|| mono(12.0, style::faint(), "+").into_any_element());
                    let cap = div()
                        .h(px(44.0))
                        .min_w(px(48.0))
                        .px(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(style::RADIUS_KEY))
                        .bg(style::key())
                        .border_1()
                        .border_color(if hit { style::ok() } else { style::edge_lit() })
                        .child(mono(12.0, style::text(), *c))
                        .into_any_element();
                    plus.into_iter().chain([cap])
                }));
                let state = if hit {
                    div().flex().items_center().gap(px(6.0)).child(icon(Icon::Check, 14.0, style::ok())).child(mono(10.0, style::ok(), i18n::t("ob_t_done").sentence()))
                } else {
                    div().flex().items_center().gap(px(6.0)).child(mono(10.0, style::faint(), i18n::t("ob_t_press").sentence()))
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(div().flex().items_center().gap(px(18.0)).child(caps).child(div().flex_1()).child(mono(10.0, style::faint(), format!("{} / {}", i + 1, TOUR.len()))))
                    .child(state)
                    .into_any_element()
            }
            Step::Finish => {
                let mut lines = Vec::new();
                if !o.made.is_empty() {
                    lines.push((Icon::Grid, i18n::tf("ob_finish_made", o.made.join(" + "))));
                }
                if o.brief_made {
                    lines.push((Icon::Clock, i18n::tf("ob_finish_brief", format!("{:02}:{:02}", o.brief_at / 60, o.brief_at % 60))));
                }
                lines.push((Icon::Sparkles, i18n::t("ob_finish_orb").to_string()));
                lines.push((Icon::Settings, i18n::t("ob_finish_again").to_string()));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(lines.into_iter().map(|(ic, text)| div().flex().items_center().gap(px(10.0)).child(icon(ic, 13.0, style::muted())).child(sans(13.0, style::text(), text))))
                    .into_any_element()
            }
        }
    }

    /// The workspaces step: a row per workspace (its logo, its name being typed, its hue, remove), the
    /// logo grid for the selected row, and the keys line with ADD. Flat keys like the other steps.
    fn ws_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let o = &self.onboard;
        let rows = o.drafts.iter().enumerate().map(|(i, d)| {
            let sel = o.sel == i;
            let plate = d.hue.as_deref().and_then(os_ui::style::Plate::parse);
            let (logo_bg, logo_ink) = match plate {
                Some(p) => (p.fill(), p.ink()),
                None => (style::key_hover(), style::text()),
            };
            let name = if d.label.is_empty() && sel {
                div().flex().items_center().gap(px(6.0)).child(caret().h(px(16.0))).child(sans(13.0, style::faint(), i18n::t("ob_ws_name_hint")))
            } else {
                div().flex().items_center().gap(px(1.0)).child(sans(13.0, style::text(), d.label.clone())).children(sel.then(|| caret().h(px(16.0))))
            };
            let hue_key = div()
                .id(("ob-ws-hue", i))
                .flex_none()
                .size(px(22.0))
                .rounded(px(style::RADIUS_KEY))
                .bg(plate.map_or(style::key(), |p| p.fill()))
                .border_1()
                .border_color(style::edge())
                .cursor_pointer()
                .tooltip(tip(i18n::t("ob_ws_hue").sentence()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.onboard.sel = i;
                        this.onboard_ws_key("tab", None, false);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
            // Tiles or apps: the key shows the row's type and switches it (Ctrl+T on the selected row).
            let kind = d.kind;
            let type_key = div()
                .id(("ob-ws-type", i))
                .flex_none()
                .h(px(22.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .rounded(px(style::RADIUS_KEY))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .tooltip(tip(i18n::tf("ob_ws_type", kind.name()).sentence()))
                .child(icon(kind.icon(), 12.0, style::text()))
                .child(mono(10.0, style::muted(), kind.tag()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.onboard.sel = i;
                        this.ws_edit(|o| {
                            if let Some(d) = o.drafts.get_mut(i) {
                                d.toggle_kind();
                            }
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
            let remove = (d.origin != Origin::Home).then(|| {
                div()
                    .id(("ob-ws-remove", i))
                    .flex_none()
                    .size(px(22.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(style::RADIUS_KEY))
                    .cursor_pointer()
                    .hover(|s| s.bg(style::key_hover()))
                    .tooltip(tip(i18n::t("ob_ws_remove").sentence()))
                    .child(icon(Icon::Close, 12.0, style::muted()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.ws_remove(i);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
            });
            div()
                .id(("ob-ws", i))
                .h(px(WS_ROW))
                .pl(px(6.0))
                .pr(px(6.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .rounded(px(style::RADIUS))
                .bg(style::key())
                .border_1()
                .border_color(if sel { style::text() } else { style::edge() })
                .cursor_pointer()
                .child(div().flex_none().size(px(24.0)).flex().items_center().justify_center().rounded(px(style::RADIUS_KEY)).bg(logo_bg).child(pick_el(&d.logo, logo_ink)))
                .child(name.flex_1().min_w(px(0.0)))
                .children((d.origin == Origin::Home).then(|| mono(10.0, style::faint(), i18n::t("ob_ws_home_tag").sentence())))
                .child(type_key)
                .child(hue_key)
                .children(remove)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.onboard.sel = i;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        });
        let current = o.drafts.get(o.sel).map(|d| d.logo.clone()).unwrap_or_default();
        let grid = div().flex().gap(px(4.0)).children(os_wsfiles::logo::LOGOS.iter().enumerate().map(|(k, l)| {
            let on = *l == current;
            let name = *l;
            div()
                .id(("ob-ws-logo", k))
                .flex_none()
                .size(px(LOGO_CELL))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(style::RADIUS_KEY))
                .bg(if on { style::key_hover() } else { style::key() })
                .border_1()
                .border_color(if on { style::text() } else { style::edge() })
                .cursor_pointer()
                .tooltip(tip(crate::wsmenu::logo_name(name).sentence()))
                .child(pick_el(name, if on { style::text() } else { style::muted() }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.ws_edit(|o| {
                            let sel = o.sel;
                            if let Some(d) = o.drafts.get_mut(sel) {
                                d.logo = name.to_string();
                            }
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        }));
        let add = (o.drafts.len() < starter::MAX_ROWS && !o.applying).then(|| {
            div()
                .id("ob-ws-add")
                .flex_none()
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded(px(style::RADIUS_KEY))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .cursor_pointer()
                .tooltip(tip(format!("{}  CTRL N", i18n::t("ob_ws_add").sentence())))
                .child(icon(Icon::Plus, 12.0, style::text()))
                .child(mono(10.0, style::text(), i18n::t("ob_ws_add").sentence()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.ws_add();
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        });
        div()
            .flex()
            .flex_col()
            .child(div().flex().flex_col().gap(px(WS_GAP)).children(rows))
            .child(div().h(px(10.0)))
            .child(grid)
            .child(div().h(px(10.0)))
            .child(div().flex().items_start().gap(px(10.0)).child(self.note_line(i18n::t("ob_ws_keys")).flex_1().min_w(px(0.0))).children(add))
            .into_any_element()
    }

    /// The note of the step (what is under way or happened), else `idle`.
    fn note_line(&self, idle: &str) -> gpui::Div {
        let (text, tone) = match &self.onboard.note {
            Some((n, t)) => (n.clone(), *t),
            None => (idle.to_string(), Tone::Muted),
        };
        let color = match tone {
            Tone::Muted => style::muted(),
            Tone::Ok => style::ok(),
            Tone::Bad => style::red(),
        };
        // Two lines at most: a provider error or the made line wraps, never into the footer.
        div().min_h(px(36.0)).child(sans(12.0, color, text))
    }

    /// The footer: BACK on the left; SKIP (Esc) and the step's primary key on the right.
    fn onboard_foot(&self, cx: &mut Context<Self>) -> gpui::Div {
        let o = &self.onboard;
        let busy = o.key_busy || o.applying;
        let back = onboard::before(o.step, o.paid).map(|_| self.foot_key("ob-back", i18n::t("ob_back").sentence(), Some("ALT ←"), false, cx, Shell::onboard_back));
        let primary = match o.step {
            Step::Name if !o.name.text().trim().is_empty() => Some("ob_save"),
            Step::Password if o.pw.busy => None,
            Step::Password if !o.pw.has => Some("ob_pw_set"),
            Step::Key if o.key_ok => Some("ob_continue"),
            Step::Key if !o.key.text().trim().is_empty() && !busy => Some("ob_test"),
            Step::Key => None,
            Step::Workspaces if busy => None,
            Step::Workspaces if !o.ws_applied && o.drafts.len() > 1 => Some("ob_make"),
            Step::Tour(_) => None,
            Step::Finish => Some("ob_done"),
            _ => Some("ob_continue"),
        };
        let skip_label = match o.step {
            Step::Name => "ob_dont_save",
            Step::Tour(_) => "ob_skip_key",
            _ => "ob_skip",
        };
        let skip = (o.step != Step::Finish && !busy).then(|| self.foot_key("ob-skip", i18n::t(skip_label).sentence(), Some("ESC"), false, cx, Shell::onboard_skip));
        let next = primary.map(|k| self.foot_key("ob-next", i18n::t(k).sentence(), Some("↵"), true, cx, Shell::onboard_next));
        div().h(px(FOOT_H)).flex().items_center().gap(px(8.0)).children(back).child(div().flex_1()).children(skip).children(next)
    }

    pub(crate) fn render_onboard(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (title, line) = self.onboard_title();
        let title = div()
            .h(px(TITLE_H))
            .flex()
            .flex_col()
            .justify_end()
            .gap(px(6.0))
            .child(sans(style::size::TITLE, style::text(), title).font_weight(FontWeight::MEDIUM))
            .child(sans(13.0, style::muted(), line));
        div()
            .size_full()
            .p(px(PAD))
            .flex()
            .flex_col()
            .child(self.onboard_head(cx))
            .child(div().h(px(GAP)))
            .child(title)
            .child(div().h(px(BODY_TOP + self.body_h())).pt(px(BODY_TOP)).child(self.onboard_body(cx)))
            .child(div().h(px(GAP)))
            .child(self.onboard_foot(cx))
            .into_any_element()
    }
}

