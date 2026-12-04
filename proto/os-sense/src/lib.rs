//! os-sense: deterministic entity detection in text (clipboard, selected text, notifications).
//!
//! `detect(text, now)` returns non-overlapping [`Entity`] values sorted by position; `suggest(&entity)`
//! maps an entity to action ids and i18n label keys. No network, no model, no UI.
//!
//! Conventions:
//! - `span` is a byte range into the input, `text` is the matched slice (masked for sensitive kinds).
//! - Dates are normalized to ISO (`2026-12-05`, `2026-12-05T15:00`, `15:00`), relative to `now`.
//! - A weekday ("on friday") means its next occurrence including today; "next friday" is strictly after today.
//!   A bare one with no modifier, time or preposition ("Agenda for Friday") is a title word, not a date.
//! - A date written without a year resolves to its next occurrence on or after today.

use chrono::NaiveDateTime;
use std::ops::Range;

/// Lazily compiled, process-wide regex. The pattern expression is evaluated once.
macro_rules! re {
    ($p:expr) => {{
        static R: ::std::sync::OnceLock<::regex::Regex> = ::std::sync::OnceLock::new();
        R.get_or_init(|| regex::Regex::new(&$p).expect("valid regex"))
    }};
}

mod dates;
mod ids;
mod misc;
mod money;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Date,
    DateTime,
    Time,
    RelativeDay,
    Otp,
    Url,
    Email,
    Phone,
    Iban,
    /// Card-like number (Luhn valid). Sensitive: value is never returned, text is masked.
    Card,
    Amount,
    Tracking,
    Flight,
    Path,
    Color,
    Math,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Normalized string: ISO date/datetime/time, OTP digits, URL, E.164 phone, IBAN, flight, color, path, email.
    Text(String),
    Amount { amount: f64, currency: String },
    /// Math expression result.
    Number(f64),
    Tracking { carrier: String, number: String },
    /// Sensitive entity: the value is deliberately withheld.
    Masked,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub kind: Kind,
    /// Byte range in the input.
    pub span: Range<usize>,
    /// Matched text; masked for sensitive kinds.
    pub text: String,
    pub value: Value,
    pub sensitive: bool,
    /// True when the detection is a heuristic guess (e.g. carrier-less tracking digits).
    pub guess: bool,
}

impl Entity {
    pub(crate) fn new(kind: Kind, text: &str, start: usize, end: usize, value: Value) -> Entity {
        Entity {
            kind,
            span: start..end,
            text: text[start..end].to_string(),
            value,
            sensitive: false,
            guess: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    pub id: &'static str,
    pub label_key: &'static str,
}

const fn act(id: &'static str, label_key: &'static str) -> Action {
    Action { id, label_key }
}

/// Detect entities in `text`; relative dates are resolved against `now`.
pub fn detect(text: &str, now: NaiveDateTime) -> Vec<Entity> {
    let mut cands = Vec::new();
    dates::detect(text, now, &mut cands);
    money::detect(text, &mut cands);
    ids::detect(text, &mut cands);
    misc::detect(text, &mut cands);
    resolve(cands)
}

fn priority(k: Kind) -> u8 {
    match k {
        Kind::Email => 95,
        Kind::Url => 90,
        Kind::Iban | Kind::Card => 85,
        Kind::DateTime => 82,
        Kind::Date | Kind::RelativeDay => 80,
        Kind::Amount => 75,
        Kind::Tracking => 70,
        Kind::Flight => 65,
        Kind::Phone => 60,
        Kind::Otp => 55,
        Kind::Time => 50,
        Kind::Color => 45,
        Kind::Path => 40,
        Kind::Math => 30,
    }
}

/// Keep the strongest candidates (priority, then length); drop anything overlapping an accepted one.
fn resolve(mut c: Vec<Entity>) -> Vec<Entity> {
    c.sort_by(|a, b| {
        priority(b.kind)
            .cmp(&priority(a.kind))
            .then((b.span.end - b.span.start).cmp(&(a.span.end - a.span.start)))
            .then(a.span.start.cmp(&b.span.start))
    });
    let mut out: Vec<Entity> = Vec::new();
    for e in c {
        if out.iter().all(|o| e.span.end <= o.span.start || e.span.start >= o.span.end) {
            out.push(e);
        }
    }
    out.sort_by_key(|e| e.span.start);
    out
}

/// Map an entity to the actions a UI may offer. Label keys only.
pub fn suggest(e: &Entity) -> Vec<Action> {
    match e.kind {
        Kind::Date | Kind::DateTime | Kind::RelativeDay => {
            vec![act("add_to_calendar", "sense.action.add_to_calendar"), act("remind", "sense.action.remind")]
        }
        Kind::Time => vec![act("remind", "sense.action.remind")],
        Kind::Otp => vec![act("copy_code", "sense.action.copy_code")],
        Kind::Url => vec![act("open_url", "sense.action.open_url")],
        Kind::Email => vec![act("email", "sense.action.email")],
        Kind::Phone => vec![act("call", "sense.action.call")],
        Kind::Amount => vec![act("convert_currency", "sense.action.convert_currency")],
        Kind::Tracking => vec![act("track_package", "sense.action.track_package")],
        Kind::Path => vec![act("open_path", "sense.action.open_path")],
        Kind::Math => vec![act("compute", "sense.action.compute")],
        Kind::Iban | Kind::Card | Kind::Flight | Kind::Color => vec![],
    }
}

/// Fold Turkish/ASCII letters to a lowercase ASCII-ish key ("Aralık" -> "aralik").
pub(crate) fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'ı' | 'İ' | 'I' | 'i' => 'i',
            'ş' | 'Ş' => 's',
            'ğ' | 'Ğ' => 'g',
            'ü' | 'Ü' => 'u',
            'ö' | 'Ö' => 'o',
            'ç' | 'Ç' => 'c',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

pub(crate) fn prev_char(text: &str, i: usize) -> Option<char> {
    text[..i].chars().next_back()
}

pub(crate) fn next_char(text: &str, i: usize) -> Option<char> {
    text[i..].chars().next()
}
