//! Reading QR codes and barcodes in a shot with zbarimg: the command line (no shell) and its output,
//! one `TYPE:data` record per code (data may run over several lines).
use std::ffi::OsString;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    /// zbar's symbology name: "QR-Code", "EAN-13", "CODE-128" ...
    pub kind: String,
    pub data: String,
}

impl Code {
    /// A web link (opened only after a confirm).
    pub fn link(&self) -> Option<&str> {
        let d = self.data.trim();
        let lower = d.to_ascii_lowercase();
        (lower.starts_with("https://") || lower.starts_with("http://")).then_some(d).filter(|d| !d.contains(char::is_whitespace))
    }
}

/// `zbarimg -q IMAGE`.
pub fn argv(image: &Path) -> Vec<OsString> {
    vec!["-q".into(), image.into()]
}

/// A record's start: a symbology name (capitals, digits, dashes, a plus: "QR-Code", "EAN-13",
/// "I2/5", "ISBN-10", "DataBar-Exp") and a colon.
fn record_start(line: &str) -> Option<(&str, &str)> {
    let (kind, data) = line.split_once(':')?;
    let ok = !kind.is_empty()
        && kind.len() <= 16
        && kind.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && kind.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '+' | '/'))
        // "https" would look like a name: a record never starts with a URL scheme.
        && !matches!(kind.to_ascii_lowercase().as_str(), "http" | "https" | "mailto" | "tel" | "wifi" | "geo" | "sms" | "otpauth" | "begin" | "end" | "fn" | "n" | "tel;type");
    ok.then_some((kind, data))
}

/// The codes in zbarimg's output, in order.
pub fn parse(out: &str) -> Vec<Code> {
    let mut codes: Vec<Code> = Vec::new();
    for line in out.lines() {
        match record_start(line) {
            Some((kind, data)) if KNOWN.contains(&kind) || codes.is_empty() => codes.push(Code { kind: kind.to_string(), data: data.to_string() }),
            // A newline inside the data.
            _ => {
                if let Some(c) = codes.last_mut() {
                    c.data.push('\n');
                    c.data.push_str(line);
                }
            }
        }
    }
    codes
}

/// zbar's symbology names (zbar_get_symbol_name).
const KNOWN: &[&str] = &[
    "QR-Code", "SQ-Code", "EAN-2", "EAN-5", "EAN-8", "EAN-13", "UPC-A", "UPC-E", "ISBN-10", "ISBN-13", "I2/5", "DataBar", "DataBar-Exp", "Codabar", "CODE-39", "CODE-93", "CODE-128", "PDF417",
];

/// Runs zbarimg on `image`. No codes is an empty list (zbarimg exits 4 then).
pub fn read(image: &Path) -> Result<Vec<Code>, String> {
    use std::process::{Command, Stdio};
    let out = Command::new("zbarimg").args(argv(image)).stdin(Stdio::null()).output().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "no_zbar".to_string(),
        _ => e.to_string(),
    })?;
    match out.status.code() {
        Some(0) => Ok(parse(&String::from_utf8_lossy(&out.stdout))),
        Some(4) => Ok(Vec::new()),
        _ => Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("zbarimg failed").to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_code() {
        let codes = parse("QR-Code:https://example.org/a?b=c\n");
        assert_eq!(codes, vec![Code { kind: "QR-Code".into(), data: "https://example.org/a?b=c".into() }]);
        assert_eq!(codes[0].link(), Some("https://example.org/a?b=c"));
    }

    #[test]
    fn several_codes_and_multiline_data() {
        let out = "EAN-13:5901234123457\nQR-Code:BEGIN:VCARD\nVERSION:3.0\nFN:Ada Lovelace\nTEL:+44 20 0000\nEND:VCARD\nCODE-128:ABC-123\n";
        let codes = parse(out);
        assert_eq!(codes.len(), 3);
        assert_eq!(codes[0], Code { kind: "EAN-13".into(), data: "5901234123457".into() });
        assert_eq!(codes[1].kind, "QR-Code");
        assert_eq!(codes[1].data, "BEGIN:VCARD\nVERSION:3.0\nFN:Ada Lovelace\nTEL:+44 20 0000\nEND:VCARD");
        assert_eq!(codes[1].link(), None);
        assert_eq!(codes[2], Code { kind: "CODE-128".into(), data: "ABC-123".into() });
    }

    #[test]
    fn data_lines_that_look_like_urls_stay_in_their_code() {
        let codes = parse("QR-Code:Menu\nhttps://cafe.example/menu\n");
        assert_eq!(codes.len(), 1);
        assert_eq!(codes[0].data, "Menu\nhttps://cafe.example/menu");
        assert_eq!(codes[0].link(), None);
    }

    #[test]
    fn links_only_for_web_urls() {
        let c = |d: &str| Code { kind: "QR-Code".into(), data: d.into() };
        assert_eq!(c("HTTPS://EXAMPLE.ORG").link(), Some("HTTPS://EXAMPLE.ORG"));
        assert_eq!(c("javascript:alert(1)").link(), None);
        assert_eq!(c("file:///etc/passwd").link(), None);
        assert_eq!(c("WIFI:S:home;T:WPA;P:secret;;").link(), None);
        assert_eq!(c("https://a.example/ b").link(), None);
    }

    #[test]
    fn nothing_found() {
        assert!(parse("").is_empty());
    }

    #[test]
    fn argv_is_plain() {
        assert_eq!(argv(Path::new("/x/shot.png")), vec![OsString::from("-q"), OsString::from("/x/shot.png")]);
    }
}
