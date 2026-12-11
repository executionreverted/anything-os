//! The composer's attachments: the `@` picker (tiles, files and folders) and the `$` picker (skills),
//! the chips they leave above the input, and the blocks those chips add to the next prompt. Attached
//! images (a screenshot's ASK, `os-ctl ask`'s region) also go to the agent as ACP image blocks when it
//! takes images (`promptCapabilities.image`); without that it gets the paths only.
use crate::fx::Fx;
use crate::skills::{self, Skill};
use crate::{home_dir, i18n, Shell};
use base64::Engine;
use gpui::{App, Context, Window};
use os_ui::input::{TextInput, TextInputEvent};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Rows the `@` picker lists.
pub(crate) const MAX_PICKS: usize = 8;

const FILES_HEAD: &str = "[Files the user attached; read them with your tools if needed]";
/// The block that lists attached images: `prompt_blocks` sends each one as an image too.
const IMAGES_HEAD: &str = "[Images the user attached; they come with this message as images, and the files are at these paths]";
/// An image is sent at most this long on its long edge (larger costs tokens, not detail).
const IMAGE_EDGE: u32 = 1568;
/// Larger image files are not read (the path still goes).
const IMAGE_MAX_BYTES: u64 = 20 << 20;

fn is_image(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref(), Some("png" | "jpg" | "jpeg" | "webp"))
}

/// The paths in a prompt's image block.
fn image_paths(text: &str) -> Vec<PathBuf> {
    let Some(at) = text.find(IMAGES_HEAD) else { return Vec::new() };
    text[at + IMAGES_HEAD.len()..].lines().skip(1).take_while(|l| !l.trim().is_empty()).map(|l| PathBuf::from(l.trim())).filter(|p| p.is_absolute()).collect()
}

/// An image file as an ACP image block: PNG, at most IMAGE_EDGE on its long edge (a small PNG or JPEG
/// goes as it is). None when it cannot be read.
fn image_block(path: &Path) -> Option<Value> {
    if std::fs::metadata(path).ok()?.len() > IMAGE_MAX_BYTES {
        return None;
    }
    let (w, h) = image::image_dimensions(path).ok()?;
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    let (bytes, mime) = match ext.as_deref() {
        Some("png") if w.max(h) <= IMAGE_EDGE => (std::fs::read(path).ok()?, "image/png"),
        Some("jpg" | "jpeg") if w.max(h) <= IMAGE_EDGE => (std::fs::read(path).ok()?, "image/jpeg"),
        _ => {
            let img = image::open(path).ok()?;
            let img = if w.max(h) > IMAGE_EDGE { img.resize(IMAGE_EDGE, IMAGE_EDGE, image::imageops::FilterType::Triangle) } else { img };
            let mut png = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
            (png, "image/png")
        }
    };
    let uri = format!("file://{}", path.to_string_lossy());
    Some(json!({ "type": "image", "mimeType": mime, "data": base64::engine::general_purpose::STANDARD.encode(bytes), "uri": uri }))
}

/// A prompt's ACP content: its text, then each attached image as an image block when the agent takes
/// images. Without that the image block reads as a list of files to open, and the second value is true
/// (the user is told).
pub(crate) fn prompt_blocks(text: &str, images: bool) -> (Vec<Value>, bool) {
    let paths = image_paths(text);
    if paths.is_empty() {
        return (vec![json!({ "type": "text", "text": text })], false);
    }
    if !images {
        return (vec![json!({ "type": "text", "text": text.replacen(IMAGES_HEAD, FILES_HEAD, 1) })], true);
    }
    let mut out = vec![json!({ "type": "text", "text": text })];
    out.extend(paths.iter().filter_map(|p| image_block(p)));
    (out, false)
}

/// A file or folder attached to the next message.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct FileRef {
    pub path: PathBuf,
    pub dir: bool,
}

impl FileRef {
    /// Its name, with a "/" for folders.
    pub fn label(&self) -> String {
        let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.path.to_string_lossy().into_owned());
        if self.dir { format!("{name}/") } else { name }
    }
}

/// One row of the picker.
#[derive(Clone)]
pub(crate) enum Pick {
    Tile { id: String, title: String },
    Path(FileRef),
    Skill(Skill),
}

/// One chip above the input.
#[derive(Clone, PartialEq)]
pub(crate) enum Chip {
    Tile(String),
    File(PathBuf),
    Skill(PathBuf),
}

/// The mention being typed and what the picker shows for it.
pub(crate) struct Picker {
    pub mention: Option<(char, String)>,
    /// Esc hid the picker until the mention changes.
    pub dismissed: bool,
    pub sel: usize,
    /// Folder entries for the current `@` query (listed off the UI thread).
    entries: Vec<FileRef>,
}

impl Picker {
    pub fn new() -> Self {
        Self { mention: None, dismissed: false, sel: 0, entries: Vec::new() }
    }
}

/// An `@` query names a path when it contains '/' or starts with '~' or '.'.
fn is_path_query(query: &str) -> bool {
    query.contains('/') || query.starts_with('~') || query.starts_with('.')
}

/// The folder an `@` query lists and the name filter inside it. Paths are home-relative
/// ("~/", "./" and bare names all start at home); absolute paths are taken as they are.
fn split_query(query: &str, home: &Path) -> (PathBuf, String) {
    if !is_path_query(query) {
        return (home.to_path_buf(), query.to_string());
    }
    let (dir, segment) = match query.rfind('/') {
        Some(i) => (&query[..=i], &query[i + 1..]),
        None if query.starts_with('~') => ("~/", &query[1..]),
        None => ("", query),
    };
    let dir = if dir.starts_with('/') {
        PathBuf::from(dir)
    } else {
        let rest = dir.strip_prefix('~').or_else(|| dir.strip_prefix('.').filter(|r| r.starts_with('/'))).unwrap_or(dir);
        home.join(rest.trim_start_matches('/'))
    };
    (dir, segment.to_string())
}

/// Entries of the query's folder matching its last segment: folders first, at most `MAX_PICKS`.
/// Hidden entries only when the segment starts with '.'.
fn list_entries(query: &str, home: &Path) -> Vec<FileRef> {
    let (dir, segment) = split_query(query, home);
    let Ok(read) = std::fs::read_dir(&dir) else { return Vec::new() };
    let needle = i18n::lower(&segment);
    let hidden = segment.starts_with('.');
    let mut entries: Vec<(bool, bool, String, FileRef)> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && !hidden {
                return None;
            }
            let lower = i18n::lower(&name);
            if !lower.contains(&needle) {
                return None;
            }
            let dir = e.path().is_dir();
            Some((!dir, !lower.starts_with(&needle), lower, FileRef { path: e.path(), dir }))
        })
        .collect();
    entries.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    entries.into_iter().take(MAX_PICKS).map(|(_, _, _, f)| f).collect()
}

/// "~/…" for paths under home, otherwise the absolute path.
pub(crate) fn display_path(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.to_string_lossy()),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

impl Shell {
    /// Edits the text input once the current event is done: its edits need the window it is drawn in,
    /// which is busy while one of its own events is being handled.
    pub(crate) fn with_input(&self, cx: &mut App, f: impl FnOnce(&mut TextInput, &mut Window, &mut Context<TextInput>) + 'static) {
        let (Some(handle), input) = (self.input_window, self.input.clone()) else { return };
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| input.update(cx, |input, cx| f(input, window, cx)));
        });
    }

    pub(crate) fn on_input_event(&mut self, event: &TextInputEvent, cx: &mut Context<Self>) {
        match event {
            TextInputEvent::Submit(text) => self.submit(text, cx),
            // Closing keeps the draft and the chips; reopening continues where it stopped. The conversation
            // above the input leaves with it: once the input is closed the dock may lose the keyboard, so a
            // second Esc would never reach the panel.
            TextInputEvent::Cancel => {
                self.close_input();
                self.dismiss_voice();
            }
            TextInputEvent::Mention(mention) => self.on_mention(mention.clone(), cx),
            TextInputEvent::Changed => self.desk.armed_ref = false,
        }
        cx.notify();
    }

    fn on_mention(&mut self, mention: Option<(char, String)>, cx: &mut Context<Self>) {
        self.picker.mention = mention.clone();
        self.picker.dismissed = false;
        self.picker.sel = 0;
        self.picker.entries.clear();
        match mention {
            Some(('$', _)) => self.scan_skills(cx),
            Some((_, query)) => {
                let home = home_dir();
                let list_query = query.clone();
                cx.spawn(async move |this, cx| {
                    let entries = cx.background_executor().spawn(async move { list_entries(&list_query, &home) }).await;
                    let _ = this.update(cx, |shell, cx| {
                        if shell.picker.mention.as_ref().is_some_and(|(t, q)| *t == '@' && *q == query) {
                            shell.picker.entries = entries;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            None => {}
        }
    }

    /// Rescans the skill folders off the UI thread (at startup, and when the `$` picker opens on a stale list).
    pub(crate) fn scan_skills(&mut self, cx: &mut Context<Self>) {
        if !self.skills.begin_scan() {
            return;
        }
        let (home, workspace, active) = (home_dir(), PathBuf::from(Self::cwd()), skills::active_source(&self.agent_cmd));
        cx.spawn(async move |this, cx| {
            let list = cx.background_executor().spawn(async move { skills::scan(&home, &workspace, active) }).await;
            let _ = this.update(cx, |shell, cx| {
                shell.skills.finish_scan(list);
                cx.notify();
            });
        })
        .detach();
    }

    /// What the picker lists for the mention being typed (empty: no picker).
    pub(crate) fn picks(&self) -> Vec<Pick> {
        if !self.desk.typing || self.picker.dismissed {
            return Vec::new();
        }
        match &self.picker.mention {
            Some(('$', query)) => self.skills.matches(query, &self.skill_refs).into_iter().map(Pick::Skill).collect(),
            Some((_, query)) => {
                let mut out = Vec::new();
                if !is_path_query(query) {
                    let q = i18n::lower(query);
                    out.extend(
                        self.canvas
                            .order
                            .iter()
                            .filter(|id| !self.refs.contains(id))
                            .filter_map(|id| self.canvas.views.get(id).map(|v| (id.clone(), v.title.clone())))
                            .filter(|(id, title)| q.is_empty() || i18n::lower(title).contains(&q) || id.contains(&q))
                            .map(|(id, title)| Pick::Tile { id, title }),
                    );
                }
                out.extend(self.picker.entries.iter().filter(|f| !self.files.contains(f)).cloned().map(Pick::Path));
                out.truncate(MAX_PICKS);
                out
            }
            None => Vec::new(),
        }
    }

    pub(crate) fn move_pick(&mut self, delta: isize) {
        let n = self.picks().len() as isize;
        if n > 0 {
            self.picker.sel = (self.picker.sel as isize + delta).rem_euclid(n) as usize;
        }
    }

    /// Takes a picker row: a chip for it and the mention removed. With `open_folder` a folder
    /// continues the completion inside it instead ("@~/Documents/").
    pub(crate) fn pick(&mut self, index: usize, open_folder: bool, cx: &mut Context<Self>) {
        // The list may have shrunk since the selection moved (a folder listing arrived).
        let picks = self.picks();
        let Some(pick) = picks.get(index.min(picks.len().saturating_sub(1))).cloned() else { return };
        let replacement = match pick {
            Pick::Path(f) if f.dir && open_folder => format!("@{}/", display_path(&f.path, &home_dir())),
            Pick::Tile { id, .. } => {
                self.refer(&id);
                String::new()
            }
            Pick::Path(f) => {
                if !self.files.contains(&f) {
                    self.files.push(f);
                }
                String::new()
            }
            Pick::Skill(s) => {
                self.skill_refs.push(s);
                String::new()
            }
        };
        self.picker.sel = 0;
        self.desk.armed_ref = false;
        self.fx(Fx::Key, None);
        self.with_input(cx, move |input, window, cx| input.replace_mention(&replacement, window, cx));
    }

    /// Attaches a file or folder to the next message and opens the input (drops, /attach).
    pub(crate) fn attach(&mut self, path: PathBuf) {
        let file = FileRef { dir: path.is_dir(), path };
        if !self.files.contains(&file) {
            self.files.push(file);
        }
        self.open_input();
    }

    /// Chips in tray order: tiles, files, skills.
    pub(crate) fn chips(&self) -> Vec<Chip> {
        let tiles = self.refs.iter().cloned().map(Chip::Tile);
        let files = self.files.iter().map(|f| Chip::File(f.path.clone()));
        let skills = self.skill_refs.iter().map(|s| Chip::Skill(s.path.clone()));
        tiles.chain(files).chain(skills).collect()
    }

    pub(crate) fn remove_chip(&mut self, chip: &Chip) {
        match chip {
            Chip::Tile(id) => self.refs.retain(|r| r != id),
            Chip::File(path) => self.files.retain(|f| &f.path != path),
            Chip::Skill(path) => self.skill_refs.retain(|s| &s.path != path),
        }
    }

    pub(crate) fn clear_chips(&mut self) {
        self.refs.clear();
        self.files.clear();
        self.skill_refs.clear();
    }

    /// Backspace on an empty input, in two steps so nothing disappears by accident: arm the last chip
    /// (red), then remove it. Returns false when there is no chip.
    pub(crate) fn backspace_chip(&mut self) -> bool {
        let Some(last) = self.chips().pop() else { return false };
        if self.desk.armed_ref {
            self.remove_chip(&last);
            self.desk.armed_ref = false;
        } else {
            self.desk.armed_ref = true;
        }
        self.fx(Fx::KeyBack, None);
        true
    }

    /// The blocks the chips add to the next prompt (empty without chips).
    pub(crate) fn attachments_context(&self) -> String {
        let mut blocks = Vec::new();
        if !self.refs.is_empty() {
            let mut out = String::from("[Tiles the user is pointing at; use these ids with render_ui / remove_ui]");
            for id in &self.refs {
                let Some(v) = self.canvas.views.get(id) else { continue };
                let (w, h) = self.canvas.size_of(id);
                out.push_str(&format!("\n- id \"{id}\", title \"{}\", size {w}x{h}", v.title));
                if let Some(src) = &v.source {
                    out.push_str(&format!(", live source {src}"));
                }
                let spec: String = v.spec.to_string().chars().take(1500).collect();
                out.push_str(&format!(", spec {spec}"));
            }
            blocks.push(out);
        }
        let (images, files): (Vec<&FileRef>, Vec<&FileRef>) = self.files.iter().partition(|f| !f.dir && is_image(&f.path));
        if !files.is_empty() {
            let mut out = String::from(FILES_HEAD);
            for f in files {
                let path = f.path.to_string_lossy();
                out.push_str(&format!("\n{}{}", path, if f.dir && !path.ends_with('/') { "/" } else { "" }));
            }
            blocks.push(out);
        }
        if !images.is_empty() {
            let mut out = String::from(IMAGES_HEAD);
            for f in images {
                out.push_str(&format!("\n{}", f.path.to_string_lossy()));
            }
            blocks.push(out);
        }
        if !self.skill_refs.is_empty() {
            let mut out = String::from("[Skills the user asked to use: read each SKILL.md and follow it]");
            for s in &self.skill_refs {
                out.push_str(&format!("\n{}: {}", s.name, s.path.display()));
            }
            blocks.push(out);
        }
        blocks.join("\n\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attached_images_become_image_blocks_or_paths() {
        let dir = std::env::temp_dir().join(format!("os-mention-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (small, big) = (dir.join("region.png"), dir.join("big.png"));
        image::RgbaImage::from_pixel(8, 4, image::Rgba([1, 2, 3, 255])).save(&small).unwrap();
        image::RgbaImage::from_pixel(3200, 100, image::Rgba([1, 2, 3, 255])).save(&big).unwrap();
        let text = format!("what is this?\n\n{IMAGES_HEAD}\n{}\n{}\n/missing.png\n\n[Skills the user asked to use]", small.display(), big.display());
        assert_eq!(image_paths(&text), vec![small.clone(), big.clone(), PathBuf::from("/missing.png")]);
        let (blocks, told) = prompt_blocks(&text, true);
        assert!(!told);
        // The text, then the two images that exist; the big one is scaled to the long edge.
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[1]["mimeType"], "image/png");
        let data = base64::engine::general_purpose::STANDARD.decode(blocks[2]["data"].as_str().unwrap()).unwrap();
        assert_eq!(image::load_from_memory(&data).unwrap().width(), IMAGE_EDGE);
        // An agent without images gets the paths as files to open, and the user is told.
        let (blocks, told) = prompt_blocks(&text, false);
        assert!(told && blocks.len() == 1 && blocks[0]["text"].as_str().unwrap().contains(FILES_HEAD));
        assert_eq!(prompt_blocks("hi", false), (vec![json!({ "type": "text", "text": "hi" })], false));
        assert!(is_image(Path::new("/a/B.JPG")) && !is_image(Path::new("/a/b.txt")));
        for p in [small, big] {
            std::fs::remove_file(p).unwrap();
        }
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn queries_split_into_a_folder_and_a_filter() {
        let home = Path::new("/home/u");
        assert_eq!(split_query("notes", home), (PathBuf::from("/home/u"), "notes".into()));
        assert_eq!(split_query("~", home), (PathBuf::from("/home/u/"), "".into()));
        assert_eq!(split_query("~/Documents/rep", home), (PathBuf::from("/home/u/Documents/"), "rep".into()));
        assert_eq!(split_query(".config", home), (PathBuf::from("/home/u/"), ".config".into()));
        assert_eq!(split_query("./src/ma", home), (PathBuf::from("/home/u/src/"), "ma".into()));
        assert_eq!(split_query("/etc/os", home), (PathBuf::from("/etc/"), "os".into()));
        assert_eq!(split_query("Music/", home), (PathBuf::from("/home/u/Music/"), "".into()));
    }

    #[test]
    fn paths_show_home_relative() {
        let home = Path::new("/home/u");
        assert_eq!(display_path(Path::new("/home/u/Documents"), home), "~/Documents");
        assert_eq!(display_path(Path::new("/etc/os"), home), "/etc/os");
    }

    #[test]
    fn listing_puts_folders_first_and_hides_dot_files() {
        let dir = std::env::temp_dir().join(format!("os-shell-mention-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        std::fs::write(dir.join("a-notes.txt"), "").unwrap();
        std::fs::write(dir.join(".notes"), "").unwrap();
        let list = list_entries("note", &dir);
        assert_eq!(list.iter().map(FileRef::label).collect::<Vec<_>>(), vec!["notes/", "a-notes.txt"]);
        let hidden = list_entries(".no", &dir);
        assert_eq!(hidden.iter().map(FileRef::label).collect::<Vec<_>>(), vec![".notes"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
