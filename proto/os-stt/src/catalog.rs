//! The speech models dictation can use: whisper.cpp's ggml files from the ggerganov/whisper.cpp
//! repository on Hugging Face, pinned to one commit, with the size and SHA-256 the repository lists
//! for them (its LFS pointers; the same values its X-Linked-Size / X-Linked-ETag headers carry).
//! They live in ~/.local/share/os/whisper/ and are never part of the image.
use std::path::{Path, PathBuf};

/// The repository commit the URLs are pinned to (a later change upstream cannot swap a file).
pub const HF_COMMIT: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";
const HF_REPO: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    /// The id settings.json stores ("dictation_model").
    pub id: &'static str,
    pub file: &'static str,
    /// Exact size in bytes.
    pub size: u64,
    /// SHA-256 of the file, lowercase hex.
    pub sha256: &'static str,
}

pub const MODELS: [Model; 2] = [
    // Multilingual small, 5-bit: fast enough on any CPU, good English, decent Turkish.
    Model { id: "small-q5_1", file: "ggml-small-q5_1.bin", size: 190_085_487, sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb" },
    // large-v3-turbo, 5-bit: the best Turkish; slower and about 1 GB of memory while it runs.
    Model { id: "large-v3-turbo-q5_0", file: "ggml-large-v3-turbo-q5_0.bin", size: 574_041_195, sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2" },
];

/// The recommended model (CPU friendly).
pub const DEFAULT: &str = "small-q5_1";

pub fn by_id(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.id == id)
}

/// The model a setting names; an unknown or missing value means the default.
pub fn chosen(setting: Option<&str>) -> &'static Model {
    setting.and_then(by_id).unwrap_or_else(|| by_id(DEFAULT).expect("the default is in the catalog"))
}

/// ~/.local/share/os/whisper
pub fn models_dir(home: &Path) -> PathBuf {
    home.join(".local/share/os/whisper")
}

/// Megabytes as people read them (decimal, rounded).
pub fn mb(bytes: u64) -> u64 {
    (bytes + 500_000) / 1_000_000
}

impl Model {
    pub fn url(&self) -> String {
        format!("{HF_REPO}/{HF_COMMIT}/{}", self.file)
    }

    pub fn path(&self, home: &Path) -> PathBuf {
        models_dir(home).join(self.file)
    }

    /// Where a download is written until it is verified.
    pub fn part_path(&self, home: &Path) -> PathBuf {
        models_dir(home).join(format!("{}.part", self.file))
    }

    /// The file is there with its full size (a download only gets its name once its hash matched).
    pub fn installed(&self, home: &Path) -> bool {
        std::fs::metadata(self.path(home)).is_ok_and(|m| m.is_file() && m.len() == self.size)
    }

    /// Checks a finished download: its length and its SHA-256 (lowercase hex).
    pub fn verify(&self, len: u64, sha256_hex: &str) -> Result<(), Mismatch> {
        if len != self.size {
            return Err(Mismatch::Size { want: self.size, got: len });
        }
        if !sha256_hex.eq_ignore_ascii_case(self.sha256) {
            return Err(Mismatch::Hash);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mismatch {
    Size { want: u64, got: u64 },
    Hash,
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Mismatch::Size { want, got } => write!(f, "size {got} bytes, expected {want}"),
            Mismatch::Hash => write!(f, "SHA-256 does not match"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_is_consistent() {
        assert_eq!(chosen(None).id, DEFAULT);
        assert_eq!(chosen(Some("tiny")).id, DEFAULT);
        assert_eq!(chosen(Some("large-v3-turbo-q5_0")).file, "ggml-large-v3-turbo-q5_0.bin");
        for m in MODELS {
            assert_eq!(m.file, format!("ggml-{}.bin", m.id));
            assert_eq!(m.sha256.len(), 64);
            assert!(m.sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            assert!(m.url().starts_with("https://huggingface.co/ggerganov/whisper.cpp/resolve/"));
            assert!(m.url().ends_with(m.file));
            assert!(m.url().contains(HF_COMMIT));
        }
        assert_eq!((mb(MODELS[0].size), mb(MODELS[1].size)), (190, 574));
    }

    #[test]
    fn paths_and_verification() {
        let m = chosen(None);
        let home = Path::new("/home/u");
        assert_eq!(m.path(home), Path::new("/home/u/.local/share/os/whisper/ggml-small-q5_1.bin"));
        assert_eq!(m.part_path(home), Path::new("/home/u/.local/share/os/whisper/ggml-small-q5_1.bin.part"));
        assert!(!m.installed(Path::new("/nonexistent")));
        assert_eq!(m.verify(m.size, m.sha256), Ok(()));
        assert_eq!(m.verify(m.size, &m.sha256.to_uppercase()), Ok(()));
        assert_eq!(m.verify(5, m.sha256), Err(Mismatch::Size { want: m.size, got: 5 }));
        assert_eq!(m.verify(m.size, &"0".repeat(64)), Err(Mismatch::Hash));
    }
}
