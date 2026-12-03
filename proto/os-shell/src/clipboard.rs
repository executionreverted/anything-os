//! Clipboard history for the launcher's clipboard mode (Super+Ctrl+V). `os-ctl clip watch` (started with
//! Hyprland) keeps it in ~/.local/state/os/clipboard: one file per entry (`<hash>.txt` or `<hash>.png`),
//! the newest by mtime first, at most 200. It skips password-manager entries (wl-clipboard's sensitive
//! state, `x-kde-passwordManagerHint`) and stores nothing while "clipboard_history" is false in
//! ~/.config/os/settings.json (Settings, Data). Enter copies the entry back and, with wtype installed,
//! pastes it into the focused window.
use crate::{apps, home_dir, i18n};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Bytes of a text entry read for the preview and the search.
const PREVIEW_BYTES: u64 = 4096;

pub(crate) struct Clip {
    pub path: PathBuf,
    pub image: bool,
    /// The text on one line (whitespace collapsed), for the row.
    pub line: String,
    /// The lowercased text, for the search.
    pub hay: String,
    pub when: SystemTime,
    pub bytes: u64,
}

pub(crate) fn dir() -> PathBuf {
    home_dir().join(".local/state/os/clipboard")
}

/// History is on unless Settings turned it off.
pub(crate) fn enabled() -> bool {
    let path = home_dir().join(".config/os/settings.json");
    let v: serde_json::Value = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    v["clipboard_history"].as_bool() != Some(false)
}

fn read_clip(path: PathBuf) -> Option<Clip> {
    let meta = std::fs::metadata(&path).ok()?;
    let ext = path.extension()?.to_str()?;
    let image = match ext {
        "png" => true,
        "txt" => false,
        _ => return None,
    };
    let (line, hay) = if image {
        (String::new(), String::new())
    } else {
        let mut head = Vec::new();
        std::fs::File::open(&path).ok()?.take(PREVIEW_BYTES).read_to_end(&mut head).ok()?;
        let text = String::from_utf8_lossy(&head);
        (text.split_whitespace().collect::<Vec<_>>().join(" "), i18n::lower(&text))
    };
    Some(Clip { path, image, line, hay, when: meta.modified().ok()?, bytes: meta.len() })
}

/// Every stored entry, newest first.
pub(crate) fn load(dir: &Path) -> Vec<Clip> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut clips: Vec<Clip> = rd.flatten().map(|e| e.path()).filter(|p| !p.file_name().map_or(true, |n| n.to_string_lossy().starts_with('.'))).filter_map(read_clip).collect();
    clips.sort_by(|a, b| b.when.cmp(&a.when));
    clips
}

/// Entries for a lowercased query: substring hits (earlier is better), then the query's characters in
/// order; newer first among equals. Images match only an empty query.
pub(crate) fn search(clips: &[Clip], q: &str) -> Vec<usize> {
    if q.is_empty() {
        return (0..clips.len()).collect();
    }
    let mut scored: Vec<(i32, usize)> = clips
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.image)
        .filter_map(|(i, c)| {
            let s = match c.hay.find(q) {
                Some(at) => 1000 - (at.min(500) as i32),
                None => 300 - crate::launcher::subsequence(q, &c.hay)?.min(250) as i32,
            };
            Some((s, i))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, i)| i).collect()
}

/// Copies an entry back to the clipboard; with wtype it then presses Ctrl+V in the focused window
/// (after the launcher has given the keyboard back).
pub(crate) fn paste(clip: &Clip) {
    let mime = if clip.image { "image/png" } else { "text/plain;charset=utf-8" };
    let then_paste = if crate::bar::has("wtype") { " && sleep 0.25 && wtype -M ctrl v -m ctrl" } else { "" };
    apps::spawn(&format!("wl-copy --type '{mime}' < {}{then_paste}", crate::launcher::quote(&clip.path.to_string_lossy())));
}

/// A size in KB or MB.
pub(crate) fn size(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// A short age: "now", "5m", "3h", "2d".
pub(crate) fn age(when: SystemTime) -> String {
    let s = SystemTime::now().duration_since(when).map_or(0, |d| d.as_secs());
    match s {
        0..60 => i18n::t("clip_now").to_string(),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn history_loads_newest_first_and_searches_text() {
        let dir = std::env::temp_dir().join(format!("os-clip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now();
        let put = |name: &str, body: &[u8], ago: u64| {
            let p = dir.join(name);
            std::fs::write(&p, body).unwrap();
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(now - Duration::from_secs(ago)).unwrap();
        };
        put("a.txt", b"Meeting at  18:00\nThursday", 30);
        put("b.png", b"\x89PNG", 10);
        put("c.txt", b"git push origin main", 60);
        put(".new.x", b"partial", 0);
        put("d.bin", b"?", 0);
        let clips = load(&dir);
        assert_eq!(clips.iter().map(|c| c.path.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>(), ["b.png", "a.txt", "c.txt"]);
        assert_eq!(clips[1].line, "Meeting at 18:00 Thursday");
        assert_eq!(search(&clips, "").len(), 3);
        assert_eq!(search(&clips, "push"), [2]);
        assert_eq!(search(&clips, "thursday"), [1]);
        assert_eq!(search(&clips, "gpm"), [2]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
