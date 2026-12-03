//! `layout.txt` (docs/workspaces.md section 5.1): plain data lines read by the root-owned os-slots.lua
//! with string patterns. Generated here and re-parsed with the same grammar before it is installed.
//!
//!   v 1
//!   ws <id> <name> <mode> <default_slot> <slot:frac,...>
//!   app <id> <class> <slot>

use crate::defs::{name_ok, slot_ok, Allowlist, Def};

fn class_token(c: &str) -> Option<String> {
    let ok = !c.is_empty() && c.len() <= 64 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    ok.then(|| c.to_string())
}

fn frac(f: f64) -> String {
    let s = format!("{f:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() {
        "0".into()
    } else {
        s.to_string()
    }
}

pub fn generate(defs: &[Def], allow: &Allowlist) -> String {
    let mut sorted: Vec<&Def> = defs.iter().collect();
    sorted.sort_by_key(|d| d.index);
    let mut out = String::from("v 1\n");
    for d in sorted {
        let cols: Vec<String> = d.columns.iter().map(|(s, f)| format!("{s}:{}", frac(*f))).collect();
        out.push_str(&format!("ws {} {} {} {} {}\n", d.index, d.name, d.mode.as_str(), d.default_slot, cols.join(",")));
        let mut classes: Vec<String> = Vec::new();
        for a in d.eff_apps() {
            let slot = if d.has_column(&a.slot) && a.slot != "tiles" { a.slot.clone() } else { d.default_slot.clone() };
            if let Some(c) = allow.resolve(&a.app).and_then(|s| class_token(&s.class)) {
                if !classes.contains(&c) {
                    out.push_str(&format!("app {} {} {}\n", d.index, c, slot));
                    classes.push(c);
                }
            }
        }
        if !d.eff.urls.is_empty() {
            if let Some(c) = allow.apps.get("browser").and_then(|s| class_token(&s.class)) {
                if !classes.contains(&c) {
                    out.push_str(&format!("app {} {} {}\n", d.index, c, d.browser_slot));
                }
            }
        }
    }
    out
}

/// Parses with the same rules as os-slots.lua; returns the number of accepted `ws` lines and the
/// number of skipped lines.
pub fn parse(text: &str) -> (usize, usize) {
    let (mut ws, mut skipped) = (0, 0);
    let mut ids = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if n >= 200 {
            skipped += 1;
            continue;
        }
        if line.len() > 256 {
            skipped += 1;
            continue;
        }
        let f: Vec<&str> = line.split(' ').collect();
        match f.as_slice() {
            ["v", "1"] => {}
            ["ws", id, name, mode, def, cols] => {
                let ok = id.len() == 1
                    && id.as_bytes()[0].is_ascii_digit()
                    && *id != "0"
                    && name_ok(name)
                    && ["tiled", "monocle", "floating"].contains(mode)
                    && slot_ok(def)
                    && parse_columns(cols);
                if ok {
                    ws += 1;
                    ids.push(id.to_string());
                } else {
                    skipped += 1;
                }
            }
            ["app", id, class, slot] => {
                if !(ids.iter().any(|i| i == id) && class_token(class).is_some() && slot_ok(slot)) {
                    skipped += 1;
                }
            }
            _ => skipped += 1,
        }
    }
    (ws, skipped)
}

fn parse_columns(s: &str) -> bool {
    let mut sum = 0.0;
    let mut n = 0;
    for c in s.split(',') {
        let Some((slot, f)) = c.split_once(':') else { return false };
        let Ok(f) = f.parse::<f64>() else { return false };
        if !slot_ok(slot) || !(0.1..=1.0).contains(&f) || n >= 4 {
            return false;
        }
        sum += f;
        n += 1;
    }
    n > 0 && (0.99..=1.01).contains(&sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grammar() {
        let t = "v 1\nws 1 work tiled main tiles:0.3,main:0.45,side:0.25\napp 1 os-terminal side\nws 2 focus monocle main main:1\n";
        assert_eq!(parse(t), (2, 0));
        let bad = "ws 1 x tiled main a:2\nws 1 \")..x tiled main main:1\ngarbage\napp 7 c s\n";
        assert_eq!(parse(bad), (0, 4));
    }

    #[test]
    fn frac_format() {
        assert_eq!(frac(0.3), "0.3");
        assert_eq!(frac(1.0), "1");
        assert_eq!(frac(0.45), "0.45");
    }
}
