//! The known reclaimable places and how to take them back, plus the delete confirm.
//!
//! - User caches (~/.cache, cargo's, npm's, pip's) and old Rust `target` folders: their contents go to
//!   the freedesktop trash (os-files' trash.rs). Nothing here deletes for good without two confirms.
//! - Root-owned places (pacman's package cache, the journal, Docker) are suggestions only: the
//!   command is shown and can be copied; os-disk never runs anything as root.
//! - The trash itself: emptying it is a permanent delete, so it takes the second confirm.
use crate::scan::{self, Options};
use crate::trash;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A target folder untouched this long is old.
pub const OLD_TARGET: Duration = Duration::from_secs(14 * 24 * 3600);
/// How deep under home old target folders are looked for.
const TARGET_DEPTH: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Move each item inside these folders to the trash.
    TrashContents,
    /// Move these folders to the trash.
    TrashEach,
    /// Empty the trash (permanent: two confirms).
    EmptyTrash,
    /// Root's business: show the command, never run it.
    Suggest(&'static str),
}

#[derive(Clone, Debug)]
pub struct Candidate {
    /// i18n key of its name; also its id.
    pub key: &'static str,
    /// i18n key of its one-line note.
    pub note: &'static str,
    pub paths: Vec<PathBuf>,
    /// None: it could not be read (root owns it).
    pub size: Option<u64>,
    pub act: Act,
}

/// Where to look: the user's home, the system root (`/`; the tests pass a temp tree) and the trash.
pub struct Places {
    pub home: PathBuf,
    pub sys: PathBuf,
    pub trash: PathBuf,
    pub now: SystemTime,
}

impl Places {
    pub fn system() -> Places {
        Places { home: crate::fsops::home(), sys: PathBuf::from("/"), trash: trash::home_trash(), now: SystemTime::now() }
    }
}

/// The size of a folder tree (on one filesystem); None when it can't be read at all.
pub fn size_of(p: &Path) -> Option<u64> {
    std::fs::read_dir(p).ok()?;
    let t = scan::run(p, Options { one_fs: true, threads: 2, ..Default::default() });
    Some(t.size())
}

fn sum(paths: &[PathBuf]) -> Option<u64> {
    let sizes: Vec<u64> = paths.iter().filter_map(|p| size_of(p)).collect();
    (!sizes.is_empty()).then(|| sizes.iter().sum())
}

/// Is `dir` a cargo build folder (cargo marks it with CACHEDIR.TAG and .rustc_info.json)?
pub fn is_target(dir: &Path) -> bool {
    dir.file_name().is_some_and(|n| n == "target") && (dir.join(".rustc_info.json").is_file() || dir.join("CACHEDIR.TAG").is_file() && dir.join("debug").is_dir() || dir.join("release").is_dir() && dir.join("CACHEDIR.TAG").is_file())
}

/// The last time a build wrote to a target folder.
fn last_build(dir: &Path) -> Option<SystemTime> {
    [".rustc_info.json", "debug", "release", "CACHEDIR.TAG"].iter().filter_map(|n| std::fs::metadata(dir.join(n)).and_then(|m| m.modified()).ok()).max()
}

/// Old cargo target folders under `home`: not built in `OLD_TARGET`. Hidden folders and
/// node_modules are skipped (caches are listed on their own).
pub fn old_targets(home: &Path, now: SystemTime) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(home.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if !ft.is_dir() {
                continue;
            }
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name == "node_modules" {
                continue;
            }
            let p = e.path();
            if is_target(&p) {
                if last_build(&p).is_some_and(|t| now.duration_since(t).is_ok_and(|age| age >= OLD_TARGET)) {
                    out.push(p);
                }
                continue;
            }
            if depth + 1 < TARGET_DEPTH {
                stack.push((p, depth + 1));
            }
        }
    }
    out.sort();
    out
}

/// Every reclaimable place that exists here, with its size. Slow (it measures): call it off the UI
/// thread.
pub fn detect(at: &Places, have: impl Fn(&str) -> bool) -> Vec<Candidate> {
    let mut out = Vec::new();
    let exists = |p: &PathBuf| p.is_dir();
    let mut add = |key: &'static str, note: &'static str, paths: Vec<PathBuf>, act: Act| {
        let paths: Vec<PathBuf> = paths.into_iter().filter(exists).collect();
        if paths.is_empty() {
            return;
        }
        let size = sum(&paths);
        // A user place that holds nothing is not worth a row; a root one that can't be read is.
        if size == Some(0) {
            return;
        }
        out.push(Candidate { key, note, paths, size, act });
    };
    let (h, s) = (&at.home, &at.sys);
    add("c_pacman", "n_pacman", vec![s.join("var/cache/pacman/pkg")], Act::Suggest("sudo paccache -rk2"));
    // ~/.cache without os-disk's own cache (the scans it keeps) and pip's (its own row).
    let cache = h.join(".cache");
    add("c_cache", "n_cache", vec![cache.clone()], Act::TrashContents);
    add("c_trash", "n_trash", vec![at.trash.join("files")], Act::EmptyTrash);
    add("c_journal", "n_journal", vec![s.join("var/log/journal")], Act::Suggest("sudo journalctl --vacuum-size=200M"));
    add("c_cargo", "n_cargo", vec![h.join(".cargo/registry/cache"), h.join(".cargo/registry/src"), h.join(".cargo/git/checkouts")], Act::TrashContents);
    add("c_npm", "n_npm", vec![h.join(".npm/_cacache")], Act::TrashContents);
    add("c_pip", "n_pip", vec![cache.join("pip")], Act::TrashContents);
    add("c_targets", "n_targets", old_targets(h, at.now), Act::TrashEach);
    if s.join("var/lib/docker").is_dir() || have("docker") {
        // Docker's data is root's: no size without root, the command says what it would free.
        let p = s.join("var/lib/docker");
        let size = size_of(&p);
        out.push(Candidate { key: "c_docker", note: "n_docker", paths: vec![p], size, act: Act::Suggest("docker system prune") });
    }
    out
}

/// What a candidate's key does to the files: the items it trashes (os-disk's own cache kept).
pub fn items(c: &Candidate, own_cache: &Path) -> Vec<PathBuf> {
    match c.act {
        Act::TrashEach => c.paths.clone(),
        Act::TrashContents => c
            .paths
            .iter()
            .flat_map(|p| std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()))
            .filter(|p| p != own_cache)
            .collect(),
        Act::EmptyTrash | Act::Suggest(_) => Vec::new(),
    }
}

// ------------------------------------------------------------------------------------- deleting

/// What a confirmed delete does.
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub targets: Vec<PathBuf>,
    /// Permanent (only after the second confirm); otherwise the trash.
    pub forever: bool,
    /// Empty the trash (always permanent).
    pub empty_trash: bool,
}

/// The confirm in the status line. Trash takes one confirm, a permanent delete two.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Confirm {
    #[default]
    Idle,
    /// "Move <label> to the trash?"
    Trash { targets: Vec<PathBuf>, label: String },
    /// "Delete <label> for good?" then (second) "This can't be undone. Delete?"
    Forever { targets: Vec<PathBuf>, label: String, second: bool, empty_trash: bool },
}

impl Confirm {
    pub fn trash(targets: Vec<PathBuf>, label: String) -> Confirm {
        if targets.is_empty() {
            Confirm::Idle
        } else {
            Confirm::Trash { targets, label }
        }
    }

    pub fn forever(targets: Vec<PathBuf>, label: String) -> Confirm {
        if targets.is_empty() {
            Confirm::Idle
        } else {
            Confirm::Forever { targets, label, second: false, empty_trash: false }
        }
    }

    pub fn empty_trash(label: String) -> Confirm {
        Confirm::Forever { targets: Vec::new(), label, second: false, empty_trash: true }
    }

    pub fn asking(&self) -> bool {
        *self != Confirm::Idle
    }

    /// One confirm: returns the order once enough confirms are in.
    pub fn confirm(&mut self) -> Option<Order> {
        match std::mem::take(self) {
            Confirm::Idle => None,
            Confirm::Trash { targets, .. } => Some(Order { targets, forever: false, empty_trash: false }),
            Confirm::Forever { targets, label, second: false, empty_trash } => {
                *self = Confirm::Forever { targets, label, second: true, empty_trash };
                None
            }
            Confirm::Forever { targets, second: true, empty_trash, .. } => Some(Order { targets, forever: true, empty_trash }),
        }
    }

    pub fn cancel(&mut self) {
        *self = Confirm::Idle;
    }
}

/// Carries out a confirmed order: each target to the trash, or for good when the order says so.
/// Returns the targets done and the first error.
pub fn perform(order: &Order) -> (Vec<PathBuf>, Option<String>) {
    let mut done = Vec::new();
    let mut error = None;
    if order.empty_trash {
        if let Err(e) = trash::empty() {
            error = Some(e.to_string());
        }
        return (done, error);
    }
    let guard = crate::safety::Guard::system();
    for t in &order.targets {
        if let Err(no) = guard.check(t) {
            error.get_or_insert_with(|| format!("{}: {}", crate::fsops::display_path(t), crate::i18n::t(no.key())));
            continue;
        }
        let r = if order.forever { trash::delete_forever(t) } else { trash::trash(t).map(|_| ()) };
        match r {
            Ok(()) => done.push(t.clone()),
            Err(e) => {
                log::warn!("[delete] {}: {e}", t.display());
                error.get_or_insert_with(|| format!("{}: {e}", crate::fsops::display_path(t)));
            }
        }
    }
    (done, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new(tag: &str) -> Temp {
            let p = std::env::temp_dir().join(format!("os-disk-clean-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Temp(p)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(p: &Path, len: usize) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![b'z'; len]).unwrap();
    }

    fn age(p: &Path, days: u64) {
        let t = SystemTime::now() - Duration::from_secs(days * 24 * 3600);
        let f = std::fs::File::options().write(true).open(p).or_else(|_| std::fs::File::open(p)).unwrap();
        f.set_modified(t).unwrap();
    }

    #[test]
    fn candidates_are_found_with_their_sizes() {
        let t = Temp::new("detect");
        let (home, sys) = (t.0.join("home"), t.0.join("sys"));
        write(&sys.join("var/cache/pacman/pkg/linux-6.12-1-x86_64.pkg.tar.zst"), 5000);
        write(&home.join(".cache/thumbnails/a.png"), 300);
        write(&home.join(".cache/pip/http/b"), 200);
        write(&home.join(".cargo/registry/cache/index/serde.crate"), 700);
        write(&home.join(".npm/_cacache/content/x"), 50);
        write(&home.join(".local/share/Trash/files/old.txt"), 40);
        // An old target folder and a fresh one.
        write(&home.join("code/old/target/debug/app"), 900);
        write(&home.join("code/old/target/.rustc_info.json"), 10);
        age(&home.join("code/old/target/.rustc_info.json"), 30);
        age(&home.join("code/old/target/debug"), 30);
        write(&home.join("code/new/target/debug/app"), 900);
        write(&home.join("code/new/target/.rustc_info.json"), 10);
        // Not a cargo target: no marker.
        write(&home.join("code/web/target/index.html"), 10);
        let at = Places { home: home.clone(), sys: sys.clone(), trash: home.join(".local/share/Trash"), now: SystemTime::now() };
        let found = detect(&at, |_| false);
        let get = |k: &str| found.iter().find(|c| c.key == k);
        assert_eq!(get("c_pacman").unwrap().size, Some(5000));
        assert_eq!(get("c_pacman").unwrap().act, Act::Suggest("sudo paccache -rk2"));
        assert_eq!(get("c_cache").unwrap().size, Some(500));
        assert_eq!(get("c_pip").unwrap().size, Some(200));
        assert_eq!(get("c_cargo").unwrap().size, Some(700));
        assert_eq!(get("c_npm").unwrap().size, Some(50));
        assert_eq!(get("c_trash").unwrap().act, Act::EmptyTrash);
        assert_eq!(get("c_targets").unwrap().paths, vec![home.join("code/old/target")]);
        assert!(get("c_journal").is_none(), "no journal folder, no row");
        assert!(get("c_docker").is_none(), "no docker, no row");
        let docker = detect(&at, |p| p == "docker");
        assert!(docker.iter().any(|c| c.key == "c_docker"));
    }

    #[test]
    fn trash_contents_keeps_our_own_cache() {
        let t = Temp::new("items");
        write(&t.0.join(".cache/a/x"), 1);
        write(&t.0.join(".cache/os-disk/scan.bin"), 1);
        let c = Candidate { key: "c_cache", note: "n_cache", paths: vec![t.0.join(".cache")], size: Some(2), act: Act::TrashContents };
        let items = items(&c, &t.0.join(".cache/os-disk"));
        assert_eq!(items, vec![t.0.join(".cache/a")]);
    }

    #[test]
    fn a_permanent_delete_takes_two_confirms() {
        let mut c = Confirm::forever(vec![PathBuf::from("/x")], "x".into());
        assert_eq!(c.confirm(), None, "the first confirm only arms the second");
        assert!(matches!(c, Confirm::Forever { second: true, .. }));
        assert_eq!(c.confirm(), Some(Order { targets: vec![PathBuf::from("/x")], forever: true, empty_trash: false }));
        assert_eq!(c, Confirm::Idle);
        let mut c = Confirm::trash(vec![PathBuf::from("/y")], "y".into());
        assert_eq!(c.confirm().map(|o| o.forever), Some(false), "the trash takes one");
        let mut c = Confirm::empty_trash("trash".into());
        assert_eq!(c.confirm(), None);
        c.cancel();
        assert_eq!(c.confirm(), None, "cancelled: nothing happens");
        assert_eq!(Confirm::trash(Vec::new(), String::new()), Confirm::Idle);
    }

    #[test]
    fn a_confirmed_order_still_refuses_protected_paths() {
        for forever in [false, true] {
            let order = Order { targets: vec![PathBuf::from("/"), PathBuf::from("/usr/lib"), PathBuf::from("/etc/hostname")], forever, empty_trash: false };
            let (done, err) = perform(&order);
            assert!(done.is_empty(), "nothing was done");
            assert!(err.is_some_and(|e| e.contains(crate::i18n::t("r_root"))), "the first refusal is reported");
            assert!(Path::new("/usr/lib").exists() && Path::new("/etc").exists());
        }
    }

    /// The one test that sets XDG_DATA_HOME (process-wide): every delete goes to the trash.
    #[test]
    fn deletes_go_to_the_trash() {
        let _env = trash::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t = Temp::new("trash");
        std::env::set_var("XDG_DATA_HOME", t.0.join("share"));
        let data = t.0.join("data");
        write(&data.join("big.iso"), 4000);
        write(&data.join("folder/inner.txt"), 10);
        let mut c = Confirm::trash(vec![data.join("big.iso"), data.join("folder")], "2 items".into());
        let order = c.confirm().unwrap();
        let (done, err) = perform(&order);
        assert_eq!(err, None);
        assert_eq!(done.len(), 2);
        assert!(!data.join("big.iso").exists() && !data.join("folder").exists());
        let bin = t.0.join("share/Trash");
        assert_eq!(std::fs::metadata(bin.join("files/big.iso")).unwrap().len(), 4000, "the bytes are in the trash, not gone");
        assert!(bin.join("files/folder/inner.txt").is_file());
        assert!(bin.join("info/big.iso.trashinfo").is_file());
        // Emptying it is the permanent step, and only after its two confirms.
        let mut e = Confirm::empty_trash("trash".into());
        assert!(e.confirm().is_none());
        let order = e.confirm().unwrap();
        assert!(order.empty_trash && order.forever);
        perform(&order);
        assert!(trash::is_empty());
        std::env::remove_var("XDG_DATA_HOME");
    }
}
