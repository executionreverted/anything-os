//! Presentation stage (os-present, design §8.5): opened only by the user, one deck at a time.
//! The stage is not built yet; every entry point logs and does nothing.
pub struct Present;

impl Present {
    /// Opens deck `id` at slide `slide` (0-based; None = first).
    pub fn open(&mut self, id: &str, slide: Option<usize>) {
        log::info!("present: stub (open {id} at {slide:?})");
    }

    pub fn next(&mut self) {
        log::info!("present: stub (next)");
    }

    pub fn prev(&mut self) {
        log::info!("present: stub (prev)");
    }

    pub fn stop(&mut self) {
        log::info!("present: stub (stop)");
    }

    /// True while the stage still moves. `dt` is the frame step in seconds.
    pub fn animating(&mut self, _dt: f32) -> bool {
        false
    }
}
