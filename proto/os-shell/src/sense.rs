//! Action chips: os-sense finds entities in text (a URL, a code, a date, a sum, a phone number) and
//! this module turns them into at most [`MAX_CHIPS`] chips the launcher shows (and a COPY CODE key on a
//! notification). Only text the user typed into the launcher, or the clipboard entry selected in it,
//! is ever analysed; nothing here reads the clipboard history by itself. Sensitive entities (card
//! numbers, IBANs) produce no chip. Currency conversion needs rates and the OS has no network feed
//! for them, so amounts get no chip.
use crate::{apps, i18n};
use chrono::NaiveDateTime;
use os_sense::{Entity, Kind, Value};

/// Chips shown at most.
pub(crate) const MAX_CHIPS: usize = 4;
/// Characters of the source text kept as the note of a calendar entry or reminder.
const NOTE_CHARS: usize = 90;
/// Characters of a chip's detail.
const DETAIL_CHARS: usize = 22;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Chip {
    /// The os-sense action id.
    pub action: &'static str,
    /// The label: an i18n text, or "= 51" for a computed answer.
    pub label: String,
    /// A short faint detail (the host of a link, the code, the carrier).
    pub detail: String,
    /// What the action works on: the URL, the code, the ISO date or time, the path, the result.
    pub arg: String,
    /// The source text around it, for the calendar entry or reminder.
    pub note: String,
    /// The detection is a guess; the chip says so.
    pub guess: bool,
}

/// The chips for `text`, the most useful first (an answer, a code, a link, then by position).
pub(crate) fn chips(text: &str, now: NaiveDateTime) -> Vec<Chip> {
    let note: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(NOTE_CHARS).collect();
    let mut out: Vec<Chip> = os_sense::detect(text, now).iter().filter(|e| !e.sensitive).flat_map(|e| entity_chips(e, &note)).collect();
    out.sort_by_key(|c| match c.action {
        "compute" => 0,
        "copy_code" => 1,
        "open_url" => 2,
        _ => 3,
    });
    out.truncate(MAX_CHIPS);
    out
}

/// The first code in a notification's text, if any.
pub(crate) fn otp_code(summary: &str, body: &str) -> Option<String> {
    let text = format!("{summary}\n{body}");
    os_sense::detect(&text, chrono::Local::now().naive_local()).into_iter().find_map(|e| match (e.kind, e.value) {
        (Kind::Otp, Value::Text(code)) if !e.sensitive => Some(code),
        _ => None,
    })
}

fn entity_chips(e: &Entity, note: &str) -> Vec<Chip> {
    let text = match &e.value {
        Value::Text(t) => t.clone(),
        _ => e.text.clone(),
    };
    let detail = |s: &str| crate::topbar::short(s, DETAIL_CHARS);
    os_sense::suggest(e)
        .into_iter()
        .filter_map(|a| {
            let label = i18n::t(a.label_key).to_string();
            let chip = |label: String, detail: String, arg: String| Chip { action: a.id, label, detail, arg, note: note.to_string(), guess: e.guess };
            match (a.id, &e.value) {
                ("open_url", Value::Text(url)) => {
                    let url = if url.contains("://") { url.clone() } else { format!("https://{url}") };
                    let host = url.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("");
                    (url.starts_with("http://") || url.starts_with("https://")).then(|| chip(label, detail(host), url.clone()))
                }
                ("copy_code", Value::Text(code)) => Some(chip(label, code.clone(), code.clone())),
                ("compute", Value::Number(n)) => Some(chip(format!("= {}", number(*n)), String::new(), number(*n))),
                ("email", _) => Some(chip(label, detail(&text), text.clone())),
                ("call", _) => Some(chip(label, detail(&text), text.clone())),
                ("add_to_calendar" | "remind", _) => Some(chip(label, detail(&text.replace('T', " ")), text.clone())),
                ("open_path", _) => Some(chip(label, detail(&text), text.clone())),
                ("track_package", Value::Tracking { carrier, number }) => Some(chip(label, detail(carrier), tracking_url(carrier, number))),
                // Amounts: no exchange rates offline, so no chip.
                _ => None,
            }
        })
        .collect()
}

/// A computed number as the user would write it: integers whole, the rest without trailing zeros.
fn number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    let s = format!("{n:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn tracking_url(carrier: &str, number: &str) -> String {
    match carrier {
        "ups" => format!("https://www.ups.com/track?tracknum={number}"),
        "fedex" => format!("https://www.fedex.com/fedextrack/?trknbr={number}"),
        "dhl" => format!("https://www.dhl.com/global-en/home/tracking.html?tracking-id={number}"),
        "ptt" => format!("https://gonderitakip.ptt.gov.tr/Track/Verify?q={number}"),
        "yurtici" => format!("https://www.yurticikargo.com/tr/online-servisler/gonderi-sorgula?code={number}"),
        _ => format!("https://parcelsapp.com/en/tracking/{number}"),
    }
}

/// The chip waits for a program to finish (an os-mcp tool), so it must run off the UI thread.
pub(crate) fn waits(c: &Chip) -> bool {
    matches!(c.action, "add_to_calendar" | "remind")
}

/// Runs a chip; the i18n key of the caption that confirms it (None: nothing to confirm). Blocks while
/// an os-mcp tool runs when `waits`.
pub(crate) fn run(c: &Chip) -> Option<&'static str> {
    let q = crate::launcher::quote;
    match c.action {
        "open_url" | "track_package" => apps::spawn(&format!("xdg-open {}", q(&c.arg))),
        "email" => apps::spawn(&format!("xdg-open {}", q(&format!("mailto:{}", c.arg)))),
        "call" => apps::spawn(&format!("xdg-open {}", q(&format!("tel:{}", c.arg)))),
        "open_path" => {
            let path = match c.arg.strip_prefix("~/") {
                Some(rest) => crate::home_dir().join(rest).to_string_lossy().into_owned(),
                None => c.arg.clone(),
            };
            apps::spawn(&format!("xdg-open {}", q(&path)));
        }
        "copy_code" | "compute" => {
            apps::spawn(&format!("wl-copy -- {}", q(&c.arg)));
            return Some("copied");
        }
        "add_to_calendar" => return os_mcp("day_note", serde_json::json!({ "date": day_of(&c.arg), "text": c.note })).then_some("sense_added"),
        "remind" => return os_mcp("remind", serde_json::json!({ "at": remind_at(&c.arg), "text": c.note })).then_some("sense_reminder"),
        _ => {}
    }
    None
}

/// The day of an ISO date or datetime ("2026-12-05T15:00" -> "2026-12-05"; a bare time is today).
fn day_of(iso: &str) -> String {
    match iso.split('T').next() {
        Some(d) if d.contains('-') => d.to_string(),
        _ => "today".to_string(),
    }
}

/// The reminder time for `os-mcp remind`: a date alone means 09:00, a bare time is the next such time.
fn remind_at(iso: &str) -> String {
    if iso.contains('T') {
        iso.replacen('T', " ", 1)
    } else if iso.contains('-') {
        format!("{iso} 09:00")
    } else {
        iso.to_string()
    }
}

/// One os-mcp tool through its command line (the same tools the agent has); true when it worked.
fn os_mcp(tool: &str, args: serde_json::Value) -> bool {
    match std::process::Command::new(crate::os_mcp_path()).args(["tool", tool, &args.to_string()]).output() {
        Ok(o) if o.status.success() => true,
        Ok(o) => {
            log::warn!("[sense] {tool}: {}", String::from_utf8_lossy(&o.stderr).trim());
            false
        }
        Err(e) => {
            log::warn!("[sense] {tool}: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn now() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 4).unwrap().and_hms_opt(10, 0, 0).unwrap()
    }

    fn actions(text: &str) -> Vec<&'static str> {
        chips(text, now()).iter().map(|c| c.action).collect()
    }

    #[test]
    fn a_sum_becomes_an_answer_chip() {
        let c = chips("12*4+3", now());
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].action, c[0].label.as_str(), c[0].arg.as_str()), ("compute", "= 51", "51"));
    }

    #[test]
    fn only_tool_chips_wait() {
        let chip = |action| Chip { action, ..chips("see https://example.com", now())[0].clone() };
        assert!(waits(&chip("remind")) && waits(&chip("add_to_calendar")));
        assert!(!waits(&chip("open_url")) && !waits(&chip("copy_code")));
    }

    #[test]
    fn numbers_print_plainly() {
        assert_eq!(number(51.0), "51");
        assert_eq!(number(2.5), "2.5");
        assert_eq!(number(1.0 / 3.0), "0.333333");
    }

    #[test]
    fn links_codes_and_contacts_map_to_actions() {
        assert_eq!(actions("see https://example.com/a?b=1"), ["open_url"]);
        let c = chips("see https://example.com/a?b=1", now());
        assert_eq!((c[0].detail.as_str(), c[0].arg.as_str()), ("example.com", "https://example.com/a?b=1"));
        assert_eq!(actions("Your verification code is 482913"), ["copy_code"]);
        assert_eq!(actions("mail me at ada@example.com"), ["email"]);
    }

    #[test]
    fn dates_offer_calendar_and_reminder_and_carry_the_text() {
        let c = chips("dentist on 2026-12-24 at 15:00", now());
        let acts: Vec<_> = c.iter().map(|c| c.action).collect();
        assert!(acts.contains(&"add_to_calendar") && acts.contains(&"remind"), "{acts:?}");
        assert!(c.iter().all(|c| c.note == "dentist on 2026-12-24 at 15:00"));
    }

    #[test]
    fn chips_are_capped_and_ordered_answer_first() {
        let c = chips("2+2*3 https://example.com code 123456 mail a@b.co call +90 532 123 45 67 on 2026-12-24", now());
        assert!(c.len() <= MAX_CHIPS);
        assert_eq!(c[0].action, "compute");
    }

    #[test]
    fn sensitive_and_unconvertible_entities_get_no_chip() {
        assert!(chips("pay with 4111 1111 1111 1111", now()).is_empty());
        assert!(chips("it costs 25 USD", now()).is_empty());
        assert!(chips("just some words", now()).is_empty());
    }

    #[test]
    fn tracking_numbers_open_the_carrier_and_keep_the_guess_mark() {
        let c = chips("1Z999AA10123456784", now());
        assert_eq!((c[0].action, c[0].guess), ("track_package", false));
        assert!(c[0].arg.starts_with("https://www.ups.com/"));
        let c = chips("kargo takip 1234567890123", now());
        assert_eq!((c[0].action, c[0].guess), ("track_package", true));
        assert!(c[0].arg.starts_with("https://parcelsapp.com/"));
    }

    #[test]
    fn a_notification_code_is_found() {
        assert_eq!(otp_code("Bank", "Your code is 482913. Do not share it."), Some("482913".into()));
        assert_eq!(otp_code("Hello", "Lunch at noon"), None);
    }

    #[test]
    fn reminder_and_calendar_arguments() {
        assert_eq!(day_of("2026-12-05T15:00"), "2026-12-05");
        assert_eq!(day_of("15:00"), "today");
        assert_eq!(remind_at("2026-12-05T15:00"), "2026-12-05 15:00");
        assert_eq!(remind_at("2026-12-05"), "2026-12-05 09:00");
        assert_eq!(remind_at("15:00"), "15:00");
    }
}
