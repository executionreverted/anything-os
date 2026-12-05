//! Reading a note: its links, tags and title, and ticking a task in place. Code (fenced blocks and
//! `inline code`) never holds links or tags.

/// The lines of a note outside fenced code, with their 0-based numbers; inline code blanked out.
fn prose(text: &str) -> impl Iterator<Item = (usize, String)> + '_ {
    let mut fence: Option<&'static str> = None;
    text.lines().enumerate().filter_map(move |(i, line)| {
        let t = line.trim_start();
        for f in ["```", "~~~"] {
            if t.starts_with(f) {
                fence = match fence {
                    Some(open) if open == f => None,
                    None => Some(f),
                    other => other,
                };
                return None;
            }
        }
        if fence.is_some() {
            return None;
        }
        Some((i, blank_code(line)))
    })
}

/// `inline code` replaced by spaces of the same length.
fn blank_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for c in line.chars() {
        if c == '`' {
            in_code = !in_code;
            out.push(' ');
        } else if in_code {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

/// The front matter's lines (between a first line `---` and the next `---`), if any.
fn front_matter(text: &str) -> Option<Vec<&str>> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut out = Vec::new();
    for l in lines {
        if l.trim_end() == "---" {
            return Some(out);
        }
        out.push(l);
    }
    None
}

/// The targets a note links to, in order, each once: `[[Target]]`, `[[Target|alias]]`,
/// `[[Target#Heading]]` (as `Target`), `![[embed]]`, and `[text](relative/Note.md)`. Web addresses
/// and anchors are not links to notes.
pub fn links(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |t: &str| {
        let t = t.trim();
        if !t.is_empty() && !out.iter().any(|o| o == t) {
            out.push(t.to_string());
        }
    };
    for (_, line) in prose(text) {
        let mut rest = line.as_str();
        while let Some(at) = rest.find("[[") {
            let after = &rest[at + 2..];
            let Some(end) = after.find("]]") else { break };
            let inner = &after[..end];
            if !inner.contains('[') && !inner.contains('\n') {
                let target = inner.split('|').next().unwrap_or("");
                push(target.split('#').next().unwrap_or(""));
            }
            rest = &after[end + 2..];
        }
        let mut rest = line.as_str();
        while let Some(at) = rest.find("](") {
            let after = &rest[at + 2..];
            let Some(end) = after.find(')') else { break };
            let addr = after[..end].trim();
            let addr = addr.split('#').next().unwrap_or("");
            let decoded = addr.replace("%20", " ");
            if decoded.ends_with(".md") && !decoded.contains("://") && !decoded.starts_with('/') {
                push(&decoded);
            }
            rest = &after[end + 1..];
        }
    }
    out
}

/// A tag's characters after `#`: letters, digits, `_`, `-` and `/` (nesting).
fn tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '/')
}

/// The note's tags without `#`, in order, each once: `#tag` in the text (at a line's start or after
/// a space or an opening bracket; not all digits, so `#1` is no tag; a heading's `# ` never is) and a
/// front matter `tags:` list (`tags: [a, b]`, `tags: a, b` or `- a` lines under it).
pub fn tags(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |t: &str| {
        let t = t.trim().trim_start_matches('#').trim_matches(|c: char| c == '"' || c == '\'');
        if !t.is_empty() && t.chars().any(|c| !c.is_ascii_digit() && c != '/') && t.chars().all(tag_char) && !out.iter().any(|o| o == t) {
            out.push(t.to_string());
        }
    };
    let fm = front_matter(text);
    if let Some(fm) = &fm {
        let mut in_list = false;
        for l in fm {
            if let Some(v) = l.strip_prefix("tags:").or_else(|| l.strip_prefix("tag:")) {
                let v = v.trim().trim_start_matches('[').trim_end_matches(']');
                v.split([',', ' ']).for_each(&mut push);
                in_list = v.is_empty();
            } else if in_list && l.trim_start().starts_with("- ") {
                push(&l.trim_start()[2..]);
            } else {
                in_list = false;
            }
        }
    }
    let skip = fm.map_or(0, |f| f.len() + 2);
    for (i, line) in prose(text) {
        if i < skip {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut k = 0;
        while k < chars.len() {
            let starts = chars[k] == '#' && (k == 0 || chars[k - 1].is_whitespace() || matches!(chars[k - 1], '(' | '[' | ','));
            if starts {
                let tag: String = chars[k + 1..].iter().take_while(|c| tag_char(**c)).collect();
                if !tag.is_empty() {
                    push(tag.trim_end_matches(['/', '-']));
                    k += 1 + tag.chars().count();
                    continue;
                }
            }
            k += 1;
        }
    }
    out
}

/// A note's title: its first `# ` heading, else its file name without `.md`.
pub fn title(rel: &str, text: &str) -> String {
    for (_, line) in prose(text) {
        if let Some(h) = line.trim().strip_prefix("# ") {
            let h = h.trim().trim_end_matches('#').trim();
            if !h.is_empty() {
                return h.to_string();
            }
        }
    }
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".md").unwrap_or(name).to_string()
}

/// The text with the task on `line` (0-based) ticked or unticked: the one character inside its box
/// flips (`[ ]` and `[x]`); everything else is kept byte for byte. None when that line is no task
/// (`- [ ]`, `* [ ]`, `+ [ ]` or `1. [ ]`, at any indent).
pub fn toggle_task(text: &str, line: usize) -> Option<String> {
    let mut start = 0;
    for (i, l) in text.split_inclusive('\n').enumerate() {
        if i == line {
            let at = task_box(l)?;
            let pos = start + at + 1;
            let flipped = match text.as_bytes()[pos] {
                b' ' => "x",
                b'x' | b'X' => " ",
                _ => return None,
            };
            let mut out = String::with_capacity(text.len());
            out.push_str(&text[..pos]);
            out.push_str(flipped);
            out.push_str(&text[pos + 1..]);
            return Some(out);
        }
        start += l.len();
    }
    None
}

/// Where a task line's `[` is (byte offset in the line).
fn task_box(l: &str) -> Option<usize> {
    let indent = l.len() - l.trim_start().len();
    let t = &l[indent..];
    let after_marker = if let Some(r) = ["- ", "* ", "+ "].iter().find_map(|b| t.strip_prefix(b)) {
        r
    } else {
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        let r = &t[digits..];
        if digits == 0 || !(r.starts_with(". ") || r.starts_with(") ")) {
            return None;
        }
        &r[2..]
    };
    let box_at = l.len() - after_marker.len();
    let b = after_marker.as_bytes();
    (b.len() >= 3 && b[0] == b'[' && matches!(b[1], b' ' | b'x' | b'X') && b[2] == b']' && b.get(3).map_or(true, |c| *c == b' ' || *c == b'\n' || *c == b'\r')).then_some(box_at)
}

/// The tasks of a note: (0-based line, done, text).
pub fn tasks(text: &str) -> Vec<(usize, bool, String)> {
    let mut out = Vec::new();
    for (i, line) in prose(text) {
        if let Some(at) = task_box(&line) {
            let done = matches!(line.as_bytes()[at + 1], b'x' | b'X');
            out.push((i, done, line[at + 3..].trim().to_string()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wikilinks_aliases_headings_embeds_and_md_links() {
        let t = "A [[Plan]] and [[Projects/Os|the OS]] then [[Plan#Goals]] ![[diagram.png]] [[ ]] [x](Ideas/My%20Garden.md#top) [w](https://a.example/b.md) [a](#here)\n`[[Not]]` here\n```\n[[Code]]\n```\n~~~\n[[Tilde]]\n~~~\nlast [[Tail]]";
        assert_eq!(links(t), vec!["Plan", "Projects/Os", "diagram.png", "Ideas/My Garden.md", "Tail"]);
    }

    #[test]
    fn unclosed_or_nested_brackets_are_no_links() {
        assert!(links("[[open only").is_empty());
        assert_eq!(links("[[a [b]] [[c]]"), vec!["c"]);
    }

    #[test]
    fn tags_in_text_and_front_matter() {
        let t = "---\ntitle: x\ntags: [work, \"deep-focus\"]\naliases:\n  - nope\n---\n# Heading is no tag\nSome #idea and #home/errands, (#paren) #1 #2026 a#b http://x.example/#frag\n`#code` #idea\n";
        assert_eq!(tags(t), vec!["work", "deep-focus", "idea", "home/errands", "paren"]);
        let list = "---\ntags:\n  - alpha\n  - beta\nother: 1\n---\nbody #gamma";
        assert_eq!(tags(list), vec!["alpha", "beta", "gamma"]);
        assert_eq!(tags("#çay listesi #y2026"), vec!["çay", "y2026"]);
    }

    #[test]
    fn titles() {
        assert_eq!(title("Projects/Os.md", "intro\n# The OS\n## more"), "The OS");
        assert_eq!(title("Projects/Os.md", "## Only second\n```\n# code\n```"), "Os");
    }

    #[test]
    fn toggling_flips_one_character_and_keeps_the_rest() {
        let t = "Liste\r\n- [ ] çay [önemli]\r\n  * [X] şeker\n3. [ ] üç\n- [ ]\n- [] no\n- [ ]x no\n";
        let a = toggle_task(t, 1).unwrap();
        assert_eq!(a, "Liste\r\n- [x] çay [önemli]\r\n  * [X] şeker\n3. [ ] üç\n- [ ]\n- [] no\n- [ ]x no\n");
        assert_eq!(a.len(), t.len());
        assert_eq!(toggle_task(&a, 1).unwrap(), t);
        assert_eq!(toggle_task(t, 2).unwrap(), t.replace("[X]", "[ ]"));
        assert!(toggle_task(t, 3).unwrap().contains("3. [x] üç"));
        assert!(toggle_task(t, 4).unwrap().contains("- [x]\n"));
        for no in [0, 5, 6, 99] {
            assert_eq!(toggle_task(t, no), None, "line {no}");
        }
        assert_eq!(toggle_task("- [ ] last", 0).unwrap(), "- [x] last");
    }

    #[test]
    fn tasks_are_listed_with_their_lines() {
        let t = "# Day\n- [ ] call\n- [x] ship it\n```\n- [ ] code\n```\n";
        assert_eq!(tasks(t), vec![(1, false, "call".to_string()), (2, true, "ship it".to_string())]);
    }
}
