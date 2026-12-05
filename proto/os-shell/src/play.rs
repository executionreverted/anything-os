//! Tiles that run (os-genui program.rs): `every` ticks, `keys` and `logic` (os-logic, Luau).
//!
//! A tile runs only while it is on screen and the user is with it: open in the focus view, or focused
//! (the last tile clicked; a press anywhere else, Escape or windows covering the desktop let it go),
//! or while it autoplays: a menu toggle per tile (kept in keep.rs; on by default for ambient kits such as
//! life, off for games that wait for keys). An autoplaying tile ticks only while it is on screen (its
//! workspace up, not scrolled away, not under a window), at half its rate on Lean and not at all on Turbo;
//! keys still go only to the tile the user is with. Nothing ticks while the screen is away: locked, under
//! the screensaver or the ambient face. A tile's own keys (`{"key": "step"}`, ops.rs) hand a key to its
//! logic like the keyboard does, and make it the tile the user is with. A tile at rest costs nothing: no ticks, no frames. Ticks are deadlines of the state loop (wake.rs), at
//! most 15 a second; each applies `every.do` and logic's `tick` to the state in memory, which is written
//! to state.json at most every few seconds and when the tile stops running.
//!
//! Keys reach the running tile only when nothing else wants them (the composer, a field, a menu, the
//! launcher come first; keys.rs) and never with Ctrl, Alt or Super. A logic error (a syntax error, an
//! endless loop, too much memory) stops the tile and shows why on its body; it never reaches the shell.
//!
//! Window rule: a window a tile opens (`launch`, `open`) on the workspace on screen floats, centred; one
//! that opens on another workspace brings that workspace up (`follow_open`).
use crate::Shell;
use os_genui::ops;
use os_genui::program::Program;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Kits that play by themselves unless the user turns it off (an ambient simulation; a game that waits
/// for keys does not).
pub(crate) const AMBIENT_KITS: &[&str] = &["life"];
/// The key a tile's logic gets when the user leaves it (a game pauses).
pub(crate) const BLUR: &str = "blur";
/// On Lean, an autoplaying tile the user is not with ticks at most this often.
const LEAN_MIN_MS: u64 = 250;

/// Does a tile tick by itself now: autoplay on, on screen, not on Turbo.
pub(crate) fn autoplays(on: bool, visible: bool, turbo: bool) -> bool {
    on && visible && !turbo
}

/// Nothing ticks while the screen is away: locked, under the screensaver or under the ambient face.
pub(crate) fn screen_away(locked: bool, saver: bool, face: bool) -> bool {
    locked || saver || face
}

/// A tile's tick interval: its own while the user is with it; an autoplaying tile at half its rate on
/// Lean (at least LEAN_MIN_MS).
pub(crate) fn pace(ms: u64, with_user: bool, lean: bool) -> u64 {
    if with_user || !lean {
        ms
    } else {
        (ms * 2).max(LEAN_MIN_MS)
    }
}

/// How often a running tile's state is written to disk.
const SAVE_EVERY: Duration = Duration::from_secs(5);
/// How long after a tile's launch a new window counts as the one it opened.
const OPEN_WINDOW: Duration = Duration::from_secs(10);

/// A window a tile asked for, not seen yet.
struct Opening {
    at: Instant,
    /// The windows there were before.
    before: HashSet<String>,
}

#[derive(Default)]
pub(crate) struct Play {
    /// The tile the user is with (clicked last); the focus view's tile runs too.
    pub focused: Option<String>,
    /// Compiled logic by tile, with the source it was compiled from.
    logic: HashMap<String, (String, Result<os_logic::Logic, String>)>,
    /// The next tick and the last one, by tile.
    next: HashMap<String, Instant>,
    last: HashMap<String, Instant>,
    /// Tiles whose state changed since it was written, and when it last was.
    unsaved: HashSet<String>,
    saved: Option<Instant>,
    /// Why a tile stopped (its program or logic failed), by tile, with the version of view.json it
    /// failed in: a new version (the agent fixed it) runs again.
    errors: HashMap<String, (String, std::time::SystemTime)>,
    ticks: u64,
    opening: Option<Opening>,
}

/// The seed of a tick's `random`: the tile and a counter, so a replay draws the same numbers.
fn seed(id: &str, n: u64) -> u64 {
    id.bytes().fold(n.wrapping_mul(0x9E37_79B9_7F4A_7C15), |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3))
}

impl Shell {
    /// The tile's program (empty for tiles without one, or a broken one).
    fn program(&self, id: &str) -> Option<&Program> {
        self.canvas.views.get(id).map(|v| &v.program).filter(|p| !p.is_empty())
    }

    /// Tiles that run now: open or focused, on screen, with a program, not stopped by an error.
    pub(crate) fn running_tiles(&self) -> Vec<String> {
        let visible = self.visible_tiles();
        let open = self.desk.expanded.as_ref().filter(|e| !e.closing).map(|e| e.id.clone());
        let mut ids: Vec<String> = open.into_iter().chain(self.play.focused.clone()).collect();
        ids.dedup();
        ids.retain(|id| visible.contains(id) && self.program(id).is_some() && self.stopped(id).is_none());
        ids
    }

    /// The tile has ticks (`every`): its menu offers autoplay.
    pub(crate) fn ticks(&self, id: &str) -> bool {
        self.program(id).is_some_and(|p| p.every.is_some())
    }

    /// Autoplay as the user set it, else the tile's default.
    pub(crate) fn autoplay_on(&self, id: &str) -> bool {
        self.canvas.keep.autoplay(id).unwrap_or_else(|| self.canvas.views.get(id).is_some_and(|v| v.autoplay))
    }

    /// Tiles that tick now, and whether the user is with each: the running ones, then those that
    /// autoplay (on screen, not on Turbo).
    fn ticking_tiles(&self) -> Vec<(String, bool)> {
        if screen_away(self.away.presence.locked(), self.away.saver_up(), self.ambient.covers()) {
            return Vec::new();
        }
        let running = self.running_tiles();
        let turbo = os_ui::look::look().turbo;
        let visible = self.visible_tiles();
        let mut auto: Vec<String> = self
            .canvas
            .views
            .keys()
            .filter(|id| !running.contains(id) && self.ticks(id) && self.stopped(id).is_none() && autoplays(self.autoplay_on(id), visible.contains(*id), turbo))
            .cloned()
            .collect();
        auto.sort();
        running.into_iter().map(|id| (id, true)).chain(auto.into_iter().map(|id| (id, false))).collect()
    }

    /// Why the tile stopped, while it is the version that failed.
    pub(crate) fn stopped(&self, id: &str) -> Option<&str> {
        let (why, at) = self.play.errors.get(id)?;
        (self.canvas.views.get(id)?.modified == *at).then_some(why.as_str())
    }

    /// A press at (x, y) on the desktop: the focused tile lets go unless the press is on it.
    pub(crate) fn play_press(&mut self, x: f32, y: f32) {
        let Some(id) = self.play.focused.clone() else { return };
        let on = self.desk.rects.iter().any(|(r, rx, ry, rw, rh)| *r == id && x >= *rx && x < rx + rw && y >= *ry && y < ry + rh);
        if !on {
            self.unfocus_tile();
        }
    }

    /// A tile was clicked: a tile with a program becomes the one the keys go to.
    pub(crate) fn focus_tile(&mut self, id: &str) {
        if self.program(id).is_some() && self.play.focused.as_deref() != Some(id) {
            self.unfocus_tile();
            self.play.focused = Some(id.to_string());
            self.play.next.remove(id);
        }
    }

    /// The focused tile lets go (its state is written). True when one was focused.
    pub(crate) fn unfocus_tile(&mut self) -> bool {
        let left = self.play.focused.take();
        // A game the user leaves pauses: its logic gets `blur` (a tile that plays by itself ignores it).
        if let Some(id) = &left {
            if self.program(id).is_some_and(|p| p.logic.is_some()) && self.stopped(id).is_none() {
                self.run_logic(id, |l, s, seed| l.key(s, BLUR, seed));
            }
        }
        let had = left.is_some();
        self.save_played(true);
        had
    }

    /// Writes changed states: all now (`all`), else at most every SAVE_EVERY.
    fn save_played(&mut self, all: bool) {
        if self.play.unsaved.is_empty() || !(all || self.play.saved.is_none_or(|t| t.elapsed() >= SAVE_EVERY)) {
            return;
        }
        for id in std::mem::take(&mut self.play.unsaved) {
            self.canvas.save_state(&id);
        }
        self.play.saved = Some(Instant::now());
    }

    /// The tile's logic, compiled once per source. An error stops the tile.
    fn logic_of(&mut self, id: &str) -> Option<&os_logic::Logic> {
        let src = self.program(id)?.logic.clone()?;
        let fresh = self.play.logic.get(id).is_none_or(|(s, _)| *s != src);
        if fresh {
            let compiled = os_logic::Logic::load(&src);
            self.play.logic.insert(id.to_string(), (src, compiled));
        }
        if let Err(e) = &self.play.logic.get(id)?.1 {
            let e = e.clone();
            self.stop_tile(id, e);
            return None;
        }
        self.play.logic.get(id)?.1.as_ref().ok()
    }

    fn stop_tile(&mut self, id: &str, why: String) {
        log::warn!("[play] {id} stopped: {why}");
        let Some(at) = self.canvas.views.get(id).map(|v| v.modified) else { return };
        self.show_caption(crate::i18n::t("tile_stopped"), &why, false, 4.0);
        self.play.errors.insert(id.to_string(), (why, at));
    }

    /// Runs logic's `key` or `tick` on a tile's state; an error stops the tile.
    fn run_logic(&mut self, id: &str, call: impl FnOnce(&os_logic::Logic, &Value, u64) -> Result<Value, String>) -> bool {
        self.play.ticks += 1;
        let n = self.play.ticks;
        let Some(state) = self.canvas.views.get(id).map(|v| v.state.clone()) else { return false };
        let Some(logic) = self.logic_of(id) else { return false };
        match call(logic, &state, seed(id, n)) {
            Ok(next) if next != state => {
                if let Some(v) = self.canvas.views.get_mut(id) {
                    v.state = next;
                }
                self.play.unsaved.insert(id.to_string());
                true
            }
            Ok(_) => false,
            Err(e) => {
                self.stop_tile(id, e);
                true
            }
        }
    }

    /// When the next tick is due (a deadline of the state loop).
    pub(crate) fn play_wake(&self) -> Option<Instant> {
        let opening = self.play.opening.as_ref().map(|o| o.at + OPEN_WINDOW);
        let ticks = self.ticking_tiles().into_iter().filter_map(|(id, _)| {
            let p = self.program(&id)?;
            let data = self.source_data(&id).cloned().unwrap_or(Value::Null);
            p.ticking(&self.canvas.views[&id].state, &data, os_genui::apps::clock_now()).then(|| self.play.next.get(&id).copied().unwrap_or_else(Instant::now))
        });
        ticks.chain(opening).min()
    }

    /// Runs the ticks that are due and follows a window a tile opened. True when a tile changed.
    pub(crate) fn tick_play(&mut self) -> bool {
        self.follow_open();
        let ticking = self.ticking_tiles();
        let lean = os_ui::look::look().tier == os_ui::look::Tier::Lean;
        let has = |id: &str| ticking.iter().any(|(t, _)| t == id);
        // Tiles that stopped ticking forget their clock, and their state is written.
        self.play.next.retain(|id, _| has(id));
        if !self.play.unsaved.iter().all(|id| has(id)) {
            self.save_played(true);
        }
        let now = Instant::now();
        let mut changed = false;
        for (id, with_user) in ticking {
            let Some(p) = self.program(&id).cloned() else { continue };
            let Some(every) = &p.every else { continue };
            let data = self.source_data(&id).cloned().unwrap_or(Value::Null);
            let clock = os_genui::apps::clock_now();
            if !p.ticking(&self.canvas.views[&id].state, &data, clock) || self.play.next.get(&id).is_some_and(|t| now < *t) {
                continue;
            }
            let dt = self.play.last.get(&id).map_or(every.ms as f32 / 1000.0, |t| now.duration_since(*t).as_secs_f32().min(1.0));
            self.play.last.insert(id.clone(), now);
            // Late ticks are not caught up: the next one is a whole interval from now.
            self.play.next.insert(id.clone(), now + Duration::from_millis(pace(every.ms, with_user, lean)));
            if !every.ops.is_empty() {
                let Some(view) = self.canvas.views.get_mut(&id) else { continue };
                let before = view.state.clone();
                match ops::apply(&mut view.state, &every.ops, &data, clock) {
                    Ok(_) => {
                        if view.state != before {
                            self.play.unsaved.insert(id.clone());
                            changed = true;
                        }
                    }
                    Err(e) => {
                        self.stop_tile(&id, format!("every: {e}"));
                        changed = true;
                        continue;
                    }
                }
            }
            if p.logic.is_some() {
                changed |= self.run_logic(&id, |l, s, seed| if l.has_tick() { l.tick(s, dt, seed) } else { Ok(s.clone()) });
            }
        }
        self.save_played(false);
        changed
    }

    /// A key without Ctrl, Alt or Super for the running tile (keys.rs asks after everything else had its
    /// turn). True when taken.
    pub(crate) fn play_key(&mut self, key: &str) -> bool {
        let ids = self.running_tiles();
        let running: Vec<(&str, &Program)> = ids.iter().filter_map(|id| Some((id.as_str(), self.program(id)?))).collect();
        let Some((id, name)) = os_genui::program::route(&running, key, false).map(|(id, n)| (id.to_string(), n)) else { return false };
        let Some(ops) = self.program(&id).and_then(|p| p.keys.iter().find(|(k, _)| *k == name)).map(|(_, ops)| ops.clone()) else { return false };
        if !ops.is_empty() {
            self.apply_ops(&id, &format!("{id}#key-{name}"), &ops);
        }
        if self.program(&id).is_some_and(|p| p.logic.is_some()) {
            self.run_logic(&id, |l, s, seed| l.key(s, &name, seed));
        }
        // A key may start a paused tile: it ticks from now.
        self.play.next.remove(&id);
        true
    }

    /// A tile's own key (`{"key": k}`, ops.rs) for its logic: the tile becomes the one the user is
    /// with, and ticks from now. False when it has no logic.
    pub(crate) fn play_logic_key(&mut self, id: &str, name: &str) -> bool {
        if !self.program(id).is_some_and(|p| p.logic.is_some()) {
            return false;
        }
        self.focus_tile(id);
        if self.stopped(id).is_none() {
            self.run_logic(id, |l, s, seed| l.key(s, name, seed));
        }
        self.play.next.remove(id);
        true
    }

    /// A tile opened a window (launch, open): the next new window is followed (`follow_open`).
    pub(crate) fn expect_window(&mut self) {
        let before = self.ws.active.view().windows.into_iter().map(|w| w.address).collect();
        self.play.opening = Some(Opening { at: Instant::now(), before });
    }

    /// The window rule for what tiles open: on the workspace on screen it floats, centred; on another
    /// workspace, that workspace comes up.
    fn follow_open(&mut self) {
        let Some(o) = &self.play.opening else { return };
        if o.at.elapsed() > OPEN_WINDOW {
            self.play.opening = None;
            return;
        }
        let view = self.ws.active.view();
        let Some(w) = view.windows.iter().find(|w| !o.before.contains(&w.address)) else { return };
        self.play.opening = None;
        match window_rule(w, self.ws.active.id) {
            Some(cmds) => {
                std::thread::spawn(move || {
                    for c in cmds {
                        let _ = std::process::Command::new("hyprctl")
                            .args(["dispatch", &c])
                            .stdin(std::process::Stdio::null())
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status();
                    }
                });
            }
            None => crate::hyprws::focus_window(w),
        }
    }
}

/// What the window rule dispatches for a new window: float and centre it when it opened on the
/// workspace on screen (`active`); None when it opened elsewhere (that workspace comes up instead).
fn window_rule(w: &crate::hyprws::Win, active: Option<i64>) -> Option<Vec<String>> {
    if active.is_some_and(|a| a != w.ws) {
        return None;
    }
    if !(w.address.len() > 2 && w.address.len() <= 20 && w.address.starts_with("0x") && w.address[2..].bytes().all(|b| b.is_ascii_hexdigit())) {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    if !w.floating {
        out.push(format!("hl.dsp.window.float({{ window = \"address:{}\", action = \"set\" }})", w.address));
    }
    out.push(format!("hl.dsp.window.center({{ window = \"address:{}\" }})", w.address));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(address: &str, ws: i64, floating: bool) -> crate::hyprws::Win {
        crate::hyprws::Win { address: address.into(), class: "foot".into(), title: String::new(), ws, monitor: 0, rect: (0.0, 0.0, 0.0, 0.0), floating, focus: 0 }
    }

    #[test]
    fn autoplay_keeps_to_the_screen_and_the_pace() {
        assert!(autoplays(true, true, false));
        assert!(!autoplays(true, false, false), "offscreen, under a window or on another workspace: paused");
        assert!(!autoplays(true, true, true), "Turbo stops it");
        assert!(!autoplays(false, true, false), "turned off in its menu");
        // Full keeps the tile's own rate; Lean halves an autoplaying tile's (at least 250 ms), not the one in use.
        assert_eq!(pace(120, false, false), 120);
        assert_eq!(pace(120, false, true), 250);
        assert_eq!(pace(400, false, true), 800);
        assert_eq!(pace(120, true, true), 120);
        assert!(AMBIENT_KITS.contains(&"life") && !AMBIENT_KITS.contains(&"snake"));
        // Locked, under the screensaver or the ambient face: nothing ticks, not even the tile in use.
        assert!(screen_away(true, false, false) && screen_away(false, true, false) && screen_away(false, false, true));
        assert!(!screen_away(false, false, false));
    }

    #[test]
    fn a_window_a_tile_opens_floats_here_or_brings_its_workspace() {
        let here = window_rule(&win("0x1f", 2, false), Some(2)).unwrap();
        assert_eq!(here, [
            "hl.dsp.window.float({ window = \"address:0x1f\", action = \"set\" })",
            "hl.dsp.window.center({ window = \"address:0x1f\" })",
        ]);
        assert_eq!(window_rule(&win("0x1f", 2, true), Some(2)).unwrap().len(), 1, "already floating: centred only");
        assert!(window_rule(&win("0x1f", 3, false), Some(2)).is_none(), "another workspace comes up");
        assert!(window_rule(&win("0x1\" }) hl.dsp.exec_cmd(\"x", 2, false), Some(2)).unwrap().is_empty());
    }

    #[test]
    fn seeds_differ_by_tile_and_tick() {
        assert_eq!(seed("snake", 3), seed("snake", 3));
        assert_ne!(seed("snake", 3), seed("snake", 4));
        assert_ne!(seed("snake", 3), seed("life", 3));
    }
}
