//! `os-bay run`: the command line that starts a command in a bay (scope, then sandbox, then the command).
use crate::bay::Bay;
use crate::sandbox::{self, Home, Net, Policy};
use crate::scope;
use std::path::{Path, PathBuf};

pub struct Launch {
    pub argv: Vec<String>,
    /// Notes for the user (what isolation is missing and why).
    pub notes: Vec<String>,
}

/// The full argv for `cmd` in bay `b`. `sandbox` false skips bwrap (the scope stays).
pub fn argv(b: &Bay, cmd: &[String], sandbox: bool) -> Launch {
    let mut notes = Vec::new();
    let home = crate::paths::home();
    let bays = crate::paths::bays_dir();
    let inner: Vec<String> = match (sandbox, sandbox::bwrap()) {
        (true, Some(bw)) => {
            let home_mode = if sandbox::supports_overlay(&bw) { Home::Overlay } else { Home::ReadOnly };
            let origin = PathBuf::from(&b.meta.origin);
            let p = Policy { name: &b.meta.name, home: &home, tree: &b.paths.tree, origin: &origin, bays: &bays, home_mode, net: Net::Open };
            let mut v = vec![bw.to_string_lossy().into_owned()];
            v.extend(sandbox::bwrap_args(&p, &sandbox::path_kind, cmd));
            v
        }
        (true, None) => {
            notes.push("bubblewrap (bwrap) is not installed: the command runs without the sandbox, in the bay's scope only".into());
            in_tree(&b.paths.tree, &b.meta.name, cmd)
        }
        (false, _) => in_tree(&b.paths.tree, &b.meta.name, cmd),
    };
    if !scope::have_user_manager() {
        notes.push("no systemd user manager: the command runs outside a scope (no limits, discard cannot stop it)".into());
        return Launch { argv: inner, notes };
    }
    let base = scope::scope_unit(&b.meta.name, None);
    let unit = if scope::unit_active(&format!("{base}.scope")) { scope::scope_unit(&b.meta.name, Some(crate::meta::now() % 100_000)) } else { base };
    let mut argv = vec!["systemd-run".to_string()];
    argv.extend(scope::run_args(&b.meta.name, &unit, scope::memory_high(), &inner));
    Launch { argv, notes }
}

/// Without bwrap: `env OS_BAY=<name>` in the tree (the cwd is set by the caller).
fn in_tree(_tree: &Path, name: &str, cmd: &[String]) -> Vec<String> {
    let mut v = vec!["env".to_string(), format!("OS_BAY={name}")];
    v.extend(cmd.iter().cloned());
    v
}
