//! The release bundle: a gzip'd tar of `bin/<program>` and `rootfs/<path>` entries. `pack` builds it
//! (CI, tests) together with the unsigned manifest; `unpack` extracts it defensively: only regular
//! files the signed manifest lists, each with its size and sha256 checked, nothing else.
use crate::manifest::{target, Asset, Channel, FileEntry, Manifest, MAX_BUNDLE, SCHEMA};
use crate::util::{sha256_file, Res};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

pub struct Meta<'a> {
    pub version: &'a str,
    pub channel: Channel,
    pub min_compatible: &'a str,
    pub released: &'a str,
    pub changelog: &'a str,
}

/// Programs go in as 0755; rootfs files keep the modes build-image.sh gives them (scripts in
/// usr/local/{bin,sbin} 0755, everything else 0644), whatever the checkout's file modes are.
fn rootfs_mode(rel: &str) -> u32 {
    if rel.starts_with("usr/local/bin/") || rel.starts_with("usr/local/sbin/") {
        0o755
    } else {
        0o644
    }
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) -> Res<()> {
    let mut entries: Vec<_> = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let ft = e.file_type().map_err(|e| e.to_string())?;
        if ft.is_dir() {
            walk(&p, base, out)?;
        } else if ft.is_file() {
            out.push(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

/// Builds `<out>/os-<version>.tar.gz` and `<out>/manifest.json` from the given programs and the rootfs
/// tree. Rootfs files outside the allowed update paths are left out and returned (image territory).
pub fn pack(bins: &[PathBuf], rootfs: Option<&Path>, meta: &Meta, out: &Path) -> Res<(Manifest, Vec<String>)> {
    let mut items: Vec<(String, PathBuf, u32)> = Vec::new();
    for b in bins {
        let name = b.file_name().ok_or("bad program path")?.to_string_lossy().into_owned();
        items.push((format!("bin/{name}"), b.clone(), 0o755));
    }
    let mut skipped = Vec::new();
    if let Some(root) = rootfs {
        let mut rels = Vec::new();
        walk(root, root, &mut rels)?;
        for rel in rels {
            let path = format!("rootfs/{rel}");
            if target(&path).is_some() {
                items.push((path, root.join(&rel), rootfs_mode(&rel)));
            } else {
                skipped.push(rel);
            }
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let name = Manifest::bundle_name(meta.version);
    let bundle_path = out.join(&name);
    let gz = flate2::write::GzEncoder::new(File::create(&bundle_path).map_err(|e| e.to_string())?, flate2::Compression::best());
    let mut tar = tar::Builder::new(gz);
    let mut files = Vec::new();
    for (path, src, mode) in &items {
        let data = fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(*mode);
        h.set_mtime(0);
        h.set_uid(0);
        h.set_gid(0);
        h.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut h, path, data.as_slice()).map_err(|e| e.to_string())?;
        files.push(FileEntry { path: path.clone(), sha256: crate::util::sha256_bytes(&data), size: data.len() as u64, mode: *mode });
    }
    tar.into_inner().and_then(|gz| gz.finish()).and_then(|mut f| f.flush()).map_err(|e| e.to_string())?;
    let (sha256, size) = sha256_file(&bundle_path).map_err(|e| e.to_string())?;
    let m = Manifest {
        schema: SCHEMA,
        version: meta.version.into(),
        channel: meta.channel,
        min_compatible: meta.min_compatible.into(),
        released: meta.released.into(),
        changelog: meta.changelog.into(),
        bundle: Asset { name, sha256, size },
        files,
    };
    // Same checks a client runs: CI fails here instead of shipping something no machine accepts.
    let json = serde_json::to_vec_pretty(&m).map_err(|e| e.to_string())?;
    Manifest::parse(&json)?;
    fs::write(out.join("manifest.json"), &json).map_err(|e| e.to_string())?;
    Ok((m, skipped))
}

/// Checks the downloaded bundle file against the signed manifest (size first, then sha256).
pub fn check_bundle(path: &Path, m: &Manifest) -> Res<()> {
    let len = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if len != m.bundle.size || len > MAX_BUNDLE {
        return Err(format!("bundle size {len} does not match the signed size {}", m.bundle.size));
    }
    let (sha, _) = sha256_file(path).map_err(|e| e.to_string())?;
    if sha != m.bundle.sha256 {
        return Err("bundle sha256 does not match the signed manifest".into());
    }
    Ok(())
}

fn plain_relative(p: &Path) -> bool {
    p.components().all(|c| matches!(c, Component::Normal(_))) && p.components().next().is_some()
}

/// Extracts the (already checked) bundle into `dest` (which must not exist yet). Every entry must be a
/// regular file the manifest lists, with the listed size and sha256; directories are created from the
/// file paths; links, devices and anything unlisted fail the whole extraction.
pub fn unpack(bundle: &Path, m: &Manifest, dest: &Path) -> Res<()> {
    fs::create_dir(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let gz = flate2::read::GzDecoder::new(File::open(bundle).map_err(|e| e.to_string())?);
    let mut ar = tar::Archive::new(gz);
    let mut seen = HashSet::new();
    for entry in ar.entries().map_err(|e| format!("bundle: {e}"))? {
        let mut entry = entry.map_err(|e| format!("bundle: {e}"))?;
        let path = entry.path().map_err(|e| format!("bundle: {e}"))?.into_owned();
        let kind = entry.header().entry_type();
        if kind == tar::EntryType::Directory {
            continue;
        }
        if kind != tar::EntryType::Regular || !plain_relative(&path) {
            return Err(format!("bundle: refused entry {}", path.display()));
        }
        let key = path.to_string_lossy().into_owned();
        let want = m.file(&key).ok_or_else(|| format!("bundle: {key} is not in the signed manifest"))?;
        if !seen.insert(key.clone()) || entry.size() != want.size {
            return Err(format!("bundle: {key} duplicated or wrong size"));
        }
        let out = dest.join(&path);
        fs::create_dir_all(out.parent().unwrap()).map_err(|e| e.to_string())?;
        let mut f = OpenOptions::new().write(true).create_new(true).mode(want.mode).open(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut n = 0u64;
        loop {
            let r = entry.read(&mut buf).map_err(|e| format!("bundle: {e}"))?;
            if r == 0 {
                break;
            }
            n += r as u64;
            if n > want.size {
                return Err(format!("bundle: {key} is longer than signed"));
            }
            h.update(&buf[..r]);
            f.write_all(&buf[..r]).map_err(|e| e.to_string())?;
        }
        f.sync_all().map_err(|e| e.to_string())?;
        if crate::util::hex(&h.finalize()) != want.sha256 {
            return Err(format!("bundle: {key} sha256 does not match the signed manifest"));
        }
    }
    if let Some(missing) = m.files.iter().find(|f| !seen.contains(&f.path)) {
        return Err(format!("bundle: {} is missing", missing.path));
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::util::testdir::TempDir;

    /// A source tree with two programs and a small rootfs (one file outside the allowed paths).
    pub fn source(t: &Path, tag: &str) -> (Vec<PathBuf>, PathBuf) {
        let bins = t.join("bins");
        let root = t.join("rootfs");
        for (p, body) in [
            (bins.join("os-shell"), format!("shell {tag}")),
            (bins.join("os-term"), "term".to_string()),
            (root.join("etc/os/hypr/hyprland.lua"), format!("-- hypr {tag}")),
            (root.join("usr/local/bin/os-shell-start"), format!("#!/bin/sh\n# {tag}")),
            (root.join("boot/grub/grub.cfg"), "nope".to_string()),
        ] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, body).unwrap();
        }
        (vec![bins.join("os-shell"), bins.join("os-term")], root)
    }

    pub fn meta(version: &str) -> Meta<'_> {
        Meta { version, channel: Channel::Stable, min_compatible: "0.0.0", released: "2026-12-04T00:00:00Z", changelog: "Test." }
    }

    #[test]
    fn pack_then_unpack() {
        let t = TempDir::new("bundle");
        let (bins, root) = source(t.path(), "a");
        let out = t.path().join("out");
        let (m, skipped) = pack(&bins, Some(&root), &meta("1.0.0"), &out).unwrap();
        assert_eq!(skipped, vec!["boot/grub/grub.cfg"]);
        assert_eq!(m.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["bin/os-shell", "bin/os-term", "rootfs/etc/os/hypr/hyprland.lua", "rootfs/usr/local/bin/os-shell-start"]);
        assert_eq!(m.file("rootfs/usr/local/bin/os-shell-start").unwrap().mode, 0o755);
        assert_eq!(Manifest::parse(&fs::read(out.join("manifest.json")).unwrap()).unwrap(), m);
        let bundle = out.join(&m.bundle.name);
        check_bundle(&bundle, &m).unwrap();
        let x = t.path().join("x");
        unpack(&bundle, &m, &x).unwrap();
        assert_eq!(fs::read_to_string(x.join("bin/os-shell")).unwrap(), "shell a");
        // Same input, same bytes (reproducible bundles).
        let (m2, _) = pack(&bins, Some(&root), &meta("1.0.0"), &t.path().join("out2")).unwrap();
        assert_eq!(m2.bundle.sha256, m.bundle.sha256);
    }

    #[test]
    fn hash_mismatches_are_refused() {
        let t = TempDir::new("mismatch");
        let (bins, root) = source(t.path(), "a");
        let out = t.path().join("out");
        let (m, _) = pack(&bins, Some(&root), &meta("1.0.0"), &out).unwrap();
        let bundle = out.join(&m.bundle.name);
        // A manifest that lies about one file: extraction fails and names it.
        let mut lying = m.clone();
        lying.files[0].sha256 = "0".repeat(64);
        let err = unpack(&bundle, &lying, &t.path().join("x1")).unwrap_err();
        assert!(err.contains("bin/os-shell") && err.contains("sha256"), "{err}");
        // A file the manifest does not list.
        let mut short = m.clone();
        short.files.remove(1);
        assert!(unpack(&bundle, &short, &t.path().join("x2")).unwrap_err().contains("not in the signed manifest"));
        // A listed file that is missing from the bundle.
        let mut extra = m.clone();
        extra.files.push(FileEntry { path: "bin/os-files".into(), sha256: "1".repeat(64), size: 1, mode: 0o755 });
        assert!(unpack(&bundle, &extra, &t.path().join("x3")).unwrap_err().contains("missing"));
        // A tampered bundle file fails the bundle check.
        let mut bytes = fs::read(&bundle).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xff;
        fs::write(&bundle, &bytes).unwrap();
        assert!(check_bundle(&bundle, &m).unwrap_err().contains("sha256"));
        bytes.push(0);
        fs::write(&bundle, &bytes).unwrap();
        assert!(check_bundle(&bundle, &m).unwrap_err().contains("size"));
    }

    #[test]
    fn links_and_escapes_are_refused() {
        let t = TempDir::new("evil");
        let bundle = t.path().join("evil.tar.gz");
        let gz = flate2::write::GzEncoder::new(File::create(&bundle).unwrap(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gz);
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(tar::EntryType::Symlink);
        h.set_size(0);
        tar.append_link(&mut h, "bin/os-shell", "/etc/shadow").unwrap();
        tar.into_inner().unwrap().finish().unwrap();
        let m = crate::manifest::tests::sample("1.0.0");
        assert!(unpack(&bundle, &m, &t.path().join("x")).unwrap_err().contains("refused"));
    }
}
