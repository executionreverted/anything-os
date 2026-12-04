//! Text that must never become a memory: passwords, API keys and tokens, private keys, card numbers.
//! Simple patterns, tuned to refuse rather than to miss.
use crate::fold;

/// Words that name a secret (folded: lowercase, Turkish letters as ASCII). The Turkish ones match what
/// the user types, like the delay words in os-mcp's reminders.
const WORDS: &[&str] = &[
    "password", "passwd", "passcode", "passphrase", "api key", "api_key", "apikey", "secret key", "private key", "access token", "auth token", "bearer ",
    "cvv", "sifre", "parola",
];

/// Prefixes of well-known API keys and tokens (followed by at least 12 more characters).
const KEY_PREFIXES: &[&str] = &[
    "sk-", "sk_live_", "sk_test_", "rk_live_", "pk_live_", "ghp_", "gho_", "ghs_", "ghu_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "xoxa-", "akia", "aiza", "hf_",
    "npm_",
];

/// Why `text` looks like it holds a secret; None when it does not.
pub fn secret_reason(text: &str) -> Option<&'static str> {
    let folded = fold(text);
    if folded.contains("-----begin") {
        return Some("a private key");
    }
    if WORDS.iter().any(|w| folded.contains(w)) {
        return Some("a password or key");
    }
    for token in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '"' | '\'' | '(' | ')' | '<' | '>' | '`')) {
        let token = token.trim_end_matches(['.', ':', '!', '?']);
        let lower = token.to_ascii_lowercase();
        if KEY_PREFIXES.iter().any(|p| lower.starts_with(p) && token.len() >= p.len() + 12) {
            return Some("an API key");
        }
        if long_token(token) {
            return Some("a long token");
        }
    }
    if has_card_number(text) {
        return Some("a card number");
    }
    None
}

/// 32+ characters of base64/hex alphabet with letters and digits mixed.
fn long_token(t: &str) -> bool {
    t.len() >= 32
        && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '_' | '-'))
        && t.chars().any(|c| c.is_ascii_digit())
        && t.chars().any(|c| c.is_ascii_alphabetic())
}

/// A run of 13-19 digits (single spaces or dashes between groups allowed) that passes the Luhn check.
fn has_card_number(text: &str) -> bool {
    let mut runs: Vec<Vec<u32>> = vec![Vec::new()];
    let mut gap = false;
    for c in text.chars() {
        let run = runs.last_mut().expect("a run");
        match c.to_digit(10) {
            Some(d) => {
                run.push(d);
                gap = false;
            }
            None if (c == ' ' || c == '-') && !gap && !run.is_empty() => gap = true,
            None => {
                gap = false;
                if !run.is_empty() {
                    runs.push(Vec::new());
                }
            }
        }
    }
    runs.iter().any(|r| (13..=19).contains(&r.len()) && luhn(r))
}

fn luhn(digits: &[u32]) -> bool {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| if i % 2 == 1 { if d * 2 > 9 { d * 2 - 9 } else { d * 2 } } else { d })
        .sum();
    sum % 10 == 0
}

#[cfg(test)]
mod tests {
    use super::secret_reason;

    #[test]
    fn secrets_are_refused() {
        assert!(secret_reason("My wifi password is hunter2").is_some());
        assert!(secret_reason("Ev ağının şifresi 1234").is_some());
        assert!(secret_reason("OpenRouter key sk-or-v1-abcdef0123456789abcdef").is_some());
        assert!(secret_reason("token ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ012345").is_some());
        assert!(secret_reason("use 3f9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a").is_some());
        assert!(secret_reason("dGhpcyBpcyBhIHNlY3JldCB0b2tlbiAxMjM0NTY3OA==").is_some());
        assert!(secret_reason("Card 4111 1111 1111 1111 expires soon").is_some());
        assert!(secret_reason("card 4111-1111-1111-1111").is_some());
        assert!(secret_reason("-----BEGIN OPENSSH PRIVATE KEY-----").is_some());
    }

    #[test]
    fn ordinary_text_passes() {
        assert_eq!(secret_reason("Prefers dark themes and short replies."), None);
        assert_eq!(secret_reason("Dentist on 2026-12-05 10:30 at the clinic near the office."), None);
        assert_eq!(secret_reason("Mom's phone is +90 532 123 45 67."), None);
        assert_eq!(secret_reason("Works on https://github.com/example/project in the evenings."), None);
        // 16 digits that fail the Luhn check (an order number) are fine.
        assert_eq!(secret_reason("Order 1234 5678 9012 3456 ships Friday."), None);
        assert_eq!(secret_reason("Background prompts use free providers only."), None);
    }
}
