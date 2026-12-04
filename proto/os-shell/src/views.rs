//! Responsive tiles: a tile carries its spec for its own size and `views` for others (view.json
//! `"views": {"1x1": spec, "4x2": spec}`; a recipe's `variants` are views too). Drawn at a size, the
//! tile shows the view made for it, else the nearest smaller one (the most room it was designed for),
//! else its spec. When the view changes (the tile was resized, the layout shrank it), the new content
//! fades in over `FADE_SECS` on Full; Lean and reduce-motion swap it in one frame.
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

type Size = (u32, u32);

/// How long a switched view takes to fade in (Full).
const FADE_SECS: f32 = 0.18;
/// Where the fade starts: the new content is legible from the first frame.
const FADE_FROM: f32 = 0.2;

/// The view to draw at `drawn` for a tile of `own` size with `views`: `None` is the tile's own spec.
pub(crate) fn pick(own: Size, views: &[(Size, Value)], drawn: Size) -> Option<Size> {
    let fits = |s: Size| s.0 <= drawn.0 && s.1 <= drawn.1;
    if own == drawn {
        return None;
    }
    if views.iter().any(|(s, _)| *s == drawn) {
        return Some(drawn);
    }
    let area = |s: Size| s.0 * s.1;
    let best = views.iter().map(|(s, _)| *s).filter(|s| fits(*s)).max_by_key(|s| (area(*s), s.0))?;
    // The tile's own spec, when it fits and is nearer, beats a smaller view.
    if fits(own) && area(own) >= area(best) {
        return None;
    }
    Some(best)
}

/// Has the tile a design for `size`? Yes at its own size or a view's; no for any other size of a tile
/// that has views or comes from a designed kit (`designed`: drawn there it would be another design
/// squeezed or stretched); None when only measuring its content can tell (an agent's single spec).
pub(crate) fn designed_for(own: Size, views: &[(Size, Value)], designed: bool, size: Size) -> Option<bool> {
    if own == size || views.iter().any(|(s, _)| *s == size) {
        Some(true)
    } else if designed || !views.is_empty() {
        Some(false)
    } else {
        None
    }
}

/// The view each tile showed last, and when that changed.
#[derive(Default)]
pub(crate) struct Fades {
    shown: RefCell<HashMap<String, (Option<Size>, Option<Instant>)>>,
}

impl Fades {
    /// Notes that `id` draws `view` now; a change starts its fade (unless `instant`).
    pub(crate) fn note(&self, id: &str, view: Option<Size>, instant: bool) {
        let mut shown = self.shown.borrow_mut();
        match shown.get_mut(id) {
            Some(e) if e.0 == view => {}
            Some(e) => *e = (view, (!instant).then(Instant::now)),
            None => {
                shown.insert(id.to_string(), (view, None));
            }
        }
    }

    /// The content opacity of `id` now (1 when no fade runs).
    pub(crate) fn opacity(&self, id: &str) -> f32 {
        match self.shown.borrow().get(id).and_then(|e| e.1) {
            Some(at) => ramp(at.elapsed().as_secs_f32()),
            None => 1.0,
        }
    }

    /// A fade still runs: the desktop needs another frame. Finished fades are dropped.
    pub(crate) fn animating(&self) -> bool {
        let mut busy = false;
        for e in self.shown.borrow_mut().values_mut() {
            match e.1 {
                Some(at) if at.elapsed().as_secs_f32() < FADE_SECS => busy = true,
                Some(_) => e.1 = None,
                None => {}
            }
        }
        busy
    }

    /// Forgets tiles that are gone.
    pub(crate) fn retain(&self, keep: impl Fn(&str) -> bool) {
        self.shown.borrow_mut().retain(|id, _| keep(id));
    }
}

/// Opacity `t` seconds into a fade, on the calm curve.
fn ramp(t: f32) -> f32 {
    let p = os_ui::motion::calm((t / FADE_SECS).clamp(0.0, 1.0));
    FADE_FROM + (1.0 - FADE_FROM) * p
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_designed_tile_takes_only_its_designed_sizes() {
        let views = vec![((2, 2), json!({})), ((1, 1), json!({}))];
        assert_eq!(designed_for((3, 2), &views, true, (2, 2)), Some(true));
        assert_eq!(designed_for((3, 2), &views, true, (3, 2)), Some(true));
        assert_eq!(designed_for((3, 2), &views, true, (2, 1)), Some(false), "no view: refused, not squeezed");
        assert_eq!(designed_for((3, 2), &[], true, (2, 1)), Some(false), "a kit tile with one design keeps it");
        assert_eq!(designed_for((3, 2), &views, false, (4, 2)), Some(false), "views make it designed");
        assert_eq!(designed_for((2, 1), &[], false, (1, 1)), None, "an agent's spec is measured");
    }

    #[test]
    fn the_exact_view_else_the_nearest_smaller_one() {
        let views = vec![((1, 1), json!({})), ((2, 1), json!({})), ((4, 2), json!({}))];
        // A 2x2 tile.
        assert_eq!(pick((2, 2), &views, (2, 2)), None);
        assert_eq!(pick((2, 2), &views, (1, 1)), Some((1, 1)));
        assert_eq!(pick((2, 2), &views, (2, 1)), Some((2, 1)));
        assert_eq!(pick((2, 2), &views, (3, 1)), Some((2, 1)), "nearest smaller");
        assert_eq!(pick((2, 2), &views, (3, 2)), None, "its own spec is nearer");
        assert_eq!(pick((2, 2), &views, (4, 2)), Some((4, 2)));
        // Smaller than every view: the spec, as before views.
        assert_eq!(pick((2, 2), &[((2, 1), json!({}))], (1, 1)), None);
    }

    #[test]
    fn a_switch_fades_in_once() {
        let f = Fades::default();
        f.note("a", None, false);
        assert_eq!(f.opacity("a"), 1.0, "the first view does not fade");
        f.note("a", Some((1, 1)), false);
        assert!(f.opacity("a") < 0.5 && f.animating());
        f.note("a", Some((2, 1)), true);
        assert_eq!(f.opacity("a"), 1.0, "Lean swaps in one frame");
        assert!((ramp(FADE_SECS) - 1.0).abs() < 1e-6 && ramp(0.0) == FADE_FROM);
    }
}
