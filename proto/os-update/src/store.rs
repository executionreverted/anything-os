//! The installed versions (root side). Every release lives in its own directory,
//! /usr/lib/os/versions/<v>/{bin,rootfs,manifest.json,journal.json,saved/}, and /usr/lib/os/current is
//! a symlink to one of them. /usr/local/bin/<program> are symlinks to /usr/lib/os/current/bin/<program>,
//! so switching versions is one rename of `current`: a running program keeps its inode and is never
//! overwritten in place. Files outside /usr/lib/os (the rootfs overlay: /etc/os, scripts, units) are
//! installed by copy + rename; whatever they replace is first saved into the new version's journal, so
//! a rollback restores exactly what was there before, the image's own files included.
//!
//! Every operation is a transaction recorded in state.json before it touches anything and cleared in
//! the same atomic write that records its result; `boot` finishes an interrupted one (power loss) by
//! running it again: every step is idempotent.
use crate::bundle;
use crate::manifest::{check_offer, target, verify_signature, Channel, Manifest, Target, MAX_MANIFEST, MAX_SIG};
use crate::util::{install_atomic, read_capped, sha256_file, symlink_atomic, sync_dir, write_atomic, Res};
use crate::version::Version;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Previous versions kept for rollback.
pub const KEEP: usize = 2;
/// Boots with an unconfirmed version before `boot` rolls it back.
pub const MAX_UNHEALTHY_BOOTS: u32 = 2;
const LOG_LEN: usize = 30;
const O_NOFOLLOW: i32 = 0o400000;

#[derive(Clone, Debug)]
pub struct Layout {
    pub prefix: PathBuf,
}

impl Layout {
    pub fn system() -> Layout {
        Layout { prefix: PathBuf::from("/") }
    }

    pub fn at(prefix: &Path) -> Layout {
        Layout { prefix: prefix.to_path_buf() }
    }

    pub fn is_system(&self) -> bool {
        self.prefix == Path::new("/")
    }

    /// An absolute system path inside this layout.
    pub fn path(&self, abs: &str) -> PathBuf {
        self.prefix.join(abs.trim_start_matches('/'))
    }

    pub fn lib(&self) -> PathBuf {
        self.path("/usr/lib/os")
    }

    pub fn versions(&self) -> PathBuf {
        self.lib().join("versions")
    }

    pub fn version_dir(&self, v: &str) -> PathBuf {
        self.versions().join(v)
    }

    pub fn current_link(&self) -> PathBuf {
        self.lib().join("current")
    }

    pub fn state_path(&self) -> PathBuf {
        self.path("/var/lib/os/update/state.json")
    }

    pub fn pubkey(&self) -> PathBuf {
        self.path("/etc/os/update.pub")
    }

    pub fn bin_link(&self, name: &str) -> PathBuf {
        self.path("/usr/local/bin").join(name)
    }

    pub fn bin_target(&self, name: &str) -> PathBuf {
        self.current_link().join("bin").join(name)
    }

    /// The version the image itself carries (/etc/os/version, written by the image build), "0.0.0" if
    /// the machine predates versioning.
    pub fn base_version(&self) -> Version {
        fs::read_to_string(self.path("/etc/os/version")).ok().and_then(|s| Version::parse(s.trim())).unwrap_or_else(Version::zero)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub version: String,
    pub boots: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Apply,
    Rollback,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Txn {
    pub op: Op,
    /// The version being applied, or rolled back from.
    pub version: String,
    /// What runs before the apply / after the rollback (None: the image's own files).
    pub other: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LogEntry {
    pub at: u64,
    /// applied | rolled_back | healthy | staged | failed
    pub kind: String,
    pub version: String,
    /// The other version (applied from / rolled back to; "image" for the image's own files) or the
    /// reason (rollbacks, failures).
    #[serde(default)]
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The active release; None: the image's own files (nothing applied yet, or rolled back to them).
    pub current: Option<String>,
    /// Rollback targets, newest first (None: the image's own files).
    pub previous: Vec<Option<String>>,
    /// Applied, not yet confirmed healthy.
    pub pending_health: Option<Pending>,
    /// Staged, to be applied by `boot` before the session starts.
    pub pending_boot: Option<String>,
    pub txn: Option<Txn>,
    /// Versions rolled back from (not offered again).
    pub bad: Vec<String>,
    pub log: Vec<LogEntry>,
}

impl State {
    pub fn load(l: &Layout) -> Res<State> {
        match fs::read(l.state_path()) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", l.state_path().display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(format!("{}: {e}", l.state_path().display())),
        }
    }

    /// World-readable: the session shows it without root.
    pub fn save(&self, l: &Layout) -> Res<()> {
        write_atomic(&l.state_path(), &serde_json::to_vec_pretty(self).unwrap(), 0o644)
    }

    pub fn installed(&self, l: &Layout) -> Version {
        self.current.as_deref().and_then(Version::parse).unwrap_or_else(|| l.base_version())
    }

    fn note(&mut self, kind: &str, version: &str, detail: String) {
        self.log.push(LogEntry { at: crate::util::now(), kind: kind.into(), version: version.into(), detail });
        let over = self.log.len().saturating_sub(LOG_LEN);
        self.log.drain(..over);
    }
}

/// One privileged operation at a time (the daily check, Settings and the session check may overlap).
/// Held until the returned file is dropped.
pub fn lock(l: &Layout) -> Res<fs::File> {
    let path = l.path("/var/lib/os/update/lock");
    fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let f = OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.lock().map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(f)
}

pub fn read_manifest(l: &Layout, v: &str) -> Res<Manifest> {
    Manifest::parse(&read_capped(&l.version_dir(v).join("manifest.json"), MAX_MANIFEST)?)
}

/// Copies one file out of the caller's (untrusted) directory: no symlinks followed, size capped.
fn take(src: &Path, dst: &Path, max: u64) -> Res<()> {
    let f = OpenOptions::new().read(true).custom_flags(O_NOFOLLOW).open(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let mut out = OpenOptions::new().write(true).create_new(true).mode(0o600).open(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    let n = std::io::copy(&mut std::io::Read::take(f, max + 1), &mut out).map_err(|e| e.to_string())?;
    if n > max {
        return Err(format!("{}: larger than {max} bytes", src.display()));
    }
    out.sync_all().map_err(|e| e.to_string())
}

/// Verifies a downloaded release in `src` (manifest.json, manifest.json.minisig, the bundle) again,
/// from root-owned copies, and unpacks it to /usr/lib/os/versions/<v>. Nothing outside versions/ is
/// touched. Refuses anything not newer than what is installed.
pub fn stage(l: &Layout, src: &Path) -> Res<Manifest> {
    let pubkey = fs::read_to_string(l.pubkey()).map_err(|_| format!("no update key at {} (updates are disabled on this image)", l.pubkey().display()))?;
    let versions = l.versions();
    fs::create_dir_all(&versions).map_err(|e| e.to_string())?;
    let incoming = versions.join(".incoming");
    let _ = fs::remove_dir_all(&incoming);
    fs::create_dir(&incoming).map_err(|e| e.to_string())?;
    fs::set_permissions(&incoming, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    let result = (|| {
        take(&src.join("manifest.json"), &incoming.join("manifest.json"), MAX_MANIFEST)?;
        take(&src.join("manifest.json.minisig"), &incoming.join("manifest.json.minisig"), MAX_SIG)?;
        let raw = fs::read(incoming.join("manifest.json")).map_err(|e| e.to_string())?;
        let sig = fs::read_to_string(incoming.join("manifest.json.minisig")).map_err(|e| e.to_string())?;
        verify_signature(&pubkey, &raw, &sig)?;
        let m = Manifest::parse(&raw)?;
        let st = State::load(l)?;
        if st.txn.is_some() {
            return Err("another update operation is unfinished; run `os-update-root boot` first".into());
        }
        // The channel is the user's preference, not a security boundary: root accepts both.
        check_offer(&m, None, &st.installed(l), Channel::Beta)?;
        if st.current.as_deref() == Some(m.version.as_str()) {
            return Err(format!("{} is already installed", m.version));
        }
        let bundle_path = incoming.join(&m.bundle.name);
        take(&src.join(&m.bundle.name), &bundle_path, m.bundle.size)?;
        bundle::check_bundle(&bundle_path, &m)?;
        let partial = versions.join(format!(".partial-{}", m.version));
        let _ = fs::remove_dir_all(&partial);
        bundle::unpack(&bundle_path, &m, &partial)?;
        fs::rename(incoming.join("manifest.json"), partial.join("manifest.json")).map_err(|e| e.to_string())?;
        fs::rename(incoming.join("manifest.json.minisig"), partial.join("manifest.json.minisig")).map_err(|e| e.to_string())?;
        fs::set_permissions(&partial, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        for f in ["manifest.json", "manifest.json.minisig"] {
            fs::set_permissions(partial.join(f), fs::Permissions::from_mode(0o644)).map_err(|e| e.to_string())?;
        }
        let dir = l.version_dir(&m.version);
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
        }
        fs::rename(&partial, &dir).map_err(|e| e.to_string())?;
        sync_dir(&versions);
        Ok(m)
    })();
    let _ = fs::remove_dir_all(&incoming);
    result
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Journal {
    /// Destination paths (relative to /) in the order they were first touched; `saved`: the previous
    /// entry is in saved/<path> (false: the apply created it).
    entries: Vec<(String, bool)>,
}

struct JournalFile {
    dir: PathBuf,
    j: Journal,
}

impl JournalFile {
    fn open(vdir: &Path, fresh: bool) -> Res<JournalFile> {
        let path = vdir.join("journal.json");
        if fresh {
            let _ = fs::remove_file(&path);
            let _ = fs::remove_dir_all(vdir.join("saved"));
        }
        let j = match fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("journal: {e}"))?,
            Err(_) => Journal::default(),
        };
        Ok(JournalFile { dir: vdir.to_path_buf(), j })
    }

    /// Saves what is at `rel` (a file or a symlink; absent is recorded too) before it is replaced.
    /// Only the first call per path counts: a resumed apply must not save its own new file.
    fn save(&mut self, l: &Layout, rel: &str) -> Res<()> {
        if self.j.entries.iter().any(|(p, _)| p == rel) {
            return Ok(());
        }
        let dest = l.path(rel);
        let saved = match fs::symlink_metadata(&dest) {
            Err(_) => false,
            Ok(md) => {
                let copy = self.dir.join("saved").join(rel);
                fs::create_dir_all(copy.parent().unwrap()).map_err(|e| e.to_string())?;
                let _ = fs::remove_file(&copy);
                if md.file_type().is_symlink() {
                    let to = fs::read_link(&dest).map_err(|e| e.to_string())?;
                    std::os::unix::fs::symlink(to, &copy).map_err(|e| e.to_string())?;
                } else if md.is_file() {
                    install_atomic(&dest, &copy, md.permissions().mode() & 0o7777)?;
                } else {
                    return Err(format!("{}: not a file", dest.display()));
                }
                true
            }
        };
        self.j.entries.push((rel.to_string(), saved));
        write_atomic(&self.dir.join("journal.json"), &serde_json::to_vec(&self.j).unwrap(), 0o644)
    }

    /// Puts every journaled path back the way it was (idempotent).
    fn restore(&self, l: &Layout) -> Res<()> {
        for (rel, saved) in self.j.entries.iter().rev() {
            let dest = l.path(rel);
            if !saved {
                match fs::remove_file(&dest) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(format!("{}: {e}", dest.display())),
                }
                continue;
            }
            let copy = self.dir.join("saved").join(rel);
            let md = fs::symlink_metadata(&copy).map_err(|e| format!("journal copy of {rel}: {e}"))?;
            if md.file_type().is_symlink() {
                symlink_atomic(&fs::read_link(&copy).map_err(|e| e.to_string())?, &dest)?;
            } else {
                install_atomic(&copy, &dest, md.permissions().mode() & 0o7777)?;
            }
        }
        Ok(())
    }
}

fn file_matches(path: &Path, sha: &str, mode: u32) -> bool {
    match fs::symlink_metadata(path) {
        Ok(md) if md.is_file() && md.permissions().mode() & 0o7777 == mode => sha256_file(path).map(|(h, _)| h == sha).unwrap_or(false),
        _ => false,
    }
}

fn flip(l: &Layout, to: Option<&str>) -> Res<()> {
    match to {
        Some(v) => symlink_atomic(Path::new(&format!("versions/{v}")), &l.current_link()),
        None => match fs::remove_file(l.current_link()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        },
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Applied {
    pub version: String,
    pub from: Option<String>,
    /// Bundle paths whose installed content changed (what to restart).
    pub changed: Vec<String>,
}

/// Switches to the staged version `v` (versions/<v> must be complete).
pub fn apply(l: &Layout, v: &str) -> Res<Applied> {
    let mut st = State::load(l)?;
    let resume = matches!(&st.txn, Some(t) if t.op == Op::Apply && t.version == v);
    if st.txn.is_some() && !resume {
        return Err("another update operation is unfinished; run `os-update-root boot` first".into());
    }
    let m = read_manifest(l, v)?;
    let from = if resume { st.txn.as_ref().unwrap().other.clone() } else { st.current.clone() };
    if !resume {
        st.txn = Some(Txn { op: Op::Apply, version: v.to_string(), other: from.clone() });
        st.save(l)?;
    }
    let from_m = from.as_deref().and_then(|f| read_manifest(l, f).ok());
    let vdir = l.version_dir(v);
    let mut journal = JournalFile::open(&vdir, !resume)?;
    let mut changed = Vec::new();

    // Programs: what the links resolve to now, then one rename of `current` switches all of them.
    let before: Vec<Option<String>> = m
        .files
        .iter()
        .map(|f| match target(&f.path) {
            Some(Target::Bin(n)) => sha256_file(&l.bin_link(n)).ok().map(|(h, _)| h),
            _ => None,
        })
        .collect();
    flip(l, Some(v))?;
    for (f, old) in m.files.iter().zip(&before) {
        match target(&f.path) {
            Some(Target::Bin(name)) => {
                let link = l.bin_link(name);
                let want = l.bin_target(name);
                if fs::read_link(&link).ok().as_deref() != Some(want.as_path()) {
                    journal.save(l, &format!("usr/local/bin/{name}"))?;
                    symlink_atomic(&want, &link)?;
                }
                if old.as_deref() != Some(f.sha256.as_str()) {
                    changed.push(f.path.clone());
                }
            }
            Some(Target::Rootfs(rel)) => {
                let dest = l.path(rel);
                if !file_matches(&dest, &f.sha256, f.mode) {
                    journal.save(l, rel)?;
                    install_atomic(&vdir.join(&f.path), &dest, f.mode)?;
                    changed.push(f.path.clone());
                }
            }
            None => return Err(format!("{}: not installable", f.path)),
        }
    }
    // What the previous release installed and this one no longer ships.
    if let Some(prev) = &from_m {
        for f in prev.files.iter().filter(|f| m.file(&f.path).is_none()) {
            let rel = match target(&f.path) {
                Some(Target::Bin(n)) => format!("usr/local/bin/{n}"),
                Some(Target::Rootfs(r)) => r.to_string(),
                None => continue,
            };
            if fs::symlink_metadata(l.path(&rel)).is_ok() {
                journal.save(l, &rel)?;
                fs::remove_file(l.path(&rel)).map_err(|e| e.to_string())?;
                changed.push(f.path.clone());
            }
        }
    }
    if let Some(p) = &from {
        if !st.previous.first().is_some_and(|x| x.as_deref() == Some(p.as_str())) {
            st.previous.insert(0, Some(p.clone()));
        }
    } else if st.previous.first() != Some(&None) {
        st.previous.insert(0, None);
    }
    st.current = Some(v.to_string());
    st.pending_health = Some(Pending { version: v.to_string(), boots: 0 });
    st.bad.retain(|b| b != v);
    st.txn = None;
    st.note("applied", v, from.clone().unwrap_or_else(|| "image".into()));
    st.save(l)?;
    Ok(Applied { version: v.to_string(), from, changed })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RolledBack {
    pub from: String,
    pub to: Option<String>,
    /// Bundle paths of the version rolled back from (what to restart).
    pub changed: Vec<String>,
}

/// Goes back to the previous version: restores everything the current one replaced, then switches
/// `current` back (or removes it when the image's own files return).
pub fn rollback(l: &Layout, reason: &str) -> Res<RolledBack> {
    let mut st = State::load(l)?;
    let (v, to) = match &st.txn {
        Some(t) if t.op == Op::Rollback => (t.version.clone(), t.other.clone()),
        Some(_) => return Err("an apply is unfinished; run `os-update-root boot` first".into()),
        None => {
            let v = st.current.clone().ok_or("nothing to roll back: the image's own version is running")?;
            let to = st.previous.first().cloned().ok_or("no previous version is kept")?;
            st.txn = Some(Txn { op: Op::Rollback, version: v.clone(), other: to.clone() });
            st.save(l)?;
            (v, to)
        }
    };
    let vdir = l.version_dir(&v);
    JournalFile::open(&vdir, false)?.restore(l)?;
    flip(l, to.as_deref())?;
    let changed = read_manifest(l, &v).map(|m| m.files.into_iter().map(|f| f.path).collect()).unwrap_or_default();
    if st.previous.first() == Some(&to) {
        st.previous.remove(0);
    }
    st.current = to.clone();
    st.pending_health = None;
    if !st.bad.contains(&v) {
        st.bad.push(v.clone());
    }
    st.txn = None;
    st.note("rolled_back", &v, format!("{} ({reason})", to.as_deref().unwrap_or("image")));
    st.save(l)?;
    Ok(RolledBack { from: v, to, changed })
}

/// The session came up healthy on `v`: keep it, prune old versions.
pub fn confirm(l: &Layout, v: &str) -> Res<()> {
    let mut st = State::load(l)?;
    if st.current.as_deref() != Some(v) {
        return Err(format!("{v} is not the current version"));
    }
    if st.pending_health.take().is_some() {
        st.note("healthy", v, String::new());
    }
    st.previous.truncate(KEEP);
    st.save(l)?;
    gc(l, &st)
}

/// Removes version directories that are neither current nor a kept rollback target, and leftovers.
pub fn gc(l: &Layout, st: &State) -> Res<()> {
    let keep: Vec<&str> = st.current.iter().chain(st.previous.iter().flatten()).chain(st.pending_boot.iter()).map(String::as_str).collect();
    let Ok(rd) = fs::read_dir(l.versions()) else { return Ok(()) };
    for e in rd.filter_map(Result::ok) {
        let name = e.file_name().to_string_lossy().into_owned();
        if !keep.contains(&name.as_str()) && e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            fs::remove_dir_all(e.path()).map_err(|err| format!("{}: {err}", e.path().display()))?;
        }
    }
    Ok(())
}

/// Stages `src` and marks it for `boot` (install on next restart).
pub fn stage_for_boot(l: &Layout, src: &Path) -> Res<Manifest> {
    let m = stage(l, src)?;
    let mut st = State::load(l)?;
    st.pending_boot = Some(m.version.clone());
    st.note("staged", &m.version, String::new());
    st.save(l)?;
    Ok(m)
}

/// Early boot (before the session): finish an interrupted operation, apply a version staged for this
/// start, and roll back a version that has not been confirmed healthy within MAX_UNHEALTHY_BOOTS boots.
pub fn boot(l: &Layout) -> Res<Vec<String>> {
    let mut done = Vec::new();
    let st = State::load(l)?;
    match &st.txn {
        Some(t) if t.op == Op::Apply => {
            apply(l, &t.version)?;
            done.push(format!("finished applying {}", t.version));
        }
        Some(t) => {
            rollback(l, "resumed")?;
            done.push(format!("finished rolling back {}", t.version));
        }
        None => {}
    }
    let mut st = State::load(l)?;
    if let Some(v) = st.pending_boot.take() {
        st.save(l)?;
        match apply(l, &v) {
            Ok(_) => done.push(format!("applied {v}")),
            Err(e) => {
                let mut st = State::load(l)?;
                st.note("failed", &v, e.clone());
                st.save(l)?;
                done.push(format!("could not apply {v}: {e}"));
            }
        }
    }
    let mut st = State::load(l)?;
    if let Some(p) = st.pending_health.as_mut() {
        p.boots += 1;
        if p.boots > MAX_UNHEALTHY_BOOTS {
            let v = p.version.clone();
            rollback(l, &format!("not confirmed healthy after {MAX_UNHEALTHY_BOOTS} starts"))?;
            done.push(format!("rolled back {v}"));
        } else {
            st.save(l)?;
        }
    }
    Ok(done)
}

/// Programs in /usr/local/bin that a release ships but that are not its links (a developer deploy
/// replaced them): the next apply saves and replaces them.
pub fn local_overrides(l: &Layout, st: &State) -> Vec<String> {
    let Some(v) = &st.current else { return Vec::new() };
    let Ok(m) = read_manifest(l, v) else { return Vec::new() };
    m.files
        .iter()
        .filter_map(|f| match target(&f.path) {
            Some(Target::Bin(n)) if fs::read_link(l.bin_link(n)).ok().as_deref() != Some(l.bin_target(n).as_path()) => Some(n.to_string()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bundle::tests::{meta, source};
    use crate::manifest::tests::{keypair, sign};
    use crate::util::testdir::TempDir;

    /// A fake root with the image's own files (a real os-shell program, a hypr config) and an update key;
    /// returns (layout, signing key).
    fn machine(t: &Path) -> (Layout, minisign::SecretKey) {
        let l = Layout::at(&t.join("root"));
        let (pk, sk) = keypair();
        for (p, body) in [("/etc/os/update.pub", pk.as_str()), ("/usr/local/bin/os-shell", "image shell"), ("/etc/os/hypr/hyprland.lua", "-- image hypr"), ("/etc/os/hypr/keep.lua", "-- untouched")] {
            fs::create_dir_all(l.path(p).parent().unwrap()).unwrap();
            fs::write(l.path(p), body).unwrap();
        }
        fs::set_permissions(l.path("/usr/local/bin/os-shell"), fs::Permissions::from_mode(0o755)).unwrap();
        (l, sk)
    }

    /// A signed release directory as the client would have downloaded it.
    fn release(t: &Path, sk: &minisign::SecretKey, version: &str, tag: &str) -> PathBuf {
        let src = t.join(format!("src-{version}"));
        let (bins, root) = source(&src, tag);
        let out = t.join(format!("rel-{version}"));
        let (m, _) = bundle::pack(&bins, Some(&root), &meta(version), &out).unwrap();
        let raw = fs::read(out.join("manifest.json")).unwrap();
        fs::write(out.join("manifest.json.minisig"), sign(sk, &raw)).unwrap();
        assert!(out.join(&m.bundle.name).exists());
        out
    }

    fn read(l: &Layout, p: &str) -> String {
        fs::read_to_string(l.path(p)).unwrap()
    }

    #[test]
    fn apply_switches_atomically_and_rolls_back_to_the_image() {
        let t = TempDir::new("store");
        let (l, sk) = machine(t.path());
        let r1 = release(t.path(), &sk, "1.0.0", "one");
        let m = stage(&l, &r1).unwrap();
        assert_eq!(m.version, "1.0.0");
        // Staging alone changes nothing outside versions/.
        assert_eq!(read(&l, "/usr/local/bin/os-shell"), "image shell");
        let a = apply(&l, "1.0.0").unwrap();
        assert_eq!(a.from, None);
        assert!(a.changed.contains(&"bin/os-shell".to_string()) && a.changed.contains(&"rootfs/etc/os/hypr/hyprland.lua".to_string()));
        assert_eq!(fs::read_link(l.bin_link("os-shell")).unwrap(), l.bin_target("os-shell"));
        assert_eq!(read(&l, "/usr/local/bin/os-shell"), "shell one");
        assert_eq!(read(&l, "/usr/local/bin/os-term"), "term");
        assert_eq!(read(&l, "/etc/os/hypr/hyprland.lua"), "-- hypr one");
        assert_eq!(read(&l, "/etc/os/hypr/keep.lua"), "-- untouched");
        assert_eq!(fs::metadata(l.path("/usr/local/bin/os-shell-start")).unwrap().permissions().mode() & 0o777, 0o755);
        let st = State::load(&l).unwrap();
        assert_eq!((st.current.as_deref(), st.previous.clone(), st.pending_health.clone().unwrap().version), (Some("1.0.0"), vec![None], "1.0.0".into()));
        // The same release again, and anything older, is refused.
        assert!(stage(&l, &r1).unwrap_err().contains("not newer"));

        let back = rollback(&l, "test").unwrap();
        assert_eq!((back.from.as_str(), back.to.clone()), ("1.0.0", None));
        assert_eq!(read(&l, "/usr/local/bin/os-shell"), "image shell");
        assert!(fs::symlink_metadata(l.bin_link("os-shell")).unwrap().is_file(), "the image's program is back as a file");
        assert!(!l.bin_link("os-term").exists() && !l.path("/usr/local/bin/os-shell-start").exists(), "files the release created are gone");
        assert_eq!(read(&l, "/etc/os/hypr/hyprland.lua"), "-- image hypr");
        assert!(fs::symlink_metadata(l.current_link()).is_err());
        let st = State::load(&l).unwrap();
        assert_eq!((st.current.clone(), st.previous.len(), st.bad.clone()), (None, 0, vec!["1.0.0".to_string()]));
        assert!(rollback(&l, "again").unwrap_err().contains("nothing to roll back"));
    }

    #[test]
    fn upgrade_chain_keeps_two_and_rolls_back_one_step() {
        let t = TempDir::new("chain");
        let (l, sk) = machine(t.path());
        for (v, tag) in [("1.0.0", "one"), ("1.1.0", "two"), ("1.2.0", "three"), ("1.3.0", "four")] {
            stage(&l, &release(t.path(), &sk, v, tag)).unwrap();
            let a = apply(&l, v).unwrap();
            // term never changes after the first release: no restart for it.
            assert_eq!(a.changed.contains(&"bin/os-term".to_string()), v == "1.0.0", "{v}");
            confirm(&l, v).unwrap();
        }
        let st = State::load(&l).unwrap();
        assert_eq!(st.previous, vec![Some("1.2.0".to_string()), Some("1.1.0".to_string())]);
        let mut kept: Vec<String> = fs::read_dir(l.versions()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        kept.sort();
        assert_eq!(kept, ["1.1.0", "1.2.0", "1.3.0"]);
        rollback(&l, "test").unwrap();
        assert_eq!(read(&l, "/usr/local/bin/os-shell"), "shell three");
        assert_eq!(read(&l, "/etc/os/hypr/hyprland.lua"), "-- hypr three");
        assert_eq!(fs::read_link(l.current_link()).unwrap(), Path::new("versions/1.2.0"));
        rollback(&l, "test").unwrap();
        assert_eq!(read(&l, "/usr/local/bin/os-shell"), "shell two");
        assert!(rollback(&l, "test").unwrap_err().contains("no previous"));
    }

    #[test]
    fn tampered_or_unsigned_releases_never_land() {
        let t = TempDir::new("tamper");
        let (l, sk) = machine(t.path());
        let r = release(t.path(), &sk, "1.0.0", "one");
        // Bundle swapped after signing.
        let name = Manifest::bundle_name("1.0.0");
        let good = fs::read(r.join(&name)).unwrap();
        let mut bad = good.clone();
        let mid = bad.len() / 2;
        bad[mid] ^= 1;
        fs::write(r.join(&name), &bad).unwrap();
        assert!(stage(&l, &r).unwrap_err().contains("sha256"));
        fs::write(r.join(&name), &good).unwrap();
        // Manifest edited after signing.
        let raw = fs::read_to_string(r.join("manifest.json")).unwrap();
        fs::write(r.join("manifest.json"), raw.replace("Test.", "Evil.")).unwrap();
        assert!(stage(&l, &r).unwrap_err().contains("signature"));
        // Signed by someone else.
        let (_, other) = keypair();
        fs::write(r.join("manifest.json"), &raw).unwrap();
        fs::write(r.join("manifest.json.minisig"), sign(&other, raw.as_bytes())).unwrap();
        assert!(stage(&l, &r).unwrap_err().contains("signature"));
        // No key in the image: nothing is accepted at all.
        fs::remove_file(l.pubkey()).unwrap();
        assert!(stage(&l, &r).unwrap_err().contains("no update key"));
        assert!(!l.version_dir("1.0.0").exists() && !l.versions().join(".incoming").exists());
        assert_eq!(read(&l, "/usr/local/bin/os-shell"), "image shell");
    }

    #[test]
    fn an_interrupted_apply_is_finished_at_boot() {
        let t = TempDir::new("power");
        let (l, sk) = machine(t.path());
        stage(&l, &release(t.path(), &sk, "1.0.0", "one")).unwrap();
        // Power is lost right after the transaction was recorded and one file was replaced.
        let mut st = State::load(&l).unwrap();
        st.txn = Some(Txn { op: Op::Apply, version: "1.0.0".into(), other: None });
        st.save(&l).unwrap();
        let mut j = JournalFile::open(&l.version_dir("1.0.0"), true).unwrap();
        j.save(&l, "etc/os/hypr/hyprland.lua").unwrap();
        fs::write(l.path("/etc/os/hypr/hyprland.lua"), "-- hypr one").unwrap();
        assert!(rollback(&l, "x").is_err(), "nothing else runs while a transaction is open");
        let done = boot(&l).unwrap();
        assert_eq!(done[0], "finished applying 1.0.0");
        assert_eq!(read(&l, "/usr/local/bin/os-shell"), "shell one");
        // The resumed apply kept the image's file in the journal (not its own half-written one).
        rollback(&l, "test").unwrap();
        assert_eq!(read(&l, "/etc/os/hypr/hyprland.lua"), "-- image hypr");
        assert_eq!(read(&l, "/usr/local/bin/os-shell"), "image shell");
    }

    #[test]
    fn staged_for_boot_then_unhealthy_boots_roll_back() {
        let t = TempDir::new("boot");
        let (l, sk) = machine(t.path());
        stage(&l, &release(t.path(), &sk, "1.0.0", "one")).unwrap();
        apply(&l, "1.0.0").unwrap();
        confirm(&l, "1.0.0").unwrap();
        stage_for_boot(&l, &release(t.path(), &sk, "1.1.0", "two")).unwrap();
        assert_eq!(read(&l, "/usr/local/bin/os-shell"), "shell one", "nothing changes before the restart");
        assert_eq!(boot(&l).unwrap(), vec!["applied 1.1.0"]);
        assert_eq!(read(&l, "/usr/local/bin/os-shell"), "shell two");
        assert_eq!(State::load(&l).unwrap().pending_health.unwrap().boots, 1);
        boot(&l).unwrap();
        let done = boot(&l).unwrap();
        assert_eq!(done, vec!["rolled back 1.1.0"]);
        assert_eq!(read(&l, "/usr/local/bin/os-shell"), "shell one");
        let st = State::load(&l).unwrap();
        assert_eq!((st.current.as_deref(), st.bad.clone()), (Some("1.0.0"), vec!["1.1.0".to_string()]));
    }

    #[test]
    fn developer_deploys_are_reported() {
        let t = TempDir::new("override");
        let (l, sk) = machine(t.path());
        stage(&l, &release(t.path(), &sk, "1.0.0", "one")).unwrap();
        apply(&l, "1.0.0").unwrap();
        let st = State::load(&l).unwrap();
        assert!(local_overrides(&l, &st).is_empty());
        fs::remove_file(l.bin_link("os-term")).unwrap();
        fs::write(l.bin_link("os-term"), "dev build").unwrap();
        assert_eq!(local_overrides(&l, &st), vec!["os-term"]);
    }
}
