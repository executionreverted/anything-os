//! Where shots go and what they are called: ~/Pictures/Screenshots (the XDG pictures folder),
//! `Screenshot_YYYY-MM-DD_HH-MM-SS.png` as the shell names them, an edited shot beside its original as
//! `..._edited.png`, never over a file that is there.
use std::path::{Path, PathBuf};

/// A new shot's stem: `Screenshot_2026-12-05_14-03-22` (the shell's grab.rs names them the same).
pub fn shot_stem(now: chrono::NaiveDateTime) -> String {
    format!("Screenshot_{}", now.format("%Y-%m-%d_%H-%M-%S"))
}

/// The stem an edited shot is saved under: a screenshot's own name with `_edited` (once), else a new
/// screenshot name. A free name is found after this (`_edited_2` ...).
pub fn edited_stem(src: Option<&Path>, now: chrono::NaiveDateTime) -> String {
    let stem = src.and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if !stem.starts_with("Screenshot_") {
        return shot_stem(now);
    }
    // `_edited`, `_edited_2` ...: the same base again.
    let base = match stem.rfind("_edited") {
        Some(i) if stem[i + 7..].is_empty() || (stem[i + 7..].starts_with('_') && stem[i + 8..].chars().all(|c| c.is_ascii_digit()) && stem.len() > i + 8) => &stem[..i],
        _ => stem.as_str(),
    };
    format!("{base}_edited")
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
        let p = |s: &str| Some(PathBuf::from(s));
        assert_eq!(edited_stem(p("/h/Pictures/Screenshots/Screenshot_2026-12-04_14-03-22.png").as_deref(), at()), "Screenshot_2026-12-04_14-03-22_edited");
        assert_eq!(edited_stem(p("/h/Screenshot_2026-12-04_14-03-22_firefox.png").as_deref(), at()), "Screenshot_2026-12-04_14-03-22_firefox_edited");
        // Editing an edit does not stack the suffix.
        assert_eq!(edited_stem(p("/h/Screenshot_2026-12-04_14-03-22_edited.png").as_deref(), at()), "Screenshot_2026-12-04_14-03-22_edited");
        assert_eq!(edited_stem(p("/h/Screenshot_2026-12-04_14-03-22_edited_3.png").as_deref(), at()), "Screenshot_2026-12-04_14-03-22_edited");
        // Another picture, or a capture in the runtime folder: a new screenshot name.
        assert_eq!(edited_stem(p("/h/Pictures/cat.jpg").as_deref(), at()), "Screenshot_2026-12-05_09-04-07");
        assert_eq!(edited_stem(p("/run/user/1000/os/snap-capture.png").as_deref(), at()), "Screenshot_2026-12-05_09-04-07");
        assert_eq!(edited_stem(None, at()), "Screenshot_2026-12-05_09-04-07");
    }

    #[test]
    fn free_names_never_overwrite() {
        let taken = ["/d/a.png", "/d/a_2.png"];
        let p = free_name(Path::new("/d"), "a", "png", |p| taken.iter().any(|t| Path::new(t) == p));
        assert_eq!(p, PathBuf::from("/d/a_3.png"));
        assert_eq!(free_name(Path::new("/d"), "b", "png", |_| false), PathBuf::from("/d/b.png"));
    }
}
