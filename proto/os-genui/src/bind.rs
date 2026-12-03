//! Data bindings: spec strings bind to a source's JSON with `{{path|filter|filter:arg}}`.
//! A string that is exactly one `{{...}}` becomes the raw value (an array for List items, a number
//! for a Metric); otherwise each placeholder is replaced by text. Missing data renders as "…".
//!
//! Filters: `round`, `fixed:N` (N decimals), `pct` (0..1 fraction -> 0..100), `abs`, `sign` (+3 / −3),
//! `take:N`, `tail:N`, `pluck:key`, `last`, `max`, `min`, `sum`, `upper`, `time` (HH:MM), `day`
//! (MON / PZT), `date` (2 DEC / 2 ARA). An unknown filter passes the value through;
//! [`unknown_filters`] lists them for lint.
use crate::text::{months, upper, weekdays, Lang};
use serde_json::Value;

pub const FILTERS: [&str; 16] =
    ["round", "fixed", "pct", "abs", "sign", "take", "tail", "pluck", "last", "max", "min", "sum", "upper", "time", "day", "date"];

/// Returns the spec with `{{...}}` placeholders filled from `data`.
pub fn bind(spec: &Value, data: Option<&Value>, lang: Lang) -> Value {
    match spec {
        Value::String(s) if s.contains("{{") => bind_str(s, data, lang),
        Value::Array(a) => Value::Array(a.iter().map(|x| bind(x, data, lang)).collect()),
        // A Button's `run` is fixed when the tile is made: never bound (os-genui::action rejects `{{` in it).
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), if k == "run" { x.clone() } else { bind(x, data, lang) })).collect()),
        other => other.clone(),
    }
}

fn bind_str(s: &str, data: Option<&Value>, lang: Lang) -> Value {
    let t = s.trim();
    if t.starts_with("{{") && t.ends_with("}}") && t.matches("{{").count() == 1 {
        let v = resolve(&t[2..t.len() - 2], data, lang);
        return if v.is_null() { Value::from("…") } else { v };
    }
    let mut out = String::new();
    for (literal, expr) in placeholders(s) {
        out.push_str(literal);
        if let Some(expr) = expr {
            out.push_str(&as_text(&resolve(expr, data, lang)));
        }
    }
    Value::from(out)
}

/// Splits a string into (literal, placeholder expression) pieces. An unclosed `{{` stays literal.
fn placeholders(s: &str) -> Vec<(&str, Option<&str>)> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(start) = rest.find("{{") {
        match rest[start + 2..].find("}}") {
            Some(end) => {
                out.push((&rest[..start], Some(&rest[start + 2..start + 2 + end])));
                rest = &rest[start + 2 + end + 2..];
            }
            None => break,
        }
    }
    out.push((rest, None));
    out
}

/// Every filter name used in the spec's placeholders that the binder does not know.
pub fn unknown_filters(spec: &Value) -> Vec<String> {
    let mut out = Vec::new();
    collect_unknown(spec, &mut out);
    out
}

fn collect_unknown(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            for expr in placeholders(s).into_iter().filter_map(|(_, e)| e) {
                for f in expr.split('|').skip(1) {
                    let name = f.split(':').next().unwrap_or("").trim();
                    if !FILTERS.contains(&name) && !out.iter().any(|x| x.as_str() == name) {
                        out.push(name.to_string());
                    }
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| collect_unknown(x, out)),
        Value::Object(m) => m.values().for_each(|x| collect_unknown(x, out)),
        _ => {}
    }
}

/// Looks up "a.b[0].c" in a JSON value.
pub fn get_path<'a>(data: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = data;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        let (name, indexes) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if !name.is_empty() {
            cur = cur.get(name)?;
        }
        for idx in indexes.split('[').filter(|s| !s.is_empty()) {
            let n: usize = idx.trim_end_matches(']').parse().ok()?;
            cur = cur.get(n)?;
        }
    }
    Some(cur)
}

fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "…".into(),
        other => other.to_string(),
    }
}

/// Resolves "path|filter|filter:arg" against the data.
fn resolve(expr: &str, data: Option<&Value>, lang: Lang) -> Value {
    let mut parts = expr.split('|').map(str::trim);
    let path = parts.next().unwrap_or("");
    let Some(mut v) = data.and_then(|d| get_path(d, path)).cloned() else { return Value::Null };
    for f in parts {
        let (name, arg) = match f.split_once(':') {
            Some((n, a)) => (n.trim(), Some(a.trim())),
            None => (f, None),
        };
        if let Some(next) = apply(name, arg, &v, lang) {
            v = next;
        }
    }
    v
}

fn num(v: &Value) -> Option<f64> {
    crate::props::as_num(v)
}

fn nums(v: &Value) -> Vec<f64> {
    v.as_array().map(|a| a.iter().filter_map(num).collect()).unwrap_or_default()
}

/// Whole numbers stay integers in JSON (and in text).
fn number(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        Value::from(x as i64)
    } else {
        Value::from(x)
    }
}

/// None: the filter is unknown or does not apply to this value (the value passes through).
fn apply(name: &str, arg: Option<&str>, v: &Value, lang: Lang) -> Option<Value> {
    let n = arg.and_then(|a| a.parse::<usize>().ok());
    match name {
        "round" => num(v).map(|x| Value::from(x.round() as i64)),
        "fixed" => num(v).map(|x| Value::from(format!("{:.*}", n.unwrap_or(0).min(6), x))),
        "pct" => num(v).map(|x| Value::from((x * 100.0).round() as i64)),
        "abs" => num(v).map(|x| number(x.abs())),
        "sign" => num(v).map(|x| {
            let body = number(x.abs()).to_string();
            Value::from(if x > 0.0 { format!("+{body}") } else if x < 0.0 { format!("−{body}") } else { body })
        }),
        "take" => v.as_array().map(|a| Value::Array(a.iter().take(n.unwrap_or(1)).cloned().collect())),
        "tail" => v.as_array().map(|a| Value::Array(a[a.len().saturating_sub(n.unwrap_or(1))..].to_vec())),
        "pluck" => {
            let key = arg?;
            v.as_array().map(|a| Value::Array(a.iter().map(|x| get_path(x, key).cloned().unwrap_or(Value::Null)).collect()))
        }
        "last" => v.as_array().and_then(|a| a.last().cloned()),
        "max" => nums(v).into_iter().reduce(f64::max).map(number),
        "min" => nums(v).into_iter().reduce(f64::min).map(number),
        "sum" => v.as_array().map(|_| number(nums(v).iter().sum())),
        "upper" => v.as_str().map(|s| Value::from(upper(s, lang))),
        "time" => v.as_str().map(|s| Value::from(s.split('T').nth(1).map(|t| t.chars().take(5).collect()).unwrap_or_else(|| s.to_string()))),
        "day" => v.as_str().and_then(date).map(|d| {
            use chrono::Datelike;
            Value::from(weekdays(lang)[d.weekday().num_days_from_monday() as usize])
        }),
        "date" => v.as_str().and_then(date).map(|d| {
            use chrono::Datelike;
            Value::from(format!("{} {}", d.day(), months(lang)[d.month0() as usize]))
        }),
        _ => None,
    }
}

/// The date part of an ISO date or timestamp.
fn date(s: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn b(spec: Value, data: Value) -> Value {
        bind(&spec, Some(&data), Lang::En)
    }

    #[test]
    fn pluck_then_take() {
        let hourly: Vec<Value> = (0..48).map(|i| json!({ "temp": i, "rain": 0 })).collect();
        let out = b(json!("{{hourly|pluck:temp|take:24}}"), json!({ "hourly": hourly }));
        assert_eq!(out, Value::Array((0..24).map(Value::from).collect()));
    }

    #[test]
    fn raw_value_and_text_interpolation() {
        let data = json!({ "now": { "t": 21.6 }, "list": ["a", "b"] });
        assert_eq!(b(json!("{{now.t|round}}"), data.clone()), json!(22));
        assert_eq!(b(json!("{{list}}"), data.clone()), json!(["a", "b"]));
        assert_eq!(b(json!("T {{now.t|fixed:1}}°"), data.clone()), json!("T 21.6°"));
        assert_eq!(b(json!({ "props": { "v": "{{missing}}" } }), data), json!({ "props": { "v": "…" } }));
    }

    #[test]
    fn no_data_yet() {
        assert_eq!(bind(&json!("{{a}}"), None, Lang::En), json!("…"));
        assert_eq!(bind(&json!("x {{a}} y"), None, Lang::En), json!("x … y"));
    }

    #[test]
    fn numeric_filters() {
        let data = json!({ "a": [3, -7, "4", 10], "f": 0.423, "d": -2.5 });
        assert_eq!(b(json!("{{a|max}}"), data.clone()), json!(10));
        assert_eq!(b(json!("{{a|min}}"), data.clone()), json!(-7));
        assert_eq!(b(json!("{{a|sum}}"), data.clone()), json!(10));
        assert_eq!(b(json!("{{a|last}}"), data.clone()), json!(10));
        assert_eq!(b(json!("{{a|tail:2}}"), data.clone()), json!(["4", 10]));
        assert_eq!(b(json!("{{f|pct}}"), data.clone()), json!(42));
        assert_eq!(b(json!("{{d|abs}}"), data.clone()), json!(2.5));
        assert_eq!(b(json!("{{d|sign}}"), data.clone()), json!("−2.5"));
        assert_eq!(b(json!("{{a|max|sign}}"), data), json!("+10"));
    }

    #[test]
    fn dates_follow_the_language() {
        let data = json!({ "t": "2026-12-02T14:05:00" });
        assert_eq!(b(json!("{{t|day}}"), data.clone()), json!("WED"));
        assert_eq!(b(json!("{{t|date}}"), data.clone()), json!("2 DEC"));
        assert_eq!(b(json!("{{t|time}}"), data.clone()), json!("14:05"));
        assert_eq!(bind(&json!("{{t|day}} {{t|date}}"), Some(&data), Lang::Tr), json!("ÇAR 2 ARA"));
    }

    #[test]
    fn upper_is_turkish_aware() {
        let data = json!({ "w": "bilgi" });
        assert_eq!(bind(&json!("{{w|upper}}"), Some(&data), Lang::Tr), json!("BİLGİ"));
    }

    #[test]
    fn unknown_filter_passes_through_and_is_listed() {
        let spec = json!({ "a": "{{x|wobble|round}}", "b": ["{{y|frob:2}}", "{{z|take:2}}"] });
        assert_eq!(b(json!("{{x|wobble}}"), json!({ "x": 1.5 })), json!(1.5));
        assert_eq!(unknown_filters(&spec), vec!["wobble".to_string(), "frob".to_string()]);
    }

    #[test]
    fn image_src_binds_and_run_never_does() {
        let spec = json!({ "type": "Button", "props": { "label": "{{toggle}}", "run": ["playerctl", "{{cmd}}"] } });
        let out = b(spec, json!({ "toggle": "Pause", "cmd": "open" }));
        assert_eq!(out["props"]["label"], json!("Pause"));
        assert_eq!(out["props"]["run"], json!(["playerctl", "{{cmd}}"]));
        let img = json!({ "type": "Image", "props": { "src": "{{art}}", "tone": "color" } });
        assert_eq!(b(img.clone(), json!({ "art": "https://i.scdn.co/image/ab67" }))["props"]["src"], json!("https://i.scdn.co/image/ab67"));
        assert_eq!(b(img, json!({}))["props"]["src"], json!("…"));
    }

    #[test]
    fn unclosed_placeholder_stays_literal() {
        assert_eq!(b(json!("a {{b"), json!({})), json!("a {{b"));
    }
}
