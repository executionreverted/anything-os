//! UI sounds. Reads the fx bus (fx.rs) and maps events to os-sound cues under the quiet/full/off
//! policy and the rate gate (design §7). The engine is not wired yet: events are only traced.
use crate::fx::FxEvent;

pub fn play(ev: FxEvent) {
    log::trace!("sfx: {:?} at {:?}", ev.fx, ev.at);
}
