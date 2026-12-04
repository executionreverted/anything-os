//! URL, email, file path, hex color, math expression.

use crate::{prev_char, Entity, Kind, Value};

pub fn detect(text: &str, out: &mut Vec<Entity>) {
    url(text, out);
    email(text, out);
    path(text, out);
    color(text, out);
    math(text, out);
}

/// Trim sentence punctuation and unbalanced closing brackets off the end of a match.
fn trim_end(s: &str) -> &str {
    let mut s = s;
    loop {
        let Some(last) = s.chars().next_back() else { return s };
        let drop = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '’' | '>' => true,
            ')' => s.matches('(').count() < s.matches(')').count(),
            ']' => s.matches('[').count() < s.matches(']').count(),
            _ => false,
        };
        if !drop {
            return s;
        }
        s = &s[..s.len() - last.len_utf8()];
    }
}

fn url(text: &str, out: &mut Vec<Entity>) {
    for m in re!(r#"(?i)\b(?:https?|ftp)://[^\s<>"'`]+|\bwww\.[^\s<>"'`]+"#).find_iter(text) {
        let t = trim_end(m.as_str());
        let lower = t.to_ascii_lowercase();
        let host_start = lower.find("://").map_or(0, |i| i + 3);
        if t.len() <= host_start + 1 || !t[host_start..].contains('.') && !lower.starts_with("http") {
            continue;
        }
        if lower.starts_with("www.") {
            if prev_char(text, m.start()).is_some_and(|c| c == '@' || c == '.' || c == '/') || t.len() < 8 {
                continue;
            }
        }
        let value = if lower.starts_with("www.") { format!("https://{t}") } else { t.to_string() };
        out.push(Entity::new(Kind::Url, text, m.start(), m.start() + t.len(), Value::Text(value)));
    }
}

fn email(text: &str, out: &mut Vec<Entity>) {
    for m in re!(r"[A-Za-z0-9._%+\-]+@[A-Za-z0-9\-]+(?:\.[A-Za-z0-9\-]+)*\.[A-Za-z]{2,}\b").find_iter(text) {
        let s = m.as_str();
        if s.starts_with('.') || s.split('@').next().is_some_and(|l| l.ends_with('.') || l.contains("..")) {
            continue;
        }
        out.push(Entity::new(Kind::Email, text, m.start(), m.end(), Value::Text(s.to_string())));
    }
}

fn path(text: &str, out: &mut Vec<Entity>) {
    const ROOTS: [&str; 17] = [
        "etc", "usr", "home", "var", "tmp", "opt", "bin", "mnt", "dev", "proc", "sys", "root", "srv", "run", "lib", "boot", "media",
    ];
    for m in re!(r"(?:~|\.{1,2})?/[\w.@+\-]+(?:/[\w.@+\-]+)*/?").find_iter(text) {
        if prev_char(text, m.start()).is_some_and(|c| !(c.is_whitespace() || matches!(c, '"' | '\'' | '(' | '[' | '=' | '>' | '`'))) {
            continue;
        }
        let t = trim_end(m.as_str());
        let comps: Vec<&str> = t.split('/').filter(|c| !c.is_empty() && *c != "." && *c != "..").collect();
        let anchored = t.starts_with('~') || t.starts_with('.');
        let ok = anchored && !comps.is_empty()
            || comps.len() >= 2
            || comps.first().is_some_and(|c| ROOTS.contains(c));
        if ok && t.len() > 1 {
            out.push(Entity::new(Kind::Path, text, m.start(), m.start() + t.len(), Value::Text(t.to_string())));
        }
    }
    for m in re!(r#"\b[A-Za-z]:[\\/][^\s\\/:*?"<>|]+(?:[\\/][^\s\\/:*?"<>|]+)*[\\/]?"#).find_iter(text) {
        let t = trim_end(m.as_str());
        out.push(Entity::new(Kind::Path, text, m.start(), m.start() + t.len(), Value::Text(t.to_string())));
    }
}

fn color(text: &str, out: &mut Vec<Entity>) {
    for m in re!(r"#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3,4})\b").find_iter(text) {
        if prev_char(text, m.start()).is_some_and(|c| c.is_alphanumeric()) {
            continue;
        }
        let h = &m.as_str()[1..];
        // "#123" / "#1234" are far more likely issue numbers than colors.
        if h.len() <= 4 && h.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let full: String = if h.len() <= 4 { h.chars().flat_map(|c| [c, c]).collect() } else { h.to_string() };
        out.push(Entity::new(Kind::Color, text, m.start(), m.end(), Value::Text(format!("#{}", full.to_lowercase()))));
    }
}

/// Recursive-descent evaluator: + - * / ^ and parentheses, unary minus.
struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|b| *b == b' ' || *b == b'\t') {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        loop {
            if self.eat(b'+') {
                v += self.term()?;
            } else if self.eat(b'-') {
                v -= self.term()?;
            } else {
                return Some(v);
            }
        }
    }
    fn term(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        loop {
            if self.eat(b'*') {
                v *= self.power()?;
            } else if self.eat(b'/') {
                let d = self.power()?;
                if d == 0.0 {
                    return None;
                }
                v /= d;
            } else {
                return Some(v);
            }
        }
    }
    fn power(&mut self) -> Option<f64> {
        let b = self.unary()?;
        if self.eat(b'^') {
            let e = self.power()?;
            return Some(b.powf(e)).filter(|v| v.is_finite());
        }
        Some(b)
    }
    fn unary(&mut self) -> Option<f64> {
        if self.eat(b'-') {
            return self.unary().map(|v| -v);
        }
        self.primary()
    }
    fn primary(&mut self) -> Option<f64> {
        if self.eat(b'(') {
            let v = self.expr()?;
            return self.eat(b')').then_some(v);
        }
        self.ws();
        let st = self.i;
        while self.s.get(self.i).is_some_and(|b| b.is_ascii_digit() || *b == b'.') {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[st..self.i]).ok()?.parse().ok()
    }
}

fn eval(expr: &str) -> Option<f64> {
    let norm = expr.replace('×', "*").replace('÷', "/");
    let mut p = Parser { s: norm.as_bytes(), i: 0 };
    let v = p.expr()?;
    p.ws();
    (p.i == norm.len() && v.is_finite()).then_some(v)
}

fn math(text: &str, out: &mut Vec<Entity>) {
    let re = re!(r"(?:\([ \t]*)*\d+(?:\.\d+)?[ \t]*(?:\)[ \t]*)*(?:[-+*/×÷^][ \t]*(?:\([ \t]*)*\d+(?:\.\d+)?[ \t]*(?:\)[ \t]*)*)+");
    for m in re.find_iter(text) {
        let t = m.as_str().trim_end();
        let end = m.start() + t.len();
        if prev_char(text, m.start()).is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | ',' | '_' | '$' | '€' | '₺' | '£' | ':' | '@' | '/' | '-' | '+')) {
            continue;
        }
        let rest = &text[end..];
        let mut after = rest.chars();
        if let Some(c) = after.next() {
            let bad = c.is_alphanumeric()
                || c == '%'
                || (matches!(c, '.' | ',' | ':' | '-' | '/') && after.next().is_some_and(|d| d.is_ascii_digit()));
            if bad {
                continue;
            }
        }
        let strong = t.contains(['+', '*', '×', '÷', '^']) || t.contains(" - ") || t.contains('/');
        // "24/7"-style single slash without spaces is not arithmetic.
        let lone_slash = t.matches('/').count() == 1 && !t.contains([' ', '+', '*', '×', '÷', '^', '-', '(']);
        if !strong || lone_slash {
            continue;
        }
        if let Some(v) = eval(t) {
            out.push(Entity::new(Kind::Math, text, m.start(), end, Value::Number(v)));
        }
    }
}
