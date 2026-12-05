//! Archives: which files are archives, "Extract here" into a new folder beside the archive, and
//! "Compress" a selection to a zip. bsdtar (libarchive, in base through pacman) runs as argv, never
//! through a shell, on a worker thread that reports progress through the jobs' `Progress`.
//!
//! Extraction never writes outside its folder and never overwrites:
//! - the archive is listed first and refused when an entry has an absolute path or a `..` part;
//! - bsdtar's own guards stay on (no `-P`: it refuses `..`, absolute paths and writing through a link);
//! - it extracts into a new hidden staging folder, links that point outside it are removed, and only
//!   then the folder is renamed to a free name ("name", "name 2", ...). A failure or a cancel removes
//!   the staging folder, so nothing half-extracted is left behind.
use crate::jobs::{Outcome, Progress};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarZst,
    TarBz2,
    SevenZ,
    Rar,
}

/// Name endings, the longer ones first (".tar.gz" before ".gz" would matter if ".gz" were listed:
/// a lone .gz is one compressed file, not an archive of several).
const SUFFIXES: &[(&str, Format)] = &[
    (".tar.gz", Format::TarGz),
    (".tgz", Format::TarGz),
    (".tar.xz", Format::TarXz),
    (".txz", Format::TarXz),
    (".tar.zst", Format::TarZst),
    (".tzst", Format::TarZst),
    (".tar.bz2", Format::TarBz2),
    (".tbz2", Format::TarBz2),
    (".tbz", Format::TarBz2),
    (".tar", Format::Tar),
    (".zip", Format::Zip),
    (".7z", Format::SevenZ),
    (".rar", Format::Rar),
];

/// The archive format a file name says (case does not matter).
pub fn format_of(name: &str) -> Option<Format> {
    let lower = name.to_lowercase();
    SUFFIXES.iter().find(|(s, _)| lower.len() > s.len() && lower.ends_with(s)).map(|(_, f)| *f)
}

/// The archive format the first bytes say (a file without the usual ending).
pub fn sniff(head: &[u8]) -> Option<Format> {
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        Some(Format::Zip)
    } else if head.starts_with(&[0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c]) {
        Some(Format::SevenZ)
    } else if head.starts_with(b"Rar!\x1a\x07") {
        Some(Format::Rar)
    } else if head.len() >= 262 && &head[257..262] == b"ustar" {
        Some(Format::Tar)
    } else {
        None
    }
}

/// The format of the file at `path`: its name, else its first bytes.
pub fn detect(path: &Path) -> Option<Format> {
    let name = path.file_name()?.to_string_lossy();
    if let Some(f) = format_of(&name) {
        return Some(f);
    }
    let mut head = Vec::with_capacity(512);
    std::fs::File::open(path).ok()?.take(512).read_to_end(&mut head).ok()?;
    sniff(&head)
}

/// The archive's name without its archive ending ("photos.tar.gz" is "photos").
pub fn stem(name: &str) -> String {
    let lower = name.to_lowercase();
    let cut = SUFFIXES.iter().find(|(s, _)| lower.len() > s.len() && lower.ends_with(s)).map_or(0, |(s, _)| s.len());
    let stem = name[..name.len() - cut].trim();
    if stem.is_empty() { name.to_string() } else { stem.to_string() }
}

/// A free folder name in `parent` for `name`: "name", then "name 2", "name 3", ... (the whole name
/// is kept: a folder "v1.2" becomes "v1.2 2", not "v1 2.2").
pub fn free_dir(parent: &Path, name: &str) -> PathBuf {
    (1..)
        .map(|n| if n == 1 { parent.join(name) } else { parent.join(format!("{name} {n}")) })
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .expect("an unbounded range always finds a free name")
}

/// An entry name that would land outside the folder: absolute, or with a `..` part (either slash).
pub fn unsafe_entry(name: &str) -> bool {
    let b = name.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || matches!(b[2], b'/' | b'\\'));
    name.starts_with('/') || name.starts_with('\\') || drive || name.split(['/', '\\']).any(|part| part == "..")
}

/// A link at `link` (relative to the extraction root) whose target leaves the root: an absolute
/// target, or one that climbs above the root with `..`.
pub fn link_escapes(link: &Path, target: &Path) -> bool {
    if target.is_absolute() {
        return true;
    }
    let mut depth: isize = link.parent().map_or(0, |p| p.components().filter(|c| matches!(c, Component::Normal(_))).count() as isize);
    for c in target.components() {
        match c {
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return true;
                }
            }
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return true,
        }
    }
    false
}

/// bsdtar, or why there is none.
fn bsdtar() -> Result<Command, String> {
    if !crate::fsops::have("bsdtar") {
        return Err(crate::i18n::t("no_bsdtar").to_string());
    }
    let mut c = Command::new("bsdtar");
    // Names are read and written as UTF-8 and messages come in English.
    c.env("LC_ALL", "C.UTF-8").stdin(Stdio::null());
    Ok(c)
}

/// The entry names of an archive (`bsdtar -t`).
pub fn list(archive: &Path) -> Result<Vec<String>, String> {
    let out = bsdtar()?.arg("-t").arg("-f").arg(archive).stderr(Stdio::piped()).stdout(Stdio::piped()).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(first_lines(&String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
}

fn first_lines(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(|l| l.trim_start_matches("bsdtar: ")).filter(|l| !l.trim().is_empty()).take(3).collect();
    if lines.is_empty() { crate::i18n::t("archive_failed").to_string() } else { lines.join("; ") }
}

/// Runs bsdtar with `args`, counting its verbose lines ("x name", "a name") on stderr into `p.done`
/// and stopping it when `p.cancel` is set. Ok(true) when it finished, Ok(false) when canceled.
fn run_counted(args: &[OsString], p: &Progress) -> Result<bool, String> {
    let mut child = bsdtar()?.args(args).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let stderr = child.stderr.take().expect("stderr is piped");
    let mut errors = String::new();
    let mut canceled = false;
    for line in BufReader::new(stderr).lines() {
        let Ok(line) = line else { break };
        if p.cancel.load(Ordering::Relaxed) {
            canceled = true;
            let _ = child.kill();
            break;
        }
        if line.starts_with("x ") || line.starts_with("a ") {
            p.done.fetch_add(1, Ordering::Relaxed);
        } else if errors.len() < 2000 {
            errors.push_str(&line);
            errors.push('\n');
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if canceled || p.cancel.load(Ordering::Relaxed) {
        return Ok(false);
    }
    if status.success() { Ok(true) } else { Err(first_lines(&errors)) }
}

/// Removes every link under `root` that points outside it; returns how many.
fn drop_escaping_links(root: &Path, dir: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    let mut n = 0;
    for e in rd.flatten() {
        let path = e.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.file_type().is_symlink() {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            let escapes = std::fs::read_link(&path).map_or(true, |t| link_escapes(&rel, &t));
            if escapes && std::fs::remove_file(&path).is_ok() {
                n += 1;
            }
        } else if meta.is_dir() {
            n += drop_escaping_links(root, &path);
        }
    }
    n
}

/// Extracts `archive` into a new folder in `parent` named after it, on its own thread.
pub fn start_extract(archive: PathBuf, parent: PathBuf) -> Arc<Progress> {
    let progress = Arc::new(Progress::default());
    let p = progress.clone();
    std::thread::spawn(move || {
        let outcome = extract(&archive, &parent, &p);
        *p.outcome.lock().unwrap() = Some(outcome);
        p.finished.store(true, Ordering::Release);
    });
    progress
}

pub fn extract(archive: &Path, parent: &Path, p: &Progress) -> Outcome {
    let mut out = Outcome::default();
    let name = archive.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let entries = match list(archive) {
        Ok(e) => e,
        Err(e) => {
            out.error = Some(format!("{name}: {e}"));
            return out;
        }
    };
    if let Some(bad) = entries.iter().find(|e| unsafe_entry(e)) {
        out.error = Some(format!("{name}: {} {bad}", crate::i18n::t("unsafe_entry")));
        return out;
    }
    p.total.store(entries.len().max(1) as u64, Ordering::Relaxed);
    let base = stem(&name);
    let staging = free_dir(parent, &format!(".{base}.extracting"));
    if let Err(e) = std::fs::create_dir(&staging) {
        out.error = Some(format!("{name}: {e}"));
        return out;
    }
    let args: Vec<OsString> = vec!["-x".into(), "-v".into(), "--no-same-owner".into(), "-f".into(), archive.into(), "-C".into(), staging.clone().into()];
    match run_counted(&args, p) {
        Ok(true) => {}
        Ok(false) => {
            let _ = std::fs::remove_dir_all(&staging);
            out.canceled = true;
            return out;
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            out.error = Some(format!("{name}: {e}"));
            return out;
        }
    }
    out.dropped_links = drop_escaping_links(&staging, &staging);
    // One folder at the top named like the archive ("photos.zip" holding "photos/") is the result
    // itself, not "photos/photos".
    let inner: Vec<PathBuf> = std::fs::read_dir(&staging).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    let source = match inner.as_slice() {
        [one] if one.file_name().is_some_and(|n| n.to_string_lossy() == base) && std::fs::symlink_metadata(one).is_ok_and(|m| m.is_dir()) => one.clone(),
        _ => staging.clone(),
    };
    let target = free_dir(parent, &base);
    let moved = std::fs::rename(&source, &target);
    let _ = std::fs::remove_dir_all(&staging);
    match moved {
        Ok(()) => out.done.push((archive.to_path_buf(), target)),
        Err(e) => out.error = Some(format!("{name}: {e}")),
    }
    out
}

/// The zip's name for `items`: one item gives its name (a file without its extension), several
/// give "Archive".
pub fn zip_name(items: &[PathBuf]) -> String {
    match items {
        [one] => {
            let name = one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let base = if one.is_dir() { name.clone() } else { name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).map_or(name.clone(), |(s, _)| s.to_string()) };
            format!("{}.zip", if base.trim().is_empty() { crate::i18n::t("archive_name") } else { base.as_str() })
        }
        _ => format!("{}.zip", crate::i18n::t("archive_name")),
    }
}

/// Files under `path` (a link counts as one, never followed).
fn count_files(path: &Path) -> u64 {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => 1 + std::fs::read_dir(path).map(|rd| rd.flatten().map(|e| count_files(&e.path())).sum()).unwrap_or(0),
        Ok(_) => 1,
        Err(_) => 0,
    }
}

/// The bsdtar arguments that zip `items` into `out`: each item is added from its own folder, so the
/// zip holds names, not paths; a name starting with "-" goes in as "./-name".
pub fn compress_args(items: &[PathBuf], out: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["--format".into(), "zip".into(), "-c".into(), "-v".into(), "-f".into(), out.into()];
    for item in items {
        let (Some(dir), Some(name)) = (item.parent(), item.file_name()) else { continue };
        args.push("-C".into());
        args.push(dir.into());
        let name = name.to_os_string();
        args.push(if name.to_string_lossy().starts_with('-') { Path::new(".").join(&name).into() } else { name });
    }
    args
}

/// Zips `items` into a new archive in `dest`, on its own thread.
pub fn start_compress(items: Vec<PathBuf>, dest: PathBuf) -> Arc<Progress> {
    let progress = Arc::new(Progress::default());
    let p = progress.clone();
    std::thread::spawn(move || {
        let outcome = compress(&items, &dest, &p);
        *p.outcome.lock().unwrap() = Some(outcome);
        p.finished.store(true, Ordering::Release);
    });
    progress
}

pub fn compress(items: &[PathBuf], dest: &Path, p: &Progress) -> Outcome {
    let mut out = Outcome::default();
    p.total.store(items.iter().map(|i| count_files(i)).sum::<u64>().max(1), Ordering::Relaxed);
    let target = crate::fsops::free_name(dest, &zip_name(items));
    match run_counted(&compress_args(items, &target), p) {
        Ok(true) => out.done.push((items.first().cloned().unwrap_or_default(), target)),
        Ok(false) => {
            let _ = std::fs::remove_file(&target);
            out.canceled = true;
        }
        Err(e) => {
            let _ = std::fs::remove_file(&target);
            out.error = Some(e);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_kinds_from_names_and_bytes() {
        for (name, f) in [
            ("a.zip", Format::Zip),
            ("A.ZIP", Format::Zip),
            ("a.tar", Format::Tar),
            ("a.tar.gz", Format::TarGz),
            ("a.tgz", Format::TarGz),
            ("a.tar.xz", Format::TarXz),
            ("a.tar.zst", Format::TarZst),
            ("a.tar.bz2", Format::TarBz2),
            ("a.7z", Format::SevenZ),
            ("a.rar", Format::Rar),
        ] {
            assert_eq!(format_of(name), Some(f), "{name}");
        }
        for name in ["a.gz", "notes.txt", ".zip", "zip", "a.xz"] {
            assert_eq!(format_of(name), None, "{name}");
        }
        assert_eq!(sniff(b"PK\x03\x04rest"), Some(Format::Zip));
        assert_eq!(sniff(&[0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c, 0, 4]), Some(Format::SevenZ));
        assert_eq!(sniff(b"Rar!\x1a\x07\x01\x00"), Some(Format::Rar));
        let mut tar = vec![0u8; 512];
        tar[257..262].copy_from_slice(b"ustar");
        assert_eq!(sniff(&tar), Some(Format::Tar));
        assert_eq!(sniff(b"\x7fELF"), None);
    }

    #[test]
    fn the_folder_is_named_after_the_archive() {
        assert_eq!(stem("photos.tar.gz"), "photos");
        assert_eq!(stem("Report v1.2.ZIP"), "Report v1.2");
        assert_eq!(stem("plain"), "plain");
        let dir = scratch("names");
        assert_eq!(free_dir(&dir, "photos"), dir.join("photos"));
        std::fs::create_dir(dir.join("photos")).unwrap();
        std::fs::write(dir.join("photos 2"), b"").unwrap();
        assert_eq!(free_dir(&dir, "photos"), dir.join("photos 3"), "a file with the name counts too");
        std::fs::create_dir(dir.join("v1.2")).unwrap();
        assert_eq!(free_dir(&dir, "v1.2"), dir.join("v1.2 2"), "dots stay in the name");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn entries_and_links_that_leave_the_folder() {
        for bad in ["../evil", "a/../../evil", "/etc/passwd", "..\\evil", "C:\\x", "a/.."] {
            assert!(unsafe_entry(bad), "{bad}");
        }
        for ok in ["a", "a/b.txt", "a..b/c", "./a", "..a", "notes: draft.txt"] {
            assert!(!unsafe_entry(ok), "{ok}");
        }
        assert!(link_escapes(Path::new("up"), Path::new("..")));
        assert!(link_escapes(Path::new("a/up"), Path::new("../../etc")));
        assert!(link_escapes(Path::new("a/abs"), Path::new("/etc/passwd")));
        assert!(!link_escapes(Path::new("a/sib"), Path::new("../b/file")));
        assert!(!link_escapes(Path::new("a/b/c"), Path::new("../../top")));
        assert!(!link_escapes(Path::new("here"), Path::new("./x/y")));
    }

    #[test]
    fn zip_names_and_arguments() {
        let dir = scratch("zipname");
        std::fs::create_dir(dir.join("site.v2")).unwrap();
        assert_eq!(zip_name(&[dir.join("report.pdf")]), "report.zip");
        assert_eq!(zip_name(&[dir.join("site.v2")]), "site.v2.zip", "a folder keeps its dots");
        assert_eq!(zip_name(&[dir.join("a"), dir.join("b")]), format!("{}.zip", crate::i18n::t("archive_name")));
        let args = compress_args(&[PathBuf::from("/x/y/-rf"), PathBuf::from("/x/z/b c")], Path::new("/x/out.zip"));
        let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["--format", "zip", "-c", "-v", "-f", "/x/out.zip", "-C", "/x/y", "./-rf", "-C", "/x/z", "b c"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("os-files-archive-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// One ustar entry: a 512-byte header and its data padded to 512.
    fn tar_entry(name: &str, kind: u8, link: &str, data: &[u8]) -> Vec<u8> {
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..107].copy_from_slice(if kind == b'5' { b"0000755" } else { b"0000644" });
        h[108..115].copy_from_slice(b"0001750");
        h[116..123].copy_from_slice(b"0001750");
        h[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        h[136..147].copy_from_slice(b"14700000000");
        h[156] = kind;
        h[157..157 + link.len()].copy_from_slice(link.as_bytes());
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|&b| b as u32).sum();
        h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        let mut v = h.to_vec();
        v.extend_from_slice(data);
        v.resize(v.len().div_ceil(512) * 512, 0);
        v
    }

    fn tar(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut v: Vec<u8> = entries.concat();
        v.extend_from_slice(&[0u8; 1024]);
        v
    }

    /// `dir`'s names, sorted (to see that nothing else was written).
    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn crafted_archives_never_write_outside_their_folder() {
        if !crate::fsops::have("bsdtar") {
            eprintln!("bsdtar is not installed: skipped");
            return;
        }
        let root = scratch("traversal");
        let inbox = root.join("in");
        std::fs::create_dir(&inbox).unwrap();
        let run = |name: &str, bytes: Vec<u8>| {
            let a = root.join(name);
            std::fs::write(&a, bytes).unwrap();
            let p = Progress::default();
            let out = extract(&a, &inbox, &p);
            std::fs::remove_file(&a).unwrap();
            out
        };

        // `..` and absolute names: refused before anything is written.
        let out = run("dots.tar", tar(&[tar_entry("ok.txt", b'0', "", b"fine"), tar_entry("../evil.txt", b'0', "", b"pwned")]));
        assert!(out.error.as_deref().is_some_and(|e| e.contains("../evil.txt")), "{:?}", out.error);
        let out = run("abs.tar", tar(&[tar_entry("/tmp/os-files-abs-evil.txt", b'0', "", b"pwned")]));
        assert!(out.error.is_some());
        assert!(!Path::new("/tmp/os-files-abs-evil.txt").exists());
        assert!(!root.join("evil.txt").exists());
        assert_eq!(names(&inbox), Vec::<String>::new(), "no folder and no staging left behind");

        // Writing through a link that leaves the folder: bsdtar refuses, nothing lands outside.
        let out = run("through.tar", tar(&[tar_entry("out", b'2', "../..", b""), tar_entry("out/escaped.txt", b'0', "", b"pwned")]));
        assert!(out.error.is_some(), "the write through the link fails");
        assert!(!root.join("escaped.txt").exists() && !root.parent().unwrap().join("escaped.txt").exists());
        assert_eq!(names(&inbox), Vec::<String>::new());

        // A link alone that points outside: the archive extracts, the link is dropped.
        let out = run("links.tar", tar(&[tar_entry("pack/", b'5', "", b""), tar_entry("pack/etc", b'2', "/etc", b""), tar_entry("pack/up", b'2', "../../..", b""), tar_entry("pack/near", b'2', "file.txt", b""), tar_entry("pack/file.txt", b'0', "", b"hello")]));
        assert_eq!(out.error, None);
        assert_eq!(out.dropped_links, 2);
        let made = &out.done[0].1;
        assert_eq!(made, &inbox.join("links"));
        assert_eq!(names(made), vec!["pack"]);
        assert_eq!(names(&made.join("pack")), vec!["file.txt", "near"]);
        assert_eq!(std::fs::read_to_string(made.join("pack/near")).unwrap(), "hello");

        // Again: a second folder, never into the first.
        let out = run("links.tar", tar(&[tar_entry("one.txt", b'0', "", b"1")]));
        assert_eq!(out.done[0].1, inbox.join("links 2"));
        // A single top folder named like the archive is the result itself.
        let out = run("site.tar", tar(&[tar_entry("site/", b'5', "", b""), tar_entry("site/index.html", b'0', "", b"<p>")]));
        assert_eq!(out.done[0].1, inbox.join("site"));
        assert_eq!(names(&inbox.join("site")), vec!["index.html"]);
        assert!(names(&inbox).iter().all(|n| !n.starts_with('.')), "no staging folder left: {:?}", names(&inbox));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn compress_then_extract_round_trips() {
        if !crate::fsops::have("bsdtar") {
            eprintln!("bsdtar is not installed: skipped");
            return;
        }
        let root = scratch("roundtrip");
        std::fs::create_dir_all(root.join("docs/sub")).unwrap();
        std::fs::write(root.join("docs/a.txt"), b"alpha").unwrap();
        std::fs::write(root.join("docs/sub/b.txt"), b"beta").unwrap();
        std::fs::write(root.join("-dash.txt"), b"dash").unwrap();
        let p = Progress::default();
        let out = compress(&[root.join("docs"), root.join("-dash.txt")], &root, &p);
        assert_eq!(out.error, None);
        let zip = out.done[0].1.clone();
        assert_eq!(zip.file_name().unwrap().to_string_lossy(), format!("{}.zip", crate::i18n::t("archive_name")));
        assert_eq!(p.done.load(Ordering::Relaxed), p.total.load(Ordering::Relaxed), "every file counted");
        assert_eq!(detect(&zip), Some(Format::Zip));
        let mut listed = list(&zip).unwrap();
        listed.sort();
        assert!(listed.iter().all(|e| !e.starts_with('/') && !e.contains("..")), "{listed:?}");
        let out = extract(&zip, &root, &Progress::default());
        assert_eq!(out.error, None);
        let made = &out.done[0].1;
        assert_eq!(std::fs::read_to_string(made.join("docs/sub/b.txt")).unwrap(), "beta");
        assert_eq!(std::fs::read_to_string(made.join("-dash.txt")).unwrap(), "dash");
        let _ = std::fs::remove_dir_all(&root);
    }
}
