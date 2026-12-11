//! First-run setup, shown once in the Island: language, the screen's resolution and scale (tried for 15 s
//! before it stays; skipped when there is nothing to choose), keyboard layout (with a field to test it), time
//! zone (a searchable list, or detected from the network on request), theme, the performance mode (balanced or
//! turbo, preselected from how slow the machine looks, os_ui perf.rs), the name to call the user, Wi-Fi (skipped
//! when online already or without a Wi-Fi device), the agent's provider, what the user does (intent workspaces with a starter desktop, starter.rs), the workspaces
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
    /// The screen's resolution and scale (os-hw display.rs); a change waits 15 s for KEEP.
    Display,
    /// The keyboard layout: a searchable list of xkb layouts and a field to type in with it.
    Keyboard,
    /// The time zone: a searchable list (DETECT asks the network).
    Zone,
    Theme,
    /// Balanced or Turbo (os_ui perf.rs).
    Speed,
    Name,
    /// Optional: a password for the account (locks the screen; onboardpw.rs).
    Password,
    /// Joining a Wi-Fi network: the agent needs the network.
    Wifi,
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
            Step::Display => "display".into(),
            Step::Keyboard => "keyboard".into(),
            Step::Zone => "zone".into(),
            Step::Theme => "theme".into(),
            Step::Speed => "speed".into(),
            Step::Name => "name".into(),
            Step::Password => "password".into(),
            Step::Wifi => "wifi".into(),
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
            "display" => Step::Display,
            "keyboard" => Step::Keyboard,
            "zone" => Step::Zone,
            "theme" => Step::Theme,
            "speed" => Step::Speed,
            "name" => Step::Name,
            "password" => Step::Password,
            "wifi" => Step::Wifi,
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
            Step::Lang | Step::Display | Step::Keyboard | Step::Zone | Step::Theme | Step::Speed | Step::Name | Step::Password => 0,
            Step::Wifi | Step::Agent | Step::Key => 1,
            Step::Intents | Step::Workspaces | Step::Brief => 2,
            Step::Tour(_) => 3,
            Step::Finish => 4,
        }
    }
}

/// The step after `s`; None once setup is over. `paid`: the user chose their own key.
pub(crate) fn after(s: Step, paid: bool) -> Option<Step> {
    Some(match s {
        Step::Lang => Step::Display,
        Step::Display => Step::Keyboard,
        Step::Keyboard => Step::Zone,
        Step::Zone => Step::Theme,
        Step::Theme => Step::Speed,
        Step::Speed => Step::Name,
        Step::Name => Step::Password,
        Step::Password => Step::Wifi,
        Step::Wifi => Step::Agent,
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
        Step::Display => Step::Lang,
        Step::Keyboard => Step::Display,
        Step::Zone => Step::Keyboard,
        Step::Theme => Step::Zone,
        Step::Speed => Step::Theme,
        Step::Name => Step::Speed,
        Step::Password => Step::Name,
        Step::Wifi => Step::Password,
        Step::Agent => Step::Wifi,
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
/// sessions, Settings' file, the user's provider list, a saved memory or an artifact the user or the agent
/// made. None of these exists on a fresh system before setup opens (`/new` removes only the session file,
/// never the list). The system's own files in ~/artifacts don't count: the workspaces daemon writes the
/// workspaces' fixed tiles (`ws-…`) and the layout files (`.…`) on the first boot, a moment before the
/// shell looks, and counting them skipped setup on every fresh install.
pub(crate) fn used_before(home: &Path) -> bool {
    let file = |rel: &str| std::fs::metadata(home.join(rel)).is_ok_and(|m| m.is_file() && m.len() > 0);
    let filled = |rel: &str| std::fs::read_dir(home.join(rel)).is_ok_and(|mut d| d.next().is_some());
    let made = std::fs::read_dir(home.join("artifacts")).is_ok_and(|d| {
        d.flatten().any(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.') && !name.starts_with("ws-")
        })
    });
    [".local/state/os-shell/session", ".local/state/os-shell/sessions", ".config/os/settings.json", ".config/os/providers.json"].into_iter().any(file)
        || filled(".local/share/os/memory")
        || made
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

/// The xkb layouts (code, name) in base.lst order.
pub(crate) fn layouts() -> Vec<(String, String)> {
    std::fs::read_to_string("/usr/share/X11/xkb/rules/base.lst").map(|t| parse_layouts(&t)).unwrap_or_else(|_| vec![("us".into(), "English (US)".into())])
}

/// The `! layout` section of xkb's base.lst: "  code   Name".
pub(crate) fn parse_layouts(text: &str) -> Vec<(String, String)> {
    let mut on = false;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with('!') {
            on = line.trim() == "! layout";
            continue;
        }
        if let Some((code, name)) = line.trim().split_once(char::is_whitespace).filter(|_| on) {
            out.push((code.to_string(), name.trim().to_string()));
        }
    }
    out
}

/// The layout in use: settings.json "keyboard", else the one os-session found for the system
/// (XKB_DEFAULT_LAYOUT), else us. Only the first of a list.
pub(crate) fn current_layout() -> String {
    let path = crate::home_dir().join(".config/os/settings.json");
    let saved = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["keyboard"].as_str().map(str::to_string));
    let l = saved.or_else(|| std::env::var("XKB_DEFAULT_LAYOUT").ok()).unwrap_or_default();
    let first = l.split(',').next().unwrap_or("").trim().to_string();
    if first.is_empty() { "us".into() } else { first }
}

/// The tz database's zones (timedatectl, else the zone1970.tab list), UTC first.
pub(crate) fn zones() -> Vec<String> {
    let listed = std::process::Command::new("timedatectl")
        .arg("list-timezones")
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect::<Vec<_>>())
        .filter(|v| !v.is_empty());
    let mut zones = listed.unwrap_or_else(|| {
        let tab = std::fs::read_to_string("/usr/share/zoneinfo/zone1970.tab").unwrap_or_default();
        let mut v: Vec<String> = tab.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split('\t').nth(2).map(str::to_string)).collect();
        v.sort();
        v
    });
    zones.retain(|z| z != "UTC");
    zones.insert(0, "UTC".into());
    zones
}

/// The zone the system clock uses now (timedatectl, else /etc/localtime's link), UTC when unknown.
pub(crate) fn current_zone() -> String {
    let shown = std::process::Command::new("timedatectl")
        .args(["show", "-p", "Timezone", "--value"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|z| !z.is_empty());
    shown
        .or_else(|| std::fs::read_link("/etc/localtime").ok().and_then(|p| p.to_str()?.split("zoneinfo/").nth(1).map(str::to_string)))
        .unwrap_or_else(|| "UTC".into())
}

/// The machine has a default route (IPv4 or IPv6): a network the agent can be reached through. Read from
/// procfs, so the agent step can say that the network comes first (a laptop's Wi-Fi is off until joined).
pub(crate) fn online() -> bool {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    has_default_route(&read("/proc/net/route"), &read("/proc/net/ipv6_route"))
}

/// /proc/net/route has a line with Destination 00000000 (and Mask 00000000), or /proc/net/ipv6_route a
/// ::/0 route on an interface other than lo (the kernel lists an unreachable ::/0 on lo).
pub(crate) fn has_default_route(v4: &str, v6: &str) -> bool {
    let v4_default = v4.lines().skip(1).any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() > 7 && f[1] == "00000000" && f[7] == "00000000"
    });
    let v6_default = v6.lines().any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() == 10 && f[0].bytes().all(|b| b == b'0') && f[1] == "00" && f[9] != "lo"
    });
    v4_default || v6_default
}

/// The Wi-Fi step asks only on a machine with a Wi-Fi device that is not online yet. `devices`: nmcli's
/// `-t -f TYPE,STATE,CONNECTION device` (None: no NetworkManager, nothing setup could join with).
pub(crate) fn wifi_needed(devices: Option<&str>, online: bool) -> bool {
    let Some(text) = devices else { return false };
    let (link, has_wifi) = os_hw::wifi::parse_devices(text);
    has_wifi && link == os_hw::wifi::Link::None && !online
}

/// The display step asks only when there is something to choose (more than one resolution, or a
/// HiDPI screen's scale); without an answer from the compositor it is skipped.
pub(crate) fn display_needed(monitors: Option<&[os_hw::display::Monitor]>) -> bool {
    os_hw::display::worth_asking(monitors.and_then(os_hw::display::main_monitor))
}

/// Where a step with nothing to ask leads: on in the direction the user was going.
pub(crate) fn pass(s: Step, back: bool, paid: bool) -> Option<Step> {
    if back {
        before(s, paid).or(Some(s))
    } else {
        after(s, paid)
    }
}

/// The entries a search keeps, in their order: every word of the query appears in the label (case and
/// underscores ignored, so "new york" finds America/New_York and "turk" finds tr Turkish).
pub(crate) fn search(labels: &[String], query: &str) -> Vec<usize> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
    labels
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            let l = l.to_lowercase().replace('_', " ");
            words.iter().all(|w| l.contains(w.as_str()))
        })
        .map(|(i, _)| i)
        .collect()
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
        assert_eq!(free.len(), 19);
        assert!(!free.contains(&Step::Key), "free models need no key step");
        assert_eq!(free[1], Step::Display, "the screen right after the language, so every later step reads well");
        assert_eq!(free[2..4], [Step::Keyboard, Step::Zone], "the keyboard and the zone follow");
        assert_eq!(free[5], Step::Speed);
        assert_eq!(free[7..10], [Step::Password, Step::Wifi, Step::Agent], "Wi-Fi comes before the agent that needs it");
        assert_eq!(free[10], Step::Intents);
        assert_eq!(free[11], Step::Workspaces, "the workspaces step follows the picks");
        assert_eq!(free[12], Step::Brief);
        assert_eq!(*free.last().unwrap(), Step::Finish);
        let paid = walk(true);
        assert_eq!(paid[10], Step::Key);
        assert_eq!(paid[12], Step::Workspaces);
        assert_eq!(paid.len(), 20);
        assert_eq!(Step::Wifi.phase(), Step::Agent.phase(), "the network is part of the agent's phase");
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
    fn layouts_zones_and_search() {
        let lst = "! model\n  pc105  Generic 105-key PC\n\n! layout\n  us              English (US)\n  tr              Turkish\n  de              German\n\n! variant\n  intl  us: English (US, intl.)\n";
        let l = parse_layouts(lst);
        assert_eq!(l, vec![("us".into(), "English (US)".into()), ("tr".into(), "Turkish".into()), ("de".into(), "German".into())]);
        let labels: Vec<String> = l.iter().map(|(c, n)| format!("{c} {n}")).collect();
        assert_eq!(search(&labels, "turk"), vec![1]);
        assert_eq!(search(&labels, "DE"), vec![2]);
        assert_eq!(search(&labels, ""), vec![0, 1, 2], "an empty query keeps everything");
        let zones: Vec<String> = ["UTC", "America/New_York", "Europe/Istanbul", "Europe/Berlin"].iter().map(|s| s.to_string()).collect();
        assert_eq!(search(&zones, "new york"), vec![1]);
        assert_eq!(search(&zones, "europe ist"), vec![2]);
        assert_eq!(search(&zones, "mars"), Vec::<usize>::new());
    }

    #[test]
    fn a_default_route_means_online() {
        let head = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n";
        let v4 = format!("{head}wlan0\t00000000\t0102A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\nwlan0\t0002A8C0\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n");
        let lan_only = format!("{head}eth0\t0002A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\n");
        let v6_lo = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 00000000000000000000000000000000 ffffffff 00000001 00000000 00200200       lo\n";
        let v6_up = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 fe800000000000000000000000000001 00000400 00000001 00000000 00450003   wlp2s0\n";
        assert!(has_default_route(&v4, ""));
        assert!(!has_default_route(&lan_only, v6_lo), "a local network and lo's unreachable route are not online");
        assert!(has_default_route(head, v6_up), "IPv6 only counts too");
        assert!(!has_default_route("", ""), "no procfs: offline");
    }

    #[test]
    fn the_wifi_step_asks_only_when_it_can_help() {
        let ethernet = "ethernet:connected:Wired connection 1\nwifi:disconnected:\nloopback:connected (externally):lo\n";
        let wifi_only = "wifi:disconnected:\nloopback:connected (externally):lo\n";
        let joined = "wifi:connected:Cafe\\:5\n";
        let vm = "ethernet:connected:Wired connection 1\n";
        assert!(wifi_needed(Some(wifi_only), false), "a laptop on its first boot");
        assert!(!wifi_needed(Some(ethernet), true), "online over ethernet");
        assert!(!wifi_needed(Some(ethernet), false), "a wired link is up (the route may come a moment later)");
        assert!(!wifi_needed(Some(joined), true), "joined already");
        assert!(!wifi_needed(Some(vm), true), "no Wi-Fi device");
        assert!(!wifi_needed(Some(wifi_only), true), "online some other way (a USB modem)");
        assert!(!wifi_needed(Some(""), false), "NetworkManager lists no devices");
        assert!(!wifi_needed(None, false), "no NetworkManager");
    }

    #[test]
    fn the_display_step_asks_only_when_there_is_a_choice() {
        let one = r#"[{"name":"Virtual-1","width":1280,"height":800,"refreshRate":60.0,"scale":1.0,"physicalWidth":0,"physicalHeight":0,"availableModes":["1280x800@60.00Hz"]}]"#;
        let vm = r#"[{"name":"Virtual-1","width":1024,"height":768,"refreshRate":60.0,"scale":1.0,"availableModes":["1024x768@60.00Hz","1920x1080@60.00Hz"]}]"#;
        let hidpi = r#"[{"name":"eDP-1","width":2880,"height":1800,"refreshRate":60.0,"scale":1.0,"physicalWidth":302,"physicalHeight":189,"availableModes":["2880x1800@60.00Hz"]}]"#;
        let parse = |j: &str| os_hw::display::parse_monitors(j).unwrap();
        assert!(!display_needed(Some(&parse(one))), "one mode, no HiDPI: skipped");
        assert!(display_needed(Some(&parse(vm))), "a VM at 1024x768 that offers 1920x1080");
        assert!(display_needed(Some(&parse(hidpi))), "one mode, but the scale to choose");
        assert!(!display_needed(Some(&[])), "no monitor");
        assert!(!display_needed(None), "no compositor");
        // A skipped step passes on the way the user was going.
        assert_eq!(pass(Step::Display, false, false), Some(Step::Keyboard));
        assert_eq!(pass(Step::Display, true, false), Some(Step::Lang));
        assert_eq!(pass(Step::Wifi, false, true), Some(Step::Agent));
        assert_eq!(pass(Step::Wifi, true, true), Some(Step::Password));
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
        // The first boot's own tiles: a workspace's fixed tile and the layout files.
        std::fs::create_dir_all(fresh.join("artifacts/ws-work-todo")).unwrap();
        std::fs::write(fresh.join("artifacts/ws-work-todo/tile.json"), "{}").unwrap();
        std::fs::write(fresh.join("artifacts/.layout.json"), "{}").unwrap();
        assert!(!used_before(&fresh), "the system's own workspace tiles are not use");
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
