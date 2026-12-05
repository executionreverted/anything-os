//! os-update: signed OS updates from GitHub Releases, and safe system package upgrades.
//!
//!   os-update status [--json]            what runs, what is offered, history (no network)
//!   os-update check [--json]             ask GitHub (ETag-cached), verify the signed manifest
//!   os-update auto-check                 the daily timer: check, download, notify (if enabled)
//!   os-update download                   fetch the offered bundle (resumable), verify it
//!   os-update apply [--now|--on-restart] [--notify]
//!                                        install (default: the user's preference); --notify: say how it
//!                                        went in a notification (the Queue's "Update now" runs detached)
//!   os-update rollback                   back to the previous version
//!   os-update session-check              at session start: confirm or roll back an unconfirmed version
//!   os-update --prefix DIR boot          the boot step on a fake root (dry runs)
//!   os-update set key=value...           channel=stable|beta auto_check=1|0 install=now|restart
//!   os-update system check [--json]      pending packages, Arch news since the last upgrade
//!   os-update system apply               full pacman upgrade after confirmation (in a terminal)
//!   os-update pack ...                   build a release bundle + manifest (CI)
//!   os-update verify DIR --key FILE      verify a release directory against a public key (CI)
//!   os-update root VERB ...              privileged half, only through pkexec os-update-root
//!
//! `--prefix DIR` runs against a fake root (dry runs and tests: nothing is restarted, no pkexec);
//! `--health-cmd CMD` (only with --prefix) replaces the session health check.
#[path = "../../prefix.rs"]
mod prefix;
mod bundle;
mod client;
mod config;
mod github;
mod manifest;
mod queue;
mod session;
mod store;
mod system;
mod util;
mod version;

use client::Ctx;
use config::{Prefs, When};
use manifest::Channel;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use store::Layout;
use util::Res;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let prefix = take_opt(&mut args, "--prefix");
    let health_cmd = take_opt(&mut args, "--health-cmd");
    let result = if args.first().map(String::as_str) == Some("root") {
        if prefix.is_some() || health_cmd.is_some() {
            Err("root verbs take no --prefix/--health-cmd".to_string())
        } else {
            root(&args[1..])
        }
    } else if health_cmd.is_some() && prefix.is_none() {
        Err("--health-cmd needs --prefix (dry runs only)".to_string())
    } else {
        let layout = prefix.as_deref().map(|p| Layout::at(Path::new(p))).unwrap_or_else(Layout::system);
        let ctx = Ctx { dry: !layout.is_system(), layout, probe_cmd: health_cmd };
        user(&ctx, &args)
    };
    match result {
        Ok(out) if out.is_empty() => {}
        Ok(out) => println!("{out}"),
        Err(e) => {
            eprintln!("os-update: {e}");
            std::process::exit(1);
        }
    }
}

fn take_opt(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    if i + 1 >= args.len() {
        return None;
    }
    let v = args.remove(i + 1);
    args.remove(i);
    Some(v)
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap()
}

fn user(ctx: &Ctx, args: &[String]) -> Res<String> {
    let rest = &args[args.len().min(1)..];
    match args.first().map(String::as_str) {
        Some("status") | None => {
            let s = client::status(ctx);
            Ok(if has_flag(rest, "--json") { json(&s) } else { status_text(&s) })
        }
        Some("check") => {
            let o = client::check(ctx)?;
            Ok(if has_flag(rest, "--json") {
                json(&o)
            } else {
                match o {
                    Some(o) => format!("{} is available ({} channel, {} KiB)\n{}\n{}", o.version, o.channel, o.size / 1024, o.changes.summary().join("; "), o.changelog),
                    None => "up to date".into(),
                }
            })
        }
        Some("auto-check") => Ok(client::auto_check(ctx)?.unwrap_or_default()),
        Some("download") => client::download(ctx).map(|(o, _)| format!("{} downloaded and verified", o.version)),
        Some("apply") => {
            let when = if has_flag(rest, "--now") {
                When::Now
            } else if has_flag(rest, "--on-restart") {
                When::Restart
            } else {
                Prefs::load().install
            };
            let r = client::apply(ctx, when);
            if has_flag(rest, "--notify") && !ctx.dry {
                match &r {
                    Ok(out) => client::notify_fyi("Update installed", out.lines().last().unwrap_or("")),
                    Err(e) => client::notify("The update did not install", e),
                }
            }
            r
        }
        Some("rollback") => client::rollback(ctx),
        Some("session-check") => Ok(client::session_check(ctx)?.unwrap_or_default()),
        // A fake root has no boot service: dry runs call its step directly.
        Some("boot") if ctx.dry => store::lock(&ctx.layout).and_then(|_lock| store::boot(&ctx.layout)).map(|d| d.join("
")),
        Some("set") => {
            let mut p = Prefs::load();
            for kv in rest {
                p.set(kv)?;
            }
            p.save()?;
            Ok(String::new())
        }
        Some("system") => match rest.first().map(String::as_str) {
            Some("check") => {
                let r = system::report()?;
                if has_flag(rest, "--json") {
                    Ok(json(&r))
                } else {
                    system::print_report(&r);
                    Ok(String::new())
                }
            }
            Some("apply") => system_apply(),
            _ => Err("usage: os-update system check [--json] | apply".into()),
        },
        Some("pack") => pack(rest),
        Some("verify") => verify(rest),
        Some(other) => Err(format!("unknown command {other} (see the header of os-update's main.rs or `os-update status`)")),
    }
}

fn status_text(s: &serde_json::Value) -> String {
    let mut out = vec![format!("version {} (channel {})", s["version"].as_str().unwrap_or("?"), s["channel"].as_str().unwrap_or("?"))];
    if !s["key_installed"].as_bool().unwrap_or(false) {
        out.push("no update key in this image: updates are off".into());
    }
    if let Some(o) = s["offer"].as_object() {
        out.push(format!("available: {}{}", o["version"].as_str().unwrap_or("?"), if o["downloaded"].as_bool() == Some(true) { " (downloaded)" } else { "" }));
    }
    if let Some(p) = s["pending_boot"].as_str() {
        out.push(format!("installs at the next start: {p}"));
    }
    if let Some(p) = s["pending_health"].as_object() {
        out.push(format!("not yet confirmed healthy: {}", p["version"].as_str().unwrap_or("?")));
    }
    if let Some(e) = s["last_check"]["error"].as_str() {
        out.push(format!("last check failed: {e}"));
    }
    if let Some(o) = s["local_overrides"].as_array().filter(|a| !a.is_empty()) {
        out.push(format!("replaced by a developer deploy: {}", o.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", ")));
    }
    out.join("\n")
}

/// Interactive: shows news and packages, asks, then runs the root upgrade (pkexec asks for the password).
fn system_apply() -> Res<String> {
    let r = system::report()?;
    system::print_report(&r);
    if r.packages.is_empty() {
        return Ok(String::new());
    }
    let manual = r.news.iter().any(|n| n.manual);
    if manual {
        println!("\nSome news above asks for MANUAL INTERVENTION. Read it first. Type 'yes' to upgrade anyway:");
    } else {
        println!("\nUpgrade now? [y/N]");
    }
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).map_err(|e| e.to_string())?;
    let ok = if manual { line.trim() == "yes" } else { matches!(line.trim(), "y" | "Y" | "yes") };
    if !ok {
        return Ok("nothing changed".into());
    }
    let status = std::process::Command::new("pkexec").args([client::root_helper().as_str(), "system-upgrade"]).status().map_err(|e| format!("pkexec: {e}"))?;
    if status.success() {
        Ok("system upgraded".into())
    } else {
        Err("the upgrade did not finish (see above)".into())
    }
}

fn pack(args: &[String]) -> Res<String> {
    let mut a = args.to_vec();
    let version = take_opt(&mut a, "--version").ok_or("--version")?;
    let channel = Channel::parse(&take_opt(&mut a, "--channel").unwrap_or_else(|| "stable".into())).ok_or("--channel stable|beta")?;
    let min = take_opt(&mut a, "--min-compatible").unwrap_or_else(|| "0.0.0".into());
    let changelog = match take_opt(&mut a, "--changelog") {
        Some(f) => std::fs::read_to_string(&f).map_err(|e| format!("{f}: {e}"))?,
        None => String::new(),
    };
    let released = take_opt(&mut a, "--released").ok_or("--released (RFC 3339 time)")?;
    let out = PathBuf::from(take_opt(&mut a, "--out").ok_or("--out")?);
    let rootfs = take_opt(&mut a, "--rootfs").map(PathBuf::from);
    let bins: Vec<PathBuf> = a.iter().map(PathBuf::from).collect();
    let meta = bundle::Meta { version: &version, channel, min_compatible: &min, released: &released, changelog: changelog.trim() };
    let (m, skipped) = bundle::pack(&bins, rootfs.as_deref(), &meta, &out)?;
    for s in &skipped {
        eprintln!("not shipped by updates (image only): {s}");
    }
    Ok(format!("{}: {} files, bundle {} ({} bytes)", m.version, m.files.len(), m.bundle.name, m.bundle.size))
}

fn verify(args: &[String]) -> Res<String> {
    let mut a = args.to_vec();
    let key = take_opt(&mut a, "--key").ok_or("--key FILE")?;
    let dir = PathBuf::from(a.first().ok_or("verify DIR --key FILE")?);
    let pubkey = std::fs::read_to_string(&key).map_err(|e| format!("{key}: {e}"))?;
    let raw = util::read_capped(&dir.join("manifest.json"), manifest::MAX_MANIFEST)?;
    let sig = std::fs::read_to_string(dir.join("manifest.json.minisig")).map_err(|e| e.to_string())?;
    manifest::verify_signature(&pubkey, &raw, &sig)?;
    let m = manifest::Manifest::parse(&raw)?;
    bundle::check_bundle(&dir.join(&m.bundle.name), &m)?;
    let x = std::env::temp_dir().join(format!("os-update-verify-{}", std::process::id()));
    let r = bundle::unpack(&dir.join(&m.bundle.name), &m, &x);
    let _ = std::fs::remove_dir_all(&x);
    r?;
    Ok(format!("{} verifies: signature, bundle and {} files", m.version, m.files.len()))
}

/// The privileged half. Reached only through /usr/lib/os/bin/os-update-root (pkexec, polkit action
/// org.os.update); takes no paths except the release directory to verify and copy from.
fn root(args: &[String]) -> Res<String> {
    if util::euid() != Some(0) {
        return Err("root verbs run as root (through pkexec os-update-root)".into());
    }
    let l = Layout::system();
    let _one_at_a_time = store::lock(&l)?;
    let arg = |i: usize| args.get(i).map(String::as_str).ok_or_else(|| "missing argument".to_string());
    match args.first().map(String::as_str) {
        Some("install") => {
            let m = store::stage(&l, Path::new(arg(1)?))?;
            let a = store::apply(&l, &m.version)?;
            if a.changed.iter().any(|p| p.starts_with("rootfs/etc/systemd/system/")) {
                let _ = std::process::Command::new("systemctl").arg("daemon-reload").status();
            }
            Ok(json(&a))
        }
        Some("stage") => store::stage_for_boot(&l, Path::new(arg(1)?)).map(|m| m.version),
        Some("rollback") => {
            let reason: String = args.get(1).map(String::as_str).unwrap_or("asked").chars().filter(|c| !c.is_control()).take(200).collect();
            store::rollback(&l, &reason).map(|r| json(&r))
        }
        Some("confirm") => store::confirm(&l, arg(1)?).map(|_| String::new()),
        Some("boot") => store::boot(&l).map(|d| d.join("\n")),
        Some("system-upgrade") => system::upgrade_as_root().map(|_| String::new()),
        _ => Err("root verbs: install DIR | stage DIR | rollback [REASON] | confirm VERSION | boot | system-upgrade".into()),
    }
}
