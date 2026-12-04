//! Workspace logos: what a workspace's `icon` may name and the custom SVG a user or the agent supplies.
//!
//! A definition's `icon` is one of:
//! - `dot`: the built-in solid round dot (the dotOS mark; Home's default), drawn by the shell;
//! - a Lucide icon name from the OS icon set (`house`, `code`, ...; `LOGOS` is the curated pick list);
//! - `custom`: the SVG at `~/.local/share/os/workspaces/logos/<name>.svg`.
//!
//! A custom SVG never reaches a renderer as it was supplied: `sanitize` parses it with a small strict
//! reader and writes a new document from an allowlist of shape elements and presentation attributes.
//! No scripts, styles, links, images, `url(...)` references, entities or event handlers survive; the
//! input and the element count are capped. The shell draws the result as a mask in the tab's ink, so
//! colours in the file never show.
use std::path::{Path, PathBuf};

/// The built-in round dot.
pub const DOT: &str = "dot";
/// The workspace's own SVG (`logo_path`).
pub const CUSTOM: &str = "custom";

/// The logos the menu and setup offer: the dot, then Lucide names of the OS icon set.
pub const LOGOS: &[&str] = &[
    DOT, "house", "briefcase", "code", "terminal", "palette", "music", "gamepad-2", "scroll-text", "file-text", "sparkles", "crosshair", "image", "film", "star",
    "mail", "calendar",
];

/// Largest SVG accepted, in bytes.
pub const MAX_BYTES: usize = 16 * 1024;
const MAX_ELEMENTS: usize = 512;
const MAX_DEPTH: usize = 16;
const MAX_VALUE: usize = 8 * 1024;

/// Shapes kept.
const ELEMENTS: &[&str] = &["svg", "g", "path", "circle", "ellipse", "rect", "line", "polyline", "polygon"];
/// Elements dropped with everything inside them (text only, nothing drawn).
const DROPPED: &[&str] = &["title", "desc", "metadata"];
/// Presentation attributes kept (`viewBox` only on the root).
const ATTRS: &[&str] = &[
    "d", "cx", "cy", "r", "rx", "ry", "x", "y", "x1", "y1", "x2", "y2", "width", "height", "points", "fill", "stroke", "stroke-width", "stroke-linecap",
    "stroke-linejoin", "stroke-miterlimit", "fill-rule", "clip-rule", "opacity", "fill-opacity", "stroke-opacity", "transform",
];

/// Where custom logos live (`OS_WS_LOGOS_DIR` overrides it for tests).
pub fn logos_dir() -> PathBuf {
    std::env::var_os("OS_WS_LOGOS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| super::home().join(".local/share/os/workspaces/logos"))
}

/// The custom logo file of workspace `name` in `dir`.
pub fn logo_path_in(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.svg"))
}

pub fn logo_path(name: &str) -> PathBuf {
    logo_path_in(&logos_dir(), name)
}

/// The custom logo of `name`, sanitised again on the way in (a file edited by hand is no exception).
pub fn read_logo_in(dir: &Path, name: &str) -> Option<String> {
    if !super::name_ok(name) {
        return None;
    }
    let path = logo_path_in(dir, name);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() as usize > MAX_BYTES {
        return None;
    }
    sanitize(&std::fs::read_to_string(path).ok()?).ok()
}

pub fn read_logo(name: &str) -> Option<String> {
    read_logo_in(&logos_dir(), name)
}

/// Sanitises `text` and writes it as `name`'s logo in `dir` (0600, atomic). The sanitised text.
pub fn write_logo_in(dir: &Path, name: &str, text: &str) -> Result<String, String> {
    if !super::name_ok(name) {
        return Err("invalid workspace name".into());
    }
    let clean = sanitize(text)?;
    super::write_atomic(&logo_path_in(dir, name), clean.as_bytes()).map_err(|e| e.to_string())?;
    Ok(clean)
}

/// Removes `name`'s logo in `dir` (true when there was one).
pub fn remove_logo_in(dir: &Path, name: &str) -> bool {
    super::name_ok(name) && std::fs::remove_file(logo_path_in(dir, name)).is_ok()
}

/// Whether `icon` is a word a definition may hold (the rule os-ws checks).
pub fn icon_word_ok(icon: &str) -> bool {
    !icon.is_empty() && icon.len() <= 24 && icon.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.')
}

/// An attribute value that cannot name anything outside the drawing: numbers, words, colours, path data
/// and transform lists only.
fn value_ok(v: &str) -> bool {
    v.len() <= MAX_VALUE
        && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '\t' | '\n' | '\r' | '.' | ',' | '-' | '+' | '#' | '%' | '(' | ')'))
        && !v.to_ascii_lowercase().contains("url")
}

/// Four numbers, the last two positive.
fn view_box_ok(v: &str) -> bool {
    let n: Vec<f64> = v.split([' ', ',']).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
    n.len() == 4 && n.iter().all(|x| x.is_finite()) && n[2] > 0.0 && n[3] > 0.0 && v.split([' ', ',']).filter(|s| !s.is_empty()).count() == 4
}

fn number(v: &str) -> Option<f64> {
    v.trim().trim_end_matches("px").parse::<f64>().ok().filter(|x| x.is_finite() && *x > 0.0)
}

struct Reader<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.rest().chars().next().filter(|c| c.is_whitespace()) {
            self.i += c.len_utf8();
        }
    }

    fn name(&mut self) -> Result<&'a str, String> {
        let start = self.i;
        while let Some(c) = self.rest().chars().next().filter(|c| name_char(*c)) {
            self.i += c.len_utf8();
        }
        if self.i == start {
            return Err("malformed SVG: a name was expected".into());
        }
        Ok(&self.s[start..self.i])
    }

    /// Skips past `end`.
    fn past(&mut self, end: &str) -> Result<(), String> {
        let at = self.rest().find(end).ok_or("malformed SVG: unclosed markup")?;
        self.i += at + end.len();
        Ok(())
    }
}

/// One start tag: its name, attributes and whether it closes itself.
struct Tag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, &'a str)>,
    empty: bool,
}

fn tag<'a>(r: &mut Reader<'a>) -> Result<Tag<'a>, String> {
    let name = r.name()?;
    let mut attrs = Vec::new();
    loop {
        r.skip_ws();
        let rest = r.rest();
        if rest.starts_with("/>") {
            r.i += 2;
            return Ok(Tag { name, attrs, empty: true });
        }
        if rest.starts_with('>') {
            r.i += 1;
            return Ok(Tag { name, attrs, empty: false });
        }
        let key = r.name()?;
        r.skip_ws();
        if !r.rest().starts_with('=') {
            return Err(format!("malformed SVG: attribute {key} has no value"));
        }
        r.i += 1;
        r.skip_ws();
        let q = r.rest().chars().next().filter(|c| *c == '"' || *c == '\'').ok_or("malformed SVG: attribute values must be quoted")?;
        r.i += 1;
        let end = r.rest().find(q).ok_or("malformed SVG: unclosed attribute value")?;
        let v = &r.s[r.i..r.i + end];
        r.i += end + 1;
        attrs.push((key, v));
    }
}

/// Reads `text` and writes a clean SVG from the allowlist, or says why it was refused.
pub fn sanitize(text: &str) -> Result<String, String> {
    if text.len() > MAX_BYTES {
        return Err(format!("the SVG is larger than {} KB", MAX_BYTES / 1024));
    }
    let text = text.trim_start_matches('\u{feff}');
    let mut r = Reader { s: text, i: 0 };
    let mut out = String::new();
    // Open kept elements (None: a dropped subtree, by its name).
    let mut stack: Vec<(&str, bool)> = Vec::new();
    let mut drop_depth = 0usize;
    let mut count = 0usize;
    let mut root_done = false;
    while r.i < text.len() {
        let rest = r.rest();
        if !rest.starts_with('<') {
            // Text is never drawn: skipped (outside the root only whitespace may stand).
            let end = rest.find('<').unwrap_or(rest.len());
            if (stack.is_empty()) && !rest[..end].trim().is_empty() {
                return Err("malformed SVG: text outside the <svg> element".into());
            }
            r.i += end;
            continue;
        }
        if rest.starts_with("<?") {
            if r.i != 0 || !rest.starts_with("<?xml") {
                return Err("processing instructions are not allowed".into());
            }
            r.past("?>")?;
            continue;
        }
        if rest.starts_with("<!--") {
            r.past("-->")?;
            continue;
        }
        if rest.starts_with("<!") {
            return Err("DOCTYPE, entities and CDATA are not allowed".into());
        }
        if rest.starts_with("</") {
            r.i += 2;
            let name = r.name()?;
            r.skip_ws();
            if !r.rest().starts_with('>') {
                return Err("malformed SVG: bad closing tag".into());
            }
            r.i += 1;
            let Some((open, kept)) = stack.pop() else { return Err("malformed SVG: unexpected closing tag".into()) };
            if open != name {
                return Err(format!("malformed SVG: </{name}> closes <{open}>"));
            }
            if kept {
                out.push_str(&format!("</{}>", name.to_ascii_lowercase()));
            } else {
                drop_depth -= 1;
            }
            if stack.is_empty() {
                root_done = true;
            }
            continue;
        }
        r.i += 1;
        let t = tag(&mut r)?;
        count += 1;
        if count > MAX_ELEMENTS {
            return Err(format!("the SVG has more than {MAX_ELEMENTS} elements"));
        }
        if stack.len() >= MAX_DEPTH {
            return Err(format!("the SVG nests deeper than {MAX_DEPTH} levels"));
        }
        if root_done {
            return Err("malformed SVG: more than one root element".into());
        }
        let local = t.name.to_ascii_lowercase();
        if stack.is_empty() && local != "svg" {
            return Err("the root element must be <svg>".into());
        }
        let keep = drop_depth == 0 && ELEMENTS.contains(&local.as_str());
        if drop_depth == 0 && !keep {
            if !DROPPED.contains(&local.as_str()) {
                return Err(format!("<{}> is not allowed; use path, circle, ellipse, rect, line, polyline, polygon and g", t.name));
            }
        }
        if keep {
            let mut attrs: Vec<String> = Vec::new();
            let root = stack.is_empty();
            let (mut vb, mut w, mut h) = (None, None, None);
            for (k, v) in &t.attrs {
                let lk = k.to_ascii_lowercase();
                if lk.starts_with("on") {
                    return Err(format!("event attribute {k} is not allowed"));
                }
                if lk == "style" {
                    return Err("style is not allowed; use presentation attributes such as fill and stroke".into());
                }
                if lk.contains("href") {
                    return Err("links (href) are not allowed".into());
                }
                if root && *k == "viewBox" {
                    if !view_box_ok(v) {
                        return Err("viewBox must be four numbers with a positive width and height".into());
                    }
                    vb = Some(v.to_string());
                    continue;
                }
                if root && (*k == "width" || *k == "height") {
                    if *k == "width" {
                        w = number(v);
                    } else {
                        h = number(v);
                    }
                    continue;
                }
                if !ATTRS.contains(k) {
                    continue;
                }
                if !value_ok(v) {
                    return Err(format!("the value of {k} is not allowed (no url(), quotes, ';' or ':')"));
                }
                attrs.push(format!(" {k}=\"{}\"", v.split_whitespace().collect::<Vec<_>>().join(" ")));
            }
            if root {
                let vb = match (vb, w, h) {
                    (Some(vb), _, _) => vb,
                    (None, Some(w), Some(h)) => format!("0 0 {w} {h}"),
                    _ => return Err("the <svg> needs a viewBox (or a width and a height)".into()),
                };
                out.push_str(&format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{}\"", vb.split_whitespace().collect::<Vec<_>>().join(" ")));
            } else {
                out.push_str(&format!("<{local}"));
            }
            for a in attrs {
                out.push_str(&a);
            }
            out.push_str(if t.empty { "/>" } else { ">" });
        } else if !t.empty {
            drop_depth += 1;
        }
        if t.empty {
            if stack.is_empty() {
                root_done = true;
            }
        } else {
            stack.push((t.name, keep));
        }
    }
    if !stack.is_empty() {
        return Err("malformed SVG: unclosed elements".into());
    }
    if !root_done {
        return Err("no <svg> element".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"<?xml version="1.0"?>
<!-- a leaf -->
<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" id="x">
  <title>Leaf</title>
  <g transform="rotate(45 12 12)">
    <path d="M12 2 C 6 8, 6 16, 12 22 Z" data-x="1"/>
    <circle cx="12" cy="12" r="3" fill="currentColor"></circle>
  </g>
</svg>"#;

    #[test]
    fn a_clean_svg_is_rebuilt_from_the_allowlist() {
        let s = sanitize(GOOD).unwrap();
        assert!(s.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\""), "{s}");
        assert!(s.contains("<path d=\"M12 2 C 6 8, 6 16, 12 22 Z\"/>"), "{s}");
        assert!(s.contains("<circle cx=\"12\" cy=\"12\" r=\"3\" fill=\"currentColor\"></circle>"), "{s}");
        assert!(s.contains("transform=\"rotate(45 12 12)\""));
        for gone in ["Leaf", "title", "id=", "data-x", "<?xml", "<!--", "width=\"24\""] {
            assert!(!s.contains(gone), "{gone} in {s}");
        }
        // Sanitising its own output changes nothing.
        assert_eq!(sanitize(&s).unwrap(), s);
    }

    #[test]
    fn scripts_links_styles_and_entities_are_refused() {
        let wrap = |inner: &str| format!("<svg viewBox=\"0 0 24 24\">{inner}</svg>");
        for bad in [
            wrap("<script>alert(1)</script>"),
            wrap("<foreignObject><div/></foreignObject>"),
            wrap("<image href=\"https://example.com/a.png\"/>"),
            wrap("<use xlink:href=\"#a\"/>"),
            wrap("<path d=\"M0 0\" onclick=\"x()\"/>"),
            wrap("<path d=\"M0 0\" style=\"fill:red\"/>"),
            wrap("<path d=\"M0 0\" fill=\"url(#g)\"/>"),
            wrap("<path d=\"M0 0\" fill=\"URL(https://evil.example/x)\"/>"),
            wrap("<path d=\"M0 0\" fill=\"javascript:x\"/>"),
            wrap("<path d=\"M0 0\" fill=\"&amp;\"/>"),
            wrap("<style>path{fill:red}</style>"),
            wrap("<a href=\"https://example.com\"><path d=\"M0 0\"/></a>"),
            "<!DOCTYPE svg [<!ENTITY x \"y\">]><svg viewBox=\"0 0 1 1\"/>".to_string(),
            wrap("<![CDATA[x]]>"),
            "<svg viewBox=\"0 0 1 1\"><?php x ?></svg>".to_string(),
            "<html><svg viewBox=\"0 0 1 1\"/></html>".to_string(),
            "<svg viewBox=\"0 0 1 1\"><path d=\"M0 0\"></svg>".to_string(),
            "<svg viewBox=\"0 0 1 1\"/><svg viewBox=\"0 0 1 1\"/>".to_string(),
            "<svg><path d=\"M0 0\"/></svg>".to_string(),
            "<svg viewBox=\"0 0 0 1\"/>".to_string(),
            "hello".to_string(),
            String::new(),
        ] {
            assert!(sanitize(&bad).is_err(), "accepted: {bad}");
        }
    }

    #[test]
    fn size_count_and_depth_are_capped() {
        let big = format!("<svg viewBox=\"0 0 1 1\">{}</svg>", "<!-- padding -->".repeat(MAX_BYTES / 10));
        assert!(sanitize(&big).unwrap_err().contains("larger"));
        let many = format!("<svg viewBox=\"0 0 1 1\">{}</svg>", "<g/>".repeat(MAX_ELEMENTS));
        assert!(sanitize(&many).unwrap_err().contains("elements"));
        let deep = format!("<svg viewBox=\"0 0 1 1\">{}{}</svg>", "<g>".repeat(MAX_DEPTH), "</g>".repeat(MAX_DEPTH));
        assert!(sanitize(&deep).unwrap_err().contains("deeper"));
        // Width and height stand in for a missing viewBox.
        assert!(sanitize("<svg width=\"32px\" height=\"16\"><rect width=\"4\" height=\"4\"/></svg>").unwrap().contains("viewBox=\"0 0 32 16\""));
    }

    #[test]
    fn logo_files_are_written_clean_and_read_back() {
        let dir = std::env::temp_dir().join(format!("os-wsfiles-logos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let clean = write_logo_in(&dir, "home", GOOD).unwrap();
        assert_eq!(read_logo_in(&dir, "home").as_deref(), Some(clean.as_str()));
        assert!(write_logo_in(&dir, "home", "<svg viewBox=\"0 0 1 1\"><script/></svg>").is_err());
        assert_eq!(read_logo_in(&dir, "home").as_deref(), Some(clean.as_str()), "a refused logo leaves the old one");
        assert!(write_logo_in(&dir, "../x", GOOD).is_err());
        // A file changed by hand is sanitised again on the way in.
        std::fs::write(logo_path_in(&dir, "evil"), "<svg viewBox=\"0 0 1 1\"><script/></svg>").unwrap();
        assert_eq!(read_logo_in(&dir, "evil"), None);
        assert!(remove_logo_in(&dir, "home") && read_logo_in(&dir, "home").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_curated_logos_are_icon_words() {
        assert_eq!(LOGOS[0], DOT);
        assert!(LOGOS.iter().all(|l| icon_word_ok(l)) && !LOGOS.contains(&CUSTOM));
        let mut l = LOGOS.to_vec();
        l.sort();
        l.dedup();
        assert_eq!(l.len(), LOGOS.len());
    }
}
