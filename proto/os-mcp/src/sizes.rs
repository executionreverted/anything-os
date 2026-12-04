//! Four real sizes. Every tile the agent makes ships four layouts: S 1x1, M 2x1, L 2x2 and XL 4x2 (the grid
//! is 6 columns wide, so XL is 4x2). `spec` is the layout at the tile's `size`, `views` the others. A larger
//! layout shows more (rows, a chart, a list, a matrix); it is never the same tile scaled up.
//! - `lint`: VIEWS lines for the sizes that are missing, and for a layout that shows no more than the
//!   next smaller one (fewer or equal elements and bound values).
//! - `derive`: S and M layouts made from the spec when the agent gave none, so every tile can at least
//!   shrink honestly: S is the hero (the first Display, Metric, Gauge, Ring, Delta or Countdown, else the
//!   first KeyValue row), M is the hero and one secondary fact (a Sparkline of a Chart's series, the next
//!   stat, a KeyValue row, a Badge or a Progress).
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// The four layouts, smallest first: (name, size).
pub const FOUR: [(&str, &str); 4] = [("S", "1x1"), ("M", "2x1"), ("L", "2x2"), ("XL", "4x2")];

/// What a layout shows: elements that draw something (not Stack or Grid) and the facts it carries (distinct
/// bindings, a `take:N`/`tail:N` binding counting N, literal list, row and series items).
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub struct Info {
    pub elements: usize,
    pub facts: usize,
}

impl Info {
    /// `self` shows more than `smaller`: more elements or more facts.
    pub fn adds_to(&self, smaller: &Info) -> bool {
        self.elements > smaller.elements || self.facts > smaller.facts
    }
}

pub fn info(spec: &Value) -> Info {
    fn walk(el: &Value, elements: &mut usize, literal: &mut usize, bound: &mut BTreeSet<String>) {
        let t = el["type"].as_str().unwrap_or("");
        if !t.is_empty() && !matches!(t, "Stack" | "Grid") {
            *elements += 1;
        }
        for (k, v) in el["props"].as_object().into_iter().flatten() {
            strings(v, bound);
            if matches!(k.as_str(), "items" | "rows" | "data" | "points" | "segments") {
                *literal += v.as_array().map_or(0, Vec::len);
            }
        }
        for c in el["children"].as_array().into_iter().flatten() {
            walk(c, elements, literal, bound);
        }
    }
    fn strings(v: &Value, bound: &mut BTreeSet<String>) {
        match v {
            Value::String(s) => {
                let mut rest = s.as_str();
                while let Some(a) = rest.find("{{") {
                    let Some(b) = rest[a..].find("}}") else { break };
                    bound.insert(rest[a + 2..a + b].trim().to_string());
                    rest = &rest[a + b + 2..];
                }
            }
            Value::Array(a) => a.iter().for_each(|v| strings(v, bound)),
            Value::Object(o) => o.values().for_each(|v| strings(v, bound)),
            _ => {}
        }
    }
    let (mut elements, mut literal, mut bound) = (0, 0, BTreeSet::new());
    walk(spec, &mut elements, &mut literal, &mut bound);
    // A binding of N items ({{runs|take:12}}) is N facts; the clock is not a fact of the tile.
    let facts: usize = bound
        .iter()
        .filter(|b| !b.starts_with("clock"))
        .map(|b| {
            b.split('|')
                .skip(1)
                .find_map(|f| f.trim().strip_prefix("take:").or_else(|| f.trim().strip_prefix("tail:")).and_then(|n| n.trim().parse::<usize>().ok()))
                .unwrap_or(1)
                .max(1)
        })
        .sum();
    Info { elements, facts: facts + literal }
}

fn area(size: &str) -> u32 {
    os_bento::parse_size(size).map_or(0, |(w, h)| w * h)
}

/// VIEWS lint lines for a tile of `size` drawn by `spec` with `views`: the four sizes it lacks, and each
/// layout that shows no more than the next smaller one.
pub fn lint(size: &str, spec: &Value, views: Option<&Map<String, Value>>) -> Vec<String> {
    let has = |s: &str| s == size || views.is_some_and(|v| v.contains_key(s));
    let mut lints = Vec::new();
    let missing: Vec<String> = FOUR.iter().filter(|(_, s)| !has(s)).map(|(n, s)| format!("{n} {s}")).collect();
    if !missing.is_empty() {
        lints.push(format!(
            "VIEWS missing {}: ship all four layouts (S 1x1, M 2x1, L 2x2, XL 4x2) as spec + views, each showing more \
             than the one below it",
            missing.join(", ")
        ));
    }
    // The tile's layouts by area, its own spec among them (a 3x2 own size sits between L and XL).
    let mut chain: Vec<(&str, &Value)> = FOUR.iter().filter(|(_, s)| *s != size).filter_map(|(_, s)| views.and_then(|v| v.get(*s)).map(|v| (*s, v))).collect();
    chain.push((size, spec));
    chain.sort_by_key(|(s, _)| area(s));
    for pair in chain.windows(2) {
        let ((small, a), (large, b)) = (pair[0], pair[1]);
        let (ia, ib) = (info(a), info(b));
        if !ib.adds_to(&ia) {
            lints.push(format!(
                "VIEWS {large} shows no more than {small} ({} elements, {} facts against {}, {}): a larger layout adds \
                 information (rows, a chart, a list), it is never the same tile scaled",
                ib.elements, ib.facts, ia.elements, ia.facts
            ));
        }
    }
    lints
}

/// Elements that can be a tile's hero (the first in reading order wins).
const HEROES: &[&str] = &["Display", "Metric", "Gauge", "Ring", "Delta", "Countdown"];
/// Facts that can stand beside the hero in M.
const SECONDARY: &[&str] = &["Sparkline", "Chart", "Metric", "Delta", "Display", "Gauge", "Ring", "Countdown", "KeyValue", "Badge", "Progress"];
/// Props that place an element in its parent or bind it to state: dropped when it moves to a new layout.
const PLACEMENT: &[&str] = &["span", "grow", "min", "menu", "key", "pulse", "typewriter", "marquee"];

fn props_of(el: &Value) -> Map<String, Value> {
    let mut p = el["props"].as_object().cloned().unwrap_or_default();
    p.retain(|k, _| !PLACEMENT.contains(&k.as_str()));
    p
}

fn pick(p: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    keys.iter().filter_map(|k| p.get(*k).map(|v| (k.to_string(), v.clone()))).collect()
}

/// The hero as a Metric (a number that reads at any size).
fn as_metric(el: &Value) -> Option<Value> {
    let t = el["type"].as_str()?;
    let p = props_of(el);
    let props = match t {
        "Metric" => pick(&p, &["label", "value", "unit", "tone", "est", "icon", "delta"]),
        "Display" | "Gauge" | "Ring" | "Delta" => pick(&p, &["label", "value", "unit", "tone", "est", "icon"]),
        "Countdown" => return Some(json!({ "type": "Countdown", "props": p })),
        "KeyValue" => {
            let row = p.get("items")?.as_array()?.first()?;
            let mut m = Map::new();
            m.insert("label".into(), row.get("key").or_else(|| row.get("label"))?.clone());
            m.insert("value".into(), row.get("value")?.clone());
            m
        }
        _ => return None,
    };
    props.get("value")?;
    Some(json!({ "type": "Metric", "props": props }))
}

/// The element in its own form, placement props dropped.
fn bare(el: &Value) -> Value {
    json!({ "type": el["type"].clone(), "props": props_of(el) })
}

/// Every element of the tree in reading order.
fn flatten<'a>(el: &'a Value, out: &mut Vec<&'a Value>) {
    out.push(el);
    for c in el["children"].as_array().into_iter().flatten() {
        flatten(c, out);
    }
}

/// The secondary fact in a form that sits beside the hero in a 2x1 row.
fn as_secondary(el: &Value) -> Option<Value> {
    let p = props_of(el);
    match el["type"].as_str()? {
        "Sparkline" => Some(bare(el)),
        "Chart" => {
            let mut s = pick(&p, &["data", "label", "unit", "min", "max"]);
            s.get("data")?;
            s.insert("kind".into(), json!(if p.get("kind").and_then(Value::as_str) == Some("bar") { "bar" } else { "line" }));
            Some(json!({ "type": "Sparkline", "props": s }))
        }
        "Badge" | "Progress" => Some(bare(el)),
        // A row stays a row: a second big number beside the hero would compete with it.
        "KeyValue" => {
            let row = p.get("items")?.as_array()?.first()?.clone();
            Some(json!({ "type": "KeyValue", "props": { "items": [row] } }))
        }
        _ => as_metric(el),
    }
}

/// Layouts derived from `spec` for the smaller sizes, by size, each a list of candidates in order of
/// preference (the caller keeps the first that fits): "1x1" the hero alone (a Ring or Gauge as it is, else
/// as a Metric), "2x1" the hero and one secondary fact in a row. Empty when the spec has no hero.
pub fn derive(spec: &Value) -> Vec<(&'static str, Vec<Value>)> {
    let mut all = Vec::new();
    flatten(spec, &mut all);
    let hero = all
        .iter()
        .position(|e| HEROES.contains(&e["type"].as_str().unwrap_or("")))
        .or_else(|| all.iter().position(|e| e["type"] == "KeyValue"));
    let Some(at) = hero else { return Vec::new() };
    let hero_el = all[at];
    let Some(metric) = as_metric(hero_el) else { return Vec::new() };
    let mut s = Vec::new();
    if matches!(hero_el["type"].as_str(), Some("Ring" | "Gauge")) {
        s.push(bare(hero_el));
    }
    s.push(metric.clone());
    let mut out = vec![("1x1", s)];
    // The secondary: the first fact after the hero (a KeyValue hero's next row first), else the first before it.
    let next_row = (hero_el["type"] == "KeyValue")
        .then(|| hero_el["props"]["items"].as_array().filter(|r| r.len() > 1).map(|r| json!({ "type": "KeyValue", "props": { "items": [r[1].clone()] } })))
        .flatten();
    let others = all.iter().enumerate().filter(|(i, e)| *i != at && SECONDARY.contains(&e["type"].as_str().unwrap_or(""))).map(|(i, e)| (i, *e));
    let mut ordered: Vec<(usize, &Value)> = others.collect();
    ordered.sort_by_key(|(i, e)| {
        // A trend reads best beside a number, then whatever follows the hero in reading order.
        let trend = matches!(e["type"].as_str(), Some("Sparkline" | "Chart"));
        (!trend, *i < at, *i)
    });
    let second = next_row.as_ref().and_then(as_secondary).or_else(|| ordered.iter().find_map(|(_, e)| as_secondary(e)));
    if let Some(second) = second {
        let trend = second["type"] == "Sparkline";
        let (a, b) = if trend { (5, 7) } else { (6, 6) };
        let mut left = metric.clone();
        left["props"]["span"] = json!(a);
        let mut right = second;
        right["props"]["span"] = json!(b);
        out.push(("2x1", vec![json!({ "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [left, right] })]));
    }
    out
}

/// Sizes `derive` fills for a tile of `size`: S below anything larger, M below a tile at least two wide.
pub fn derivable(size: &str) -> Vec<&'static str> {
    let Some((w, h)) = os_bento::parse_size(size) else { return Vec::new() };
    let mut out = Vec::new();
    if (w, h) != (1, 1) {
        out.push("1x1");
    }
    if w >= 2 && (w, h) != (2, 1) {
        out.push("2x1");
    }
    out
}

/// Three worked tiles with all four layouts (render_ui arguments, L as `spec`): CI, weather and media.
/// They pass every check at every size (the tests), so the guide can show them as they are.
pub fn examples() -> Vec<Value> {
    let ci_hero = json!({ "type": "Metric", "props": { "label": "{{branch}}", "value": "{{status|upper}}" } });
    let ci_runs = |n: u32| json!({ "type": "Heatmap", "props": { "data": format!("{{{{runs|tail:{n}}}}}"), "rows": 1, "levels": 2, "label": format!("Last {n} runs") } });
    let rerun = json!({ "type": "Button", "props": { "label": "Rerun", "icon": "refresh-cw", "prompt": "Rerun the failed CI job" } });
    let span = |mut el: Value, n: u32| {
        el["props"]["span"] = json!(n);
        el
    };
    let ci = json!({
        "id": "ci", "title": "CI", "size": "2x2",
        "source": { "url": "https://ci.example.com/api/status.json", "every": 60 },
        "views": {
            "1x1": ci_hero,
            "2x1": { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [span(ci_hero.clone(), 5), span(ci_runs(12), 7)] },
            "4x2": { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [
                { "type": "Stack", "props": { "span": 4, "gap": 16 }, "children": [ci_hero, { "type": "KeyValue", "props": { "items": [
                    { "key": "Failing", "value": "{{failing}}" }, { "key": "Started", "value": "{{started|ago}}" }, { "key": "Took", "value": "{{seconds|round}} s" }] } }, rerun] },
                { "type": "Stack", "props": { "span": 8, "gap": 16 }, "children": [
                    { "type": "Heatmap", "props": { "data": "{{matrix}}", "rows": 3, "levels": 2, "labels": ["main", "fix-timer", "catalog"], "label": "Branches by run" } },
                    { "type": "Chart", "props": { "kind": "bar", "data": "{{durations|tail:20}}", "label": "Duration", "unit": "s" } }] }] }
        },
        "spec": { "type": "Stack", "props": { "gap": 16 }, "children": [
            { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [span(ci_hero.clone(), 5), span(ci_runs(12), 7)] },
            { "type": "KeyValue", "props": { "items": [{ "key": "Failing", "value": "{{failing}}" }, { "key": "Started", "value": "{{started|ago}}" }] } },
            rerun] }
    });
    let now = json!({ "type": "Metric", "props": { "label": "{{current.weather_code|weather}}", "value": "{{current.temperature_2m|round}}", "unit": "°" } });
    let hours = |n: u32, kind: &str| json!({ "type": "Chart", "props": { "kind": kind, "data": format!("{{{{hourly.temperature_2m|take:{n}}}}}"), "label": format!("Next {n} h"), "unit": "°" } });
    let weather = json!({
        "id": "weather", "title": "Istanbul", "size": "2x2",
        "source": { "url": "https://api.open-meteo.com/v1/forecast?latitude=41.01&longitude=28.97&current=temperature_2m,weather_code&hourly=temperature_2m,precipitation_probability&daily=temperature_2m_max,temperature_2m_min&forecast_days=7&timezone=auto", "every": 900 },
        "views": {
            "1x1": now,
            "2x1": { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [span(now.clone(), 5),
                { "type": "Sparkline", "props": { "span": 7, "kind": "bar", "data": "{{hourly.temperature_2m|take:6}}", "label": "Next 6 h" } }] },
            "4x2": { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [
                { "type": "Stack", "props": { "span": 4, "gap": 16 }, "children": [now, { "type": "KeyValue", "props": { "items": [
                    { "key": "Rain", "value": "{{hourly.precipitation_probability[0]}} %" },
                    { "key": "High", "value": "{{daily.temperature_2m_max[0]|round}}°" },
                    { "key": "Low", "value": "{{daily.temperature_2m_min[0]|round}}°" }] } }] },
                { "type": "Stack", "props": { "span": 8, "gap": 16 }, "children": [hours(24, "line"),
                    { "type": "Chart", "props": { "kind": "bar", "data": "{{daily.temperature_2m_max}}", "label": "7 days", "unit": "°" } }] }] }
        },
        "spec": { "type": "Stack", "props": { "gap": 16 }, "children": [
            { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [span(now.clone(), 6),
                { "type": "KeyValue", "props": { "span": 6, "items": [{ "key": "Rain", "value": "{{hourly.precipitation_probability[0]}} %" }] } }] },
            hours(12, "line")] }
    });
    let ctl = |cmd: &str| json!(["playerctl", cmd]);
    let key = |icon: &str, label: &str, cmd: &str| json!({ "type": "Button", "props": { "icon": icon, "label": label, "run": ctl(cmd) } });
    let keys = |all: bool| {
        let mut k = vec![key("play", "{{toggle}}", "play-pause"), key("skip-forward", "Next", "next")];
        if all {
            k.insert(0, key("skip-back", "Previous", "previous"));
        }
        json!({ "type": "Stack", "props": { "direction": "horizontal", "gap": 8 }, "children": k })
    };
    let song = json!({ "type": "Stack", "props": { "gap": 4 }, "children": [
        { "type": "Heading", "props": { "text": "{{title}}", "level": 3 } },
        { "type": "Text", "props": { "text": "{{artist}}", "tone": "muted" } }] });
    let media = json!({
        "id": "now-playing", "title": "Now playing", "size": "2x2",
        "source": { "media": true },
        "views": {
            "1x1": { "type": "Ring", "props": { "value": "{{progress}}", "max": 100, "label": "{{toggle}}" } },
            "2x1": { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [span(song.clone(), 8), span(keys(false), 4)] },
            "4x2": { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [
                { "type": "Image", "props": { "span": 4, "src": "{{art}}", "tone": "color", "fit": "cover" } },
                { "type": "Stack", "props": { "span": 8, "gap": 16 }, "children": [song.clone(),
                    { "type": "Progress", "props": { "value": "{{progress}}", "style": "bar" } },
                    { "type": "KeyValue", "props": { "items": [{ "key": "Album", "value": "{{album}}" }, { "key": "Time", "value": "{{time}}" }, { "key": "Player", "value": "{{player}}" }] } },
                    keys(true)] }] }
        },
        "spec": { "type": "Grid", "props": { "columns": 12, "gap": 16 }, "children": [
            { "type": "Image", "props": { "span": 5, "src": "{{art}}", "tone": "color", "fit": "cover" } },
            { "type": "Stack", "props": { "span": 7, "gap": 16 }, "children": [song,
                { "type": "Progress", "props": { "value": "{{progress}}", "style": "bar" } }, keys(false)] }] }
    });
    vec![ci, weather, media]
}

/// The examples as the guide prints them: one line per tile.
pub fn examples_text() -> String {
    examples().iter().map(|e| e.to_string()).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metric(label: &str, value: &str) -> Value {
        json!({ "type": "Metric", "props": { "label": label, "value": value, "span": 4, "key": label } })
    }

    #[test]
    fn info_counts_elements_and_facts() {
        let s = json!({ "type": "Grid", "children": [metric("CPU", "{{cpu|round}}"), { "type": "List", "props": { "items": "{{runs|take:12}}" } }] });
        assert_eq!(info(&s), Info { elements: 2, facts: 13 });
        let lit = json!({ "type": "KeyValue", "props": { "items": [{ "key": "a", "value": "1" }, { "key": "b", "value": "{{b}}" }] } });
        assert_eq!(info(&lit), Info { elements: 1, facts: 3 }, "two literal rows and one binding");
        let clock = json!({ "type": "Text", "props": { "text": "{{clock|time}}" } });
        assert_eq!(info(&clock).facts, 0, "the clock is not a fact");
    }

    #[test]
    fn missing_sizes_are_named() {
        let s = metric("CPU", "{{cpu}}");
        let l = lint("2x2", &s, None);
        assert!(l[0].starts_with("VIEWS missing S 1x1, M 2x1, XL 4x2"), "{l:?}");
        let views: Map<String, Value> = [("1x1", metric("CPU", "{{cpu}}"))].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let l = lint("2x2", &json!({ "type": "Stack", "children": [metric("CPU", "{{cpu}}"), metric("Mem", "{{mem}}")] }), Some(&views));
        assert!(l[0].starts_with("VIEWS missing M 2x1, XL 4x2"), "{l:?}");
        assert_eq!(l.len(), 1, "L adds a metric over S: {l:?}");
    }

    #[test]
    fn a_larger_layout_must_show_more() {
        let one = metric("CPU", "{{cpu}}");
        let two = json!({ "type": "Grid", "children": [metric("CPU", "{{cpu}}"), { "type": "Sparkline", "props": { "data": "{{load|tail:30}}" } }] });
        let views: Map<String, Value> =
            [("1x1", one.clone()), ("2x1", two.clone()), ("4x2", two.clone())].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let l = lint("2x2", &two, Some(&views));
        assert_eq!(l.len(), 2, "{l:?}");
        assert!(l[0].starts_with("VIEWS 2x2 shows no more than 2x1"), "{l:?}");
        assert!(l[1].starts_with("VIEWS 4x2 shows no more than 2x2"), "{l:?}");
        // A wider list (take:12 over take:6) is more.
        let list = |n: u32| json!({ "type": "List", "props": { "items": format!("{{{{runs|take:{n}}}}}") } });
        assert!(info(&list(12)).adds_to(&info(&list(6))) && !info(&list(6)).adds_to(&info(&list(6))));
    }

    #[test]
    fn derives_s_and_m_from_the_hero() {
        let l = json!({ "type": "Stack", "props": { "gap": 16 }, "children": [
            { "type": "Heading", "props": { "text": "Build" } },
            { "type": "Grid", "children": [
                { "type": "Display", "props": { "value": "{{temp|round}}", "unit": "°", "label": "Now", "span": 6 } },
                { "type": "KeyValue", "props": { "items": [{ "key": "Rain", "value": "{{rain}} %" }] } }] },
            { "type": "Chart", "props": { "kind": "bar", "data": "{{hours|take:12}}", "label": "Next 12 h" } }] });
        let d = derive(&l);
        assert_eq!(d[0].0, "1x1");
        assert_eq!(d[0].1, vec![json!({ "type": "Metric", "props": { "label": "Now", "value": "{{temp|round}}", "unit": "°" } })]);
        assert_eq!(d[1].0, "2x1");
        let m = &d[1].1[0];
        assert_eq!(m["children"][0]["type"], "Metric");
        assert_eq!(m["children"][1], json!({ "type": "Sparkline", "props": { "data": "{{hours|take:12}}", "label": "Next 12 h", "kind": "bar", "span": 7 } }), "the chart's series as a trend");
    }

    #[test]
    fn derives_from_a_ring_a_keyvalue_or_nothing() {
        let ring = json!({ "type": "Stack", "children": [
            { "type": "Ring", "props": { "value": "{{disk}}", "max": 100, "label": "Disk", "key": "disk" } },
            { "type": "Metric", "props": { "label": "Free", "value": "{{free}}", "unit": "GB" } }] });
        let d = derive(&ring);
        assert_eq!(d[0].1.len(), 2, "the ring as it is, then as a number");
        assert_eq!(d[0].1[0], json!({ "type": "Ring", "props": { "value": "{{disk}}", "max": 100, "label": "Disk" } }), "no key in a new layout");
        assert_eq!(d[1].1[0]["children"][1]["props"]["label"], "Free");
        let kv = json!({ "type": "KeyValue", "props": { "items": [{ "key": "Branch", "value": "{{branch}}" }, { "key": "Took", "value": "{{secs}} s" }] } });
        let d = derive(&kv);
        assert_eq!(d[0].1[0], json!({ "type": "Metric", "props": { "label": "Branch", "value": "{{branch}}" } }));
        assert_eq!(d[1].1[0]["children"][1]["props"]["items"][0]["key"], "Took", "the next row is the secondary, as a row");
        let prose = json!({ "type": "Stack", "children": [{ "type": "Text", "props": { "text": "Call the bank." } }] });
        assert!(derive(&prose).is_empty(), "no hero, no made-up glance");
        let lone = metric("CPU", "{{cpu}}");
        assert_eq!(derive(&lone).len(), 1, "a hero alone has no M");
    }

    #[test]
    fn derivable_sizes_are_below_the_tile() {
        assert_eq!(derivable("2x2"), vec!["1x1", "2x1"]);
        assert_eq!(derivable("4x2"), vec!["1x1", "2x1"]);
        assert_eq!(derivable("2x1"), vec!["1x1"]);
        assert_eq!(derivable("1x2"), vec!["1x1"]);
        assert!(derivable("1x1").is_empty());
    }
    /// The worked examples pass every check at all four sizes and the VIEWS lint has nothing to say.
    #[test]
    fn examples_are_clean_at_all_four_sizes() {
        for e in examples() {
            let id = e["id"].as_str().unwrap();
            let size = e["size"].as_str().unwrap();
            let r = crate::spec::Report::check(&e["spec"], "spec");
            assert!(r.errors.is_empty(), "{id}: {:?}", r.errors);
            let v = crate::taste::judge(&e["spec"], "spec", size, true);
            assert!(v.errors.is_empty() && v.size == size, "{id} spec: {v:?}");
            assert!(v.lints.is_empty(), "{id} spec: {:?}", v.lints);
            let mut fixed = Vec::new();
            let (views, lints) = crate::tiles::check_views(&e, size, &mut fixed).unwrap_or_else(|err| panic!("{id}: {err}"));
            assert!(lints.is_empty(), "{id}: {lints:?}");
            let views = views.unwrap();
            assert!(lint(size, &e["spec"], Some(&views)).is_empty(), "{id}: {:?}", lint(size, &e["spec"], Some(&views)));
        }
    }
}
