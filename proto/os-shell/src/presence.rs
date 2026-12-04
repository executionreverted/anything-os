//! Agent presence (docs/tasks/ai-surface.md 7): whatever the agent's running tool call works on glows.
//!
//! - **Tiles.** A call whose arguments name a tile (`rawInput.id`) lights the tile's edge: a short 1 px
//!   run of light travels around it (desktop.rs). Full moves it on vsync; Lean steps it at 8 fps on the
//!   shared ticker. The ghost of a tile being built (live.rs) carries the same light.
//! - **Windows.** A call that names an open window (`rawInput.address`, os-mcp's window tools) gets a
//!   light gradient on that window's border from Hyprland (`set_prop` on the window), put back to the
//!   theme's border colours when the call ends.
//! - **The field.** The backdrop's light leans toward the tile or window (backdrop_client.rs `focus`).
//!
//! Everything stops the moment the call ends (`completed` or `failed`), and when the agent rests.
use crate::Shell;
use gpui::{div, prelude::*, px, AnyElement, Rgba};
use serde_json::Value;
use std::time::Instant;

/// What a running tool call works on.
#[derive(Clone, PartialEq, Debug)]
pub enum Target {
    Tile(String),
    /// A Hyprland window address (0x + hex).
    Window(String),
}

/// The running tool calls that target something, by ACP tool call id.
#[derive(Default)]
pub struct Presence {
    calls: Vec<(String, Target)>,
    /// When the first of them started: the edge light's clock.
    since: Option<Instant>,
}

/// One lap of the edge light, in seconds, and its Lean steps per lap (at 8 fps).
const LAP_S: f32 = 2.5;
const LEAN_STEPS: u64 = 20;
/// The light's length as a share of the edge (at most `TRAIL_MAX` px), drawn as this many pieces
/// fading from the head.
const TRAIL: f32 = 0.22;
const TRAIL_MAX: f32 = 280.0;
const PIECES: usize = 8;
/// Window border while the agent drives it (the agent's blue, the same in every theme), and the theme's border it returns to.
const WINDOW_LIT: &str = "rgba(2f5bffee) rgba(5c83ff55) 45deg";

impl Presence {
    /// Tiles the agent is working on.
    pub fn tiles(&self) -> impl Iterator<Item = &str> {
        self.calls.iter().filter_map(|(_, t)| match t {
            Target::Tile(id) => Some(id.as_str()),
            Target::Window(_) => None,
        })
    }

    /// The first target of the running calls (the one the field leans toward).
    pub fn first(&self) -> Option<&Target> {
        self.calls.first().map(|(_, t)| t)
    }

    /// When the running calls began (the edge light's clock).
    pub fn since(&self) -> Option<Instant> {
        self.since
    }

    /// The edge light's step at 8 fps while a tile glows (the ticker redraws on each new step).
    pub fn step(&self) -> Option<u64> {
        self.tiles().next()?;
        self.since.map(|s| (s.elapsed().as_secs_f32() * 8.0) as u64)
    }

    fn start(&mut self, call: String, target: Target) {
        if self.calls.is_empty() {
            self.since = Some(Instant::now());
        }
        if let Target::Window(addr) = &target {
            light_window(addr, true);
        }
        self.calls.push((call, target));
    }

    /// Ends the calls with this id (every call with `None`), putting their windows back.
    fn end(&mut self, call: Option<&str>) -> bool {
        let before = self.calls.len();
        self.calls.retain(|(id, t)| {
            let ends = call.map_or(true, |c| c == id);
            if let (true, Target::Window(addr)) = (ends, t) {
                light_window(addr, false);
            }
            !ends
        });
        if self.calls.is_empty() {
            self.since = None;
        }
        self.calls.len() != before
    }
}

/// A window address as os-mcp's window tools take it (0x + 1-16 hex digits), lowercased; anything
/// else is not a window (and could not be put into a Hyprland dispatch safely).
fn address(raw: &str) -> Option<String> {
    let a = raw.trim().to_lowercase();
    let hex = a.strip_prefix("0x")?;
    (!hex.is_empty() && hex.len() <= 16 && hex.chars().all(|c| c.is_ascii_hexdigit())).then_some(a)
}

fn hex(c: Rgba) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("rgba({:02x}{:02x}{:02x}{:02x})", b(c.r), b(c.g), b(c.b), b(c.a))
}

/// The Hyprland dispatches that light a window's border (`on`) or give it the theme's border again.
fn window_dispatches(addr: &str, on: bool) -> [String; 2] {
    let (active, inactive) = if on {
        (WINDOW_LIT.to_string(), WINDOW_LIT.to_string())
    } else {
        (hex(os_ui::style::edge_lit()), hex(os_ui::style::edge()))
    };
    let set = |prop: &str, value: &str| format!("hl.dsp.window.set_prop({{ prop = \"{prop}\", value = \"{value}\", window = \"address:{addr}\" }})");
    [set("active_border_color", &active), set("inactive_border_color", &inactive)]
}

/// Runs the border dispatches off the UI thread.
fn light_window(addr: &str, on: bool) {
    let dispatches = window_dispatches(addr, on);
    std::thread::spawn(move || {
        for d in dispatches {
            match std::process::Command::new("hyprctl").args(["dispatch", &d]).output() {
                Ok(out) if !out.stdout.starts_with(b"ok") && !out.stdout.is_empty() => {
                    log::warn!("[presence] {d}: {}", String::from_utf8_lossy(&out.stdout).trim());
                }
                Err(e) => log::warn!("[presence] hyprctl: {e}"),
                _ => {}
            }
        }
    });
}

impl Shell {
    /// A tool_call or tool_call_update: a call that names a tile or an open window starts glowing it;
    /// a finished call stops.
    pub(crate) fn note_presence(&mut self, u: &Value) {
        let call = u["toolCallId"].as_str().unwrap_or_default().to_string();
        if matches!(u["status"].as_str(), Some("completed" | "failed")) {
            self.desk.agent.end(Some(&call));
            return;
        }
        let input = &u["rawInput"];
        let target = match (input["id"].as_str(), input["address"].as_str().and_then(address)) {
            (Some(id), _) if self.canvas.views.contains_key(id) => Target::Tile(id.to_string()),
            (_, Some(addr)) => Target::Window(addr),
            _ => return,
        };
        if self.desk.agent.calls.iter().any(|(c, t)| *c == call && *t == target) {
            return;
        }
        self.desk.agent.end(Some(&call));
        self.desk.agent.start(call, target);
    }

    /// The agent rests (its turn ended, broke off or it went away): nothing glows any more.
    pub(crate) fn presence_rest(&mut self) -> bool {
        self.desk.agent.end(None)
    }

    /// Where the edge light's head is on its lap (0..1): continuous on Full, in 8 fps steps on Lean.
    pub(crate) fn edge_phase(&self, since: Instant) -> f32 {
        let t = since.elapsed().as_secs_f32();
        if os_ui::look::look().turbo {
            // Turbo: a lit edge that does not travel.
            0.0
        } else if self.desk.motion.mode.lean {
            ((t * 8.0) as u64 % LEAN_STEPS) as f32 / LEAN_STEPS as f32
        } else {
            (t / LAP_S).fract()
        }
    }
}

/// The straight runs of a rounded rect's edge (w × h, corner radius r), clockwise from the top-left
/// corner: start, direction and length. The light skips the corners.
fn runs(w: f32, h: f32, r: f32) -> [((f32, f32), (f32, f32), f32); 4] {
    let (lw, lh) = ((w - 2.0 * r).max(0.0), (h - 2.0 * r).max(0.0));
    [((r, 0.0), (1.0, 0.0), lw), ((w - 1.0, r), (0.0, 1.0), lh), ((w - r, h - 1.0), (-1.0, 0.0), lw), ((0.0, h - r), (0.0, -1.0), lh)]
}

/// 1 px rects (x, y, w, h, relative to the rect) covering edge positions `from..to` (px along the
/// runs, wrapping around).
fn edge_span(w: f32, h: f32, r: f32, from: f32, to: f32) -> Vec<(f32, f32, f32, f32)> {
    let runs = runs(w, h, r);
    let lap: f32 = runs.iter().map(|r| r.2).sum();
    let mut out = Vec::new();
    if lap <= 0.0 {
        return out;
    }
    let mut at = from.rem_euclid(lap);
    let mut left = (to - from).clamp(0.0, lap);
    // A span crosses at most all four runs and comes back onto the first.
    for _ in 0..5 {
        if left <= 0.01 {
            break;
        }
        let mut start = 0.0;
        for &((sx, sy), (dx, dy), len) in &runs {
            if at < start + len {
                let off = at - start;
                let take = (len - off).min(left);
                let (x0, y0) = (sx + dx * off, sy + dy * off);
                let (x1, y1) = (x0 + dx * take, y0 + dy * take);
                out.push((x0.min(x1), y0.min(y1), (x1 - x0).abs().max(1.0), (y1 - y0).abs().max(1.0)));
                left -= take;
                at = (at + take) % lap;
                break;
            }
            start += len;
        }
    }
    out
}

/// The edge light on a rect (screen px): its head at `phase` of the lap, a trail fading behind it.
pub(crate) fn edge_light((x, y, w, h): (f32, f32, f32, f32), phase: f32, ink: Rgba) -> Vec<AnyElement> {
    let r = os_ui::style::RADIUS;
    let lap: f32 = runs(w, h, r).iter().map(|r| r.2).sum();
    let trail = (lap * TRAIL).min(TRAIL_MAX);
    let head = phase * lap;
    let piece = trail / PIECES as f32;
    (0..PIECES)
        .flat_map(|k| {
            let alpha = 0.9 * (1.0 - k as f32 / PIECES as f32);
            let to = head - k as f32 * piece;
            edge_span(w, h, r, to - piece, to).into_iter().map(move |(px_, py, pw, ph)| {
                div().absolute().left(px(x + px_)).top(px(y + py)).w(px(pw)).h(px(ph)).bg(Rgba { a: ink.a * alpha, ..ink }).into_any_element()
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edge_light_follows_the_edge() {
        // 100 × 60 with r 10: runs of 80, 40, 80, 40.
        let top = edge_span(100.0, 60.0, 10.0, 5.0, 25.0);
        assert_eq!(top, vec![(15.0, 0.0, 20.0, 1.0)]);
        // Across the top-right corner onto the right edge.
        let corner = edge_span(100.0, 60.0, 10.0, 70.0, 90.0);
        assert_eq!(corner, vec![(80.0, 0.0, 10.0, 1.0), (99.0, 10.0, 1.0, 10.0)]);
        // Wrapping from the left edge back onto the top.
        let wrap = edge_span(100.0, 60.0, 10.0, 230.0, 250.0);
        assert_eq!(wrap, vec![(0.0, 10.0, 1.0, 10.0), (10.0, 0.0, 10.0, 1.0)]);
        // One rect per piece, two where a piece turns a corner.
        let n = edge_light((0.0, 0.0, 400.0, 200.0), 0.5, os_ui::style::text()).len();
        assert!((PIECES..=PIECES + 2).contains(&n), "{n}");
    }

    #[test]
    fn window_dispatches_name_only_real_addresses() {
        assert_eq!(address(" 0x55D0C3A1B2C0 ").as_deref(), Some("0x55d0c3a1b2c0"));
        for bad in ["", "0x", "55d0", "0x1\" }) hl.dsp.exec_cmd(\"x", "address:0x1"] {
            assert!(address(bad).is_none(), "{bad:?}");
        }
        let [active, inactive] = window_dispatches("0x1f", true);
        assert_eq!(active, r#"hl.dsp.window.set_prop({ prop = "active_border_color", value = "rgba(2f5bffee) rgba(5c83ff55) 45deg", window = "address:0x1f" })"#);
        assert!(inactive.contains(r#"prop = "inactive_border_color""#));
        let [active, inactive] = window_dispatches("0x1f", false);
        // The theme's seams again (whatever the theme is).
        assert!(active.contains(&hex(os_ui::style::edge_lit())) && inactive.contains(&hex(os_ui::style::edge())), "{active} {inactive}");
    }
}
