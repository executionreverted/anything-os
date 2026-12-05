//! The mounted filesystems: /proc/self/mountinfo for what is where, statvfs for how full it is.
//! Pseudo filesystems (proc, sysfs, cgroups, tmpfs, overlays…) are left out of the overview, but every
//! mount point is kept for the scan so it never wanders into another filesystem.
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    pub point: PathBuf,
    pub fstype: String,
    pub device: String,
    /// The mount's options and the filesystem's (super) options, comma separated.
    pub options: String,
    /// btrfs: the subvolume mounted here (`/@home`).
    pub subvol: Option<String>,
    /// btrfs: the compression (`zstd:3`).
    pub compress: Option<String>,
    pub total: u64,
    pub free: u64,
    pub avail: u64,
    pub read_only: bool,
}

impl Mount {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    /// Used share of what a user can have (as df shows it).
    pub fn frac(&self) -> f32 {
        let denom = self.used() + self.avail;
        if denom == 0 {
            0.0
        } else {
            self.used() as f32 / denom as f32
        }
    }
}

/// Unescapes mountinfo's octal escapes (`\040` is a space).
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 4 <= b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push(((b[i + 1] - b'0') as u32 * 64 + (b[i + 2] - b'0') as u32 * 8 + (b[i + 3] - b'0') as u32) as u8);
            i += 4;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Filesystems that hold no user data.
const PSEUDO: &[&str] = &[
    "proc", "sysfs", "devtmpfs", "devpts", "tmpfs", "securityfs", "cgroup", "cgroup2", "pstore", "bpf", "debugfs", "tracefs", "configfs", "fusectl", "mqueue", "hugetlbfs", "autofs",
    "efivarfs", "binfmt_misc", "overlay", "squashfs", "nsfs", "ramfs", "rpc_pipefs", "fuse.portal", "fuse.gvfsd-fuse", "selinuxfs",
];

/// One mountinfo line: (mount point, fstype, source, options).
pub fn parse_line(line: &str) -> Option<(PathBuf, String, String, String)> {
    let (left, right) = line.split_once(" - ")?;
    let l: Vec<&str> = left.split(' ').collect();
    let r: Vec<&str> = right.split(' ').collect();
    let point = PathBuf::from(unescape(l.get(4)?));
    let opts = l.get(5).copied().unwrap_or("");
    let fstype = r.first()?.to_string();
    let source = unescape(r.get(1).copied().unwrap_or(""));
    let sup = r.get(2).copied().unwrap_or("");
    Some((point, fstype, source, format!("{opts},{sup}")))
}

fn opt<'a>(options: &'a str, key: &str) -> Option<&'a str> {
    options.split(',').find_map(|o| o.strip_prefix(key).and_then(|v| v.strip_prefix('=')))
}

/// Every mount point in a mountinfo text (the scan never enters them).
pub fn points(text: &str) -> HashSet<PathBuf> {
    text.lines().filter_map(parse_line).map(|(p, ..)| p).collect()
}

/// The real filesystems in a mountinfo text, without sizes. A device mounted twice (btrfs
/// subvolumes of one filesystem) is listed once per mount: each subvolume is its own place.
pub fn parse(text: &str) -> Vec<Mount> {
    let mut out: Vec<Mount> = Vec::new();
    for (point, fstype, device, options) in text.lines().filter_map(parse_line) {
        if PSEUDO.contains(&fstype.as_str()) || fstype.starts_with("fuse.") && fstype != "fuse.sshfs" {
            continue;
        }
        // Bind mounts of WSL's internals and docker's layers are not places.
        let p = point.to_string_lossy();
        if p.starts_with("/proc") || p.starts_with("/sys") || p.starts_with("/run") && !p.starts_with("/run/media") || p.starts_with("/dev") || p.starts_with("/var/lib/docker") || p == "/init" {
            continue;
        }
        if out.iter().any(|m| m.point == point) {
            continue;
        }
        let subvol = (fstype == "btrfs").then(|| opt(&options, "subvol").map(str::to_string)).flatten();
        let compress = (fstype == "btrfs").then(|| opt(&options, "compress").or_else(|| opt(&options, "compress-force")).map(str::to_string)).flatten();
        let read_only = options.split(',').next() == Some("ro");
        out.push(Mount { point, fstype, device, options, subvol, compress, total: 0, free: 0, avail: 0, read_only });
    }
    out.sort_by(|a, b| {
        let rank = |m: &Mount| if m.point == Path::new("/") { 0 } else if m.point.starts_with("/home") { 1 } else { 2 };
        rank(a).cmp(&rank(b)).then(a.point.cmp(&b.point))
    });
    out
}

/// statvfs: (total, free, available to users) in bytes.
pub fn statvfs(path: &Path) -> Option<(u64, u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: c is a valid NUL-terminated path; st is written by the call.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let f = st.f_frsize as u64;
    Some((st.f_blocks as u64 * f, st.f_bfree as u64 * f, st.f_bavail as u64 * f))
}

/// The machine's filesystems with their sizes; empty ones (size 0) are left out.
pub fn read() -> Vec<Mount> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    parse(&text)
        .into_iter()
        .filter_map(|mut m| {
            let (total, free, avail) = statvfs(&m.point)?;
            (total > 0).then(|| {
                m.total = total;
                m.free = free;
                m.avail = avail;
                m
            })
        })
        .collect()
}

/// The mount holding `path` (the longest mount point that is its prefix).
pub fn holding<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    mounts.iter().filter(|m| path.starts_with(&m.point)).max_by_key(|m| m.point.as_os_str().len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: &str = "\
22 1 0:21 /@ / rw,noatime shared:1 - btrfs /dev/nvme0n1p2 rw,compress=zstd:3,ssd,space_cache=v2,subvolid=256,subvol=/@
23 22 0:21 /@home /home rw,noatime shared:2 - btrfs /dev/nvme0n1p2 rw,compress=zstd:3,ssd,space_cache=v2,subvolid=257,subvol=/@home
24 22 0:5 / /proc rw,nosuid,nodev,noexec,relatime shared:5 - proc proc rw
25 22 0:6 / /run rw,nosuid,nodev shared:6 - tmpfs tmpfs rw,size=1600m
26 22 259:1 / /boot/efi rw,relatime shared:7 - vfat /dev/nvme0n1p1 rw,fmask=0077
27 22 8:17 / /run/media/cnr/My\\040Drive rw,nosuid shared:8 - exfat /dev/sdb1 rw
28 22 0:40 / /sys/fs/cgroup rw shared:9 - cgroup2 cgroup2 rw
";

    #[test]
    fn real_filesystems_are_kept_and_btrfs_notes_read() {
        let m = parse(INFO);
        let points: Vec<String> = m.iter().map(|m| m.point.to_string_lossy().into_owned()).collect();
        assert_eq!(points, vec!["/", "/home", "/boot/efi", "/run/media/cnr/My Drive"]);
        assert_eq!(m[0].fstype, "btrfs");
        assert_eq!(m[0].compress.as_deref(), Some("zstd:3"));
        assert_eq!(m[1].subvol.as_deref(), Some("/@home"));
        assert_eq!(m[2].compress, None);
        assert_eq!(m[3].device, "/dev/sdb1");
    }

    #[test]
    fn every_mount_point_is_a_wall_for_the_scan() {
        let p = points(INFO);
        assert!(p.contains(Path::new("/proc")) && p.contains(Path::new("/home")) && p.contains(Path::new("/run/media/cnr/My Drive")));
    }

    #[test]
    fn the_holding_mount_is_the_longest_prefix() {
        let m = parse(INFO);
        assert_eq!(holding(&m, Path::new("/home/cnr/x")).unwrap().point, PathBuf::from("/home"));
        assert_eq!(holding(&m, Path::new("/etc")).unwrap().point, PathBuf::from("/"));
    }

    #[test]
    fn statvfs_reads_the_root() {
        let (total, free, avail) = statvfs(Path::new("/")).unwrap();
        assert!(total > 0 && free <= total && avail <= free.max(avail));
    }
}
