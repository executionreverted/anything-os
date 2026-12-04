//! First-run setup, shown once in the Island: language, theme, the performance mode (balanced or
//! turbo, preselected from how slow the machine looks, os_ui perf.rs), the name to call the user, the agent's
//! provider, what the user does (intent workspaces with a starter desktop, starter.rs), the workspaces
//! themselves (Home and the picked ones: names, logos, hues; added or removed), whether a
//! morning brief should run on weekdays and when (a scheduled job, os-rules job.rs), a five-key tour
//! and the orb's first greeting. Every step can be skipped (Esc), the whole setup too; it is resumable:
//! the step reached is kept in ~/.local/state/os/onboarding.json and the marker
//! ~/.local/state/os/onboarded says it is done. `/onboarding` (Settings > About "Run setup again",
//! `os-ctl onboarding`) runs it again.
//!
//! This file holds the model: the steps and their order, the tour's keys and what counts as pressing
//! them, the progress and marker files. onboardui.rs draws it and handles its keys and work.
use os_ui::perf::{Machine, Performance};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Step {
    Lang,
    Theme,
    /// Balanced or Turbo (os_ui perf.rs).
    Speed,
    Name,
    /// Optional: a password for the account (locks the screen; onboardpw.rs).
    Password,
    /// Free models or the user's own key.
    Agent,
    /// Pasting and testing a key (only after choosing one's own key).
    Key,
    Intents,
    /// Home and the picked workspaces: their names, logos and hues, more added or some removed.
    Workspaces,
    /// The morning brief: yes at a time, or no.
    Brief,
    /// One of the tour's keys (an index into TOUR).
    Tour(usize),
    Finish,
}

/// The phases the header counts (welcome, agent, intents, tour, finish).
pub(crate) const PHASES: usize = 5;

impl Step {
    pub fn id(self) -> String {
        match self {
            Step::Lang => "lang".into(),
            Step::Theme => "theme".into(),
            Step::Speed => "speed".into(),
            Step::Name => "name".into(),
            Step::Password => "password".into(),
            Step::Agent => "agent".into(),
            Step::Key => "key".into(),
            Step::Intents => "intents".into(),
            Step::Workspaces => "workspaces".into(),
            Step::Brief => "brief".into(),
            Step::Tour(i) => format!("tour-{i}"),
            Step::Finish => "finish".into(),
        }
    }

    pub fn parse(s: &str) -> Option<Step> {
        Some(match s {
            "lang" => Step::Lang,
            "theme" => Step::Theme,
            "speed" => Step::Speed,
            "name" => Step::Name,
            "password" => Step::Password,
            "agent" => Step::Agent,
            "key" => Step::Key,
            "intents" => Step::Intents,
            "workspaces" => Step::Workspaces,
            "brief" => Step::Brief,
            "finish" => Step::Finish,
            _ => Step::Tour(s.strip_prefix("tour-")?.parse().ok().filter(|i| *i < TOUR.len())?),
        })
    }

    pub fn phase(self) -> usize {
        match self {
            Step::Lang | Step::Theme | Step::Speed | Step::Name | Step::Password => 0,
            Step::Agent | Step::Key => 1,
            Step::Intents | Step::Workspaces | Step::Brief => 2,
            Step::Tour(_) => 3,
            Step::Finish => 4,
        }
    }
}

/// The step after `s`; None once setup is over. `paid`: the user chose their own key.
pub(crate) fn after(s: Step, paid: bool) -> Option<Step> {
    Some(match s {
        Step::Lang => Step::Theme,
        Step::Theme => Step::Speed,
        Step::Speed => Step::Name,
        Step::Name => Step::Password,
        Step::Password => Step::Agent,
        Step::Agent if paid => Step::Key,
        Step::Agent | Step::Key => Step::Intents,
        Step::Intents => Step::Workspaces,
        Step::Workspaces => Step::Brief,
        Step::Brief => Step::Tour(0),
        Step::Tour(i) if i + 1 < TOUR.len() => Step::Tour(i + 1),
        Step::Tour(_) => Step::Finish,
        Step::Finish => return None,
    })
}

/// The step before `s` (None: the first).
pub(crate) fn before(s: Step, paid: bool) -> Option<Step> {
    Some(match s {
        Step::Lang => return None,
        Step::Theme => Step::Lang,
        Step::Speed => Step::Theme,
        Step::Name => Step::Speed,
        Step::Password => Step::Name,
        Step::Agent => Step::Password,
        Step::Key => Step::Agent,
        Step::Intents if paid => Step::Key,
        Step::Intents => Step::Agent,
        Step::Workspaces => Step::Intents,
        Step::Brief => Step::Workspaces,
        Step::Tour(0) => Step::Brief,
        Step::Tour(i) => Step::Tour(i - 1),
        Step::Finish => Step::Tour(TOUR.len() - 1),
    })
}

/// What the user did that the tour waits for. The compositor takes the real keys (Hyprland binds run
/// os-ctl, which writes the shell's inbox), so most are seen as the command they send; a workspace
/// switch is seen as the switch. On a surface without a compositor's binds (the dev window, a test
/// cage) the shell sees the key itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Seen {
    Launcher,
    Ask,
    Overview,
    Workspace,
    Conversations,
}

pub(crate) struct TourKey {
    pub seen: Seen,
    /// The keycaps shown, in the order they are pressed.
    pub caps: &'static [&'static str],
    /// i18n keys of its title and its line.
    pub title: &'static str,
    pub text: &'static str,
}

pub(crate) const TOUR: [TourKey; 5] = [
    TourKey { seen: Seen::Launcher, caps: &["SUPER", "SPACE"], title: "ob_t_launcher", text: "ob_t_launcher_text" },
    TourKey { seen: Seen::Ask, caps: &["SUPER", "A"], title: "ob_t_ask", text: "ob_t_ask_text" },
    TourKey { seen: Seen::Overview, caps: &["SUPER", "`"], title: "ob_t_overview", text: "ob_t_overview_text" },
    TourKey { seen: Seen::Workspace, caps: &["SUPER", "TAB"], title: "ob_t_workspaces", text: "ob_t_workspaces_text" },
    TourKey { seen: Seen::Conversations, caps: &["SUPER", "SHIFT", "A"], title: "ob_t_sessions", text: "ob_t_sessions_text" },
];

/// A key the shell's own surface got (no compositor bind took it): which tour key it is.
pub(crate) fn seen_key(key: &str, super_key: bool, shift: bool) -> Option<Seen> {
    if !super_key {
        return None;
    }
    Some(match (key, shift) {
        ("space", false) => Seen::Launcher,
        ("a", false) => Seen::Ask,
        ("a", true) => Seen::Conversations,
        ("`" | "grave", _) => Seen::Overview,
        ("tab", false) => Seen::Workspace,
        _ => return None,
    })
}

/// An inbox command (what the compositor's bind sent): which tour key it answers.
pub(crate) fn seen_command(cmd: &str) -> Option<Seen> {
    Some(match cmd {
        "/launcher" => Seen::Launcher,
        // os-ctl ask attaches a selection or a region, or opens the input when the region pick is cancelled.
        "/prompt" => Seen::Ask,
        _ if cmd.starts_with("/attach ") => Seen::Ask,
        "/overview" => Seen::Overview,
        "/sessions" => Seen::Conversations,
        _ => return None,
    })
}

/// Whether `seen` is what step `s` waits for.
pub(crate) fn answers(s: Step, seen: Seen) -> bool {
    matches!(s, Step::Tour(i) if TOUR.get(i).is_some_and(|k| k.seen == seen))
}

/// How far setup got (kept so an interrupted setup resumes there).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Progress {
    pub step: Step,
    pub paid: bool,
    /// The workspaces setup made (so a resumed setup does not make them twice).
    pub made: Vec<String>,
    /// The provider whose key was saved (its id; the key itself is never kept here).
    pub key: Option<String>,
}

impl Progress {
    pub fn new() -> Self {
        Self { step: Step::Lang, paid: false, made: Vec::new(), key: None }
    }

    fn to_json(&self) -> Value {
        json!({ "step": self.step.id(), "paid": self.paid, "made": self.made, "key": self.key })
    }

    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            step: Step::parse(v["step"].as_str()?)?,
            paid: v["paid"].as_bool().unwrap_or(false),
            made: v["made"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            key: v["key"].as_str().map(str::to_string),
        })
    }
}

/// ~/.local/state/os: the marker and the progress file.
pub(crate) fn state_dir() -> PathBuf {
    crate::home_dir().join(".local/state/os")
}

fn marker(dir: &Path) -> PathBuf {
    dir.join("onboarded")
}

fn progress_file(dir: &Path) -> PathBuf {
    dir.join("onboarding.json")
}

/// What to do at start.
#[derive(Debug, PartialEq)]
pub(crate) enum Start {
    /// Setup is done (or this system was in use before setup existed).
    No,
    Fresh,
    Resume(Progress),
}

/// Whether this home was in use before (setup existed or not): the agent's session file or its list of
/// sessions, Settings' file, the user's provider list, a saved memory or an artifact. None of these
/// exists on a fresh system before setup opens (`/new` removes only the session file, never the list).
pub(crate) fn used_before(home: &Path) -> bool {
    let file = |rel: &str| std::fs::metadata(home.join(rel)).is_ok_and(|m| m.is_file() && m.len() > 0);
    let filled = |rel: &str| std::fs::read_dir(home.join(rel)).is_ok_and(|mut d| d.next().is_some());
    [".local/state/os-shell/session", ".local/state/os-shell/sessions", ".config/os/settings.json", ".config/os/providers.json"].into_iter().any(file)
        || [".local/share/os/memory", "artifacts"].into_iter().any(filled)
}

/// Decides at start: a marker means done; a progress file resumes; a system the shell already ran on
/// (`used_before`) gets the marker without setup, so an update never greets a long-time user with a
/// first-run setup.
pub(crate) fn start(dir: &Path, used_before: bool) -> Start {
    if marker(dir).exists() {
        return Start::No;
    }
    let saved = std::fs::read_to_string(progress_file(dir)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    if let Some(p) = saved.as_ref().and_then(Progress::from_json) {
        return Start::Resume(p);
    }
    if used_before {
        mark_done(dir);
        return Start::No;
    }
    Start::Fresh
}

/// Keeps the progress (after every step).
pub(crate) fn save(dir: &Path, p: &Progress) {
    let _ = std::fs::create_dir_all(dir);
    let tmp = progress_file(dir).with_extension("json.tmp");
    if std::fs::write(&tmp, p.to_json().to_string()).and_then(|_| std::fs::rename(&tmp, progress_file(dir))).is_err() {
        log::warn!("[onboard] could not save the progress");
    }
}

/// Setup is over (finished or skipped): the marker, and no progress to resume.
pub(crate) fn mark_done(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(marker(dir), format!("{}\n", chrono::Local::now().to_rfc3339()));
    let _ = std::fs::remove_file(progress_file(dir));
}

/// The option the performance step starts on: what the user chose before (setup run again), else the
/// guess from the machine. Only this step writes the setting; nothing changes it behind the user's back.
pub(crate) fn speed_default(chosen: Option<Performance>, machine: &Machine) -> Performance {
    chosen.unwrap_or_else(|| os_ui::perf::suggest(machine))
}

/// The performance mode settings.json holds, if the user ever chose one.
pub(crate) fn chosen_performance() -> Option<Performance> {
    let path = crate::home_dir().join(".config/os/settings.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    Performance::parse(v.get(os_ui::perf::KEY)?.as_str()?)
}

/// Sets one key of ~/.config/os/settings.json (the language and the theme setup picks), keeping the rest.
pub(crate) fn set_setting(key: &str, value: Value) -> Result<(), String> {
    let path = crate::home_dir().join(".config/os/settings.json");
    let mut v = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    v[key] = value;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.onboard");
    std::fs::write(&tmp, serde_json::to_string_pretty(&v).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(paid: bool) -> Vec<Step> {
        let mut out = vec![Step::Lang];
        while let Some(s) = after(*out.last().unwrap(), paid) {
            out.push(s);
        }
        out
    }

    #[test]
    fn steps_run_in_order_and_back() {
        let free = walk(false);
        assert_eq!(free.len(), 15);
        assert!(!free.contains(&Step::Key), "free models need no key step");
        assert_eq!(free[2], Step::Speed);
        assert_eq!(free[4], Step::Password);
        assert_eq!(free[6], Step::Intents);
        assert_eq!(free[7], Step::Workspaces, "the workspaces step follows the picks");
        assert_eq!(free[8], Step::Brief);
        assert_eq!(*free.last().unwrap(), Step::Finish);
        let paid = walk(true);
        assert_eq!(paid[6], Step::Key);
        assert_eq!(paid[8], Step::Workspaces);
        assert_eq!(paid.len(), 16);
        assert_eq!(Step::Workspaces.phase(), Step::Intents.phase(), "one phase with the picks");
        // Back retraces every forward step, the key step only for the user's own key.
        for (path, p) in [(free, false), (paid, true)] {
            for w in path.windows(2) {
                assert_eq!(before(w[1], p), Some(w[0]), "{:?}", w);
            }
        }
        assert_eq!(before(Step::Lang, false), None);
        // The phases only ever move forward.
        let phases: Vec<usize> = walk(true).iter().map(|s| s.phase()).collect();
        assert!(phases.windows(2).all(|w| w[0] <= w[1]) && phases.last() == Some(&(PHASES - 1)));
    }

    #[test]
    fn speed_starts_on_the_choice_then_the_guess() {
        let old = Machine { cores: 2, ram_mib: 2048, software_gl: true, lean: true };
        let new = Machine { cores: 8, ram_mib: 16_000, software_gl: false, lean: false };
        assert_eq!(speed_default(None, &old), Performance::Turbo);
        assert_eq!(speed_default(None, &new), Performance::Balanced);
        // A choice the user made stands, whatever the machine looks like.
        assert_eq!(speed_default(Some(Performance::Balanced), &old), Performance::Balanced);
        assert_eq!(speed_default(Some(Performance::Turbo), &new), Performance::Turbo);
    }

    #[test]
    fn step_ids_round_trip() {
        for s in walk(true) {
            assert_eq!(Step::parse(&s.id()), Some(s));
        }
        assert_eq!(Step::parse("tour-9"), None);
        assert_eq!(Step::parse("nope"), None);
    }

    #[test]
    fn the_tour_waits_for_its_own_key() {
        for (i, k) in TOUR.iter().enumerate() {
            assert!(answers(Step::Tour(i), k.seen));
            assert!(!answers(Step::Tour((i + 1) % TOUR.len()), k.seen));
            assert!(!answers(Step::Intents, k.seen));
        }
        assert_eq!(seen_key("space", true, false), Some(Seen::Launcher));
        assert_eq!(seen_key("space", false, false), None, "a plain space is typing");
        assert_eq!(seen_key("a", true, true), Some(Seen::Conversations));
        assert_eq!(seen_key("a", true, false), Some(Seen::Ask));
        assert_eq!(seen_key("`", true, false), Some(Seen::Overview));
        assert_eq!(seen_key("tab", true, false), Some(Seen::Workspace));
        assert_eq!(seen_command("/launcher"), Some(Seen::Launcher));
        assert_eq!(seen_command("/launcher emoji"), None, "only the apps launcher is Super+Space");
        assert_eq!(seen_command("/attach /tmp/x.png"), Some(Seen::Ask));
        assert_eq!(seen_command("/sessions"), Some(Seen::Conversations));
        assert_eq!(seen_command("hello"), None);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("os-onboard-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn any_trace_of_use_counts() {
        let fresh = scratch("fresh-home");
        std::fs::create_dir_all(fresh.join(".config/os")).unwrap();
        std::fs::create_dir_all(fresh.join("artifacts")).unwrap();
        std::fs::create_dir_all(fresh.join(".local/state/os-shell")).unwrap();
        std::fs::write(fresh.join(".local/state/os-shell/session"), "").unwrap();
        assert!(!used_before(&fresh), "empty folders and an empty session file are no use");
        for trace in [".local/state/os-shell/session", ".local/state/os-shell/sessions", ".config/os/settings.json", ".config/os/providers.json", ".local/share/os/memory/a.md", "artifacts/x/index.html"] {
            let home = scratch("used-home");
            let path = home.join(trace);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "x").unwrap();
            assert!(used_before(&home), "{trace}");
            std::fs::remove_dir_all(&home).unwrap();
        }
        std::fs::remove_dir_all(&fresh).unwrap();
    }

    #[test]
    fn a_new_conversation_never_brings_setup_back() {
        // /new removes the session file; the list of sessions stays, and the marker was written already.
        let home = scratch("new-home");
        let state = home.join(".local/state/os-shell");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("sessions"), "ses_1
").unwrap();
        let dir = home.join(".local/state/os");
        assert_eq!(start(&dir, used_before(&home)), Start::No);
        assert!(marker(&dir).exists());
        std::fs::remove_file(marker(&dir)).unwrap();
        assert_eq!(start(&dir, used_before(&home)), Start::No, "the sessions list alone is enough");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn marker_and_progress() {
        let dir = scratch("marker");
        assert_eq!(start(&dir, false), Start::Fresh);
        let p = Progress { step: Step::Tour(2), paid: true, made: vec!["office".into(), "code".into()], key: Some("anthropic".into()) };
        let ws = Progress { step: Step::Workspaces, ..Progress::new() };
        save(&dir, &ws);
        assert_eq!(start(&dir, false), Start::Resume(ws), "an interrupted workspaces step resumes there");
        save(&dir, &p);
        assert_eq!(start(&dir, true), Start::Resume(p.clone()), "an interrupted setup resumes even after the session exists");
        mark_done(&dir);
        assert_eq!(start(&dir, false), Start::No);
        assert!(!progress_file(&dir).exists());
        // A system used before setup existed is marked done at once.
        let old = scratch("old");
        assert_eq!(start(&old, true), Start::No);
        assert!(marker(&old).exists());
        // A broken progress file is no progress.
        let bad = scratch("bad");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(progress_file(&bad), "{\"step\":\"nowhere\"}").unwrap();
        assert_eq!(start(&bad, false), Start::Fresh);
        for d in [dir, old, bad] {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}
