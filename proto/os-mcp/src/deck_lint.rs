//! Deck lint (§8.3): variety and pacing across slides, on top of each slide's element lint.
//! The outline is linted on titles and moves; a built deck also on layouts and slide content.
use crate::lang;
use crate::spec::Report;
use serde_json::Value;

const BOLD_MOVES: &[&str] = &["giant-number", "full-bleed-dither", "chart-hero"];
const TITLE_WORDS: usize = 8;
const STATEMENT_WORDS: usize = 12;
const LIST_ITEMS: usize = 5;

/// One slide as the lint sees it. `layout`, `spec` and `report` are absent in the outline phase.
pub struct SlideFacts<'a> {
    pub title: &'a str,
    pub mv: &'a str,
    pub layout: Option<&'a str>,
    pub spec: Option<&'a Value>,
    pub report: Option<&'a Report>,
}

pub fn lint(slides: &[SlideFacts], signature: &str, deck_lang: &str, data_file: bool) -> Vec<String> {
    let mut out = Vec::new();
    let n = slides.len();
    for (i, pair) in slides.windows(2).enumerate() {
        match (pair[0].layout, pair[1].layout) {
            (Some(a), Some(b)) if a == b => out.push(format!("LAYOUT REPEAT slides {}-{} are both {a}", i + 1, i + 2)),
            (None, None) if pair[0].mv == pair[1].mv => out.push(format!("MOVE REPEAT slides {}-{} are both {}", i + 1, i + 2, pair[0].mv)),
            _ => {}
        }
    }
    for (c, chunk) in slides.chunks(4).enumerate() {
        if chunk.len() == 4 && !chunk.iter().any(|s| BOLD_MOVES.contains(&s.mv)) {
            out.push(format!("NO BOLD MOVE in slides {}-{} (use {})", c * 4 + 1, c * 4 + 4, BOLD_MOVES.join(", ")));
        }
    }
    let is_list = |s: &SlideFacts| s.mv == "list" || s.layout == Some("list");
    if slides.first().map_or(false, is_list) {
        out.push("LIST FIRST: open with a hook, not a list".into());
    }
    if n > 1 && slides.last().map_or(false, is_list) {
        out.push("LIST LAST: close with a statement or a number, not a list".into());
    }
    let big = |s: &SlideFacts| match s.layout {
        Some(l) => l == "number" || l == "image-full",
        None => s.mv == "giant-number" || s.mv == "full-bleed-dither",
    };
    if n > 8 && !slides.iter().any(big) {
        out.push(format!("NO NUMBER OR IMAGE-FULL slide in {n} slides"));
    }
    for (i, s) in slides.iter().enumerate() {
        let words = s.title.split_whitespace().count();
        if words > TITLE_WORDS {
            out.push(format!("TITLE LONG slide {} ({words} words, max {TITLE_WORDS})", i + 1));
        }
    }
    let sig_move = signature.split(':').next().unwrap_or("").trim();
    if signature.trim().is_empty() {
        out.push("SIGNATURE missing: name the one bold move the deck is remembered for".into());
    } else if !slides.iter().any(|s| s.mv == sig_move) {
        out.push(format!("SIGNATURE {sig_move} is not the move of any slide"));
    }
    if slides.iter().all(|s| s.spec.is_some()) {
        content_lint(slides, deck_lang, data_file, &mut out);
    }
    out
}

fn content_lint(slides: &[SlideFacts], deck_lang: &str, data_file: bool, out: &mut Vec<String>) {
    let visual = slides.iter().filter(|s| s.spec.map_or(false, has_visual)).count();
    if visual * 5 < slides.len() {
        out.push(format!("VISUALS {visual} of {} slides (min 20%: Display, Chart, dithered Image, Pattern, Glyph)", slides.len()));
    }
    let mut text = String::new();
    for (i, s) in slides.iter().enumerate() {
        let Some(r) = s.report else { continue };
        let n = i + 1;
        out.extend(r.lints.iter().filter(|l| !l.starts_with("LANG")).map(|l| format!("slide {n}: {l}")));
        if r.accents > 1 {
            out.push(format!("ACCENTS {} on slide {n} (max 1)", r.accents));
        }
        if s.layout == Some("statement") && r.words > STATEMENT_WORDS {
            out.push(format!("STATEMENT LONG slide {n} ({} words, max {STATEMENT_WORDS})", r.words));
        }
        let items = s.spec.map_or(0, max_list_items);
        if items > LIST_ITEMS {
            out.push(format!("LIST LONG slide {n} ({items} items, max {LIST_ITEMS})"));
        }
        if !data_file {
            out.extend(r.unsourced.iter().map(|p| format!("UNSOURCED NUMBER slide {n} {p}: name the user's file in data_file or set est:true")));
        }
        text.push(' ');
        text.push_str(&r.text);
        text.push(' ');
        text.push_str(s.title);
    }
    if let Some(found) = lang::detect(&text).filter(|l| *l != deck_lang) {
        out.push(format!("LANG slides read {found}; the deck language is {deck_lang}"));
    }
}

fn walk<'a>(el: &'a Value, f: &mut dyn FnMut(&'a Value)) {
    f(el);
    for c in el["children"].as_array().into_iter().flatten() {
        walk(c, f);
    }
}

fn has_visual(spec: &Value) -> bool {
    let mut found = false;
    walk(spec, &mut |el| {
        found |= match el["type"].as_str().unwrap_or("") {
            "Display" | "Chart" | "Pattern" | "Glyph" => true,
            "Image" => el["props"]["dither"].as_bool() != Some(false), // os-genui dithers by default
            _ => false,
        };
    });
    found
}

fn max_list_items(spec: &Value) -> usize {
    let mut max = 0;
    walk(spec, &mut |el| {
        if el["type"] == "List" {
            max = max.max(el["props"]["items"].as_array().map_or(0, Vec::len));
        }
    });
    max
}
