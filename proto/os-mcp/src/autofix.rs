//! AutoFix: deterministic repairs of the mistakes that used to bounce a whole turn back to the model.
//! render_ui, render_many, tile_kit and tile_patch run every element tree through it before the checks
//! (spec.rs) and the taste rules (taste.rs). Each repair has exactly one obvious answer:
//!   - an unknown component or prop name -> the closest known one (case, a typo, a common alias);
//!     props written beside `type` instead of inside `props` move in; colour props go (there are none)
//!   - an enum value in the wrong case -> the listed spelling; a number or boolean written as a string ->
//!     the number or boolean; a number out of its range -> clamped
//!   - a missing required prop with a safe default: an interactive element's `key`, an enum's first value
//!   - text that overflows its slot -> cut with an ellipsis (key labels, chip and menu labels, labels) or
//!     scrolled (a long Heading gets marquee)
//!   - too many items -> the first N (Checklist 12, Keypad 30, Ring 4 segments, Chart the last 200 points,
//!     actions 3, menu 6)
//! Whatever cannot be fixed this way is left for the checks to report. The caller gets one short line.
use crate::spec;
use serde_json::{json, Map, Value};

/// Interactive or keyed components: they need a `key` (spec.rs INTERACTIVE and KEYED).
const NEEDS_KEY: &[&str] = &["Checklist", "Toggle", "Slider", "Stepper", "Segmented", "Input", "Form", "Timer"];
/// Names models reach for that the catalog spells differently.
const TYPE_ALIASES: &[(&str, &str)] = &[
    ("Column", "Stack"),
    ("VStack", "Stack"),
    ("Row", "Stack"),
    ("HStack", "Stack"),
    ("Box", "Stack"),
    ("Container", "Stack"),
    ("View", "Stack"),
    ("Label", "Text"),
    ("Paragraph", "Text"),
    ("Title", "Heading"),
    ("Header", "Heading"),
    ("Stat", "Metric"),
    ("Number", "Metric"),
    ("Kpi", "Metric"),
    ("Checkbox", "Checklist"),
    ("Todo", "Checklist"),
    ("TodoList", "Checklist"),
    ("Switch", "Toggle"),
    ("TextField", "Input"),
    ("TextInput", "Input"),
    ("Field", "Input"),
    ("Bullets", "List"),
    ("ProgressBar", "Progress"),
    ("Img", "Image"),
    ("Picture", "Image"),
    ("Link", "LinkCard"),
    ("Separator", "Divider"),
    ("Hr", "Divider"),
    ("Stopwatch", "Timer"),
    ("Clock", "Timer"),
];
const PROP_ALIASES: &[(&str, &str)] = &[("content", "text"), ("body", "text"), ("caption", "label"), ("name", "label"), ("rows", "items"), ("values", "data"), ("series", "data"), ("href", "url"), ("link", "url"), ("onClick", "do"), ("on_click", "do"), ("onPress", "do"), ("action", "do"), ("command", "run"), ("cols", "columns"), ("txt", "text")];
const COLOUR_PROPS: &[&str] = &["color", "colour", "background", "bg", "fill", "backgroundColor", "textColor"];
const CHECKLIST_MAX: usize = 12;
const KEYPAD_MAX: usize = 30;
const RING_SEGMENTS: usize = 4;
const CHART_POINTS: usize = 200;
const KEY_LABEL_MAX: usize = 8;
const LABEL_MAX: usize = 18;
const CHIP_LABEL_MAX: usize = 18;
const MENU_LABEL_MAX: usize = 28;
/// A Heading longer than this scrolls instead of wrapping out of its line.
const HEADING_MARQUEE: usize = 48;

/// Edit distance with adjacent transpositions (optimal string alignment), for typos.
pub(crate) fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=b.len() {
        d[0][j] = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// The one known name `word` most likely meant: the same name in another case or with `_`/`-`, else
/// a unique closest name within a small typo distance. None when unsure.
pub fn closest<'a>(word: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let fold = |s: &str| s.to_lowercase().replace(['_', '-', ' '], "");
    let w = fold(word);
    let known: Vec<&str> = known.into_iter().collect();
    if let Some(k) = known.iter().find(|k| fold(k) == w) {
        return Some(k);
    }
    if w.chars().count() < 4 {
        return None;
    }
    let max = if w.chars().count() >= 8 { 2 } else { 1 };
    let mut best: Vec<(usize, &str)> = known.iter().map(|k| (distance(&w, &fold(k)), *k)).filter(|(d, _)| *d <= max).collect();
    best.sort_by_key(|(d, _)| *d);
    match best.as_slice() {
        [(d, k), rest @ ..] if rest.first().map_or(true, |(d2, _)| d2 > d) => Some(k),
        _ => None,
    }
}

/// `s` cut to `max` characters, the last one an ellipsis.
fn ellipsis(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect::<String>().trim_end().to_string();
    out.push('…');
    out
}

fn is_binding(v: &Value) -> bool {
    v.as_str().is_some_and(|s| s.contains("{{") || s.starts_with('='))
}

/// What one tree's repairs were, for the caller's one line.
#[derive(Default, Debug)]
pub struct Fixes {
    pub notes: Vec<String>,
    keys: Vec<String>,
}

impl Fixes {
    fn note(&mut self, s: String) {
        self.notes.push(s);
    }

    /// The one short line: "autofix 3: Column->Stack, props.colr->tone, items 15->12" (None when nothing).
    pub fn line(&self) -> Option<String> {
        if self.notes.is_empty() {
            return None;
        }
        let mut shown: Vec<&str> = self.notes.iter().map(String::as_str).take(6).collect();
        let more = self.notes.len().saturating_sub(shown.len());
        let tail = if more > 0 { format!(" +{more}") } else { String::new() };
        shown.dedup();
        Some(format!("autofix {}: {}{tail}", self.notes.len(), shown.join(", ")))
    }

    /// A fresh key for an element of `ty` (stable: the type and a number).
    fn key_for(&mut self, ty: &str, label: Option<&str>) -> String {
        let base: String = label
            .map(|l| l.chars().filter(|c| c.is_ascii_alphanumeric() || *c == ' ').collect::<String>().trim().to_lowercase().replace(' ', "-"))
            .filter(|l| !l.is_empty() && l.len() <= 24)
            .unwrap_or_else(|| ty.to_lowercase());
        let mut k = base.clone();
        let mut n = 2;
        while self.keys.contains(&k) {
            k = format!("{base}-{n}");
            n += 1;
        }
        self.keys.push(k.clone());
        k
    }
}

fn components() -> &'static Map<String, Value> {
    spec::catalog()["components"].as_object().expect("catalog.json has components")
}

/// The keys already in a tree, so a generated key never collides with one the agent wrote.
fn collect_keys(el: &Value, out: &mut Vec<String>) {
    if let Some(k) = el["props"]["key"].as_str() {
        out.push(k.to_string());
    }
    for c in el["children"].as_array().into_iter().flatten() {
        collect_keys(c, out);
    }
}

/// Repairs an element tree in place; `fixes` collects what changed.
pub fn tree(el: &mut Value, path: &str, fixes: &mut Fixes) {
    if fixes.keys.is_empty() {
        collect_keys(el, &mut fixes.keys);
    }
    walk(el, path, fixes);
}

fn walk(el: &mut Value, path: &str, fixes: &mut Fixes) {
    let Some(obj) = el.as_object_mut() else { return };
    // The type.
    let ty = obj.get("type").and_then(Value::as_str).unwrap_or("").to_string();
    let mut horizontal = false;
    if !ty.is_empty() && !components().contains_key(&ty) {
        let alias = TYPE_ALIASES.iter().find(|(a, _)| a.eq_ignore_ascii_case(&ty)).map(|(_, t)| *t);
        horizontal = ["Row", "HStack"].iter().any(|r| r.eq_ignore_ascii_case(&ty));
        if let Some(t) = alias.or_else(|| closest(&ty, components().keys().map(String::as_str))) {
            fixes.note(format!("{ty}->{t}"));
            obj.insert("type".into(), json!(t));
        }
    }
    let ty = obj.get("type").and_then(Value::as_str).unwrap_or("").to_string();
    let Some(def) = components().get(&ty) else { return };
    let schema = def["props"].as_object().cloned().unwrap_or_default();
    let common = spec::catalog()["common"].as_object().cloned().unwrap_or_default();
    let known = |k: &str| schema.contains_key(k) || common.contains_key(k);
    // Props written beside type move into props.
    if !obj.get("props").is_some_and(Value::is_object) {
        if obj.get("props").is_some_and(|p| !p.is_null()) {
            return;
        }
        obj.insert("props".into(), json!({}));
    }
    let stray: Vec<String> = obj.keys().filter(|k| !["type", "props", "children"].contains(&k.as_str()) && known(k)).cloned().collect();
    for k in stray {
        if let Some(v) = obj.remove(&k) {
            obj["props"][&k] = v;
            fixes.note(format!("{k} moved into props"));
        }
    }
    if horizontal && ty == "Stack" && obj["props"].get("direction").is_none() {
        obj["props"]["direction"] = json!("horizontal");
    }
    let props = obj.get_mut("props").and_then(Value::as_object_mut).expect("props is an object");
    // Unknown and colour props.
    let names: Vec<String> = props.keys().cloned().collect();
    for k in names {
        if known(&k) {
            continue;
        }
        if COLOUR_PROPS.iter().any(|c| c.eq_ignore_ascii_case(&k)) {
            props.remove(&k);
            fixes.note(format!("{k} dropped (no colours)"));
            continue;
        }
        let alias = PROP_ALIASES.iter().find(|(a, _)| a.eq_ignore_ascii_case(&k)).map(|(_, t)| *t).filter(|t| schema.contains_key(*t));
        let to = alias.or_else(|| closest(&k, schema.keys().chain(common.keys()).map(String::as_str)));
        if let Some(to) = to.filter(|t| !props.contains_key(*t)) {
            let v = props.remove(&k).unwrap_or(Value::Null);
            props.insert(to.to_string(), v);
            fixes.note(format!("{k}->{to}"));
        }
    }
    // Values: enum case, numbers and booleans as strings, ranges.
    for (k, p) in schema.iter().chain(common.iter()) {
        let Some(v) = props.get_mut(k) else { continue };
        if v.is_null() || is_binding(v) {
            continue;
        }
        let ty_name = p["type"].as_str().unwrap_or("");
        if let (Some(allowed), Some(s)) = (p["enum"].as_array(), v.as_str()) {
            let hit = allowed.iter().filter_map(Value::as_str).find(|a| *a != s && a.eq_ignore_ascii_case(s.trim()));
            if let Some(a) = hit {
                fixes.note(format!("{k} {s}->{a}"));
                *v = json!(a);
            }
        }
        if ty_name == "tone" {
            if let Some(s) = v.as_str() {
                if let Some(t) = spec::tones().into_iter().find(|t| *t != s && t.eq_ignore_ascii_case(s.trim())) {
                    fixes.note(format!("tone {s}->{t}"));
                    *v = json!(t);
                }
            }
        }
        if ty_name == "icon" {
            if let Some(name) = v.as_str().filter(|n| !spec::icon_names().contains(n)).map(String::from) {
                match closest(&name, spec::icon_names().iter().copied()) {
                    Some(c) => {
                        fixes.note(format!("icon {name}->{c}"));
                        *v = json!(c);
                    }
                    None if p["required"].as_bool() != Some(true) => {
                        fixes.note(format!("icon {name} dropped"));
                        *v = Value::Null;
                    }
                    None => {}
                }
            }
        }
        match (ty_name, v.clone()) {
            ("number" | "integer", Value::String(s)) => {
                if let Ok(n) = s.trim().trim_end_matches('%').trim().parse::<f64>() {
                    *v = if ty_name == "integer" || n.fract() == 0.0 { json!(n.round() as i64) } else { json!(n) };
                    fixes.note(format!("{k} \"{s}\"->{v}"));
                }
            }
            ("integer", Value::Number(n)) if n.as_f64().is_some_and(|x| x.fract() != 0.0) => {
                let (was, r) = (n.to_string(), n.as_f64().unwrap_or(0.0).round() as i64);
                fixes.note(format!("{k} {was}->{r}"));
                *v = json!(r);
            }
            ("boolean" | "switch", Value::String(s)) if ["true", "false"].contains(&s.trim().to_lowercase().as_str()) => {
                let b = s.trim().eq_ignore_ascii_case("true");
                fixes.note(format!("{k} \"{s}\"->{b}"));
                *v = json!(b);
            }
            _ => {}
        }
        if let Some(n) = v.as_f64() {
            let (lo, hi) = (p["min"].as_f64(), p["max"].as_f64());
            let c = n.max(lo.unwrap_or(f64::MIN)).min(hi.unwrap_or(f64::MAX));
            if c != n {
                *v = if c.fract() == 0.0 { json!(c as i64) } else { json!(c) };
                fixes.note(format!("{k} {n}->{v} (range)"));
            }
        }
    }
    props.retain(|_, v| !v.is_null());
    // Missing required props with a safe default.
    for (k, p) in &schema {
        if p["required"].as_bool() != Some(true) || props.get(k).is_some_and(|v| !v.is_null()) || k == "key" {
            continue;
        }
        if let Some(first) = p["enum"].as_array().and_then(|e| e.first()) {
            props.insert(k.clone(), first.clone());
            fixes.note(format!("{ty}.{k}={}", first.as_str().unwrap_or("")));
        }
    }
    if NEEDS_KEY.contains(&ty.as_str()) && !props.get("key").and_then(Value::as_str).is_some_and(|k| !k.is_empty()) {
        let label = props.get("label").and_then(Value::as_str).filter(|l| !l.contains("{{")).map(String::from);
        let k = fixes.key_for(&ty, label.as_deref());
        fixes.note(format!("{ty} key \"{k}\""));
        props.insert("key".into(), json!(k));
    }
    // Overflow and too many items.
    cap(props, &ty, path, fixes);
    // Children.
    if let Some(kids) = obj.get_mut("children").and_then(Value::as_array_mut) {
        for (i, c) in kids.iter_mut().enumerate() {
            walk(c, &format!("{path}.children[{i}]"), fixes);
        }
    }
}

fn cap(props: &mut Map<String, Value>, ty: &str, _path: &str, fixes: &mut Fixes) {
    let mut truncate = |key: &str, max: usize, from_end: bool, fixes: &mut Fixes| {
        if let Some(a) = props.get_mut(key).and_then(Value::as_array_mut).filter(|a| a.len() > max) {
            let n = a.len();
            if from_end {
                a.drain(..n - max);
            } else {
                a.truncate(max);
            }
            fixes.note(format!("{ty}.{key} {n}->{max}"));
        }
    };
    match ty {
        "Checklist" => truncate("items", CHECKLIST_MAX, false, fixes),
        "Keypad" => truncate("keys", KEYPAD_MAX, false, fixes),
        "Ring" => truncate("segments", RING_SEGMENTS, false, fixes),
        "Chart" | "Sparkline" => truncate("data", CHART_POINTS, true, fixes),
        "Actions" => {
            if let Some(items) = props.get_mut("items") {
                items_cap(items, "actions", fixes);
            }
        }
        _ => {}
    }
    if let Some(m) = props.get_mut("menu") {
        items_cap(m, "menu", fixes);
    }
    if ty == "Keypad" {
        for k in props.get_mut("keys").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(l) = k.get("label").and_then(Value::as_str).filter(|l| l.chars().count() > KEY_LABEL_MAX) {
                let cut = ellipsis(l, KEY_LABEL_MAX);
                fixes.note(format!("key \"{l}\"->\"{cut}\""));
                k["label"] = json!(cut);
            }
        }
    }
    let label_keys: &[&str] = match ty {
        "Badge" => &["text"],
        "Button" | "Metric" | "Display" | "Gauge" | "Progress" | "Chart" | "Delta" | "Countdown" | "Ring" | "Sparkline" | "Heatmap" | "Rating" | "Toggle"
        | "Slider" | "Stepper" | "Segmented" | "Input" | "Calendar" | "Icon" | "Timer" => &["label"],
        _ => &[],
    };
    for k in label_keys {
        if let Some(l) = props.get(*k).and_then(Value::as_str).filter(|l| !l.contains("{{") && l.chars().count() > LABEL_MAX) {
            let cut = ellipsis(l, LABEL_MAX);
            fixes.note(format!("label \"{}\"->…", ellipsis(l, 10)));
            props.insert((*k).to_string(), json!(cut));
        }
    }
    if ty == "Heading" && props.get("marquee").is_none() {
        if props.get("text").and_then(Value::as_str).is_some_and(|t| !t.contains("{{") && t.chars().count() > HEADING_MARQUEE) {
            props.insert("marquee".into(), json!(true));
            fixes.note("long Heading->marquee".into());
        }
    }
}

/// `actions` (3) or `menu` (6): too many items keep the first; labels too long are cut.
pub fn items_cap(items: &mut Value, what: &str, fixes: &mut Fixes) {
    let (max, label_max) = if what == "menu" { (spec::MENU_MAX, MENU_LABEL_MAX) } else { (spec::ACTIONS_MAX, CHIP_LABEL_MAX) };
    let Some(a) = items.as_array_mut() else { return };
    if a.len() > max {
        fixes.note(format!("{what} {}->{max}", a.len()));
        a.truncate(max);
    }
    for it in a.iter_mut() {
        if let Some(l) = it.get("label").and_then(Value::as_str).filter(|l| l.chars().count() > label_max) {
            let cut = ellipsis(l, label_max);
            fixes.note(format!("{what} label \"{}\"->…", ellipsis(l, 10)));
            it["label"] = json!(cut);
        }
    }
}

/// The tile's own arguments: a size, material or salience in the wrong case, `every` as a string.
pub fn args(args: &mut Value, fixes: &mut Fixes) {
    // The id under another name, or as a number: the tile's id all the same.
    if !args.get("id").is_some_and(Value::is_string) {
        let alias = ["tile_id", "tileId"].into_iter().find_map(|k| args.get(k).and_then(Value::as_str).map(|v| (k, v.to_string())));
        if let Some((k, v)) = alias {
            fixes.note(format!("{k}->id"));
            args["id"] = json!(v);
        } else if let Some(n) = args.get("id").filter(|v| v.is_number()).map(Value::to_string) {
            fixes.note(format!("id {n}->\"{n}\""));
            args["id"] = json!(n);
        }
    }
    for (key, allowed) in [("size", crate::tiles::SIZES), ("material", crate::tiles::MATERIALS), ("salience", crate::tiles::SALIENCE)] {
        let Some(s) = args.get(key).and_then(Value::as_str).map(str::to_string) else { continue };
        let folded = s.trim().to_lowercase().replace(['×', '*', ' '], "x");
        if !allowed.contains(&s.as_str()) {
            if let Some(a) = allowed.iter().find(|a| **a == folded) {
                fixes.note(format!("{key} {s}->{a}"));
                args[key] = json!(a);
            }
        }
    }
    if let Some(e) = args.pointer("/source/every").and_then(Value::as_str).and_then(|s| s.trim().parse::<u64>().ok()) {
        args["source"]["every"] = json!(e);
        fixes.note(format!("every \"{e}\"->{e}"));
    }
    for what in ["actions", "menu"] {
        if let Some(items) = args.get_mut(what) {
            items_cap(items, what, fixes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::Report;

    fn fix(mut spec: Value) -> (Value, Fixes) {
        let mut f = Fixes::default();
        tree(&mut spec, "spec", &mut f);
        (spec, f)
    }

    #[test]
    fn closest_names_only_when_sure() {
        let known = ["text", "tone", "size", "marquee", "typewriter"];
        assert_eq!(closest("Text", known), Some("text"));
        assert_eq!(closest("marque", known), Some("marquee"));
        assert_eq!(closest("typewritter", known), Some("typewriter"));
        assert_eq!(closest("xyz", known), None);
        assert_eq!(closest("tine", ["tone", "time"]), None, "two equally close names: unsure");
    }

    #[test]
    fn unknown_types_and_props_are_renamed() {
        let (s, f) = fix(json!({ "type": "Column", "props": { "gap": 16 }, "children": [
            { "type": "Heding", "props": { "txt": "Hi", "level": "2" } },
            { "type": "Metric", "label": "CPU", "props": { "value": "{{cpu}}", "colour": "red", "tone": "Accent", "icon": "Cpu" } },
            { "type": "Badge", "props": { "text": "x", "icon": "book-open" } },
            { "type": "Row", "children": [{ "type": "Text", "props": { "content": "x" } }] }
        ] }));
        assert_eq!(s["type"], "Stack");
        assert_eq!(s["children"][0]["type"], "Heading");
        assert_eq!(s["children"][0]["props"]["text"], "Hi");
        assert_eq!(s["children"][0]["props"]["level"], 2);
        assert_eq!(s["children"][1]["props"]["label"], "CPU");
        assert!(s["children"][1]["props"].get("colour").is_none());
        assert_eq!(s["children"][1]["props"]["tone"], "accent");
        assert_eq!(s["children"][1]["props"]["icon"], "cpu");
        assert!(s["children"][2]["props"].get("icon").is_none(), "an unknown icon with no near name goes");
        assert_eq!(s["children"][3]["type"], "Stack");
        assert_eq!(s["children"][3]["props"]["direction"], "horizontal");
        assert_eq!(s["children"][3]["children"][0]["props"]["text"], "x");
        let r = Report::check(&s, "spec");
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        let line = f.line().unwrap();
        assert!(line.starts_with("autofix ") && line.contains("Column->Stack"), "{line}");
    }

    #[test]
    fn missing_keys_enums_and_ranges_get_safe_values() {
        let (s, _) = fix(json!({ "type": "Stack", "children": [
            { "type": "Checklist", "props": { "label": "Groceries", "items": (0..15).map(|i| format!("item {i}")).collect::<Vec<_>>() } },
            { "type": "Toggle", "props": { "label": "Lights", "value": "true" } },
            { "type": "Pattern", "props": { "density": 3 } },
            { "type": "Chart", "props": { "data": (0..250).collect::<Vec<_>>(), "est": true } }
        ] }));
        let kids = &s["children"];
        assert_eq!(kids[0]["props"]["key"], "groceries");
        assert_eq!(kids[0]["props"]["items"].as_array().unwrap().len(), 12);
        assert_eq!(kids[1]["props"]["key"], "lights");
        assert_eq!(kids[1]["props"]["value"], true);
        assert_eq!(kids[2]["props"]["kind"], "halftone");
        assert_eq!(kids[3]["props"]["data"].as_array().unwrap().len(), 200);
        assert_eq!(kids[3]["props"]["data"][0], 50, "a chart keeps the latest points");
        let r = Report::check(&s, "spec");
        assert!(r.errors.is_empty(), "{:?}", r.errors);
    }

    #[test]
    fn overflowing_text_is_cut_or_scrolled() {
        let (s, f) = fix(json!({ "type": "Stack", "children": [
            { "type": "Heading", "props": { "text": "A heading that is far too long to sit on one line of a tile" } },
            { "type": "Metric", "props": { "label": "Average response time", "value": "{{x}}" } },
            { "type": "Keypad", "props": { "keys": [{ "label": "Backspace", "do": { "clear": "x" } }] } }
        ] }));
        assert_eq!(s["children"][0]["props"]["marquee"], true);
        assert!(s["children"][1]["props"]["label"].as_str().unwrap().ends_with("…"));
        assert_eq!(s["children"][2]["props"]["keys"][0]["label"], "Backspa…");
        assert!(Report::check(&s, "spec").errors.is_empty());
        assert_eq!(f.notes.len(), 3, "{:?}", f.notes);
    }

    #[test]
    fn what_cannot_be_fixed_is_left_alone() {
        let (s, f) = fix(json!({ "type": "Blorp", "props": { "zzz": 1 } }));
        assert_eq!(s["type"], "Blorp");
        assert!(f.line().is_none());
        assert!(!Report::check(&s, "spec").errors.is_empty());
    }

    #[test]
    fn tile_arguments_are_normalised() {
        let mut a = json!({ "size": "2X2", "material": "Glass", "source": { "url": "https://x", "every": "60" },
            "actions": [{ "label": "A", "prompt": "a" }, { "label": "B", "prompt": "b" }, { "label": "C", "prompt": "c" }, { "label": "D", "prompt": "d" }] });
        let mut f = Fixes::default();
        args(&mut a, &mut f);
        assert_eq!((a["size"].as_str(), a["material"].as_str(), a["source"]["every"].as_u64()), (Some("2x2"), Some("glass"), Some(60)));
        assert_eq!(a["actions"].as_array().unwrap().len(), 3);
    }
}
