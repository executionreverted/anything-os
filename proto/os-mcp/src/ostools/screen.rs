//! The screen and the clipboard: see_screen (asks), clipboard_read (asks; secrets redacted),
//! clipboard_write (visible: the caption shows COPIED with the first 40 characters for 4 s).
use super::cmd::run;
use crate::paths::runtime_dir;
use crate::registry::{object, ok, Image, Outcome, Reply, Tool};
use crate::inbox;
use base64::Engine;
use serde_json::{json, Value};
use std::io::Write;

const SCREEN_MAX_W: u32 = 1280;
const CLIPBOARD_MAX: usize = 8000;

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "see_screen",
        describe: || {
            "Captures the whole screen as an image you can look at (the user is asked first; the image goes to the \
             model provider). Use it only when the user wants you to see something on screen."
                .into()
        },
        schema: || object(json!({}), &[]),
        run: see_screen,
    },
    Tool {
        name: "clipboard_read",
        describe: || "Reads the text on the clipboard (the user is asked first). Secrets in it are redacted.".into(),
        schema: || object(json!({}), &[]),
        run: clipboard_read,
    },
    Tool {
        name: "clipboard_write",
        describe: || "Copies text to the clipboard. The user sees COPIED with the start of the text.".into(),
        schema: || object(json!({ "text": { "type": "string" } }), &["text"]),
        run: clipboard_write,
    },
];

/// The screen is locked: this user's hyprlock runs.
fn locked() -> bool {
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata("/proc/self").map(|m| m.uid().to_string()).unwrap_or_default();
    !uid.is_empty() && run("pgrep", &["-u", &uid, "-x", "hyprlock"]).is_ok()
}

fn see_screen(_: &Value) -> Outcome {
    if locked() {
        return Err("The screen is locked; nothing is captured while it is.".into());
    }
    let path = runtime_dir().join("see-screen.png");
    run("grim", &[&path.to_string_lossy()])?;
    let img = image::open(&path).map_err(|e| format!("could not read the capture: {e}"))?;
    let _ = std::fs::remove_file(&path);
    let img = if img.width() > SCREEN_MAX_W { img.resize(SCREEN_MAX_W, u32::MAX, image::imageops::FilterType::Triangle) } else { img };
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(Reply {
        text: format!("Screen captured ({}x{}).", img.width(), img.height()),
        image: Some(Image { base64: base64::engine::general_purpose::STANDARD.encode(&png), mime: "image/png" }),
    })
}

fn clipboard_read(_: &Value) -> Outcome {
    let text = run("wl-paste", &["--no-newline", "--type", "text"]).map_err(|e| if e.is_empty() { "The clipboard is empty.".into() } else { e })?;
    let mut text = redact(&text);
    if text.chars().count() > CLIPBOARD_MAX {
        text = text.chars().take(CLIPBOARD_MAX).collect::<String>() + " [cut]";
    }
    ok(if text.is_empty() { "The clipboard is empty.".into() } else { text })
}

fn clipboard_write(args: &Value) -> Outcome {
    let text = args["text"].as_str().unwrap_or("");
    if text.is_empty() {
        return Err("text is empty".into());
    }
    let mut child = std::process::Command::new("wl-copy")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| "wl-copy is not installed on this system.".to_string())?;
    child.stdin.take().ok_or("wl-copy has no stdin")?.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("wl-copy failed".into());
    }
    let shown: String = redact(text).chars().take(40).collect();
    inbox::send(&format!("/notify {}", json!({ "kind": "copied", "text": shown })))?;
    ok(format!("Copied {} characters to the clipboard.", text.chars().count()))
}

/// Replaces secret-looking tokens with `[REDACTED n chars]`: known key prefixes, JWTs, and long high-entropy strings.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut token = String::new();
    let flush = |token: &mut String, out: &mut String| {
        if is_secret(token) {
            out.push_str(&format!("[REDACTED {} chars]", token.chars().count()));
        } else {
            out.push_str(token);
        }
        token.clear();
    };
    for c in text.chars() {
        if c.is_whitespace() || "\"'`,;()[]{}<>".contains(c) {
            flush(&mut token, &mut out);
            out.push(c);
        } else {
            token.push(c);
        }
    }
    flush(&mut token, &mut out);
    out
}

fn is_secret(token: &str) -> bool {
    // "KEY=value" and "key:value": judge the value.
    let value = token.rsplit(['=', ':']).next().unwrap_or(token);
    const PREFIXES: &[&str] = &["sk-", "ghp_", "gho_", "ghs_", "github_pat_", "AKIA", "xoxb-", "xoxp-", "glpat-", "AIza"];
    if PREFIXES.iter().any(|p| value.starts_with(p) && value.len() >= p.len() + 8) {
        return true;
    }
    let parts: Vec<&str> = value.split('.').collect();
    if value.starts_with("eyJ") && parts.len() == 3 && parts.iter().all(|p| p.len() >= 4) {
        return true;
    }
    value.chars().count() > 20 && !value.contains('/') && entropy(value) > 3.5 && classes(value) >= 3
}

fn entropy(s: &str) -> f64 {
    let mut counts = std::collections::HashMap::new();
    for c in s.chars() {
        *counts.entry(c).or_insert(0usize) += 1;
    }
    let n = s.chars().count() as f64;
    counts.values().map(|&c| c as f64 / n).map(|p| -p * p.log2()).sum()
}

/// How many of lowercase, uppercase, digits and symbols appear.
fn classes(s: &str) -> usize {
    [s.chars().any(|c| c.is_ascii_lowercase()), s.chars().any(|c| c.is_ascii_uppercase()), s.chars().any(|c| c.is_ascii_digit()), s.chars().any(|c| !c.is_alphanumeric())]
        .iter()
        .filter(|b| **b)
        .count()
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn redacts_secrets_only() {
        let out = redact("key sk-abcdef1234567890XYZ and OPENAI_API_KEY=sk-proj-9f8e7d6c5b4a3a2b1c0d");
        assert!(!out.contains("sk-"), "{out}");
        assert!(out.contains("[REDACTED"));
        assert_eq!(redact("buy milk and eggs tomorrow"), "buy milk and eggs tomorrow");
        assert_eq!(redact("https://example.com/some/long/path/to/a/page"), "https://example.com/some/long/path/to/a/page");
        assert!(redact("token eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.abcdEFGHijkl").contains("[REDACTED"));
        assert!(redact("Kx9#mP2$vL8@qR5&wT3!zY7").contains("[REDACTED"));
    }
}
