//! Dropping a window on a workspace tab: Super+drag a window up to the top bar, let go over a tab, and
//! the window moves to that workspace while you stay where you are (a floating one is centred there).
//!
//! Hyprland holds the pointer during the drag, so the bar sees neither the pointer nor the button:
//! binds.lua tells the shell when the drag starts and ends (`os-ctl drag start|end` → `/drag`), and
//! while it lasts the bar reads the cursor from Hyprland about 30 times a second, off the UI thread,
//! and lights the tab under it. It redraws only when that tab changes; nothing runs between drags. A
//! drag whose end never arrives (Super let go before the button) stops following after the cursor
//! rests a while, without moving anything.
use crate::hyprws::{self, Monitor, Win};
use crate::topbar::{Bar, BAR_H};
use gpui::Context;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How often the cursor is read during a drag.
const EVERY: Duration = Duration::from_millis(33);
/// A drag with no end: stop after the cursor rested this long, or after this long in all.
const RESTED: Duration = Duration::from_secs(4);
const LONGEST: Duration = Duration::from_secs(60);
/// Tabs sit 2 px apart: a cursor in the gap counts for the nearer one.
const SLACK: f32 = 1.0;

/// The drag being followed.
#[derive(Default)]
pub(crate) struct Drag {
    /// Bumped by every start and end: a follower of an older drag stops.
    gen: u64,
    /// The dragged window (read when the drag starts).
    window: Option<Win>,
    /// The tab under the cursor that the window can go to (lit while the drag lasts).
    pub target: Option<i64>,
}

/// The tab at a point in the bar's coordinates: inside the strip, between a tab's left and right edges.
pub(crate) fn tab_at(tabs: &HashMap<i64, (f32, f32)>, (x, y): (f32, f32)) -> Option<i64> {
    if !(0.0..BAR_H).contains(&y) {
        return None;
    }
    // Outside a tab by how much (0 inside): the nearest within the slack.
    let off = |(left, w): (f32, f32)| (left - x).max(x - left - w).max(0.0);
    tabs.iter().filter(|(_, r)| off(**r) <= SLACK).min_by(|a, b| off(*a.1).total_cmp(&off(*b.1))).map(|(id, _)| *id)
}

/// A point in layout coordinates in the coordinates of the bar on the monitor under it.
pub(crate) fn to_bar(monitors: &[Monitor], (x, y): (f32, f32)) -> Option<(f32, f32)> {
    let m = monitors.iter().find(|m| x >= m.rect.0 && x < m.rect.0 + m.rect.2 && y >= m.rect.1 && y < m.rect.1 + m.rect.3)?;
    Some((x - m.rect.0, y - m.rect.1))
}

/// Where a window let go at `tab` goes: another workspace than its own.
pub(crate) fn destination(window: &Win, tab: Option<i64>) -> Option<i64> {
    tab.filter(|t| *t != window.ws)
}

impl Bar {
    /// `/drag start|end` from the inbox.
    pub(crate) fn window_drag(&mut self, start: bool, cx: &mut Context<Self>) {
        let d = &mut self.ws_tabs.drag;
        d.gen += 1;
        let gen = d.gen;
        if !start {
            return self.drop_window(cx);
        }
        d.window = None;
        let shown: Vec<i64> = self.shell.read(cx).ws.active.view().monitors.iter().map(|m| m.active_ws).collect();
        cx.spawn(async move |this, cx| {
            let window = cx
                .background_executor()
                .spawn(async move { hyprws::cursor().and_then(|at| hyprws::window_at(&hyprws::read_windows()?, &shown, at)) })
                .await;
            let Some(window) = window else { return };
            let follow = this.update(cx, |bar, _| {
                let d = &mut bar.ws_tabs.drag;
                if d.gen == gen {
                    d.window = Some(window);
                }
                d.gen == gen
            });
            if !matches!(follow, Ok(true)) {
                return;
            }
            let (began, mut rested, mut last) = (Instant::now(), Instant::now(), None);
            loop {
                cx.background_executor().timer(EVERY).await;
                let at = cx.background_executor().spawn(async { hyprws::cursor() }).await;
                if at != last {
                    (last, rested) = (at, Instant::now());
                }
                let stale = rested.elapsed() > RESTED || began.elapsed() > LONGEST;
                let going = this.update(cx, |bar, cx| {
                    if bar.ws_tabs.drag.gen != gen {
                        return false;
                    }
                    let window = bar.ws_tabs.drag.window.clone();
                    let target = match (stale, window, at) {
                        (false, Some(w), Some(at)) => bar.drop_target(&w, at, cx),
                        _ => None,
                    };
                    bar.set_drop_target(target, cx);
                    !stale
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// The tab the dragged window would go to with the cursor at `at` (layout coordinates).
    fn drop_target(&self, window: &Win, at: (f32, f32), cx: &mut Context<Self>) -> Option<i64> {
        let local = to_bar(&self.shell.read(cx).ws.active.view().monitors, at)?;
        destination(window, tab_at(&self.ws_tabs.tab_rects(), local))
    }

    fn set_drop_target(&mut self, target: Option<i64>, cx: &mut Context<Self>) {
        if self.ws_tabs.drag.target != target {
            self.ws_tabs.drag.target = target;
            cx.notify();
        }
    }

    /// The drag ended: the window goes to the tab under the cursor now, if any; otherwise a floating one
    /// dropped under the bar comes down below it.
    fn drop_window(&mut self, cx: &mut Context<Self>) {
        self.set_drop_target(None, cx);
        let Some(window) = self.ws_tabs.drag.window.take() else { return };
        cx.spawn(async move |this, cx| {
            let at = cx.background_executor().spawn(async { hyprws::cursor() }).await;
            let sent = this.update(cx, |bar, cx| {
                match at.and_then(|at| bar.drop_target(&window, at, cx)) {
                    Some(ws) => {
                        hyprws::send_window(&window, ws);
                        true
                    }
                    None => false,
                }
            });
            // Dropped elsewhere: a floating window left with its top under the bar comes back down to
            // just below it, so its title can be grabbed again.
            if !matches!(sent, Ok(true)) {
                let addr = window.address.clone();
                cx.background_executor()
                    .spawn(async move {
                        let w = hyprws::read_windows()?.into_iter().find(|w| w.address == addr)?;
                        let dy = hyprws::below_bar(&w, &hyprws::read_monitors()?)?;
                        hyprws::nudge_down(&w, dy);
                        Some(())
                    })
                    .await;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(ws: i64) -> Win {
        Win { address: "0x1".into(), class: "foot".into(), title: String::new(), ws, monitor: 0, rect: (0.0, 0.0, 10.0, 10.0), floating: false, focus: 0 }
    }

    #[test]
    fn a_tab_is_hit_inside_the_strip_with_the_gap_shared() {
        let tabs: HashMap<i64, (f32, f32)> = [(1, (190.0, 70.0)), (2, (262.0, 30.0)), (3, (294.0, 30.0))].into();
        assert_eq!(tab_at(&tabs, (200.0, 28.0)), Some(1));
        assert_eq!(tab_at(&tabs, (260.5, 28.0)), Some(1), "the gap goes to the nearer tab, never to nothing");
        assert_eq!(tab_at(&tabs, (261.6, 28.0)), Some(2));
        assert_eq!(tab_at(&tabs, (300.0, 2.0)), Some(3), "the whole strip's height counts");
        assert_eq!(tab_at(&tabs, (300.0, BAR_H + 1.0)), None, "below the strip");
        assert_eq!(tab_at(&tabs, (100.0, 28.0)), None);
    }

    #[test]
    fn the_cursor_maps_onto_its_monitor_and_a_window_goes_elsewhere_only() {
        let m = |id: i64, x: f32| Monitor { id, rect: (x, 0.0, 1920.0, 1080.0), reserved: [0.0; 4], focused: id == 0, active_ws: 1 };
        let monitors = [m(0, 0.0), m(1, 1920.0)];
        assert_eq!(to_bar(&monitors, (2000.0, 20.0)), Some((80.0, 20.0)));
        assert_eq!(to_bar(&monitors, (-5.0, 20.0)), None);
        assert_eq!(destination(&win(2), Some(3)), Some(3));
        assert_eq!(destination(&win(2), Some(2)), None, "its own tab: nothing to move");
        assert_eq!(destination(&win(2), None), None);
    }
}
