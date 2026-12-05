//! Where shots go and what they are called: ~/Pictures/Screenshots (the XDG pictures folder),
//! `Screenshot_YYYY-MM-DD_HH-MM-SS.png` as the shell names them, an edited shot beside its original as
//! `..._edited.png`, never over a file that is there.
use std::path::{Path, PathBuf};

/// A new shot's stem: `Screenshot_2026-12-05_14-03-22` (the shell's grab.rs names them the same).
pub fn shot_stem(now: chrono::NaiveDateTime) -> String {
    format!("Screenshot_{}", now.format("%Y-%m-%d_%H-%M-%S"))
}

/// The stem an edited picture is saved under: its own name with `_edited` (once). A free name is
/// found after this (`_edited_2` ...).
pub fn edited_stem(src: &Path) -> String {
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // `_edited`, `_edited_2` ...: the same base again.
    let base = match stem.rfind("_edited") {
        Some(i) if stem[i + 7..].is_empty() || (stem[i + 7..].starts_with('_') && stem[i + 8..].chars().all(|c| c.is_ascii_digit()) && stem.len() > i + 8) => &stem[..i],
        _ => stem.as_str(),
    };
    format!("{base}_edited")
}

/// Where an edited picture is saved: beside the opened file (`<name>_edited.png`); a capture that
/// only lives in the runtime or cache folder, or no file at all, goes to the screenshots folder
/// under a new screenshot name.
pub fn edited_target(src: Option<&Path>, now: chrono::NaiveDateTime, shots: &Path, runtime: &Path, cache: &Path) -> (PathBuf, String) {
    match src.and_then(|p| p.parent().map(|d| (p, d))) {
        Some((p, d)) if !d.as_os_str().is_empty() && !d.starts_with(runtime) && !d.starts_with(cache) => (d.to_path_buf(), edited_stem(p)),
        _ => (shots.to_path_buf(), shot_stem(now)),
    }
}

/// `dir/stem.ext`, else `dir/stem_2.ext`, `_3`... (never a name that is taken).
pub fn free_name(dir: &Path, stem: &str, ext: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let mut p = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while taken(&p) {
        p = dir.join(format!("{stem}_{n}.{ext}"));
        n += 1;
    }
    p
}

/// An XDG user folder (`xdg-user-dir`, which answers $HOME when it is not set) with a subfolder.
pub fn user_dir(kind: &str, fallback: &str, sub: &str) -> PathBuf {
    let home = crate::fsops::home();
    let out = std::process::Command::new("xdg-user-dir").arg(kind).stderr(std::process::Stdio::null()).output().ok().filter(|o| o.status.success());
    let dir = out.map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim())).filter(|d| d.is_absolute() && *d != home).unwrap_or_else(|| home.join(fallback));
    dir.join(sub)
}

pub fn screenshots() -> PathBuf {
    user_dir("PICTURES", "Pictures", "Screenshots")
}

/// $XDG_RUNTIME_DIR/os (the shell's and os-ctl's runtime folder).
pub fn runtime() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("os")
}

/// ~/.cache/os/snap: pinned shots and what the agent is asked about.
pub fn cache() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| crate::fsops::home().join(".cache")).join("os/snap")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at() -> chrono::NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 12, 5).unwrap().and_hms_opt(9, 4, 7).unwrap()
    }

    #[test]
    fn new_shot_names() {
        assert_eq!(shot_stem(at()), "Screenshot_2026-12-05_09-04-07");
    }

    #[test]
    fn edited_names() {
        assert_eq!(edited_stem(Path::new("/h/Pictures/Screenshots/Screenshot_2026-12-04_14-03-22.png")), "Screenshot_2026-12-04_14-03-22_edited");
        assert_eq!(edited_stem(Path::new("/h/Pictures/cat.jpg")), "cat_edited");
        // Editing an edit does not stack the suffix.
        assert_eq!(edited_stem(Path::new("/h/cat_edited.png")), "cat_edited");
        assert_eq!(edited_stem(Path::new("/h/cat_edited_3.png")), "cat_edited");
    }

    #[test]
    fn edited_goes_beside_the_opened_file() {
        let (shots, run, cache) = (Path::new("/h/Pictures/Screenshots"), Path::new("/run/user/1000/os"), Path::new("/h/.cache/os/snap"));
        let t = |s: &str| edited_target(Some(Path::new(s)), at(), shots, run, cache);
        assert_eq!(t("/h/Documents/cat.jpg"), (PathBuf::from("/h/Documents"), "cat_edited".to_string()));
        assert_eq!(t("/h/Pictures/Screenshots/Screenshot_2026-12-04_14-03-22.png"), (shots.to_path_buf(), "Screenshot_2026-12-04_14-03-22_edited".to_string()));
        // A capture in the runtime folder, a pinned one in the cache, or no file: a new screenshot name.
        let new = (shots.to_path_buf(), "Screenshot_2026-12-05_09-04-07".to_string());
        assert_eq!(t("/run/user/1000/os/snap-capture.png"), new);
        assert_eq!(t("/h/.cache/os/snap/pin-1.png"), new);
        assert_eq!(edited_target(None, at(), shots, run, cache), new);
    }

    #[test]
    fn free_names_never_overwrite() {
        let taken = ["/d/a.png", "/d/a_2.png"];
        let p = free_name(Path::new("/d"), "a", "png", |p| taken.iter().any(|t| Path::new(t) == p));
        assert_eq!(p, PathBuf::from("/d/a_3.png"));
        assert_eq!(free_name(Path::new("/d"), "b", "png", |_| false), PathBuf::from("/d/b.png"));
    }
}
