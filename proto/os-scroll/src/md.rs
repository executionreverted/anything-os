//! A small Markdown reader for scrolls: blocks (headings, paragraphs, bullet / numbered / task items,
//! quotes, fenced code, tables, rules) and inline spans (bold, italic, code, strikethrough, links).
//! Pure data: the view draws it, and `changed` tells which blocks a new version brought.
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Marker {
    Bullet,
    /// "3." as written.
    Number(String),
    /// A checklist item: done or not.
    Task(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Block {
    Heading(u8, String),
    Para(String),
    Item { depth: u8, marker: Marker, text: String },
    Quote(String),
    Code { lang: String, lines: Vec<String> },
    Table { head: Vec<String>, align: Vec<Align>, rows: Vec<Vec<String>> },
    Rule,
}

fn heading(line: &str) -> Option<(u8, String)> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &line[hashes..];
    if !(rest.is_empty() || rest.starts_with(' ')) {
        return None;
    }
    Some((hashes as u8, rest.trim().trim_end_matches('#').trim().to_string()))
}

fn rule(line: &str) -> bool {
    let s: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    s.len() >= 3 && ["-", "*", "_"].iter().any(|c| s.chars().all(|x| x.to_string() == *c))
}

/// A list item: (depth, marker, text).
fn item(raw: &str) -> Option<(u8, Marker, String)> {
    let trimmed = raw.trim_start();
    let indent = raw.len() - trimmed.len();
    let depth = (indent / 2).min(4) as u8;
    let (marker, rest) = if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|b| trimmed.strip_prefix(b)) {
        (Marker::Bullet, rest)
    } else {
        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        let after = &trimmed[digits..];
        if digits == 0 || digits > 3 || !(after.starts_with(". ") || after.starts_with(") ")) {
            return None;
        }
        (Marker::Number(format!("{}.", &trimmed[..digits])), &after[2..])
    };
    let task = |done: bool, r: &str| (Marker::Task(done), r.trim_start().to_string());
    let (marker, text) = match rest.get(..3) {
        Some("[ ]") if marker == Marker::Bullet => task(false, &rest[3..]),
        Some("[x]") | Some("[X]") if marker == Marker::Bullet => task(true, &rest[3..]),
        _ => (marker, rest.trim().to_string()),
    };
    Some((depth, marker, text))
}

/// The cells of a table row: `| a | b |` -> ["a", "b"] (`\|` stays a bar inside a cell).
fn cells(line: &str) -> Vec<String> {
    let s = line.trim();
    let s = s.strip_prefix('|').unwrap_or(s);
    let s = s.strip_suffix('|').filter(|r| !r.ends_with('\\')).unwrap_or(s);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                cur.push('|');
                chars.next();
            }
            '|' => out.push(std::mem::take(&mut cur).trim().to_string()),
            c => cur.push(c),
        }
    }
    out.push(cur.trim().to_string());
    out
}

/// A table's separator row (`|---|:--:|--:|`): the columns' alignment.
fn separator(line: &str) -> Option<Vec<Align>> {
    if !line.contains('-') {
        return None;
    }
    let cols = cells(line);
    cols.iter()
        .map(|c| {
            let dashes = c.trim_matches(':');
            (!dashes.is_empty() && dashes.chars().all(|x| x == '-')).then(|| match (c.starts_with(':'), c.ends_with(':')) {
                (true, true) => Align::Center,
                (false, true) => Align::Right,
                _ => Align::Left,
            })
        })
        .collect()
}

/// Parses a document into blocks.
pub fn parse(text: &str) -> Vec<Block> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<Block> = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let flush = |para: &mut Vec<String>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Para(std::mem::take(para).join(" ")));
        }
    };
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i].trim_end_matches('\r');
        let line = raw.trim();
        // Fenced code runs to its closing fence (or the end).
        if let Some(fence) = ["```", "~~~"].into_iter().find(|f| line.starts_with(f)) {
            flush(&mut para, &mut out);
            let lang = line[3..].trim().to_string();
            let mut body = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with(fence) {
                body.push(lines[i].trim_end_matches('\r').replace('\t', "    "));
                i += 1;
            }
            out.push(Block::Code { lang, lines: body });
            i += 1;
            continue;
        }
        if line.is_empty() {
            flush(&mut para, &mut out);
            i += 1;
            continue;
        }
        // A setext heading: a paragraph line underlined with === or ---.
        if para.len() == 1 && (line.chars().all(|c| c == '=') || (line.chars().all(|c| c == '-') && line.len() >= 2)) {
            let text = para.pop().unwrap_or_default();
            out.push(Block::Heading(if line.starts_with('=') { 1 } else { 2 }, text));
            i += 1;
            continue;
        }
        if let Some((level, text)) = heading(line) {
            flush(&mut para, &mut out);
            out.push(Block::Heading(level, text));
            i += 1;
            continue;
        }
        if rule(line) {
            flush(&mut para, &mut out);
            out.push(Block::Rule);
            i += 1;
            continue;
        }
        if line.starts_with('|') || (line.contains('|') && lines.get(i + 1).is_some_and(|n| separator(n).is_some())) {
            if let Some(align) = lines.get(i + 1).and_then(|n| separator(n)) {
                flush(&mut para, &mut out);
                let head = cells(line);
                let n = head.len();
                let mut rows = Vec::new();
                i += 2;
                while i < lines.len() && lines[i].contains('|') && !lines[i].trim().is_empty() {
                    let mut r = cells(lines[i]);
                    r.resize(n, String::new());
                    rows.push(r);
                    i += 1;
                }
                let mut align = align;
                align.resize(n, Align::Left);
                out.push(Block::Table { head, align, rows });
                continue;
            }
        }
        if let Some(q) = line.strip_prefix('>') {
            flush(&mut para, &mut out);
            let mut text = vec![q.trim().to_string()];
            i += 1;
            while i < lines.len() && lines[i].trim().starts_with('>') {
                text.push(lines[i].trim()[1..].trim().to_string());
                i += 1;
            }
            out.push(Block::Quote(text.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ")));
            continue;
        }
        if let Some((depth, marker, text)) = item(raw) {
            flush(&mut para, &mut out);
            let mut text = text;
            i += 1;
            // Lazy continuation: indented lines that start nothing new belong to the item.
            while i < lines.len() {
                let next = lines[i];
                let t = next.trim();
                if t.is_empty() || !next.starts_with(' ') || item(next).is_some() || heading(t).is_some() || t.starts_with("```") || t.starts_with('>') {
                    break;
                }
                text.push(' ');
                text.push_str(t);
                i += 1;
            }
            out.push(Block::Item { depth, marker, text });
            continue;
        }
        para.push(line.to_string());
        i += 1;
    }
    flush(&mut para, &mut out);
    out
}

/// Which of `new`'s blocks a version brought: those not in `old` (counted, so a repeated block
/// added once more is marked once).
pub fn changed(old: &[Block], new: &[Block]) -> Vec<bool> {
    let mut have: HashMap<&Block, usize> = HashMap::new();
    for b in old {
        *have.entry(b).or_default() += 1;
    }
    new.iter()
        .map(|b| match have.get_mut(b) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: bool,
}

/// Inline Markdown of one block: the visible text and its runs as (byte length, style), covering the
/// text exactly. `[text](url)` keeps the text; `\*` is a literal star.
pub fn inline(src: &str) -> (String, Vec<(usize, Style)>) {
    let mut out = String::new();
    let mut runs: Vec<(usize, Style)> = Vec::new();
    let push = |out: &mut String, runs: &mut Vec<(usize, Style)>, s: &str, st: Style| {
        if s.is_empty() {
            return;
        }
        out.push_str(s);
        match runs.last_mut() {
            Some(last) if last.1 == st => last.0 += s.len(),
            _ => runs.push((s.len(), st)),
        }
    };
    let mut st = Style::default();
    let mut rest = src;
    while let Some(c) = rest.chars().next() {
        let prev_word = out.chars().last().is_some_and(|p| p.is_alphanumeric());
        if c == '\\' && rest.len() > 1 {
            let next = rest[1..].chars().next().unwrap_or(' ');
            if next.is_ascii_punctuation() {
                push(&mut out, &mut runs, &rest[1..1 + next.len_utf8()], st);
                rest = &rest[1 + next.len_utf8()..];
                continue;
            }
        }
        if c == '`' {
            if let Some(z) = rest[1..].find('`').filter(|z| *z > 0) {
                push(&mut out, &mut runs, &rest[1..1 + z], Style { code: true, ..st });
                rest = &rest[2 + z..];
                continue;
            }
        }
        if c == '[' {
            if let Some(close) = rest.find("](") {
                if let Some(end) = rest[close + 2..].find(')') {
                    if close > 1 && !rest[1..close].contains('[') {
                        push(&mut out, &mut runs, &rest[1..close], Style { link: true, ..st });
                        rest = &rest[close + 2 + end + 1..];
                        continue;
                    }
                }
            }
        }
        // Paired markers: they open only when their closing pair follows, and close what is open.
        let pairs: [(&str, fn(&mut Style) -> &mut bool); 5] = [
            ("**", |s| &mut s.bold),
            ("__", |s| &mut s.bold),
            ("~~", |s| &mut s.strike),
            ("*", |s| &mut s.italic),
            ("_", |s| &mut s.italic),
        ];
        let mut took = false;
        for (tok, flag) in pairs {
            if !rest.starts_with(tok) {
                continue;
            }
            let after = &rest[tok.len()..];
            let on = *flag(&mut st);
            let underscore = tok.starts_with('_');
            if on {
                // `_` closes only at a word's end (snake_case stays as written).
                if underscore && after.chars().next().is_some_and(|n| n.is_alphanumeric()) {
                    break;
                }
                *flag(&mut st) = false;
                rest = after;
                took = true;
            } else if !after.starts_with(' ') && !after.is_empty() && after.contains(tok) && !(underscore && prev_word) {
                *flag(&mut st) = true;
                rest = after;
                took = true;
            }
            break;
        }
        if took {
            continue;
        }
        push(&mut out, &mut runs, &rest[..c.len_utf8()], st);
        rest = &rest[c.len_utf8()..];
    }
    (out, runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_of_a_report() {
        let doc = "# Title\n\nFirst line\nsame paragraph.\n\n## Steps\n- [ ] book\n- [x] pack\n  the bag\n1. one\n2) two\n  - nested\n\n> a quote\n> goes on\n\n```rust\nfn main() {}\n```\n\n| Name | Cost |\n|:-----|-----:|\n| a \\| b | 3 |\n| c |\n\n---\nSub\n===\n";
        let b = parse(doc);
        assert_eq!(b[0], Block::Heading(1, "Title".into()));
        assert_eq!(b[1], Block::Para("First line same paragraph.".into()));
        assert_eq!(b[2], Block::Heading(2, "Steps".into()));
        assert_eq!(b[3], Block::Item { depth: 0, marker: Marker::Task(false), text: "book".into() });
        assert_eq!(b[4], Block::Item { depth: 0, marker: Marker::Task(true), text: "pack the bag".into() });
        assert_eq!(b[5], Block::Item { depth: 0, marker: Marker::Number("1.".into()), text: "one".into() });
        assert_eq!(b[6], Block::Item { depth: 0, marker: Marker::Number("2.".into()), text: "two".into() });
        assert_eq!(b[7], Block::Item { depth: 1, marker: Marker::Bullet, text: "nested".into() });
        assert_eq!(b[8], Block::Quote("a quote goes on".into()));
        assert_eq!(b[9], Block::Code { lang: "rust".into(), lines: vec!["fn main() {}".into()] });
        assert_eq!(
            b[10],
            Block::Table {
                head: vec!["Name".into(), "Cost".into()],
                align: vec![Align::Left, Align::Right],
                rows: vec![vec!["a | b".into(), "3".into()], vec!["c".into(), String::new()]],
            }
        );
        assert_eq!(b[11], Block::Rule);
        assert_eq!(b[12], Block::Heading(1, "Sub".into()));
        assert_eq!(b.len(), 13);
    }

    #[test]
    fn unclosed_code_and_lone_bars_stay_readable() {
        let b = parse("```\nlet x = 1;");
        assert_eq!(b, vec![Block::Code { lang: String::new(), lines: vec!["let x = 1;".into()] }]);
        assert_eq!(parse("a | b without a table"), vec![Block::Para("a | b without a table".into())]);
        assert_eq!(parse("#hashtag"), vec![Block::Para("#hashtag".into())]);
    }

    #[test]
    fn inline_spans() {
        let (t, runs) = inline("a **bold** and *it* `x` ~~gone~~ [link](https://x) snake_case_name \\*star\\*");
        assert_eq!(t, "a bold and it x gone link snake_case_name *star*");
        let at = |s: &str| {
            let start = t.find(s).unwrap();
            let mut pos = 0;
            runs.iter().find(|(len, _)| {
                pos += len;
                pos > start
            }).unwrap().1
        };
        assert!(at("bold").bold && !at("a ").bold);
        assert!(at("it").italic);
        assert!(at("x ").code);
        assert!(at("gone").strike);
        assert!(at("link").link);
        assert_eq!(at("snake_case_name"), Style::default());
        assert_eq!(runs.iter().map(|r| r.0).sum::<usize>(), t.len());
        // A lone marker stays as written.
        assert_eq!(inline("2 * 3 = 6").0, "2 * 3 = 6");
        assert_eq!(inline("**open").0, "**open");
        assert_eq!(inline("İzmir **ş** ü").0, "İzmir ş ü");
    }

    #[test]
    fn a_new_version_marks_only_what_it_brought() {
        let old = parse("# Plan\n\n- a\n- b\n");
        let new = parse("# Plan\n\n- a\n- b2\n- a\n");
        assert_eq!(changed(&old, &new), vec![false, false, true, true]);
        assert_eq!(changed(&new, &new), vec![false; 4]);
    }
}
