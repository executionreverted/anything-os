//! The folder being stepped through: every picture os-view opens in the folder of the file it was
//! started on, in os-files' natural name order ("img2" before "img10"), hidden files left out unless
//! the start file is one. Next and previous wrap around.
use crate::{fsops, picture};
use std::path::{Path, PathBuf};

/// The pictures in `dir`, in natural name order.
pub fn pictures_in(dir: &Path, hidden: bool) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let ok = (hidden || !name.starts_with('.')) && picture::viewable(&fsops::ext_of(&name)) && e.path().is_file();
            ok.then(|| (name, e.path()))
        })
        .collect();
    out.sort_by(|a, b| fsops::natural_cmp(&a.0, &b.0).then_with(|| a.0.cmp(&b.0)));
    out.into_iter().map(|(_, p)| p).collect()
}

/// What to show for a start argument: a file's folder at that file, or a folder's first picture.
pub fn start(arg: &Path) -> (Vec<PathBuf>, usize) {
    if arg.is_dir() {
        return (pictures_in(arg, false), 0);
    }
    let dir = arg.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let hidden = arg.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
    let mut list = pictures_in(dir, hidden);
    let at = match list.iter().position(|p| p.file_name() == arg.file_name()) {
        Some(i) => i,
        // A file os-view can't list (an odd extension): shown alone, first.
        None => {
            list.insert(0, arg.to_path_buf());
            0
        }
    };
    (list, at)
}

/// The index `delta` steps from `at`, wrapping.
pub fn step(len: usize, at: usize, delta: i64) -> usize {
    if len == 0 {
        return 0;
    }
    (at as i64 + delta).rem_euclid(len as i64) as usize
}

/// Where to stand after the picture at `at` left a list now `len` long: the one that took its place,
/// or the new last one; None when nothing is left.
pub fn after_removal(len: usize, at: usize) -> Option<usize> {
    (len > 0).then(|| at.min(len - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-view-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn touch(dir: &Path, names: &[&str]) {
        for n in names {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
    }

    fn names(list: &[PathBuf]) -> Vec<String> {
        list.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn natural_order_pictures_only_no_hidden() {
        let d = tmp("order");
        touch(&d, &["img10.png", "img2.jpg", "Img1.webp", "notes.txt", ".secret.png", "b.SVG", "a.gif", "clip.mp4"]);
        std::fs::create_dir(d.join("sub.png")).unwrap();
        assert_eq!(names(&pictures_in(&d, false)), ["a.gif", "b.SVG", "Img1.webp", "img2.jpg", "img10.png"]);
        assert!(names(&pictures_in(&d, true)).contains(&".secret.png".to_string()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn start_on_a_file_or_a_folder() {
        let d = tmp("start");
        touch(&d, &["1.png", "2.png", "3.png", ".h.png"]);
        let (list, at) = start(&d.join("2.png"));
        assert_eq!((list.len(), at), (3, 1));
        let (list, at) = start(&d);
        assert_eq!((names(&list)[0].as_str(), at), ("1.png", 0));
        // A hidden start file brings the hidden ones in.
        let (list, at) = start(&d.join(".h.png"));
        assert_eq!((list.len(), names(&list)[at].as_str()), (4, ".h.png"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn stepping_wraps_and_removal_keeps_the_place() {
        assert_eq!(step(3, 2, 1), 0);
        assert_eq!(step(3, 0, -1), 2);
        assert_eq!(step(3, 1, 7), 2);
        assert_eq!(step(0, 0, 1), 0);
        assert_eq!(after_removal(3, 1), Some(1));
        assert_eq!(after_removal(3, 3), Some(2));
        assert_eq!(after_removal(0, 0), None);
    }

    /// Delete moves the picture to the freedesktop trash (os-files' trash.rs) and undo puts it back.
    #[test]
    fn trash_goes_to_the_home_trash_and_comes_back() {
        let d = tmp("trash");
        let data = d.join("data");
        std::env::set_var("XDG_DATA_HOME", &data);
        touch(&d, &["cat.png"]);
        let pic = d.join("cat.png");
        let t = crate::trash::trash(&pic).unwrap();
        assert!(!pic.exists());
        assert_eq!(t.root, data.join("Trash"));
        assert!(data.join("Trash/files/cat.png").is_file());
        let info = std::fs::read_to_string(data.join("Trash/info/cat.png.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=") && info.contains("cat.png"), "{info}");
        assert_eq!(crate::trash::restore(&t).unwrap(), pic);
        assert!(pic.is_file() && !data.join("Trash/info/cat.png.trashinfo").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
