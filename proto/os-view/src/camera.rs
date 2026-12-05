//! Zoom and pan. The picture sits at the stage's centre moved by `off` (logical px) and drawn at
//! `scale` (1.0 = one image pixel per logical px). Fit follows the stage as the window resizes and
//! never enlarges a small picture; any zoom or drag leaves fit for a free scale. A picture larger than
//! the stage can be dragged until its edge meets the stage's edge; a smaller one stays centred.

pub const MIN_SCALE: f32 = 0.02;
pub const MAX_SCALE: f32 = 32.0;
/// One zoom key or wheel notch.
pub const STEP: f32 = 1.25;
/// Room kept around a fitted picture.
pub const MARGIN: f32 = 16.0;

pub type Size = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub fit: bool,
    pub scale: f32,
    pub off: (f32, f32),
}

impl Default for Camera {
    fn default() -> Self {
        Self { fit: true, scale: 1.0, off: (0.0, 0.0) }
    }
}

/// The scale that shows the whole picture inside the stage (less the margin), at most 1:1.
pub fn fit_scale(img: Size, stage: Size) -> f32 {
    if img.0 <= 0.0 || img.1 <= 0.0 {
        return 1.0;
    }
    let (sw, sh) = ((stage.0 - 2.0 * MARGIN).max(1.0), (stage.1 - 2.0 * MARGIN).max(1.0));
    (sw / img.0).min(sh / img.1).min(1.0)
}

/// The picture's size after `quarters` clockwise quarter turns.
pub fn turned(img: Size, quarters: i32) -> Size {
    if quarters.rem_euclid(2) == 1 {
        (img.1, img.0)
    } else {
        img
    }
}

impl Camera {
    /// The scale in effect.
    pub fn scale(&self, img: Size, stage: Size) -> f32 {
        if self.fit {
            fit_scale(img, stage)
        } else {
            self.scale
        }
    }

    /// Where the picture is drawn: its top-left corner relative to the stage's, and its size.
    pub fn rect(&self, img: Size, stage: Size) -> (f32, f32, f32, f32) {
        let s = self.scale(img, stage);
        let (w, h) = (img.0 * s, img.1 * s);
        let off = if self.fit { (0.0, 0.0) } else { self.off };
        ((stage.0 - w) / 2.0 + off.0, (stage.1 - h) / 2.0 + off.1, w, h)
    }

    pub fn to_fit(&mut self) {
        *self = Camera::default();
    }

    /// One image pixel per logical px, centred.
    pub fn actual(&mut self, img: Size, stage: Size) {
        self.fit = false;
        self.scale = 1.0;
        self.off = (0.0, 0.0);
        self.clamp(img, stage);
    }

    /// Zooms by `factor` keeping the picture point under `at` (stage coordinates) where it is.
    pub fn zoom_at(&mut self, factor: f32, at: (f32, f32), img: Size, stage: Size) {
        let s0 = self.scale(img, stage);
        if self.fit {
            self.off = (0.0, 0.0);
        }
        let s1 = (s0 * factor).clamp(MIN_SCALE, MAX_SCALE);
        // The anchor relative to the stage's centre; a picture point p sits at off + p·s.
        let a = (at.0 - stage.0 / 2.0, at.1 - stage.1 / 2.0);
        let k = s1 / s0;
        self.off = (a.0 - (a.0 - self.off.0) * k, a.1 - (a.1 - self.off.1) * k);
        self.fit = false;
        self.scale = s1;
        self.clamp(img, stage);
    }

    /// Zooms about the stage's centre (keys).
    pub fn zoom(&mut self, factor: f32, img: Size, stage: Size) {
        self.zoom_at(factor, (stage.0 / 2.0, stage.1 / 2.0), img, stage);
    }

    /// Drags the picture by `d` logical px.
    pub fn pan(&mut self, d: (f32, f32), img: Size, stage: Size) {
        if self.fit {
            self.scale = fit_scale(img, stage);
            self.fit = false;
            self.off = (0.0, 0.0);
        }
        self.off = (self.off.0 + d.0, self.off.1 + d.1);
        self.clamp(img, stage);
    }

    /// Keeps a larger picture covering the stage's middle and a smaller one centred.
    pub fn clamp(&mut self, img: Size, stage: Size) {
        if self.fit {
            return;
        }
        let axis = |len: f32, room: f32, off: f32| {
            if len <= room {
                0.0
            } else {
                let max = (len - room) / 2.0;
                off.clamp(-max, max)
            }
        };
        self.off = (axis(img.0 * self.scale, stage.0, self.off.0), axis(img.1 * self.scale, stage.1, self.off.1));
    }

    /// The zoom as a percentage for the status line.
    pub fn percent(&self, img: Size, stage: Size) -> u32 {
        (self.scale(img, stage) * 100.0).round() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE: Size = (1000.0, 600.0);

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn fit_shrinks_big_pictures_and_never_enlarges_small_ones() {
        assert!(close(fit_scale((4000.0, 3000.0), STAGE), (600.0 - 32.0) / 3000.0));
        assert!(close(fit_scale((4000.0, 1000.0), STAGE), (1000.0 - 32.0) / 4000.0));
        assert_eq!(fit_scale((100.0, 80.0), STAGE), 1.0);
        let c = Camera::default();
        let (x, y, w, h) = c.rect((100.0, 80.0), STAGE);
        assert_eq!((x, y, w, h), (450.0, 260.0, 100.0, 80.0));
    }

    #[test]
    fn a_quarter_turn_swaps_the_sides() {
        assert_eq!(turned((40.0, 30.0), 1), (30.0, 40.0));
        assert_eq!(turned((40.0, 30.0), 2), (40.0, 30.0));
        assert_eq!(turned((40.0, 30.0), -1), (30.0, 40.0));
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let img = (2000.0, 1200.0);
        let mut c = Camera::default();
        c.actual(img, STAGE);
        // The picture point under (700, 200) before and after.
        let at = (700.0, 200.0);
        let point = |c: &Camera| {
            let (x, y, _, _) = c.rect(img, STAGE);
            ((at.0 - x) / c.scale, (at.1 - y) / c.scale)
        };
        let before = point(&c);
        c.zoom_at(2.0, at, img, STAGE);
        let after = point(&c);
        assert!(close(before.0, after.0) && close(before.1, after.1), "{before:?} {after:?}");
        assert_eq!(c.scale, 2.0);
    }

    #[test]
    fn zoom_is_bounded_and_leaves_fit() {
        let img = (100.0, 100.0);
        let mut c = Camera::default();
        for _ in 0..100 {
            c.zoom(STEP, img, STAGE);
        }
        assert_eq!(c.scale, MAX_SCALE);
        assert!(!c.fit);
        for _ in 0..200 {
            c.zoom(1.0 / STEP, img, STAGE);
        }
        assert_eq!(c.scale, MIN_SCALE);
        c.to_fit();
        assert!(c.fit && c.off == (0.0, 0.0));
    }

    #[test]
    fn pan_stops_at_the_edges_and_small_pictures_stay_centred() {
        let img = (2000.0, 400.0);
        let mut c = Camera::default();
        c.actual(img, STAGE);
        c.pan((5000.0, 300.0), img, STAGE);
        // 2000 wide on a 1000 stage: 500 each way; 400 tall fits in 600: centred.
        assert_eq!(c.off, (500.0, 0.0));
        c.pan((-9000.0, 0.0), img, STAGE);
        assert_eq!(c.off, (-500.0, 0.0));
        // Dragging a fitted picture starts from its fitted scale.
        let mut f = Camera::default();
        f.pan((10.0, 10.0), (4000.0, 3000.0), STAGE);
        assert!(!f.fit && close(f.scale, fit_scale((4000.0, 3000.0), STAGE)));
        assert_eq!(f.off, (0.0, 0.0), "a fitted picture has no room to move");
    }

    #[test]
    fn the_percentage_reads_the_scale_in_effect() {
        let c = Camera::default();
        assert_eq!(c.percent((100.0, 100.0), STAGE), 100);
        assert_eq!(c.percent((3872.0, 1136.0), STAGE), 25);
    }
}
