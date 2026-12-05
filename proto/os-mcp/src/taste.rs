//! Taste: what render_ui fixes or refuses so every tile looks designed, whatever model wrote it.
//! One pass, one result format (a `FIXED` line per fix, an error per refusal, a `LINT` per warning):
//! - [`repair`] fixes what has one obvious meaning: a missing or misspelt type or enum value, a number
//!   out of range, slop typography (`·` `—` `//` `|` separators, "01" ornaments), and a chain of
//!   label + number pairs written as a sentence (it becomes KeyValue rows).
//! - [`judge`] measures the tree on the tile's body box (the shell's grid) and refuses what has no
//!   mechanical fix (a number buried in prose, a picture used as an icon, a mostly empty tile), moves a
//!   tile whose content fits a smaller size to that size, and warns about type styles, competing heroes
//!   and text the tile cuts off.
use crate::spec;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// The shell's grid (os-shell desktop.rs): the grid is at most 1320 px wide, so a column is 208 px on
/// every output from 1416 px up; rows are 168 px, gaps 14 px. The tile frame takes 20 px of padding,
/// the header and the footer (tile.rs).
const COL_W: f32 = 208.0;
const ROW_H: f32 = 168.0;
const GAP: f32 = 14.0;

/// Below this share of the body height a tile reads as empty (40% or more left blank): it moves to a
/// smaller size when its content fits one, else it warns; below `FILL_REJECT` it is refused.
const FILL_MIN: f32 = 0.6;
const FILL_REJECT: f32 = 0.4;
/// Continuous animations (marquee, rotate) one tile may run.
const MOTION_MAX: usize = 2;
/// Distinct text styles (size and tone of Text, Heading levels) one tile may use.
const STYLES_MAX: usize = 3;

/// What `judge` decided.
#[derive(Debug, Default)]
pub struct Verdict {
    pub errors: Vec<String>,
    pub lints: Vec<String>,
    pub fixed: Vec<String>,
    /// The size the tile gets (a smaller one when its content fits it).
    pub size: String,
}

/// Columns and rows of a size like "3x2".
pub fn dims(size: &str) -> (u32, u32) {
    let mut it = size.split('x').filter_map(|n| n.parse::<u32>().ok());
    (it.next().unwrap_or(2).clamp(1, 6), it.next().unwrap_or(1).clamp(1, 3))
}

/// The box (w, h) in px a tile of this size gives its spec.
pub fn body(size: &str) -> (f32, f32) {
    let (c, r) = dims(size);
    let (c, r) = (c as f32, r as f32);
    (c * COL_W + (c - 1.0) * GAP - 40.0, r * ROW_H + (r - 1.0) * GAP - 92.0)
}

fn ty(el: &Value) -> &str {
    el["type"].as_str().unwrap_or("")
}

fn prop<'a>(el: &'a Value, k: &str) -> &'a Value {
    &el["props"][k]
}

fn s<'a>(el: &'a Value, k: &str) -> &'a str {
    prop(el, k).as_str().unwrap_or("")
}

fn kids(el: &Value) -> &[Value] {
    el["children"].as_array().map_or(&[], Vec::as_slice)
}

// ---------------------------------------------------------------------------------------------
// Repair
// ---------------------------------------------------------------------------------------------

/// Every mechanical fix, in place, each reported as one FIXED line in `fixed`.
pub fn repair(el: &mut Value, path: &str, fixed: &mut Vec<String>) {
    structure(el, path, fixed);
    let mut hits = BTreeSet::new();
    let mut ornaments = 0;
    typography(el, &mut hits, &mut ornaments);
    if !hits.is_empty() {
        let marks: Vec<&str> = hits.into_iter().collect();
        fixed.push(format!("{path}: separators {} became commas (no ornamental separators)", marks.join(" ")));
    }
    if ornaments > 0 {
        fixed.push(format!("{path}: {ornaments} numbering ornament(s) like \"01\" removed"));
    }
    chains(el, path, fixed);
}

fn components() -> &'static Map<String, Value> {
    spec::catalog()["components"].as_object().expect("catalog.json has components")
}

/// A missing type (children: Stack, props.text: Text, props.value: Metric, props.items: List), a
/// misspelt type or enum value (case, or one or two letters off), a number outside its range (clamped).
fn structure(el: &mut Value, path: &str, fixed: &mut Vec<String>) {
    let Some(obj) = el.as_object_mut() else { return };
    let ty = obj.get("type").and_then(Value::as_str).unwrap_or("").to_string();
    if !components().contains_key(&ty) {
        let has = |k: &str| obj.get("props").is_some_and(|p| p.get(k).is_some());
        let guess = if !ty.is_empty() {
            closest(&ty, components().keys().map(String::as_str))
        } else if obj.get("children").is_some_and(Value::is_array) {
            Some("Stack")
        } else if has("text") {
            Some("Text")
        } else if has("value") {
            Some("Metric")
        } else if has("items") {
            Some("List")
        } else {
            None
        };
        if let Some(g) = guess {
            fixed.push(format!("{path}: type \"{ty}\" read as {g}"));
            obj.insert("type".into(), Value::String(g.into()));
        }
    }
    let ty = obj.get("type").and_then(Value::as_str).unwrap_or("").to_string();
    if let (Some(def), Some(Value::Object(props))) = (components().get(&ty), obj.get_mut("props")) {
        for (k, v) in props.iter_mut() {
            let Some(p) = def["props"].get(k.as_str()).or_else(|| spec::catalog()["common"].get(k.as_str())) else { continue };
            if let (Some(allowed), Some(s)) = (p["enum"].as_array(), v.as_str()) {
                if !s.contains("{{") && !allowed.iter().any(|a| a == s) {
                    if let Some(fix) = closest(s, allowed.iter().filter_map(Value::as_str)) {
                        fixed.push(format!("{path}.props.{k}: \"{s}\" read as {fix}"));
                        *v = Value::String(fix.into());
                    }
                }
            }
            if let Some(n) = v.as_f64() {
                let (lo, hi) = (p["min"].as_f64().unwrap_or(f64::MIN), p["max"].as_f64().unwrap_or(f64::MAX));
                if n < lo || n > hi {
                    let c = n.clamp(lo, hi);
                    fixed.push(format!("{path}.props.{k}: {n} clamped to {c}"));
                    *v = if c.fract() == 0.0 { Value::from(c as i64) } else { Value::from(c) };
                }
            }
        }
    }
    if let Some(Value::Array(kids)) = obj.get_mut("children") {
        for (i, c) in kids.iter_mut().enumerate() {
            structure(c, &format!("{path}.children[{i}]"), fixed);
        }
    }
}

/// The single candidate that equals `word` ignoring case, or is clearly nearest within two edits (one
/// for words of three letters or fewer); None when no candidate is clear.
fn closest<'a>(word: &str, candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let w = word.to_lowercase();
    let limit = if w.chars().count() <= 3 { 1 } else { 2 };
    let mut near: Vec<(usize, &str)> = candidates.map(|c| (edits(&w, &c.to_lowercase()), c)).filter(|(d, _)| *d <= limit).collect();
    near.sort();
    match near.as_slice() {
        [(d, c), rest @ ..] if rest.first().is_none_or(|(d2, _)| d2 > d) => Some(c),
        _ => None,
    }
}

/// Levenshtein distance.
fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// Props that are not words a person reads: they are never retouched.
const RAW: &[&str] = &[
    "src", "url", "image", "art", "run", "prompt", "ask", "copy", "key", "kind", "style", "fit", "tone", "to", "month", "direction",
    "player", "bitmap", "icon", "name", "on_change", "menu", "marked", "data", "id", "end", "at",
];

/// Slop separators become commas everywhere a person reads text; "01" / "02/04" numbering is removed
/// from headings, titles and labels.
fn typography(el: &mut Value, hits: &mut BTreeSet<&'static str>, ornaments: &mut usize) {
    let t = ty(el).to_string();
    if let Some(Value::Object(props)) = el.get_mut("props") {
        for (k, v) in props.iter_mut() {
            if RAW.contains(&k.as_str()) && !(k == "name" && t == "Avatar") {
                continue;
            }
            clean_value(v, hits);
            let headline = (k == "text" && t == "Heading") || k == "title" || k == "label";
            if headline {
                if let Some(s) = v.as_str() {
                    if let Some(rest) = strip_ornament(s) {
                        *ornaments += 1;
                        *v = Value::String(rest);
                    }
                }
            }
        }
    }
    if let Some(Value::Array(kids)) = el.get_mut("children") {
        kids.iter_mut().for_each(|c| typography(c, hits, ornaments));
    }
}

fn clean_value(v: &mut Value, hits: &mut BTreeSet<&'static str>) {
    match v {
        Value::String(s) => {
            let c = clean(s, hits);
            if c != *s {
                *s = c;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| clean_value(x, hits)),
        Value::Object(o) => o.iter_mut().filter(|(k, _)| !RAW.contains(&k.as_str())).for_each(|(_, x)| clean_value(x, hits)),
        _ => {}
    }
}

/// A string split into (literal, binding expression) pieces; bindings are never retouched.
fn pieces(s: &str) -> Vec<(&str, Option<&str>)> {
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

/// Replaces ornamental separators outside bindings: "·", "•", "—", a spaced "–", " | ", "//" (not in a
/// URL) and " -- " become ", " (a dash between two digits becomes a plain range dash).
pub fn clean(s: &str, hits: &mut BTreeSet<&'static str>) -> String {
    if s.contains("://") {
        return s.to_string();
    }
    let mut out = String::new();
    for (lit, expr) in pieces(s) {
        out.push_str(&clean_lit(lit, hits));
        if let Some(e) = expr {
            out.push_str("{{");
            out.push_str(e);
            out.push_str("}}");
        }
    }
    if out == s {
        return out;
    }
    tidy(&out)
}

fn clean_lit(t: &str, hits: &mut BTreeSet<&'static str>) -> String {
    let c: Vec<char> = t.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let spaced = |at: usize, len: usize| at > 0 && c[at - 1] == ' ' && c.get(at + len) == Some(&' ');
        let mark: Option<(&'static str, usize)> = match c[i] {
            '·' => Some(("·", 1)),
            '•' => Some(("•", 1)),
            '∙' => Some(("∙", 1)),
            '—' => Some(("—", 1)),
            '–' if spaced(i, 1) => Some(("–", 1)),
            '|' if spaced(i, 1) => Some(("|", 1)),
            '/' if c.get(i + 1) == Some(&'/') => Some(("//", 2)),
            '-' if c.get(i + 1) == Some(&'-') && spaced(i, 2) => Some(("--", 2)),
            _ => None,
        };
        let Some((name, len)) = mark else {
            out.push(c[i]);
            i += 1;
            continue;
        };
        hits.insert(name);
        let before = out.trim_end().chars().last();
        let after = c[i + len..].iter().find(|ch| **ch != ' ').copied();
        while out.ends_with(' ') {
            out.pop();
        }
        if before.is_some_and(|b| b.is_ascii_digit()) && after.is_some_and(|a| a.is_ascii_digit()) && name == "—" {
            out.push('-');
        } else {
            out.push_str(", ");
        }
        i += len;
        while c.get(i) == Some(&' ') {
            i += 1;
        }
    }
    out
}

/// Collapses doubled commas and trims commas at the ends.
fn tidy(s: &str) -> String {
    let mut t = s.to_string();
    while t.contains(", ,") {
        t = t.replace(", ,", ",");
    }
    t.trim().trim_start_matches(',').trim_end_matches([',', ' ']).trim().to_string()
}

/// "01 Overview", "02/04 SYSTEM", "03 · Notes" without the numbering; None when there is none (or
/// nothing else).
fn strip_ornament(s: &str) -> Option<String> {
    let t = s.trim_start();
    let b = t.as_bytes();
    let two = |at: usize| b.len() >= at + 2 && b[at].is_ascii_digit() && b[at + 1].is_ascii_digit();
    if !(two(0) && b[0] == b'0') {
        return None;
    }
    let mut i = 2;
    let after_slash = t[i..].trim_start();
    if let Some(r) = after_slash.strip_prefix('/') {
        let r = r.trim_start();
        let rb = r.as_bytes();
        if rb.len() >= 2 && rb[0].is_ascii_digit() && rb[1].is_ascii_digit() {
            i = t.len() - r.len() + 2;
        }
    }
    let rest = t[i..].trim_start_matches([' ', '.', ':', ')', '-', ',', '·', '/']).trim();
    (!rest.is_empty() && !rest.starts_with(|c: char| c.is_ascii_digit()) && t[i..].starts_with([' ', '.', ':', ')', '-', ',', '·', '/']))
        .then(|| rest.to_string())
}

// ---------------------------------------------------------------------------------------------
// Numbers in sentences
// ---------------------------------------------------------------------------------------------

/// Units and signs that make a nearby number a measurement.
const UNITS: &[&str] = &[
    "%", "°", "°c", "°f", "km/h", "km/sa", "kmh", "mph", "m/s", "ms", "kb", "mb", "gb", "tb", "kbps", "mbps", "gbps", "ghz", "mhz",
    "w", "kw", "kwh", "mm", "cm", "km", "kg", "lb", "hpa", "bpm", "rpm", "fps", "°k", "k", "m", "bn", "x", "×", "€", "$", "₺", "£",
    "¥", "tl", "usd", "eur", "try", "pts",
];
const PREFIX_SIGNS: &[char] = &['%', '$', '€', '₺', '£', '¥'];
/// Binding filters that make a value a number.
const NUM_FILTERS: &[&str] = &["round", "fixed", "pct", "sum", "max", "min", "abs", "sign"];
/// Components whose text is a sentence or a label (never a schedule or a quotation).
const SENTENCES: &[&str] = &["Text", "Markdown", "Heading", "Callout", "Badge"];

#[derive(Clone, Debug)]
struct Tok {
    text: String,
    binding: bool,
    /// Joined to the previous token without a space.
    glued: bool,
}

fn toks(s: &str) -> Vec<Tok> {
    let mut out: Vec<Tok> = Vec::new();
    let mut glue = false;
    for (lit, expr) in pieces(s) {
        for (i, w) in lit.split(' ').enumerate() {
            if i > 0 {
                glue = false;
            }
            if !w.is_empty() {
                out.push(Tok { text: w.to_string(), binding: false, glued: glue });
                glue = true;
            }
        }
        if let Some(e) = expr {
            out.push(Tok { text: e.to_string(), binding: true, glued: glue && !lit.ends_with(' ') });
            glue = true;
        }
    }
    out
}

fn is_unit(w: &str) -> bool {
    let w = w.trim_end_matches([',', '.', ';', ')']).to_lowercase();
    UNITS.contains(&w.as_str())
}

/// What one token is: a measured number (with a unit or a numeric filter), a plain number, or words.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Measure,
    Plain,
    Bound,
    Word,
}

fn kinds(t: &[Tok]) -> Vec<Kind> {
    (0..t.len())
        .map(|i| {
            let prev = i.checked_sub(1).map(|p| t[p].text.as_str()).unwrap_or("");
            let next = t.get(i + 1).filter(|n| !n.binding).map(|n| n.text.as_str()).unwrap_or("");
            let signed_before = prev.ends_with(PREFIX_SIGNS) && prev.chars().count() <= 1 + prev.matches(PREFIX_SIGNS).count();
            let unit_after = is_unit(next) || next.starts_with(['%', '°']);
            if t[i].binding {
                let filters = t[i].text.split('|').skip(1).map(|f| f.split(':').next().unwrap_or("").trim().to_string()).collect::<Vec<_>>();
                if filters.iter().any(|f| NUM_FILTERS.contains(&f.as_str())) || signed_before || unit_after {
                    return Kind::Measure;
                }
                return Kind::Bound;
            }
            let w = t[i].text.trim_end_matches([',', '.', ';', ')']);
            if w.contains(':') {
                return Kind::Word;
            }
            let body = w.trim_start_matches(PREFIX_SIGNS).trim_start_matches(['+', '-', '−', '~']);
            let digits: String = body.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
            if digits.is_empty() || !digits.starts_with(|c: char| c.is_ascii_digit()) {
                return Kind::Word;
            }
            let tail = &body[digits.len()..];
            let year = digits.len() == 4 && tail.is_empty() && (1900..=2100).contains(&digits.parse::<u32>().unwrap_or(0));
            if w.starts_with(PREFIX_SIGNS) || is_unit(tail) || tail.starts_with(['%', '°']) || unit_after {
                Kind::Measure
            } else if year || !tail.is_empty() {
                Kind::Word
            } else {
                Kind::Plain
            }
        })
        .collect()
}

/// A sentence that carries numbers: one measured value, or three plain ones.
fn buries_numbers(text: &str) -> bool {
    let k = kinds(&toks(text));
    k.contains(&Kind::Measure) || k.iter().filter(|k| **k == Kind::Plain).count() >= 3
}

fn join(t: &[Tok]) -> String {
    let mut out = String::new();
    for (i, tok) in t.iter().enumerate() {
        if i > 0 && !tok.glued {
            out.push(' ');
        }
        if tok.binding {
            out.push_str("{{");
            out.push_str(&tok.text);
            out.push_str("}}");
        } else {
            out.push_str(&tok.text);
        }
    }
    out
}

/// One "label value" (or "value label") segment as a KeyValue row.
fn pair(seg: &str) -> Option<(String, String)> {
    let t = toks(seg);
    let k = kinds(&t);
    let valueish = |i: usize| {
        matches!(k[i], Kind::Measure | Kind::Plain | Kind::Bound)
            || (!t[i].binding && (is_unit(&t[i].text) || t[i].text == "/" || t[i].text.chars().all(|c| PREFIX_SIGNS.contains(&c))))
    };
    let first = (0..t.len()).find(|&i| valueish(i))?;
    let last = (0..t.len()).rev().find(|&i| valueish(i))?;
    if !(first..=last).all(valueish) || !k[first..=last].iter().any(|k| *k != Kind::Word) {
        return None;
    }
    let (label, value) = if first > 0 && last == t.len() - 1 {
        (&t[..first], &t[first..])
    } else if first == 0 && last < t.len() - 1 {
        (&t[last + 1..], &t[..=last])
    } else {
        return None;
    };
    if label.len() > 4 || label.iter().any(|x| x.binding) {
        return None;
    }
    let mut value = value.to_vec();
    if let Some(v) = value.first_mut() {
        v.glued = false;
    }
    let label = join(label).trim_end_matches(':').trim().to_string();
    (!label.is_empty()).then(|| (label, join(&value)))
}

/// The segments of a chain: split at commas, semicolons and runs of spaces outside bindings.
fn segments(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    for (lit, expr) in pieces(text) {
        let mut rest = lit;
        loop {
            let cut = [", ", "; ", "  "].iter().filter_map(|p| rest.find(p).map(|i| (i, p.len()))).min();
            match cut {
                Some((i, len)) => {
                    out.last_mut().unwrap().push_str(&rest[..i]);
                    out.push(String::new());
                    rest = rest[i + len..].trim_start();
                }
                None => {
                    out.last_mut().unwrap().push_str(rest);
                    break;
                }
            }
        }
        if let Some(e) = expr {
            out.last_mut().unwrap().push_str(&format!("{{{{{e}}}}}"));
        }
    }
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// A sentence that is only label + number pairs ("Humidity 75%, Wind 21 km/h") becomes KeyValue rows.
fn chains(el: &mut Value, path: &str, fixed: &mut Vec<String>) {
    if SENTENCES.contains(&ty(el)) {
        let text = s(el, "text").to_string();
        if buries_numbers(&text) {
            let rows: Option<Vec<(String, String)>> = segments(&text).iter().map(|seg| pair(seg)).collect();
            if let Some(rows) = rows.filter(|r| !r.is_empty()) {
                let keys: Vec<&str> = rows.iter().map(|(k, _)| k.as_str()).collect();
                fixed.push(format!("{path}: numbers in a sentence became KeyValue rows ({})", keys.join(", ")));
                let mut props = json!({ "items": rows.iter().map(|(k, v)| json!({ "key": k, "value": v })).collect::<Vec<_>>() });
                for keep in ["key", "span", "grow", "min"] {
                    if !prop(el, keep).is_null() {
                        props[keep] = prop(el, keep).clone();
                    }
                }
                *el = json!({ "type": "KeyValue", "props": props });
                return;
            }
        }
    }
    if let Some(Value::Array(kids)) = el.get_mut("children") {
        for (i, c) in kids.iter_mut().enumerate() {
            chains(c, &format!("{path}.children[{i}]"), fixed);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Judge
// ---------------------------------------------------------------------------------------------

/// Measures and checks a repaired tree for a tile of `size`. `fill` is false for the focus view, which
/// has no fixed box.
/// The share of a `size` tile's body the content fills, estimated as `judge` does (above 1 it
/// overflows), and the texts the tile would cut off (the catalog's tests hold its widgets to it).
#[cfg(test)]
pub fn fill_share(spec: &Value, size: &str) -> (f32, Vec<String>) {
    let (bw, bh) = body(size);
    let mut cuts = Vec::new();
    let h = est(spec, "spec", bw, bh, &mut cuts);
    (h / bh, cuts)
}

pub fn judge(spec: &Value, path: &str, size: &str, fill: bool) -> Verdict {
    let mut v = Verdict { size: size.to_string(), ..Default::default() };
    let mut styles = BTreeSet::new();
    let mut heroes = Vec::new();
    walk(spec, path, &mut v, &mut styles, &mut heroes);
    if styles.len() > STYLES_MAX {
        v.lints.push(format!(
            "STYLES {} text styles ({}; max {STYLES_MAX}): one body size, muted for secondary text, one heading",
            styles.len(),
            styles.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    if heroes.len() > 1 {
        v.lints.push(format!(
            "HEROES {} ({}): one hero per tile; make the others KeyValue rows or a Metric row",
            heroes.len(),
            heroes.join(", ")
        ));
    }
    v.lints.extend(motion_lints(spec, path, size));
    if !fill {
        return v;
    }
    let (bw, bh) = body(size);
    let mut cuts = Vec::new();
    let h = est(spec, path, bw, bh, &mut cuts);
    v.lints.extend(cuts);
    let share = (h / bh).min(1.0);
    if share >= FILL_MIN {
        return v;
    }
    let pct = (share * 100.0).round();
    let fits = |small: &str| {
        let (sw, sh) = body(small);
        let mut cut_small = Vec::new();
        est(spec, path, sw, sh, &mut cut_small) <= sh + 2.0 && cut_small.len() <= v.lints.len()
    };
    if let Some(small) = smaller(size).into_iter().find(|s| fits(s)) {
        v.fixed.push(format!("size {size} -> {small}: the content filled {pct}% of a {size} and fits a {small}"));
        v.size = small.to_string();
        return v;
    }
    let advice = format!(
        "the content fills about {pct}% of the {size} tile and leaves an empty block. Fill it: a Chart or \
         Sparkline of the same data, a Display hero, more rows, or a recipe; or a smaller size"
    );
    if share < FILL_REJECT && dims(size).1 > 1 {
        v.errors.push(format!("{path}: {advice}."));
    } else {
        v.lints.push(format!("FILL {pct}%: {advice}"));
    }
    v
}

/// Is a motion option on (`true`, or a number for a marquee's speed or a rotation's seconds)?
fn moves(el: &Value, k: &str) -> bool {
    matches!(prop(el, k), Value::Bool(true) | Value::Number(_))
}

/// Paths of the element motion in a tree: (continuous: marquee and rotate, one-shot: typewriter).
fn motions(el: &Value, path: &str, out: &mut (Vec<String>, Vec<String>)) {
    for k in ["marquee", "rotate"] {
        if moves(el, k) {
            out.0.push(format!("{path}.props.{k}"));
        }
    }
    if moves(el, "typewriter") {
        out.1.push(format!("{path}.props.typewriter"));
    }
    for (i, c) in kids(el).iter().enumerate() {
        motions(c, &format!("{path}.children[{i}]"), out);
    }
}

/// Motion is a garnish: at most two continuous animations in a tile, none in a 1x1.
fn motion_lints(spec: &Value, path: &str, size: &str) -> Vec<String> {
    let mut m = (Vec::new(), Vec::new());
    motions(spec, path, &mut m);
    let mut out = Vec::new();
    if m.0.len() > MOTION_MAX {
        out.push(format!(
            "MOTION {} continuous animations ({}); at most {MOTION_MAX} per tile: keep the one that carries the news",
            m.0.len(),
            m.0.join(", ")
        ));
    }
    if dims(size) == (1, 1) && !(m.0.is_empty() && m.1.is_empty()) {
        out.push(format!("MOTION in a 1x1 ({}): too small to move; drop it", [m.0, m.1].concat().join(", ")));
    }
    out
}

/// Taller sizes for content a 2x1 cannot hold, smallest first.
const TALLER: [&str; 3] = ["2x2", "3x2", "4x2"];

/// The size a tile's content needs, from the default 2x1: a taller size when it does not hold the
/// content (the first that does, else the largest), else the 2x1, which `judge` shrinks to a 1x1 when
/// the content leaves it empty. (Estimates are of height at a given width: the width only grows with
/// the height, so three metrics in a row are never squeezed into one column.) render_ui gives a spec
/// tile this size when the agent did not choose one; the catalog checks its entries with it.
pub fn best_size(spec: &Value) -> &'static str {
    let holds = |s: &str| {
        let (w, h) = body(s);
        let mut cuts = Vec::new();
        est(spec, "spec", w, h, &mut cuts) <= h * 1.08 && cuts.is_empty()
    };
    if holds("2x1") {
        return "2x1";
    }
    TALLER.into_iter().find(|s| holds(s)).unwrap_or("4x2")
}

/// Smaller sizes to try, smallest first: a tall tile loses its second row; a one-row tile narrows.
fn smaller(size: &str) -> Vec<&'static str> {
    match size {
        "3x2" => vec!["3x1"],
        "2x2" => vec!["2x1"],
        "1x2" => vec!["1x1"],
        "6x1" => vec!["1x1", "2x1", "3x1"],
        "3x1" => vec!["1x1", "2x1"],
        "2x1" => vec!["1x1"],
        _ => vec![],
    }
}

fn walk(el: &Value, path: &str, v: &mut Verdict, styles: &mut BTreeSet<String>, heroes: &mut Vec<String>) {
    let t = ty(el);
    match t {
        "Text" | "Markdown" => {
            let size = match s(el, "size") {
                "" => "md",
                x => x,
            };
            let tone = match s(el, "tone") {
                "" => "default",
                x => x,
            };
            styles.insert(format!("text {size} {tone}"));
        }
        "Heading" => {
            styles.insert(format!("heading {}", prop(el, "level").as_u64().unwrap_or(2).min(2)));
        }
        "Display" | "Gauge" | "Countdown" | "Timer" => heroes.push(t.to_string()),
        "Image" => {
            if let Some(why) = icon_picture(el) {
                v.errors.push(format!(
                    "{path}: {why}: a picture used as an icon. Use {{\"type\":\"Icon\",\"props\":{{\"name\":\"cloud\"}}}} or an \
                     icon prop (the OS's thin line set: {}), or leave it out. Colour pictures are for photos and cover art.",
                    spec::icon_names().join(" ")
                ));
            }
        }
        _ => {}
    }
    if SENTENCES.contains(&t) {
        let text = s(el, "text");
        if buries_numbers(text) {
            let rows: Vec<String> =
                segments(text).iter().filter_map(|seg| pair(seg)).map(|(k, val)| json!({ "key": k, "value": val }).to_string()).collect();
            let example = if rows.is_empty() {
                "{\"type\":\"Metric\",\"props\":{\"label\":\"Humidity\",\"value\":\"{{humidity}}\",\"unit\":\"%\"}}".to_string()
            } else {
                format!("{{\"type\":\"KeyValue\",\"props\":{{\"items\":[{}]}}}}", rows.join(","))
            };
            v.errors.push(format!(
                "{path}.props.text: \"{text}\" buries numbers in a sentence. Numbers are heroes: give each its own row, e.g. \
                 {example}, or a Metric {{label, value, unit}}; keep words alone in Text."
            ));
        }
    }
    for (i, c) in kids(el).iter().enumerate() {
        walk(c, &format!("{path}.children[{i}]"), v, styles, heroes);
    }
}

/// Why an Image is an icon in disguise: a small or icon-named remote picture, or a small colour one.
fn icon_picture(el: &Value) -> Option<&'static str> {
    let src = s(el, "src").to_lowercase();
    let h = prop(el, "height").as_f64();
    let remote = src.starts_with("http");
    let named = ["icon", ".svg", "weather-icons", "emoji"].iter().any(|k| src.contains(k));
    let small = h.is_some_and(|h| h <= 48.0);
    let color = s(el, "tone") == "color";
    if remote && (small || named) {
        Some("a remote icon picture")
    } else if color && (named || (s(el, "fit") == "contain" && h.is_some_and(|h| h <= 96.0))) {
        Some("a small colour picture")
    } else {
        None
    }
}

// ---------------------------------------------------------------------------------------------
// Estimate (mirrors os-genui layout.rs and the renderer's body boxes, without a window)
// ---------------------------------------------------------------------------------------------

const SANS_EM: f32 = 0.55;
const MONO_EM: f32 = 0.6;
const LABEL_LINE: f32 = 14.0;

/// Characters a string shows, with each binding counted as a typical value.
fn shown_chars(s: &str) -> usize {
    pieces(s)
        .iter()
        .map(|(lit, expr)| {
            lit.chars().count()
                + expr.map_or(0, |e| {
                    let f = e.split('|').skip(1).map(|f| f.split(':').next().unwrap_or("").trim()).collect::<Vec<_>>();
                    if f.contains(&"round") || f.contains(&"pct") {
                        2
                    } else if f.contains(&"time") {
                        5
                    } else if f.contains(&"date") || f.contains(&"ago") {
                        6
                    } else if f.contains(&"day") {
                        3
                    } else if e.trim() == "clock" {
                        5
                    } else {
                        6
                    }
                })
        })
        .sum()
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn lines(chars: usize, size: f32, width: f32) -> usize {
    ((chars as f32 * size * SANS_EM / width.max(size)).ceil() as usize).max(1)
}

/// Rows in an items prop: the array's length, N of a `take:N` binding or of an expression that ends
/// in `slice(…, 0, N)` (5 otherwise).
fn rows(el: &Value, k: &str) -> f32 {
    let lead = |n: &str| n.trim_start().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok();
    match prop(el, k) {
        Value::Array(a) => a.len() as f32,
        Value::String(s) if s.starts_with("{{=") && s.contains("slice(") => s.rsplit_once(", 0,").and_then(|(_, n)| lead(n)).unwrap_or(5.0),
        Value::String(s) => s.split("take:").nth(1).and_then(lead).unwrap_or(5.0),
        _ => 0.0,
    }
}

/// The largest dot at which `chars` dot-matrix characters fit `width` (os-ui dotmatrix::width_for).
fn fit_dot(chars: usize, width: f32) -> f32 {
    let c = chars.max(1) as f32;
    width / (c * (5.0 + 4.0 * 0.45) + (c - 1.0) * 1.6)
}

fn numeral_h(dot: f32) -> f32 {
    7.0 * dot + 6.0 * (dot * 0.45).max(1.0)
}

fn metric_h(el: &Value, w: f32, h: f32, value: &str, extra_line: bool) -> f32 {
    let unit_w = if s(el, "unit").is_empty() { 0.0 } else { 40.0 };
    let dot = fit_dot(shown_chars(value), w - 4.0 - unit_w).min(((h - 40.0) / 10.15).clamp(3.0, 9.0)).max(2.5);
    let line = if extra_line || !s(el, "delta").is_empty() || !s(el, "trend").is_empty() { 8.0 + LABEL_LINE } else { 0.0 };
    LABEL_LINE + 8.0 + numeral_h(dot) + line
}

/// Estimated height of `el` in a box `w` x `h` (the share its parent gives it); `cuts` collects text
/// the tile will cut off.
fn est(el: &Value, path: &str, w: f32, h: f32, cuts: &mut Vec<String>) -> f32 {
    let gap = prop(el, "gap").as_f64().map_or(10.0, |g| g as f32);
    let fixed_h = prop(el, "height").as_f64().map(|x| x as f32);
    // A block shown only when a source failed (a gh tile's "install", "sign in") or a list is empty is
    // not the tile's content.
    let kept: Vec<Value>;
    let k = if kids(el).iter().any(spec::stand_in) {
        kept = kids(el).iter().filter(|c| !spec::stand_in(c)).cloned().collect();
        &kept[..]
    } else {
        kids(el)
    };
    let n = k.len().max(1) as f32;
    let visual = |min: f32| fixed_h.unwrap_or(h.max(min));
    match ty(el) {
        "Stack" if s(el, "direction") == "horizontal" => {
            let cw = (w - gap * (n - 1.0)) / n;
            k.iter().enumerate().map(|(i, c)| est(c, &format!("{path}.children[{i}]"), cw, h, cuts)).fold(0.0, f32::max)
        }
        // A Form is its fields in a column and its save key.
        "Form" => {
            let share = (h - 34.0 - gap * n) / n;
            k.iter().enumerate().map(|(i, c)| est(c, &format!("{path}.children[{i}]"), w, share, cuts)).sum::<f32>() + gap * n + 26.0
        }
        "Stack" | "Card" => {
            let title = if ty(el) == "Card" && !s(el, "title").is_empty() { 22.0 } else { 0.0 };
            let gap = if ty(el) == "Card" { 8.0 } else { gap };
            let share = (h - title - gap * (n - 1.0)) / n;
            // A Cells grid fills its box: it takes the height the other children leave, not an even share.
            let grids = k.iter().filter(|c| ty(c) == "Cells" && prop(c, "height").is_null()).count();
            if grids > 0 {
                let rest: f32 = k.iter().enumerate().filter(|(_, c)| ty(c) != "Cells").map(|(i, c)| est(c, &format!("{path}.children[{i}]"), w, share, cuts)).sum();
                return title + rest + (h - title - gap * (n - 1.0) - rest).max(48.0 * grids as f32) + gap * (n - 1.0);
            }
            title + k.iter().enumerate().map(|(i, c)| est(c, &format!("{path}.children[{i}]"), w, share, cuts)).sum::<f32>() + gap * (n - 1.0)
        }
        "Grid" => {
            let cols = prop(el, "columns").as_f64().map_or(2, |c| c as usize).clamp(1, 12);
            let spans: Vec<usize> = k.iter().map(|c| prop(c, "span").as_f64().map_or(1, |s| s as usize).clamp(1, cols)).collect();
            let nrows = spans.iter().sum::<usize>().div_ceil(cols).max(1) as f32;
            let unit = (w - gap * (cols as f32 - 1.0)) / cols as f32;
            let share = (h - gap * (nrows - 1.0)) / nrows;
            let mut row_h: Vec<f32> = Vec::new();
            let mut used = cols;
            for (i, (c, span)) in k.iter().zip(&spans).enumerate() {
                let e = est(c, &format!("{path}.children[{i}]"), unit * *span as f32 + gap * (*span as f32 - 1.0), share, cuts);
                if used + span > cols {
                    row_h.push(e);
                    used = *span;
                } else if let Some(r) = row_h.last_mut() {
                    *r = r.max(e);
                    used += span;
                }
            }
            row_h.iter().sum::<f32>() + gap * (row_h.len() as f32 - 1.0).max(0.0)
        }
        // A marquee is one line that scrolls: never cut.
        "Heading" if moves(el, "marquee") => (if prop(el, "level").as_u64().unwrap_or(2) <= 2 { 24.0 } else { 17.0 }) * 1.45,
        "Text" | "Markdown" if moves(el, "marquee") => {
            let size = match s(el, "size") {
                "sm" => 13.0,
                "lg" => 17.0,
                _ => 14.0,
            };
            size * 1.45
        }
        "Heading" => {
            let size = if prop(el, "level").as_u64().unwrap_or(2) <= 2 { 24.0 } else { 17.0 };
            text_h(el, path, "text", size, w, 2, size * 1.45 * 0.9, cuts)
        }
        "Text" | "Markdown" => {
            let size = match s(el, "size") {
                "sm" => 13.0,
                "lg" => 17.0,
                _ => 14.0,
            };
            text_h(el, path, "text", size, w, 3, size * 1.45, cuts)
        }
        "Quote" => text_h(el, path, "text", 17.0, w, 4, 17.0 * 1.45, cuts) + if s(el, "by").is_empty() { 0.0 } else { 22.0 },
        "Callout" => 24.0 + if s(el, "title").is_empty() { 0.0 } else { 22.0 } + text_h(el, path, "text", 14.0, w - 26.0, 3, 20.3, cuts),
        "Code" => s(el, "text").lines().count().clamp(1, 8) as f32 * 18.0 + 20.0,
        "Metric" => metric_h(el, w, h, &text_of(prop(el, "value")), false),
        "Delta" => metric_h(el, w, h, &text_of(prop(el, "value")), true),
        // A one-row Countdown drops its sentence line (os-genui time.rs, COUNTDOWN_LINE_MIN).
        "Countdown" => metric_h(el, w, h, "0:00", h >= 80.0),
        // A numeral as wide as its box fills it, whatever its height.
        "Display" => {
            let label = if s(el, "label").is_empty() { 0.0 } else { LABEL_LINE + 10.0 };
            let by_width = fit_dot(shown_chars(&text_of(prop(el, "value"))), w - 4.0);
            let by_height = ((h - label) / 10.15).clamp(3.0, 14.0);
            let tall = label + numeral_h(by_width.min(by_height).max(2.5));
            if by_width < by_height {
                tall.max(h)
            } else {
                tall
            }
        }
        "Chart" | "Image" | "Pattern" | "Shape" | "Heatmap" | "Glyph" | "Cells" => visual(48.0),
        "Gauge" => visual(56.0),
        // A ring keeps its reading beside it, so its face is at most about half its box wide.
        "Ring" => h.min(w * 0.45).clamp(56.0, 160.0),
        "Calendar" => {
            let label = if s(el, "label").is_empty() { 0.0 } else { 22.0 };
            let cell = (w / 7.0).min(36.0).min((h - label - 18.0) / 6.0).floor().max(9.0);
            label + 18.0 + 6.0 * cell
        }
        "Sparkline" => fixed_h.unwrap_or(20.0),
        "Badge" => 20.0,
        "Progress" => 8.0 + if s(el, "label").is_empty() { 0.0 } else { 22.0 },
        "Divider" => 1.0,
        "Button" => 34.0,
        "Icon" => prop(el, "size").as_f64().map_or(20.0, |x| x as f32),
        "Rating" => 16.0,
        "Avatar" => 36.0,
        "NowPlaying" => 72.0,
        "LinkCard" => 62.0,
        "Toggle" => 28.0,
        "Slider" => 44.0,
        "Stepper" => 28.0 + if s(el, "label").is_empty() { 0.0 } else { 22.0 },
        "Segmented" => 50.0,
        // A note fills its box (os-genui note.rs).
        "Input" if prop(el, "page").as_bool() == Some(true) => visual(54.0),
        "Input" => 54.0,
        "Actions" => 26.0,
        // Records grow with what the user saves, and a keypad's keys fill their box.
        "Records" => visual(52.0),
        "Keypad" => {
            let cols = prop(el, "columns").as_f64().map_or(4, |c| c as usize).clamp(1, 6);
            let cells: usize = prop(el, "keys").as_array().into_iter().flatten().map(|k| k["span"].as_u64().map_or(1, |s| s as usize)).sum();
            let rows = cells.div_ceil(cols).max(1) as f32;
            visual(rows * 26.0 + (rows - 1.0) * 6.0)
        }
        // The time with its keys under it, or beside it in a one-row tile.
        // A stopwatch with laps lists them under its keys: a square tile's height (genui TIMER_LAPS_MIN).
        "Timer" if h >= 110.0 && prop(el, "laps").as_bool() == Some(true) && prop(el, "mode").as_str() == Some("stopwatch") => 180.0,
        "Timer" if h < 110.0 => LABEL_LINE + 8.0 + 31.0,
        // A countdown with a `log` marks the day's runs on a row under its keys (genui run_marks).
        "Timer" if !s(el, "log").is_empty() => metric_h(el, w, h - 64.0, "25:00", false) + 64.0,
        "Timer" => metric_h(el, w, h - 34.0, "25:00", false) + 34.0,
        "Skeleton" => 48.0,
        // A rotating list: one item in a box two lines tall (one with marquee) over its position dots.
        "List" if moves(el, "rotate") && rows(el, "items") > 1.0 => {
            let n = if moves(el, "marquee") { 1.0 } else { 2.0 };
            n * 14.0 * 1.45 + 14.0
        }
        "List" => {
            let r = rows(el, "items");
            for (i, it) in prop(el, "items").as_array().into_iter().flatten().enumerate() {
                let t = text_of(it);
                if !t.contains("{{") && !moves(el, "marquee") && lines(shown_chars(&t), 14.0, w - 32.0) > 1 {
                    cuts.push(format!("TRUNCATED {path}.props.items[{i}]: about {} characters fit a row", fits(14.0, w - 32.0)));
                }
            }
            r * 20.0 + (r - 1.0).max(0.0) * 10.0
        }
        "KeyValue" => {
            let items = prop(el, "items").as_array().cloned().unwrap_or_default();
            for (i, it) in items.iter().enumerate() {
                let (kk, vv) = (text_of(&it["key"]), text_of(&it["value"]));
                let need = kk.chars().count() as f32 * 10.0 * MONO_EM + shown_chars(&vv) as f32 * 14.0 * SANS_EM + 16.0;
                if need > w && !vv.contains("{{") {
                    cuts.push(format!("TRUNCATED {path}.props.items[{i}]: the row needs about {need:.0} px of {w:.0}; shorten it"));
                }
            }
            let r = rows(el, "items");
            // Two facts get more air between them (genui kv_gap).
            r * 20.0 + (r - 1.0).max(0.0) * if r <= 2.0 { 18.0 } else { 8.0 }
        }
        "Table" => 16.0 + rows(el, "rows") * 24.0,
        "Timeline" | "Steps" => {
            let r = rows(el, "items");
            r * 22.0 + (r - 1.0).max(0.0) * 8.0
        }
        "Agenda" => rows(el, "items") * 30.0,
        "Checklist" => {
            let r = rows(el, "items");
            r * 20.0 + (r - 1.0).max(0.0) * 8.0
        }
        _ => 16.0,
    }
}

/// Characters of `size` px text that fit one line of `width`.
fn fits(size: f32, width: f32) -> usize {
    (width / (size * SANS_EM)) as usize
}

#[allow(clippy::too_many_arguments)]
fn text_h(el: &Value, path: &str, k: &str, size: f32, w: f32, clamp: usize, lh: f32, cuts: &mut Vec<String>) -> f32 {
    let text = text_of(prop(el, k));
    let n = lines(shown_chars(&text), size, w);
    if n > clamp && !text.contains("{{") {
        cuts.push(format!(
            "TRUNCATED {path}.props.{k}: {} characters, about {} fit ({clamp} lines); shorten it or move it to detail",
            text.chars().count(),
            fits(size, w) * clamp
        ));
    }
    n.min(clamp) as f32 * lh
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed_of(mut spec: Value) -> (Value, Vec<String>) {
        let mut fixed = Vec::new();
        repair(&mut spec, "spec", &mut fixed);
        (spec, fixed)
    }

    #[test]
    fn body_boxes_match_the_shell() {
        assert_eq!(body("3x2"), (612.0, 258.0));
        assert_eq!(body("1x1"), (168.0, 76.0));
        assert_eq!(body("2x1"), (390.0, 76.0));
    }

    #[test]
    fn obvious_mistakes_are_repaired_not_rejected() {
        let (spec, notes) = fixed_of(json!({ "children": [
            { "props": { "label": "Uptime", "value": "1h" } },
            { "type": "Divided" },
            { "type": "image", "props": { "src": "~/Pictures/c.png", "height": 16, "fit": "Cover" } }
        ]}));
        assert_eq!(spec["type"], "Stack");
        assert_eq!(spec["children"][0]["type"], "Metric");
        assert_eq!(spec["children"][1]["type"], "Divider");
        assert_eq!(spec["children"][2]["type"], "Image");
        assert_eq!(spec["children"][2]["props"]["height"], 24);
        assert_eq!(spec["children"][2]["props"]["fit"], "cover");
        assert_eq!(notes.len(), 6, "{notes:?}");
        assert!(spec::Report::check(&spec, "spec").errors.is_empty());
        let (banana, notes) = fixed_of(json!({ "type": "Banana" }));
        assert!(notes.is_empty() && banana["type"] == "Banana");
    }

    #[test]
    fn slop_separators_become_commas() {
        let mut hits = BTreeSet::new();
        assert_eq!(clean("Kapalı · Hissedilen {{feels}}°", &mut hits), "Kapalı, Hissedilen {{feels}}°");
        assert_eq!(clean("CPU // MEMORY", &mut hits), "CPU, MEMORY");
        assert_eq!(clean("Fast — and cheap", &mut hits), "Fast, and cheap");
        assert_eq!(clean("— Ada Lovelace", &mut hits), "Ada Lovelace");
        assert_eq!(clean("2020—2024", &mut hits), "2020-2024");
        assert_eq!(clean("a | b", &mut hits), "a, b");
        assert_eq!(clean("{{a|round}} and {{b|fixed:1}}", &mut hits), "{{a|round}} and {{b|fixed:1}}");
        assert_eq!(clean("see https://a.b/c//d · x", &mut hits), "see https://a.b/c//d · x");
        assert_eq!(clean("6° / 8°", &mut hits), "6° / 8°");
        assert_eq!(hits.len(), 4, "{hits:?}");
    }

    #[test]
    fn numbering_ornaments_go() {
        assert_eq!(strip_ornament("01 Overview").as_deref(), Some("Overview"));
        assert_eq!(strip_ornament("02/04 SYSTEM").as_deref(), Some("SYSTEM"));
        assert_eq!(strip_ornament("03 · Notes").as_deref(), Some("Notes"));
        assert_eq!(strip_ornament("09:30 standup"), None);
        assert_eq!(strip_ornament("2026 plan"), None);
        assert_eq!(strip_ornament("07"), None);
        let (spec, fixed) = fixed_of(json!({ "type": "Heading", "props": { "text": "01 HAVA" } }));
        assert_eq!(spec["props"]["text"], "HAVA");
        assert!(fixed[0].contains("ornament"));
    }

    #[test]
    fn numbers_in_sentences() {
        assert!(buries_numbers("Nem %{{humidity}} · Rüzgâr {{wind}} km/sa"));
        assert!(buries_numbers("{{desc}}, Hissedilen {{feels}}°"));
        assert!(buries_numbers("Disk at 96%"));
        assert!(buries_numbers("{{cpu|round}} load"));
        assert!(!buries_numbers("{{count}} new messages"));
        assert!(!buries_numbers("Standup at 09:30"));
        assert!(!buries_numbers("Released in 2024"));
        assert!(!buries_numbers("Updated {{ts|ago}}"));
        assert!(!buries_numbers("{{desc}}"));
    }

    #[test]
    fn motion_is_a_garnish() {
        let long = "a headline much longer than any tile is wide, about a quiet machine ".repeat(4);
        let line = |k: &str| json!({ "type": "Text", "props": { "text": long, (k): true } });
        // A marquee line is never cut; the same text without one is.
        let cut = |el: &Value| {
            let mut cuts = Vec::new();
            est(el, "spec", 390.0, 76.0, &mut cuts);
            cuts.len()
        };
        assert_eq!(cut(&line("marquee")), 0);
        assert_eq!(cut(&line("typewriter")), 1);
        let three = json!({ "type": "Stack", "children": [line("marquee"), line("marquee"),
            { "type": "List", "props": { "items": ["a", "b"], "rotate": 6 } }] });
        let v = judge(&three, "spec", "3x2", false);
        assert!(v.lints.iter().any(|l| l.starts_with("MOTION 3 continuous")), "{:?}", v.lints);
        let v = judge(&json!({ "type": "Text", "props": { "text": "Hi", "typewriter": true } }), "spec", "1x1", false);
        assert!(v.lints.iter().any(|l| l.starts_with("MOTION in a 1x1 (spec.props.typewriter)")), "{:?}", v.lints);
        let v = judge(&json!({ "type": "Text", "props": { "text": "Hi", "marquee": false } }), "spec", "1x1", false);
        assert!(v.lints.is_empty(), "{:?}", v.lints);
        // A rotating feed fills a one-row tile with one item at a time.
        let feed = json!({ "type": "List", "props": { "items": "{{hits|take:8|pluck:title}}", "rotate": 6 } });
        let v = judge(&feed, "spec", "2x1", true);
        assert!(v.lints.is_empty() && v.errors.is_empty() && v.size == "2x1", "{v:?}");
    }

    /// The weather tile the owner called ugly: its chained sentence becomes rows; what is not a chain,
    /// and the pictures used as icons, are refused with a concrete fix.
    #[test]
    fn the_ugly_weather_tile() {
        let ugly = json!({ "type": "Stack", "props": { "direction": "vertical", "gap": 10 }, "children": [
            { "type": "Stack", "props": { "direction": "horizontal", "gap": 14 }, "children": [
                { "type": "Image", "props": { "fit": "contain", "height": 72, "src": "{{icon}}", "tone": "color" } },
                { "type": "Stack", "props": { "gap": 2 }, "children": [
                    { "type": "Metric", "props": { "label": "İstanbul", "unit": "°C", "value": "{{temp}}" } },
                    { "type": "Text", "props": { "size": "sm", "text": "{{desc}} · Hissedilen {{feels}}°", "tone": "muted" } }] }] },
            { "type": "Stack", "props": { "direction": "horizontal", "gap": 6 }, "children": [
                { "type": "Image", "props": { "fit": "contain", "height": 24, "tone": "color",
                  "src": "https://raw.githubusercontent.com/basmilius/weather-icons/dev/production/line/png/128/humidity.png" } },
                { "type": "Text", "props": { "size": "sm", "text": "Nem %{{humidity}} · Rüzgâr {{wind}} km/sa · Hamle {{gust}}" } }] },
            { "type": "Text", "props": { "size": "sm", "tone": "muted",
              "text": "Bugün {{today_min}}° / {{today_max}}° · %{{today_precip}}    Yarın {{tomorrow_min}}° / {{tomorrow_max}}° · %{{tomorrow_precip}}" } }
        ]});
        let (spec, fixed) = fixed_of(ugly);
        assert!(fixed.iter().any(|f| f.contains("separators ·")), "{fixed:?}");
        let rows = &spec["children"][1]["children"][1];
        assert_eq!(rows["type"], "KeyValue", "{fixed:?}");
        assert_eq!(rows["props"]["items"][0], json!({ "key": "Nem", "value": "%{{humidity}}" }));
        assert_eq!(rows["props"]["items"][1], json!({ "key": "Rüzgâr", "value": "{{wind}} km/sa" }));
        assert_eq!(rows["props"]["items"][2], json!({ "key": "Hamle", "value": "{{gust}}" }));
        let v = judge(&spec, "spec", "3x2", true);
        let all = v.errors.join("\n");
        assert!(all.contains("children[0].children[0]: a small colour picture"), "{all}");
        assert!(all.contains("children[1].children[0]: a remote icon picture"), "{all}");
        assert!(all.contains("Hissedilen"), "{all}");
    }

    #[test]
    fn the_best_size_fits_and_fills() {
        let metrics = json!({ "type": "Grid", "props": { "columns": 3 }, "children": [
            { "type": "Metric", "props": { "label": "CPU", "value": "4", "unit": "%" } },
            { "type": "Metric", "props": { "label": "RAM", "value": "5", "unit": "%" } },
            { "type": "Metric", "props": { "label": "Disk", "value": "6", "unit": "%" } }] });
        assert_eq!(best_size(&metrics), "2x1");
        let lonely = json!({ "type": "Text", "props": { "text": "Nothing new today" } });
        assert_eq!(best_size(&lonely), "2x1", "judge then shrinks it to a 1x1");
        assert_eq!(judge(&lonely, "spec", best_size(&lonely), true).size, "1x1");
        let list = |n: usize| json!({ "type": "List", "props": { "items": (0..n).map(|i| format!("Item {i}")).collect::<Vec<_>>() } });
        assert_eq!(best_size(&list(6)), "2x2");
        assert_eq!(best_size(&list(200)), "4x2", "the largest when nothing holds it");
    }

    #[test]
    fn sparse_tiles_shrink_or_are_refused() {
        let metrics = json!({ "type": "Grid", "props": { "columns": 3 }, "children": [
            { "type": "Metric", "props": { "label": "CPU", "value": "{{cpu|round}}", "unit": "%" } },
            { "type": "Metric", "props": { "label": "RAM", "value": "{{mem|round}}", "unit": "%" } },
            { "type": "Metric", "props": { "label": "Disk", "value": "{{disk|round}}", "unit": "%" } }] });
        let v = judge(&metrics, "spec", "3x2", true);
        assert_eq!(v.size, "3x1", "{v:?}");
        let lonely = json!({ "type": "Text", "props": { "text": "Nothing new today" } });
        let v = judge(&lonely, "spec", "2x2", true);
        assert_eq!(v.size, "2x1");
        let list = json!({ "type": "Stack", "children": [
            { "type": "Heading", "props": { "text": "Inbox", "level": 3 } },
            { "type": "List", "props": { "items": ["One message here", "Another message"] } }] });
        let v = judge(&list, "spec", "4x2", true);
        assert!(v.errors.iter().any(|e| e.contains("empty block")), "{v:?}");
        let chart = json!({ "type": "Stack", "children": [
            { "type": "Heading", "props": { "text": "Load", "level": 3 } },
            { "type": "Chart", "props": { "data": "{{load}}" } }] });
        let v = judge(&chart, "spec", "3x2", true);
        assert!(v.errors.is_empty() && v.lints.is_empty() && v.size == "3x2", "{v:?}");
    }

    #[test]
    fn styles_heroes_and_cut_text() {
        let busy = json!({ "type": "Stack", "children": [
            { "type": "Display", "props": { "value": "{{a}}" } },
            { "type": "Display", "props": { "value": "{{b}}" } },
            { "type": "Heading", "props": { "text": "A" } },
            { "type": "Text", "props": { "text": "b", "tone": "muted" } },
            { "type": "Text", "props": { "text": "c", "size": "sm" } },
            { "type": "Text", "props": { "text": "d".repeat(400) } }] });
        let v = judge(&busy, "spec", "2x2", true);
        assert!(v.lints.iter().any(|l| l.starts_with("STYLES 4")), "{:?}", v.lints);
        assert!(v.lints.iter().any(|l| l.starts_with("HEROES 2")), "{:?}", v.lints);
        assert!(v.lints.iter().any(|l| l.starts_with("TRUNCATED spec.children[5].props.text")), "{:?}", v.lints);
    }
}
