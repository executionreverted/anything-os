//! The OS calculator engine: fend-core (arithmetic, units, bases, percentages) in a sandbox. Each
//! evaluation gets a fresh context: no variables carry over, no clock (dates that need "now" fail),
//! no random numbers and no exchange rates (fend only converts currencies through a handler, and none
//! is installed, so nothing ever reaches the network). Every evaluation runs against a deadline and
//! is interrupted when it passes ("2^2^2^2^2^2", "100000!").
//!
//! Used by the shell's launcher (an instant answer while typing; the UI thread, so the budget is
//! short) and by the calculator tile's `calc()` expression (os-genui).
use std::time::{Duration, Instant};

/// The longest input evaluated.
pub const MAX_INPUT: usize = 200;
/// The longest result shown; longer ones ("100!") read as an error to a person anyway.
pub const MAX_OUTPUT: usize = 64;
/// What the launcher spends per query, on the UI thread.
pub const LAUNCHER_BUDGET: Duration = Duration::from_millis(40);
/// What a tile's `calc()` spends.
pub const TILE_BUDGET: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Longer than [`MAX_INPUT`], or empty.
    Input,
    /// The deadline passed first.
    Timeout,
    /// fend could not make sense of it (its message).
    Invalid(String),
    /// A result too long to show.
    TooLong,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value {
    /// The result as fend prints it, without the "approx. " prefix ("3.1068559611 mi").
    pub text: String,
    /// fend marked the result as rounded.
    pub approx: bool,
}

struct Deadline(Instant);

impl fend_core::Interrupt for Deadline {
    fn should_interrupt(&self) -> bool {
        Instant::now() >= self.0
    }
}

/// Words fend reads that would leak the outside world in; refused outright so a later fend version
/// that grows a default handler can't surprise us.
fn refused(input: &str) -> bool {
    let l = input.to_ascii_lowercase();
    ["now", "today", "tomorrow", "yesterday", "roll ", "random", "sample "].iter().any(|w| l.split(|c: char| !c.is_ascii_alphanumeric() && c != ' ').any(|t| t.trim() == w.trim()))
}

/// Evaluates `input` within `budget`.
pub fn eval(input: &str, budget: Duration) -> Result<Value, Error> {
    let input = input.trim();
    if input.is_empty() || input.chars().count() > MAX_INPUT {
        return Err(Error::Input);
    }
    if refused(input) {
        return Err(Error::Invalid("not available offline".into()));
    }
    let mut ctx = fend_core::Context::new();
    let deadline = Deadline(Instant::now() + budget);
    match fend_core::evaluate_with_interrupt(input, &mut ctx, &deadline) {
        Ok(r) => {
            let raw = r.get_main_result().trim();
            if raw.is_empty() {
                return Err(Error::Invalid("no result".into()));
            }
            let (approx, text) = match raw.strip_prefix("approx. ") {
                Some(rest) => (true, rest.trim().to_string()),
                None => (false, raw.to_string()),
            };
            if text.chars().count() > MAX_OUTPUT || text.contains(|c: char| c.is_control()) {
                return Err(Error::TooLong);
            }
            Ok(Value { text, approx })
        }
        Err(_) if Instant::now() >= deadline.0 => Err(Error::Timeout),
        Err(e) => Err(Error::Invalid(e)),
    }
}

/// Does `q` look like a question for the calculator? It must have a digit, and an operator, a
/// conversion word or a unit after the number; a bare "5", a word ("firefox") or a date-ish id
/// ("2026-12-05", "555-1234") is not one.
pub fn looks_like_math(q: &str) -> bool {
    let q = q.trim();
    if q.is_empty() || !q.chars().any(|c| c.is_ascii_digit()) {
        return false;
    }
    if q.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',' || c == ' ') {
        return false;
    }
    if q.chars().all(|c| c.is_ascii_digit() || c == '-' || c == '/' || c == '.') && q.matches(['-', '/', '.']).count() >= 2 {
        return false;
    }
    let l = q.to_ascii_lowercase();
    l.contains(|c: char| "+-*/^×÷−%!()".contains(c))
        || [" to ", " in ", " as ", " of "].iter().any(|w| l.contains(w))
        || l.starts_with("0x")
        || l.starts_with("0b")
        || l.starts_with("sqrt")
        || l.chars().next().is_some_and(|c| c.is_ascii_digit()) && l.chars().any(|c| c.is_ascii_alphabetic())
}

/// The launcher's answer to `q`: the result when `q` looks like a calculation and the result says
/// something the query did not ("5 km" alone gives "5 km": no answer).
pub fn instant(q: &str) -> Option<Value> {
    if !looks_like_math(q) {
        return None;
    }
    let v = eval(q, LAUNCHER_BUDGET).ok()?;
    let norm = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
    (norm(&v.text) != norm(q)).then_some(v)
}

/// The number part of a result, for copying ("3.1068559611 mi" → "3.1068559611"); the whole text
/// when it does not start with one.
pub fn number_part(text: &str) -> &str {
    match text.split_whitespace().next() {
        Some(first) if first.starts_with(|c: char| c.is_ascii_digit() || c == '-') && first.chars().any(|c| c.is_ascii_digit()) => first,
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(q: &str) -> String {
        eval(q, TILE_BUDGET).unwrap_or_else(|e| panic!("{q}: {e:?}")).text
    }

    #[test]
    fn arithmetic_and_percent() {
        assert_eq!(ok("12*7"), "84");
        assert_eq!(ok("20% of 340"), "68");
        assert_eq!(ok("(1+2)^3"), "27");
        assert_eq!(ok("0x1f + 1"), "0x20");
    }

    #[test]
    fn units_convert() {
        let v = eval("5 km to mi", TILE_BUDGET).unwrap();
        assert!(v.text.starts_with("3.10") && v.text.ends_with(" mi"), "{v:?}");
        assert!(v.approx);
        assert_eq!(ok("1 GiB to MiB"), "1024 MiB");
    }

    #[test]
    fn errors_are_errors() {
        assert!(matches!(eval("firefox", TILE_BUDGET), Err(Error::Invalid(_))));
        assert_eq!(eval("", TILE_BUDGET), Err(Error::Input));
        assert_eq!(eval(&"1+".repeat(150), TILE_BUDGET), Err(Error::Input));
    }

    #[test]
    fn nothing_from_outside() {
        // No clock, no random numbers, no exchange rates.
        assert!(eval("now", TILE_BUDGET).is_err());
        assert!(eval("roll d6", TILE_BUDGET).is_err());
        assert!(eval("5 usd to eur", TILE_BUDGET).is_err());
    }

    #[test]
    fn a_runaway_evaluation_is_cut_off() {
        let start = Instant::now();
        let r = eval("10^10^10^10", Duration::from_millis(30));
        assert!(matches!(r, Err(Error::Timeout) | Err(Error::Invalid(_)) | Err(Error::TooLong)), "{r:?}");
        let r = eval("200000!", Duration::from_millis(30));
        assert_eq!(r, Err(Error::Timeout));
        assert!(start.elapsed() < Duration::from_millis(1500), "{:?}", start.elapsed());
    }

    #[test]
    fn what_counts_as_a_calculation() {
        for q in ["12*7", "5 km to mi", "20% of 340", "2^10", "sqrt(2)", "5km in m", "3!", "0xff"] {
            assert!(looks_like_math(q), "{q}");
        }
        for q in ["firefox", "5", "2026-12-05", "555-1234-99", "", "open notes", "12.5"] {
            assert!(!looks_like_math(q), "{q}");
        }
    }

    #[test]
    fn instant_answers_only_say_something_new() {
        assert_eq!(instant("12*7").unwrap().text, "84");
        assert!(instant("5 km").is_none());
        assert!(instant("firefox").is_none());
        assert!(instant("gimp 2").is_none());
    }

    #[test]
    fn the_number_part_is_what_a_paste_wants() {
        assert_eq!(number_part("3.1068559611 mi"), "3.1068559611");
        assert_eq!(number_part("84"), "84");
        assert_eq!(number_part("0x20"), "0x20");
        assert_eq!(number_part("true"), "true");
    }
}
