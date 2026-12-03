//! Data bindings: spec strings bind to a source's JSON with `{{path|filter|filter:arg}}`.
//! A string that is exactly one `{{...}}` becomes the raw value (an array for List items, a number
//! for a Metric); otherwise each placeholder is replaced by text. Missing data renders as "…".
//!
//! The root `clock` is the OS's local wall clock, in every tile whether or not it has a source: it is
//! a reserved name (a source's own top-level `clock` field is shadowed), so `{{clock|time}}` always
//! means now and never depends on what a command happens to print. It reads as the ISO minute
//! `2026-12-03T14:32`; bare `{{clock}}` shows the time. The shell redraws the desktop every second
//! and binds on every frame, so a clock binding turns over with the minute.
//!
//! The root `state` is the tile's own state (state.json next to view.json): what the user set with
//! its interactive components (Checklist, Toggle, Slider, Segmented, Input), keyed by their `key`, as
//! `{{state.volume}}`. It is reserved like `clock`.
//!
//! `{{= expr }}` computes a value with the tile-app expressions (expr.rs) over `state`, `data` (the
//! source's JSON) and `now`: `{{= state.n * 2}}`, `{{= len(state.notes) + ' notes'}}`. An element whose
//! `props.when` expression is false is left out of its parent (`"when": "state.mode == 'edit'"`). A
//! key's operations (`do`) and a Button's `run` are never bound: they are read when the key is pressed.
//!
//! Filters: `round`, `fixed:N` (N decimals), `pct` (0..1 fraction -> 0..100), `abs`, `sign` (+3 / −3),
//! `take:N`, `tail:N`, `pluck:key`, `last`, `max`, `min`, `sum`, `upper`, `time` (HH:MM), `day`
//! (MON / PZT), `date` (2 DEC / 2 ARA), `ago` (an ISO timestamp or unix seconds relative to now:
//! 5 MIN AGO / 5 DK ÖNCE, IN 2 H / 2 SA SONRA), `weather` and `weather_icon` (a WMO code as Overcast /
//! Kapalı and its icon name). Filters of one value map over an array. An unknown filter passes the value through;
//! [`unknown_filters`] lists them for lint.
use crate::expr;
use crate::text::{months, relative, upper, weekdays, Lang};
use crate::weather;
use chrono::NaiveDateTime;
use serde_json::Value;

pub const FILTERS: [&str; 19] = [
    "round", "fixed", "pct", "abs", "sign", "take", "tail", "pluck", "last", "max", "min", "sum", "upper", "time", "day", "date", "ago", "weather", "weather_icon",
];

/// The filters that read one value; given an array they map over its items.
const SCALAR: &[&str] = &["round", "fixed", "pct", "abs", "sign", "upper", "time", "day", "date", "ago", "weather", "weather_icon"];

/// The reserved root name for the local wall clock.
pub const CLOCK: &str = "clock";

/// The reserved root name for the tile's own state.
pub const STATE: &str = "state";

/// Returns the spec with `{{...}}` placeholders filled from `data`, the tile's `state` and the clock.
pub fn bind(spec: &Value, data: Option<&Value>, state: Option<&Value>, lang: Lang) -> Value {
    bind_at(spec, data, state, lang, chrono::Local::now().naive_local())
}

/// [`bind`] at a given local time.
pub fn bind_at(spec: &Value, data: Option<&Value>, state: Option<&Value>, lang: Lang, now: NaiveDateTime) -> Value {
    let cx = Cx { data, state, lang, now };
    cx.bind(spec)
}

struct Cx<'a> {
    data: Option<&'a Value>,
    state: Option<&'a Value>,
    lang: Lang,
    now: NaiveDateTime,
}

impl Cx<'_> {
    fn bind(&self, spec: &Value) -> Value {
        match spec {
            Value::String(s) if s.contains("{{") => self.bind_str(s),
            Value::Array(a) => Value::Array(a.iter().filter(|x| self.shown(x)).map(|x| self.bind(x)).collect()),
            // A Button's `run` is fixed when the tile is made (os-genui::action rejects `{{` in it), and
            // operations are evaluated when their key is pressed: neither is bound. `when` was used.
            Value::Object(m) => {
                let mut out: serde_json::Map<String, Value> =
                    m.iter().map(|(k, x)| (k.clone(), if k == "run" || k == "do" { x.clone() } else { self.bind(x) })).collect();
                if m.contains_key("type") {
                    if let Some(p) = out.get_mut("props").and_then(Value::as_object_mut) {
                        p.remove("when");
                    }
                }
                Value::Object(out)
            }
            other => other.clone(),
        }
    }

    /// An element without `props.when`, or whose `when` holds now (an expression that fails hides it).
    fn shown(&self, el: &Value) -> bool {
        match el.get("props").and_then(|p| p.get("when")) {
            None | Some(Value::Null) => true,
            Some(Value::Bool(b)) => *b,
            Some(Value::String(src)) => {
                let src = src.trim();
                let src = src.strip_prefix("{{").and_then(|x| x.strip_suffix("}}")).unwrap_or(src);
                self.compute(src).is_ok_and(|v| expr::truthy(&v))
            }
            Some(_) => true,
        }
    }

    /// An expression over the state, the source's data and the clock.
    fn compute(&self, src: &str) -> Result<Value, String> {
        let local = |t: NaiveDateTime| t.and_local_timezone(chrono::Local).earliest().map_or(0.0, |t| t.timestamp() as f64);
        let (empty_state, empty_data) = (Value::Null, Value::Null);
        let env = expr::Env {
            state: self.state.unwrap_or(&empty_state),
            data: self.data.unwrap_or(&empty_data),
            now: local(self.now),
            today: local(self.now.date().and_hms_opt(0, 0, 0).unwrap_or(self.now)),
        };
        expr::eval_str(src, &env)
    }

    fn bind_str(&self, s: &str) -> Value {
        let t = s.trim();
        if t.starts_with("{{") && t.ends_with("}}") && t.matches("{{").count() == 1 {
            let v = self.resolve(&t[2..t.len() - 2]);
            return if v.is_null() { Value::from("…") } else { v };
        }
        let mut out = String::new();
        for (literal, expr) in placeholders(s) {
            out.push_str(literal);
            if let Some(expr) = expr {
                out.push_str(&as_text(&self.resolve(expr)));
            }
        }
        Value::from(out)
    }

    /// Resolves "path|filter|filter:arg" against the data (or the clock).
    fn resolve(&self, expr: &str) -> Value {
        if let Some(src) = expr.trim().strip_prefix('=') {
            return self.compute(src).unwrap_or(Value::Null);
        }
        let mut parts = expr.split('|').map(str::trim).peekable();
        let path = parts.next().unwrap_or("");
        let mut v = if path == CLOCK {
            let v = Value::from(self.now.format("%Y-%m-%dT%H:%M").to_string());
            if parts.peek().is_none() {
                return self.apply("time", None, &v).unwrap_or(v);
            }
            v
        } else if let Some(rest) = path.strip_prefix(STATE).filter(|r| r.is_empty() || r.starts_with('.')) {
            match self.state.and_then(|d| get_path(d, rest)) {
                Some(v) => v.clone(),
                None => return Value::Null,
            }
        } else {
            match self.data.and_then(|d| get_path(d, path)) {
                Some(v) => v.clone(),
                None => return Value::Null,
            }
        };
        for f in parts {
            let (name, arg) = match f.split_once(':') {
                Some((n, a)) => (n.trim(), Some(a.trim())),
                None => (f, None),
            };
            if let Some(next) = self.apply(name, arg, &v) {
                v = next;
            }
        }
        v
    }

    /// None: the filter is unknown or does not apply to this value (the value passes through).
    fn apply(&self, name: &str, arg: Option<&str>, v: &Value) -> Option<Value> {
        let lang = self.lang;
        let n = arg.and_then(|a| a.parse::<usize>().ok());
        // Filters of one value map over an array: {{hourly.time|take:12|time}} is twelve HH:MM labels.
        if let (Value::Array(a), true) = (v, SCALAR.contains(&name)) {
            return Some(Value::Array(a.iter().map(|x| self.apply(name, arg, x).unwrap_or_else(|| x.clone())).collect()));
        }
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
            "ago" => instant(v).map(|t| Value::from(relative((self.now - t).num_seconds(), lang))),
            "weather" => num(v).and_then(|c| weather::word(c, lang)).map(Value::from),
            "weather_icon" => num(v).and_then(weather::icon).map(Value::from),
            _ => None,
        }
    }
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
            for expr in placeholders(s).into_iter().filter_map(|(_, e)| e).filter(|e| !e.trim_start().starts_with('=')) {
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

/// The date part of an ISO date or timestamp.
fn date(s: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()
}

/// A moment as local time: unix seconds (or milliseconds), RFC 3339 with an offset, or a local ISO
/// date or date-time.
pub(crate) fn instant(v: &Value) -> Option<NaiveDateTime> {
    let from_unix = |x: f64| {
        let secs = if x.abs() > 1e11 { x / 1000.0 } else { x };
        chrono::DateTime::from_timestamp(secs as i64, 0).map(|t| t.with_timezone(&chrono::Local).naive_local())
    };
    if let Some(x) = v.as_f64() {
        return from_unix(x);
    }
    let s = v.as_str()?.trim();
    if let Ok(x) = s.parse::<f64>() {
        return from_unix(x);
    }
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.with_timezone(&chrono::Local).naive_local());
    }
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
        .or_else(|| date(s).filter(|_| s.len() == 10).and_then(|d| d.and_hms_opt(0, 0, 0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn b(spec: Value, data: Value) -> Value {
        bind(&spec, Some(&data), None, Lang::En)
    }

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S").unwrap()
    }

    #[test]
    fn pluck_then_take() {
        let hourly: Vec<Value> = (0..48).map(|i| json!({ "temp": i, "rain": 0 })).collect();
        let out = b(json!("{{hourly|pluck:temp|take:24}}"), json!({ "hourly": hourly }));
        assert_eq!(out, Value::Array((0..24).map(Value::from).collect()));
    }

    #[test]
    fn scalar_filters_map_over_arrays_and_weather_codes_read() {
        let data = json!({ "hourly": { "time": ["2026-12-03T16:00", "2026-12-03T17:00", "2026-12-03T18:00"], "t": [7.5, 7.3, 6.6] }, "code": 3 });
        assert_eq!(b(json!("{{hourly.time|take:2|time}}"), data.clone()), json!(["16:00", "17:00"]));
        assert_eq!(b(json!("{{hourly.t|round}}"), data.clone()), json!([8, 7, 7]));
        assert_eq!(b(json!("{{code|weather}}"), data.clone()), json!("Overcast"));
        assert_eq!(bind(&json!("{{code|weather}}"), Some(&data), None, Lang::Tr), json!("Kapalı"));
        assert_eq!(b(json!("{{code|weather_icon}}"), data), json!("cloud"));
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
        assert_eq!(bind(&json!("{{a}}"), None, None, Lang::En), json!("…"));
        assert_eq!(bind(&json!("x {{a}} y"), None, None, Lang::En), json!("x … y"));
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
        assert_eq!(bind(&json!("{{t|day}} {{t|date}}"), Some(&data), None, Lang::Tr), json!("ÇAR 2 ARA"));
    }

    #[test]
    fn the_clock_needs_no_source() {
        let now = at("2026-12-03T09:07:42");
        let spec = json!({ "type": "Display", "props": { "value": "{{clock}}", "label": "{{clock|day}} {{clock|date}}" } });
        let out = bind_at(&spec, None, None, Lang::En, now);
        assert_eq!(out["props"]["value"], json!("09:07"));
        assert_eq!(out["props"]["label"], json!("THU 3 DEC"));
        assert_eq!(bind_at(&json!("{{clock|time}}"), None, None, Lang::Tr, now), json!("09:07"));
        assert_eq!(bind_at(&json!("{{clock|day}}, {{clock|date}}"), None, None, Lang::Tr, now), json!("PER, 3 ARA"));
        // The minute turns over on the next bind: nothing is cached.
        assert_eq!(bind_at(&json!("{{clock}}"), None, None, Lang::En, at("2026-12-03T09:08:00")), json!("09:08"));
    }

    #[test]
    fn the_clock_is_reserved_and_other_roots_stay_data() {
        let now = at("2026-12-03T09:07:00");
        let data = json!({ "clock": "stale", "now": { "t": 4 } });
        assert_eq!(bind_at(&json!("{{clock}}"), Some(&data), None, Lang::En, now), json!("09:07"));
        assert_eq!(bind_at(&json!("{{now.t}}"), Some(&data), None, Lang::En, now), json!(4));
    }

    #[test]
    fn state_is_a_reserved_root() {
        let now = at("2026-12-03T09:07:00");
        let state = json!({ "volume": 40, "todo": { "milk": true } });
        let data = json!({ "state": "source", "v": 1 });
        let spec = json!({ "a": "{{state.volume}}", "b": "{{state.todo.milk}}", "c": "{{state.gone}}", "d": "{{v}}", "e": "{{stateful}}" });
        let out = bind_at(&spec, Some(&data), Some(&state), Lang::En, now);
        assert_eq!(out, json!({ "a": 40, "b": true, "c": "…", "d": 1, "e": "…" }));
        assert_eq!(bind_at(&json!("{{state.volume}}"), None, None, Lang::En, now), json!("…"));
    }

    #[test]
    fn ago_is_relative_to_now() {
        let now = at("2026-12-03T14:30:00");
        let data = json!({ "a": "2026-12-03T14:25:00", "b": "2026-12-03 11:10", "c": "2026-12-01", "d": "2026-12-03T14:29:30", "e": "2026-12-03T16:30" });
        let ago = |p: &str, lang| bind_at(&json!(format!("{{{{{p}|ago}}}}")), Some(&data), None, lang, now);
        assert_eq!(ago("a", Lang::En), json!("5 MIN AGO"));
        assert_eq!(ago("a", Lang::Tr), json!("5 DK ÖNCE"));
        assert_eq!(ago("b", Lang::En), json!("3 H AGO"));
        assert_eq!(ago("c", Lang::Tr), json!("2 GÜN ÖNCE"));
        assert_eq!(ago("d", Lang::En), json!("NOW"));
        assert_eq!(ago("e", Lang::En), json!("IN 2 H"));
        assert_eq!(ago("e", Lang::Tr), json!("2 SA SONRA"));
        let local = chrono::Local::now();
        let unix = json!({ "t": local.timestamp() - 600 });
        assert_eq!(bind_at(&json!("{{t|ago}}"), Some(&unix), None, Lang::En, local.naive_local()), json!("10 MIN AGO"));
    }

    #[test]
    fn upper_is_turkish_aware() {
        let data = json!({ "w": "bilgi" });
        assert_eq!(bind(&json!("{{w|upper}}"), Some(&data), None, Lang::Tr), json!("BİLGİ"));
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
    fn expressions_compute_and_when_hides() {
        let now = at("2026-12-03T09:07:00");
        let state = json!({ "n": 4, "notes": ["a", "b"], "mode": "edit" });
        let data = json!({ "t": 21.6 });
        let spec = json!({ "type": "Stack", "children": [
            { "type": "Text", "props": { "text": "{{= state.n * 2}} items, {{= len(state.notes)}} notes, {{= round(data.t) || 0}}°" } },
            { "type": "Metric", "props": { "value": "{{= state.n + 1}}", "when": "state.mode == 'edit'" } },
            { "type": "Text", "props": { "text": "gone", "when": "{{= state.n > 10}}" } },
            { "type": "Text", "props": { "text": "broken", "when": "state.n *" } },
            { "type": "Button", "props": { "label": "x", "do": { "set": { "n": "=state.n + {{v}}" } } } }
        ]});
        let out = bind_at(&spec, Some(&data), Some(&state), Lang::En, now);
        let kids = out["children"].as_array().unwrap();
        assert_eq!(kids.len(), 3, "{out:#}");
        assert_eq!(kids[0]["props"]["text"], json!("8 items, 2 notes, 22°"));
        assert_eq!(kids[1]["props"], json!({ "value": 5 }), "a raw value, and when is used up");
        assert_eq!(kids[2]["props"]["do"], json!({ "set": { "n": "=state.n + {{v}}" } }), "operations are never bound");
        assert_eq!(bind_at(&json!("{{= state.missing.x}}"), None, None, Lang::En, now), json!("…"));
        assert!(unknown_filters(&json!("{{= state.a || state.b}}")).is_empty());
    }

    #[test]
    fn unclosed_placeholder_stays_literal() {
        assert_eq!(b(json!("a {{b"), json!({})), json!("a {{b"));
    }
}
