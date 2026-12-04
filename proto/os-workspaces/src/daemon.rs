//! `os-ws daemon [--supervise]` (docs/workspaces.md sections 2.5, 2.7, 5.5, 5.6, 6, 12.1).
//!
//! One thread. It blocks on Hyprland's event socket with a read timeout set to the next timer
//! (launch dwell, compose dwell, 2 s change poll, 10 min background pick), so it never spins. On a
//! socket error it reconnects every 2 s while the compositor of ITS instance is alive and exits when
//! that compositor is gone.

use serde_json::json;
use std::collections::VecDeque;
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::apply;
use crate::ctl;
use crate::defs::{Loaded, Policy};
use crate::hypr::{self, Hypr};
use crate::paths::Paths;
use crate::state::{self, Consent, Settings};
use crate::sync;
use crate::util;

const POLL: Duration = Duration::from_secs(2);
const BACKGROUND_EVERY: Duration = Duration::from_secs(600);
const EXPECT_FLOAT_MS: u64 = 1500;
/// A float change is judged this long after the last one: dragging a tiled window floats it while it
/// moves and tiles it again where it is dropped.
const FLOAT_SETTLE: Duration = Duration::from_secs(5);
const SPAWN_WATCH: Duration = Duration::from_secs(20);
/// Hyprland runs `hyprland.start` (which starts the supervisor) before it writes `hyprland.lock`: on
/// 0.57.2 the supervisor found no lock at boot and exited, and os-ws never ran (nor synced) that session.
const LOCK_WAIT: Duration = Duration::from_secs(15);

pub fn run(paths: &Paths, supervise: bool) -> i32 {
    let hypr = match Hypr::from_env() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("os-ws daemon: {e}");
            return 1;
        }
    };
    if util::ensure_dir(&paths.state).is_err() {
        eprintln!("os-ws daemon: cannot create the state folder");
        return 1;
    }
    if supervise {
        return supervise_loop(paths, &hypr);
    }
    let _lock = match util::lock_file(&paths.daemon_lock(&hypr.sig), true) {
        Ok(Some(l)) => l,
        Ok(None) => {
            util::log(paths, "daemon already running for this instance; exiting");
            return 0;
        }
        Err(e) => {
            eprintln!("os-ws daemon: lock: {e}");
            return 1;
        }
    };
    let Some(pid) = hypr.wait_compositor_pid(LOCK_WAIT) else {
        util::log(paths, "no hyprland.lock for this instance; exiting");
        return 1;
    };
    let mut d = Daemon::new(paths.clone(), hypr, pid);
    d.main_loop()
}

/// Restarts the daemon (2 s backoff, at most 10 restarts per 10 min) while the compositor lives.
fn supervise_loop(paths: &Paths, hypr: &Hypr) -> i32 {
    let Some(pid) = hypr.wait_compositor_pid(LOCK_WAIT) else {
        util::log(paths, "supervisor: no hyprland.lock; exiting");
        return 1;
    };
    let exe = std::env::current_exe().unwrap_or_else(|_| crate::paths::INSTALLED_EXE.into());
    let mut starts: VecDeque<Instant> = VecDeque::new();
    util::log(paths, &format!("supervisor started (compositor pid {pid})"));
    loop {
        if !hypr::pid_alive(pid) {
            util::log(paths, "supervisor: compositor gone; exiting");
            return 0;
        }
        let status = Command::new(&exe).arg("daemon").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        match status {
            Ok(s) if s.code() == Some(0) => {
                util::log(paths, "supervisor: daemon exited cleanly; exiting");
                return 0;
            }
            Ok(s) => util::log(paths, &format!("supervisor: daemon exited ({s}); restarting in 2 s")),
            Err(e) => util::log(paths, &format!("supervisor: cannot start daemon ({e})")),
        }
        if !hypr::pid_alive(pid) {
            util::log(paths, "supervisor: compositor gone; exiting");
            return 0;
        }
        let now = Instant::now();
        starts.push_back(now);
        while starts.front().map(|t| now.duration_since(*t) > Duration::from_secs(600)).unwrap_or(false) {
            starts.pop_front();
        }
        if starts.len() > 10 {
            util::log(paths, "supervisor: more than 10 restarts in 10 min; giving up");
            return 1;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

struct Daemon {
    paths: Paths,
    hypr: Hypr,
    comp_pid: i32,
    loaded: Loaded,
    settings: Settings,
    active: i64,
    launch_at: Option<(i64, Instant)>,
    compose_at: Option<(i64, Instant)>,
    next_poll: Instant,
    next_bg: Instant,
    next_hello: Instant,
    fingerprint: u128,
    shell_caps: Vec<String>,
    shell_consent: Option<Consent>,
    mismatch_sent: bool,
    mcp_caps: Vec<String>,
    mcp_mtime: u128,
    /// (address, event, deadline): events caused by our own actions.
    expected: Vec<(String, &'static str, Instant)>,
    /// (address, when to judge it): float changes waiting to settle (FLOAT_SETTLE).
    float_checks: Vec<(String, Instant)>,
    spawn_watch: Option<Instant>,
    last_activity: Instant,
    /// Workspaces left most recently first (background preference).
    left: Vec<String>,
    day: String,
    need_sync: bool,
}

impl Daemon {
    fn new(paths: Paths, hypr: Hypr, comp_pid: i32) -> Daemon {
        let now = Instant::now();
        let loaded = crate::defs::load_all(&paths);
        let settings = Settings::load(&paths);
        Daemon {
            loaded,
            settings,
            active: 0,
            launch_at: None,
            compose_at: None,
            next_poll: now,
            next_bg: now + BACKGROUND_EVERY,
            next_hello: now,
            fingerprint: 0,
            shell_caps: Vec::new(),
            shell_consent: None,
            mismatch_sent: false,
            mcp_caps: Vec::new(),
            mcp_mtime: 0,
            expected: Vec::new(),
            float_checks: Vec::new(),
            spawn_watch: None,
            last_activity: now,
            left: Vec::new(),
            day: util::day(&util::now()),
            need_sync: true,
            paths,
            hypr,
            comp_pid,
        }
    }

    fn log(&self, m: &str) {
        util::log(&self.paths, m);
    }

    fn main_loop(&mut self) -> i32 {
        self.log(&format!("daemon started (compositor pid {})", self.comp_pid));
        self.refresh_caps(true);
        self.poll();
        // The workspace active at start goes through the entry flow once (boot composes workspace 1).
        if let Some(id) = self.hypr.active_workspace() {
            self.on_enter(id);
        }
        let mut conn: Option<UnixStream> = None;
        let mut buf: Vec<u8> = Vec::new();
        let mut warned = false;
        loop {
            if conn.is_none() {
                if !hypr::pid_alive(self.comp_pid) {
                    self.log("compositor gone; daemon exiting");
                    return 0;
                }
                match self.hypr.connect_events() {
                    Ok(s) => {
                        self.log("event socket connected");
                        warned = false;
                        buf.clear();
                        conn = Some(s);
                        if let Some(id) = self.hypr.active_workspace() {
                            self.active = id;
                        }
                    }
                    Err(e) => {
                        if !warned {
                            self.log(&format!("event socket unavailable ({e}); retrying every 2 s"));
                            warned = true;
                        }
                        std::thread::sleep(POLL);
                        self.timers();
                        continue;
                    }
                }
            }
            let s = conn.as_mut().unwrap();
            let wait = self.next_deadline().saturating_duration_since(Instant::now()).clamp(Duration::from_millis(20), POLL);
            let _ = s.set_read_timeout(Some(wait));
            let mut chunk = [0u8; 16384];
            match s.read(&mut chunk) {
                Ok(0) => {
                    self.log("event socket closed");
                    conn = None;
                    if !hypr::pid_alive(self.comp_pid) {
                        self.log("compositor gone; daemon exiting");
                        return 0;
                    }
                    std::thread::sleep(POLL);
                }
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = buf.drain(..=pos).collect();
                        let line = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
                        self.on_event(&line);
                    }
                    if buf.len() > 1 << 20 {
                        buf.clear();
                    }
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    self.log(&format!("event socket error ({e})"));
                    conn = None;
                }
            }
            self.timers();
        }
    }

    fn next_deadline(&self) -> Instant {
        let mut t = self.next_poll.min(self.next_bg);
        if let Some((_, a)) = self.launch_at {
            t = t.min(a);
        }
        if let Some((_, c)) = self.compose_at {
            t = t.min(c);
        }
        if let Some(f) = self.float_checks.iter().map(|(_, at)| *at).min() {
            t = t.min(f);
        }
        t
    }

    fn timers(&mut self) {
        let now = Instant::now();
        if let Some((id, at)) = self.launch_at {
            if now >= at {
                self.launch_at = None;
                if self.active == id {
                    self.launch(id);
                }
            }
        }
        if let Some((id, at)) = self.compose_at {
            if now >= at {
                self.compose_at = None;
                if self.active == id {
                    self.maybe_compose(id, "entry", false);
                }
            }
        }
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.float_checks).into_iter().partition(|(_, at)| now >= *at);
        self.float_checks = waiting;
        for (addr, _) in due {
            self.on_user_signal(&addr, "changefloatingmode");
        }
        if now >= self.next_poll {
            self.next_poll = now + POLL;
            self.poll();
        }
        if now >= self.next_bg {
            self.next_bg = now + BACKGROUND_EVERY;
            self.background();
        }
    }

    // ----------------------------------------------------------------------------------------------
    // Events

    fn on_event(&mut self, line: &str) {
        let Some((name, data)) = line.split_once(">>") else { return };
        self.last_activity = Instant::now();
        match name {
            "workspacev2" => {
                let id = data.split(',').next().and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
                if id != self.active {
                    if let Some(d) = self.loaded.by_index(self.active) {
                        let n = d.name.clone();
                        self.left.retain(|x| *x != n);
                        self.left.insert(0, n);
                    }
                    self.on_enter(id);
                }
            }
            "openwindow" => {
                if self.spawn_watch.map(|t| Instant::now() < t).unwrap_or(false) {
                    let addr = hypr::norm_addr(data.split(',').next().unwrap_or(""));
                    self.record_spawned(&addr);
                }
            }
            "closewindow" => {
                let addr = hypr::norm_addr(data);
                self.on_user_signal(&addr, "closewindow");
            }
            "changefloatingmode" => {
                let addr = hypr::norm_addr(data.split(',').next().unwrap_or(""));
                if !self.take_expected(&addr, "changefloatingmode") {
                    let at = Instant::now() + FLOAT_SETTLE;
                    self.float_checks.retain(|(a, _)| *a != addr);
                    self.float_checks.push((addr, at));
                }
            }
            "configreloaded" | "monitoradded" | "monitoraddedv2" | "monitorremoved" | "monitorremovedv2" => {
                self.need_sync = true;
            }
            _ => {}
        }
    }

    fn on_enter(&mut self, id: i64) {
        self.active = id;
        self.launch_at = None;
        self.compose_at = None;
        if self.loaded.by_index(id).is_none() {
            return;
        }
        self.log(&format!("entered ws {id}"));
        let now = Instant::now();
        self.launch_at = Some((id, now + Duration::from_millis(self.settings.launch_dwell_ms)));
        self.compose_at = Some((id, now + Duration::from_millis(self.settings.compose_dwell_ms)));
    }

    fn consent(&mut self) -> Consent {
        let (c, mismatch) = state::effective_consent(&self.paths, self.shell_consent.as_ref());
        if mismatch && !self.mismatch_sent {
            self.mismatch_sent = true;
            self.log("consent.json differs from the shell's announced consent; using the lower values");
            ctl::notice(&self.paths, "consent_mismatch", None);
        }
        c
    }

    fn launch(&mut self, id: i64) {
        let Some(def) = self.loaded.by_index(id).cloned() else { return };
        let consent = self.consent();
        match apply::apply(&self.paths, &self.hypr, &self.loaded, &def, &consent, true) {
            Ok(r) => {
                if !r.apps.is_empty() || r.tabs > 0 {
                    self.spawn_watch = Some(Instant::now() + SPAWN_WATCH);
                }
                if consent.enabled != "on" {
                    self.log(&format!("layer 1 off (consent) ws={}", def.name));
                }
            }
            Err(e) => self.log(&format!("apply failed ws={} ({e})", def.name)),
        }
    }

    /// A window opened while a launch is pending: if its process carries OS_WS_SPAWN, record it.
    fn record_spawned(&mut self, addr: &str) {
        let Ok(clients) = self.hypr.clients() else { return };
        let Some(c) = clients.iter().find(|c| c.address == addr) else { return };
        let Some(ws_name) = hypr::spawned_by_os_ws(c.pid) else { return };
        let Some(def) = self.loaded.by_name(&ws_name).cloned() else { return };
        let app = def
            .eff_apps()
            .iter()
            .find(|a| self.loaded.allow.resolve(&a.app).map(|s| s.class == c.class).unwrap_or(false))
            .map(|a| a.app.clone())
            .unwrap_or_else(|| "browser".into());
        let now_ms = util::epoch_secs(&util::now()) * 1000;
        let addr_s = addr.to_string();
        state::update(&self.paths, &def.name, |st| {
            // Hyprland reuses window addresses; an Undo expectation for an old window must not cover
            // this new one.
            st.expected_closes.retain(|e| e.address != addr_s);
            if !st.windows.iter().any(|w| w.address == addr_s) {
                st.windows.push(state::WinRec { address: addr_s.clone(), app: app.clone(), entry: st.entry_seq, opened_at_ms: now_ms });
            }
        });
        // On a floating workspace the window.open hook may float it: changefloatingmode right after openwindow.
        self.expected.push((addr.to_string(), "changefloatingmode", Instant::now() + Duration::from_millis(EXPECT_FLOAT_MS)));
        self.log(&format!("recorded window ws={} app={app} on ws {}", def.name, c.ws));
    }

    /// Consumes an expectation for an event our own action caused.
    fn take_expected(&mut self, addr: &str, ev: &'static str) -> bool {
        let now = Instant::now();
        self.expected.retain(|(_, _, t)| *t > now);
        match self.expected.iter().position(|(a, e, _)| a == addr && *e == ev) {
            Some(pos) => {
                self.expected.remove(pos);
                true
            }
            None => false,
        }
    }

    /// Close/float of a window os-ws launched = user override, unless we caused it.
    fn on_user_signal(&mut self, addr: &str, ev: &'static str) {
        if self.take_expected(addr, ev) {
            return;
        }
        let defs: Vec<String> = self.loaded.defs.iter().map(|d| d.name.clone()).collect();
        let now_t = util::now();
        let now_ms = util::epoch_secs(&now_t) * 1000;
        let sig = self.hypr.sig.clone();
        for name in defs {
            let st = state::load(&self.paths, &name);
            if !st.windows.iter().any(|w| w.address == addr) {
                continue;
            }
            let mut was_expected = st.expected_closes.iter().any(|e| e.address == addr && e.until_ms > now_ms);
            if ev == "changefloatingmode" && !was_expected {
                // The os-slots hooks float/tile windows when they open or move, and a dragged window
                // floats until it is dropped. A floating state that matches what the window's current
                // workspace wants (windows tile everywhere but on floating workspaces) is not the user's.
                if let Some(c) = self.hypr.clients().ok().and_then(|cs| cs.into_iter().find(|c| c.address == addr)) {
                    let want_tiled = self.loaded.by_index(c.ws).map(|d| d.mode != crate::defs::Mode::Floating).unwrap_or(true);
                    was_expected = c.floating != want_tiled;
                }
            }
            let a = addr.to_string();
            state::update(&self.paths, &name, |st| {
                if ev == "closewindow" {
                    st.windows.retain(|w| w.address != a);
                }
                st.expected_closes.retain(|e| e.address != a && e.until_ms > now_ms);
                if !was_expected {
                    st.user_override = state::Override {
                        set_at: Some(util::fmt_time(&now_t)),
                        why: Some(if ev == "closewindow" { "closed" } else { "floated" }.into()),
                        instance: Some(sig.clone()),
                    };
                }
            });
            if !was_expected {
                self.log(&format!("user override ws={name} ({ev})"));
            }
        }
    }

    // ----------------------------------------------------------------------------------------------
    // Layer 2 gating and compose requests

    fn layer2_ready(&mut self) -> bool {
        let shell = self.shell_caps.iter().any(|c| c == "ws_compose") && self.shell_caps.iter().any(|c| c == "ws_filter");
        let mcp = self.mcp_caps.iter().any(|c| c == "workspace_field") && self.mcp_caps.iter().any(|c| c == "composer_profile");
        shell && mcp && self.consent().enabled == "on"
    }

    fn maybe_compose(&mut self, id: i64, reason: &str, background: bool) -> bool {
        let Some(def) = self.loaded.by_index(id).cloned() else { return false };
        if def.policy != Policy::Agent {
            return false;
        }
        if !self.layer2_ready() {
            self.log(&format!("compose gated ws={} (caps or consent missing)", def.name));
            return false;
        }
        let now = util::now();
        let st = state::load(&self.paths, &def.name);
        let Some(why) = state::stale_reason(&def, &st, &now) else { return false };
        if st.compose_pending_since.is_some() {
            return false;
        }
        let today = util::day(&now);
        let mut b = state::load_budget(&self.paths, &today);
        let over = b.ws_prompts >= self.settings.ws_prompts_per_day
            || (background && b.background_prompts >= self.settings.background_prompts_per_day);
        if over {
            if b.budget_notice_day.as_deref() != Some(today.as_str()) {
                b.budget_notice_day = Some(today.clone());
                state::save_budget(&self.paths, &b);
                ctl::notice(&self.paths, "budget", None);
                self.log("budget reached; notice sent");
            }
            return false;
        }
        let reason = if background { "background" } else if why == "definition_changed" && reason == "entry" { "definition_changed" } else { reason };
        if !ctl::send(&self.paths, json!({ "op": "compose", "ws": def.name, "reason": reason })) {
            self.log(&format!("compose request failed ws={} (shell not reachable)", def.name));
            self.next_hello = Instant::now();
            return false;
        }
        state::update(&self.paths, &def.name, |st| st.compose_pending_since = Some(util::fmt_time(&now)));
        ctl::send(&self.paths, json!({ "op": "state", "ws": def.name, "pending": true }));
        self.log(&format!("compose requested ws={} reason={reason} stale={why}", def.name));
        true
    }

    /// Every 10 min: at most one hidden, stale workspace with background_refresh, with consent.
    fn background(&mut self) {
        if self.consent().background != "on" || self.last_activity.elapsed() > Duration::from_secs(1800) {
            return;
        }
        let now = util::now();
        let mut candidates: Vec<(usize, i64)> = Vec::new();
        for d in &self.loaded.defs {
            if d.index == self.active || !d.background_refresh || !(d.eff.web || !d.eff.local.is_empty()) {
                continue;
            }
            let st = state::load(&self.paths, &d.name);
            if state::stale_reason(d, &st, &now).is_none() || st.compose_pending_since.is_some() {
                continue;
            }
            let rank = self.left.iter().position(|x| *x == d.name).unwrap_or(usize::MAX);
            candidates.push((rank, d.index));
        }
        candidates.sort();
        if let Some((_, id)) = candidates.first() {
            self.maybe_compose(*id, "background", true);
        }
    }

    // ----------------------------------------------------------------------------------------------
    // Periodic work

    fn refresh_caps(&mut self, force: bool) {
        let now = Instant::now();
        if force || now >= self.next_hello {
            match ctl::hello(&self.paths) {
                Some(h) => {
                    if h.caps != self.shell_caps {
                        self.log(&format!("shell caps: {}", h.caps.join(",")));
                        self.need_sync = true;
                    }
                    self.shell_caps = h.caps;
                    self.shell_consent = if self.shell_caps.iter().any(|c| c == "ws_compose") { h.consent } else { None };
                    self.next_hello = now + Duration::from_secs(300);
                }
                None => {
                    if !self.shell_caps.is_empty() {
                        self.log("shell control socket unavailable");
                        self.need_sync = true;
                    }
                    self.shell_caps.clear();
                    self.shell_consent = None;
                    self.next_hello = now + Duration::from_secs(60);
                }
            }
        }
        let m = util::mtime_nanos(&self.paths.mcp);
        if force || m != self.mcp_mtime {
            self.mcp_mtime = m;
            let caps = mcp_caps(&self.paths);
            if caps != self.mcp_caps {
                self.log(&format!("os-mcp caps: {}", caps.join(",")));
                self.need_sync = true;
            }
            self.mcp_caps = caps;
        }
    }

    fn poll(&mut self) {
        self.refresh_caps(false);
        let fp = self.fingerprint();
        if fp != self.fingerprint || self.need_sync {
            self.fingerprint = fp;
            self.need_sync = false;
            self.settings = Settings::load(&self.paths);
            let caps = json!({ "shell": self.shell_caps, "mcp": self.mcp_caps });
            match sync::sync(&self.paths, Some(&self.hypr), true, Some(caps)) {
                Ok((loaded, rep)) => {
                    if rep.layout_changed {
                        self.log(&format!("layout.txt updated (reloaded: {})", rep.reloaded));
                    }
                    for e in &loaded.errors {
                        // Only the workspace name: messages may describe user content.
                        self.log(&format!("definition error in {}", e.split(':').next().unwrap_or("?")));
                    }
                    self.loaded = loaded;
                    self.notify_unconfirmed();
                }
                Err(e) => self.log(&format!("sync failed ({e})")),
            }
        }
        let today = util::day(&util::now());
        if today != self.day {
            self.day = today.clone();
            for d in &self.loaded.defs {
                state::update(&self.paths, &d.name, |st| {
                    if st.compose_pending_since.as_deref().and_then(util::parse_time).map(|t| util::day(&t) != today).unwrap_or(false) {
                        st.compose_pending_since = None;
                    }
                });
            }
        }
        self.infer_completion();
    }

    fn fingerprint(&self) -> u128 {
        let mut fp: u128 = 0;
        for dir in [&self.paths.defaults, &self.paths.config] {
            fp = fp.wrapping_mul(31).wrapping_add(util::mtime_nanos(dir));
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten().take(200) {
                    fp = fp.wrapping_mul(31).wrapping_add(util::mtime_nanos(&e.path()));
                }
            }
        }
        for p in [&self.paths.confirmed_hashes, &self.paths.consent] {
            fp = fp.wrapping_mul(31).wrapping_add(util::mtime_nanos(p));
        }
        fp
    }

    fn notify_unconfirmed(&mut self) {
        for d in self.loaded.defs.iter().filter(|d| d.from_user && !d.confirmed) {
            let h = d.sens.hash();
            let st = state::load(&self.paths, &d.name);
            if st.notified_hash.as_deref() == Some(h.as_str()) {
                continue;
            }
            if ctl::notice(&self.paths, "changed_outside", Some(&d.name)) {
                self.log(&format!("changed outside settings ws={} (notice sent)", d.name));
                state::update(&self.paths, &d.name, |st| st.notified_hash = Some(h.clone()));
            }
        }
    }

    /// A `ws-<name>-*` view.json newer than compose_pending_since counts as completion.
    fn infer_completion(&mut self) {
        for d in self.loaded.defs.clone() {
            let st = state::load(&self.paths, &d.name);
            let Some(since) = st.compose_pending_since.as_deref().and_then(util::parse_time) else { continue };
            let prefix = format!("ws-{}-", d.name);
            let newer = std::fs::read_dir(&self.paths.artifacts)
                .map(|rd| {
                    rd.flatten().any(|e| {
                        e.file_name().to_string_lossy().starts_with(&prefix)
                            && util::mtime_secs(&e.path().join("view.json")).map(|t| t > since.timestamp()).unwrap_or(false)
                    })
                })
                .unwrap_or(false);
            if newer {
                crate::cli::mark_composed(&self.paths, &self.loaded, &d.name, None);
                self.log(&format!("compose inferred complete ws={} (tile updated)", d.name));
            }
        }
    }
}

/// `os-mcp --caps` (absolute path, stdin closed, 1 s limit). Empty when unsupported.
fn mcp_caps(paths: &Paths) -> Vec<String> {
    if !paths.mcp.is_file() {
        return Vec::new();
    }
    let Ok(mut child) = Command::new(&paths.mcp)
        .arg("--caps")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Vec::new();
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(1) => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Vec::new();
            }
        }
    }
    let mut out = String::new();
    if let Some(so) = child.stdout.take() {
        let _ = so.take(4096).read_to_string(&mut out);
    }
    serde_json::from_str::<Vec<String>>(out.trim()).unwrap_or_default()
}
