//! Amounts with currency.

use crate::{Entity, Kind, Value};

const NUM: &str = r"\d{1,3}(?:[.,]\d{3})+(?:[.,]\d{1,2})?|\d+(?:[.,]\d{1,2})?";

fn currency_code(s: &str) -> &'static str {
    let l = s.to_lowercase();
    match l.as_str() {
        "₺" | "tl" | "try" => "TRY",
        "$" | "usd" => "USD",
        "€" | "eur" => "EUR",
        "£" | "gbp" => "GBP",
        _ if l.starts_with("dolar") => "USD",
        _ if l.starts_with("euro") => "EUR",
        _ if l.starts_with("lira") => "TRY",
        _ => "",
    }
}

/// Parse "1.250,50", "1,250.50", "12.99", "1.250" (thousands) into a number.
pub(crate) fn parse_number(s: &str) -> Option<f64> {
    let (dot, comma) = (s.rfind('.'), s.rfind(','));
    let single = |sep: char, idx: usize| {
        if s.matches(sep).count() > 1 || s.len() - idx - 1 == 3 {
            (None, Some(sep)) // thousands separator
        } else {
            (Some(sep), None)
        }
    };
    let (dec, thou) = match (dot, comma) {
        (Some(d), Some(c)) => if d > c { (Some('.'), Some(',')) } else { (Some(','), Some('.')) },
        (Some(d), None) => single('.', d),
        (None, Some(c)) => single(',', c),
        (None, None) => (None, None),
    };
    let mut n = String::new();
    for ch in s.chars() {
        if Some(ch) == thou {
            continue;
        }
        n.push(if Some(ch) == dec { '.' } else { ch });
    }
    n.parse().ok()
}

pub fn detect(text: &str, out: &mut Vec<Entity>) {
    let re = re!(format!(
        r"(?:(?P<c1>[₺$€£]|\b(?:USD|EUR|TRY|GBP|TL)\b)[ \t]?(?P<n1>{NUM})|\b(?P<n2>{NUM})[ \t]?(?P<c2>[₺$€£]|(?:TL|tl|TRY|USD|usd|EUR|eur|GBP|(?i:dolar\p{{L}}*|euro\p{{L}}*|lira\p{{L}}*))\b))"
    ));
    for c in re.captures_iter(text) {
        let m = c.get(0).unwrap();
        let (n, cur) = match (c.name("n1"), c.name("c1")) {
            (Some(n), Some(cur)) => (n.as_str(), cur.as_str()),
            _ => (c.name("n2").unwrap().as_str(), c.name("c2").unwrap().as_str()),
        };
        let code = currency_code(cur);
        if let (Some(amount), false) = (parse_number(n), code.is_empty()) {
            out.push(Entity::new(Kind::Amount, text, m.start(), m.end(), Value::Amount { amount, currency: code.to_string() }));
        }
    }
}
