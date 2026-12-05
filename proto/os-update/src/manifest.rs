//! The signed release manifest (manifest.json + manifest.json.minisig) and the rules every offer must
//! pass before any byte of the bundle is used: signature by the key baked into the image, schema and
//! path checks, version policy (never older than what runs, never past `min_compatible`), channel.
use crate::util::{is_sha256_hex, Res};
use crate::version::Version;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const SCHEMA: u32 = 1;
pub const MAX_MANIFEST: u64 = 1 << 20;
pub const MAX_SIG: u64 = 4096;
pub const MAX_BUNDLE: u64 = 512 << 20;
pub const MAX_UNPACKED: u64 = 1 << 30;
pub const MAX_FILES: usize = 4096;

/// Where `rootfs/` entries of a bundle may land. Boot, PAM, sudo, ssh and initramfs files are image
/// territory (they need a rebuild or a reboot to be safe) and the update key itself never changes
/// through an update.
pub const ROOTFS_ALLOWED: &[&str] = &[
    "etc/os/",
    "etc/polkit-1/rules.d/",
    "etc/systemd/system/",
    "etc/systemd/user/",
    "etc/xdg/",
    // The OS's programs and session scripts, root helpers, desktop entries and mime type (only ours).
    "usr/bin/os-",
    "usr/lib/os/bin/",
    "usr/share/applications/os-",
    "usr/share/mime/packages/os-",
    // The image's own overrides of other packages' desktop entries (they hide or rename them).
    "usr/local/share/applications/",
    "usr/share/icons/OS-Mono/",
    "usr/share/fonts/os/",
    "usr/share/polkit-1/actions/",
];
pub const ROOTFS_DENIED: &[&str] = &["etc/os/update.pub"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Beta,
}

impl Channel {
    pub fn parse(s: &str) -> Option<Channel> {
        match s {
            "stable" => Some(Channel::Stable),
            "beta" => Some(Channel::Beta),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Beta => "beta",
        }
    }

    /// A machine on `self` takes releases published on `offered`: beta takes both, stable only stable.
    pub fn accepts(self, offered: Channel) -> bool {
        self == Channel::Beta || offered == Channel::Stable
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    /// `bin/<name>` (a program, linked from <prefix>/bin) or `rootfs/<path under />`.
    pub path: String,
    pub sha256: String,
    pub size: u64,
    /// 0o644 or 0o755 (as a decimal number in JSON, e.g. 493).
    pub mode: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub version: String,
    pub channel: Channel,
    /// The oldest installed version this release may be applied on top of.
    pub min_compatible: String,
    /// RFC 3339 build time.
    pub released: String,
    pub changelog: String,
    pub bundle: Asset,
    pub files: Vec<FileEntry>,
}

/// What a bundle path installs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target<'a> {
    Bin(&'a str),
    Rootfs(&'a str),
}

/// Where a program's link lives, relative to / (`usr/bin/<name>` for the default prefix).
pub fn bin_rel(name: &str) -> String {
    crate::prefix::bin(name).trim_start_matches('/').to_string()
}

pub fn target(path: &str) -> Option<Target<'_>> {
    if let Some(name) = path.strip_prefix("bin/") {
        return (!name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')).then_some(Target::Bin(name));
    }
    let rel = path.strip_prefix("rootfs/")?;
    let clean = rel.len() <= 255
        && rel.split('/').all(|c| !c.is_empty() && c != "." && c != ".." && !c.starts_with(".os-update") && c.bytes().all(|b| b.is_ascii_alphanumeric() || b"._@+-".contains(&b)));
    (clean && ROOTFS_ALLOWED.iter().any(|p| rel.starts_with(p)) && !ROOTFS_DENIED.contains(&rel)).then_some(Target::Rootfs(rel))
}

impl Manifest {
    /// Parses and checks the structure. Callers verify the signature on the raw bytes first.
    pub fn parse(bytes: &[u8]) -> Res<Manifest> {
        let m: Manifest = serde_json::from_slice(bytes).map_err(|e| format!("manifest: {e}"))?;
        m.validate()?;
        Ok(m)
    }

    pub fn version(&self) -> Version {
        Version::parse(&self.version).expect("validated")
    }

    pub fn min_compatible(&self) -> Version {
        Version::parse(&self.min_compatible).expect("validated")
    }

    pub fn bundle_name(version: &str) -> String {
        format!("os-{version}.tar.gz")
    }

    fn validate(&self) -> Res<()> {
        if self.schema != SCHEMA {
            return Err(format!("manifest schema {} is not supported (this client reads {SCHEMA}); update the OS image", self.schema));
        }
        let v = Version::parse(&self.version).ok_or("manifest: bad version")?;
        let min = Version::parse(&self.min_compatible).ok_or("manifest: bad min_compatible")?;
        if min > v {
            return Err("manifest: min_compatible is newer than the version".into());
        }
        if self.channel == Channel::Stable && v.is_prerelease() {
            return Err("manifest: a pre-release cannot be on the stable channel".into());
        }
        if self.bundle.name != Self::bundle_name(&self.version) || !is_sha256_hex(&self.bundle.sha256) || self.bundle.size == 0 || self.bundle.size > MAX_BUNDLE {
            return Err("manifest: bad bundle entry".into());
        }
        if self.files.is_empty() || self.files.len() > MAX_FILES {
            return Err("manifest: bad file count".into());
        }
        let mut seen = HashSet::new();
        let mut dests = HashSet::new();
        let mut total = 0u64;
        for f in &self.files {
            let t = target(&f.path).ok_or_else(|| format!("manifest: path not allowed: {}", f.path))?;
            if !seen.insert(f.path.as_str()) {
                return Err(format!("manifest: duplicate path {}", f.path));
            }
            // A program and a rootfs script must not both claim <prefix>/bin/<name>.
            let dest = match t {
                Target::Bin(n) => bin_rel(n),
                Target::Rootfs(r) => r.to_string(),
            };
            if !dests.insert(dest) {
                return Err(format!("manifest: two entries install {}", f.path));
            }
            if !is_sha256_hex(&f.sha256) || !(f.mode == 0o644 || f.mode == 0o755) {
                return Err(format!("manifest: bad entry {}", f.path));
            }
            total = total.saturating_add(f.size);
        }
        // A file and a directory must not share a path (rootfs/a and rootfs/a/b).
        for f in &self.files {
            let dir = format!("{}/", f.path);
            if self.files.iter().any(|o| o.path.starts_with(&dir)) {
                return Err(format!("manifest: {} is both a file and a directory", f.path));
            }
        }
        if total > MAX_UNPACKED {
            return Err("manifest: unpacked size too large".into());
        }
        Ok(())
    }

    pub fn file(&self, path: &str) -> Option<&FileEntry> {
        self.files.iter().find(|f| f.path == path)
    }
}

/// Verifies a minisign signature (prehashed Ed25519, the minisign default) over `data` with the public
/// key file contents `pubkey` (the two-line .pub format, or the bare base64 line).
pub fn verify_signature(pubkey: &str, data: &[u8], sig: &str) -> Res<()> {
    use minisign_verify::{PublicKey, Signature};
    let pk = PublicKey::decode(pubkey.trim()).or_else(|_| PublicKey::from_base64(pubkey.trim())).map_err(|e| format!("update key: {e}"))?;
    let s = Signature::decode(sig).map_err(|e| format!("signature: {e}"))?;
    pk.verify(data, &s, false).map_err(|e| format!("signature does not verify: {e}"))
}

/// The release policy for an offer that already passed the signature check.
/// `tag`: the version in the GitHub release tag (it must name the signed version: a valid old manifest
/// re-published under a new tag is refused).
pub fn check_offer(m: &Manifest, tag: Option<&Version>, installed: &Version, channel: Channel) -> Res<()> {
    let v = m.version();
    if let Some(t) = tag {
        if *t != v {
            return Err(format!("release tag v{t} does not match the signed version {v}"));
        }
    }
    if !channel.accepts(m.channel) {
        return Err(format!("{v} is a {} release; this machine follows {}", m.channel.name(), channel.name()));
    }
    if v <= *installed {
        return Err(format!("{v} is not newer than the installed {installed} (downgrades go through rollback)"));
    }
    if m.min_compatible() > *installed {
        return Err(format!("{v} needs at least {} installed first (this machine has {installed})", m.min_compatible));
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn sample(version: &str) -> Manifest {
        Manifest {
            schema: 1,
            version: version.into(),
            channel: if Version::parse(version).unwrap().is_prerelease() { Channel::Beta } else { Channel::Stable },
            min_compatible: "0.0.0".into(),
            released: "2026-12-04T00:00:00Z".into(),
            changelog: "Things.".into(),
            bundle: Asset { name: Manifest::bundle_name(version), sha256: "a".repeat(64), size: 10 },
            files: vec![
                FileEntry { path: "bin/os-shell".into(), sha256: "b".repeat(64), size: 3, mode: 0o755 },
                FileEntry { path: "rootfs/etc/os/hypr/hyprland.lua".into(), sha256: "c".repeat(64), size: 3, mode: 0o644 },
            ],
        }
    }

    fn reparse(m: &Manifest) -> Res<Manifest> {
        Manifest::parse(&serde_json::to_vec(m).unwrap())
    }

    #[test]
    fn parses_a_valid_manifest() {
        let m = sample("1.2.0");
        assert_eq!(reparse(&m).unwrap(), m);
        assert!(Manifest::parse(b"{}").is_err());
        assert!(Manifest::parse(b"not json").is_err());
    }

    #[test]
    fn rejects_bad_manifests() {
        let cases: Vec<Box<dyn Fn(&mut Manifest)>> = vec![
            Box::new(|m| m.schema = 2),
            Box::new(|m| m.version = "1.2".into()),
            Box::new(|m| m.min_compatible = "9.0.0".into()),
            Box::new(|m| m.version = "1.2.0-beta.1".into()),
            Box::new(|m| m.bundle.name = "evil.tar.gz".into()),
            Box::new(|m| m.bundle.sha256 = "XYZ".into()),
            Box::new(|m| m.bundle.size = MAX_BUNDLE + 1),
            Box::new(|m| m.files.clear()),
            Box::new(|m| m.files[0].path = "bin/../x".into()),
            Box::new(|m| m.files[0].path = "rootfs/etc/shadow".into()),
            Box::new(|m| m.files[0].path = "rootfs/etc/os/../../etc/shadow".into()),
            Box::new(|m| m.files[0].path = "rootfs/etc/os/update.pub".into()),
            Box::new(|m| m.files[0].path = "rootfs//etc/os/x".into()),
            Box::new(|m| m.files.push(FileEntry { path: "rootfs/usr/bin/os-shell".into(), sha256: "d".repeat(64), size: 1, mode: 0o755 })),
            Box::new(|m| m.files[0].mode = 0o4755),
            Box::new(|m| m.files[1].path = m.files[0].path.clone()),
            Box::new(|m| m.files.push(FileEntry { path: "rootfs/etc/os/hypr/hyprland.lua/x".into(), sha256: "d".repeat(64), size: 1, mode: 0o644 })),
        ];
        for (i, f) in cases.iter().enumerate() {
            let mut m = sample("1.2.0");
            f(&mut m);
            assert!(reparse(&m).is_err(), "case {i} should fail");
        }
    }

    #[test]
    fn targets() {
        assert_eq!(target("bin/os-shell"), Some(Target::Bin("os-shell")));
        assert_eq!(target("rootfs/usr/bin/os-session"), Some(Target::Rootfs("usr/bin/os-session")));
        assert_eq!(target("rootfs/usr/lib/os/bin/os-firewall"), Some(Target::Rootfs("usr/lib/os/bin/os-firewall")));
        assert_eq!(target("rootfs/usr/bin/sudo"), None, "only the OS's own programs");
        assert_eq!(target("rootfs/usr/lib/os/current"), None, "never the update store");
        assert_eq!(target("rootfs/usr/share/applications/firefox.desktop"), None);
        assert_eq!(target("bin/Os"), None);
        assert_eq!(target("rootfs/etc/os/.os-update-tmp.x"), None);
        assert_eq!(target("rootfs/boot/grub/grub.cfg"), None);
        assert_eq!(target("other/x"), None);
    }

    #[test]
    fn channel_and_version_policy() {
        let installed = Version::parse("1.0.0").unwrap();
        let m = sample("1.1.0");
        assert!(check_offer(&m, Some(&Version::parse("v1.1.0").unwrap()), &installed, Channel::Stable).is_ok());
        assert!(check_offer(&m, None, &installed, Channel::Beta).is_ok(), "beta takes stable");
        assert!(check_offer(&m, Some(&Version::parse("1.2.0").unwrap()), &installed, Channel::Stable).is_err(), "tag mismatch");
        assert!(check_offer(&sample("1.0.0"), None, &installed, Channel::Stable).is_err(), "same version");
        assert!(check_offer(&sample("0.9.0"), None, &installed, Channel::Stable).is_err(), "downgrade");
        let beta = sample("1.1.0-beta.1");
        assert!(check_offer(&beta, None, &installed, Channel::Stable).is_err(), "stable refuses beta");
        assert!(check_offer(&beta, None, &installed, Channel::Beta).is_ok());
        let mut needs = sample("2.0.0");
        needs.min_compatible = "1.5.0".into();
        assert!(check_offer(&needs, None, &installed, Channel::Stable).is_err(), "min_compatible");
        assert!(check_offer(&needs, None, &Version::parse("1.5.0").unwrap(), Channel::Stable).is_ok());
    }

    /// Throwaway keys: (public key file text, signer).
    pub fn keypair() -> (String, minisign::SecretKey) {
        let kp = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        (kp.pk.to_box().unwrap().to_string(), kp.sk)
    }

    pub fn sign(sk: &minisign::SecretKey, data: &[u8]) -> String {
        minisign::sign(None, sk, std::io::Cursor::new(data), Some("os-update test"), None).unwrap().to_string()
    }

    #[test]
    fn signatures() {
        let (pk, sk) = keypair();
        let (other_pk, other_sk) = keypair();
        let data = serde_json::to_vec(&sample("1.2.0")).unwrap();
        let sig = sign(&sk, &data);
        assert!(verify_signature(&pk, &data, &sig).is_ok(), "good");
        let bare = pk.lines().nth(1).unwrap();
        assert!(verify_signature(bare, &data, &sig).is_ok(), "bare base64 key line");
        let mut tampered = data.clone();
        tampered[10] ^= 1;
        assert!(verify_signature(&pk, &tampered, &sig).is_err(), "tampered data");
        assert!(verify_signature(&other_pk, &data, &sig).is_err(), "wrong key");
        assert!(verify_signature(&pk, &data, &sign(&other_sk, &data)).is_err(), "signed by another key");
        let mut bad_sig = sig.clone().into_bytes();
        let line2 = sig.find('\n').unwrap() + 5;
        bad_sig[line2] = if bad_sig[line2] == b'A' { b'B' } else { b'A' };
        assert!(verify_signature(&pk, &data, &String::from_utf8(bad_sig).unwrap()).is_err(), "corrupt signature");
        assert!(verify_signature(&pk, &data, "garbage").is_err());
        // The trusted comment is covered too.
        let forged = sig.replace("os-update test", "os-update tesT");
        assert!(verify_signature(&pk, &data, &forged).is_err(), "edited trusted comment");
    }
}
