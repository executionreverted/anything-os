//! Render-time checks: the red budget (at most one key-datum red per tile or slide) and the runtime
//! lint the renderer reports to its host. Structural lint lives in os-mcp.
use crate::props::{self, ty};
use serde_json::Value;
use std::fmt;

/// A finding while rendering. The host logs it (the shell) or reports it (os-proof).
#[derive(Clone, Debug, PartialEq)]
pub enum Lint {
    UnknownType(String),
    /// More than one red source in one tile or slide; all but the first were demoted.
    Accents(usize),
    /// A dot-matrix value had characters the matrix font lacks; it fell back to Inter 600.
    DotsFallback(String),
    ImageFailed(String),
    /// A Button's `run` is not an allowed action (it does nothing when pressed).
    Action(String),
    Glyph(String),
    ChartPoints(usize),
    /// An `icon` name the shared icon set does not have (nothing is drawn).
    Icon(String),
}

impl fmt::Display for Lint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Lint::UnknownType(t) => write!(f, "UNKNOWN TYPE {t}"),
            Lint::Accents(n) => write!(f, "ACCENTS {n} (max 1)"),
            Lint::DotsFallback(v) => write!(f, "DOTS FALLBACK '{v}'"),
            Lint::ImageFailed(why) => write!(f, "IMAGE FAILED {why}"),
            Lint::Action(why) => write!(f, "ACTION REFUSED {why}"),
            Lint::Glyph(why) => write!(f, "GLYPH {why}"),
            Lint::ChartPoints(n) => write!(f, "CHART POINTS {n} (3..200)"),
            Lint::Icon(name) => write!(f, "UNKNOWN ICON {name}"),
        }
    }
}

/// Does this element ask for the key-datum red (R2)? A `tone` of accent/warn/bad, a Gauge, Progress or
/// single-value Ring past its `warn`, a highlighted Chart point or Heatmap cell, a Timeline "now", an
/// accent Shape item, or a lit cell of a Cells grid in the action tone (a game's food, its one datum).
pub fn wants_red(el: &Value) -> bool {
    if props::red_tone(el) {
        return true;
    }
    match ty(el) {
        "Gauge" | "Progress" => matches!((props::num(el, "value"), props::num(el, "warn")), (Some(v), Some(w)) if v >= w),
        "Ring" => props::items(el, "segments").is_empty() && matches!((props::num(el, "value"), props::num(el, "warn")), (Some(v), Some(w)) if v >= w),
        "Chart" | "Heatmap" => props::num(el, "highlight").is_some(),
        "Timeline" => props::num(el, "now").is_some(),
        "Shape" => props::items(el, "items").iter().any(|i| i["accent"] == Value::Bool(true)),
        "Cells" => props::s(el, "toss").is_empty() && crate::cells::grid(el).cells.contains(&crate::cells::Tone::Action),
        _ => false,
    }
}

/// Marks every red source after the first (in document order) as `props.demoted`, so it renders in
/// ink. Returns the spec and how many red sources it had.
pub fn red_budget(mut spec: Value) -> (Value, usize) {
    let mut seen = 0;
    demote(&mut spec, &mut seen);
    (spec, seen)
}

fn demote(el: &mut Value, seen: &mut usize) {
    if wants_red(el) {
        *seen += 1;
        if *seen > 1 {
            if let Some(p) = el.get_mut("props").and_then(Value::as_object_mut) {
                p.insert("demoted".into(), Value::Bool(true));
            }
        }
    }
    if let Some(kids) = el.get_mut("children").and_then(Value::as_array_mut) {
        for k in kids {
            demote(k, seen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn second_red_is_demoted() {
        let spec = json!({ "type": "Stack", "children": [
            { "type": "Metric", "props": { "value": "3", "tone": "bad" } },
            { "type": "Text", "props": { "text": "x", "tone": "accent" } },
            { "type": "Chart", "props": { "data": [1, 2, 3], "highlight": 1 } },
            { "type": "Text", "props": { "text": "plain" } }
        ] });
        let (out, n) = red_budget(spec);
        assert_eq!(n, 3);
        let kids = out["children"].as_array().unwrap();
        assert!(!props::demoted(&kids[0]));
        assert!(props::demoted(&kids[1]));
        assert!(props::demoted(&kids[2]));
        assert!(!props::demoted(&kids[3]));
    }

    #[test]
    fn thresholds_and_markers() {
        assert!(wants_red(&json!({ "type": "Gauge", "props": { "value": 91, "warn": 85 } })));
        assert!(!wants_red(&json!({ "type": "Gauge", "props": { "value": 60, "warn": 85 } })));
        assert!(!wants_red(&json!({ "type": "Progress", "props": { "value": 99 } })));
        assert!(wants_red(&json!({ "type": "Timeline", "props": { "items": [], "now": 0 } })));
        assert!(wants_red(&json!({ "type": "Shape", "props": { "items": [{ "line": [0, 0, 1, 1], "accent": true }] } })));
        assert!(!wants_red(&json!({ "type": "Badge", "props": { "text": "ok", "tone": "good" } })));
        assert!(wants_red(&json!({ "type": "Ring", "props": { "value": 95, "warn": 90 } })));
        assert!(!wants_red(&json!({ "type": "Ring", "props": { "segments": [{ "value": 95 }], "warn": 90 } })));
        assert!(wants_red(&json!({ "type": "Heatmap", "props": { "data": [1, 2], "highlight": 1 } })));
        // A grid's action-tone cell is red; an empty layer is not.
        assert!(wants_red(&json!({ "type": "Cells", "props": { "cols": 4, "rows": 2, "layers": [{ "points": [[1, 1]], "tone": "action" }] } })));
        assert!(!wants_red(&json!({ "type": "Cells", "props": { "cols": 4, "rows": 2, "points": [[0, 0]], "layers": [{ "points": [], "tone": "action" }] } })));
        // Direction alone is never red: a falling Delta stays ink.
        assert!(!wants_red(&json!({ "type": "Delta", "props": { "value": 3, "previous": 9 } })));
    }
}
