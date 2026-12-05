//! The edit list: a small JSON document that describes a cut, so the agent can propose one and
//! os-cut can open it (`os-cut --edits <file>`; os-mcp's `video_edit` validates it with this same
//! file, included by path, and writes it). std + serde_json only.
//!
//! ```json
//! {
//!   "version": 1,
//!   "sources": ["/home/me/Videos/beach.mp4", "/home/me/Videos/pier.mov"],
//!   "clips": [
//!     { "source": 0, "in": 2.0, "out": 9.5 },
//!     { "source": 1, "in": 0, "out": 4, "speed": 1.5 }
//!   ],
//!   "aspect": "9:16",
//!   "rotate": 0,
//!   "fade": { "in": 0.5, "out": 1.0 },
//!   "texts": [
//!     { "text": "Summer", "start": 0, "duration": 3, "x": 0.5, "y": 0.85 },
//!     { "text": "Day one", "start": 1, "duration": 2, "x": 0.05, "y": 0.1, "align": "left",
//!       "size": 0.05, "color": "yellow", "weight": "bold", "plate": true, "fade": { "in": 0, "out": 0.5 } }
//!   ],
//!   "audio": "keep",
//!   "note": "Tightened the intro and made it vertical for a story."
//! }
//! ```
//!
//! - `sources` (required): absolute paths, at most 16. Clips refer to them by index.
//! - `clips`: in order on the timeline, at most 200; `in` and `out` are source seconds (`out` may be
//!   left out: to the end), `speed` 0.5 to 2 (default 1). Left out: every source whole, in order.
//! - `aspect`: "source" (default), "16:9", "9:16" or "1:1" (a centred crop).
//! - `rotate`: clockwise degrees, 0, 90, 180 or 270.
//! - `fade`: seconds of fade from and to black (and silence), each 0 to 10.
//! - `texts`: at most 32 texts over the picture, each `text` (1 to 120 characters, one line) from
//!   `start` for `duration` seconds (0.2 to 600, default 3); `x`, `y` the anchor in the frame (0 to 1,
//!   default 0.5 and 0.85): `align` "left", "center" (default) or "right" puts that side of the words
//!   on x, y is their middle; `size` the font size as a share of the frame's short side (0.03 to 0.25,
//!   default 0.075); `color` "white" (default), "black", "yellow", "red" or "blue"; `weight`
//!   "regular", "medium" (default) or "bold"; `plate` a backing plate (default false); `fade` its own
//!   fade in and out (0 to 3 s each, default 0.3).
//! - `title`: the older single text, `{ text, start, duration, place: "top"|"center"|"bottom" }`;
//!   read as one more text.
//! - `audio`: "keep" (default), "mute", or `{ "replace": "/abs/path/song.mp3" }`.
//! - `note`: one line for the user about what the edits do (at most 500 characters).
//!
//! Unknown keys are refused, so a misspelt edit is an error rather than silently ignored.
use serde_json::{json, Map, Value};

pub const VERSION: u64 = 1;
pub const MAX_SOURCES: usize = 16;
pub const MAX_CLIPS: usize = 200;
pub const TITLE_MAX: usize = 120;
pub const NOTE_MAX: usize = 500;
pub const SPEED_MIN: f64 = 0.5;
pub const SPEED_MAX: f64 = 2.0;
pub const FADE_MAX: f64 = 10.0;
pub const ASPECTS: &[&str] = &["source", "16:9", "9:16", "1:1"];
pub const PLACES: &[&str] = &["top", "center", "bottom"];
pub const ROTATIONS: &[u32] = &[0, 90, 180, 270];
pub const MAX_TEXTS: usize = 32;
pub const COLORS: &[&str] = &["white", "black", "yellow", "red", "blue"];
pub const WEIGHTS: &[&str] = &["regular", "medium", "bold"];
pub const ALIGNS: &[&str] = &["left", "center", "right"];
pub const TEXT_SIZE: (f64, f64) = (0.03, 0.25);
pub const TEXT_FADE_MAX: f64 = 3.0;

#[derive(Clone, Debug, PartialEq)]
pub struct EditList {
    pub sources: Vec<String>,
    pub clips: Vec<ClipSpec>,
    pub aspect: String,
    pub rotate: u32,
    pub fade_in: f64,
    pub fade_out: f64,
    /// The texts over the picture (an older list's `title` comes first).
    pub texts: Vec<TextSpec>,
    pub audio: AudioSpec,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipSpec {
    pub source: usize,
    pub src_in: f64,
    /// None: to the source's end.
    pub src_out: Option<f64>,
    pub speed: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextSpec {
    pub text: String,
    pub start: f64,
    pub duration: f64,
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub color: String,
    pub weight: String,
    pub align: String,
    pub plate: bool,
    pub fade_in: f64,
    pub fade_out: f64,
}

impl TextSpec {
    /// A text with the defaults.
    pub fn new(text: impl Into<String>, start: f64, duration: f64) -> Self {
        Self { text: text.into(), start, duration, x: 0.5, y: 0.85, size: 0.075, color: "white".into(), weight: "medium".into(), align: "center".into(), plate: false, fade_in: 0.3, fade_out: 0.3 }
    }
}

/// Where an older list's title `place` puts the text's middle.
pub fn place_y(place: &str) -> f64 {
    match place {
        "top" => 0.12,
        "bottom" => 0.85,
        _ => 0.5,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AudioSpec {
    Keep,
    Mute,
    Replace(String),
}

fn only_keys(obj: &Map<String, Value>, at: &str, allowed: &[&str]) -> Result<(), String> {
    match obj.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!("{at}{k}: unknown key (allowed: {})", allowed.join(", "))),
        None => Ok(()),
    }
}

fn number(v: &Value, at: &str) -> Result<f64, String> {
    let n = v.as_f64().ok_or_else(|| format!("{at}: must be a number of seconds"))?;
    if !n.is_finite() {
        return Err(format!("{at}: must be finite"));
    }
    Ok(n)
}

/// A path the edit list may name: absolute, one line, of sane length.
fn path(v: &Value, at: &str) -> Result<String, String> {
    let s = v.as_str().ok_or_else(|| format!("{at}: must be a path string"))?;
    if !s.starts_with('/') {
        return Err(format!("{at}: must be an absolute path"));
    }
    if s.len() > 4096 || s.chars().any(char::is_control) {
        return Err(format!("{at}: not a usable path"));
    }
    Ok(s.to_string())
}

/// One line of display text: no control characters, trimmed, within `max` characters.
fn line(v: &Value, at: &str, max: usize, empty_ok: bool) -> Result<String, String> {
    let s = v.as_str().ok_or_else(|| format!("{at}: must be a string"))?.trim().to_string();
    if s.chars().any(char::is_control) {
        return Err(format!("{at}: must be one line without control characters"));
    }
    if s.chars().count() > max {
        return Err(format!("{at}: at most {max} characters"));
    }
    if s.is_empty() && !empty_ok {
        return Err(format!("{at}: must not be empty"));
    }
    Ok(s)
}

/// A number within `lo..=hi`, or `default` when left out.
fn ranged(o: &Map<String, Value>, key: &str, at: &str, (lo, hi): (f64, f64), default: f64) -> Result<f64, String> {
    match o.get(key) {
        None => Ok(default),
        Some(x) => {
            let n = number(x, &format!("{at}{key}"))?;
            if !(lo..=hi).contains(&n) {
                return Err(format!("{at}{key}: {lo} to {hi}"));
            }
            Ok(n)
        }
    }
}

/// One of `allowed`, or `default` when left out.
fn one_of(o: &Map<String, Value>, key: &str, at: &str, allowed: &[&str], default: &str) -> Result<String, String> {
    match o.get(key) {
        None => Ok(default.to_string()),
        Some(v) => {
            let s = v.as_str().unwrap_or("");
            if !allowed.contains(&s) {
                return Err(format!("{at}{key}: one of {}", allowed.join(", ")));
            }
            Ok(s.to_string())
        }
    }
}

/// One entry of `texts`.
fn text_spec(v: &Value, at: &str) -> Result<TextSpec, String> {
    let o = v.as_object().ok_or_else(|| format!("{at}: must be an object"))?;
    let dot = format!("{at}.");
    only_keys(o, &dot, &["text", "start", "duration", "x", "y", "size", "color", "weight", "align", "plate", "fade"])?;
    let text = line(o.get("text").unwrap_or(&Value::Null), &format!("{at}.text"), TITLE_MAX, false)?;
    let mut t = TextSpec::new(text, ranged(o, "start", &dot, (0.0, 86400.0), 0.0)?, ranged(o, "duration", &dot, (0.2, 600.0), 3.0)?);
    t.x = ranged(o, "x", &dot, (0.0, 1.0), t.x)?;
    t.y = ranged(o, "y", &dot, (0.0, 1.0), t.y)?;
    t.size = ranged(o, "size", &dot, TEXT_SIZE, t.size)?;
    t.color = one_of(o, "color", &dot, COLORS, &t.color)?;
    t.weight = one_of(o, "weight", &dot, WEIGHTS, &t.weight)?;
    t.align = one_of(o, "align", &dot, ALIGNS, &t.align)?;
    if let Some(p) = o.get("plate") {
        t.plate = p.as_bool().ok_or_else(|| format!("{at}.plate: true or false"))?;
    }
    if let Some(f) = o.get("fade") {
        let fo = f.as_object().ok_or_else(|| format!("{at}.fade: must be an object {{\"in\", \"out\"}}"))?;
        let fdot = format!("{at}.fade.");
        only_keys(fo, &fdot, &["in", "out"])?;
        t.fade_in = ranged(fo, "in", &fdot, (0.0, TEXT_FADE_MAX), t.fade_in)?;
        t.fade_out = ranged(fo, "out", &fdot, (0.0, TEXT_FADE_MAX), t.fade_out)?;
    }
    Ok(t)
}

/// An older list's single `title`, as a text.
fn legacy_title(v: &Value) -> Result<TextSpec, String> {
    let o = v.as_object().ok_or("title: must be an object")?;
    only_keys(o, "title.", &["text", "start", "duration", "place"])?;
    let text = line(o.get("text").unwrap_or(&Value::Null), "title.text", TITLE_MAX, false)?;
    let start = match o.get("start") {
        None => 0.0,
        Some(x) => number(x, "title.start")?,
    };
    if start < 0.0 {
        return Err("title.start: must be 0 or more".into());
    }
    let duration = match o.get("duration") {
        None => 3.0,
        Some(x) => number(x, "title.duration")?,
    };
    if !(0.5..=60.0).contains(&duration) {
        return Err("title.duration: 0.5 to 60 seconds".into());
    }
    let place = one_of(o, "place", "title.", PLACES, "center")?;
    // The old title faded over 0.4 s at each end.
    let mut t = TextSpec::new(text, start, duration);
    t.y = place_y(&place);
    t.fade_in = 0.4;
    t.fade_out = 0.4;
    Ok(t)
}

/// Reads and checks an edit list. `durations` (seconds per source, when known) bounds the clips.
pub fn parse(v: &Value, durations: Option<&[f64]>) -> Result<EditList, String> {
    let obj = v.as_object().ok_or("the edit list must be a JSON object")?;
    only_keys(obj, "", &["version", "sources", "clips", "aspect", "rotate", "fade", "texts", "title", "audio", "note"])?;
    if let Some(ver) = obj.get("version") {
        if ver.as_u64() != Some(VERSION) {
            return Err(format!("version: only {VERSION} is understood"));
        }
    }
    let sources: Vec<String> = obj
        .get("sources")
        .and_then(Value::as_array)
        .ok_or("sources: a list of absolute paths is required")?
        .iter()
        .enumerate()
        .map(|(i, s)| path(s, &format!("sources[{i}]")))
        .collect::<Result<_, _>>()?;
    if sources.is_empty() || sources.len() > MAX_SOURCES {
        return Err(format!("sources: 1 to {MAX_SOURCES} paths"));
    }
    if let Some(d) = durations {
        if d.len() != sources.len() {
            return Err("sources: a duration is missing".into());
        }
    }
    let dur = |i: usize| durations.and_then(|d| d.get(i).copied());
    let clips = match obj.get("clips") {
        None | Some(Value::Null) => (0..sources.len()).map(|source| ClipSpec { source, src_in: 0.0, src_out: None, speed: 1.0 }).collect(),
        Some(list) => {
            let list = list.as_array().ok_or("clips: must be a list")?;
            if list.is_empty() || list.len() > MAX_CLIPS {
                return Err(format!("clips: 1 to {MAX_CLIPS} clips"));
            }
            let mut out = Vec::with_capacity(list.len());
            for (i, c) in list.iter().enumerate() {
                let at = format!("clips[{i}]");
                let o = c.as_object().ok_or_else(|| format!("{at}: must be an object"))?;
                only_keys(o, &format!("{at}."), &["source", "in", "out", "speed"])?;
                let source = match o.get("source") {
                    None => 0,
                    Some(s) => s.as_u64().ok_or_else(|| format!("{at}.source: must be an index into sources"))? as usize,
                };
                if source >= sources.len() {
                    return Err(format!("{at}.source: {source} is not in sources (0 to {})", sources.len() - 1));
                }
                let src_in = match o.get("in") {
                    None => 0.0,
                    Some(x) => number(x, &format!("{at}.in"))?,
                };
                if src_in < 0.0 {
                    return Err(format!("{at}.in: must be 0 or more"));
                }
                let src_out = match o.get("out") {
                    None | Some(Value::Null) => None,
                    Some(x) => Some(number(x, &format!("{at}.out"))?),
                };
                if let Some(out) = src_out {
                    if out <= src_in + 0.05 {
                        return Err(format!("{at}.out: must be after in (by at least 0.05 s)"));
                    }
                }
                if let Some(d) = dur(source) {
                    if src_in >= d {
                        return Err(format!("{at}.in: {src_in} is past the source's end ({d:.3} s)"));
                    }
                    if src_out.is_some_and(|o| o > d + 0.05) {
                        return Err(format!("{at}.out: past the source's end ({d:.3} s)"));
                    }
                }
                let speed = match o.get("speed") {
                    None => 1.0,
                    Some(x) => x.as_f64().ok_or_else(|| format!("{at}.speed: must be a number"))?,
                };
                if !(SPEED_MIN..=SPEED_MAX).contains(&speed) {
                    return Err(format!("{at}.speed: {SPEED_MIN} to {SPEED_MAX}"));
                }
                out.push(ClipSpec { source, src_in, src_out, speed });
            }
            out
        }
    };
    let aspect = match obj.get("aspect") {
        None => "source".to_string(),
        Some(a) => {
            let a = a.as_str().unwrap_or("");
            if !ASPECTS.contains(&a) {
                return Err(format!("aspect: one of {}", ASPECTS.join(", ")));
            }
            a.to_string()
        }
    };
    let rotate = match obj.get("rotate") {
        None => 0,
        Some(r) => {
            let r = r.as_u64().map(|r| r as u32).filter(|r| ROTATIONS.contains(r)).ok_or("rotate: 0, 90, 180 or 270")?;
            r
        }
    };
    let (mut fade_in, mut fade_out) = (0.0, 0.0);
    if let Some(f) = obj.get("fade") {
        let o = f.as_object().ok_or("fade: must be an object {\"in\", \"out\"}")?;
        only_keys(o, "fade.", &["in", "out"])?;
        for (key, slot) in [("in", &mut fade_in), ("out", &mut fade_out)] {
            if let Some(x) = o.get(key) {
                let n = number(x, &format!("fade.{key}"))?;
                if !(0.0..=FADE_MAX).contains(&n) {
                    return Err(format!("fade.{key}: 0 to {FADE_MAX} seconds"));
                }
                *slot = n;
            }
        }
    }
    let mut texts = Vec::new();
    match obj.get("title") {
        None | Some(Value::Null) => {}
        Some(t) => texts.push(legacy_title(t)?),
    }
    match obj.get("texts") {
        None | Some(Value::Null) => {}
        Some(list) => {
            let list = list.as_array().ok_or("texts: must be a list")?;
            for (i, t) in list.iter().enumerate() {
                texts.push(text_spec(t, &format!("texts[{i}]"))?);
            }
        }
    }
    if texts.len() > MAX_TEXTS {
        return Err(format!("texts: at most {MAX_TEXTS}"));
    }
    let audio = match obj.get("audio") {
        None => AudioSpec::Keep,
        Some(Value::String(s)) if s == "keep" => AudioSpec::Keep,
        Some(Value::String(s)) if s == "mute" => AudioSpec::Mute,
        Some(Value::Object(o)) => {
            only_keys(o, "audio.", &["replace"])?;
            AudioSpec::Replace(path(o.get("replace").unwrap_or(&Value::Null), "audio.replace")?)
        }
        Some(_) => return Err("audio: \"keep\", \"mute\" or {\"replace\": \"/abs/path\"}".into()),
    };
    let note = match obj.get("note") {
        None => String::new(),
        Some(n) => line(n, "note", NOTE_MAX, true)?,
    };
    Ok(EditList { sources, clips, aspect, rotate, fade_in, fade_out, texts, audio, note })
}

impl EditList {
    /// The canonical JSON form (what os-cut writes for the agent, and `parse` reads back).
    pub fn to_json(&self) -> Value {
        let clips: Vec<Value> = self
            .clips
            .iter()
            .map(|c| {
                let mut o = json!({ "source": c.source, "in": round3(c.src_in) });
                if let Some(out) = c.src_out {
                    o["out"] = json!(round3(out));
                }
                if c.speed != 1.0 {
                    o["speed"] = json!(c.speed);
                }
                o
            })
            .collect();
        let mut v = json!({ "version": VERSION, "sources": self.sources, "clips": clips });
        if self.aspect != "source" {
            v["aspect"] = json!(self.aspect);
        }
        if self.rotate != 0 {
            v["rotate"] = json!(self.rotate);
        }
        if self.fade_in > 0.0 || self.fade_out > 0.0 {
            v["fade"] = json!({ "in": round3(self.fade_in), "out": round3(self.fade_out) });
        }
        if !self.texts.is_empty() {
            let texts: Vec<Value> = self
                .texts
                .iter()
                .map(|t| {
                    json!({
                        "text": t.text, "start": round3(t.start), "duration": round3(t.duration), "x": round3(t.x), "y": round3(t.y),
                        "size": round3(t.size), "color": t.color, "weight": t.weight, "align": t.align, "plate": t.plate,
                        "fade": { "in": round3(t.fade_in), "out": round3(t.fade_out) }
                    })
                })
                .collect();
            v["texts"] = json!(texts);
        }
        match &self.audio {
            AudioSpec::Keep => {}
            AudioSpec::Mute => v["audio"] = json!("mute"),
            AudioSpec::Replace(p) => v["audio"] = json!({ "replace": p }),
        }
        if !self.note.is_empty() {
            v["note"] = json!(self.note);
        }
        v
    }
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full() -> Value {
        json!({
            "version": 1,
            "sources": ["/v/a.mp4", "/v/b.mov"],
            "clips": [{ "source": 0, "in": 2.0, "out": 5.5 }, { "source": 1, "in": 0, "out": 4, "speed": 1.5 }],
            "aspect": "9:16",
            "rotate": 90,
            "fade": { "in": 0.5, "out": 1 },
            "title": { "text": "  Summer  ", "start": 0, "duration": 3, "place": "bottom" },
            "texts": [
                { "text": "Day one", "start": 1, "duration": 2, "x": 0.05, "y": 0.1, "align": "left", "size": 0.05, "color": "yellow", "weight": "bold", "plate": true, "fade": { "in": 0, "out": 0.5 } },
                { "text": "Pier" }
            ],
            "audio": { "replace": "/m/song.mp3" },
            "note": "Vertical story cut."
        })
    }

    #[test]
    fn a_full_list_reads_and_round_trips() {
        let e = parse(&full(), Some(&[6.0, 4.0])).unwrap();
        assert_eq!(e.sources.len(), 2);
        assert_eq!(e.clips[1], ClipSpec { source: 1, src_in: 0.0, src_out: Some(4.0), speed: 1.5 });
        assert_eq!(e.aspect, "9:16");
        assert_eq!(e.rotate, 90);
        assert_eq!((e.fade_in, e.fade_out), (0.5, 1.0));
        assert_eq!(e.texts.len(), 3);
        assert_eq!(e.texts[1].color, "yellow");
        assert_eq!((e.texts[1].x, e.texts[1].plate, e.texts[1].fade_in), (0.05, true, 0.0));
        assert_eq!(e.texts[2], TextSpec::new("Pier", 0.0, 3.0));
        assert_eq!(e.audio, AudioSpec::Replace("/m/song.mp3".into()));
        assert_eq!(parse(&e.to_json(), None).unwrap(), e);
        // Written back, the old title is one of the texts.
        assert!(e.to_json().get("title").is_none());
    }

    #[test]
    fn an_old_single_title_reads_as_one_text() {
        let e = parse(&json!({ "sources": ["/v/a.mp4"], "title": { "text": "  Summer  ", "start": 1, "duration": 3, "place": "bottom" } }), None).unwrap();
        assert_eq!(e.texts.len(), 1);
        let t = &e.texts[0];
        assert_eq!((t.text.as_str(), t.start, t.duration, t.x, t.y, t.align.as_str()), ("Summer", 1.0, 3.0, 0.5, 0.85, "center"));
        assert_eq!((t.fade_in, t.fade_out), (0.4, 0.4));
        assert_eq!(parse(&json!({ "sources": ["/v/a.mp4"], "title": { "text": "Hi", "place": "top" } }), None).unwrap().texts[0].y, 0.12);
    }

    #[test]
    fn the_smallest_list_is_the_sources_whole() {
        let e = parse(&json!({ "sources": ["/v/a.mp4"] }), None).unwrap();
        assert_eq!(e.clips, vec![ClipSpec { source: 0, src_in: 0.0, src_out: None, speed: 1.0 }]);
        assert_eq!(e.audio, AudioSpec::Keep);
        assert_eq!(e.to_json(), json!({ "version": 1, "sources": ["/v/a.mp4"], "clips": [{ "source": 0, "in": 0.0 }] }));
    }

    fn err(mut patch: impl FnMut(&mut Value)) -> String {
        let mut v = full();
        patch(&mut v);
        parse(&v, Some(&[6.0, 4.0])).unwrap_err()
    }

    #[test]
    fn bad_lists_say_where() {
        assert!(err(|v| v["clips"][0]["out"] = json!(1.0)).starts_with("clips[0].out: must be after in"));
        assert!(err(|v| v["clips"][0]["out"] = json!(9.0)).contains("past the source's end"));
        assert!(err(|v| v["clips"][0]["in"] = json!(-1)).starts_with("clips[0].in"));
        assert!(err(|v| v["clips"][1]["source"] = json!(2)).starts_with("clips[1].source"));
        assert!(err(|v| v["clips"][1]["speed"] = json!(4)).starts_with("clips[1].speed"));
        assert!(err(|v| v["clips"][1]["sped"] = json!(1)).starts_with("clips[1].sped: unknown key"));
        assert!(err(|v| v["aspect"] = json!("4:3")).starts_with("aspect"));
        assert!(err(|v| v["rotate"] = json!(45)).starts_with("rotate"));
        assert!(err(|v| v["fade"]["in"] = json!(11)).starts_with("fade.in"));
        assert!(err(|v| v["title"]["text"] = json!("two\nlines")).starts_with("title.text"));
        assert!(err(|v| v["title"]["text"] = json!("x".repeat(121))).starts_with("title.text"));
        assert!(err(|v| v["title"]["text"] = json!("   ")).starts_with("title.text"));
        assert!(err(|v| v["title"]["place"] = json!("left")).starts_with("title.place"));
        assert!(err(|v| v["texts"][0]["x"] = json!(1.5)).starts_with("texts[0].x: 0 to 1"));
        assert!(err(|v| v["texts"][0]["color"] = json!("pink")).starts_with("texts[0].color: one of"));
        assert!(err(|v| v["texts"][1]["text"] = json!("")).starts_with("texts[1].text"));
        assert!(err(|v| v["texts"][0]["fade"]["in"] = json!(9)).starts_with("texts[0].fade.in"));
        assert!(err(|v| v["texts"][0]["plate"] = json!("yes")).starts_with("texts[0].plate"));
        assert!(err(|v| v["texts"][0]["colour"] = json!("red")).starts_with("texts[0].colour: unknown key"));
        assert!(err(|v| v["texts"] = Value::Array(vec![json!({ "text": "x" }); 33])).starts_with("texts: at most"));
        assert!(err(|v| v["audio"] = json!("loud")).starts_with("audio"));
        assert!(err(|v| v["audio"] = json!({ "replace": "song.mp3" })).starts_with("audio.replace: must be an absolute path"));
        assert!(err(|v| v["sources"][0] = json!("relative.mp4")).starts_with("sources[0]"));
        assert!(err(|v| v["sources"][0] = json!("/v/a\n.mp4")).starts_with("sources[0]"));
        assert!(err(|v| v["version"] = json!(2)).starts_with("version"));
        assert!(err(|v| v["speed"] = json!(2)).starts_with("speed: unknown key"));
        assert!(err(|v| v["clips"] = json!([])).starts_with("clips"));
        assert!(parse(&json!([]), None).is_err());
        assert!(parse(&json!({ "sources": [] }), None).is_err());
    }

    #[test]
    fn without_durations_only_the_shape_is_checked() {
        let mut v = full();
        v["clips"][0]["out"] = json!(500.0);
        assert!(parse(&v, None).is_ok());
    }
}
