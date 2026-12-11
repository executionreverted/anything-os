//! The room above the dock, and the compact density of short screens.
//!
//! Every panel above the dock (the Island's segments, the conversation standing on them) shares one
//! room: the screen less the top bar, the air under it and the dock's band,
//!
//!   panel_room = screen_h - BAR_H (56) - BAR_GAP (20) - band (112 at dock scale 1.0, dockscale.rs `zone`)
//!
//! held to what the dock surface has above its band at the default size (`MAX_ROOM`, 648). BAR_GAP is
//! the air the desktop grid keeps under the bar (desktop.rs TOP 76). The dock surface is the band plus
//! the room (`surface_fit`), so on a short screen it stops 20 px under the bar instead of reaching over
//! it (a 760 px surface on a 768 px screen stood at y = 8, over the bar's strip and its input).
//!
//! A panel standing on the closed dock gives up the few px the dock rises over its band
//! (`dockscale::rise`), and a detached one its gap too (`stand`). The Island holds every segment to
//! what is left of the room above the ones under it (island.rs `fit`), so nothing it draws reaches the
//! bar; each panel sizes its own content to `Shell::stand_h` and scrolls past it.
//!
//! Compact: below `COMPACT_ROOM` the panels take the compact density (os_ui::style::compact): smaller
//! rows, pads, gaps and keys, the text at its size. The line is the launcher's full height standing on
//! the dock (verbui.rs H 620, `compact_for`): a screen that cannot hold the tallest panel as designed
//! gets the denser one. At dock scale 1.0 that is every screen 800 px tall or less (1366x768,
//! 1280x720, 1024x768, 1280x800 are compact; 1920x1080, 1440x900 and 1600x900 are not). Widths need no
//! breakpoint: every panel is already as wide as the screen allows (`min(vw - margin, W)`) and the bar
//! folds its labels by itself (topbar.rs).
use crate::dockscale::{self, SURFACE_DEFAULT, ZONE_DEFAULT};
use crate::topbar::BAR_H;
use os_ui::style::GRID;
use std::sync::atomic::{AtomicBool, Ordering};

/// The air between the bar and anything under it: the desktop grid's top less the bar.
pub(crate) const BAR_GAP: f32 = crate::desktop::TOP - BAR_H;
/// The most room the dock surface ever has above its band (its height at the default size less the band).
pub(crate) const MAX_ROOM: f32 = SURFACE_DEFAULT - ZONE_DEFAULT;
/// The launcher's full height (verbui.rs `H`): a room that cannot hold it standing on the dock is compact.
pub(crate) const COMPACT_ROOM: f32 = crate::verbui::H;

/// The room above the dock's `band` on a screen `screen_h` tall.
pub(crate) fn panel_room(screen_h: f32, band: f32) -> f32 {
    (screen_h - BAR_H - BAR_GAP - band).min(MAX_ROOM).max(0.0)
}

/// The dock surface's height at dock scale `pct` on a screen `screen_h` tall: its band and the room.
/// Never taller than `dockscale::surface_h`, and never up to the bar.
pub(crate) fn surface_fit(pct: u8, screen_h: f32) -> f32 {
    let band = dockscale::zone(pct);
    band + panel_room(screen_h, band)
}

/// The tallest a panel standing on the closed dock may be in `room`: less the dock's rise over its
/// band, and a detached panel's gap, in whole grid steps (the Island snaps heights up to the grid).
pub(crate) fn stand(room: f32, detached: bool) -> f32 {
    let gap = if detached { crate::island::DETACH } else { 0.0 };
    ((room - dockscale::rise() - gap).max(0.0) / GRID).floor() * GRID
}

/// The Island's reach in `room`: how high its stack may rise above the dock's bottom edge.
pub(crate) fn reach(room: f32, band: f32) -> f32 {
    room + band - dockscale::DOCK_MARGIN
}

/// Whether a screen with `room` above the dock takes the compact density: the launcher cannot stand
/// on the dock at its full height.
pub(crate) fn compact_for(room: f32) -> bool {
    stand(room, false) < COMPACT_ROOM
}

/// The density the panels are drawn at now (set by the dock each frame from the screen it is on).
static COMPACT: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_compact(on: bool) {
    COMPACT.store(on, Ordering::Relaxed);
}

pub(crate) fn compact() -> bool {
    COMPACT.load(Ordering::Relaxed)
}

/// A row height, pad, gap or key size `v` at the current density.
pub(crate) fn dense(v: f32) -> f32 {
    if compact() {
        os_ui::style::compact(v)
    } else {
        v
    }
}

impl crate::Shell {
    /// The screen's height (the desktop's view), or a tall screen before the first frame.
    pub(crate) fn screen_h(&self) -> f32 {
        if self.desk.view_h > 0.0 {
            self.desk.view_h
        } else {
            1000.0
        }
    }

    /// The room above the dock now.
    pub(crate) fn panel_room(&self) -> f32 {
        panel_room(self.screen_h(), dockscale::zone_now())
    }

    /// The tallest a panel standing on the closed dock may be now (`detached`: with its gap).
    pub(crate) fn stand_h(&self, detached: bool) -> f32 {
        stand(self.panel_room(), detached)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREENS: [f32; 5] = [720.0, 768.0, 800.0, 900.0, 1080.0];
    const SCALES: [u8; 3] = [75, 100, 150];

    #[test]
    fn the_room_is_the_screen_less_the_bar_its_air_and_the_band() {
        assert_eq!(BAR_GAP, 20.0);
        assert_eq!(panel_room(768.0, 112.0), 768.0 - 56.0 - 20.0 - 112.0);
        assert_eq!(panel_room(800.0, 112.0), 612.0);
        assert_eq!(panel_room(900.0, 112.0), 712.0_f32.min(MAX_ROOM));
        assert_eq!(panel_room(1080.0, 112.0), MAX_ROOM, "a tall screen: the dock surface's room");
        assert_eq!(panel_room(100.0, 112.0), 0.0);
        for h in SCREENS {
            for pct in SCALES {
                // The scale the screen lets the dock take (dockscale.rs `cap`).
                let pct = dockscale::effective(pct, h);
                let band = dockscale::zone(pct);
                let room = panel_room(h, band);
                assert!(room <= h - BAR_H - BAR_GAP - band, "{h} {pct}");
                assert!(room <= MAX_ROOM && room > 400.0, "{h} {pct}: {room}");
                // The dock surface: never past its own height, never up to the bar.
                let surface = surface_fit(pct, h);
                assert!(surface <= dockscale::surface_h(pct), "{h} {pct}");
                assert!(h - surface >= BAR_H + BAR_GAP, "{h} {pct}: the surface's top at {}", h - surface);
                assert_eq!(surface - band, room);
            }
        }
        // 768 px: the 1.5 dock is held to 1.05 by the cap; its band is 117.
        assert_eq!(dockscale::effective(150, 768.0), 105);
        assert_eq!(panel_room(768.0, dockscale::zone(105)), 768.0 - 76.0 - 117.0);
        // Where the surface was 760 px tall on every screen, a 768 px screen now has 692 of it.
        assert_eq!(surface_fit(100, 768.0), 692.0);
        assert_eq!(surface_fit(100, 1080.0), dockscale::SURFACE_DEFAULT);
        assert_eq!(surface_fit(150, 1080.0), dockscale::surface_h(150));
    }

    #[test]
    fn a_panel_on_the_dock_stays_clear_of_the_bar() {
        for h in SCREENS {
            for pct in SCALES {
                let pct = dockscale::effective(pct, h);
                let d = dockscale::Dims::new(pct);
                let band = dockscale::zone(pct);
                let room = panel_room(h, band);
                for detached in [false, true] {
                    let tallest = stand(room, detached);
                    // Standing on the closed dock, 24 px over the screen's bottom edge.
                    let gap = if detached { crate::island::DETACH } else { 0.0 };
                    let top = h - dockscale::DOCK_MARGIN - d.closed_h - gap - tallest;
                    assert!(top >= BAR_H + BAR_GAP, "{h} {pct} {detached}: top at {top}");
                }
                // The Island's reach is the same line, from the dock's bottom edge.
                assert_eq!(h - dockscale::DOCK_MARGIN - reach(room, band), h - surface_fit(pct, h));
            }
        }
    }

    #[test]
    fn short_screens_are_compact() {
        let at = |h: f32| compact_for(panel_room(h, ZONE_DEFAULT));
        for h in [720.0, 768.0, 800.0] {
            assert!(at(h), "{h}");
        }
        for h in [900.0, 1080.0, 1440.0] {
            assert!(!at(h), "{h}");
        }
        // The line: the launcher's full height standing on the dock, on the grid (620 needs 624 + the rise).
        assert!(compact_for(627.0));
        assert!(!compact_for(628.0));
        assert!(stand(628.0, false) >= COMPACT_ROOM && stand(627.0, false) < COMPACT_ROOM);
        // A smaller dock leaves more room: 800 px with the 0.75 dock holds the launcher.
        assert!(!compact_for(panel_room(800.0, dockscale::zone(75))));
        // The common laptop and VM screens at the default dock.
        for (w, h, compact) in [(1024.0, 768.0, true), (1280.0, 720.0, true), (1366.0, 768.0, true), (1280.0, 800.0, true), (1440.0, 900.0, false), (1920.0, 1080.0, false)] {
            assert_eq!(compact_for(panel_room(h, ZONE_DEFAULT)), compact, "{w}x{h}");
        }
    }
}
