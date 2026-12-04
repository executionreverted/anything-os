//! Identifier-like entities: OTP, card, IBAN, phone, tracking, flight.

use crate::{next_char, prev_char, Entity, Kind, Value};

pub fn detect(text: &str, out: &mut Vec<Entity>) {
    otp(text, out);
    card(text, out);
    iban(text, out);
    phone(text, out);
    tracking(text, out);
    flight(text, out);
}

/// True when the digit run at `s..e` is really part of a larger number/date/amount.
fn joined(text: &str, s: usize, e: usize) -> bool {
    let mut before = text[..s].chars().rev();
    let b = match before.next() {
        Some('+' | '$' | '€' | '₺' | '£') => true,
        Some('.' | ',' | '-' | ':' | '/') => before.next().is_some_and(|c| c.is_ascii_digit()),
        _ => false,
    };
    let mut after = text[e..].chars();
    let a = match after.next() {
        Some('%' | '$' | '€' | '₺' | '£') => true,
        Some('.' | ',' | '-' | ':' | '/') => after.next().is_some_and(|c| c.is_ascii_digit()),
        _ => false,
    };
    b || a
}

fn otp(text: &str, out: &mut Vec<Entity>) {
    let nums: Vec<(usize, usize)> = re!(r"\b\d{3}[ -]\d{3}\b|\b\d{4,8}\b")
        .find_iter(text)
        .filter(|m| !joined(text, m.start(), m.end()))
        .map(|m| (m.start(), m.end()))
        .collect();
    if nums.is_empty() {
        return;
    }
    let kw = re!(r"(?i)\b(?:otp|codes?|kod\p{L}*|do[ğg]rulama|verification|passcode|pin|[şs]ifre\p{L}*|password)\b");
    for k in kw.find_iter(text) {
        let after = nums.iter().find(|(s, _)| *s >= k.end() && *s - k.end() <= 30);
        let pick = after.or_else(|| nums.iter().rev().find(|(_, e)| *e <= k.start() && k.start() - *e <= 30));
        if let Some(&(s, e)) = pick {
            let digits: String = text[s..e].chars().filter(|c| c.is_ascii_digit()).collect();
            out.push(Entity::new(Kind::Otp, text, s, e, Value::Text(digits)));
        }
    }
}

fn luhn(digits: &str) -> bool {
    let mut sum = 0;
    for (i, c) in digits.chars().rev().enumerate() {
        let mut d = c.to_digit(10).unwrap_or(0);
        if i % 2 == 1 {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        sum += d;
    }
    sum % 10 == 0
}

fn card(text: &str, out: &mut Vec<Entity>) {
    for m in re!(r"\b\d(?:[ -]?\d){12,18}\b").find_iter(text) {
        let digits: String = m.as_str().chars().filter(|c| c.is_ascii_digit()).collect();
        if !(13..=19).contains(&digits.len()) || !luhn(&digits) || digits.chars().all(|c| c == digits.as_bytes()[0] as char) {
            continue;
        }
        // Mask everything except the last four digits.
        let total = digits.len();
        let mut seen = 0;
        let masked: String = m
            .as_str()
            .chars()
            .map(|c| {
                if c.is_ascii_digit() {
                    seen += 1;
                    if seen > total - 4 { c } else { '*' }
                } else {
                    c
                }
            })
            .collect();
        out.push(Entity {
            kind: Kind::Card,
            span: m.start()..m.end(),
            text: masked,
            value: Value::Masked,
            sensitive: true,
            guess: false,
        });
    }
}

fn iban_len(cc: &str) -> Option<usize> {
    Some(match cc {
        "TR" => 26, "DE" => 22, "GB" => 22, "FR" => 27, "IT" => 27, "ES" => 24, "NL" => 18, "CH" => 21,
        "BE" => 16, "AT" => 20, "PL" => 28, "PT" => 25, "SE" => 24, "NO" => 15, "DK" => 18, "FI" => 18,
        "IE" => 22, "GR" => 27, "SA" => 24, "AE" => 23,
        _ => return None,
    })
}

fn iban_valid(s: &str) -> bool {
    if s.len() < 15 || s.len() > 34 || iban_len(&s[..2]).is_some_and(|l| l != s.len()) {
        return false;
    }
    let mut rem: u32 = 0;
    for c in s[4..].chars().chain(s[..4].chars()) {
        let Some(v) = c.to_digit(36) else { return false };
        rem = if v >= 10 { (rem * 100 + v) % 97 } else { (rem * 10 + v) % 97 };
    }
    rem == 1
}

fn iban(text: &str, out: &mut Vec<Entity>) {
    let bytes = text.as_bytes();
    for m in re!(r"\b[A-Za-z]{2}\d{2}[ ]?[A-Za-z0-9]{4}").find_iter(text) {
        // Scan alphanumerics (single spaces allowed), then take the longest valid prefix.
        let mut chars = String::new();
        let mut ends = Vec::new();
        let mut i = m.start();
        while i < bytes.len() && chars.len() < 34 {
            let b = bytes[i];
            if b.is_ascii_alphanumeric() {
                chars.push(b.to_ascii_uppercase() as char);
                i += 1;
                ends.push(i);
            } else if b == b' ' && bytes.get(i + 1).is_some_and(|n| n.is_ascii_alphanumeric()) {
                i += 1;
            } else {
                break;
            }
        }
        for n in (15..=chars.len()).rev() {
            let end = ends[n - 1];
            if bytes.get(end).is_some_and(|b| b.is_ascii_alphanumeric()) {
                continue;
            }
            if iban_valid(&chars[..n]) {
                out.push(Entity::new(Kind::Iban, text, m.start(), end, Value::Text(chars[..n].to_string())));
                break;
            }
        }
    }
}

/// Normalize a phone candidate to E.164, or None when it does not look like a phone number.
fn normalize_phone(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    let n = digits.len();
    if raw.starts_with('+') {
        return (8..=15).contains(&n).then(|| format!("+{digits}"));
    }
    if let Some(rest) = digits.strip_prefix("00") {
        return (8..=15).contains(&rest.len()).then(|| format!("+{rest}"));
    }
    match (n, digits.as_bytes()[0]) {
        (11, b'0') => Some(format!("+90{}", &digits[1..])),
        (10, b'5') => Some(format!("+90{digits}")),
        (12, b'9') if digits.starts_with("905") => Some(format!("+{digits}")),
        _ => None,
    }
}

fn phone(text: &str, out: &mut Vec<Entity>) {
    for m in re!(r"[+(]?\d(?:[ .\-()]{0,2}\d){7,17}").find_iter(text) {
        if prev_char(text, m.start()).is_some_and(|c| c.is_alphanumeric() || c == '.') {
            continue;
        }
        let mut end = m.end();
        // On failure, drop trailing separator-delimited groups and retry.
        loop {
            let cand = &text[m.start()..end];
            if let Some(v) = normalize_phone(cand) {
                if !next_char(text, end).is_some_and(|c| c.is_alphanumeric()) {
                    out.push(Entity::new(Kind::Phone, text, m.start(), end, Value::Text(v)));
                }
                break;
            }
            match cand.rfind(|c: char| !c.is_ascii_digit()) {
                Some(p) if p > 0 && cand[..p].chars().filter(char::is_ascii_digit).count() >= 10 => end = m.start() + p,
                _ => break,
            }
        }
    }
}

fn carrier_near(text: &str, s: usize, e: usize) -> Option<&'static str> {
    let mut a = s.saturating_sub(60);
    while !text.is_char_boundary(a) {
        a -= 1;
    }
    let mut b = (e + 30).min(text.len());
    while !text.is_char_boundary(b) {
        b += 1;
    }
    let w = text[a..b].to_lowercase();
    let generic = ["tracking", "takip", "kargo", "cargo", "shipment", "shipping", "parcel", "gönderi", "gonderi", "paket"];
    let named = [
        ("yurtiçi", "yurtici"), ("yurtici", "yurtici"), ("aras", "aras"), ("mng", "mng"), ("ptt", "ptt"),
        ("sürat", "surat"), ("surat", "surat"), ("hepsijet", "hepsijet"), ("ups", "ups"), ("fedex", "fedex"), ("dhl", "dhl"),
    ];
    for (k, c) in named {
        if w.contains(k) {
            return Some(c);
        }
    }
    generic.iter().any(|k| w.contains(k)).then_some("unknown")
}

fn tracking(text: &str, out: &mut Vec<Entity>) {
    let mut push = |m: regex::Match, carrier: &str, guess: bool| {
        let mut e = Entity::new(
            Kind::Tracking,
            text,
            m.start(),
            m.end(),
            Value::Tracking { carrier: carrier.to_string(), number: m.as_str().to_string() },
        );
        e.guess = guess;
        out.push(e);
    };
    for m in re!(r"\b1Z[0-9A-Z]{16}\b").find_iter(text) {
        push(m, "ups", false);
    }
    for m in re!(r"\bTBA\d{12}\b").find_iter(text) {
        push(m, "amazon", false);
    }
    // S10 postal format (e.g. RB123456789TR).
    for m in re!(r"\b[A-Z]{2}\d{9}[A-Z]{2}\b").find_iter(text) {
        let tr = m.as_str().ends_with("TR");
        push(m, if tr { "ptt" } else { "postal" }, !tr);
    }
    // Plain digit runs only count as tracking numbers next to carrier/shipping words, and are guesses.
    for m in re!(r"\b\d{10,22}\b").find_iter(text) {
        if joined(text, m.start(), m.end()) {
            continue;
        }
        if let Some(c) = carrier_near(text, m.start(), m.end()) {
            push(m, c, true);
        }
    }
}

fn flight(text: &str, out: &mut Vec<Entity>) {
    let re = re!(r"\b(?:TK|PC|AJ|XQ|BA|LH|AF|KL|EK|QR|LX|AA|UA|DL|SQ|FR|U2|W6|VY|IB|AZ|LO)(?:\d{1,4}|[ ]\d{2,4})\b");
    for m in re.find_iter(text) {
        let v: String = m.as_str().chars().filter(|c| !c.is_whitespace()).collect();
        out.push(Entity::new(Kind::Flight, text, m.start(), m.end(), Value::Text(v)));
    }
}
