//! The user-side flows: check, download, apply (through the privileged helper), health, rollback,
//! status. The session never writes outside its cache; everything under / goes through `Priv`.
use crate::bundle;
use crate::config::{Prefs, Source, When};
use crate::github::{self, Client, ReleaseAsset};
use crate::manifest::{check_offer, target, verify_signature, Manifest, Target, MAX_MANIFEST, MAX_SIG};
use crate::session::{self, Effects, Probe};
use crate::store::{self, Applied, Layout, RolledBack, State};
use crate::util::{cache_dir, now, read_capped, sha256_file, write_atomic, Res};
use crate::version::Version;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn root_helper() -> String {
    crate::prefix::helper("os-update-root")
}

pub struct Ctx {
    pub layout: Layout,
    /// Fake root: nothing is restarted, health comes from `probe_cmd`.
    pub dry: bool,
    pub probe_cmd: Option<String>,
}

impl Ctx {
    fn probe(&self, e: &Effects) -> Probe {
        match &self.probe_cmd {
            Some(c) => Probe::Command(c.clone()),
            None => Probe::Session { shell: true, hypr: e.hypr || session::in_hyprland() },
        }
    }

    fn pubkey(&self) -> Res<String> {
        fs::read_to_string(self.layout.pubkey()).map_err(|_| "this image has no update key (/etc/os/update.pub): updates are off".to_string())
    }
}

/// What the last check found; the UI and the agent read it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub version: String,
    pub channel: String,
    pub changelog: String,
    pub released: String,
    pub size: u64,
    pub url: String,
    /// What installing it restarts or changes.
    pub changes: Effects,
    pub manifest: ReleaseAsset,
    pub signature: ReleaseAsset,
    pub bundle: ReleaseAsset,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LastCheck {
    pub at: u64,
    pub error: Option<String>,
}

fn offer_path() -> PathBuf {
    cache_dir().join("offer.json")
}

fn last_check_path() -> PathBuf {
    cache_dir().join("last-check.json")
}

pub fn load_offer() -> Option<Offer> {
    serde_json::from_slice(&fs::read(offer_path()).ok()?).ok()
}

pub fn last_check() -> Option<LastCheck> {
    serde_json::from_slice(&fs::read(last_check_path()).ok()?).ok()
}

fn release_dir(version: &str) -> PathBuf {
    cache_dir().join(version)
}

/// Bundle paths whose content differs from what is installed now (the live files, so a developer
/// deploy or the image's own files compare correctly).
pub fn changes_against_live(l: &Layout, m: &Manifest) -> Vec<String> {
    m.files
        .iter()
        .filter(|f| {
            let live = match target(&f.path) {
                Some(Target::Bin(n)) => l.bin_link(n),
                Some(Target::Rootfs(r)) => l.path(r),
                None => return true,
            };
            sha256_file(&live).map(|(h, _)| h != f.sha256).unwrap_or(true)
        })
        .map(|f| f.path.clone())
        .collect()
}

/// Reads and verifies the manifest stored in a release dir (the cache is the user's: re-verify).
fn verified_manifest(ctx: &Ctx, dir: &Path) -> Res<Manifest> {
    let raw = read_capped(&dir.join("manifest.json"), MAX_MANIFEST)?;
    let sig = String::from_utf8(read_capped(&dir.join("manifest.json.minisig"), MAX_SIG)?).map_err(|_| "signature is not text")?;
    verify_signature(&ctx.pubkey()?, &raw, &sig)?;
    Manifest::parse(&raw)
}

fn record_check(error: Option<String>) {
    let _ = write_atomic(&last_check_path(), &serde_json::to_vec(&LastCheck { at: now(), error }).unwrap(), 0o644);
}

/// Asks GitHub for the newest release on the user's channel and verifies its signed manifest.
/// Ok(None): up to date.
pub fn check(ctx: &Ctx) -> Res<Option<Offer>> {
    let r = check_inner(ctx);
    record_check(r.as_ref().err().cloned());
    r
}

fn check_inner(ctx: &Ctx) -> Res<Option<Offer>> {
    let l = &ctx.layout;
    let pubkey = ctx.pubkey()?;
    let src = Source::load(l)?;
    let prefs = Prefs::load();
    let st = State::load(l)?;
    let client = Client::new(&src.api, github::token(!ctx.dry))?;
    let releases = client.releases(&src.repo)?;
    let installed = st.installed(l);
    let Some(rel) = github::pick(&releases, prefs.channel) else {
        let _ = fs::remove_file(offer_path());
        return Ok(None);
    };
    let tag = rel.version().expect("picked releases have versions");
    if tag <= installed || st.bad.contains(&tag.to_string()) {
        let _ = fs::remove_file(offer_path());
        return Ok(None);
    }
    let asset = |name: &str| rel.asset(name).cloned().ok_or_else(|| format!("release {} has no {name}", rel.tag_name));
    let (ma, sa) = (asset("manifest.json")?, asset("manifest.json.minisig")?);
    let raw = client.fetch(&ma, MAX_MANIFEST)?;
    let sig = client.fetch(&sa, MAX_SIG)?;
    verify_signature(&pubkey, &raw, &String::from_utf8_lossy(&sig))?;
    let m = Manifest::parse(&raw)?;
    check_offer(&m, Some(&tag), &installed, prefs.channel)?;
    let ba = asset(&m.bundle.name)?;
    if ba.size != m.bundle.size {
        return Err(format!("{} on GitHub is {} bytes, the signed manifest says {}", ba.name, ba.size, m.bundle.size));
    }
    let dir = release_dir(&m.version);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    write_atomic(&dir.join("manifest.json"), &raw, 0o644)?;
    write_atomic(&dir.join("manifest.json.minisig"), &sig, 0o644)?;
    let offer = Offer {
        version: m.version.clone(),
        channel: m.channel.name().into(),
        changelog: m.changelog.clone(),
        released: m.released.clone(),
        size: m.bundle.size,
        url: rel.html_url.clone(),
        changes: Effects::of(&changes_against_live(l, &m)),
        manifest: ma,
        signature: sa,
        bundle: ba,
    };
    write_atomic(&offer_path(), &serde_json::to_vec_pretty(&offer).unwrap(), 0o644)?;
    // Older downloads are of no use any more.
    if let Ok(rd) = fs::read_dir(cache_dir()) {
        for e in rd.filter_map(Result::ok) {
            let n = e.file_name().to_string_lossy().into_owned();
            if Version::parse(&n).is_some() && n != m.version && e.path().is_dir() {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
    Ok(Some(offer))
}

/// Downloads the offered bundle (resuming a partial one) and checks it against the signed manifest.
pub fn download(ctx: &Ctx) -> Res<(Offer, PathBuf)> {
    let offer = match load_offer() {
        Some(o) => o,
        None => check(ctx)?.ok_or("already up to date")?,
    };
    let dir = release_dir(&offer.version);
    let m = verified_manifest(ctx, &dir)?;
    let file = dir.join(&m.bundle.name);
    if bundle::check_bundle(&file, &m).is_ok() {
        return Ok((offer, dir));
    }
    let src = Source::load(&ctx.layout)?;
    let client = Client::new(&src.api, github::token(!ctx.dry))?;
    let part = dir.join(format!("{}.part", m.bundle.name));
    client.download(&offer.bundle, m.bundle.size, &part)?;
    if let Err(e) = bundle::check_bundle(&part, &m) {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    fs::rename(&part, &file).map_err(|e| e.to_string())?;
    Ok((offer, dir))
}

/// Calls into root: in-process for a fake root (dry runs) or when already root, else pkexec on the
/// helper (polkit lets the active local session through without a prompt, for these verbs only).
pub enum Priv {
    Direct(Layout),
    Pkexec,
}

impl Priv {
    pub fn for_ctx(ctx: &Ctx) -> Priv {
        if !ctx.layout.is_system() || crate::util::euid() == Some(0) {
            Priv::Direct(ctx.layout.clone())
        } else {
            Priv::Pkexec
        }
    }

    fn pkexec(args: &[&str]) -> Res<String> {
        let out = Command::new("pkexec").arg(root_helper()).args(args).stdin(Stdio::null()).output().map_err(|e| format!("pkexec: {e}"))?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        match out.status.code() {
            Some(126) | Some(127) => Err("not authorized to update the system".into()),
            _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        }
    }

    pub fn install(&self, dir: &Path) -> Res<Applied> {
        match self {
            Priv::Direct(l) => {
                let _lock = store::lock(l)?;
                let m = store::stage(l, dir)?;
                store::apply(l, &m.version)
            }
            Priv::Pkexec => serde_json::from_str(&Self::pkexec(&["install", &dir.to_string_lossy()])?).map_err(|e| e.to_string()),
        }
    }

    pub fn stage_for_boot(&self, dir: &Path) -> Res<()> {
        match self {
            Priv::Direct(l) => store::lock(l).and_then(|_lock| store::stage_for_boot(l, dir)).map(|_| ()),
            Priv::Pkexec => Self::pkexec(&["stage", &dir.to_string_lossy()]).map(|_| ()),
        }
    }

    pub fn rollback(&self, reason: &str) -> Res<RolledBack> {
        match self {
            Priv::Direct(l) => store::lock(l).and_then(|_lock| store::rollback(l, reason)),
            Priv::Pkexec => serde_json::from_str(&Self::pkexec(&["rollback", reason])?).map_err(|e| e.to_string()),
        }
    }

    pub fn confirm(&self, v: &str) -> Res<()> {
        match self {
            Priv::Direct(l) => store::lock(l).and_then(|_lock| store::confirm(l, v)),
            Priv::Pkexec => Self::pkexec(&["confirm", v]).map(|_| ()),
        }
    }
}

/// Downloads if needed, validates the Hyprland config the release would produce, then installs now
/// (restart what changed, health check, automatic rollback) or stages it for the next start.
pub fn apply(ctx: &Ctx, when: When) -> Res<String> {
    let (offer, dir) = download(ctx)?;
    let m = verified_manifest(ctx, &dir)?;
    let changed = changes_against_live(&ctx.layout, &m);
    let effects = Effects::of(&changed);
    let mut notes = Vec::new();
    if effects.hypr {
        let x = dir.join("x");
        let _ = fs::remove_dir_all(&x);
        bundle::unpack(&dir.join(&m.bundle.name), &m, &x)?;
        let r = session::verify_hypr(&ctx.layout.prefix, &x, &dir);
        let _ = fs::remove_dir_all(&x);
        if let Some(n) = r? {
            notes.push(n);
        }
    }
    let p = Priv::for_ctx(ctx);
    if when == When::Restart {
        p.stage_for_boot(&dir)?;
        let _ = fs::remove_file(offer_path());
        if !ctx.dry {
            crate::queue::post(crate::queue::CLEAR_LINE);
        }
        notes.push(format!("{} installs at the next start", offer.version));
        return Ok(notes.join("\n"));
    }
    let applied = p.install(&dir)?;
    let _ = fs::remove_file(offer_path());
    let _ = fs::remove_dir_all(&dir);
    if !ctx.dry {
        crate::queue::post(crate::queue::CLEAR_LINE);
    }
    notes.extend(after_apply(ctx, &p, &applied)?);
    Ok(notes.join("\n"))
}

/// Restarts what changed and checks the session; an unhealthy one is rolled back right away.
fn after_apply(ctx: &Ctx, p: &Priv, a: &Applied) -> Res<Vec<String>> {
    let e = Effects::of(&a.changed);
    let mut notes = session::restart(&e, ctx.dry);
    notes.extend(e.summary());
    match session::health(&ctx.probe(&e)) {
        Ok(()) => {
            p.confirm(&a.version)?;
            notes.push(format!("{} installed and healthy", a.version));
            Ok(notes)
        }
        Err(why) => {
            let rb = p.rollback(&why)?;
            session::restart(&Effects::of(&rb.changed), ctx.dry);
            Err(format!("{} was not healthy ({why}); rolled back to {}", a.version, rb.to.as_deref().unwrap_or("the image's version")))
        }
    }
}

/// Run from the session start: a version applied (now or at boot) and not yet confirmed is checked
/// once the session settled; healthy → kept, else rolled back.
pub fn session_check(ctx: &Ctx) -> Res<Option<String>> {
    let st = State::load(&ctx.layout)?;
    let Some(p) = st.pending_health else { return Ok(None) };
    if !ctx.dry {
        std::thread::sleep(std::time::Duration::from_secs(20));
    }
    let probe = ctx.probe(&Effects { hypr: true, ..Default::default() });
    let pr = Priv::for_ctx(ctx);
    match session::health(&probe) {
        Ok(()) => {
            pr.confirm(&p.version)?;
            Ok(Some(format!("{} is healthy", p.version)))
        }
        Err(why) => {
            let rb = pr.rollback(&why)?;
            session::restart(&Effects::of(&rb.changed), ctx.dry);
            let back = rb.to.as_deref().unwrap_or("the image's version").to_string();
            if !ctx.dry {
                notify(&format!("Update {} was rolled back", p.version), &format!("The session was not healthy ({why}). Back on {back}."));
            }
            Ok(Some(format!("{} was not healthy ({why}); rolled back to {back}", p.version)))
        }
    }
}

pub fn rollback(ctx: &Ctx) -> Res<String> {
    let rb = Priv::for_ctx(ctx).rollback("asked by the user")?;
    let done = session::restart(&Effects::of(&rb.changed), ctx.dry);
    Ok(format!("rolled back {} -> {}{}", rb.from, rb.to.as_deref().unwrap_or("the image's version"), if done.is_empty() { String::new() } else { format!(" ({})", done.join(", ")) }))
}

/// Everything the UI and the agent show (read-only, no network).
pub fn status(ctx: &Ctx) -> serde_json::Value {
    let l = &ctx.layout;
    let st = State::load(l).unwrap_or_default();
    let prefs = Prefs::load();
    let offer = load_offer().filter(|o| Version::parse(&o.version).is_some_and(|v| v > st.installed(l)));
    let ready = offer.as_ref().is_some_and(|o| release_dir(&o.version).join(&o.bundle.name).exists());
    serde_json::json!({
        "version": st.installed(l).to_string(),
        "release": st.current,
        "channel": prefs.channel.name(),
        "auto_check": prefs.auto_check,
        "install": match prefs.install { When::Now => "now", When::Restart => "restart" },
        "key_installed": l.pubkey().exists(),
        "offer": offer.map(|o| serde_json::json!({
            "version": o.version, "channel": o.channel, "changelog": o.changelog, "released": o.released,
            "size": o.size, "changes": o.changes, "downloaded": ready,
        })),
        "last_check": last_check(),
        "pending_health": st.pending_health,
        "pending_boot": st.pending_boot,
        "can_rollback": st.current.is_some() && !st.previous.is_empty(),
        "previous": st.previous.iter().map(|p| p.clone().unwrap_or_else(|| "image".into())).collect::<Vec<_>>(),
        "local_overrides": store::local_overrides(l, &st),
        "history": st.log.iter().rev().take(12).collect::<Vec<_>>(),
    })
}

/// A desktop notification (the shell shows it on the Island); "Open" opens Settings › Updates.
/// Detached, so the check that raised it can exit.
pub fn notify(title: &str, body: &str) {
    notify_with(title, body, "open");
}

/// The same, with "Open" as the click only (the notification's default action), so it is an FYI line in
/// the shell's Queue: a notification with an action key of its own is a DECIDE ticket there, and a
/// ready release already has one (queue.rs) that offers "Update now" and "Later".
pub fn notify_fyi(title: &str, body: &str) {
    notify_with(title, body, "default");
}

fn notify_with(title: &str, body: &str, key: &str) {
    let script = r#"a=$(notify-send -a Updates -i system-software-update -A "$3=Open" -w "$1" "$2" 2>/dev/null); [ "$a" = "$3" ] && exec os-settings updates"#;
    let _ = Command::new("setsid").args(["-f", "sh", "-c", script, "sh", title, body, key]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// The daily timer: check when the user wants automatic checks, notify once per new version (a
/// notification and a ticket in the shell's Queue), download it in the background so installing is quick.
pub fn auto_check(ctx: &Ctx) -> Res<Option<String>> {
    if !Prefs::load().auto_check {
        return Ok(None);
    }
    let Some(o) = check(ctx)? else { return Ok(None) };
    let seen = cache_dir().join("notified");
    if fs::read_to_string(&seen).ok().as_deref() != Some(o.version.as_str()) {
        download(ctx)?;
        if !ctx.dry {
            notify_fyi(&format!("Update {} is ready", o.version), o.changelog.lines().next().unwrap_or(""));
            crate::queue::post(&crate::queue::offer_line(&o.version, &o.changelog));
        }
        write_atomic(&seen, o.version.as_bytes(), 0o644)?;
        return Ok(Some(format!("{} downloaded, notified", o.version)));
    }
    Ok(Some(format!("{} available (already notified)", o.version)))
}
