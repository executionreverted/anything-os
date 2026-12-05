//! The command line:
//!   os-stt --model <file> --lang <code|auto> <recording.wav>   transcript to stdout
//!   os-stt --serve [--model <file>] [--idle <seconds>]         keep a model loaded behind a unix socket
//!   os-stt --check <model>                                     load a model to see that it works
//! and how the client builds both.
use crate::lang;
use std::path::{Path, PathBuf};

pub const USAGE: &str = "usage: os-stt --model <ggml model> --lang <code|auto> <recording.wav>\n       os-stt --serve [--model <ggml model>] [--idle <seconds>]\n       os-stt --check <ggml model>\nlanguages: en zh hi es fr ar bn pt ru ur tr de ja id, or auto";

/// A server with nothing to do exits after this long, giving its memory back.
pub const IDLE_SECS: u64 = 600;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    Once { model: PathBuf, lang: String, wav: PathBuf },
    /// `model`: loaded at once (while the user is still speaking).
    Serve { model: Option<PathBuf>, idle: u64 },
    /// Loads the model (header, vocabulary, every tensor) and says whether it works.
    Check { model: PathBuf },
    Help,
}

pub fn parse<S: AsRef<str>>(args: &[S]) -> Result<Cmd, String> {
    let (mut model, mut lang, mut wav, mut serve, mut idle, mut check) = (None, None, None, false, IDLE_SECS, false);
    let mut it = args.iter().map(AsRef::as_ref);
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().map(str::to_string).ok_or(format!("{name} needs a value"));
        match a {
            "-h" | "--help" => return Ok(Cmd::Help),
            "--serve" => serve = true,
            "--check" => check = true,
            "--model" | "-m" => model = Some(PathBuf::from(value("--model")?)),
            "--lang" | "-l" => lang = Some(value("--lang")?),
            "--idle" => idle = value("--idle")?.parse().map_err(|_| "--idle takes seconds".to_string())?,
            s if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option {s}")),
            s if wav.is_none() => wav = Some(PathBuf::from(s)),
            s => return Err(format!("unexpected argument {s}")),
        }
    }
    if check {
        if serve || lang.is_some() || idle != IDLE_SECS {
            return Err("--check takes only a model".into());
        }
        // `--check <model>` or `--check --model <model>`.
        let model = model.or(wav).ok_or("--check needs a model")?;
        return Ok(Cmd::Check { model });
    }
    if serve {
        if wav.is_some() || lang.is_some() {
            return Err("--serve takes no recording and no language (each request names its own)".into());
        }
        return Ok(Cmd::Serve { model, idle });
    }
    let model = model.ok_or("--model is required")?;
    let lang = lang.ok_or("--lang is required")?;
    if !lang::is_valid(&lang) {
        return Err(format!("--lang must be one of {}", lang::codes().join(", ")));
    }
    let wav = wav.ok_or("a recording (.wav) is required")?;
    Ok(Cmd::Once { model, lang, wav })
}

/// Arguments of a one-shot run.
pub fn once_args(model: &Path, lang: &str, wav: &Path) -> Vec<std::ffi::OsString> {
    vec!["--model".into(), model.into(), "--lang".into(), lang.into(), wav.into()]
}

/// Arguments of a server that loads `model` right away.
pub fn serve_args(model: &Path) -> Vec<std::ffi::OsString> {
    vec!["--serve".into(), "--model".into(), model.into(), "--idle".into(), IDLE_SECS.to_string().into()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(v: &[std::ffi::OsString]) -> Vec<String> {
        v.iter().map(|s| s.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn a_one_shot_run() {
        let want = Cmd::Once { model: "/m/ggml-small-q5_1.bin".into(), lang: "tr".into(), wav: "/r/a.wav".into() };
        assert_eq!(parse(&["--model", "/m/ggml-small-q5_1.bin", "--lang", "tr", "/r/a.wav"]), Ok(want.clone()));
        assert_eq!(parse(&["/r/a.wav", "-l", "tr", "-m", "/m/ggml-small-q5_1.bin"]), Ok(want));
        assert!(parse(&["--model", "m", "--lang", "xx", "a.wav"]).unwrap_err().contains("--lang must be one of en, zh"));
        assert!(parse(&["--model", "m", "--lang", "de", "a.wav"]).is_ok());
        assert!(parse(&["--model", "m", "--lang", "auto", "a.wav"]).is_ok());
        assert!(parse(&["--lang", "en", "a.wav"]).unwrap_err().contains("--model"));
        assert!(parse(&["--model", "m", "--lang", "en"]).unwrap_err().contains("recording"));
        assert!(parse(&["--model"]).unwrap_err().contains("needs a value"));
        assert!(parse(&["--model", "m", "--lang", "en", "a.wav", "b.wav"]).unwrap_err().contains("b.wav"));
        assert!(parse(&["--gpu"]).unwrap_err().contains("--gpu"));
        assert_eq!(parse(&["--help"]), Ok(Cmd::Help));
    }

    #[test]
    fn a_check() {
        assert_eq!(parse(&["--check", "/m/x.bin"]), Ok(Cmd::Check { model: "/m/x.bin".into() }));
        assert_eq!(parse(&["--check", "--model", "/m/x.bin"]), Ok(Cmd::Check { model: "/m/x.bin".into() }));
        assert!(parse(&["--check"]).is_err());
        assert!(parse(&["--check", "a.bin", "--serve"]).is_err());
    }

    #[test]
    fn a_server() {
        assert_eq!(parse(&["--serve"]), Ok(Cmd::Serve { model: None, idle: IDLE_SECS }));
        assert_eq!(parse(&["--serve", "--model", "/m/x.bin", "--idle", "30"]), Ok(Cmd::Serve { model: Some("/m/x.bin".into()), idle: 30 }));
        assert!(parse(&["--serve", "--idle", "soon"]).is_err());
        assert!(parse(&["--serve", "a.wav"]).is_err());
    }

    #[test]
    fn the_client_builds_what_the_parser_reads() {
        let (m, w) = (Path::new("/m/ggml-small-q5_1.bin"), Path::new("/run/user/1000/os/d.wav"));
        let once = strs(&once_args(m, "en", w));
        assert_eq!(once, ["--model", "/m/ggml-small-q5_1.bin", "--lang", "en", "/run/user/1000/os/d.wav"]);
        assert_eq!(parse(&once), Ok(Cmd::Once { model: m.into(), lang: "en".into(), wav: w.into() }));
        let serve = strs(&serve_args(m));
        assert_eq!(parse(&serve), Ok(Cmd::Serve { model: Some(m.into()), idle: IDLE_SECS }));
    }
}
