//! `os-backdrop saver`: the heartbeat as the screensaver. Its own Overlay layer surface
//! (`os-saver`) over everything, with the exclusive keyboard so the key that wakes it goes nowhere
//! else. It fades in over the desktop (a premultiplied surface where the adapter offers one; else from
//! black). The first key, button, scroll, or pointer travel of a few px wakes it: it lets go of the
//! keyboard and the pointer at once (later input goes to the desktop), plays its outro from where the
//! user touched (heartbeat.rs `Show::leave`: the wave, or a plain fade) and exits when that ends. os-shell starts it
//! at hypridle's idle and stops it on resume or lock (away.rs); one runs at a time.

use crate::App;
use smithay_client_toolkit::dispatch2::Dispatch2;
use wayland_client::{
    globals::GlobalList,
    protocol::{wl_keyboard, wl_pointer, wl_seat},
    Connection, QueueHandle, WEnum,
};

/// The pointer has to travel this far to wake it (a surface appearing under a still pointer is not input).
pub const WAKE_TRAVEL: f64 = 6.0;

/// What one input event means for the saver.
#[derive(Debug, PartialEq)]
pub enum Input {
    Wake,
    Ignore,
}

/// Pointer travel since it entered the surface.
#[derive(Default)]
pub struct Travel {
    from: Option<(f64, f64)>,
    /// Where the pointer last was (the wake point of a click or a scroll).
    pub last: Option<(f64, f64)>,
}

impl Travel {
    pub fn enter(&mut self, x: f64, y: f64) {
        self.from = Some((x, y));
        self.last = Some((x, y));
    }

    pub fn motion(&mut self, x: f64, y: f64) -> Input {
        self.last = Some((x, y));
        match self.from {
            None => {
                self.from = Some((x, y));
                Input::Ignore
            }
            Some((x0, y0)) if (x - x0).hypot(y - y0) >= WAKE_TRAVEL => Input::Wake,
            Some(_) => Input::Ignore,
        }
    }
}

/// Binds the seat; its keyboard and pointer wake the saver.
pub fn bind_seat(globals: &GlobalList, qh: &QueueHandle<App>) -> Option<wl_seat::WlSeat> {
    globals.bind(qh, 1..=5, Seat).ok()
}

struct Seat;
struct Keys;
struct Pointer;

impl Dispatch2<wl_seat::WlSeat, App> for Seat {
    fn event(&self, _: &mut App, seat: &wl_seat::WlSeat, event: wl_seat::Event, _: &Connection, qh: &QueueHandle<App>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(caps) } = event {
            if caps.contains(wl_seat::Capability::Keyboard) {
                seat.get_keyboard(qh, Keys);
            }
            if caps.contains(wl_seat::Capability::Pointer) {
                seat.get_pointer(qh, Pointer);
            }
        }
    }
}

impl Dispatch2<wl_keyboard::WlKeyboard, App> for Keys {
    fn event(&self, app: &mut App, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &Connection, _: &QueueHandle<App>) {
        // Keys already down on enter are not a wake; a new press is.
        if let wl_keyboard::Event::Key { state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } = event {
            app.wake("key", None);
        }
    }
}

impl Dispatch2<wl_pointer::WlPointer, App> for Pointer {
    fn event(&self, app: &mut App, _: &wl_pointer::WlPointer, event: wl_pointer::Event, _: &Connection, _: &QueueHandle<App>) {
        match event {
            wl_pointer::Event::Enter { surface_x, surface_y, .. } => app.travel.enter(surface_x, surface_y),
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
                if app.travel.motion(surface_x, surface_y) == Input::Wake {
                    let at = app.travel.last;
                    app.wake("pointer", at);
                }
            }
            wl_pointer::Event::Button { state: WEnum::Value(wl_pointer::ButtonState::Pressed), .. } => {
                let at = app.travel.last;
                app.wake("button", at);
            }
            wl_pointer::Event::Axis { .. } => {
                let at = app.travel.last;
                app.wake("scroll", at);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_travel_wakes() {
        let mut t = Travel::default();
        t.enter(100.0, 100.0);
        assert_eq!(t.motion(100.0, 100.0), Input::Ignore, "the surface appearing under a still pointer");
        assert_eq!(t.motion(103.0, 102.0), Input::Ignore, "a jitter");
        assert_eq!(t.motion(106.0, 100.0), Input::Wake);
        assert_eq!(t.last, Some((106.0, 100.0)), "the wake point is where the pointer is now");
        let mut fresh = Travel::default();
        assert_eq!(fresh.motion(5.0, 5.0), Input::Ignore, "motion without enter sets the origin");
        assert_eq!(fresh.motion(5.0, 12.0), Input::Wake);
    }
}
