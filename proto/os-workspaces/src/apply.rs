//! Layer 1 (docs/workspaces.md section 5.5): allowlisted launches through Hyprland `exec_cmd`, the
//! `spawn` exec step, override expiry (5.6) and Undo.

use serde_json::json;
use std::os::unix::process::CommandExt;

use crate::ctl;
use crate::defs::{self, Def, Loaded, Relaunch};
use crate::dsp;
use crate::hypr::Hypr;
use crate::paths::{self, Paths};
use crate::state::{self, Consent};
use crate::util::{self, Time};

/// Path of this binary as used inside dispatches (validated by `dsp::exe_ok`).
pub fn self_exe() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(String::from))
        .filter(|p| dsp::exe_ok(p))
        .unwrap_or_else(|| paths::INSTALLED_EXE.to_string())
}

fn relaunch_ok(policy: Relaunch, last: Option<&String>, today: &str) -> bool {
    match policy {
        Relaunch::Missing => true,
        Relaunch::OncePerDay => last.map(|d| d != today).unwrap_or(true),
        Relaunch::Never => last.is_none(),
    }
}

/// Clears an override at the first entry on a later local date at least 6 h after it was set, or at
/// the first entry in a new Hyprland instance (new login).
pub fn expire_override(st: &mut state::WsState, now: &Time, instance: &str) -> bool {
    let Some(set) = st.user_override.set_at.as_deref().and_then(util::parse_time) else { return false };
    let new_login = st.user_override.instance.as_deref().map(|i| i != instance).unwrap_or(false);
    let later_day = util::day(now) > util::day(&set) && now.timestamp() - set.timestamp() >= 6 * 3600;
    if new_login || later_day {
        st.user_override = Default::default();
        return true;
    }
    false
}

pub struct ApplyResult {
    pub entry: u64,
    pub apps: Vec<String>,
    pub tabs: usize,
    pub skipped_override: bool,
}

/// Entry bookkeeping plus launches. `launch = false` only records the entry (`apply --no-launch`).
pub fn apply(paths: &Paths, hypr: &Hypr, loaded: &Loaded, def: &Def, consent: &Consent, launch: bool) -> Result<ApplyResult, String> {
    let now = util::now();
    let today = util::day(&now);
    let clients = hypr.clients()?;
    let on_ws: Vec<_> = clients.iter().filter(|c| c.ws == def.index).collect();
    let exe = self_exe();
    let mut res = ApplyResult { entry: 0, apps: Vec::new(), tabs: 0, skipped_override: false };
    let mut st = state::update(paths, &def.name, |st| {
        st.entry_seq += 1;
        st.last_entered = Some(util::fmt_time(&now));
        if expire_override(st, &now, &hypr.sig) {
            util::log(paths, &format!("override expired ws={}", def.name));
        }
        st.clone()
    });
    res.entry = st.entry_seq;
    if consent.enabled != "on" || !launch {
        return Ok(res);
    }
    if st.override_active() {
        res.skipped_override = true;
        util::log(paths, &format!("launch skipped ws={} reason=override", def.name));
        return Ok(res);
    }
    let mut other_windows = !on_ws.is_empty();
    // Only an app workspace opens its [[apps]]; a tile board keeps them for when its type changes back.
    let apps = if def.launches_apps() { def.eff_apps() } else { Vec::new() };
    for a in apps {
        let Some(spec) = loaded.allow.resolve(&a.app) else {
            util::log(paths, &format!("launch skipped ws={} app={} reason=not_allowlisted", def.name, a.app));
            continue;
        };
        if on_ws.iter().any(|c| c.class == spec.class) {
            continue;
        }
        if !relaunch_ok(a.relaunch, st.launched.get(&a.app), &today) {
            continue;
        }
        let d = dsp::exec_spawn(&exe, &def.name, &a.app, def.index, other_windows)?;
        match hypr.dispatch(&d) {
            Ok(()) => {
                util::log(paths, &format!("launch ws={} app={} entry={}", def.name, a.app, res.entry));
                st.launched.insert(a.app.clone(), today.clone());
                res.apps.push(a.app.clone());
                other_windows = true;
            }
            Err(e) => util::log(paths, &format!("launch failed ws={} app={} ({e})", def.name, a.app)),
        }
    }
    let browser_class = loaded.allow.apps.get("browser").map(|s| s.class.clone()).unwrap_or_default();
    if consent.browser != "off"
        && !def.eff.urls.is_empty()
        && def.eff.profile == "default"
        && !on_ws.iter().any(|c| c.class == browser_class)
        && relaunch_ok(def.browser_relaunch, st.launched.get("browser"), &today)
    {
        // The Lua hook moves the first browser window opened before the deadline to this workspace
        // (a running Firefox opens the new window from its existing process, so pid rules miss it).
        let until = util::epoch_secs(&now) + 20;
        let _ = util::write_atomic(&paths.expect_browser(), format!("ws={} until={}\n", def.index, until).as_bytes());
        let d = dsp::exec_spawn(&exe, &def.name, "browser", def.index, other_windows)?;
        match hypr.dispatch(&d) {
            Ok(()) => {
                util::log(paths, &format!("launch ws={} app=browser tabs={} entry={}", def.name, def.eff.urls.len(), res.entry));
                st.launched.insert("browser".into(), today.clone());
                res.tabs = def.eff.urls.len();
            }
            Err(e) => util::log(paths, &format!("launch failed ws={} app=browser ({e})", def.name)),
        }
    }
    if !res.apps.is_empty() || res.tabs > 0 {
        let launched = st.launched.clone();
        state::update(paths, &def.name, |s| s.launched.extend(launched));
        ctl::send(
            paths,
            json!({ "op": "notice", "kind": "prepared", "ws": def.name, "entry": res.entry,
                    "apps": res.apps.len(), "tabs": res.tabs }),
        );
    }
    Ok(res)
}

/// `os-ws spawn WS APP`: resolve argv from the allowlist and the confirmed definition, then execv
/// (same pid, so Hyprland's exec rule places the window). Returns only on error.
pub fn spawn(paths: &Paths, ws: &str, app: &str) -> i32 {
    let loaded = defs::load_all(paths);
    let Some(def) = loaded.by_name(ws) else {
        eprintln!("os-ws spawn: unknown workspace");
        return 1;
    };
    let mut argv: Vec<String>;
    if app == "browser" {
        let Some(spec) = loaded.allow.apps.get("browser") else {
            eprintln!("os-ws spawn: no browser in the allowlist");
            return 1;
        };
        let urls: Vec<String> = def.eff.urls.iter().filter(|u| crate::urlcheck::validate(u).is_ok()).cloned().collect();
        if urls.is_empty() {
            eprintln!("os-ws spawn: no confirmed URLs");
            return 1;
        }
        argv = spec.argv.clone();
        argv.extend(urls);
    } else {
        if !def.eff.apps.iter().any(|a| a == app) {
            eprintln!("os-ws spawn: app is not in the confirmed definition of this workspace");
            return 1;
        }
        let Some(spec) = loaded.allow.resolve(app) else {
            eprintln!("os-ws spawn: app is not allowlisted");
            return 1;
        };
        argv = spec.argv;
    }
    util::log(paths, &format!("spawn ws={ws} app={app}"));
    let err = std::process::Command::new(&argv[0]).args(&argv[1..]).env("OS_WS_SPAWN", ws).exec();
    eprintln!("os-ws spawn: exec failed: {err}");
    1
}

/// `os-ws undo NAME --entry N`: close the windows launched by that entry (a user click in the shell).
pub fn undo(paths: &Paths, hypr: &Hypr, name: &str, entry: u64) -> Result<usize, String> {
    let now_ms = util::epoch_secs(&util::now()) * 1000;
    let present: Vec<String> = hypr.clients()?.into_iter().map(|c| c.address).collect();
    let targets: Vec<String> = state::update(paths, name, |st| {
        let t: Vec<String> = st.windows.iter().filter(|w| w.entry == entry).map(|w| w.address.clone()).collect();
        st.windows.retain(|w| w.entry != entry);
        st.expected_closes.retain(|e| e.until_ms > now_ms);
        for a in &t {
            st.expected_closes.push(state::Expect { address: a.clone(), until_ms: now_ms + 5000 });
        }
        t
    });
    let mut n = 0;
    for a in targets.iter().filter(|a| present.contains(a)) {
        hypr.dispatch(&dsp::close(a)?)?;
        n += 1;
    }
    util::log(paths, &format!("undo ws={name} entry={entry} closed={n}"));
    Ok(n)
}
