//! Bay operations: create, list, status, diff, land, discard, freeze, prune.
use crate::git;
use crate::meta::{self, Backend, Landed, Meta, Status};
use crate::paths::{self, BayPaths};
use crate::scope;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Creating a bay is refused below this much free space.
pub const MIN_FREE: u64 = 2 * 1024 * 1024 * 1024;
/// A bay whose own data grows past this gets a warning (the OS may boot from a USB stick).
pub const EXCLUSIVE_WARN: u64 = 1024 * 1024 * 1024;
/// `prune` lists bays at least this old by default.
pub const PRUNE_DAYS: u64 = 7;

/// What the filesystems allow; decides how the working copy is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    /// The repo's top folder is the root of a btrfs subvolume.
    pub origin_subvol: bool,
    pub origin_btrfs: bool,
    /// The bays folder is on btrfs.
    pub bays_btrfs: bool,
}

/// The ways to make the working copy, best first. Each is tried in turn until one works.
pub fn plan(f: Facts) -> Vec<Backend> {
    let mut v = Vec::new();
    if f.bays_btrfs {
        if f.origin_subvol {
            v.push(Backend::Snapshot);
        }
        if f.origin_btrfs {
            v.push(Backend::ReflinkSubvol);
        }
        v.push(Backend::CopySubvol);
    } else {
        v.push(Backend::Reflink);
        v.push(Backend::Copy);
    }
    v
}

pub struct CreateOpts {
    pub repo: PathBuf,
    pub name: Option<String>,
    pub harness: Option<String>,
    pub intent: Option<String>,
}

pub struct Created {
    pub meta: Meta,
    pub tree: PathBuf,
    pub warnings: Vec<String>,
}

fn run(program: &str, args: &[&std::ffi::OsStr]) -> Result<(), String> {
    let out = Command::new("nice").arg("-n").arg("10").arg(program).args(args).output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("{program}: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

fn os<S: AsRef<std::ffi::OsStr> + ?Sized>(s: &S) -> &std::ffi::OsStr {
    s.as_ref()
}

/// Makes `tree` from `origin` one way. On failure whatever was made is left for the caller to remove.
fn materialize(b: Backend, origin: &Path, tree: &Path) -> Result<(), String> {
    let src = origin.join(".");
    match b {
        Backend::Snapshot => run("btrfs", &[os("subvolume"), os("snapshot"), os(origin), os(tree)]),
        Backend::ReflinkSubvol | Backend::CopySubvol => {
            run("btrfs", &[os("subvolume"), os("create"), os(tree)])?;
            let reflink = if b == Backend::ReflinkSubvol { "--reflink=always" } else { "--reflink=never" };
            run("cp", &[os("-a"), os(reflink), os(&src), os(tree)])
        }
        Backend::Reflink | Backend::Copy => {
            std::fs::create_dir(tree).map_err(|e| format!("{}: {e}", tree.display()))?;
            let reflink = if b == Backend::Reflink { "--reflink=always" } else { "--reflink=never" };
            run("cp", &[os("-a"), os(reflink), os(&src), os(tree)])
        }
    }
}

/// Bytes a folder holds (for a full copy's space check).
fn du_bytes(p: &Path) -> Option<u64> {
    let out = Command::new("du").arg("-sb").arg(p).output().ok()?;
    String::from_utf8_lossy(&out.stdout).split_whitespace().next()?.parse().ok()
}

pub fn exists(name: &str) -> bool {
    paths::bay_in(&paths::bays_dir(), name).is_ok_and(|p| std::fs::symlink_metadata(&p.dir).is_ok())
}

pub fn create(o: CreateOpts) -> Result<Created, String> {
    let repo = o.repo.canonicalize().map_err(|e| format!("{}: {e}", o.repo.display()))?;
    let origin = git::toplevel(&repo)?.canonicalize().map_err(|e| e.to_string())?;
    let gitdir = origin.join(".git");
    if !std::fs::symlink_metadata(&gitdir).is_ok_and(|m| m.is_dir()) {
        return Err(format!("{} is a git worktree or submodule (.git is not a folder); make the bay from the main checkout", origin.display()));
    }
    let base = git::head(&origin)?;
    let root = paths::bays_dir();
    std::fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    if root.starts_with(&origin) || origin.starts_with(&root) {
        return Err(format!("the repo {} and the bays folder {} contain one another", origin.display(), root.display()));
    }
    let free = paths::free_bytes(&root).unwrap_or(0);
    if free < MIN_FREE {
        return Err(format!("only {} free on the bays' disk; a bay needs at least {}", human(free), human(MIN_FREE)));
    }
    let name = match o.name {
        Some(n) => {
            crate::name::validate(&n)?;
            if exists(&n) {
                return Err(format!("bay {n} already exists"));
            }
            n
        }
        None => crate::name::unique(&origin.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), exists),
    };
    let p = paths::bay_in(&root, &name)?;
    std::fs::create_dir(&p.dir).map_err(|e| format!("{}: {e}", p.dir.display()))?;
    match fill(&o.harness, &o.intent, &origin, &base, &name, &p, &root, free) {
        Ok(c) => Ok(c),
        Err(e) => {
            // Undo the half-made bay (the same guarded path as discard).
            let _ = remove_paths(&p, None);
            Err(e)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fill(harness: &Option<String>, intent: &Option<String>, origin: &Path, base: &str, name: &str, p: &BayPaths, root: &Path, free: u64) -> Result<Created, String> {
    let facts = Facts { origin_subvol: paths::is_subvolume(origin), origin_btrfs: paths::is_btrfs(origin), bays_btrfs: paths::is_btrfs(root) };
    let mut warnings = Vec::new();
    let mut made = None;
    for b in plan(facts) {
        if b.is_full_copy() {
            let need = du_bytes(origin).unwrap_or(0);
            if need + MIN_FREE > free {
                return Err(format!("a full copy of {} needs {} and only {} is free", origin.display(), human(need + MIN_FREE), human(free)));
            }
        }
        match materialize(b, origin, &p.tree) {
            Ok(()) => {
                made = Some(b);
                break;
            }
            Err(e) => {
                warnings.push(format!("{} did not work ({e}); trying the next way", b.word()));
                remove_tree(&p.tree, b.is_subvolume())?;
            }
        }
    }
    let backend = made.ok_or("the working copy could not be made")?;
    if backend.is_full_copy() {
        warnings.push(format!("{} is a full copy (no snapshot or reflink here); it uses the repo's size again", name));
    }
    let branch = format!("bay/{name}");
    git::git(&p.tree, &["checkout", "-q", "-b", &branch])?;
    let m = Meta {
        version: meta::VERSION,
        name: name.to_string(),
        origin: origin.to_string_lossy().into_owned(),
        base: base.to_string(),
        branch,
        created: meta::now(),
        backend,
        harness: harness.clone(),
        intent: intent.clone(),
        base_dirty: git::is_dirty(origin),
        start_tree: git::worktree_tree(&p.tree).ok(),
        status: Status::Ready,
        landed: None,
    };
    if m.base_dirty {
        warnings.push("the repo had uncommitted changes: they are in the bay and count as its changes".into());
    }
    m.write(&p.meta)?;
    Ok(Created { meta: m, tree: p.tree.clone(), warnings })
}

/// Removes a working copy: a subvolume through `btrfs subvolume delete` when allowed, otherwise its
/// contents and then the (now empty) subvolume with rmdir, which an unprivileged owner may do.
fn remove_tree(tree: &Path, subvol: bool) -> Result<(), String> {
    let Ok(m) = std::fs::symlink_metadata(tree) else { return Ok(()) };
    if m.file_type().is_symlink() {
        return Err(format!("{} is a symbolic link; refusing", tree.display()));
    }
    if let Some(mp) = paths::mounts_under(tree).first() {
        return Err(format!("{} is mounted inside the bay; refusing to delete", mp.display()));
    }
    if subvol && paths::is_subvolume(tree) {
        let quiet = Command::new("btrfs").args(["subvolume", "delete"]).arg(tree).output();
        if quiet.is_ok_and(|o| o.status.success()) && !tree.exists() {
            return Ok(());
        }
    }
    // remove_dir_all does not follow symbolic links: it never leaves the tree.
    std::fs::remove_dir_all(tree).map_err(|e| format!("{}: {e}", tree.display()))
}

/// Deletes a bay's folder. `expect` is the meta (when readable): a bay made as a subvolume must still be
/// one, else nothing is deleted.
fn remove_paths(p: &BayPaths, expect: Option<&Meta>) -> Result<(), String> {
    if let Some(m) = expect {
        if m.backend.is_subvolume() && std::fs::symlink_metadata(&p.tree).is_ok() && !paths::is_subvolume(&p.tree) {
            return Err(format!("{} should be a btrfs subvolume and is not; refusing", p.tree.display()));
        }
    }
    let subvol = expect.is_none_or(|m| m.backend.is_subvolume());
    remove_tree(&p.tree, subvol)?;
    if let Ok(md) = std::fs::symlink_metadata(&p.dir) {
        if md.file_type().is_symlink() {
            return Err(format!("{} is a symbolic link; refusing", p.dir.display()));
        }
        std::fs::remove_dir_all(&p.dir).map_err(|e| format!("{}: {e}", p.dir.display()))?;
    }
    Ok(())
}

pub struct Bay {
    pub meta: Meta,
    pub paths: BayPaths,
}

pub fn open(name: &str) -> Result<Bay, String> {
    let paths = paths::guard(name)?;
    let meta = Meta::read(&paths.meta)?;
    if meta.name != name {
        return Err(format!("{} names another bay ({})", paths.meta.display(), meta.name));
    }
    Ok(Bay { meta, paths })
}

/// Every readable bay, oldest first.
pub fn list() -> Vec<Bay> {
    let root = paths::bays_dir();
    let mut v: Vec<Bay> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| crate::name::validate(n).is_ok())
        .filter_map(|n| open(&n).ok())
        .collect();
    v.sort_by_key(|b| b.meta.created);
    v
}

/// The bay a path belongs to (its tree or anything inside it).
pub fn find_by_path(p: &Path) -> Option<Bay> {
    let p = p.canonicalize().ok()?;
    list().into_iter().find(|b| b.paths.tree.canonicalize().is_ok_and(|t| p.starts_with(t)))
}

pub struct State {
    pub live: scope::Live,
    /// git's shortstat against the base; empty when nothing changed.
    pub shortstat: String,
    pub ahead: usize,
    /// Bytes only this bay holds (btrfs), when it could be measured within a few seconds.
    pub exclusive: Option<u64>,
    pub free: Option<u64>,
    pub warnings: Vec<String>,
}

/// `btrfs filesystem du` of the tree, given at most 10 s.
fn exclusive_bytes(tree: &Path) -> Option<u64> {
    let out = Command::new("timeout").args(["10", "nice", "-n", "19", "btrfs", "filesystem", "du", "-s", "--raw"]).arg(tree).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().last()?.split_whitespace().nth(1)?.parse().ok()
}

pub fn status(b: &Bay) -> State {
    let tree = &b.paths.tree;
    let shortstat = git::shortstat(tree, &b.meta.base).unwrap_or_else(|e| format!("(diff failed: {e})"));
    let exclusive = if paths::is_btrfs(tree) { exclusive_bytes(tree) } else { None };
    let free = paths::free_bytes(tree);
    let mut warnings = Vec::new();
    if let Some(x) = exclusive.filter(|x| *x > EXCLUSIVE_WARN) {
        warnings.push(format!("this bay holds {} of its own data; land or discard it when done (USB disks wear)", human(x)));
    }
    if b.meta.backend.is_full_copy() {
        warnings.push("a full copy: it uses the repo's whole size".into());
    }
    if free.is_some_and(|f| f < MIN_FREE) {
        warnings.push(format!("the disk is nearly full ({} free)", human(free.unwrap_or(0))));
    }
    State { live: scope::live(&b.meta.name), shortstat, ahead: git::ahead(tree, &b.meta.base), exclusive, free, warnings }
}

pub fn diff(b: &Bay) -> Result<String, String> {
    git::patch(&b.paths.tree, &b.meta.base)
}

/// Something changed in the bay since it was made: a commit, an edit or a new file.
pub fn changed_since_made(b: &Bay) -> Result<bool, String> {
    let tree = &b.paths.tree;
    if git::head(tree)? != b.meta.base {
        return Ok(true);
    }
    match &b.meta.start_tree {
        Some(start) => Ok(&git::worktree_tree(tree)? != start),
        None => Ok(!diff(b)?.is_empty()),
    }
}

pub enum LandHow {
    /// Fetch the work into the origin repo as branch `bay/<name>`.
    Branch,
    /// Write the patch to this file.
    Patch(PathBuf),
}

/// Hands the bay's work back for review. Never merges, never touches the origin's checkout.
pub fn land(b: &mut Bay, how: LandHow) -> Result<String, String> {
    let name = b.meta.name.clone();
    let (landed, text) = match how {
        LandHow::Patch(file) => {
            let patch = diff(b)?;
            if patch.is_empty() {
                return Err(format!("bay {name} has no changes"));
            }
            std::fs::write(&file, &patch).map_err(|e| format!("{}: {e}", file.display()))?;
            let target = file.to_string_lossy().into_owned();
            (Landed { at: meta::now(), how: "patch".into(), target: target.clone(), commit: None }, format!("Wrote the patch of bay {name} to {target}. Apply it with: git apply --index {target}"))
        }
        LandHow::Branch => {
            let origin = PathBuf::from(&b.meta.origin);
            if !origin.join(".git").is_dir() {
                return Err(format!("the origin repo {} is gone", origin.display()));
            }
            let commit = git::snapshot_commit(&b.paths.tree, &format!("bay {name}: work in progress"))?;
            if commit == b.meta.base {
                return Err(format!("bay {name} has no changes"));
            }
            git::push_back(&b.paths.tree, &origin, &commit, &b.meta.branch)?;
            let short: String = commit.chars().take(10).collect();
            (
                Landed { at: meta::now(), how: "branch".into(), target: b.meta.branch.clone(), commit: Some(commit.clone()) },
                format!("Branch {} in {} now holds the bay's work ({short}). Review it with: git -C {} diff {}...{}", b.meta.branch, origin.display(), origin.display(), b.meta.base.chars().take(10).collect::<String>(), b.meta.branch),
            )
        }
    };
    b.meta.status = Status::Landed;
    b.meta.landed = Some(landed);
    b.meta.write(&b.paths.meta)?;
    Ok(text)
}

/// Stops the bay's processes and deletes the bay. Irreversible; callers ask first.
pub fn discard(name: &str) -> Result<(), String> {
    let p = paths::guard(name)?;
    let m = Meta::read(&p.meta).ok();
    if m.is_none() && std::fs::symlink_metadata(&p.meta).is_ok() {
        return Err(format!("{} is unreadable; refusing to delete a bay that cannot be identified", p.meta.display()));
    }
    if m.is_none() && !paths::is_subvolume(&p.tree) {
        return Err(format!("{} has no meta.json and is not a subvolume; not a bay, refusing", p.dir.display()));
    }
    if let Some(m) = &m {
        if m.name != name {
            return Err(format!("{} names another bay ({})", p.meta.display(), m.name));
        }
    }
    scope::stop(name)?;
    remove_paths(&p, m.as_ref())
}

/// Bays at least `days` old with nothing running: listed for the user, never deleted here.
pub fn prune_candidates(days: u64) -> Vec<Bay> {
    let now = meta::now();
    list().into_iter().filter(|b| b.meta.age_days(now) >= days && scope::live(&b.meta.name).procs == 0).collect()
}

pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_prefers_snapshots_then_reflinks_then_copies() {
        let f = |origin_subvol, origin_btrfs, bays_btrfs| plan(Facts { origin_subvol, origin_btrfs, bays_btrfs });
        assert_eq!(f(true, true, true), vec![Backend::Snapshot, Backend::ReflinkSubvol, Backend::CopySubvol]);
        // A repo folder inside @home (not its own subvolume): a new subvolume with a reflink copy.
        assert_eq!(f(false, true, true), vec![Backend::ReflinkSubvol, Backend::CopySubvol]);
        // The repo on ext4, the bays on btrfs: a plain copy into a subvolume.
        assert_eq!(f(false, false, true), vec![Backend::CopySubvol]);
        // No btrfs for the bays (XFS, ext4): reflink when the filesystem can, else a plain copy.
        assert_eq!(f(false, false, false), vec![Backend::Reflink, Backend::Copy]);
        assert_eq!(f(true, true, false), vec![Backend::Reflink, Backend::Copy]);
    }

    #[test]
    fn every_plan_ends_in_a_copy_that_always_works() {
        for bits in 0..8u8 {
            let p = plan(Facts { origin_subvol: bits & 1 != 0, origin_btrfs: bits & 2 != 0, bays_btrfs: bits & 4 != 0 });
            assert!(p.last().unwrap().is_full_copy());
            assert!(p.iter().all(|b| b.is_subvolume() == (bits & 4 != 0)));
        }
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human(512), "512 B");
        assert_eq!(human(2 * 1024 * 1024 * 1024), "2.0 GB");
    }

    #[test]
    fn plain_copy_bay_is_removed_and_nothing_outside() {
        let root = std::env::temp_dir().join(format!("os-bay-rm-{}", std::process::id()));
        let outside = std::env::temp_dir().join(format!("os-bay-rm-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("b/tree/sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep"), "k").unwrap();
        // A link inside the tree to a folder outside: deleting the bay must not follow it.
        std::os::unix::fs::symlink(&outside, root.join("b/tree/sub/out")).unwrap();
        let p = paths::guard_in(&root, "b").unwrap();
        remove_paths(&p, None).unwrap();
        assert!(!root.join("b").exists());
        assert!(outside.join("keep").exists());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn a_subvolume_bay_that_is_no_longer_one_is_kept() {
        let root = std::env::temp_dir().join(format!("os-bay-sv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("b/tree")).unwrap();
        let p = paths::guard_in(&root, "b").unwrap();
        let m = Meta {
            version: 1,
            name: "b".into(),
            origin: "/r".into(),
            base: "x".into(),
            branch: "bay/b".into(),
            created: 0,
            backend: Backend::Snapshot,
            harness: None,
            intent: None,
            base_dirty: false,
            start_tree: None,
            status: Status::Ready,
            landed: None,
        };
        assert!(remove_paths(&p, Some(&m)).unwrap_err().contains("subvolume"));
        assert!(root.join("b/tree").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
