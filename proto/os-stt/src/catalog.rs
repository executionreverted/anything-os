//! The speech models dictation can use: whisper.cpp's ggml files from the ggerganov/whisper.cpp
//! repository on Hugging Face, pinned to one commit, with the size and SHA-256 the repository lists
//! for them (its LFS pointers; the same values its X-Linked-Size / X-Linked-ETag headers carry).
//! They live in ~/.local/share/os/whisper/ and are never part of the image.
//!
//! All are 5-bit quantized (q5_0 / q5_1): about a third of the 16-bit size for almost the same
//! accuracy, which matters on a USB stick. The English-only (.en) models are a little better at
//! English than the multilingual ones of the same size; every other language needs a multilingual one.
use crate::lang;
use std::path::{Path, PathBuf};

/// The repository commit the URLs are pinned to (a later change upstream cannot swap a file).
pub const HF_COMMIT: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";
const HF_REPO: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Tiny,
    Base,
    Small,
    Medium,
    LargeTurbo,
}

/// How fast a model transcribes on an ordinary CPU, fastest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Speed {
    Fastest,
    Fast,
    Medium,
    Slow,
}

/// How well it hears, least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Accuracy {
    Basic,
    Fair,
    Good,
    Better,
    Best,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    /// The id settings.json stores ("dictation_model").
    pub id: &'static str,
    pub file: &'static str,
    /// Exact size in bytes.
    pub size: u64,
    /// SHA-256 of the file, lowercase hex.
    pub sha256: &'static str,
    pub family: Family,
    /// An .en model: English only.
    pub english_only: bool,
}

const fn m(id: &'static str, file: &'static str, size: u64, sha256: &'static str, family: Family, english_only: bool) -> Model {
    Model { id, file, size, sha256, family, english_only }
}

pub const MODELS: [Model; 9] = [
    m("tiny.en-q5_1", "ggml-tiny.en-q5_1.bin", 32_166_155, "c77c5766f1cef09b6b7d47f21b546cbddd4157886b3b5d6d4f709e91e66c7c2b", Family::Tiny, true),
    m("tiny-q5_1", "ggml-tiny-q5_1.bin", 32_152_673, "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7", Family::Tiny, false),
    m("base.en-q5_1", "ggml-base.en-q5_1.bin", 59_721_011, "4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f", Family::Base, true),
    m("base-q5_1", "ggml-base-q5_1.bin", 59_707_625, "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898", Family::Base, false),
    m("small.en-q5_1", "ggml-small.en-q5_1.bin", 190_098_681, "bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30", Family::Small, true),
    m("small-q5_1", "ggml-small-q5_1.bin", 190_085_487, "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb", Family::Small, false),
    m("medium.en-q5_0", "ggml-medium.en-q5_0.bin", 539_225_533, "76733e26ad8fe1c7a5bf7531a9d41917b2adc0f20f2e4f5531688a8c6cd88eb0", Family::Medium, true),
    m("medium-q5_0", "ggml-medium-q5_0.bin", 539_212_467, "19fea4b380c3a618ec4723c3eef2eb785ffba0d0538cf43f8f235e7b3b34220f", Family::Medium, false),
    m("large-v3-turbo-q5_0", "ggml-large-v3-turbo-q5_0.bin", 574_041_195, "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2", Family::LargeTurbo, false),
];

/// The model used when nothing is chosen: multilingual, fast enough on any CPU.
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
        verify(self.size, self.sha256, len, sha256_hex)
    }

    pub fn speed(&self) -> Speed {
        match self.family {
            Family::Tiny => Speed::Fastest,
            Family::Base => Speed::Fast,
            Family::Small | Family::LargeTurbo => Speed::Medium,
            Family::Medium => Speed::Slow,
        }
    }

    pub fn accuracy(&self) -> Accuracy {
        match self.family {
            Family::Tiny => Accuracy::Basic,
            Family::Base => Accuracy::Fair,
            Family::Small => Accuracy::Good,
            Family::Medium => Accuracy::Better,
            Family::LargeTurbo => Accuracy::Best,
        }
    }

    /// Whether it can transcribe `language` ("auto" needs a multilingual model, so does anything but English).
    pub fn speaks(&self, language: &str) -> bool {
        !self.english_only || language == "en"
    }
}

/// Length and SHA-256 against what is expected.
pub fn verify(want_len: u64, want_sha256: &str, len: u64, sha256_hex: &str) -> Result<(), Mismatch> {
    if len != want_len {
        return Err(Mismatch::Size { want: want_len, got: len });
    }
    if !sha256_hex.eq_ignore_ascii_case(want_sha256) {
        return Err(Mismatch::Hash);
    }
    Ok(())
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

/// How much machine there is to run a model on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// Turbo mode, two cores or less, or under 4 GB of memory: tiny or base.
    Slow,
    /// Most machines: small.
    Normal,
    /// Eight cores and 16 GB: the large-v3-turbo model.
    Strong,
}

impl Tier {
    /// `turbo`: the performance mode the user chose for an old machine. Zero cores or memory: unknown.
    pub fn detect(turbo: bool, cores: usize, ram_mib: u64) -> Tier {
        let known_small = (cores != 0 && cores <= 2) || (ram_mib != 0 && ram_mib < 4096);
        if turbo || known_small {
            Tier::Slow
        } else if cores >= 8 && ram_mib >= 15_000 {
            Tier::Strong
        } else {
            Tier::Normal
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Tier::Slow => "slow",
            Tier::Normal => "normal",
            Tier::Strong => "strong",
        }
    }
}

/// This machine's cores and memory (MiB; 0 when /proc/meminfo is not there).
pub fn machine() -> (usize, u64) {
    let ram = std::fs::read_to_string("/proc/meminfo").ok().and_then(|t| meminfo_mib(&t)).unwrap_or(0);
    (std::thread::available_parallelism().map_or(0, |n| n.get()), ram)
}

fn meminfo_mib(text: &str) -> Option<u64> {
    let kb: u64 = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kb / 1024)
}

fn model(id: &str) -> &'static Model {
    by_id(id).expect("the suggestion is in the catalog")
}

/// The model to suggest for a language on a machine: English-only (.en) for English, the multilingual
/// one of the right size for everything else (and for "auto"). Tiny and base are poor at the languages
/// marked hard, so those start at small.
pub fn suggest(language: &str, tier: Tier) -> &'static Model {
    let english = language == "en";
    let hard = lang::find(language).is_some_and(|l| l.hard);
    model(match (tier, english) {
        (Tier::Slow, true) => "base.en-q5_1",
        (Tier::Slow, false) if hard => "small-q5_1",
        (Tier::Slow, false) => "base-q5_1",
        (Tier::Normal, true) => "small.en-q5_1",
        (Tier::Normal, false) => "small-q5_1",
        (Tier::Strong, _) => "large-v3-turbo-q5_0",
    })
}

/// The models worth listing for a language, smallest first: the English-only ones plus large-v3-turbo
/// for English; the multilingual ones for every other language and for "auto".
pub fn candidates(language: &str) -> Vec<&'static Model> {
    let english = language == "en";
    MODELS.iter().filter(|m| if english { m.english_only || m.family == Family::LargeTurbo } else { !m.english_only }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_is_consistent() {
        assert_eq!(chosen(None).id, DEFAULT);
        assert_eq!(chosen(Some("custom")).id, DEFAULT);
        assert_eq!(chosen(Some("large-v3-turbo-q5_0")).file, "ggml-large-v3-turbo-q5_0.bin");
        for m in MODELS {
            assert_eq!(m.file, format!("ggml-{}.bin", m.id));
            assert_eq!(m.sha256.len(), 64, "{}", m.id);
            assert!(m.sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{}", m.id);
            assert!(m.url().starts_with("https://huggingface.co/ggerganov/whisper.cpp/resolve/"));
            assert!(m.url().ends_with(m.file));
            assert!(m.url().contains(HF_COMMIT));
            // A real model: never below what the validator accepts, and the .en marker matches the id.
            assert!(m.size >= crate::model::MIN_BYTES, "{}", m.id);
            assert_eq!(m.english_only, m.id.contains(".en-"), "{}", m.id);
            assert!(by_id(m.id).is_some());
        }
        let mut ids: Vec<&str> = MODELS.iter().map(|m| m.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), MODELS.len(), "ids are unique");
        assert_eq!((mb(by_id("small-q5_1").unwrap().size), mb(by_id("large-v3-turbo-q5_0").unwrap().size)), (190, 574));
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

    #[test]
    fn a_language_gets_the_model_for_its_machine() {
        use Tier::*;
        let id = |l, t| suggest(l, t).id;
        // English: the English-only models.
        assert_eq!((id("en", Slow), id("en", Normal), id("en", Strong)), ("base.en-q5_1", "small.en-q5_1", "large-v3-turbo-q5_0"));
        // Other languages: multilingual models.
        assert_eq!((id("tr", Slow), id("tr", Normal), id("tr", Strong)), ("base-q5_1", "small-q5_1", "large-v3-turbo-q5_0"));
        assert_eq!(id("auto", Slow), "base-q5_1");
        // Tiny and base cannot do these: slow machines start at small.
        for l in ["hi", "ar", "bn", "ur"] {
            assert_eq!(id(l, Slow), "small-q5_1", "{l}");
        }
        // Whatever is suggested can speak the language, and is one of the listed candidates.
        for l in lang::codes() {
            for t in [Slow, Normal, Strong] {
                let s = suggest(l, t);
                assert!(s.speaks(l), "{l} {t:?}");
                assert!(candidates(l).contains(&s), "{l} {t:?}");
            }
        }
        // Medium is never the first suggestion, only large-v3-turbo on strong machines.
        assert!(!MODELS.iter().any(|m| m.family == Family::Medium && lang::codes().iter().any(|l| suggest(l, Strong) == m)));
    }

    #[test]
    fn candidates_follow_the_language() {
        let ids = |l| candidates(l).iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids("en"), ["tiny.en-q5_1", "base.en-q5_1", "small.en-q5_1", "medium.en-q5_0", "large-v3-turbo-q5_0"]);
        assert_eq!(ids("tr"), ["tiny-q5_1", "base-q5_1", "small-q5_1", "medium-q5_0", "large-v3-turbo-q5_0"]);
        assert_eq!(ids("auto"), ids("de"));
        assert!(by_id("tiny.en-q5_1").unwrap().speaks("en") && !by_id("tiny.en-q5_1").unwrap().speaks("tr") && !by_id("tiny.en-q5_1").unwrap().speaks("auto"));
        assert!(by_id("small-q5_1").unwrap().speaks("auto"));
    }

    #[test]
    fn the_machine_picks_the_tier() {
        use Tier::*;
        assert_eq!(Tier::detect(true, 16, 64_000), Slow);
        assert_eq!(Tier::detect(false, 2, 16_000), Slow);
        assert_eq!(Tier::detect(false, 8, 3_000), Slow);
        assert_eq!(Tier::detect(false, 4, 8_000), Normal);
        assert_eq!(Tier::detect(false, 0, 0), Normal);
        assert_eq!(Tier::detect(false, 8, 16_000), Strong);
        assert_eq!(Tier::detect(false, 16, 8_000), Normal);
        assert_eq!(meminfo_mib("MemTotal:       16318036 kB\nMemFree: 1 kB\n"), Some(15935));
        assert_eq!(meminfo_mib("nothing"), None);
    }

    #[test]
    fn hints_grow_with_the_model() {
        let (tiny, small, turbo) = (by_id("tiny-q5_1").unwrap(), by_id("small-q5_1").unwrap(), by_id("large-v3-turbo-q5_0").unwrap());
        assert!(tiny.speed() < small.speed() && tiny.accuracy() < small.accuracy() && small.accuracy() < turbo.accuracy());
    }
}
