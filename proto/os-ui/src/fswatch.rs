//! Wakes on a change to a few files, with inotify on their folders (no polling, no timers). One
//! thread per call sleeps in read(2) and calls back when a watched file is written, replaced (a temp
//! file renamed over it), made or removed. A folder that does not exist yet is waited for through its
//! nearest existing parent, so a file whose folder appears later is still seen.
//!
//! No GPUI here: os-backdrop includes this module (`#[path]`) too.
use std::collections::HashMap;
use std::ffi::{CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Watches `files`; `on_change` runs on the watcher's thread after each read that touched one of them
/// (or made a folder on the way to one). Err when inotify is not available.
pub fn spawn(files: Vec<PathBuf>, mut on_change: impl FnMut() + Send + 'static) -> std::io::Result<()> {
    // SAFETY: plain inotify_init1 with no pointers.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    std::thread::Builder::new().name("fswatch".into()).spawn(move || {
        let mut watches = Watches { fd, wd: HashMap::new() };
        watches.arm(&files);
        let mut buf = [0u8; 4096];
        loop {
            // SAFETY: the buffer outlives the call and its length is passed.
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return;
            }
            let events = parse(&buf[..n as usize]);
            let hit = events.iter().any(|(wd, name)| watches.wd.get(wd).is_some_and(|dir| touches(dir, name, &files)));
            // A folder made or removed on the way: watch again from the deepest one that exists now.
            if watches.arm(&files) || hit {
                on_change();
            }
        }
    })?;
    Ok(())
}

struct Watches {
    fd: i32,
    /// Watch descriptor -> the folder it watches.
    wd: HashMap<i32, PathBuf>,
}

impl Watches {
    /// Watches the deepest existing folder on the way to each file. True when a folder that holds one
    /// of the files is watched now and was not before (the file may be there already).
    fn arm(&mut self, files: &[PathBuf]) -> bool {
        let mut new_home = false;
        for file in files {
            let Some(dir) = file.parent() else { continue };
            let Some(at) = dir.ancestors().find(|d| d.is_dir()) else { continue };
            if self.wd.values().any(|d| d == at) {
                continue;
            }
            let Ok(c) = CString::new(at.as_os_str().as_bytes()) else { continue };
            let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_MOVED_FROM | libc::IN_CREATE | libc::IN_DELETE | libc::IN_ATTRIB | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF;
            // SAFETY: a valid C string for the path; the descriptor is this thread's.
            let wd = unsafe { libc::inotify_add_watch(self.fd, c.as_ptr(), mask) };
            if wd >= 0 {
                self.wd.insert(wd, at.to_path_buf());
                new_home |= at == dir;
            }
        }
        // Folders that went away: their watches went with them.
        self.wd.retain(|_, d| d.is_dir());
        new_home
    }
}

/// The events in a read: (watch descriptor, file name; empty for the folder itself).
fn parse(buf: &[u8]) -> Vec<(i32, Vec<u8>)> {
    let head = std::mem::size_of::<libc::inotify_event>();
    let mut out = Vec::new();
    let mut at = 0;
    while at + head <= buf.len() {
        // SAFETY: at least one header's bytes are there; read_unaligned copes with any alignment.
        let ev = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(at).cast::<libc::inotify_event>()) };
        let end = (at + head + ev.len as usize).min(buf.len());
        let name: Vec<u8> = buf[at + head..end].iter().copied().take_while(|b| *b != 0).collect();
        out.push((ev.wd, name));
        at = end;
    }
    out
}

/// An event named `name` in `dir` concerns one of the files: the file itself, or a folder on the way to one.
fn touches(dir: &Path, name: &[u8], files: &[PathBuf]) -> bool {
    let path = dir.join(OsStr::from_bytes(name));
    files.iter().any(|f| *f == path || (!name.is_empty() && f.starts_with(&path)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn a_replaced_file_wakes_and_a_neighbour_does_not() {
        let root = std::env::temp_dir().join(format!("os-ui-fswatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // The watched file's folder does not exist yet.
        let file = root.join("config/os/settings.json");
        let (tx, rx) = channel();
        spawn(vec![file.clone()], move || {
            let _ = tx.send(());
        })
        .unwrap();
        let quiet = |rx: &std::sync::mpsc::Receiver<()>| {
            std::thread::sleep(Duration::from_millis(100));
            while rx.try_recv().is_ok() {}
        };
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        quiet(&rx);
        std::fs::write(root.join("config/os/other.json"), "{}").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "a neighbour file is no change");
        // Written through a temp file and a rename, as Settings does.
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, "{\"theme\":\"graphite\"}").unwrap();
        std::fs::rename(&tmp, &file).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "the rename wakes");
        quiet(&rx);
        std::fs::write(&file, "{}").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "a write in place wakes");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn events_name_files_and_folders_on_the_way() {
        let files = [PathBuf::from("/h/.config/os/settings.json")];
        assert!(touches(Path::new("/h/.config/os"), b"settings.json", &files));
        assert!(!touches(Path::new("/h/.config/os"), b"grants.json", &files));
        assert!(touches(Path::new("/h/.config"), b"os", &files), "the folder appearing");
        assert!(!touches(Path::new("/h/.config"), b"gtk-3.0", &files));
    }
}
