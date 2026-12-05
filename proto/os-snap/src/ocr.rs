//! Reading the text in a shot with tesseract: which languages (English and Turkish, plus the UI's,
//! those installed), the command line (no shell), and the text it prints, tidied.
use std::ffi::OsString;
use std::path::Path;

/// Tesseract's code for a UI language ("tr", "tr_TR.UTF-8", "de-DE" ...). None for one it lacks here.
pub fn tess_code(lang: &str) -> Option<&'static str> {
    let two: String = lang.trim().chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase();
    Some(match two.as_str() {
        "en" => "eng",
        "tr" => "tur",
        "de" => "deu",
        "fr" => "fra",
        "es" => "spa",
        "it" => "ita",
        "pt" => "por",
        "nl" => "nld",
        "pl" => "pol",
        "ru" => "rus",
        "uk" => "ukr",
        "ar" => "ara",
        "el" => "ell",
        "sv" => "swe",
        "ja" => "jpn",
        "ko" => "kor",
        "zh" => "chi_sim",
        _ => return None,
    })
}

/// The languages `tesseract --list-langs` names (its first line is a header; `osd` is not a language).
pub fn parse_langs(out: &str) -> Vec<String> {
    out.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains(' ') && !l.ends_with(':') && *l != "osd")
        .map(str::to_string)
        .collect()
}

/// The `-l` value: English, Turkish and the UI's language, in that order, without repeats, kept to
/// those installed (all of them when the list is unknown). English when none is installed.
pub fn langs(ui: Option<&str>, installed: Option<&[String]>) -> String {
    let mut want: Vec<&str> = vec!["eng", "tur"];
    if let Some(c) = ui.and_then(tess_code) {
        if !want.contains(&c) {
            want.push(c);
        }
    }
    let have: Vec<&str> = match installed {
        Some(list) => want.into_iter().filter(|w| list.iter().any(|l| l == w)).collect(),
        None => want,
    };
    if have.is_empty() {
        "eng".into()
    } else {
        have.join("+")
    }
}

/// `tesseract IMAGE stdout -l LANGS --psm 3`.
pub fn argv(image: &Path, langs: &str) -> Vec<OsString> {
    vec![image.into(), "stdout".into(), "-l".into(), langs.into(), "--psm".into(), "3".into()]
}

/// The text tesseract printed: no form feed, no trailing spaces, at most one blank line in a row,
/// nothing blank at either end.
pub fn tidy(out: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    let mut blank = 0;
    for l in out.split('\n') {
        let l = l.trim_end_matches(['\r', '\x0c', ' ', '\t']);
        let l = l.trim_start_matches('\x0c');
        if l.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
            lines.push("");
        } else {
            blank = 0;
            lines.push(l);
        }
    }
    lines.join("\n").trim_matches('\n').to_string()
}

/// Runs tesseract on `image`. The text (possibly empty), or why it could not run.
pub fn read(image: &Path, ui_lang: Option<&str>) -> Result<String, String> {
    use std::process::{Command, Stdio};
    let installed = Command::new("tesseract")
        .arg("--list-langs")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_langs(&String::from_utf8_lossy(&o.stdout)));
    let langs = langs(ui_lang, installed.as_deref());
    let out = Command::new("tesseract").args(argv(image, &langs)).stdin(Stdio::null()).output().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "no_tesseract".to_string(),
        _ => e.to_string(),
    })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().last().unwrap_or("tesseract failed").to_string());
    }
    Ok(tidy(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "List of available languages in \"/usr/share/tessdata/\" (4):\neng\nosd\nspa\ntur\n";

    #[test]
    fn list_langs_fixture() {
        assert_eq!(parse_langs(LIST), vec!["eng", "spa", "tur"]);
        assert!(parse_langs("").is_empty());
    }

    #[test]
    fn languages_wanted_and_installed() {
        let installed = parse_langs(LIST);
        assert_eq!(langs(Some("en"), Some(&installed)), "eng+tur");
        assert_eq!(langs(Some("es_ES.UTF-8"), Some(&installed)), "eng+tur+spa");
        // German is wanted but not installed.
        assert_eq!(langs(Some("de"), Some(&installed)), "eng+tur");
        // Only Turkish here.
        assert_eq!(langs(Some("tr"), Some(&["tur".to_string()])), "tur");
        // Nothing usable: English (tesseract says why).
        assert_eq!(langs(None, Some(&[])), "eng");
        // Unknown list: ask for all.
        assert_eq!(langs(Some("fr"), None), "eng+tur+fra");
    }

    #[test]
    fn argv_has_no_shell() {
        let a = argv(Path::new("/tmp/a b.png"), "eng+tur");
        assert_eq!(a, vec![OsString::from("/tmp/a b.png"), "stdout".into(), "-l".into(), "eng+tur".into(), "--psm".into(), "3".into()]);
    }

    #[test]
    fn output_fixture_is_tidied() {
        let raw = "Settings  \n\n\n\nWi-Fi   On\r\nBluetooth\n\n\x0c";
        assert_eq!(tidy(raw), "Settings\n\nWi-Fi   On\nBluetooth");
        assert_eq!(tidy("\x0c"), "");
        assert_eq!(tidy("  indented line\n"), "  indented line");
        assert_eq!(tidy("Çalışma ağı\nİstanbul\n\x0c"), "Çalışma ağı\nİstanbul");
    }
}
