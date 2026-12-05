//! What a file is, for the type breakdown: by its name (the extension, a package's double suffix) and
//! by where it lives (anything under a cache folder is a cache, whatever its extension).

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Kind {
    Video = 0,
    Image,
    Audio,
    Document,
    Code,
    Archive,
    Package,
    Cache,
    Other,
}

pub const KINDS: usize = 9;

impl Kind {
    pub const ALL: [Kind; KINDS] = [Kind::Video, Kind::Image, Kind::Audio, Kind::Document, Kind::Code, Kind::Archive, Kind::Package, Kind::Cache, Kind::Other];

    pub fn from_u8(v: u8) -> Kind {
        Kind::ALL.get(v as usize).copied().unwrap_or(Kind::Other)
    }

    /// The i18n key of its name.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Video => "k_video",
            Kind::Image => "k_image",
            Kind::Audio => "k_audio",
            Kind::Document => "k_document",
            Kind::Code => "k_code",
            Kind::Archive => "k_archive",
            Kind::Package => "k_package",
            Kind::Cache => "k_cache",
            Kind::Other => "k_other",
        }
    }

    /// For the agent's summary.
    pub fn english(self) -> &'static str {
        match self {
            Kind::Video => "video",
            Kind::Image => "images",
            Kind::Audio => "audio",
            Kind::Document => "documents",
            Kind::Code => "code",
            Kind::Archive => "archives",
            Kind::Package => "packages",
            Kind::Cache => "caches",
            Kind::Other => "other",
        }
    }
}

/// Is a folder of this name a cache (its whole subtree counts as cache)?
pub fn is_cache_dir(name: &str) -> bool {
    matches!(name, ".cache" | "cache" | "Cache" | "caches" | "Caches" | "_cacache" | "CachedData" | "GPUCache" | "Code Cache" | "ShaderCache" | "__pycache__")
}

/// A file's kind from its name. `in_cache`: some ancestor folder is a cache.
pub fn classify(name: &str, in_cache: bool) -> Kind {
    let lower = name.to_ascii_lowercase();
    // Packages first: their names end in an archive suffix.
    if lower.ends_with(".pkg.tar.zst") || lower.ends_with(".pkg.tar.xz") || lower.ends_with(".pkg.tar.gz") || lower.ends_with(".pkg.tar") {
        return Kind::Package;
    }
    if in_cache {
        return Kind::Cache;
    }
    if lower.ends_with(".tar.gz") || lower.ends_with(".tar.xz") || lower.ends_with(".tar.zst") || lower.ends_with(".tar.bz2") {
        return Kind::Archive;
    }
    let ext = match lower.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext,
        _ => return Kind::Other,
    };
    match ext {
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "wmv" | "flv" | "mpg" | "mpeg" | "m2ts" | "3gp" | "ogv" => Kind::Video,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg" | "heic" | "heif" | "avif" | "raw" | "cr2" | "nef" | "arw" | "dng" | "psd" | "xcf" | "ico" | "kra" => Kind::Image,
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" | "aac" | "wma" | "aiff" | "alac" => Kind::Audio,
        "pdf" | "epub" | "doc" | "docx" | "odt" | "xls" | "xlsx" | "ods" | "ppt" | "pptx" | "odp" | "md" | "txt" | "rtf" | "tex" | "csv" | "djvu" => Kind::Document,
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "h" | "cc" | "cpp" | "hpp" | "go" | "java" | "kt" | "swift" | "rb" | "php" | "lua" | "sh" | "zsh" | "fish" | "toml" | "json"
        | "yaml" | "yml" | "html" | "css" | "scss" | "vue" | "svelte" | "zig" | "hs" | "ml" | "ex" | "exs" | "cs" | "dart" | "sql" | "rlib" | "rmeta" | "o" | "a" | "so" | "d" | "wasm"
        | "pyc" | "class" | "jar" => Kind::Code,
        "zip" | "tar" | "gz" | "tgz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "lz4" | "lzma" | "cab" | "iso" | "img" | "qcow2" | "vdi" | "vmdk" | "dmg" => Kind::Archive,
        "deb" | "rpm" | "appimage" | "flatpak" | "snap" | "apk" | "msi" | "whl" | "crate" | "gem" | "nupkg" => Kind::Package,
        _ => Kind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_classify_by_extension() {
        assert_eq!(classify("holiday.MKV", false), Kind::Video);
        assert_eq!(classify("IMG_0001.jpeg", false), Kind::Image);
        assert_eq!(classify("song.flac", false), Kind::Audio);
        assert_eq!(classify("paper.pdf", false), Kind::Document);
        assert_eq!(classify("main.rs", false), Kind::Code);
        assert_eq!(classify("libfoo-1a2b.rlib", false), Kind::Code);
        assert_eq!(classify("backup.tar.zst", false), Kind::Archive);
        assert_eq!(classify("disk.qcow2", false), Kind::Archive);
        assert_eq!(classify("app.AppImage", false), Kind::Package);
        assert_eq!(classify("README", false), Kind::Other);
        assert_eq!(classify(".bashrc", false), Kind::Other, "a dotfile has no extension");
    }

    #[test]
    fn packages_win_over_archives_and_caches_over_the_rest() {
        assert_eq!(classify("linux-6.12.1-1-x86_64.pkg.tar.zst", false), Kind::Package);
        assert_eq!(classify("linux-6.12.1-1-x86_64.pkg.tar.zst", true), Kind::Package, "pacman's cache is packages");
        assert_eq!(classify("thumb.png", true), Kind::Cache);
        assert!(is_cache_dir(".cache") && is_cache_dir("_cacache") && !is_cache_dir("src"));
    }

    #[test]
    fn kinds_round_trip_through_u8() {
        for k in Kind::ALL {
            assert_eq!(Kind::from_u8(k as u8), k);
        }
        assert_eq!(Kind::from_u8(200), Kind::Other);
    }
}
