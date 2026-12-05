//! Instant answers for the launcher: arithmetic, unit conversions, dates, time zones and colours,
//! computed locally from the query alone (no network, no files, no clock but the `now` passed in).
//! The launcher shows one as a result row; Enter copies [`Answer::copy`].
//!
//! Everything here is pure: the same query and `now` always give the same answer. The words of a query
//! are read in English and Turkish whatever the UI language; the readout's few words go through i18n,
//! while `copy` is always language-neutral (a number, an ISO date, a time, a colour code).
use crate::i18n;
use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Weekday};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Math,
    Unit,
    Date,
    Zone,
    Colour,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Answer {
    pub kind: Kind,
    /// The readout ("3.107 mi", "26 DAYS", "21:00 TOKYO").
    pub value: String,
    /// The question restated, faint ("5 km =", "UNTIL FRI 01 JAN 2027").
    pub detail: String,
    /// What Enter copies.
    pub copy: String,
    /// A colour answer's swatch, 0xRRGGBB.
    pub swatch: Option<u32>,
}

impl Answer {
    fn new(kind: Kind, value: String, detail: String, copy: String) -> Self {
        Self { kind, value, detail, copy, swatch: None }
    }
}

/// The answer to `query`, if it is one of the forms this module knows. `now` carries the local offset.
pub(crate) fn answer(query: &str, now: DateTime<FixedOffset>) -> Option<Answer> {
    let q = query.trim();
    if q.is_empty() || q.chars().count() > 120 {
        return None;
    }
    let l = q.to_lowercase();
    colour(&l).or_else(|| percent(&l)).or_else(|| unit(&l)).or_else(|| zone(&l, now)).or_else(|| date(&l, now.naive_local().date())).or_else(|| math(&l)).or_else(|| calc(q))
}

/// The calculator engine's answer (os-calc: fend-core, sandboxed, cut off after 40 ms), when the quick
/// forms above had none: "1 GiB to MiB", "5 ft to cm", "0x1f + 1", "5!".
fn calc(q: &str) -> Option<Answer> {
    let v = os_calc::instant(q)?;
    let unit = v.text.split_whitespace().nth(1).is_some_and(|u| u.starts_with(|c: char| c.is_alphabetic()));
    let value = if v.approx { format!("≈ {}", v.text) } else { v.text.clone() };
    Some(Answer::new(if unit { Kind::Unit } else { Kind::Math }, value, format!("{q} ="), os_calc::number_part(&v.text).to_string()))
}

// ---------------------------------------------------------------------------------------------
// Numbers

/// A number for people: at most 10 significant decimals, no trailing zeros, no "-0".
pub(crate) fn fmt_num(x: f64) -> String {
    if !x.is_finite() {
        return "∞".into();
    }
    let a = x.abs();
    if a != 0.0 && (a < 1e-6 || a >= 1e15) {
        return format!("{x:e}");
    }
    let decimals = (10 - a.log10().floor().max(0.0) as i32).clamp(0, 10) as usize;
    let s = format!("{x:.decimals$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}

/// A number with at most `sig` significant digits (for converted units: 3.10686 mi, not 3.1068559612).
fn fmt_sig(x: f64, sig: i32) -> String {
    if x == 0.0 || !x.is_finite() {
        return fmt_num(x);
    }
    let mag = x.abs().log10().floor() as i32;
    let p = 10f64.powi(sig - 1 - mag);
    fmt_num((x * p).round() / p)
}

fn parse_num(s: &str) -> Option<f64> {
    let s = s.trim().replace('_', "");
    // "1,5" (Turkish decimal comma) when it is the only separator.
    let s = if s.matches(',').count() == 1 && !s.contains('.') { s.replace(',', ".") } else { s.replace(',', "") };
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e') || !s.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

// ---------------------------------------------------------------------------------------------
// Arithmetic

#[derive(Clone, Copy, Debug)]
enum Tok {
    Num(f64),
    /// pi, e, tau: "2pi" multiplies.
    Const(f64),
    Op(char),
    Open,
    Close,
    Func(fn(f64) -> f64),
}

fn tokens(s: &str) -> Option<Vec<Tok>> {
    let mut out = Vec::new();
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        match c {
            ' ' | '\t' => i += 1,
            '0'..='9' | '.' => {
                let start = i;
                while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '.' || cs[i] == '_') {
                    i += 1;
                }
                let n: String = cs[start..i].iter().filter(|c| **c != '_').collect();
                out.push(Tok::Num(n.parse().ok()?));
            }
            '+' | '-' | '*' | '/' | '^' | '%' => {
                // "**" is a power.
                if c == '*' && cs.get(i + 1) == Some(&'*') {
                    out.push(Tok::Op('^'));
                    i += 2;
                    continue;
                }
                out.push(Tok::Op(c));
                i += 1;
            }
            '×' | '·' => {
                out.push(Tok::Op('*'));
                i += 1;
            }
            '÷' => {
                out.push(Tok::Op('/'));
                i += 1;
            }
            '−' => {
                out.push(Tok::Op('-'));
                i += 1;
            }
            '(' => {
                out.push(Tok::Open);
                i += 1;
            }
            ')' => {
                out.push(Tok::Close);
                i += 1;
            }
            c if c.is_alphabetic() || c == 'π' => {
                let start = i;
                while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == 'π') {
                    i += 1;
                }
                let w: String = cs[start..i].iter().collect();
                out.push(match w.as_str() {
                    "pi" | "π" => Tok::Const(std::f64::consts::PI),
                    "e" => Tok::Const(std::f64::consts::E),
                    "tau" => Tok::Const(std::f64::consts::TAU),
                    "x" => Tok::Op('*'),
                    "mod" => Tok::Op('%'),
                    "sqrt" | "karekök" => Tok::Func(f64::sqrt),
                    "abs" => Tok::Func(f64::abs),
                    "ln" => Tok::Func(f64::ln),
                    "log" => Tok::Func(f64::log10),
                    "sin" => Tok::Func(|x| x.to_radians().sin()),
                    "cos" => Tok::Func(|x| x.to_radians().cos()),
                    "tan" => Tok::Func(|x| x.to_radians().tan()),
                    "round" => Tok::Func(f64::round),
                    "floor" => Tok::Func(f64::floor),
                    "ceil" => Tok::Func(f64::ceil),
                    _ => return None,
                });
            }
            _ => return None,
        }
    }
    Some(out)
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<Tok> {
        self.toks.get(self.at).copied()
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.peek();
        self.at += 1;
        t
    }

    /// expr := term (('+' | '-') term)*
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(Tok::Op(op @ ('+' | '-'))) = self.peek() {
            self.at += 1;
            let r = self.term()?;
            v = if op == '+' { v + r } else { v - r };
        }
        Some(v)
    }

    /// term := unary (('*' | '/' | '%') unary | implicit-multiplication)*
    fn term(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            match self.peek() {
                Some(Tok::Op(op @ ('*' | '/' | '%'))) => {
                    self.at += 1;
                    let r = self.unary()?;
                    v = match op {
                        '*' => v * r,
                        '/' if r == 0.0 => return None,
                        '/' => v / r,
                        _ if r == 0.0 => return None,
                        _ => v.rem_euclid(r),
                    };
                }
                // "2(3+4)", "2pi", "3 sqrt 4".
                Some(Tok::Open | Tok::Func(_) | Tok::Const(_)) => v *= self.unary()?,
                Some(Tok::Num(_)) if matches!(self.toks.get(self.at.wrapping_sub(1)), Some(Tok::Close)) => v *= self.unary()?,
                _ => return Some(v),
            }
        }
    }

    /// unary := '-' unary | power
    fn unary(&mut self) -> Option<f64> {
        match self.peek() {
            Some(Tok::Op('-')) => {
                self.at += 1;
                Some(-self.unary()?)
            }
            Some(Tok::Op('+')) => {
                self.at += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }

    /// power := atom ('^' unary)?  (right-associative)
    fn power(&mut self) -> Option<f64> {
        let base = self.atom()?;
        if let Some(Tok::Op('^')) = self.peek() {
            self.at += 1;
            let exp = self.unary()?;
            return Some(base.powf(exp));
        }
        Some(base)
    }

    fn atom(&mut self) -> Option<f64> {
        match self.next()? {
            Tok::Num(n) | Tok::Const(n) => Some(n),
            Tok::Open => {
                let v = self.expr()?;
                // A missing ")" at the end is forgiven ("2*(3+4").
                match self.peek() {
                    Some(Tok::Close) => self.at += 1,
                    None => {}
                    _ => return None,
                }
                Some(v)
            }
            Tok::Func(f) => Some(f(self.unary()?)),
            _ => None,
        }
    }
}

/// Evaluates an arithmetic expression; None when it is not one.
pub(crate) fn eval(s: &str) -> Option<f64> {
    let toks = tokens(s)?;
    let mut p = Parser { toks, at: 0 };
    let v = p.expr()?;
    (p.at == p.toks.len() && v.is_finite()).then_some(v)
}

fn math(l: &str) -> Option<Answer> {
    let expr = l.trim_start_matches('=').trim().trim_end_matches('=').trim();
    let toks = tokens(expr)?;
    // A bare number or constant is not a question; it needs an operator, a function or "2pi".
    if !toks.iter().any(|t| matches!(t, Tok::Op(_) | Tok::Func(_))) && !(toks.len() > 1 && toks.iter().any(|t| matches!(t, Tok::Const(_)))) {
        return None;
    }
    // "555-1234-99", "2026-12-05": an id, a phone number or a date, not a subtraction.
    if expr.chars().all(|c| c.is_ascii_digit() || c == '-') && expr.matches('-').count() >= 2 {
        return None;
    }
    let v = eval(expr)?;
    let s = fmt_num(v);
    Some(Answer::new(Kind::Math, s.clone(), format!("{expr} ="), s))
}

/// "20% of 150" → 30.
fn percent(l: &str) -> Option<Answer> {
    let (p, rest) = l.split_once('%')?;
    let rest = rest.trim();
    let of = rest.strip_prefix("of ").or_else(|| rest.strip_suffix(" yüzdesi")).or_else(|| rest.strip_prefix("x "))?;
    let (p, of) = (parse_num(p)?, eval(of)?);
    let s = fmt_num(p / 100.0 * of);
    Some(Answer::new(Kind::Math, s.clone(), format!("{}% × {} =", fmt_num(p), fmt_num(of)), s))
}

// ---------------------------------------------------------------------------------------------
// Units

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dim {
    Length,
    Mass,
    Volume,
    Temp,
    Data,
    Time,
    Speed,
    Area,
}

/// A unit: its names (the first is how it is printed), its dimension and its size in the base unit
/// (metre, kilogram, litre, kelvin-less degrees, byte, second, m/s, m²).
struct Unit {
    names: &'static [&'static str],
    dim: Dim,
    factor: f64,
}

const UNITS: &[Unit] = &[
    Unit { names: &["mm", "millimeter", "millimetre", "milimetre"], dim: Dim::Length, factor: 0.001 },
    Unit { names: &["cm", "centimeter", "centimetre", "santimetre", "santim"], dim: Dim::Length, factor: 0.01 },
    Unit { names: &["m", "meter", "metre"], dim: Dim::Length, factor: 1.0 },
    Unit { names: &["km", "kilometer", "kilometre"], dim: Dim::Length, factor: 1000.0 },
    Unit { names: &["in", "inch", "inches", "inç", "\""], dim: Dim::Length, factor: 0.0254 },
    Unit { names: &["ft", "foot", "feet", "fit", "'"], dim: Dim::Length, factor: 0.3048 },
    Unit { names: &["yd", "yard"], dim: Dim::Length, factor: 0.9144 },
    Unit { names: &["mi", "mile", "mil"], dim: Dim::Length, factor: 1609.344 },
    Unit { names: &["nmi", "nautical mile", "deniz mili"], dim: Dim::Length, factor: 1852.0 },
    Unit { names: &["mg", "milligram", "miligram"], dim: Dim::Mass, factor: 1e-6 },
    Unit { names: &["g", "gram", "gr"], dim: Dim::Mass, factor: 0.001 },
    Unit { names: &["kg", "kilogram", "kilo"], dim: Dim::Mass, factor: 1.0 },
    Unit { names: &["t", "tonne", "ton"], dim: Dim::Mass, factor: 1000.0 },
    Unit { names: &["oz", "ounce"], dim: Dim::Mass, factor: 0.028349523125 },
    Unit { names: &["lb", "lbs", "pound", "libre"], dim: Dim::Mass, factor: 0.45359237 },
    Unit { names: &["st", "stone"], dim: Dim::Mass, factor: 6.35029318 },
    Unit { names: &["ml", "milliliter", "millilitre", "mililitre"], dim: Dim::Volume, factor: 0.001 },
    Unit { names: &["cl", "centiliter", "centilitre"], dim: Dim::Volume, factor: 0.01 },
    Unit { names: &["dl", "deciliter", "decilitre"], dim: Dim::Volume, factor: 0.1 },
    Unit { names: &["l", "liter", "litre"], dim: Dim::Volume, factor: 1.0 },
    Unit { names: &["m3", "m³", "cubic meter", "metreküp"], dim: Dim::Volume, factor: 1000.0 },
    Unit { names: &["gal", "gallon", "galon"], dim: Dim::Volume, factor: 3.785411784 },
    Unit { names: &["qt", "quart"], dim: Dim::Volume, factor: 0.946352946 },
    Unit { names: &["pt", "pint"], dim: Dim::Volume, factor: 0.473176473 },
    Unit { names: &["cup", "bardak"], dim: Dim::Volume, factor: 0.2365882365 },
    Unit { names: &["fl oz", "floz", "fluid ounce"], dim: Dim::Volume, factor: 0.0295735295625 },
    Unit { names: &["tbsp", "tablespoon", "yemek kaşığı"], dim: Dim::Volume, factor: 0.01478676478125 },
    Unit { names: &["tsp", "teaspoon", "çay kaşığı"], dim: Dim::Volume, factor: 0.00492892159375 },
    Unit { names: &["°c", "c", "celsius", "santigrat"], dim: Dim::Temp, factor: 0.0 },
    Unit { names: &["°f", "f", "fahrenheit"], dim: Dim::Temp, factor: 1.0 },
    Unit { names: &["k", "kelvin"], dim: Dim::Temp, factor: 2.0 },
    Unit { names: &["b", "byte", "bayt"], dim: Dim::Data, factor: 1.0 },
    Unit { names: &["kb", "kilobyte"], dim: Dim::Data, factor: 1e3 },
    Unit { names: &["mb", "megabyte"], dim: Dim::Data, factor: 1e6 },
    Unit { names: &["gb", "gigabyte"], dim: Dim::Data, factor: 1e9 },
    Unit { names: &["tb", "terabyte"], dim: Dim::Data, factor: 1e12 },
    Unit { names: &["kib", "kibibyte"], dim: Dim::Data, factor: 1024.0 },
    Unit { names: &["mib", "mebibyte"], dim: Dim::Data, factor: 1048576.0 },
    Unit { names: &["gib", "gibibyte"], dim: Dim::Data, factor: 1073741824.0 },
    Unit { names: &["tib", "tebibyte"], dim: Dim::Data, factor: 1099511627776.0 },
    Unit { names: &["ms", "millisecond", "milisaniye"], dim: Dim::Time, factor: 0.001 },
    Unit { names: &["s", "sec", "second", "saniye", "sn"], dim: Dim::Time, factor: 1.0 },
    Unit { names: &["min", "minute", "dakika", "dk"], dim: Dim::Time, factor: 60.0 },
    Unit { names: &["h", "hr", "hour", "saat", "sa"], dim: Dim::Time, factor: 3600.0 },
    Unit { names: &["d", "day", "gün"], dim: Dim::Time, factor: 86400.0 },
    Unit { names: &["wk", "week", "hafta"], dim: Dim::Time, factor: 604800.0 },
    Unit { names: &["yr", "year", "yıl"], dim: Dim::Time, factor: 31557600.0 },
    Unit { names: &["m/s", "mps"], dim: Dim::Speed, factor: 1.0 },
    Unit { names: &["km/h", "kmh", "kph", "km/sa"], dim: Dim::Speed, factor: 1.0 / 3.6 },
    Unit { names: &["mph"], dim: Dim::Speed, factor: 0.44704 },
    Unit { names: &["kn", "knot", "kt", "knots", "deniz mili/saat"], dim: Dim::Speed, factor: 1852.0 / 3600.0 },
    Unit { names: &["m2", "m²", "sqm", "square meter", "metrekare"], dim: Dim::Area, factor: 1.0 },
    Unit { names: &["km2", "km²", "square kilometer", "kilometrekare"], dim: Dim::Area, factor: 1e6 },
    Unit { names: &["ft2", "ft²", "sqft", "square foot", "square feet"], dim: Dim::Area, factor: 0.09290304 },
    Unit { names: &["ha", "hectare", "hektar"], dim: Dim::Area, factor: 1e4 },
    Unit { names: &["ac", "acre", "dönüm"], dim: Dim::Area, factor: 4046.8564224 },
];

fn find_unit(name: &str) -> Option<&'static Unit> {
    let name = name.trim().trim_end_matches('.');
    let find = |n: &str| UNITS.iter().find(|u| u.names.contains(&n));
    find(name)
        .or_else(|| name.strip_prefix("degrees ").and_then(find))
        .or_else(|| name.strip_prefix("degree ").and_then(find))
        .or_else(|| name.strip_prefix("square ").and_then(|n| find(&format!("square {}", n.trim_end_matches('s')))))
        .or_else(|| (name.len() > 3).then(|| name.strip_suffix("es").and_then(find)).flatten())
        .or_else(|| (name.len() > 2).then(|| name.strip_suffix('s').and_then(find)).flatten())
}

/// Converts between temperature scales (factor 0 C, 1 F, 2 K).
fn temp(v: f64, from: f64, to: f64) -> f64 {
    let c = match from as u8 {
        0 => v,
        1 => (v - 32.0) * 5.0 / 9.0,
        _ => v - 273.15,
    };
    match to as u8 {
        0 => c,
        1 => c * 9.0 / 5.0 + 32.0,
        _ => c + 273.15,
    }
}

/// Splits "5km", "5 km", "-3.5 °f" into the number and the unit's text.
fn split_amount(s: &str) -> Option<(f64, &str)> {
    let s = s.trim();
    let end = s.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || *c == ',' || *c == '_' || (*i == 0 && (*c == '-' || *c == '+')))).map_or(s.len(), |(i, _)| i);
    let n = parse_num(&s[..end])?;
    let unit = s[end..].trim();
    (!unit.is_empty()).then_some((n, unit))
}

/// "5 km in miles", "100f to c", "2 gb in mib", "5 km kaç mil".
fn unit(l: &str) -> Option<Answer> {
    let l = l.replace("->", " to ").replace('→', " to ");
    let (left, right) = [" in ", " to ", " into ", " as ", " = ", " kaç ", " ne kadar "].iter().find_map(|sep| l.split_once(sep))?;
    let (n, from) = split_amount(left)?;
    let from = find_unit(from)?;
    let right = right.trim().trim_end_matches('?').trim();
    let right = right.strip_suffix(" eder").unwrap_or(right).trim();
    let to = find_unit(right)?;
    if from.dim != to.dim {
        return None;
    }
    let v = if from.dim == Dim::Temp { temp(n, from.factor, to.factor) } else { n * from.factor / to.factor };
    let s = fmt_sig(v, 6);
    let to_name = to.names[0];
    let value = format!("{s} {to_name}");
    Some(Answer::new(Kind::Unit, value, format!("{} {} =", fmt_num(n), from.names[0]), s))
}

// ---------------------------------------------------------------------------------------------
// Dates

/// Weekdays: full names (English, Turkish), then the short ones (only after "next" or "this").
const WEEKDAYS: [(&[&str], &[&str], Weekday); 7] = [
    (&["monday", "pazartesi"], &["mon", "pzt"], Weekday::Mon),
    (&["tuesday", "salı"], &["tue", "tues", "sal"], Weekday::Tue),
    (&["wednesday", "çarşamba"], &["wed", "çar"], Weekday::Wed),
    (&["thursday", "perşembe"], &["thu", "thurs", "per"], Weekday::Thu),
    (&["friday", "cuma"], &["fri", "cum"], Weekday::Fri),
    (&["saturday", "cumartesi"], &["sat", "cmt"], Weekday::Sat),
    (&["sunday", "pazar"], &["sun", "paz"], Weekday::Sun),
];

const MONTHS: [&[&str]; 12] = [
    &["january", "jan", "ocak", "oca"],
    &["february", "feb", "şubat", "şub"],
    &["march", "mar", "mart"],
    &["april", "apr", "nisan", "nis"],
    &["may", "mayıs"],
    &["june", "jun", "haziran", "haz"],
    &["july", "jul", "temmuz", "tem"],
    &["august", "aug", "ağustos", "ağu"],
    &["september", "sep", "sept", "eylül", "eyl"],
    &["october", "oct", "ekim", "eki"],
    &["november", "nov", "kasım", "kas"],
    &["december", "dec", "aralık", "ara"],
];

fn weekday(w: &str, short: bool) -> Option<Weekday> {
    WEEKDAYS.iter().find(|(full, abbr, _)| full.contains(&w) || (short && abbr.contains(&w))).map(|(_, _, d)| *d)
}

fn month(w: &str) -> Option<u32> {
    MONTHS.iter().position(|names| names.contains(&w)).map(|i| i as u32 + 1)
}

/// The day a phrase names, relative to `today`: an ISO date, "1 jan 2027", "jan 1", "25.12.2026",
/// "today", "tomorrow", "yesterday", "friday" / "next friday" (the next one after today), "christmas",
/// "new year".
pub(crate) fn parse_day(s: &str, today: NaiveDate) -> Option<NaiveDate> {
    let s = s.trim().trim_end_matches('?').trim();
    match s {
        "today" | "bugün" => return Some(today),
        "tomorrow" | "yarın" => return today.succ_opt(),
        "yesterday" | "dün" => return today.pred_opt(),
        "christmas" | "xmas" | "noel" => return next_yearly(today, 12, 25),
        "new year" | "new year's" | "new years" | "yılbaşı" | "yeni yıl" => return next_yearly(today, 1, 1),
        _ => {}
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Some(d);
    }
    for f in ["%d.%m.%Y", "%d/%m/%Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(s, f) {
            return Some(d);
        }
    }
    let words: Vec<&str> = s.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()).collect();
    match words.as_slice() {
        [w] if weekday(w, false).is_some() => after(today, weekday(w, false)?),
        ["next" | "this" | "gelecek" | "önümüzdeki" | "bu", w] if weekday(w, true).is_some() => after(today, weekday(w, true)?),
        // "1 jan 2027", "jan 1 2027", "1 jan", "jan 1" (the next one).
        [a, b, rest @ ..] if rest.len() <= 1 => {
            let (day, mon) = match (a.trim_end_matches('.').parse::<u32>(), b.trim_end_matches('.').parse::<u32>()) {
                (Ok(d), Err(_)) => (d, month(b)?),
                (Err(_), Ok(d)) => (d, month(a)?),
                _ => return None,
            };
            match rest {
                [y] => NaiveDate::from_ymd_opt(y.parse().ok()?, mon, day),
                _ => next_yearly(today, mon, day),
            }
        }
        _ => None,
    }
}

/// The next `target` weekday after `today` (a week ahead when today is that day).
fn after(today: NaiveDate, target: Weekday) -> Option<NaiveDate> {
    let ahead = (target.num_days_from_monday() as i64 - today.weekday().num_days_from_monday() as i64).rem_euclid(7);
    Some(today + Duration::days(if ahead == 0 { 7 } else { ahead }))
}

/// The next `month`/`day` on or after `today`.
fn next_yearly(today: NaiveDate, month: u32, day: u32) -> Option<NaiveDate> {
    let this = NaiveDate::from_ymd_opt(today.year(), month, day)?;
    if this >= today {
        Some(this)
    } else {
        NaiveDate::from_ymd_opt(today.year() + 1, month, day)
    }
}

/// "FRI 01 JAN 2027" in the UI language.
pub(crate) fn fmt_day(d: NaiveDate) -> String {
    let wd = i18n::weekdays_short()[d.weekday().num_days_from_monday() as usize];
    let mon = i18n::months_short()[d.month0() as usize];
    format!("{wd} {:02} {mon} {}", d.day(), d.year())
}

/// "in 6 days", "3 days ago", "today".
fn relative(days: i64) -> String {
    match days {
        0 => i18n::t("ans_today").to_string(),
        1 => i18n::t("ans_tomorrow").to_string(),
        -1 => i18n::t("ans_yesterday").to_string(),
        d if d > 0 => i18n::tf("ans_in_days", d),
        d => i18n::tf("ans_days_ago", -d),
    }
}

fn date(l: &str, today: NaiveDate) -> Option<Answer> {
    let l = l.trim().trim_end_matches('?').trim();
    let l = l.strip_prefix("how many ").unwrap_or(l);
    // "days until X", "weeks till X", "days since X".
    for (unit, per) in [("days", 1), ("day", 1), ("weeks", 7), ("week", 7), ("gün", 1), ("hafta", 7)] {
        let Some(rest) = l.strip_prefix(unit).and_then(|r| r.strip_prefix(' ')) else { continue };
        let rest = rest.trim();
        let (since, what) = if let Some(w) = ["until ", "till ", "to ", "before ", "kaldı "].iter().find_map(|p| rest.strip_prefix(p)) {
            (false, w)
        } else if let Some(w) = ["since ", "from ", "after "].iter().find_map(|p| rest.strip_prefix(p)) {
            (true, w)
        } else {
            continue;
        };
        let day = parse_day(what, today)?;
        let days = if since { (today - day).num_days() } else { (day - today).num_days() };
        let n = if per == 7 { fmt_num(days as f64 / 7.0) } else { days.to_string() };
        let key = match (per, since) {
            (7, false) => "ans_weeks_until",
            (7, true) => "ans_weeks_since",
            (_, false) => "ans_days_until",
            (_, true) => "ans_days_since",
        };
        let value = i18n::tf(if per == 7 { "ans_weeks" } else { "ans_days" }, &n);
        return Some(Answer::new(Kind::Date, value, i18n::tf(key, fmt_day(day)), n));
    }
    // "in 10 days", "3 weeks ago", "10 days from now".
    let words: Vec<&str> = l.split_whitespace().collect();
    let span = |n: &str, u: &str| -> Option<i64> {
        let n: i64 = n.parse().ok()?;
        let per = match u.trim_end_matches('s') {
            "day" | "gün" => 1,
            "week" | "hafta" => 7,
            _ => return None,
        };
        Some(n * per)
    };
    let shift = match words.as_slice() {
        ["in", n, u] => span(*n, *u),
        [n, u, "later" | "from"] | [n, u, "from", "now"] | [n, u, "sonra"] => span(*n, *u),
        [n, u, "ago" | "önce"] => span(*n, *u).map(|d| -d),
        _ => None,
    };
    if let Some(d) = shift {
        let day = today + Duration::days(d);
        return Some(Answer::new(Kind::Date, fmt_day(day), relative(d), day.format("%Y-%m-%d").to_string()));
    }
    // A day on its own: what weekday it is and how far.
    let day = parse_day(l, today)?;
    let d = (day - today).num_days();
    Some(Answer::new(Kind::Date, fmt_day(day), format!("{} · {}", relative(d), i18n::tf("ans_week", day.iso_week().week())), day.format("%Y-%m-%d").to_string()))
}

// ---------------------------------------------------------------------------------------------
// Time zones

/// Daylight saving rules: when a zone moves one hour ahead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dst {
    None,
    /// EU: last Sunday of March 01:00 UTC to last Sunday of October 01:00 UTC.
    Eu,
    /// US and Canada: second Sunday of March 02:00 to first Sunday of November 02:00, local.
    Us,
    /// South-east Australia: first Sunday of October 02:00 to first Sunday of April 03:00, local.
    Au,
    /// New Zealand: last Sunday of September 02:00 to first Sunday of April 03:00, local.
    Nz,
    /// Israel: the Friday before the last Sunday of March 02:00 to last Sunday of October 02:00, local.
    Il,
}

/// A place: its names, how it is printed, its standard offset from UTC in minutes and its DST rule.
struct Place {
    names: &'static [&'static str],
    label: &'static str,
    std: i32,
    dst: Dst,
}

const PLACES: &[Place] = &[
    Place { names: &["utc", "gmt", "zulu"], label: "UTC", std: 0, dst: Dst::None },
    Place { names: &["london", "londra", "uk", "bst"], label: "LONDON", std: 0, dst: Dst::Eu },
    Place { names: &["dublin"], label: "DUBLIN", std: 0, dst: Dst::Eu },
    Place { names: &["lisbon", "lizbon"], label: "LISBON", std: 0, dst: Dst::Eu },
    Place { names: &["paris", "cet", "cest"], label: "PARIS", std: 60, dst: Dst::Eu },
    Place { names: &["berlin", "germany", "almanya"], label: "BERLIN", std: 60, dst: Dst::Eu },
    Place { names: &["madrid"], label: "MADRID", std: 60, dst: Dst::Eu },
    Place { names: &["rome", "roma"], label: "ROME", std: 60, dst: Dst::Eu },
    Place { names: &["amsterdam"], label: "AMSTERDAM", std: 60, dst: Dst::Eu },
    Place { names: &["brussels", "brüksel"], label: "BRUSSELS", std: 60, dst: Dst::Eu },
    Place { names: &["vienna", "viyana"], label: "VIENNA", std: 60, dst: Dst::Eu },
    Place { names: &["zurich", "zürih", "zürich"], label: "ZURICH", std: 60, dst: Dst::Eu },
    Place { names: &["stockholm"], label: "STOCKHOLM", std: 60, dst: Dst::Eu },
    Place { names: &["oslo"], label: "OSLO", std: 60, dst: Dst::Eu },
    Place { names: &["copenhagen", "kopenhag"], label: "COPENHAGEN", std: 60, dst: Dst::Eu },
    Place { names: &["warsaw", "varşova"], label: "WARSAW", std: 60, dst: Dst::Eu },
    Place { names: &["prague", "prag"], label: "PRAGUE", std: 60, dst: Dst::Eu },
    Place { names: &["budapest", "budapeşte"], label: "BUDAPEST", std: 60, dst: Dst::Eu },
    Place { names: &["athens", "atina", "eet"], label: "ATHENS", std: 120, dst: Dst::Eu },
    Place { names: &["helsinki"], label: "HELSINKI", std: 120, dst: Dst::Eu },
    Place { names: &["kyiv", "kiev", "kiev"], label: "KYIV", std: 120, dst: Dst::Eu },
    Place { names: &["bucharest", "bükreş"], label: "BUCHAREST", std: 120, dst: Dst::Eu },
    Place { names: &["sofia", "sofya"], label: "SOFIA", std: 120, dst: Dst::Eu },
    Place { names: &["tel aviv", "jerusalem", "kudüs", "israel"], label: "TEL AVIV", std: 120, dst: Dst::Il },
    Place { names: &["istanbul", "i̇stanbul", "ankara", "izmir", "i̇zmir", "turkey", "türkiye", "trt"], label: "ISTANBUL", std: 180, dst: Dst::None },
    Place { names: &["moscow", "moskova", "msk"], label: "MOSCOW", std: 180, dst: Dst::None },
    Place { names: &["riyadh", "riyad"], label: "RIYADH", std: 180, dst: Dst::None },
    Place { names: &["doha"], label: "DOHA", std: 180, dst: Dst::None },
    Place { names: &["nairobi"], label: "NAIROBI", std: 180, dst: Dst::None },
    Place { names: &["johannesburg", "cape town"], label: "JOHANNESBURG", std: 120, dst: Dst::None },
    Place { names: &["lagos"], label: "LAGOS", std: 60, dst: Dst::None },
    Place { names: &["tehran", "tahran"], label: "TEHRAN", std: 210, dst: Dst::None },
    Place { names: &["dubai", "abu dhabi"], label: "DUBAI", std: 240, dst: Dst::None },
    Place { names: &["baku", "bakü"], label: "BAKU", std: 240, dst: Dst::None },
    Place { names: &["karachi"], label: "KARACHI", std: 300, dst: Dst::None },
    Place { names: &["delhi", "new delhi", "mumbai", "bangalore", "bengaluru", "kolkata", "india", "hindistan", "ist"], label: "DELHI", std: 330, dst: Dst::None },
    Place { names: &["kathmandu"], label: "KATHMANDU", std: 345, dst: Dst::None },
    Place { names: &["dhaka"], label: "DHAKA", std: 360, dst: Dst::None },
    Place { names: &["bangkok"], label: "BANGKOK", std: 420, dst: Dst::None },
    Place { names: &["jakarta", "cakarta"], label: "JAKARTA", std: 420, dst: Dst::None },
    Place { names: &["singapore", "singapur"], label: "SINGAPORE", std: 480, dst: Dst::None },
    Place { names: &["hong kong", "hongkong"], label: "HONG KONG", std: 480, dst: Dst::None },
    Place { names: &["beijing", "pekin", "shanghai", "şanghay", "china", "çin"], label: "BEIJING", std: 480, dst: Dst::None },
    Place { names: &["taipei"], label: "TAIPEI", std: 480, dst: Dst::None },
    Place { names: &["manila"], label: "MANILA", std: 480, dst: Dst::None },
    Place { names: &["perth"], label: "PERTH", std: 480, dst: Dst::None },
    Place { names: &["tokyo", "osaka", "japan", "japonya", "jst"], label: "TOKYO", std: 540, dst: Dst::None },
    Place { names: &["seoul", "seul", "kst"], label: "SEOUL", std: 540, dst: Dst::None },
    Place { names: &["adelaide"], label: "ADELAIDE", std: 570, dst: Dst::Au },
    Place { names: &["brisbane"], label: "BRISBANE", std: 600, dst: Dst::None },
    Place { names: &["sydney", "melbourne", "canberra", "aest"], label: "SYDNEY", std: 600, dst: Dst::Au },
    Place { names: &["auckland", "wellington", "nzst"], label: "AUCKLAND", std: 720, dst: Dst::Nz },
    Place { names: &["honolulu", "hawaii", "hst"], label: "HONOLULU", std: -600, dst: Dst::None },
    Place { names: &["anchorage", "alaska"], label: "ANCHORAGE", std: -540, dst: Dst::Us },
    Place { names: &["los angeles", "la", "san francisco", "sf", "seattle", "vancouver", "pst", "pdt", "pacific"], label: "LOS ANGELES", std: -480, dst: Dst::Us },
    Place { names: &["denver", "mst", "mdt", "mountain"], label: "DENVER", std: -420, dst: Dst::Us },
    Place { names: &["phoenix"], label: "PHOENIX", std: -420, dst: Dst::None },
    Place { names: &["chicago", "dallas", "houston", "austin", "cst", "cdt", "central"], label: "CHICAGO", std: -360, dst: Dst::Us },
    Place { names: &["mexico city", "meksika"], label: "MEXICO CITY", std: -360, dst: Dst::None },
    Place { names: &["new york", "nyc", "ny", "boston", "washington", "miami", "atlanta", "toronto", "montreal", "est", "edt", "eastern"], label: "NEW YORK", std: -300, dst: Dst::Us },
    Place { names: &["bogota", "bogotá", "lima"], label: "BOGOTA", std: -300, dst: Dst::None },
    Place { names: &["halifax"], label: "HALIFAX", std: -240, dst: Dst::Us },
    Place { names: &["sao paulo", "são paulo", "rio", "rio de janeiro", "buenos aires", "brazil", "brezilya"], label: "SAO PAULO", std: -180, dst: Dst::None },
];

fn place(name: &str) -> Option<&'static Place> {
    let name = name.trim().trim_end_matches('?').trim();
    let name = name.strip_suffix(" time").or_else(|| name.strip_suffix(" saati")).unwrap_or(name).trim();
    PLACES.iter().find(|p| p.names.contains(&name))
}

fn nth_sunday(year: i32, month: u32, n: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).expect("valid month");
    let to_sun = (7 - first.weekday().num_days_from_sunday()) % 7;
    first + Duration::days((to_sun + 7 * (n - 1)) as i64)
}

fn last_sunday(year: i32, month: u32) -> NaiveDate {
    let next = if month == 12 { NaiveDate::from_ymd_opt(year + 1, 1, 1) } else { NaiveDate::from_ymd_opt(year, month + 1, 1) }.expect("valid month");
    let last = next.pred_opt().expect("a day before");
    last - Duration::days(last.weekday().num_days_from_sunday() as i64)
}

fn at(d: NaiveDate, h: u32) -> NaiveDateTime {
    d.and_hms_opt(h, 0, 0).expect("valid hour")
}

/// The place's offset from UTC (minutes) at a UTC instant.
fn offset_at(p: &Place, utc: NaiveDateTime) -> i32 {
    let y = utc.year();
    let std = Duration::minutes(p.std as i64);
    let dst = Duration::minutes(p.std as i64 + 60);
    let on = match p.dst {
        Dst::None => false,
        Dst::Eu => utc >= at(last_sunday(y, 3), 1) && utc < at(last_sunday(y, 10), 1),
        Dst::Us => utc >= at(nth_sunday(y, 3, 2), 2) - std && utc < at(nth_sunday(y, 11, 1), 2) - dst,
        Dst::Au => utc >= at(nth_sunday(y, 10, 1), 2) - std || utc < at(nth_sunday(y, 4, 1), 3) - dst,
        Dst::Nz => utc >= at(last_sunday(y, 9), 2) - std || utc < at(nth_sunday(y, 4, 1), 3) - dst,
        Dst::Il => utc >= at(last_sunday(y, 3) - Duration::days(2), 2) - std && utc < at(last_sunday(y, 10), 2) - dst,
    };
    p.std + if on { 60 } else { 0 }
}

/// A wall-clock time in a place → UTC (the standard offset first, then the one in force then).
fn to_utc(p: &Place, local: NaiveDateTime) -> NaiveDateTime {
    let guess = local - Duration::minutes(p.std as i64);
    local - Duration::minutes(offset_at(p, guess) as i64)
}

/// "3pm", "3 pm", "3:30pm", "15:00", "15.30", "noon", "midnight", "now".
fn parse_time(s: &str) -> Option<Option<NaiveTime>> {
    let s = s.trim();
    match s {
        "now" | "şimdi" | "" => return Some(None),
        "noon" | "öğlen" => return Some(NaiveTime::from_hms_opt(12, 0, 0)),
        "midnight" | "gece yarısı" => return Some(NaiveTime::from_hms_opt(0, 0, 0)),
        _ => {}
    }
    let compact = s.replace(' ', "");
    let (body, pm) = if let Some(b) = compact.strip_suffix("pm") {
        (b, Some(true))
    } else if let Some(b) = compact.strip_suffix("am") {
        (b, Some(false))
    } else {
        (compact.as_str(), None)
    };
    let (h, m) = match body.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        None if pm.is_some() && !body.is_empty() && body.len() <= 2 => (body.parse::<u32>().ok()?, 0),
        _ => return None,
    };
    let h = match pm {
        Some(_) if !(1..=12).contains(&h) => return None,
        Some(true) => h % 12 + 12,
        Some(false) => h % 12,
        None => h,
    };
    NaiveTime::from_hms_opt(h, m, 0).map(Some)
}

fn hhmm(t: NaiveDateTime) -> String {
    t.format("%H:%M").to_string()
}

fn signed_offset(mins: i32) -> String {
    let sign = if mins < 0 { '-' } else { '+' };
    let m = mins.abs();
    if m % 60 == 0 {
        format!("{sign}{}h", m / 60)
    } else {
        format!("{sign}{}h{:02}", m / 60, m % 60)
    }
}

/// "3pm istanbul in tokyo", "15:00 london to new york", "3pm in tokyo" (from here), "10:00 tokyo"
/// (to here), "time in tokyo", "tokyo time".
fn zone(l: &str, now: DateTime<FixedOffset>) -> Option<Answer> {
    let l = l.trim().trim_end_matches('?').trim();
    let here = now.offset().local_minus_utc() / 60;
    let utc_now = now.naive_utc();
    // The current time somewhere.
    let only = l.strip_prefix("time in ").or_else(|| l.strip_prefix("now in ")).or_else(|| l.strip_prefix("saat ")).or_else(|| l.strip_suffix(" time")).or_else(|| l.strip_suffix(" saati"));
    if let Some(p) = only.and_then(place) {
        let t = utc_now + Duration::minutes(offset_at(p, utc_now) as i64);
        let diff = offset_at(p, utc_now) - here;
        return Some(Answer::new(Kind::Zone, format!("{} {}", hhmm(t), p.label), format!("{} · {}", fmt_day(t.date()), signed_offset(diff)), hhmm(t)));
    }
    // "<time> [<from place>] in|to <place>", or "<time> <place>" (to here).
    let (left, to) = match [" in ", " to ", " → ", " -> "].iter().find_map(|sep| l.rsplit_once(sep)) {
        Some((left, right)) => (left, Some(place(right)?)),
        None => (l, None),
    };
    // The time is the longest leading run of words that reads as one; the rest names the place.
    let words: Vec<&str> = left.split_whitespace().collect();
    let (time, from) = (1..=words.len().min(2)).rev().find_map(|n| {
        let t = parse_time(&words[..n].join(" "))?;
        let rest = words[n..].join(" ");
        let from = if rest.is_empty() { None } else { Some(place(&rest)?) };
        Some((t, from))
    })?;
    if from.is_none() && to.is_none() {
        return None;
    }
    // The source wall-clock time today in the source zone, as UTC.
    let src_off = from.map_or(here, |p| offset_at(p, utc_now));
    let src_now = utc_now + Duration::minutes(src_off as i64);
    let utc = match (time, from) {
        (None, _) => utc_now,
        (Some(t), Some(p)) => to_utc(p, src_now.date().and_time(t)),
        (Some(t), None) => src_now.date().and_time(t) - Duration::minutes(here as i64),
    };
    let src_off = from.map_or(here, |p| offset_at(p, utc));
    let dst_off = to.map_or(here, |p| offset_at(p, utc));
    let src = utc + Duration::minutes(src_off as i64);
    let dst = utc + Duration::minutes(dst_off as i64);
    let here_label = i18n::t("ans_here");
    let (src_label, dst_label) = (from.map_or(here_label, |p| p.label), to.map_or(here_label, |p| p.label));
    let day_shift = (dst.date() - src.date()).num_days();
    let mut value = format!("{} {dst_label}", hhmm(dst));
    if day_shift != 0 {
        value.push_str(&format!(" {}{day_shift}d", if day_shift > 0 { "+" } else { "" }));
    }
    let detail = format!("{} {src_label} = · {}", hhmm(src), signed_offset(dst_off - src_off));
    Some(Answer::new(Kind::Zone, value, detail, hhmm(dst)))
}

// ---------------------------------------------------------------------------------------------
// Colours

fn hex_colour(s: &str) -> Option<u32> {
    let h = s.strip_prefix('#')?;
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match h.len() {
        6 => u32::from_str_radix(h, 16).ok(),
        3 => {
            let v = u32::from_str_radix(h, 16).ok()?;
            let (r, g, b) = ((v >> 8) & 0xf, (v >> 4) & 0xf, v & 0xf);
            Some((r * 17) << 16 | (g * 17) << 8 | b * 17)
        }
        _ => None,
    }
}

/// The numbers inside "rgb(255, 136, 0)", "rgb 255 136 0", "hsl(32, 100%, 50%)".
fn triple(s: &str, name: &str) -> Option<[f64; 3]> {
    let body = s.strip_prefix(name)?.trim().trim_start_matches('(').trim_end_matches(')');
    let parts: Vec<f64> = body.split(|c: char| c == ',' || c.is_whitespace()).filter(|p| !p.is_empty()).map(|p| p.trim_end_matches('%').trim_end_matches('°').parse::<f64>()).collect::<Result<_, _>>().ok()?;
    <[f64; 3]>::try_from(parts).ok()
}

fn rgb_to_hsl(c: u32) -> (f64, f64, f64) {
    let (r, g, b) = (((c >> 16) & 0xff) as f64 / 255.0, ((c >> 8) & 0xff) as f64 / 255.0, (c & 0xff) as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l * 100.0);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s * 100.0, l * 100.0)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> u32 {
    let (h, s, l) = (h.rem_euclid(360.0) / 360.0, (s / 100.0).clamp(0.0, 1.0), (l / 100.0).clamp(0.0, 1.0));
    let ch = |t: f64| -> u32 {
        let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
        let p = 2.0 * l - q;
        let t = t.rem_euclid(1.0);
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).round() as u32
    };
    ch(h + 1.0 / 3.0) << 16 | ch(h) << 8 | ch(h - 1.0 / 3.0)
}

fn fmt_rgb(c: u32) -> String {
    format!("rgb({}, {}, {})", (c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff)
}

fn fmt_hsl(c: u32) -> String {
    let (h, s, l) = rgb_to_hsl(c);
    format!("hsl({}, {}%, {}%)", h.round(), s.round(), l.round())
}

/// "#ff8800", "#f80", "rgb(255,136,0)", "hsl(32,100%,50%)": a swatch, and the other notations. Enter
/// copies the hex code, or the rgb() form when the query was the hex code.
fn colour(l: &str) -> Option<Answer> {
    let l = l.trim();
    let (c, from_hex) = if let Some(c) = hex_colour(l) {
        (c, true)
    } else if let Some([r, g, b]) = triple(l, "rgb") {
        if [r, g, b].iter().any(|v| !(0.0..=255.0).contains(v)) {
            return None;
        }
        ((r.round() as u32) << 16 | (g.round() as u32) << 8 | b.round() as u32, false)
    } else if let Some([h, s, li]) = triple(l, "hsl") {
        (hsl_to_rgb(h, s, li), false)
    } else {
        return None;
    };
    let hex = format!("#{c:06X}");
    let detail = format!("{} · {}", fmt_rgb(c), fmt_hsl(c));
    let copy = if from_hex { fmt_rgb(c) } else { hex.clone() };
    Some(Answer { kind: Kind::Colour, value: hex, detail, copy, swatch: Some(c) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// Saturday 5 December 2026, 10:00 in Istanbul (UTC+3).
    fn now() -> DateTime<FixedOffset> {
        FixedOffset::east_opt(3 * 3600).unwrap().with_ymd_and_hms(2026, 12, 5, 10, 0, 0).unwrap()
    }

    fn copy(q: &str) -> Option<String> {
        answer(q, now()).map(|a| a.copy)
    }

    fn kind(q: &str) -> Option<Kind> {
        answer(q, now()).map(|a| a.kind)
    }

    #[test]
    fn arithmetic() {
        assert_eq!(copy("2+2").as_deref(), Some("4"));
        assert_eq!(copy("2 + 3 * 4").as_deref(), Some("14"));
        assert_eq!(copy("(2 + 3) * 4").as_deref(), Some("20"));
        assert_eq!(copy("2^10").as_deref(), Some("1024"));
        assert_eq!(copy("2**3**2").as_deref(), Some("512"));
        assert_eq!(copy("-3^2").as_deref(), Some("-9"));
        assert_eq!(copy("10 / 4").as_deref(), Some("2.5"));
        assert_eq!(copy("0.1 + 0.2").as_deref(), Some("0.3"));
        assert_eq!(copy("17 % 5").as_deref(), Some("2"));
        assert_eq!(copy("17 mod 5").as_deref(), Some("2"));
        assert_eq!(copy("3 × 4 ÷ 2").as_deref(), Some("6"));
        assert_eq!(copy("sqrt(16) + 1").as_deref(), Some("5"));
        assert_eq!(copy("2pi").as_deref(), Some("6.2831853072"));
        assert_eq!(copy("2(3+4)").as_deref(), Some("14"));
        assert_eq!(copy("= 6*7").as_deref(), Some("42"));
        assert_eq!(copy("1_000 * 3").as_deref(), Some("3000"));
        assert_eq!(copy("2*(3+4").as_deref(), Some("14"));
        assert_eq!(copy("20% of 150").as_deref(), Some("30"));
        assert_eq!(kind("12*3"), Some(Kind::Math));
    }

    #[test]
    fn not_arithmetic() {
        // A bare number, a word, a division by zero, an id or a date are not questions.
        assert_eq!(copy("42"), None);
        assert_eq!(copy("pi"), None);
        assert_eq!(copy("firefox"), None);
        assert_eq!(copy("1/0"), None);
        assert_eq!(copy("2 +"), None);
        assert_eq!(copy("555-1234-99"), None);
        assert_eq!(kind("2026-12-25"), Some(Kind::Date));
        assert_eq!(copy("open files"), None);
    }

    #[test]
    fn the_calculator_engine_answers_the_rest() {
        let a = answer("100 W * 3 h to kWh", now()).unwrap();
        assert_eq!((a.kind, a.value.as_str(), a.copy.as_str()), (Kind::Unit, "0.3 kWh", "0.3"), "{a:?}");
        assert_eq!(a.detail, "100 W * 3 h to kWh =");        assert_eq!(copy("0x1f + 1").as_deref(), Some("0x20"));
        assert_eq!(copy("5!").as_deref(), Some("120"));
        // A runaway query is cut off instead of freezing the launcher.
        let start = std::time::Instant::now();
        assert_eq!(copy("200000!"), None);
        assert!(start.elapsed() < std::time::Duration::from_millis(500));
        assert_eq!(copy("gimp 2"), None);
    }

    #[test]
    fn numbers_print_for_people() {
        assert_eq!(fmt_num(3.0), "3");
        assert_eq!(fmt_num(-0.0), "0");
        assert_eq!(fmt_num(1.0 / 3.0), "0.3333333333");
        assert_eq!(fmt_num(1234567.25), "1234567.25");
        assert_eq!(fmt_sig(3.1068559611866697, 6), "3.10686");
        assert_eq!(fmt_sig(1609.344, 6), "1609.34");
    }

    #[test]
    fn units() {
        assert_eq!(copy("5 km in miles").as_deref(), Some("3.10686"));
        assert_eq!(answer("5 km in miles", now()).unwrap().value, "3.10686 mi");
        assert_eq!(copy("5km to mi").as_deref(), Some("3.10686"));
        assert_eq!(copy("1 mile in km").as_deref(), Some("1.60934"));
        assert_eq!(copy("100 f in c").as_deref(), Some("37.7778"));
        assert_eq!(copy("0 °c to °f").as_deref(), Some("32"));
        assert_eq!(copy("-40 celsius in fahrenheit").as_deref(), Some("-40"));
        assert_eq!(copy("300 kelvin in c").as_deref(), Some("26.85"));
        assert_eq!(copy("2 lb in kg").as_deref(), Some("0.907185"));
        assert_eq!(copy("1 gib in mb").as_deref(), Some("1073.74"));
        assert_eq!(copy("90 min in hours").as_deref(), Some("1.5"));
        assert_eq!(copy("100 km/h in mph").as_deref(), Some("62.1371"));
        assert_eq!(copy("1 gallon in liters").as_deref(), Some("3.78541"));
        assert_eq!(copy("2,5 kg in lb").as_deref(), Some("5.51156"));
        assert_eq!(copy("5 km kaç mil").as_deref(), Some("3.10686"));
        assert_eq!(copy("6 feet -> cm").as_deref(), Some("182.88"));
        assert_eq!(kind("1 ha in acres"), Some(Kind::Unit));
        // Different dimensions or unknown units: no answer.
        assert_eq!(copy("5 km in kg"), None);
        assert_eq!(copy("5 apples in pears"), None);
    }

    #[test]
    fn dates() {
        assert_eq!(copy("days until 2027-01-01").as_deref(), Some("27"));
        assert_eq!(copy("how many days until 2027-01-01?").as_deref(), Some("27"));
        assert_eq!(copy("days till new year").as_deref(), Some("27"));
        assert_eq!(copy("days until christmas").as_deref(), Some("20"));
        assert_eq!(copy("days since 2026-12-01").as_deref(), Some("4"));
        assert_eq!(copy("weeks until 2027-01-02").as_deref(), Some("4"));
        assert_eq!(copy("days until 1 jan 2027").as_deref(), Some("27"));
        assert_eq!(copy("days until jan 1").as_deref(), Some("27"));
        // 5 Dec 2026 is a Saturday.
        assert_eq!(copy("next friday").as_deref(), Some("2026-12-11"));
        assert_eq!(copy("friday").as_deref(), Some("2026-12-11"));
        assert_eq!(copy("next saturday").as_deref(), Some("2026-12-12"));
        assert_eq!(copy("tomorrow").as_deref(), Some("2026-12-06"));
        assert_eq!(copy("gelecek cuma").as_deref(), Some("2026-12-11"));
        assert_eq!(copy("in 10 days").as_deref(), Some("2026-12-15"));
        assert_eq!(copy("2 weeks ago").as_deref(), Some("2026-11-21"));
        assert_eq!(copy("2026-12-25").as_deref(), Some("2026-12-25"));
        assert_eq!(copy("25.12.2026").as_deref(), Some("2026-12-25"));
        assert_eq!(copy("days until someday"), None);
        // A short weekday alone is a search, not a date ("sun", "per").
        assert_eq!(copy("sun"), None);
        assert_eq!(copy("next sun").as_deref(), Some("2026-12-06"));
    }

    #[test]
    fn time_zones() {
        // Winter: Istanbul +3, Tokyo +9, London +0, New York -5.
        assert_eq!(copy("3pm istanbul in tokyo").as_deref(), Some("21:00"));
        assert_eq!(answer("3pm Istanbul in Tokyo", now()).unwrap().value, "21:00 TOKYO");
        assert_eq!(copy("15:00 london to new york").as_deref(), Some("10:00"));
        assert_eq!(copy("9am new york in tokyo").as_deref(), Some("23:00"));
        assert!(answer("11pm istanbul in tokyo", now()).unwrap().value.ends_with("+1d"));
        // From here (UTC+3) and to here.
        assert_eq!(copy("3pm in tokyo").as_deref(), Some("21:00"));
        assert_eq!(copy("10:00 london").as_deref(), Some("13:00"));
        // The current time somewhere: 07:00 UTC now.
        assert_eq!(copy("time in tokyo").as_deref(), Some("16:00"));
        assert_eq!(copy("london time").as_deref(), Some("07:00"));
        assert_eq!(copy("12:30 delhi in utc").as_deref(), Some("07:00"));
        assert_eq!(copy("3pm atlantis in tokyo"), None);
    }

    #[test]
    fn daylight_saving() {
        let summer = FixedOffset::east_opt(3 * 3600).unwrap().with_ymd_and_hms(2026, 7, 1, 10, 0, 0).unwrap();
        let c = |q: &str| answer(q, summer).map(|a| a.copy);
        // Summer: London +1, New York -4, Sydney +10 (no DST in July), Berlin +2.
        assert_eq!(c("15:00 london to new york").as_deref(), Some("10:00"));
        assert_eq!(c("12:00 utc in london").as_deref(), Some("13:00"));
        assert_eq!(c("12:00 utc in berlin").as_deref(), Some("14:00"));
        assert_eq!(c("12:00 utc in sydney").as_deref(), Some("22:00"));
        assert_eq!(c("12:00 utc in new york").as_deref(), Some("08:00"));
        // December: Sydney is on daylight time (+11), Auckland +13.
        assert_eq!(copy("12:00 utc in sydney").as_deref(), Some("23:00"));
        assert_eq!(copy("00:00 utc in auckland").as_deref(), Some("13:00"));
        // The transition days.
        assert_eq!(last_sunday(2026, 3), NaiveDate::from_ymd_opt(2026, 3, 29).unwrap());
        assert_eq!(nth_sunday(2026, 3, 2), NaiveDate::from_ymd_opt(2026, 3, 8).unwrap());
        assert_eq!(nth_sunday(2026, 11, 1), NaiveDate::from_ymd_opt(2026, 11, 1).unwrap());
    }

    #[test]
    fn times_parse() {
        assert_eq!(parse_time("3pm"), Some(NaiveTime::from_hms_opt(15, 0, 0)));
        assert_eq!(parse_time("3 pm"), Some(NaiveTime::from_hms_opt(15, 0, 0)));
        assert_eq!(parse_time("12am"), Some(NaiveTime::from_hms_opt(0, 0, 0)));
        assert_eq!(parse_time("12:30pm"), Some(NaiveTime::from_hms_opt(12, 30, 0)));
        assert_eq!(parse_time("15.45"), Some(NaiveTime::from_hms_opt(15, 45, 0)));
        assert_eq!(parse_time("noon"), Some(NaiveTime::from_hms_opt(12, 0, 0)));
        assert_eq!(parse_time("now"), Some(None));
        assert_eq!(parse_time("13pm"), None);
        assert_eq!(parse_time("15"), None);
    }

    #[test]
    fn colours() {
        let a = answer("#ff8800", now()).unwrap();
        assert_eq!((a.kind, a.value.as_str(), a.swatch), (Kind::Colour, "#FF8800", Some(0xff8800)));
        assert_eq!(a.copy, "rgb(255, 136, 0)");
        assert!(a.detail.contains("hsl(32, 100%, 50%)"), "{}", a.detail);
        assert_eq!(answer("#f80", now()).unwrap().swatch, Some(0xff8800));
        assert_eq!(copy("rgb(255, 136, 0)").as_deref(), Some("#FF8800"));
        assert_eq!(copy("rgb 0 0 0").as_deref(), Some("#000000"));
        assert_eq!(copy("hsl(32, 100%, 50%)").as_deref(), Some("#FF8800"));
        assert_eq!(copy("hsl(0, 0%, 100%)").as_deref(), Some("#FFFFFF"));
        assert_eq!(copy("#ggg"), None);
        assert_eq!(copy("rgb(300, 0, 0)"), None);
    }
}
