//! Copy and move jobs on a worker thread: byte progress, cancel between chunks, a conflict policy,
//! and the undo record of every operation the user can take back with Ctrl+Z. Extracting and
//! compressing (archive.rs) report through the same `Progress`, counted in entries.
use crate::fsops;
use crate::trash::{self, Trashed};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Copy,
    Move,
    /// An archive into a new folder beside it (archive.rs).
    Extract,
    /// The selection into a new zip.
    Compress,
}

impl Kind {
    /// The status line while it runs ("Copying 3").
    pub fn running_key(self) -> &'static str {
        match self {
            Kind::Copy => "copying_n",
            Kind::Move => "moving_n",
            Kind::Extract => "extracting_n",
            Kind::Compress => "compressing_n",
        }
    }

    /// The status line when it is done ("3 copied").
    pub fn done_key(self) -> &'static str {
        match self {
            Kind::Copy => "copied_done",
            Kind::Move => "moved_done",
            Kind::Extract => "extracted_done",
            Kind::Compress => "compressed_done",
        }
    }

    pub fn icon(self) -> os_ui::icons::Icon {
        use os_ui::icons::Icon;
        match self {
            Kind::Copy => Icon::Copy,
            Kind::Move => Icon::FolderInput,
            Kind::Extract => Icon::FolderOpen,
            Kind::Compress => Icon::FileArchive,
        }
    }
}

/// What to do when the destination already has an item with the same name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Conflict {
    /// The existing item goes to the trash first (so undo can bring it back).
    Replace,
    KeepBoth,
    Skip,
}

#[derive(Default, Debug)]
pub struct Outcome {
    /// (source, destination) of every item that was copied or moved.
    pub done: Vec<(PathBuf, PathBuf)>,
    pub replaced: Vec<Trashed>,
    pub error: Option<String>,
    pub canceled: bool,
    /// Links an extraction removed because they pointed outside its folder.
    pub dropped_links: usize,
}

/// Shared between the worker and the UI, which polls it while the job runs.
#[derive(Default)]
pub struct Progress {
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    pub outcome: Mutex<Option<Outcome>>,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed).max(1);
        (self.done.load(Ordering::Relaxed) as f64 / total as f64).clamp(0.0, 1.0) as f32
    }
}

/// An operation that Ctrl+Z can take back.
#[derive(Debug)]
pub enum Undo {
    Trashed(Vec<Trashed>),
    Moved { pairs: Vec<(PathBuf, PathBuf)>, replaced: Vec<Trashed> },
    Copied { created: Vec<PathBuf>, replaced: Vec<Trashed> },
    Renamed { from: PathBuf, to: PathBuf },
    Created(PathBuf),
}

impl Undo {
    pub fn from_outcome(kind: Kind, o: &Outcome) -> Option<Undo> {
        if o.done.is_empty() && o.replaced.is_empty() {
            return None;
        }
        Some(match kind {
            Kind::Move => Undo::Moved { pairs: o.done.clone(), replaced: o.replaced.clone() },
            Kind::Copy => Undo::Copied { created: o.done.iter().map(|(_, d)| d.clone()).collect(), replaced: o.replaced.clone() },
            // The new folder or zip goes to the trash.
            Kind::Extract | Kind::Compress => Undo::Copied { created: o.done.iter().map(|(_, d)| d.clone()).collect(), replaced: Vec::new() },
        })
    }

    /// Takes the operation back (blocking; run it off the UI thread). Copies and created items go
    /// to the trash rather than being deleted, so an undo never loses data either.
    pub fn run(self) -> std::io::Result<()> {
        match self {
            Undo::Trashed(items) => items.iter().try_for_each(|t| trash::restore(t).map(|_| ())),
            Undo::Moved { pairs, replaced } => {
                for (from, to) in pairs.iter().rev() {
                    move_path(to, from)?;
                }
                replaced.iter().try_for_each(|t| trash::restore(t).map(|_| ()))
            }
            Undo::Copied { created, replaced } => {
                created.iter().try_for_each(|p| trash::trash(p).map(|_| ()))?;
                replaced.iter().try_for_each(|t| trash::restore(t).map(|_| ()))
            }
            Undo::Renamed { from, to } => std::fs::rename(to, from),
            Undo::Created(p) => {
                let empty = std::fs::read_dir(&p).map(|mut rd| rd.next().is_none()).unwrap_or(false)
                    || std::fs::metadata(&p).map(|m| m.is_file() && m.len() == 0).unwrap_or(false);
                if empty {
                    trash::delete_forever(&p)
                } else {
                    trash::trash(&p).map(|_| ())
                }
            }
        }
    }
}

/// Sources whose name already exists in `dest` (a copy into its own folder is not a conflict:
/// it always makes "name 2").
pub fn conflicts(sources: &[PathBuf], dest: &Path) -> Vec<PathBuf> {
    sources
        .iter()
        .filter(|s| s.parent() != Some(dest))
        .filter(|s| s.file_name().map_or(false, |n| std::fs::symlink_metadata(dest.join(n)).is_ok()))
        .cloned()
        .collect()
}

/// Starts a copy or move of `sources` into `dest` on its own thread.
pub fn start(kind: Kind, sources: Vec<PathBuf>, dest: PathBuf, policy: Conflict) -> Arc<Progress> {
    let progress = Arc::new(Progress::default());
    let p = progress.clone();
    std::thread::spawn(move || {
        let total: u64 = sources.iter().map(|s| tree_size(s)).sum();
        p.total.store(total.max(1), Ordering::Relaxed);
        let outcome = run(kind, &sources, &dest, policy, &p);
        *p.outcome.lock().unwrap() = Some(outcome);
        p.finished.store(true, Ordering::Release);
    });
    progress
}

fn run(kind: Kind, sources: &[PathBuf], dest: &Path, policy: Conflict, p: &Progress) -> Outcome {
    let mut out = Outcome::default();
    for src in sources {
        if p.cancel.load(Ordering::Relaxed) {
            out.canceled = true;
            break;
        }
        let Some(name) = src.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        if kind == Kind::Move && src.parent() == Some(dest) {
            continue;
        }
        if dest.starts_with(src) {
            out.error = Some(format!("{name}: {}", crate::i18n::t("into_itself")));
            break;
        }
        let mut target = dest.join(&name);
        if std::fs::symlink_metadata(&target).is_ok() {
            if src.parent() == Some(dest) {
                target = fsops::free_name(dest, &name);
            } else {
                match policy {
                    Conflict::Skip => continue,
                    Conflict::KeepBoth => target = fsops::free_name(dest, &name),
                    Conflict::Replace => match trash::trash(&target) {
                        Ok(t) => out.replaced.push(t),
                        Err(e) => {
                            out.error = Some(format!("{name}: {e}"));
                            break;
                        }
                    },
                }
            }
        }
        let result = match kind {
            // Archives run in archive.rs, never through here.
            Kind::Copy | Kind::Extract | Kind::Compress => copy_tree(src, &target, p),
            Kind::Move => match std::fs::rename(src, &target) {
                Ok(()) => {
                    p.done.fetch_add(tree_size(&target), Ordering::Relaxed);
                    Ok(())
                }
                Err(e) if e.raw_os_error() == Some(libc::EXDEV) => copy_tree(src, &target, p).and_then(|_| trash::delete_forever(src)),
                Err(e) => Err(e),
            },
        };
        match result {
            Ok(()) => out.done.push((src.clone(), target)),
            Err(e) => {
                // A cancel or a failure leaves no half-written item behind.
                let _ = trash::delete_forever(&target);
                if e.kind() == std::io::ErrorKind::Interrupted {
                    out.canceled = true;
                } else {
                    out.error = Some(format!("{name}: {e}"));
                }
                break;
            }
        }
    }
    out
}

/// Bytes under `path` (symlinks count as zero).
pub fn tree_size(path: &Path) -> u64 {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::read_dir(path).map(|rd| rd.flatten().map(|e| tree_size(&e.path())).sum()).unwrap_or(0),
        Ok(m) if m.is_file() => m.len(),
        _ => 0,
    }
}

/// rename(), falling back to copy + remove across filesystems.
pub fn move_path(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            copy_tree(from, to, &Progress::default())?;
            trash::delete_forever(from)
        }
        Err(e) => Err(e),
    }
}

/// Copies a file, folder or symlink. Large files go in 1 MiB chunks so the job can report progress
/// and stop on cancel (returning `Interrupted`).
fn copy_tree(from: &Path, to: &Path, p: &Progress) -> std::io::Result<()> {
    let cancelled = || std::io::Error::new(std::io::ErrorKind::Interrupted, "canceled");
    if p.cancel.load(Ordering::Relaxed) {
        return Err(cancelled());
    }
    let meta = std::fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        std::os::unix::fs::symlink(std::fs::read_link(from)?, to)
    } else if meta.is_dir() {
        std::fs::create_dir(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()), p)?;
        }
        std::fs::set_permissions(to, meta.permissions())
    } else if meta.len() < 8 << 20 {
        std::fs::copy(from, to)?;
        p.done.fetch_add(meta.len(), Ordering::Relaxed);
        Ok(())
    } else {
        let mut src = std::fs::File::open(from)?;
        let mut dst = std::fs::OpenOptions::new().write(true).create_new(true).open(to)?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            if p.cancel.load(Ordering::Relaxed) {
                return Err(cancelled());
            }
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n])?;
            p.done.fetch_add(n as u64, Ordering::Relaxed);
        }
        std::fs::set_permissions(to, meta.permissions())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(p: &Progress) -> Outcome {
        while !p.finished.load(Ordering::Acquire) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        p.outcome.lock().unwrap().take().unwrap()
    }

    #[test]
    fn copy_move_conflicts_and_undo() {
        let base = std::env::temp_dir().join(format!("os-files-jobs-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(a.join("dir/sub")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("dir/sub/x.txt"), "x").unwrap();
        std::fs::write(a.join("f.txt"), "new").unwrap();
        std::fs::write(b.join("f.txt"), "old").unwrap();

        let src = vec![a.join("dir"), a.join("f.txt")];
        assert_eq!(conflicts(&src, &b), vec![a.join("f.txt")]);

        let o = wait(&start(Kind::Copy, src.clone(), b.clone(), Conflict::KeepBoth));
        assert!(o.error.is_none(), "{o:?}");
        assert_eq!(std::fs::read_to_string(b.join("dir/sub/x.txt")).unwrap(), "x");
        assert_eq!(std::fs::read_to_string(b.join("f 2.txt")).unwrap(), "new");

        // A copy into the same folder duplicates.
        let o = wait(&start(Kind::Copy, vec![a.join("f.txt")], a.clone(), Conflict::Skip));
        assert_eq!(o.done[0].1, a.join("f 2.txt"));

        // Moving into a folder inside itself fails cleanly.
        let o = wait(&start(Kind::Move, vec![a.join("dir")], a.join("dir/sub"), Conflict::Skip));
        assert!(o.error.is_some());

        let o = wait(&start(Kind::Move, vec![a.join("f 2.txt")], b.clone(), Conflict::Skip));
        assert!(o.done.is_empty() && a.join("f 2.txt").exists());

        let o = wait(&start(Kind::Move, vec![a.join("f 2.txt")], base.clone(), Conflict::Skip));
        assert_eq!(o.done.len(), 1);
        Undo::from_outcome(Kind::Move, &o).unwrap().run().unwrap();
        assert!(a.join("f 2.txt").exists() && !base.join("f 2.txt").exists());

        std::fs::remove_dir_all(&base).unwrap();
    }
}
