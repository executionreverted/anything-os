//! The server's protocol: one request line, one reply line, then the connection closes.
//!   request  "stt1\t<lang>\t<model path>\t<recording path>\n"
//!   reply    "ok\t<text>\n" or "err\t<reason>\n"
//! The socket is $XDG_RUNTIME_DIR/os/stt.sock (only its user can reach that directory; the socket
//! itself is 0600 too). The recording travels as a path, never as bytes.
use std::path::{Path, PathBuf};

const MAGIC: &str = "stt1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub lang: String,
    pub model: PathBuf,
    pub wav: PathBuf,
}

/// $XDG_RUNTIME_DIR/os/stt.sock (~/.cache/os/stt.sock without a runtime directory).
pub fn socket_path(runtime_dir: Option<&Path>, home: &Path) -> PathBuf {
    runtime_dir.map(Path::to_path_buf).unwrap_or_else(|| home.join(".cache")).join("os/stt.sock")
}

/// The socket for this process's environment.
pub fn socket() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    socket_path(runtime.as_deref(), &home)
}

fn field(p: &Path) -> Option<&str> {
    p.to_str().filter(|s| !s.is_empty() && !s.contains(['\t', '\n', '\r']))
}

impl Request {
    /// The line to send; None when a path cannot travel in one (not UTF-8, or a tab or newline in it).
    pub fn line(&self) -> Option<String> {
        if !crate::args::LANGS.contains(&self.lang.as_str()) {
            return None;
        }
        Some(format!("{MAGIC}\t{}\t{}\t{}\n", self.lang, field(&self.model)?, field(&self.wav)?))
    }

    pub fn parse(line: &str) -> Option<Request> {
        let mut parts = line.trim_end_matches(['\n', '\r']).split('\t');
        if parts.next()? != MAGIC {
            return None;
        }
        let (lang, model, wav) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() || !crate::args::LANGS.contains(&lang) || model.is_empty() || wav.is_empty() {
            return None;
        }
        Some(Request { lang: lang.into(), model: model.into(), wav: wav.into() })
    }
}

/// One line, whatever the text holds.
fn flat(s: &str) -> String {
    s.split(['\n', '\r', '\t']).map(str::trim).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")
}

pub fn reply_line(r: &Result<String, String>) -> String {
    match r {
        Ok(text) => format!("ok\t{}\n", flat(text)),
        Err(e) => format!("err\t{}\n", flat(e)),
    }
}

pub fn parse_reply(line: &str) -> Result<String, String> {
    let line = line.trim_end_matches(['\n', '\r']);
    match line.split_once('\t') {
        Some(("ok", text)) => Ok(text.to_string()),
        Some(("err", e)) => Err(e.to_string()),
        _ if line == "ok" => Ok(String::new()),
        _ => Err(format!("bad reply from os-stt: {:?}", line.chars().take(80).collect::<String>())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip() {
        let r = Request { lang: "tr".into(), model: "/h/.local/share/os/whisper/ggml-small-q5_1.bin".into(), wav: "/run/user/1000/os/dictation-1-2.wav".into() };
        let line = r.line().unwrap();
        assert!(line.starts_with("stt1\ttr\t/h/") && line.ends_with(".wav\n"));
        assert_eq!(Request::parse(&line), Some(r.clone()));
        assert_eq!(Request { wav: "/a\tb.wav".into(), ..r.clone() }.line(), None);
        assert_eq!(Request { lang: "de".into(), ..r.clone() }.line(), None);
        assert_eq!(Request::parse("stt2\ttr\t/m\t/w\n"), None);
        assert_eq!(Request::parse("stt1\ttr\t/m\n"), None);
        assert_eq!(Request::parse("stt1\ttr\t/m\t/w\textra\n"), None);
        assert_eq!(Request::parse(""), None);
    }

    #[test]
    fn replies_round_trip_on_one_line() {
        assert_eq!(reply_line(&Ok(" Merhaba\ndünya ".into())), "ok\tMerhaba dünya\n");
        assert_eq!(parse_reply(&reply_line(&Ok("a\tb".into()))), Ok("a b".into()));
        assert_eq!(parse_reply(&reply_line(&Err("no model".into()))), Err("no model".into()));
        assert_eq!(parse_reply("ok\n"), Ok(String::new()));
        assert!(parse_reply("").is_err());
    }

    #[test]
    fn the_socket_is_in_the_runtime_dir() {
        assert_eq!(socket_path(Some(Path::new("/run/user/1000")), Path::new("/h")), Path::new("/run/user/1000/os/stt.sock"));
        assert_eq!(socket_path(None, Path::new("/h")), Path::new("/h/.cache/os/stt.sock"));
    }
}
