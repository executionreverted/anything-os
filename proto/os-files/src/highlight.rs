//! Syntax colour for the quick-look text preview. syntect (pure-Rust regex, no C) parses the lines
//! shown; its scopes map to a handful of Paper Instrument tones through a small table, so the code
//! matches the OS in every theme instead of wearing a bundled editor theme. Tones are stored with
//! the preview and turned into colours at draw time, so a theme switch needs no rebuild.
use gpui::Rgba;
use os_ui::style;
use std::ops::Range;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

/// Highlighting gives up (plain mono) after this long. A syntax's first use compiles its regexes
/// lazily (about 30 ms extra for Rust), so that run gets `COLD` times the budget.
pub const BUDGET: Duration = Duration::from_millis(30);
const COLD: u32 = 5;

/// True the first time `name` is seen.
fn first_use(name: &str) -> bool {
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = !seen.iter().any(|s| s == name);
    if fresh {
        seen.push(name.to_string());
    }
    fresh
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Comment,
    /// Keywords and storage: the one place the action orange appears.
    Keyword,
    String,
    /// Numbers, constants, escapes.
    Number,
    /// Keys, tags, attribute and type names.
    Name,
    /// Markdown headings.
    Heading,
}

/// Tone runs of one line (byte ranges), Plain gaps left out.
pub type Spans = Vec<(Range<usize>, Tone)>;

pub fn color(t: Tone) -> Rgba {
    match t {
        Tone::Plain => style::text(),
        Tone::Comment => style::faint(),
        Tone::Keyword => style::accent_text(),
        Tone::String => style::agent_text(),
        Tone::Number => style::blend(style::accent_text(), style::muted(), 0.5),
        Tone::Name => style::muted(),
        Tone::Heading => style::accent_text(),
    }
}

/// The syntax definitions, parsed once on first use (call from a background thread).
fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// Scope prefixes, most specific first; the innermost scope with a match wins.
const TABLE: &[(&str, Tone)] = &[
    ("punctuation.definition.string", Tone::String),
    ("punctuation.definition.comment", Tone::Comment),
    ("markup.heading", Tone::Heading),
    ("markup.underline.link", Tone::String),
    ("string", Tone::String),
    ("constant", Tone::Number),
    ("keyword.operator", Tone::Plain),
    ("keyword", Tone::Keyword),
    ("storage", Tone::Keyword),
    ("entity.name.tag", Tone::Name),
    ("entity.other.attribute-name", Tone::Name),
    ("entity.name.type", Tone::Name),
    ("entity.name.class", Tone::Name),
    ("support.type", Tone::Name),
    ("support.class", Tone::Name),
];

fn selectors() -> &'static [(Scope, Tone)] {
    static SEL: OnceLock<Vec<(Scope, Tone)>> = OnceLock::new();
    SEL.get_or_init(|| TABLE.iter().filter_map(|(s, t)| Scope::new(s).ok().map(|s| (s, *t))).collect())
}

/// The tone of text under `stack` (outermost scope first). A comment anywhere wins, then a mapping
/// key (so JSON keys do not read as strings), then the innermost scope the table knows.
pub fn tone_of(stack: &[Scope]) -> Tone {
    let is = |s: &str| Scope::new(s).map(|p| stack.iter().any(|x| p.is_prefix_of(*x))).unwrap_or(false);
    if is("comment") {
        return Tone::Comment;
    }
    if is("meta.mapping.key") || is("meta.structure.dictionary.key") || is("support.type.property-name") || is("entity.name.tag") {
        return Tone::Name;
    }
    for scope in stack.iter().rev() {
        if let Some((_, t)) = selectors().iter().find(|(sel, _)| sel.is_prefix_of(*scope)) {
            return *t;
        }
    }
    Tone::Plain
}

/// Aliases for extensions the default definitions do not list.
fn alias(ext: &str) -> &str {
    match ext {
        "ts" | "tsx" | "jsx" | "mjs" | "cjs" => "js",
        "zsh" | "bash" | "ksh" => "sh",
        "markdown" | "mdx" => "md",
        "yml" => "yaml",
        "h" | "hpp" => "cpp",
        other => other,
    }
}

/// The syntax for a file: by extension first, then by its first line (a shebang or a modeline).
/// Plain text counts as unknown.
fn pick<'a>(ss: &'a SyntaxSet, ext: &str, first: &str) -> Option<&'a SyntaxReference> {
    let found = ss.find_syntax_by_extension(alias(ext)).or_else(|| ss.find_syntax_by_first_line(first));
    found.filter(|s| s.name != "Plain Text")
}

/// Tone runs for each of `lines`, or None for an unknown syntax or when `budget` runs out
/// (the preview then stays plain).
pub fn highlight(ext: &str, lines: &[String], budget: Duration) -> Option<Vec<Spans>> {
    let ss = syntaxes();
    let syntax = pick(ss, ext, lines.first().map(String::as_str).unwrap_or(""))?;
    let budget = if first_use(&syntax.name) { budget * COLD } else { budget };
    let start = Instant::now();
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let text = format!("{line}\n");
        let ops = state.parse_line(&text, ss).ok()?;
        let mut spans: Spans = Vec::new();
        let mut push = |from: usize, to: usize, tone: Tone| {
            let to = to.min(line.len());
            if from >= to || tone == Tone::Plain {
                return;
            }
            match spans.last_mut() {
                Some((r, t)) if *t == tone && r.end == from => r.end = to,
                _ => spans.push((from..to, tone)),
            }
        };
        let mut at = 0;
        for (i, op) in &ops {
            push(at, *i, tone_of(stack.as_slice()));
            stack.apply(op).ok()?;
            at = *i;
        }
        push(at, line.len(), tone_of(stack.as_slice()));
        out.push(spans);
        if start.elapsed() > budget {
            return None;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(names: &[&str]) -> Vec<Scope> {
        names.iter().map(|n| Scope::new(n).unwrap()).collect()
    }

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(str::to_string).collect()
    }

    #[test]
    fn scopes_map_to_tones() {
        assert_eq!(tone_of(&stack(&["source.rust", "keyword.control.rust"])), Tone::Keyword);
        assert_eq!(tone_of(&stack(&["source.rust", "storage.type.function.rust"])), Tone::Keyword);
        assert_eq!(tone_of(&stack(&["source.rust", "keyword.operator.arithmetic.rust"])), Tone::Plain);
        assert_eq!(tone_of(&stack(&["source.rust", "string.quoted.double.rust"])), Tone::String);
        assert_eq!(tone_of(&stack(&["source.rust", "string.quoted.double.rust", "punctuation.definition.string.begin.rust"])), Tone::String);
        assert_eq!(tone_of(&stack(&["source.rust", "constant.numeric.integer.decimal.rust"])), Tone::Number);
        assert_eq!(tone_of(&stack(&["source.rust", "entity.name.type.rust"])), Tone::Name);
        assert_eq!(tone_of(&stack(&["text.html.markdown", "markup.heading.markdown"])), Tone::Heading);
        assert_eq!(tone_of(&stack(&["source.rust", "meta.function.rust"])), Tone::Plain);
        // A comment wins over what is inside it; a key wins over its string scope.
        assert_eq!(tone_of(&stack(&["source.rust", "comment.line.double-slash.rust", "string.quoted.rust"])), Tone::Comment);
        assert_eq!(tone_of(&stack(&["source.json", "meta.structure.dictionary.key.json", "string.quoted.double.json"])), Tone::Name);
        assert_eq!(tone_of(&stack(&["source.json", "support.type.property-name.json", "punctuation.definition.string.begin.json"])), Tone::Name);
        assert_eq!(tone_of(&[]), Tone::Plain);
    }

    #[test]
    fn syntax_is_picked_by_extension_then_first_line() {
        let ss = syntaxes();
        assert_eq!(pick(ss, "rs", "").map(|s| s.name.as_str()), Some("Rust"));
        assert_eq!(pick(ss, "json", "").map(|s| s.name.as_str()), Some("JSON"));
        assert_eq!(pick(ss, "md", "").map(|s| s.name.as_str()), Some("Markdown"));
        assert_eq!(pick(ss, "yml", "").map(|s| s.name.as_str()), Some("YAML"));
        assert!(pick(ss, "", "#!/usr/bin/env bash").is_some_and(|s| s.name.contains("Bash") || s.name.contains("Shell")));
        assert!(pick(ss, "", "#!/bin/sh").is_some());
        // Unknown, or plain text, stays unhighlighted.
        assert!(pick(ss, "txt", "hello").is_none());
        assert!(pick(ss, "zzz", "just words").is_none());
    }

    #[test]
    fn highlights_rust_and_json() {
        let src = lines("fn main() {\n    let n = 42; // note\n    let s = \"hi\";\n}");
        let spans = highlight("rs", &src, Duration::from_secs(5)).unwrap();
        assert_eq!(spans.len(), src.len());
        assert_eq!(spans[0][0], (0..2, Tone::Keyword));
        let tones = |i: usize| spans[i].iter().map(|(_, t)| *t).collect::<Vec<_>>();
        assert!(tones(1).contains(&Tone::Number) && tones(1).contains(&Tone::Comment));
        assert!(tones(2).contains(&Tone::String));
        // Runs stay inside their line and never overlap.
        for (l, s) in src.iter().zip(&spans) {
            let mut end = 0;
            for (r, _) in s {
                assert!(r.start >= end && r.end <= l.len() && l.is_char_boundary(r.start) && l.is_char_boundary(r.end));
                end = r.end;
            }
        }
        let json = highlight("json", &lines("{\"a\": [1, true, \"x\"]}"), Duration::from_secs(5)).unwrap();
        assert_eq!(json[0][0].1, Tone::Name);
        assert!(json[0].iter().any(|(_, t)| *t == Tone::Number) && json[0].iter().any(|(_, t)| *t == Tone::String));
    }

    #[test]
    fn falls_back_to_plain() {
        let src = lines("fn main() {}\nfn other() {}");
        // Unknown syntax and an exhausted budget both give None (plain mono).
        assert!(highlight("zzz", &src, Duration::from_secs(5)).is_none());
        assert!(highlight("rs", &src, Duration::ZERO).is_none());
        assert_eq!(highlight("rs", &[], Duration::from_secs(5)), Some(vec![]));
    }
}
