//! The Island: the dock, caption, tray and pickers as one stack of touching segments with a single
//! silhouette (design §6.3). The dock layer is still drawn by dock.rs; this holds the Island's motion.
pub struct Island;

impl Island {
    /// True while a segment still moves. `dt` is the frame step in seconds.
    pub fn animating(&mut self, _dt: f32) -> bool {
        false
    }
}
