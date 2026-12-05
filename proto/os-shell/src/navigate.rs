//! Going to a window from the shell: the workspace card's window list, the window switcher (Alt+Tab), the
//! dock's instance list and shelf, the overview and the doorbell.
//!
//! - **No pointer warp.** Hyprland's focus dispatch switches to the window's workspace, focuses the
//!   window and warps the pointer to its middle. On the Hyper-V machine the pointer is an absolute
//!   device: the next pointer event puts it back where the hand is, over the spot the card covered, and
//!   follow_mouse hands the focus to the window under it there (the top tile, often the terminal). So the
//!   navigation is one `eval` that turns `cursor.no_warps` on around the focus dispatch and back to what
//!   it was: the pointer stays where it is, and the keyboard focus binds keep their warps.
//! - **Nothing takes the focus back.** A closing shell surface (the card, the overview) gives its input
//!   region back a frame or more later; Hyprland then re-reads the window under the still pointer with
//!   the travel of the hand before the click, and follow_mouse would focus it. For `GUARD_MS` the
//!   follow_mouse threshold is out of reach, then the user's own comes back: from then on the window
//!   under the pointer takes the focus only when the pointer moves.
//! - **Focus bloom.** The window gets a soft agent-blue glow under it: Hyprland's drop shadow, transparent
//!   at rest (hyprland.lua), coloured for the focused window for a moment. It fades in fast, holds, then
//!   fades out slowly (the `fadeShadow` animation, re-timed for each half). Reduce motion: a still glow
//!   that goes after `STILL_MS`. Turbo has no shadows: no bloom.
//!
//! The compositor runs the whole sequence (`hl.timer`), so a shell that goes away mid-way leaves nothing
//! behind: one `eval` per navigation, nothing at rest.
/// The bloom's fade-in, hold and fade-out (ms), and how long the still bloom stays (reduce motion).
pub(crate) const FADE_IN_MS: u64 = 120;
pub(crate) const HOLD_MS: u64 = 180;
pub(crate) const FADE_OUT_MS: u64 = 700;
pub(crate) const STILL_MS: u64 = 600;
/// How long after a navigation follow_mouse ignores the pointer (the card and the overview are gone by then).
pub(crate) const GUARD_MS: u64 = 800;
/// The follow_mouse threshold (px of travel) while the guard holds.
const OUT_OF_REACH: u32 = 100_000;
/// The bloom's colour: the agent's blue (presence.rs, the orb) at 40%, and the same blue fully
/// transparent (the shadow's colour at rest, as hyprland.lua sets it).
pub(crate) const BLOOM_ON: &str = "rgba(2f5bff66)";
pub(crate) const BLOOM_OFF: &str = "rgba(2f5bff00)";

/// How the bloom moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Bloom {
    /// Fades in, holds, fades out.
    Fluid,
    /// Reduce motion: shows still, then goes.
    Still,
    /// Turbo (no shadows): only the focus.
    Off,
}

impl Bloom {
    pub(crate) fn current() -> Self {
        let look = os_ui::look::look();
        if look.turbo {
            Bloom::Off
        } else if look.reduce_motion {
            Bloom::Still
        } else {
            Bloom::Fluid
        }
    }

    /// The fade that brings the colour (ms; None: no animation), when the colour goes again (ms after
    /// the navigation) and the fade that takes it (ms; None: no animation). None for no bloom.
    pub(crate) fn timing(self) -> Option<(Option<u64>, u64, Option<u64>)> {
        match self {
            Bloom::Fluid => Some((Some(FADE_IN_MS), FADE_IN_MS + HOLD_MS, Some(FADE_OUT_MS))),
            Bloom::Still => Some((None, STILL_MS, None)),
            Bloom::Off => None,
        }
    }
}

/// `0x` + 1-16 hex digits (the `0x` may be missing); anything else could not go into Lua safely.
fn address(raw: &str) -> Option<String> {
    let hex = raw.strip_prefix("0x").unwrap_or(raw);
    (!hex.is_empty() && hex.len() <= 16 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| format!("0x{}", hex.to_ascii_lowercase()))
}

fn shadow_color(color: &str) -> String {
    format!("hl.config({{ decoration = {{ shadow = {{ color = \"{color}\" }} }} }})")
}

/// The `fadeShadow` animation over `ms` on the calm curve (speed is in 100 ms units), or none at all.
fn fade(ms: Option<u64>) -> String {
    match ms {
        Some(ms) => format!("hl.animation({{ leaf = \"fadeShadow\", enabled = true, speed = {}, bezier = \"os-calm\" }})", ms as f32 / 100.0),
        None => "hl.animation({ leaf = \"fadeShadow\", enabled = false })".into(),
    }
}

/// Runs `body` `ms` after the navigation, unless a newer navigation came meanwhile (`OS_NAV` counts them).
fn later(ms: u64, body: &str) -> String {
    format!("hl.timer(function() if OS_NAV == n then {body} end end, {{ timeout = {ms}, type = \"oneshot\" }})")
}

/// The Lua of one navigation to `address` (`hyprctl eval`), in this order: the timers that end it (made
/// first, so a compositor without them refuses the whole call before anything changed), the follow_mouse
/// guard, the bloom's colour (the window takes it as it is focused), then the switch and the focus in
/// one dispatch with the warp off. None for anything but a window address.
pub(crate) fn lua(address_raw: &str, bloom: Bloom) -> Option<String> {
    let addr = address(address_raw)?;
    let mut parts = vec!["OS_NAV = (OS_NAV or 0) + 1 local n = OS_NAV".to_string()];
    let timing = bloom.timing();
    if let Some((_, off_at, fade_out)) = timing {
        let off = match fade_out {
            Some(_) => format!("{} {}", fade(fade_out), shadow_color(BLOOM_OFF)),
            None => shadow_color(BLOOM_OFF),
        };
        parts.push(later(off_at, &off));
    }
    parts.push(later(GUARD_MS, "if OS_NAV_FMT ~= nil then hl.config({ input = { follow_mouse_threshold = OS_NAV_FMT } }) OS_NAV_FMT = nil end"));
    parts.push(format!(
        "if OS_NAV_FMT == nil then OS_NAV_FMT = hl.get_config(\"input.follow_mouse_threshold\") or 0 end \
         hl.config({{ input = {{ follow_mouse_threshold = {OUT_OF_REACH} }} }})"
    ));
    if let Some((fade_in, _, _)) = timing {
        parts.push(format!("{} {}", fade(fade_in), shadow_color(BLOOM_ON)));
    }
    parts.push(format!(
        "local w = hl.get_config(\"cursor.no_warps\") if w == nil then w = false end \
         hl.config({{ cursor = {{ no_warps = true }} }}) \
         local ok, e = pcall(hl.dispatch, hl.dsp.focus({{ window = \"address:{addr}\" }})) \
         hl.config({{ cursor = {{ no_warps = w }} }}) \
         if not ok then error(e) end"
    ));
    Some(parts.join(" "))
}

/// Goes to the window at `address` (switches workspace, focuses, blooms) off the UI thread. When the
/// compositor refuses the `eval` (an older Hyprland), the plain focus dispatch runs instead.
pub(crate) fn go(address_raw: &str) {
    let Some(code) = lua(address_raw, Bloom::current()) else {
        log::warn!("[nav] not a window address: {address_raw:?}");
        return;
    };
    let fallback = crate::apps::focus_dispatch(address_raw);
    let addr = address_raw.to_string();
    std::thread::spawn(move || {
        let said = crate::hyprws::request(&format!("eval {code}")).unwrap_or_default();
        if said.trim() == "ok" {
            // The prism's ring and split along the window's border, with the bloom under it (cue.rs).
            crate::cue::window(&addr, crate::cue::Cue::Focus);
            return;
        }
        log::warn!("[nav] eval: {}", said.trim());
        if let Some(d) = fallback {
            if crate::hyprws::request(&format!("dispatch {d}")).map(|r| r.trim() == "ok") != Some(true) {
                log::warn!("[nav] focus window failed");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The bloom from the click to rest.
    fn bloom_length(bloom: Bloom) -> Duration {
        Duration::from_millis(bloom.timing().map_or(0, |(_, off, out)| off + out.unwrap_or(0)))
    }

    fn at(lua: &str, what: &str) -> usize {
        lua.find(what).unwrap_or_else(|| panic!("{what} not in {lua}"))
    }

    #[test]
    fn only_window_addresses_reach_lua() {
        for bad in ["", "0x", "zz", "0x1\" }) hl.exec_cmd(\"x", "0x12345678901234567", "address:0x1"] {
            assert!(lua(bad, Bloom::Fluid).is_none(), "{bad:?}");
        }
        let l = lua("557401846B60", Bloom::Off).unwrap();
        assert!(l.contains(r#"hl.dsp.focus({ window = "address:0x557401846b60" })"#), "{l}");
    }

    #[test]
    fn the_focus_never_warps_the_pointer() {
        for bloom in [Bloom::Fluid, Bloom::Still, Bloom::Off] {
            let l = lua("0x1f", bloom).unwrap();
            // The warp goes off before the dispatch and comes back after it, failed or not.
            let (off, focus, back, raise) = (at(&l, "no_warps = true"), at(&l, "hl.dsp.focus"), at(&l, "no_warps = w"), at(&l, "error(e)"));
            assert!(off < focus && focus < back && back < raise, "{l}");
            assert!(l.contains("pcall(hl.dispatch"), "{l}");
            // One dispatch switches and focuses; nothing moves the cursor or switches on its own.
            assert_eq!(l.matches("hl.dsp.").count(), 1, "{l}");
            for warp in ["cursor.move", "move_cursor", "movecursor", "warp_on", "workspace ="] {
                assert!(!l.contains(warp), "{warp} in {l}");
            }
        }
    }

    #[test]
    fn follow_mouse_waits_and_comes_back() {
        for bloom in [Bloom::Fluid, Bloom::Still, Bloom::Off] {
            let l = lua("0x1f", bloom).unwrap();
            // The release is scheduled before the guard goes up, and the guard before the focus.
            let release = at(&l, &format!("timeout = {GUARD_MS}"));
            let guard = at(&l, &format!("follow_mouse_threshold = {OUT_OF_REACH}"));
            assert!(release < guard && guard < at(&l, "hl.dsp.focus"), "{l}");
            // The user's own threshold is kept once (a second navigation inside the guard keeps it) and put back.
            assert!(l.contains("if OS_NAV_FMT == nil then OS_NAV_FMT = hl.get_config(\"input.follow_mouse_threshold\")"), "{l}");
            assert!(l.contains("follow_mouse_threshold = OS_NAV_FMT } }) OS_NAV_FMT = nil"), "{l}");
            // Every timer stands down for a newer navigation.
            assert_eq!(l.matches("hl.timer(").count(), l.matches("if OS_NAV == n then").count());
            // Nothing runs before the timers are made except the counter.
            assert!(at(&l, "hl.timer(") < at(&l, "hl.config("), "{l}");
        }
        assert!(GUARD_MS >= FADE_IN_MS + HOLD_MS && GUARD_MS <= 1000);
    }

    #[test]
    fn the_bloom_fades_in_fast_holds_and_fades_out_slowly() {
        assert_eq!(Bloom::Fluid.timing(), Some((Some(120), 300, Some(700))));
        let l = lua("0x1f", Bloom::Fluid).unwrap();
        // The colour goes on with a 120 ms fade, before the focus (the window takes it as it is focused).
        let on = format!(r#"hl.animation({{ leaf = "fadeShadow", enabled = true, speed = 1.2, bezier = "os-calm" }}) {}"#, shadow_color(BLOOM_ON));
        assert!(at(&l, &on) < at(&l, "hl.dsp.focus"), "{l}");
        // It goes off 300 ms later (fade-in and hold) with a 700 ms fade.
        let off = format!(
            r#"hl.timer(function() if OS_NAV == n then hl.animation({{ leaf = "fadeShadow", enabled = true, speed = 7, bezier = "os-calm" }}) {} end end, {{ timeout = 300, type = "oneshot" }})"#,
            shadow_color(BLOOM_OFF)
        );
        assert!(l.contains(&off), "{l}");
        // About a second from the click to rest; the fade-out within 600-900 ms.
        assert_eq!(bloom_length(Bloom::Fluid), Duration::from_millis(1000));
        assert!((600..=900).contains(&FADE_OUT_MS) && FADE_IN_MS <= 150);
    }

    #[test]
    fn reduce_motion_shows_a_still_bloom_and_turbo_none() {
        let l = lua("0x1f", Bloom::Still).unwrap();
        assert!(l.contains(&format!(r#"hl.animation({{ leaf = "fadeShadow", enabled = false }}) {}"#, shadow_color(BLOOM_ON))), "{l}");
        assert!(l.contains(&format!(r#"if OS_NAV == n then {} end end, {{ timeout = 600, type = "oneshot" }})"#, shadow_color(BLOOM_OFF))), "{l}");
        assert_eq!(l.matches("hl.animation(").count(), 1, "{l}");
        assert_eq!(bloom_length(Bloom::Still), Duration::from_millis(600));
        let l = lua("0x1f", Bloom::Off).unwrap();
        assert!(!l.contains("shadow") && !l.contains("hl.animation"), "{l}");
        assert_eq!(bloom_length(Bloom::Off), Duration::ZERO);
    }

    #[test]
    fn the_bloom_colours_are_the_agent_blue() {
        // presence.rs lights a driven window's border in the same blue.
        assert!(BLOOM_ON.starts_with("rgba(2f5bff") && BLOOM_OFF == "rgba(2f5bff00)");
        // hyprland.lua keeps the shadow at the transparent colour at rest, for the active and the
        // inactive windows alike (an unset inactive colour would follow the bloom to every window), and
        // the shadow on where the bloom can show.
        let conf = include_str!("../../../image/rootfs/etc/os/hypr/hyprland.lua");
        assert!(conf.contains(&format!("color = \"{BLOOM_OFF}\"")), "hyprland.lua: shadow color at rest");
        assert!(conf.contains(&format!("color_inactive = \"{BLOOM_OFF}\"")), "hyprland.lua: shadow color_inactive at rest");
        assert!(conf.contains("leaf = \"fadeShadow\""), "hyprland.lua: fadeShadow");
    }
}
