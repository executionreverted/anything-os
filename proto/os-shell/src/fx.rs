//! The fx bus: discrete events that visuals and sounds both read. `Shell::fx` pushes onto
//! `desk.fx_queue`; the shared ticker drains it into the sound player (sfx.rs) and the backdrop
//! (backdrop_client.rs). Sounds attach only to these step events, never to hover or pointer motion.
use crate::{backdrop_client, sfx, Shell};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fx {
    /// The system came up (once per boot).
    Birth,
    /// The user sent a message (the swallow).
    Submit,
    /// The agent's reply arrived.
    Reply,
    /// The agent asks for permission.
    Permission,
    /// An agent or system error.
    Error,
    /// A notification for the user.
    Notify,
    /// The first tool call of a turn (the gate keeps one per turn).
    Tool,
    /// A new tile printed onto the desktop.
    TilePrint,
    DockOpen,
    DockClose,
    MenuOpen,
    MenuSelect,
    DragLift,
    DragSnap,
    DragDrop,
    /// A tile went to the attic.
    AtticIn,
    /// A typed character, a space, a backspace (played only when key clicks are on).
    Key,
    KeySpace,
    KeyBack,
    /// A presentation moved to another slide.
    Slide,
}

/// One event on the bus; `at` is where it happened in surface pixels (for panning and rings).
#[derive(Clone, Copy)]
pub struct FxEvent {
    pub fx: Fx,
    pub at: Option<(f32, f32)>,
}

impl Shell {
    pub(crate) fn fx(&mut self, fx: Fx, at: Option<(f32, f32)>) {
        self.desk.fx_queue.push(FxEvent { fx, at });
    }

    /// Hands every queued event to its readers. Called by the shared ticker.
    pub(crate) fn drain_fx(&mut self) {
        for ev in std::mem::take(&mut self.desk.fx_queue) {
            sfx::play(ev);
            if ev.fx == Fx::Reply {
                // The reply ring leaves from the orb centre (dock, bottom middle).
                self.backdrop.send(backdrop_client::Msg::Ring { x: 0.5, y: 0.95 });
            }
        }
    }
}
