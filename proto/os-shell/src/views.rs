//! Responsive tiles: a tile carries its spec for its own size and `views` for others (view.json
//! `"views": {"1x1": spec, "4x2": spec}`; a recipe's `variants` are views too). Drawn at a size, the
//! tile shows the view made for it, else the nearest smaller one (the most room it was designed for),
//! else its spec. When the view changes (the tile was resized, the layout shrank it), the new content
//! fades in over `FADE_SECS` on Full, growing out of the tile's centre; Lean and reduce-motion swap it in one
//! frame. A tile with layouts snaps between them while its resize grip is dragged (`snap_layout`).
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
    } else if designed {
        Some(false)
    } else if size.0 >= own.0 && size.1 >= own.1 && views.iter().all(|(s, _)| s.0 <= own.0 && s.1 <= own.1) {
        // An agent's spec whose views only shrink it (often derived): growing past its own size is
        // still measured, as for a single spec, so a 2x2 can still widen where its content fits.
        None
    } else if !views.is_empty() {
        Some(false)
    } else {
        None
    }
}

/// How much nearer (in cells) another layout must be before a held grip leaves the current one.
const SNAP_HOLD: f32 = 0.35;
/// How far in from each edge (px) a switched view starts: it grows out of the tile's centre.
const MORPH_PX: f32 = 10.0;

/// The sizes a tile has a layout for: its own and its views', those wider than `max_w` columns left out.
pub(crate) fn layouts(own: Size, views: &[(Size, Value)], max_w: u32) -> Vec<Size> {
    let mut out: Vec<Size> = std::iter::once(own).chain(views.iter().map(|(s, _)| *s)).filter(|s| s.0 <= max_w).collect();
    out.sort_by_key(|s| (s.0 * s.1, s.0));
    out.dedup();
    out
}

/// The layout a resize grip dragged to `raw` (the tile's extent in cells, fractional) lands on: the
/// nearest of `layouts`, the smaller one on a tie; `current` holds until another is `SNAP_HOLD` nearer, so
/// a grip resting between two layouts does not flicker. No layouts: `current`.
pub(crate) fn snap_layout(raw: (f32, f32), layouts: &[Size], current: Size) -> Size {
    let dist = |s: Size| (raw.0 - s.0 as f32).powi(2) + (raw.1 - s.1 as f32).powi(2);
    let Some(best) = layouts.iter().copied().min_by(|a, b| dist(*a).total_cmp(&dist(*b)).then((a.0 * a.1).cmp(&(b.0 * b.1)))) else {
        return current;
    };
    if layouts.contains(&current) && dist(current).sqrt() <= dist(best).sqrt() + SNAP_HOLD {
        return current;
    }
    best
}

/// The name of a layout as the resize ghost prints it: S, M, L, XL for the four sizes, else 3X2.
pub(crate) fn layout_name(size: Size) -> String {
    match size {
        (1, 1) => "S".into(),
        (2, 1) => "M".into(),
        (2, 2) => "L".into(),
        (4, 2) => "XL".into(),
        (w, h) => format!("{w}X{h}"),
    }
}

/// The ghost's name tag: the layout a resized tile will take (L 2X2), mono caps in its lower right corner.
pub(crate) fn ghost_label(size: Size) -> gpui::Div {
    use gpui::{div, px, ParentElement, Styled};
    let name = layout_name(size);
    let text = if name.contains('X') { name } else { format!("{name} {}X{}", size.0, size.1) };
    div()
        .absolute()
        .right(px(10.0))
        .bottom(px(8.0))
        .font_family(crate::style::mono())
        .text_size(px(crate::style::size::LABEL))
        .text_color(crate::style::text())
        .child(text)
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

    /// How far in (px) the content of `id` sits now: a switched view grows out of the tile's centre
    /// while it fades in (0 when no fade runs).
    pub(crate) fn inset(&self, id: &str) -> f32 {
        match self.shown.borrow().get(id).and_then(|e| e.1) {
            Some(at) => MORPH_PX * (1.0 - os_ui::motion::calm((at.elapsed().as_secs_f32() / FADE_SECS).clamp(0.0, 1.0))),
            None => 0.0,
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
        assert_eq!(designed_for((3, 2), &views, false, (4, 2)), None, "views that only shrink it: growing is measured");
        assert_eq!(designed_for((3, 2), &views, false, (2, 1)), Some(false), "a smaller size without a view is refused");
        let grows = vec![((4, 2), json!({}))];
        assert_eq!(designed_for((2, 2), &grows, false, (3, 2)), Some(false), "a tile designed larger takes only its views");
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
    fn a_grip_snaps_between_the_layouts() {
        let four = vec![((1, 1), json!({})), ((2, 1), json!({})), ((4, 2), json!({}))];
        let ls = layouts((2, 2), &four, 6);
        assert_eq!(ls, vec![(1, 1), (2, 1), (2, 2), (4, 2)]);
        assert_eq!(layouts((2, 2), &four, 3), vec![(1, 1), (2, 1), (2, 2)], "XL does not fit three columns");
        // From L, pulled out to 3.9 x 2.1: XL; back to 2.2 x 1.9: L.
        assert_eq!(snap_layout((3.9, 2.1), &ls, (2, 2)), (4, 2));
        assert_eq!(snap_layout((2.2, 1.9), &ls, (4, 2)), (2, 2));
        // Pushed in: M, then S.
        assert_eq!(snap_layout((2.1, 1.0), &ls, (2, 2)), (2, 1));
        assert_eq!(snap_layout((1.0, 1.0), &ls, (2, 1)), (1, 1));
        // Halfway between L and XL the current layout holds, from either side.
        assert_eq!(snap_layout((3.0, 2.0), &ls, (2, 2)), (2, 2));
        assert_eq!(snap_layout((3.0, 2.0), &ls, (4, 2)), (4, 2));
        // A size it has no layout for is never the answer; nothing to snap to keeps the size.
        assert!(ls.contains(&snap_layout((6.0, 3.0), &ls, (2, 2))));
        assert_eq!(snap_layout((3.0, 1.0), &[], (2, 2)), (2, 2));
        assert_eq!((layout_name((4, 2)), layout_name((3, 2))), ("XL".to_string(), "3X2".to_string()));
    }

    #[test]
    fn a_switch_fades_in_once() {
        let f = Fades::default();
        f.note("a", None, false);
        assert_eq!(f.opacity("a"), 1.0, "the first view does not fade");
        f.note("a", Some((1, 1)), false);
        assert!(f.opacity("a") < 0.5 && f.animating());
        assert!(f.inset("a") > 5.0, "it grows out of the centre");
        f.note("a", Some((2, 1)), true);
        assert_eq!(f.opacity("a"), 1.0, "Lean swaps in one frame");
        assert_eq!(f.inset("a"), 0.0);
        assert!((ramp(FADE_SECS) - 1.0).abs() < 1e-6 && ramp(0.0) == FADE_FROM);
    }
}
