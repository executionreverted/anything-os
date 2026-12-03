//! Typed reads of an element's `props`. Missing or mistyped props read as empty, never panic.
use serde_json::Value;

pub(crate) fn ty(el: &Value) -> &str {
    el.get("type").and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn children(el: &Value) -> &[Value] {
    el.get("children").and_then(Value::as_array).map_or(&[], |a| a.as_slice())
}

pub(crate) fn get<'a>(el: &'a Value, key: &str) -> Option<&'a Value> {
    el.get("props").and_then(|p| p.get(key))
}

/// A string prop as given ("" when missing or not a string).
pub(crate) fn s<'a>(el: &'a Value, key: &str) -> &'a str {
    get(el, key).and_then(Value::as_str).unwrap_or("")
}

/// A prop as display text: strings without markdown bold markers, numbers as written.
pub(crate) fn text(el: &Value, key: &str) -> String {
    match get(el, key) {
        Some(v) => display(v),
        None => String::new(),
    }
}

pub(crate) fn display(v: &Value) -> String {
    match v {
        Value::String(x) => x.replace("**", ""),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A number prop; numeric strings ("42", "42%") count too.
pub(crate) fn num(el: &Value, key: &str) -> Option<f64> {
    get(el, key).and_then(as_num)
}

pub(crate) fn as_num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().trim_end_matches('%').trim().parse().ok(),
        _ => None,
    }
}

pub(crate) fn flag(el: &Value, key: &str) -> bool {
    get(el, key).and_then(Value::as_bool).unwrap_or(false)
}

pub(crate) fn flag_or(el: &Value, key: &str, default: bool) -> bool {
    get(el, key).and_then(Value::as_bool).unwrap_or(default)
}

/// An array prop of plain values as display strings.
pub(crate) fn strings(el: &Value, key: &str) -> Vec<String> {
    get(el, key).and_then(Value::as_array).map(|a| a.iter().map(display).collect()).unwrap_or_default()
}

pub(crate) fn items<'a>(el: &'a Value, key: &str) -> &'a [Value] {
    get(el, key).and_then(Value::as_array).map_or(&[], |a| a.as_slice())
}

/// `tone: accent|warn|bad` asks for the key-datum red.
pub(crate) fn red_tone(el: &Value) -> bool {
    matches!(s(el, "tone"), "accent" | "warn" | "bad")
}

/// Set by the red budget on every red source after the first one in a tile or slide.
pub(crate) fn demoted(el: &Value) -> bool {
    flag(el, "demoted")
}

pub(crate) fn gap(el: &Value) -> f32 {
    num(el, "gap").unwrap_or(10.0) as f32
}
