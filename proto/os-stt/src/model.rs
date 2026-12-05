//! Checks a whisper.cpp model file before anything uses it, from its first 48 bytes and its size.
//! The file is only ever read as data: it is never run, loaded as a library or handed to a shell.
//!
//! The format is whisper.cpp's ggml: a little-endian u32 magic 0x67676d6c ("ggml"), then eleven i32
//! hyper-parameters (n_vocab, n_audio_ctx, n_audio_state, n_audio_head, n_audio_layer, n_text_ctx,
//! n_text_state, n_text_head, n_text_layer, n_mels, ftype), then the vocabulary and the tensors.
//! A header that checks out does not prove the tensors are all there; `os-stt --check <file>` loads
//! the model for real (Settings runs it with a timeout when os-stt is installed).
use std::io::Read;
use std::path::Path;

const MAGIC_GGML: [u8; 4] = [0x6c, 0x6d, 0x67, 0x67];
const MAGIC_GGUF: &[u8; 4] = b"GGUF";
const HEADER: usize = 4 + 11 * 4;
/// Smaller than the smallest real model (tiny, 4-bit) by a margin.
pub const MIN_BYTES: u64 = 20_000_000;
/// Larger than the biggest (large, 32-bit float) by a margin.
pub const MAX_BYTES: u64 = 8 * 1024 * 1024 * 1024;

/// What the header says about the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub bytes: u64,
    /// False for the English-only (.en) models.
    pub multilingual: bool,
    /// tiny, base, small, medium, large or large-turbo.
    pub size_name: &'static str,
    /// f32, f16, q4_0, q5_1, q8_0 ...
    pub quant: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reject {
    Missing,
    NotAFile,
    Unreadable(String),
    TooSmall(u64),
    TooLarge(u64),
    /// A GGUF file: whisper.cpp's loader reads ggml only.
    Gguf,
    /// A web page saved instead of the model (a failed download).
    Html,
    WrongMagic,
    Truncated,
    Hparams(&'static str),
    /// The file is much smaller than a model of that size is: cut short.
    ShortForSize { size_name: &'static str, bytes: u64 },
}

impl std::fmt::Display for Reject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Reject::Missing => write!(f, "no such file"),
            Reject::NotAFile => write!(f, "this is not a file (a folder, or a device)"),
            Reject::Unreadable(e) => write!(f, "cannot read the file: {e}"),
            Reject::TooSmall(n) => write!(f, "{} MB is too small for a whisper model (at least {} MB)", n / 1_000_000, MIN_BYTES / 1_000_000),
            Reject::TooLarge(n) => write!(f, "{} GB is too large for a whisper model", n / 1_000_000_000),
            Reject::Gguf => write!(f, "a GGUF file; this whisper.cpp reads the GGML .bin models (ggml-small.bin)"),
            Reject::Html => write!(f, "a web page, not a model (the download probably failed)"),
            Reject::WrongMagic => write!(f, "not a whisper.cpp GGML model (the file does not start with \"ggml\")"),
            Reject::Truncated => write!(f, "the file ends inside its header"),
            Reject::Hparams(why) => write!(f, "not a whisper model: {why}"),
            Reject::ShortForSize { size_name, bytes } => write!(f, "{} MB is too small for a {size_name} model: the file is cut short", bytes / 1_000_000),
        }
    }
}

fn i32_at(head: &[u8], i: usize) -> i32 {
    let o = 4 + i * 4;
    i32::from_le_bytes([head[o], head[o + 1], head[o + 2], head[o + 3]])
}

fn quant(ftype: i32) -> Option<&'static str> {
    // whisper.cpp stores ftype + 1000 * (the quantization version).
    Some(match ftype.rem_euclid(1000) {
        0 => "f32",
        1 => "f16",
        2 => "q4_0",
        3 => "q4_1",
        7 => "q8_0",
        8 => "q5_0",
        9 => "q5_1",
        10 => "q2_k",
        11 => "q3_k",
        12 => "q4_k",
        13 => "q5_k",
        14 => "q6_k",
        _ => return None,
    })
}

/// (audio state, heads, layers, name, the least bytes a complete file has even at 4 bits).
const SIZES: [(i32, i32, i32, &str, u64); 5] = [
    (384, 6, 4, "tiny", 20_000_000),
    (512, 8, 6, "base", 35_000_000),
    (768, 12, 12, "small", 100_000_000),
    (1024, 16, 24, "medium", 300_000_000),
    (1280, 20, 32, "large", 300_000_000),
];

/// Judges the first bytes of a file and its length.
pub fn parse_header(head: &[u8], len: u64) -> Result<Info, Reject> {
    if len < MIN_BYTES {
        return Err(Reject::TooSmall(len));
    }
    if len > MAX_BYTES {
        return Err(Reject::TooLarge(len));
    }
    if head.len() >= 4 && &head[..4] == MAGIC_GGUF {
        return Err(Reject::Gguf);
    }
    if head.len() >= 5 && (head[..5].eq_ignore_ascii_case(b"<!doc") || head[..5].eq_ignore_ascii_case(b"<html")) {
        return Err(Reject::Html);
    }
    if head.len() < 4 || head[..4] != MAGIC_GGML {
        return Err(Reject::WrongMagic);
    }
    if head.len() < HEADER {
        return Err(Reject::Truncated);
    }
    let h = |i| i32_at(head, i);
    let (n_vocab, audio_ctx, state, heads, layers, text_ctx, text_state, text_layers, mels, ftype) = (h(0), h(1), h(2), h(3), h(4), h(5), h(6), h(8), h(9), h(10));
    let multilingual = match n_vocab {
        51864 => false,
        51865 | 51866 => true,
        _ => return Err(Reject::Hparams("the vocabulary size is not whisper's")),
    };
    if audio_ctx != 1500 || text_ctx != 448 {
        return Err(Reject::Hparams("the context lengths are not whisper's (1500 and 448)"));
    }
    let Some(&(_, _, _, size_name, least)) = SIZES.iter().find(|s| (s.0, s.1, s.2) == (state, heads, layers)) else {
        return Err(Reject::Hparams("the encoder size is none of whisper's"));
    };
    if text_state != state || !(1..=32).contains(&text_layers) {
        return Err(Reject::Hparams("the decoder does not match the encoder"));
    }
    if mels != 80 && mels != 128 {
        return Err(Reject::Hparams("the mel bank is not 80 or 128 bands"));
    }
    let Some(quant) = quant(ftype) else {
        return Err(Reject::Hparams("an unknown quantization"));
    };
    if len < least {
        return Err(Reject::ShortForSize { size_name, bytes: len });
    }
    let size_name = if size_name == "large" && text_layers == 4 { "large-turbo" } else { size_name };
    Ok(Info { bytes: len, multilingual, size_name, quant })
}

/// Opens `path`, reads its first bytes and judges them. Reads 48 bytes, never the whole file.
pub fn inspect(path: &Path) -> Result<Info, Reject> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Reject::Missing),
        Err(e) => return Err(Reject::Unreadable(e.to_string())),
    };
    if !meta.is_file() {
        return Err(Reject::NotAFile);
    }
    let mut head = Vec::with_capacity(HEADER);
    std::fs::File::open(path).and_then(|f| f.take(HEADER as u64).read_to_end(&mut head)).map_err(|e| Reject::Unreadable(e.to_string()))?;
    parse_header(&head, meta.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A header: (n_vocab, state, heads, layers, text layers, ftype).
    fn header(vocab: i32, state: i32, heads: i32, layers: i32, text_layers: i32, ftype: i32) -> Vec<u8> {
        let mut b = MAGIC_GGML.to_vec();
        for v in [vocab, 1500, state, heads, layers, 448, state, heads, text_layers, 80, ftype] {
            b.extend(v.to_le_bytes());
        }
        b
    }

    /// A sparse file of `len` bytes that starts with `head`.
    fn file(name: &str, head: &[u8], len: u64) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("os-stt-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(head).unwrap();
        f.set_len(len).unwrap();
        path
    }

    #[test]
    fn a_good_file_is_described() {
        let p = file("tiny.bin", &header(51865, 384, 6, 4, 4, 9), 32_000_000);
        assert_eq!(inspect(&p), Ok(Info { bytes: 32_000_000, multilingual: true, size_name: "tiny", quant: "q5_1" }));
        let p = file("small-en.bin", &header(51864, 768, 12, 12, 12, 1), 487_000_000);
        assert_eq!(inspect(&p).map(|i| (i.multilingual, i.size_name, i.quant)), Ok((false, "small", "f16")));
        // The quantization version rides on ftype.
        assert_eq!(inspect(&file("q.bin", &header(51865, 768, 12, 12, 12, 2009), 190_000_000)).map(|i| i.quant), Ok("q5_1"));
        // large-v3-turbo: a large encoder with a four-layer decoder and 128 mel bands.
        let mut turbo = header(51866, 1280, 20, 32, 4, 8);
        turbo[4 + 9 * 4..4 + 10 * 4].copy_from_slice(&128i32.to_le_bytes());
        assert_eq!(inspect(&file("turbo.bin", &turbo, 574_000_000)).map(|i| (i.multilingual, i.size_name)), Ok((true, "large-turbo")));
    }

    #[test]
    fn a_wrong_magic_is_named() {
        let mut bad = header(51865, 384, 6, 4, 4, 9);
        bad[0] = b'X';
        assert_eq!(inspect(&file("magic.bin", &bad, 32_000_000)), Err(Reject::WrongMagic));
        assert_eq!(inspect(&file("gguf.bin", b"GGUF\x03\0\0\0", 32_000_000)), Err(Reject::Gguf));
        assert_eq!(inspect(&file("page.bin", b"<!DOCTYPE html><html>", 32_000_000)), Err(Reject::Html));
        assert_eq!(inspect(&file("zip.bin", b"PK\x03\x04", 32_000_000)), Err(Reject::WrongMagic));
    }

    #[test]
    fn truncated_files_are_refused() {
        // Ends inside the header.
        assert_eq!(parse_header(&header(51865, 384, 6, 4, 4, 9)[..20], 32_000_000), Err(Reject::Truncated));
        // Too small to be any model.
        assert_eq!(inspect(&file("tiny-file.bin", &header(51865, 384, 6, 4, 4, 9), 1000)), Err(Reject::TooSmall(1000)));
        // A medium header on a file cut at 150 MB.
        assert_eq!(inspect(&file("cut.bin", &header(51865, 1024, 16, 24, 24, 1), 150_000_000)), Err(Reject::ShortForSize { size_name: "medium", bytes: 150_000_000 }));
        assert_eq!(parse_header(&header(51865, 384, 6, 4, 4, 9), MAX_BYTES + 1), Err(Reject::TooLarge(MAX_BYTES + 1)));
    }

    #[test]
    fn nonsense_hyper_parameters_are_refused() {
        for (h, why) in [
            (header(1234, 384, 6, 4, 4, 9), "vocabulary"),
            (header(51865, 400, 6, 4, 4, 9), "encoder size"),
            (header(51865, 384, 6, 4, 0, 9), "decoder"),
            (header(51865, 384, 6, 4, 4, 77), "quantization"),
        ] {
            match parse_header(&h, 32_000_000) {
                Err(Reject::Hparams(w)) => assert!(w.contains(why), "{w}"),
                other => panic!("{why}: {other:?}"),
            }
        }
    }

    #[test]
    fn missing_folders_and_unreadable_files() {
        let dir = std::env::temp_dir().join(format!("os-stt-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(inspect(&dir), Err(Reject::NotAFile));
        assert_eq!(inspect(&dir.join("nope.bin")), Err(Reject::Missing));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let p = file("locked.bin", &header(51865, 384, 6, 4, 4, 9), 32_000_000);
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
            // root reads anything: only judge when the open really fails.
            if std::fs::File::open(&p).is_err() {
                assert!(matches!(inspect(&p), Err(Reject::Unreadable(_))));
            }
        }
    }

    #[test]
    fn every_reason_reads_as_a_sentence() {
        for r in [Reject::Missing, Reject::NotAFile, Reject::Gguf, Reject::Html, Reject::WrongMagic, Reject::Truncated, Reject::TooSmall(5), Reject::Hparams("x")] {
            assert!(r.to_string().len() > 10, "{r:?}");
        }
    }
}
