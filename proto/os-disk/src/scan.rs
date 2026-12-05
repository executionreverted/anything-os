//! The scan: a parallel walk of one folder tree into an arena of nodes that the view reads while it
//! grows. Worker threads take folders from a shared queue, read each one whole (lstat per entry, no
//! symlink is followed), then add its entries to the tree under one short write lock, so the view
//! sees every folder appear with its size already added to its ancestors.
//!
//! - One filesystem: a folder that is a mount point (from mountinfo) is never entered, and with
//!   `one_fs` neither is a folder on another device, except btrfs subvolumes (they report their own
//!   device but are part of the same filesystem).
//! - A file with several hard links counts once: the first link seen carries the size, the others 0.
//! - A folder that can't be read is marked denied and counted; the walk goes on.
//! - Sizes are what a file holds: its length, or its allocated blocks when fewer (a sparse disk image
//!   counts what it really takes). Folders count their contents only.
//! - Cancel is an atomic flag the workers check between folders.
//!
//! The finished tree is cached per mount (`save` / `load`) so the view opens on the last scan.
use crate::kinds::{self, Kind, KINDS};
use std::collections::{HashSet, VecDeque};
use std::io::{BufReader, BufWriter, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const NONE: u32 = u32::MAX;

pub const DIR: u8 = 1;
/// The folder could not be read.
pub const DENIED: u8 = 2;
/// Another filesystem (a mount point): shown, not entered.
pub const MOUNT: u8 = 4;
/// A further hard link of a file already counted.
pub const LINK: u8 = 8;
/// Taken out of the tree (trashed or deleted).
pub const GONE: u8 = 16;

#[derive(Clone, Debug)]
pub struct Node {
    pub name: Box<str>,
    pub parent: u32,
    /// The first child and the next sibling (an intrusive list: 8 bytes, not a Vec per node).
    pub first: u32,
    pub next: u32,
    pub size: u64,
    /// Files and folders under it (itself not counted).
    pub items: u32,
    pub kind: Kind,
    pub flags: u8,
}

impl Node {
    pub fn is_dir(&self) -> bool {
        self.flags & DIR != 0
    }
}

#[derive(Clone, Debug)]
pub struct Tree {
    pub root: PathBuf,
    pub nodes: Vec<Node>,
    /// Bytes per kind over the whole tree.
    pub kinds: [u64; KINDS],
    /// Folders that could not be read, entries that could not be stat'ed.
    pub errors: u64,
    /// When the scan finished (unix seconds), 0 while it runs.
    pub at: u64,
}

impl Tree {
    pub fn new(root: &Path) -> Tree {
        let name: Box<str> = root.to_string_lossy().into();
        Tree {
            root: root.to_path_buf(),
            nodes: vec![Node { name, parent: NONE, first: NONE, next: NONE, size: 0, items: 0, kind: Kind::Other, flags: DIR }],
            kinds: [0; KINDS],
            errors: 0,
            at: 0,
        }
    }

    pub fn get(&self, id: u32) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn size(&self) -> u64 {
        self.nodes[0].size
    }

    /// Adds a child; its size and count are added to every ancestor.
    pub fn add(&mut self, parent: u32, name: &str, size: u64, kind: Kind, flags: u8) -> u32 {
        let id = self.nodes.len() as u32;
        let next = self.nodes[parent as usize].first;
        self.nodes.push(Node { name: name.into(), parent, first: NONE, next, size: 0, items: 0, kind, flags });
        self.nodes[parent as usize].first = id;
        self.grow(id, size as i64, 1);
        if flags & DIR == 0 {
            self.kinds[kind as usize] += size;
        }
        id
    }

    /// Adds `bytes` to a node and its ancestors, and `items` to its ancestors.
    fn grow(&mut self, id: u32, bytes: i64, items: i32) {
        let n = &mut self.nodes[id as usize];
        n.size = (n.size as i64 + bytes).max(0) as u64;
        let mut at = n.parent;
        while at != NONE {
            let p = &mut self.nodes[at as usize];
            p.size = (p.size as i64 + bytes).max(0) as u64;
            p.items = (p.items as i64 + items as i64).max(0) as u32;
            at = p.parent;
        }
    }

    /// The children, largest first.
    pub fn children(&self, id: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut c = self.nodes[id as usize].first;
        while c != NONE {
            out.push(c);
            c = self.nodes[c as usize].next;
        }
        out.sort_by(|a, b| self.nodes[*b as usize].size.cmp(&self.nodes[*a as usize].size).then_with(|| self.nodes[*a as usize].name.cmp(&self.nodes[*b as usize].name)));
        out
    }

    /// From the root down to `id`.
    pub fn chain(&self, id: u32) -> Vec<u32> {
        let mut out = vec![id];
        let mut at = self.nodes[id as usize].parent;
        while at != NONE {
            out.push(at);
            at = self.nodes[at as usize].parent;
        }
        out.reverse();
        out
    }

    pub fn path(&self, id: u32) -> PathBuf {
        let mut p = self.root.clone();
        for n in self.chain(id).into_iter().skip(1) {
            p.push(&*self.nodes[n as usize].name);
        }
        p
    }

    /// The node at a path under the root.
    pub fn find(&self, path: &Path) -> Option<u32> {
        let rel = path.strip_prefix(&self.root).ok()?;
        let mut at = 0u32;
        for part in rel.components() {
            let name = part.as_os_str().to_string_lossy();
            let mut c = self.nodes[at as usize].first;
            loop {
                if c == NONE {
                    return None;
                }
                if *self.nodes[c as usize].name == *name {
                    break;
                }
                c = self.nodes[c as usize].next;
            }
            at = c;
        }
        Some(at)
    }

    /// Is `id` inside `of` (or `of` itself)?
    pub fn under(&self, id: u32, of: u32) -> bool {
        let mut at = id;
        while at != NONE {
            if at == of {
                return true;
            }
            at = self.nodes[at as usize].parent;
        }
        false
    }

    /// Takes a node out (it was trashed): its size and count leave every ancestor.
    pub fn remove(&mut self, id: u32) {
        if id == 0 || self.nodes[id as usize].flags & GONE != 0 {
            return;
        }
        let kinds = self.kinds_under(id);
        for (k, b) in kinds.iter().enumerate() {
            self.kinds[k] = self.kinds[k].saturating_sub(*b);
        }
        let (size, items) = (self.nodes[id as usize].size, self.nodes[id as usize].items + 1);
        self.grow(id, -(size as i64), -(items as i32));
        let parent = self.nodes[id as usize].parent;
        // Unlink from the parent's list.
        let mut c = self.nodes[parent as usize].first;
        if c == id {
            self.nodes[parent as usize].first = self.nodes[id as usize].next;
        } else {
            while c != NONE {
                let next = self.nodes[c as usize].next;
                if next == id {
                    self.nodes[c as usize].next = self.nodes[id as usize].next;
                    break;
                }
                c = next;
            }
        }
        self.nodes[id as usize].flags |= GONE;
    }

    /// Every node under `id` (itself first), depth first.
    pub fn walk(&self, id: u32, mut f: impl FnMut(u32, &Node)) {
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n as usize];
            f(n, node);
            let mut c = node.first;
            while c != NONE {
                stack.push(c);
                c = self.nodes[c as usize].next;
            }
        }
    }

    /// Bytes per kind under a node.
    pub fn kinds_under(&self, id: u32) -> [u64; KINDS] {
        if id == 0 {
            return self.kinds;
        }
        let mut out = [0u64; KINDS];
        self.walk(id, |_, n| {
            if !n.is_dir() {
                out[n.kind as usize] += n.size;
            }
        });
        out
    }

    /// The `n` largest files under a node, largest first.
    pub fn top_files(&self, id: u32, n: usize) -> Vec<u32> {
        let mut heap = std::collections::BinaryHeap::new();
        self.walk(id, |i, node| {
            if !node.is_dir() && node.size > 0 {
                heap.push(std::cmp::Reverse((node.size, i)));
                if heap.len() > n {
                    heap.pop();
                }
            }
        });
        let mut v: Vec<(u64, u32)> = heap.into_iter().map(|r| r.0).collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        v.into_iter().map(|(_, i)| i).collect()
    }

    /// The `n` largest folders under a node (not the node itself). A folder that is only a wrapper
    /// (one child folder holds 80% or more of it) gives its place to that child.
    pub fn top_dirs(&self, id: u32, n: usize) -> Vec<u32> {
        let mut heap = std::collections::BinaryHeap::new();
        self.walk(id, |i, node| {
            if i == id || !node.is_dir() || node.size == 0 || node.flags & MOUNT != 0 {
                return;
            }
            let mut c = node.first;
            while c != NONE {
                let ch = &self.nodes[c as usize];
                if ch.is_dir() && ch.size * 5 >= node.size * 4 {
                    return;
                }
                c = ch.next;
            }
            heap.push(std::cmp::Reverse((node.size, i)));
            if heap.len() > n {
                heap.pop();
            }
        });
        let mut v: Vec<(u64, u32)> = heap.into_iter().map(|r| r.0).collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        v.into_iter().map(|(_, i)| i).collect()
    }
}

/// What a file holds: its length, or its allocated blocks when fewer (sparse files).
pub fn held(meta: &std::fs::Metadata) -> u64 {
    let blocks = meta.blocks() * 512;
    if blocks > 0 {
        meta.len().min(blocks)
    } else {
        meta.len()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Stay on the root's filesystem.
    pub one_fs: bool,
    /// The root's filesystem is btrfs: subvolumes (another device number, no mount) are entered.
    pub btrfs: bool,
    /// Mount points: never entered (the root itself excepted).
    pub mounts: HashSet<PathBuf>,
    /// Worker threads (0: one per core, at most 16).
    pub threads: usize,
}

#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    pub errors: AtomicU64,
    pub cancel: AtomicBool,
    pub done: AtomicBool,
}

pub struct Scan {
    pub tree: Arc<RwLock<Tree>>,
    pub progress: Arc<Progress>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl Scan {
    /// A scan with no workers over a given tree (the shots stage a running scan with it).
    #[cfg(test)]
    pub fn staged(tree: Tree) -> Scan {
        Scan { tree: Arc::new(RwLock::new(tree)), progress: Arc::new(Progress::default()), workers: Vec::new() }
    }

    pub fn cancel(&self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }

    pub fn done(&self) -> bool {
        self.progress.done.load(Ordering::Acquire)
    }

    /// Waits for the workers and returns the tree.
    pub fn join(self) -> Tree {
        for w in self.workers {
            let _ = w.join();
        }
        let t = self.tree.read().unwrap().clone();
        t
    }
}

struct Work {
    queue: VecDeque<(u32, PathBuf, bool)>,
    active: usize,
}

struct Shared {
    work: Mutex<Work>,
    ready: Condvar,
    tree: Arc<RwLock<Tree>>,
    progress: Arc<Progress>,
    seen: Mutex<HashSet<(u64, u64)>>,
    root_dev: u64,
    opts: Options,
    /// Workers still running; the last one out stamps the tree and sets `done`.
    left: Mutex<usize>,
}

/// Starts a scan of `root` on worker threads and returns at once.
pub fn start(root: &Path, opts: Options) -> Scan {
    let tree = Arc::new(RwLock::new(Tree::new(root)));
    let progress = Arc::new(Progress::default());
    let root_dev = std::fs::metadata(root).map(|m| m.dev()).unwrap_or(0);
    let threads = if opts.threads == 0 { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 16) } else { opts.threads };
    let in_cache = root.file_name().is_some_and(|n| kinds::is_cache_dir(&n.to_string_lossy()));
    let shared = Arc::new(Shared {
        work: Mutex::new(Work { queue: VecDeque::from([(0, root.to_path_buf(), in_cache)]), active: 0 }),
        ready: Condvar::new(),
        tree: tree.clone(),
        progress: progress.clone(),
        seen: Mutex::new(HashSet::new()),
        root_dev,
        opts,
        left: Mutex::new(threads),
    });
    let workers = (0..threads)
        .map(|i| {
            let s = shared.clone();
            std::thread::Builder::new().name(format!("os-disk-scan-{i}")).spawn(move || worker(&s)).expect("spawn a scan worker")
        })
        .collect();
    Scan { tree, progress, workers }
}

/// Scans `root` and returns the finished tree (the tests, the cleanup sizes).
pub fn run(root: &Path, opts: Options) -> Tree {
    start(root, opts).join()
}

fn worker(s: &Shared) {
    loop {
        let job = {
            let mut w = s.work.lock().unwrap();
            loop {
                if s.progress.cancel.load(Ordering::Relaxed) {
                    w.queue.clear();
                }
                if let Some(j) = w.queue.pop_front() {
                    w.active += 1;
                    break Some(j);
                }
                if w.active == 0 {
                    break None;
                }
                w = s.ready.wait(w).unwrap();
            }
        };
        let Some((id, path, in_cache)) = job else { break };
        let subdirs = read_folder(s, id, &path, in_cache);
        let mut w = s.work.lock().unwrap();
        if !s.progress.cancel.load(Ordering::Relaxed) {
            w.queue.extend(subdirs);
        }
        w.active -= 1;
        drop(w);
        s.ready.notify_all();
    }
    s.ready.notify_all();
    let mut left = s.left.lock().unwrap();
    *left -= 1;
    if *left == 0 {
        if !s.progress.cancel.load(Ordering::Relaxed) {
            s.tree.write().unwrap().at = now();
        }
        s.progress.done.store(true, Ordering::Release);
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

struct Found {
    name: String,
    size: u64,
    kind: Kind,
    flags: u8,
    enter: bool,
}

/// Reads one folder and adds its entries; returns the folders to walk next.
fn read_folder(s: &Shared, id: u32, path: &Path, in_cache: bool) -> Vec<(u32, PathBuf, bool)> {
    let rd = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(e) => {
            log::debug!("[scan] {}: {e}", path.display());
            s.progress.errors.fetch_add(1, Ordering::Relaxed);
            let mut t = s.tree.write().unwrap();
            t.errors += 1;
            t.nodes[id as usize].flags |= DENIED;
            return Vec::new();
        }
    };
    let mut found = Vec::new();
    let (mut files, mut bytes, mut errors) = (0u64, 0u64, 0u64);
    for entry in rd {
        let Ok(entry) = entry else {
            errors += 1;
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        // DirEntry::metadata does not follow a symlink (lstat).
        let Ok(meta) = entry.metadata() else {
            errors += 1;
            continue;
        };
        if meta.is_dir() {
            let child = path.join(&name);
            let other_dev = meta.dev() != s.root_dev;
            let mount = s.opts.mounts.contains(&child) || (s.opts.one_fs && other_dev && !s.opts.btrfs);
            found.push(Found { name, size: 0, kind: Kind::Other, flags: DIR | if mount { MOUNT } else { 0 }, enter: !mount });
        } else {
            let mut size = held(&meta);
            let mut flags = 0;
            if meta.nlink() > 1 && !s.seen.lock().unwrap().insert((meta.dev(), meta.ino())) {
                size = 0;
                flags |= LINK;
            }
            files += 1;
            bytes += size;
            found.push(Found { kind: kinds::classify(&name, in_cache), name, size, flags, enter: false });
        }
    }
    s.progress.files.fetch_add(files, Ordering::Relaxed);
    s.progress.bytes.fetch_add(bytes, Ordering::Relaxed);
    s.progress.dirs.fetch_add(1, Ordering::Relaxed);
    s.progress.errors.fetch_add(errors, Ordering::Relaxed);
    let mut next = Vec::new();
    let mut t = s.tree.write().unwrap();
    t.errors += errors;
    for f in found {
        let child = t.add(id, &f.name, f.size, f.kind, f.flags);
        if f.enter {
            next.push((child, path.join(&f.name), in_cache || kinds::is_cache_dir(&f.name)));
        }
    }
    next
}

// ------------------------------------------------------------------------------------- the cache

const MAGIC: &[u8; 6] = b"OSDSK1";

/// Where the last scan of `root` is kept: ~/.cache/os-disk/<root with / as %>.bin
pub fn cache_path(home: &Path, root: &Path) -> PathBuf {
    let name: String = root.to_string_lossy().chars().map(|c| if c == '/' { '%' } else { c }).collect();
    home.join(".cache/os-disk").join(format!("{name}.bin"))
}

/// Writes a finished tree (gone nodes left out) next to its final name, then renames it in.
pub fn save(tree: &Tree, to: &Path) -> std::io::Result<()> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = to.with_extension("bin.part");
    {
        let mut w = BufWriter::new(std::fs::File::create(&tmp)?);
        w.write_all(MAGIC)?;
        w.write_all(&tree.at.to_le_bytes())?;
        w.write_all(&tree.errors.to_le_bytes())?;
        let root = tree.root.to_string_lossy();
        w.write_all(&(root.len() as u32).to_le_bytes())?;
        w.write_all(root.as_bytes())?;
        // Kept nodes get new ids in order; a parent always comes before its children.
        let mut map = vec![NONE; tree.nodes.len()];
        let mut kept = 0u32;
        let mut order = Vec::new();
        for (i, n) in tree.nodes.iter().enumerate() {
            let parent_kept = n.parent == NONE || map[n.parent as usize] != NONE;
            if n.flags & GONE == 0 && parent_kept {
                map[i] = kept;
                kept += 1;
                order.push(i);
            }
        }
        w.write_all(&kept.to_le_bytes())?;
        for i in order {
            let n = &tree.nodes[i];
            let parent = if n.parent == NONE { NONE } else { map[n.parent as usize] };
            w.write_all(&parent.to_le_bytes())?;
            w.write_all(&n.size.to_le_bytes())?;
            w.write_all(&[n.kind as u8, n.flags])?;
            let name = n.name.as_bytes();
            let len = name.len().min(u16::MAX as usize);
            w.write_all(&(len as u16).to_le_bytes())?;
            w.write_all(&name[..len])?;
        }
        w.flush()?;
    }
    std::fs::rename(&tmp, to)
}

/// Reads a cached tree; None when missing or not ours.
pub fn load(from: &Path) -> Option<Tree> {
    let mut r = BufReader::new(std::fs::File::open(from).ok()?);
    let mut magic = [0u8; 6];
    r.read_exact(&mut magic).ok()?;
    if &magic != MAGIC {
        return None;
    }
    let u64_of = |r: &mut BufReader<std::fs::File>| -> Option<u64> {
        let mut b = [0u8; 8];
        r.read_exact(&mut b).ok()?;
        Some(u64::from_le_bytes(b))
    };
    let u32_of = |r: &mut BufReader<std::fs::File>| -> Option<u32> {
        let mut b = [0u8; 4];
        r.read_exact(&mut b).ok()?;
        Some(u32::from_le_bytes(b))
    };
    let at = u64_of(&mut r)?;
    let errors = u64_of(&mut r)?;
    let len = u32_of(&mut r)? as usize;
    let mut root = vec![0u8; len];
    r.read_exact(&mut root).ok()?;
    let mut tree = Tree::new(Path::new(&String::from_utf8_lossy(&root).into_owned()));
    tree.nodes.clear();
    tree.at = at;
    tree.errors = errors;
    let count = u32_of(&mut r)?;
    tree.nodes.reserve(count as usize);
    for i in 0..count {
        let parent = u32_of(&mut r)?;
        let size = u64_of(&mut r)?;
        let mut kf = [0u8; 2];
        r.read_exact(&mut kf).ok()?;
        let mut l = [0u8; 2];
        r.read_exact(&mut l).ok()?;
        let mut name = vec![0u8; u16::from_le_bytes(l) as usize];
        r.read_exact(&mut name).ok()?;
        if (i == 0) != (parent == NONE) || (parent != NONE && parent >= i) {
            return None;
        }
        let kind = Kind::from_u8(kf[0]);
        let flags = kf[1];
        // Sizes are stored whole (a folder's includes its subtree): link without adding them up again.
        let next = if parent == NONE { NONE } else { tree.nodes[parent as usize].first };
        tree.nodes.push(Node { name: String::from_utf8_lossy(&name).into(), parent, first: NONE, next, size, items: 0, kind, flags });
        if parent != NONE {
            tree.nodes[parent as usize].first = i;
            if flags & DIR == 0 {
                tree.kinds[kind as usize] += size;
            }
        }
    }
    // Counts from the leaves up (children always have larger ids).
    for i in (1..tree.nodes.len()).rev() {
        let (p, items) = (tree.nodes[i].parent as usize, tree.nodes[i].items + 1);
        tree.nodes[p].items += items;
    }
    (!tree.nodes.is_empty()).then_some(tree)
}

// ------------------------------------------------------------------------------------- growth

/// The folder that grew the most between two scans of the same root: (its path, the bytes it grew).
/// It starts at the top level and follows the child that holds most of the growth (60% or more),
/// down to four levels, so the answer names the place, not just "home".
pub fn growth(old: &Tree, new: &Tree) -> Option<(PathBuf, i64)> {
    if old.root != new.root {
        return None;
    }
    let old_size = |path: &Path| old.find(path).map(|i| old.get(i).size as i64).unwrap_or(0);
    let delta = |id: u32| new.get(id).size as i64 - old_size(&new.path(id));
    let dirs = |id: u32| new.children(id).into_iter().filter(|c| new.get(*c).is_dir() && new.get(*c).flags & MOUNT == 0).collect::<Vec<_>>();
    let mut best = dirs(0).into_iter().map(|c| (c, delta(c))).max_by_key(|x| x.1)?;
    if best.1 < 1 << 20 {
        return None;
    }
    for _ in 0..3 {
        let Some(next) = dirs(best.0).into_iter().take(24).map(|c| (c, delta(c))).max_by_key(|x| x.1) else { break };
        if next.1 * 10 < best.1 * 6 {
            break;
        }
        best = next;
    }
    Some((new.path(best.0), best.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    struct Temp(PathBuf);
    impl Temp {
        fn new(tag: &str) -> Temp {
            let p = std::env::temp_dir().join(format!("os-disk-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Temp(p)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            // Give back any permission a test took away, then remove only this test's own folder.
            fn open(p: &Path) {
                let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755));
                if let Ok(rd) = std::fs::read_dir(p) {
                    for e in rd.flatten() {
                        if e.file_type().is_ok_and(|t| t.is_dir()) {
                            open(&e.path());
                        }
                    }
                }
            }
            open(&self.0);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(p: &Path, len: usize) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![b'x'; len]).unwrap();
    }

    #[test]
    fn sizes_add_up_the_tree() {
        let t = Temp::new("sizes");
        write(&t.0.join("a/one.txt"), 1000);
        write(&t.0.join("a/b/two.rs"), 3000);
        write(&t.0.join("c/three.mp4"), 5000);
        write(&t.0.join("top.png"), 700);
        let tree = run(&t.0, Options { one_fs: true, threads: 4, ..Default::default() });
        assert_eq!(tree.size(), 9700);
        let a = tree.find(&t.0.join("a")).unwrap();
        assert_eq!(tree.get(a).size, 4000);
        assert_eq!(tree.get(a).items, 3, "one.txt, b and two.rs");
        assert_eq!(tree.get(0).items, 7);
        assert_eq!(tree.kinds[Kind::Video as usize], 5000);
        assert_eq!(tree.kinds[Kind::Code as usize], 3000);
        assert_eq!(tree.children(0).first().map(|c| &*tree.get(*c).name), Some("c"), "largest first");
        assert_eq!(tree.path(tree.find(&t.0.join("a/b/two.rs")).unwrap()), t.0.join("a/b/two.rs"));
        assert!(tree.at > 0, "a finished scan is stamped");
    }

    /// The walk's speed on a generated tree (warm cache):
    ///   OS_DISK_BENCH=200000 cargo test --release bench -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench() {
        let n: usize = std::env::var("OS_DISK_BENCH").ok().and_then(|v| v.parse().ok()).unwrap_or(100_000);
        let t = Temp::new("bench");
        let per = 50;
        let made = Instant::now();
        for d in 0..n / per {
            let dir = t.0.join(format!("a{}/b{}/c{d}", d % 7, d % 31));
            std::fs::create_dir_all(&dir).unwrap();
            for f in 0..per {
                std::fs::write(dir.join(format!("f{f}.txt")), [b'x'; 64]).unwrap();
            }
        }
        println!("made {n} files in {:.1}s", made.elapsed().as_secs_f64());
        for threads in [1, 4, 0] {
            let at = Instant::now();
            let tree = run(&t.0, Options { one_fs: true, threads, ..Default::default() });
            let s = at.elapsed().as_secs_f64();
            let files = tree.nodes.iter().filter(|n| !n.is_dir()).count();
            println!("threads {threads:>2}: {files} files, {} nodes in {s:.3}s = {:.0} files/s", tree.nodes.len(), files as f64 / s);
        }
    }

    #[test]
    fn hard_links_count_once() {
        let t = Temp::new("links");
        write(&t.0.join("x/big.bin"), 8192);
        std::fs::create_dir_all(t.0.join("y")).unwrap();
        std::fs::hard_link(t.0.join("x/big.bin"), t.0.join("y/again.bin")).unwrap();
        std::fs::hard_link(t.0.join("x/big.bin"), t.0.join("y/third.bin")).unwrap();
        let tree = run(&t.0, Options { one_fs: true, threads: 3, ..Default::default() });
        assert_eq!(tree.size(), 8192);
        let links = tree.nodes.iter().filter(|n| n.flags & LINK != 0).count();
        assert_eq!(links, 2);
        assert_eq!(tree.get(0).items, 5, "every link is still an item");
    }

    #[test]
    fn symlinks_are_not_followed() {
        let t = Temp::new("symlink");
        write(&t.0.join("real/data.bin"), 4096);
        std::os::unix::fs::symlink(t.0.join("real"), t.0.join("loop")).unwrap();
        let tree = run(&t.0, Options { one_fs: true, threads: 2, ..Default::default() });
        let l = tree.find(&t.0.join("loop")).unwrap();
        assert!(!tree.get(l).is_dir());
        assert!(tree.size() < 4096 + 1024, "the link is its own small entry, not a second copy");
    }

    #[test]
    fn mount_points_are_not_entered() {
        let t = Temp::new("mounts");
        write(&t.0.join("home/keep.txt"), 100);
        write(&t.0.join("media/usb/huge.iso"), 50_000);
        let mut mounts = HashSet::new();
        mounts.insert(t.0.join("media/usb"));
        mounts.insert(t.0.clone());
        let tree = run(&t.0, Options { one_fs: true, mounts, threads: 2, ..Default::default() });
        assert_eq!(tree.size(), 100);
        let usb = tree.find(&t.0.join("media/usb")).unwrap();
        assert!(tree.get(usb).flags & MOUNT != 0);
        assert_eq!(tree.get(usb).first, NONE, "nothing under it was read");
    }

    #[test]
    fn other_devices_are_not_entered() {
        // /proc is always another filesystem: a root that holds a symlink-free bind is not possible
        // without root, so walk a real root and check /proc stays closed.
        let mut mounts = HashSet::new();
        mounts.insert(PathBuf::from("/nowhere"));
        let s = Shared {
            work: Mutex::new(Work { queue: VecDeque::new(), active: 0 }),
            ready: Condvar::new(),
            tree: Arc::new(RwLock::new(Tree::new(Path::new("/")))),
            progress: Arc::new(Progress::default()),
            seen: Mutex::new(HashSet::new()),
            root_dev: std::fs::metadata("/").unwrap().dev(),
            opts: Options { one_fs: true, mounts, threads: 1, btrfs: false },
            left: Mutex::new(1),
        };
        // One level only: read "/" itself, never descend.
        let next = read_folder(&s, 0, Path::new("/"), false);
        let t = s.tree.read().unwrap();
        if let Some(proc_) = t.find(Path::new("/proc")) {
            assert!(t.get(proc_).flags & MOUNT != 0, "/proc is another device");
            assert!(!next.iter().any(|(_, p, _)| p == Path::new("/proc")));
        }
    }

    #[test]
    fn unreadable_folders_are_counted_and_skipped() {
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return; // root reads everything
        }
        let t = Temp::new("denied");
        write(&t.0.join("open/a.txt"), 10);
        write(&t.0.join("closed/secret.txt"), 999);
        std::fs::set_permissions(t.0.join("closed"), std::fs::Permissions::from_mode(0o000)).unwrap();
        let tree = run(&t.0, Options { one_fs: true, threads: 2, ..Default::default() });
        assert_eq!(tree.size(), 10);
        assert_eq!(tree.errors, 1);
        let c = tree.find(&t.0.join("closed")).unwrap();
        assert!(tree.get(c).flags & DENIED != 0);
    }

    #[test]
    fn cancel_stops_the_walk() {
        let t = Temp::new("cancel");
        for i in 0..40 {
            write(&t.0.join(format!("d{i}/e/f/g.txt")), 10);
        }
        let s = start(&t.0, Options { one_fs: true, threads: 2, ..Default::default() });
        s.cancel();
        let p = s.progress.clone();
        let tree = s.join();
        assert!(p.done.load(Ordering::Acquire));
        assert_eq!(tree.at, 0, "a cancelled scan is not stamped as finished");
    }

    #[test]
    fn remove_takes_size_out_of_ancestors() {
        let t = Temp::new("remove");
        write(&t.0.join("a/b/x.mkv"), 2000);
        write(&t.0.join("a/y.txt"), 500);
        let mut tree = run(&t.0, Options { threads: 2, ..Default::default() });
        let b = tree.find(&t.0.join("a/b")).unwrap();
        tree.remove(b);
        assert_eq!(tree.size(), 500);
        assert_eq!(tree.get(0).items, 2);
        assert_eq!(tree.kinds[Kind::Video as usize], 0);
        assert!(tree.find(&t.0.join("a/b")).is_none());
    }

    #[test]
    fn cache_round_trips_and_growth_names_the_place() {
        let t = Temp::new("cache");
        write(&t.0.join("data/root/old.bin"), 1000);
        write(&t.0.join("home/.cache/yay/pkg/a.bin"), 10);
        let old = run(&t.0.join("data"), Options { threads: 2, ..Default::default() });
        let file = cache_path(&t.0.join("home"), &t.0.join("data"));
        save(&old, &file).unwrap();
        let back = load(&file).unwrap();
        assert_eq!(back.size(), old.size());
        assert_eq!(back.nodes.len(), old.nodes.len());
        assert_eq!(back.get(0).items, old.get(0).items);
        assert_eq!(back.kinds, old.kinds);
        assert!(back.find(&t.0.join("data/root/old.bin")).is_some());
        // Growth: 3 MB under data/root/new/deep, a little elsewhere.
        write(&t.0.join("data/root/new/deep/big.bin"), 3 << 20);
        write(&t.0.join("data/other/small.bin"), 100);
        let new = run(&t.0.join("data"), Options { threads: 2, ..Default::default() });
        let (path, by) = growth(&back, &new).unwrap();
        assert_eq!(path, t.0.join("data/root/new/deep"));
        assert_eq!(by, 3 << 20);
        assert!(growth(&new, &new).is_none(), "no change, no growth");
    }
}
