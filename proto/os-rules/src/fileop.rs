//! Moving and copying files for a rule, safely: both ends in a place a rule may touch (model.rs
//! `place_ok`: inside the home folder, no hidden or protected folder, checked again after resolving
//! links), regular files only, and never over an existing file. A move is a hard link plus unlink (atomic, fails
//! if the target exists) and falls back to an exclusive copy across file systems.
use crate::model::place_ok;
use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Move,
    Copy,
}

/// Where a file went.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// The real path of a folder (or of its nearest existing ancestor plus the rest), in a place a rule may
/// touch inside the real home.
fn real_inside(p: &Path, home: &Path) -> Result<PathBuf, String> {
    let real_home = home.canonicalize().map_err(|e| format!("home folder: {e}"))?;
    let mut base = p.to_path_buf();
    let mut rest = Vec::new();
    while !base.exists() {
        let Some(name) = base.file_name().map(|n| n.to_os_string()) else { break };
        rest.push(name);
        if !base.pop() {
            break;
        }
    }
    let mut real = base.canonicalize().map_err(|e| format!("{}: {e}", base.display()))?;
    for n in rest.into_iter().rev() {
        real.push(n);
    }
    if !real.starts_with(&real_home) || real == real_home && p != home {
        return Err(format!("{} is outside your home folder", p.display()));
    }
    if real != real_home {
        place_ok(&real, &real_home)?;
    }
    Ok(real)
}

/// Checks a move or copy of `from` into the folder `to_dir` without doing it; the target path.
pub fn plan(from: &Path, to_dir: &Path, home: &Path) -> Result<PathBuf, String> {
    place_ok(from, home)?;
    place_ok(to_dir, home)?;
    let meta = std::fs::symlink_metadata(from).map_err(|e| format!("{}: {e}", from.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!("{} is not a regular file", from.display()));
    }
    let parent = from.parent().ok_or("no parent folder")?;
    real_inside(parent, home)?;
    let dir = real_inside(to_dir, home)?;
    if dir.exists() && !dir.is_dir() {
        return Err(format!("{} is not a folder", to_dir.display()));
    }
    let name = from.file_name().ok_or("no file name")?;
    let target = to_dir.join(name);
    if std::fs::symlink_metadata(&target).is_ok() {
        return Err(format!("{} already exists (never overwritten)", target.display()));
    }
    if target == from {
        return Err("the file is already there".into());
    }
    Ok(target)
}

/// An exclusive copy: fails if `to` exists; a partial copy is removed.
fn copy_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut src = std::fs::File::open(from)?;
    let mut dst = OpenOptions::new().write(true).create_new(true).open(to)?;
    let done = std::io::copy(&mut src, &mut dst).and_then(|_| dst.sync_all()).and_then(|_| {
        let perms = src.metadata()?.permissions();
        std::fs::set_permissions(to, perms)
    });
    if done.is_err() {
        let _ = std::fs::remove_file(to);
    }
    done
}

/// Moves or copies `from` into the folder `to_dir` (created if missing).
pub fn run(op: Op, from: &Path, to_dir: &Path, home: &Path) -> Result<Done, String> {
    let target = plan(from, to_dir, home)?;
    std::fs::create_dir_all(to_dir).map_err(|e| format!("{}: {e}", to_dir.display()))?;
    // Created now: check again where it really is.
    real_inside(to_dir, home)?;
    let exists = |e: std::io::Error| {
        if e.kind() == ErrorKind::AlreadyExists {
            format!("{} already exists (never overwritten)", target.display())
        } else {
            format!("{}: {e}", target.display())
        }
    };
    match op {
        Op::Copy => copy_new(from, &target).map_err(exists)?,
        Op::Move => match std::fs::hard_link(from, &target) {
            Ok(()) => std::fs::remove_file(from).map_err(|e| format!("{}: {e}", from.display()))?,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(exists(e)),
            // Another file system (or one without hard links): copy, then remove the original.
            Err(_) => {
                copy_new(from, &target).map_err(exists)?;
                std::fs::remove_file(from).map_err(|e| format!("{}: {e}", from.display()))?;
            }
        },
    }
    Ok(Done { from: from.to_path_buf(), to: target })
}

/// Undoes a move: the file goes back where it was (never over a file that appeared there since).
pub fn undo_move(done: &Done, home: &Path) -> Result<(), String> {
    let back = done.from.parent().ok_or("no parent folder")?;
    run(Op::Move, &done.to, back, home).map(|_| ())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A fresh fake home folder under the system temp dir.
    pub(crate) fn fake_home(tag: &str) -> PathBuf {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let h = std::env::temp_dir().join(format!("os-rules-test-{tag}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&h).expect("temp home");
        h.canonicalize().expect("real path")
    }

    #[test]
    fn moves_and_copies_inside_home_only() {
        let home = fake_home("fileop");
        let dl = home.join("Downloads");
        std::fs::create_dir_all(&dl).unwrap();
        std::fs::write(dl.join("a.pdf"), b"pdf").unwrap();
        let done = run(Op::Move, &dl.join("a.pdf"), &home.join("Documents/PDF"), &home).expect("move");
        assert_eq!(done.to, home.join("Documents/PDF/a.pdf"));
        assert!(!dl.join("a.pdf").exists() && done.to.exists());
        // Undo puts it back.
        undo_move(&done, &home).expect("undo");
        assert!(dl.join("a.pdf").exists() && !done.to.exists());
        // Copy, then a second copy is refused (never overwritten).
        run(Op::Copy, &dl.join("a.pdf"), &home.join("Backup"), &home).expect("copy");
        assert_eq!(std::fs::read(home.join("Backup/a.pdf")).unwrap(), b"pdf");
        let e = run(Op::Copy, &dl.join("a.pdf"), &home.join("Backup"), &home).unwrap_err();
        assert!(e.contains("already exists"), "{e}");
        std::fs::write(home.join("Backup/b.pdf"), b"old").unwrap();
        std::fs::write(dl.join("b.pdf"), b"new").unwrap();
        assert!(run(Op::Move, &dl.join("b.pdf"), &home.join("Backup"), &home).unwrap_err().contains("already exists"));
        assert_eq!(std::fs::read(home.join("Backup/b.pdf")).unwrap(), b"old", "the old file is untouched");
        assert!(dl.join("b.pdf").exists(), "the source stays");
        // Outside home: refused, lexically and through ".." and links.
        let outside = std::env::temp_dir();
        assert!(run(Op::Copy, &dl.join("a.pdf"), &outside, &home).unwrap_err().contains("outside"));
        assert!(run(Op::Copy, &dl.join("a.pdf"), &home.join("../x"), &home).unwrap_err().contains("outside"));
        assert!(run(Op::Copy, Path::new("/etc/hostname"), &home.join("x"), &home).unwrap_err().contains("outside"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, home.join("escape")).unwrap();
            assert!(run(Op::Copy, &dl.join("a.pdf"), &home.join("escape/sub"), &home).unwrap_err().contains("outside"));
            std::os::unix::fs::symlink("/etc/hostname", dl.join("link.pdf")).unwrap();
            assert!(run(Op::Move, &dl.join("link.pdf"), &home.join("Docs"), &home).unwrap_err().contains("not a regular file"));
        }
        // Folders and missing files.
        assert!(run(Op::Move, &dl, &home.join("Docs"), &home).unwrap_err().contains("not a regular file"));
        assert!(run(Op::Move, &dl.join("none.pdf"), &home.join("Docs"), &home).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn hidden_protected_and_program_folders_are_refused_both_ways() {
        let home = fake_home("protect");
        let dl = home.join("Downloads");
        std::fs::create_dir_all(&dl).unwrap();
        std::fs::write(dl.join("evil.desktop"), b"[Desktop Entry]").unwrap();
        let file = dl.join("evil.desktop");
        // Persistence and command shadowing: autostart, ~/.local/bin, ~/bin, the agent's config, the rules.
        for to in [".config/autostart", ".local/bin", "bin", ".config/opencode", ".config/os/rules", ".local/state/os-shell", "Documents/.hidden"] {
            let e = run(Op::Copy, &file, &home.join(to), &home).unwrap_err();
            assert!(e.contains("hidden or protected") || e.contains("programs"), "{to}: {e}");
            assert!(!home.join(to).join("evil.desktop").exists(), "{to}");
        }
        // Exfiltration: a key copied out of ~/.ssh, or a hidden file out of a plain folder.
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id_ed25519"), b"key").unwrap();
        std::fs::write(dl.join(".token"), b"t").unwrap();
        for from in [home.join(".ssh/id_ed25519"), dl.join(".token")] {
            assert!(run(Op::Copy, &from, &home.join("Public"), &home).unwrap_err().contains("hidden or protected"), "{}", from.display());
        }
        assert!(!home.join("Public").exists());
        // Through a link to a hidden folder: the resolved place is checked too.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(home.join(".ssh"), home.join("Keys")).unwrap();
            assert!(run(Op::Copy, &home.join("Keys/id_ed25519"), &home.join("Public"), &home).unwrap_err().contains("hidden or protected"));
            std::fs::create_dir_all(home.join(".config/autostart")).unwrap();
            std::os::unix::fs::symlink(home.join(".config/autostart"), home.join("Start")).unwrap();
            assert!(run(Op::Copy, &file, &home.join("Start"), &home).unwrap_err().contains("hidden or protected"));
        }
        // A file straight in the home folder may still be filed away.
        std::fs::write(home.join("a.pdf"), b"pdf").unwrap();
        run(Op::Move, &home.join("a.pdf"), &home.join("Documents"), &home).expect("from the home folder");
        let _ = std::fs::remove_dir_all(&home);
    }
}
