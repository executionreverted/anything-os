//! CLI surface (docs/workspaces.md section 8). Exit codes: 0 ok, 1 error, 2 usage, 3 nothing to do,
//! 4 daemon not running.

use serde_json::{json, Value};

use crate::apply;
use crate::ctl;
use crate::defs::{self, Def, Loaded};
use crate::hypr::Hypr;
use crate::paths::Paths;
use crate::prompt;
use crate::state::{self, Settings};
use crate::sync;
use crate::util;

const USAGE: &str = "os-ws: intent workspaces (docs/workspaces.md)
usage: os-ws [--json] COMMAND
  daemon [--supervise]            event loop (supervise: restart loop bound to this Hyprland instance)
  list | show NAME | status       definitions, errors, confirmation, staleness, caps, budget
  sync [--no-reload]              write layout.txt/defs.json; reload Hyprland only when layout.txt changed
  enter ID [--force]              what the daemon does after the dwell (launches + compose request)
  apply NAME [--no-launch]        layer-1 launches for NAME
  spawn WS APP                    exec an allowlisted app (used inside Hyprland exec_cmd only)
  undo NAME --entry N             close the windows launched by entry N
  prompt compose NAME --reason R [--lang en|tr]   print the compose prompt (exit 3 if not needed)
  mark-composed NAME [--by-shell] [--stop R] [--background]
  refresh NAME | override NAME [--clear] [--tile ID]
  set NAME KEY VALUE | reset NAME  the user's plain settings (label.en label.tr hue icon logo type layout.mode
                                  tiles.policy tiles.show_global tiles.compose_hint); reset = defaults
                                  type: tiles (a tile board like Home) or apps (its apps open on entry, no tiles)
                                  icon: a Lucide name or dot; logo: an SVG file (sanitised), empty removes it
  order NAME... | move NAME left|right   the bar's order: numbers 1..n in this order (every workspace in
                                  the bar, once); windows follow, the user stays on their workspace
  propose NAME KEY VALUE | propose-new NAME [--index N] --brief TEXT [--mode M] [--hue H] [--icon I] [--logo SVG]
                                  [--spec JSON]  (label type agent open_apps columns default_slot apps urls
                                  hints local web policy compose_hint show_global refresh_ttl seed)
  settings [KEY [VALUE]]          non-consent keys; consent keys can only be lowered (via the shell)
  budget | log [-n N]
  test-ctl-sink SOCK [...]        test stand-in for the shell control socket
test overrides: OS_WS_STATE_DIR OS_WS_CONFIG_DIR OS_WS_DEFAULTS_DIR OS_WS_CTL OS_WS_NOW OS_WS_HOME
  OS_WS_MCP OS_WS_CONSENT OS_WS_CONFIRMED OS_WS_ARTIFACTS OS_WS_NO_RELOAD (or os-ws.env next to the binary)";

fn out(json_mode: bool, v: Value, text: impl FnOnce() -> String) {
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    } else {
        println!("{}", text());
    }
}

fn opt(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn hypr_or_err() -> Result<Hypr, i32> {
    Hypr::from_env().map_err(|e| {
        eprintln!("os-ws: {e}");
        1
    })
}

pub fn run(args: &[String], json_mode: bool) -> i32 {
    let paths = Paths::from_env();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("help");
    let rest = if args.is_empty() { &[][..] } else { &args[1..] };
    match cmd {
        "daemon" => crate::daemon::run(&paths, flag(rest, "--supervise")),
        "list" => list(&paths, json_mode),
        "show" => match rest.first() {
            Some(n) => show(&paths, n, json_mode),
            None => usage(),
        },
        "status" => status(&paths, json_mode),
        "sync" => {
            let h = Hypr::from_env().ok();
            match sync::sync(&paths, h.as_ref(), !flag(rest, "--no-reload"), None) {
                Ok((loaded, r)) => {
                    out(
                        json_mode,
                        json!({ "layout_changed": r.layout_changed, "reloaded": r.reloaded, "defs_changed": r.defs_changed,
                                "workspaces": loaded.defs.len(), "errors": loaded.errors }),
                        || {
                            let mut s = format!(
                                "{} workspace(s); layout.txt {}; defs.json {}",
                                loaded.defs.len(),
                                if r.layout_changed { if r.reloaded { "updated, Hyprland reloaded" } else { "updated (no reload)" } } else { "unchanged" },
                                if r.defs_changed { "updated" } else { "unchanged" }
                            );
                            for e in &loaded.errors {
                                s.push_str(&format!("\nerror: {e}"));
                            }
                            s
                        },
                    );
                    0
                }
                Err(e) => {
                    eprintln!("os-ws sync: {e}");
                    1
                }
            }
        }
        "enter" => enter(&paths, rest, json_mode),
        "apply" => {
            let Some(name) = rest.first() else { return usage() };
            let h = match hypr_or_err() {
                Ok(h) => h,
                Err(c) => return c,
            };
            let loaded = defs::load_all(&paths);
            let Some(def) = loaded.by_name(name).cloned() else {
                eprintln!("os-ws: unknown workspace {name}");
                return 1;
            };
            let consent = cli_consent(&paths);
            match apply::apply(&paths, &h, &loaded, &def, &consent, !flag(rest, "--no-launch")) {
                Ok(r) => {
                    out(json_mode, json!({ "entry": r.entry, "apps": r.apps, "tabs": r.tabs, "override": r.skipped_override }), || {
                        if r.skipped_override {
                            format!("entry {}: override active, nothing launched", r.entry)
                        } else if r.apps.is_empty() && r.tabs == 0 {
                            format!("entry {}: nothing to launch", r.entry)
                        } else {
                            format!("entry {}: launched {} app(s) [{}], {} tab(s)", r.entry, r.apps.len(), r.apps.join(", "), r.tabs)
                        }
                    });
                    if r.apps.is_empty() && r.tabs == 0 {
                        3
                    } else {
                        0
                    }
                }
                Err(e) => {
                    eprintln!("os-ws apply: {e}");
                    1
                }
            }
        }
        "spawn" => match rest {
            [ws, app] => apply::spawn(&paths, ws, app),
            _ => usage(),
        },
        "undo" => {
            let (Some(name), Some(entry)) = (rest.first(), opt(rest, "--entry").and_then(|e| e.parse::<u64>().ok())) else {
                return usage();
            };
            let h = match hypr_or_err() {
                Ok(h) => h,
                Err(c) => return c,
            };
            match apply::undo(&paths, &h, name, entry) {
                Ok(n) => {
                    out(json_mode, json!({ "closed": n }), || format!("closed {n} window(s)"));
                    if n == 0 {
                        3
                    } else {
                        0
                    }
                }
                Err(e) => {
                    eprintln!("os-ws undo: {e}");
                    1
                }
            }
        }
        "prompt" => {
            if rest.first().map(|s| s.as_str()) != Some("compose") || rest.len() < 2 {
                return usage();
            }
            prompt_compose(&paths, &rest[1], &opt(rest, "--reason").unwrap_or_else(|| "entry".into()), opt(rest, "--lang"))
        }
        "mark-composed" => {
            let Some(name) = rest.first() else { return usage() };
            let loaded = defs::load_all(&paths);
            if loaded.by_name(name).is_none() {
                eprintln!("os-ws: unknown workspace {name}");
                return 1;
            }
            let stop = opt(rest, "--stop");
            if let Some(s) = &stop {
                if !crate::dsp::token_ok(s) {
                    eprintln!("os-ws: invalid stop reason");
                    return 2;
                }
            }
            mark_composed(&paths, &loaded, name, stop.as_deref());
            0
        }
        "refresh" => {
            let Some(name) = rest.first() else { return usage() };
            if defs::load_all(&paths).by_name(name).is_none() {
                eprintln!("os-ws: unknown workspace {name}");
                return 1;
            }
            state::update(&paths, name, |st| st.refresh_requested = true);
            println!("{name} marked stale");
            0
        }
        "override" => {
            let Some(name) = rest.first() else { return usage() };
            if defs::load_all(&paths).by_name(name).is_none() {
                eprintln!("os-ws: unknown workspace {name}");
                return 1;
            }
            let clear = flag(rest, "--clear");
            // --tile ID: the user removed this ws-<name>-* tile; the composer must not re-add it.
            let tile = opt(rest, "--tile").filter(|t| t.starts_with(&format!("ws-{name}-")) && crate::dsp::token_ok(t));
            let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok();
            let now = util::fmt_time(&util::now());
            state::update(&paths, name, |st| {
                st.user_override = if clear {
                    Default::default()
                } else {
                    state::Override { set_at: Some(now), why: Some(if tile.is_some() { "tile_removed" } else { "user" }.into()), instance: sig }
                };
                if let Some(t) = tile {
                    if !st.user_removed_tiles.contains(&t) {
                        st.user_removed_tiles.push(t);
                    }
                    let n = st.user_removed_tiles.len();
                    if n > 32 {
                        st.user_removed_tiles.drain(..n - 32);
                    }
                }
            });
            println!("{name}: override {}", if clear { "cleared" } else { "set" });
            0
        }
        "set" => match rest {
            [name, key, value] => match crate::userset::set(&paths, name, key, value) {
                Ok(()) => {
                    // A new number: the windows on the old workspace go with it (Hyprland's ids are
                    // the numbers).
                    let old = if key == "index" { crate::userset::last_index(name) } else { None };
                    resync(&paths);
                    if let (Some(old), Ok(new)) = (old, value.trim().parse::<i64>()) {
                        move_windows(old, new);
                    }
                    println!("{name}: {key} = {value}");
                    0
                }
                Err(e) => {
                    eprintln!("os-ws set: {e}");
                    1
                }
            },
            _ => usage(),
        },
        "reset" => match rest {
            [name] => match crate::userset::reset(&paths, name) {
                Ok(true) => {
                    resync(&paths);
                    println!("{name}: back to the default settings");
                    0
                }
                Ok(false) => 3,
                Err(e) => {
                    eprintln!("os-ws reset: {e}");
                    1
                }
            },
            _ => usage(),
        },
        "order" if !rest.is_empty() => order(&paths, rest),
        "move" => match rest {
            [name, dir] if dir == "left" || dir == "right" => {
                let current: Vec<String> = crate::userset::bar_order(&paths).into_iter().map(|(n, _)| n).collect();
                if !current.contains(name) {
                    eprintln!("os-ws move: unknown workspace {name} (not in the bar)");
                    return 1;
                }
                match crate::userset::moved(&current, name, dir == "left") {
                    Some(want) => order(&paths, &want),
                    // Already at that end: nothing to do.
                    None => 3,
                }
            }
            _ => usage(),
        },
        "propose" => propose(&paths, rest),
        "propose-new" => propose_new(&paths, rest),
        "settings" => settings(&paths, rest, json_mode),
        "budget" => {
            let today = util::day(&util::now());
            let b = state::load_budget(&paths, &today);
            let s = Settings::load(&paths);
            out(json_mode, json!({ "day": b.day, "ws_prompts": b.ws_prompts, "ws_prompts_per_day": s.ws_prompts_per_day,
                                   "background_prompts": b.background_prompts, "background_prompts_per_day": s.background_prompts_per_day }), || {
                format!("{}: {}/{} compose prompts, {}/{} background", b.day, b.ws_prompts, s.ws_prompts_per_day, b.background_prompts, s.background_prompts_per_day)
            });
            0
        }
        "log" => {
            let n: usize = opt(rest, "-n").and_then(|x| x.parse().ok()).unwrap_or(40);
            let text = std::fs::read_to_string(paths.log()).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            for l in &lines[lines.len().saturating_sub(n)..] {
                println!("{l}");
            }
            0
        }
        "event" | "memory" => {
            eprintln!("os-ws {cmd}: phase 2, not implemented yet");
            2
        }
        "test-ctl-sink" => ctl::sink(rest),
        "help" | "-h" | "--help" => {
            println!("{USAGE}");
            0
        }
        _ => usage(),
    }
}

/// After `set`/`reset`: defs.json and layout.txt now (the daemon's watch does the same when it runs).
/// Moves every window on workspace `from` to `to` (silently, the focus stays).
fn move_windows(from: i64, to: i64) {
    let Ok(h) = Hypr::from_env() else { return };
    let Ok(clients) = h.clients() else { return };
    for c in clients.iter().filter(|c| c.ws == from) {
        match crate::dsp::move_to(&c.address, to) {
            Ok(d) => {
                if let Err(e) = h.dispatch(&d) {
                    eprintln!("os-ws: moving {}: {e}", c.address);
                }
            }
            Err(e) => eprintln!("os-ws: {e}"),
        }
    }
}

/// `os-ws order NAME...` (and `move NAME left|right`): the bar's workspaces numbered 1..n in this order.
/// The files first, then a sync (Hyprland reloads: the names, layouts and Super+N follow the numbers),
/// then the windows travel with their workspace, and the user stays on the workspace they were on,
/// under its new number.
fn order(paths: &Paths, want: &[String]) -> i32 {
    // One renumbering at a time (two quick drags): the second reads what the first wrote.
    let _lock = util::lock_file(&paths.state.join("order.lock"), false).ok().flatten();
    let active = Hypr::from_env().ok().and_then(|h| h.active_workspace());
    let changes = match crate::userset::order(paths, want) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("os-ws order: {e}");
            return 1;
        }
    };
    if changes.is_empty() {
        return 3;
    }
    resync(paths);
    let moves: Vec<(i64, i64)> = changes.iter().filter(|c| !c.shelved).map(|c| (c.from, c.to)).collect();
    renumber_windows(&moves, active);
    for c in &changes {
        println!("{}: {} -> {}", c.name, c.from, c.to);
    }
    0
}

/// Moves the windows of renumbered workspaces (`moves`: from, to) through spare ids, then focuses the
/// new number of the workspace the user was on (`active`).
fn renumber_windows(moves: &[(i64, i64)], active: Option<i64>) {
    let Ok(h) = Hypr::from_env() else { return };
    let clients: Vec<(String, i64)> = h.clients().map(|c| c.into_iter().map(|c| (c.address, c.ws)).collect()).unwrap_or_default();
    for (addr, to) in crate::userset::window_plan(&clients, moves) {
        match crate::dsp::move_via(&addr, to) {
            Ok(d) => {
                if let Err(e) = h.dispatch(&d) {
                    eprintln!("os-ws: moving {addr}: {e}");
                }
            }
            Err(e) => eprintln!("os-ws: {e}"),
        }
    }
    if let Some(to) = active.and_then(|a| moves.iter().find(|(f, _)| *f == a)).map(|(_, t)| *t) {
        if let Ok(d) = crate::dsp::focus(to) {
            if let Err(e) = h.dispatch(&d) {
                eprintln!("os-ws: focusing {to}: {e}");
            }
        }
    }
}

fn resync(paths: &Paths) {
    let h = Hypr::from_env().ok();
    if let Err(e) = sync::sync(paths, h.as_ref(), true, None) {
        eprintln!("os-ws: sync: {e}");
    }
}

fn usage() -> i32 {
    eprintln!("{USAGE}");
    2
}

/// Consent for CLI calls: the shell's announced consent when it answers hello, else safe values.
fn cli_consent(paths: &Paths) -> state::Consent {
    let announced = ctl::hello(paths).filter(|h| h.caps.iter().any(|c| c == "ws_compose")).and_then(|h| h.consent);
    state::effective_consent(paths, announced.as_ref()).0
}

fn daemon_running(paths: &Paths) -> Option<bool> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let p = paths.daemon_lock(&sig);
    if !p.exists() {
        return Some(false);
    }
    match util::lock_file(&p, true) {
        Ok(Some(_l)) => Some(false),
        Ok(None) => Some(true),
        Err(_) => None,
    }
}

fn def_json(paths: &Paths, d: &Def) -> Value {
    let now = util::now();
    let st = state::load(paths, &d.name);
    json!({
        "name": d.name, "index": d.index, "label": { "en": d.label_en, "tr": d.label_tr }, "mode": d.mode.as_str(),
        "columns": d.columns.iter().map(|(s, f)| format!("{s}:{f}")).collect::<Vec<_>>(),
        "default_slot": d.default_slot, "type": d.kind.as_str(), "policy": d.policy.as_str(), "refresh_ttl": d.ttl_text,
        "compose": if d.compose_manual { "manual" } else { "on_entry" },
        "source": if d.from_user { "user" } else { "default" },
        "confirmed": d.confirmed, "sensitive_hash": d.sens.hash(),
        "apps": d.eff_apps().iter().map(|a| json!({ "app": a.app, "slot": a.slot })).collect::<Vec<_>>(),
        "urls": d.eff.urls.len(), "web": d.eff.web, "local": d.eff.local,
        "open_apps": d.launches_apps(), "agent": !d.eff.agent.is_empty(), "seed": d.eff.seed.len(),
        "stale": state::stale_reason(d, &st, &now), "pending": st.compose_pending_since,
        "last_composed": st.last_composed, "override": st.user_override.set_at, "last_error": st.last_error,
        "failures_today": st.failures_on(&util::day(&now)), "warnings": d.warnings,
    })
}

fn list(paths: &Paths, json_mode: bool) -> i32 {
    let loaded = defs::load_all(paths);
    let v = json!({
        "workspaces": loaded.defs.iter().map(|d| def_json(paths, d)).collect::<Vec<_>>(),
        "hidden": loaded.hidden, "errors": loaded.errors,
    });
    out(json_mode, v, || {
        let mut s = String::new();
        let mut sorted: Vec<&Def> = loaded.defs.iter().collect();
        sorted.sort_by_key(|d| d.index);
        let now = util::now();
        for d in sorted {
            let st = state::load(paths, &d.name);
            s.push_str(&format!(
                "{} {:<10} {:<8} {:<5} {:<6} {}{}{}{}\n",
                d.index,
                d.name,
                d.mode.as_str(),
                d.kind.as_str(),
                d.policy.as_str(),
                if d.from_user { "user" } else { "default" },
                if d.confirmed { "" } else { ", UNCONFIRMED (using last confirmed content)" },
                state::stale_reason(d, &st, &now).map(|r| format!(", stale ({r})")).unwrap_or_default(),
                if st.override_active() { ", override" } else { "" },
            ));
        }
        for h in &loaded.hidden {
            s.push_str(&format!("- {h} (disabled)\n"));
        }
        for e in &loaded.errors {
            s.push_str(&format!("error: {e}\n"));
        }
        s.trim_end().to_string()
    });
    if loaded.errors.is_empty() {
        0
    } else {
        1
    }
}

fn show(paths: &Paths, name: &str, json_mode: bool) -> i32 {
    let loaded = defs::load_all(paths);
    let Some(d) = loaded.by_name(name) else {
        let errs: Vec<&String> = loaded.errors.iter().filter(|e| e.starts_with(&format!("{name}:"))).collect();
        if errs.is_empty() {
            eprintln!("os-ws: unknown workspace {name}");
        } else {
            for e in errs {
                eprintln!("error: {e}");
            }
        }
        return 1;
    };
    let mut v = def_json(paths, d);
    v["brief"] = json!(d.eff.brief);
    v["hints"] = json!(d.eff.hints);
    v["url_list"] = json!(d.eff.urls);
    out(json_mode, v.clone(), || serde_json::to_string_pretty(&v).unwrap_or_default());
    0
}

fn status(paths: &Paths, json_mode: bool) -> i32 {
    let running = daemon_running(paths);
    let caps = sync::current_caps(paths);
    let today = util::day(&util::now());
    let b = state::load_budget(paths, &today);
    let loaded = defs::load_all(paths);
    let v = json!({
        "daemon": running, "caps": caps, "layer1_flag": paths.layer1_flag().exists(),
        "budget": { "ws_prompts": b.ws_prompts, "background_prompts": b.background_prompts },
        "workspaces": loaded.defs.iter().map(|d| def_json(paths, d)).collect::<Vec<_>>(), "errors": loaded.errors.len(),
    });
    out(json_mode, v.clone(), || serde_json::to_string_pretty(&v).unwrap_or_default());
    if running == Some(true) {
        0
    } else {
        4
    }
}

fn enter(paths: &Paths, rest: &[String], json_mode: bool) -> i32 {
    let Some(id) = rest.first().and_then(|x| x.parse::<i64>().ok()).filter(|i| (1..=9).contains(i)) else { return usage() };
    let h = match hypr_or_err() {
        Ok(h) => h,
        Err(c) => return c,
    };
    let loaded = defs::load_all(paths);
    let Some(def) = loaded.by_index(id).cloned() else {
        eprintln!("os-ws: no intent workspace with index {id}");
        return 3;
    };
    let consent = cli_consent(paths);
    let r = match apply::apply(paths, &h, &loaded, &def, &consent, true) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("os-ws enter: {e}");
            return 1;
        }
    };
    let st = state::load(paths, &def.name);
    let stale = if flag(rest, "--force") { Some("forced") } else { state::stale_reason(&def, &st, &util::now()) };
    let mut composed = false;
    if def.agent_composes() && stale.is_some() && st.compose_pending_since.is_none() && consent.enabled == "on" {
        composed = ctl::send(paths, json!({ "op": "compose", "ws": def.name, "reason": "user_request" }));
        if composed {
            state::update(paths, &def.name, |s| s.compose_pending_since = Some(util::fmt_time(&util::now())));
        }
    }
    out(json_mode, json!({ "entry": r.entry, "apps": r.apps, "tabs": r.tabs, "stale": stale, "compose_sent": composed }), || {
        format!("entry {}: launched [{}], tabs {}, stale {:?}, compose sent: {composed}", r.entry, r.apps.join(", "), r.tabs, stale)
    });
    0
}

fn prompt_compose(paths: &Paths, name: &str, reason: &str, lang: Option<String>) -> i32 {
    if !ctl::REASONS.contains(&reason) {
        eprintln!("os-ws: --reason must be one of {}", ctl::REASONS.join(", "));
        return 2;
    }
    let lang = lang.or_else(|| std::env::var("OS_WS_LANG").ok()).unwrap_or_else(|| "en".into());
    let lang = if lang == "tr" { "tr" } else { "en" };
    let loaded = defs::load_all(paths);
    let Some(def) = loaded.by_name(name) else {
        eprintln!("os-ws: unknown workspace {name}");
        return 1;
    };
    let now = util::now();
    let st = state::load(paths, name);
    if !def.agent_composes() {
        return 3;
    }
    if state::stale_reason(def, &st, &now).is_none() && reason != "user_request" {
        return 3;
    }
    let today = util::day(&now);
    let settings = Settings::load(paths);
    let background = reason == "background";
    {
        let _lock = util::lock_file(&paths.state_lock(), false).ok().flatten();
        let mut b = state::load_budget(paths, &today);
        if b.ws_prompts >= settings.ws_prompts_per_day || (background && b.background_prompts >= settings.background_prompts_per_day) {
            if b.budget_notice_day.as_deref() != Some(today.as_str()) {
                b.budget_notice_day = Some(today.clone());
                state::save_budget(paths, &b);
                ctl::notice(paths, "budget", None);
            }
            return 3;
        }
        b.ws_prompts += 1;
        if background {
            b.background_prompts += 1;
        }
        state::save_budget(paths, &b);
    }
    print!("{}", prompt::build(paths, def, &st, reason, lang));
    util::log(paths, &format!("prompt built ws={name} reason={reason}"));
    0
}

/// Completion bookkeeping (shell at turn end, or inferred by the daemon from view.json).
pub fn mark_composed(paths: &Paths, loaded: &Loaded, name: &str, stop: Option<&str>) {
    let Some(def) = loaded.by_name(name) else { return };
    let now = util::now();
    let today = util::day(&now);
    let hash = def.compose_hash();
    let prefix = format!("ws-{name}-");
    let failed = matches!(stop, Some(s) if s != "end_turn");
    state::update(paths, name, |st| {
        st.compose_pending_since = None;
        if failed {
            if st.failures_day.as_deref() != Some(today.as_str()) {
                st.failures_day = Some(today.clone());
                st.failures_today = 0;
            }
            st.failures_today += 1;
            st.last_error = Some(format!("compose_failed:{}", stop.unwrap_or("")));
            // The request is spent: a failed retry waits for the next RETRY, not the next entry.
            st.refresh_requested = false;
            return;
        }
        let since = st.last_composed.as_deref().and_then(util::parse_time).map(|t| t.timestamp()).unwrap_or(0);
        let changed = std::fs::read_dir(&paths.artifacts)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
                    .filter(|e| util::mtime_secs(&e.path().join("view.json")).map(|t| t > since).unwrap_or(false))
                    .count()
            })
            .unwrap_or(0);
        st.last_composed = Some(util::fmt_time(&now));
        st.compose_hash = Some(hash.clone());
        st.refresh_requested = false;
        st.last_error = None;
        // A success (a retry's) lifts the day's failures: entries and timers compose it again.
        st.failures_today = 0;
        if st.ttl_factor == 0 {
            st.ttl_factor = 1;
        }
        if changed == 0 {
            st.no_change_streak += 1;
            if st.no_change_streak >= 3 {
                st.ttl_factor = (st.ttl_factor * 2).min(4);
                st.no_change_streak = 0;
            }
        } else {
            st.no_change_streak = 0;
            st.ttl_factor = 1;
        }
    });
    util::log(paths, &format!("mark-composed ws={name} stop={}", stop.unwrap_or("inferred")));
    ctl::send(paths, json!({ "op": "state", "ws": name, "pending": false }));
}

// ---------------------------------------------------------------------------------------------------
// Proposals: the agent never writes definitions; the shell shows the proposal and only "Accept"
// writes the user file and its confirmation.

const PROPOSE_KEYS: &[&str] = &[
    "brief", "agent", "label.en", "label.tr", "hue", "type", "refresh_ttl", "compose", "layout.mode", "layout.columns", "tiles.compose_hint", "tiles.max", "tiles.hints",
    "browser.urls", "enabled",
];

fn propose(paths: &Paths, rest: &[String]) -> i32 {
    let [name, key, value] = rest else { return usage() };
    if !PROPOSE_KEYS.contains(&key.as_str()) {
        eprintln!("os-ws propose: key must be one of {} (apps, tiles.web, tiles.local and tiles.fixed are set by the user in Settings)", PROPOSE_KEYS.join(", "));
        return 2;
    }
    if !defs::name_ok(name) {
        eprintln!("os-ws propose: invalid name");
        return 2;
    }
    let user = paths.config.join(format!("{name}.toml"));
    let def = paths.defaults.join(format!("{name}.toml"));
    // A pending proposal is the base, so several keys proposed one after another add up.
    let pending = paths.proposals_dir().join(format!("{name}.toml"));
    let base = std::fs::read_to_string(&pending)
        .or_else(|_| std::fs::read_to_string(&user))
        .or_else(|_| std::fs::read_to_string(&def))
        .unwrap_or_default();
    if base.is_empty() {
        eprintln!("os-ws propose: unknown workspace {name} (use propose-new)");
        return 1;
    }
    let mut doc: toml_edit::DocumentMut = match base.parse() {
        Ok(d) => d,
        Err(_) => {
            eprintln!("os-ws propose: the current definition is not valid TOML");
            return 1;
        }
    };
    let item: toml_edit::Item = match key.as_str() {
        "layout.columns" | "tiles.hints" | "browser.urls" => {
            let mut a = toml_edit::Array::new();
            for x in value.split(';').map(str::trim).filter(|x| !x.is_empty()) {
                a.push(x);
            }
            toml_edit::value(a)
        }
        "tiles.compose_hint" | "tiles.max" => match value.parse::<i64>() {
            Ok(i) => toml_edit::value(i),
            Err(_) => return usage(),
        },
        "enabled" => toml_edit::value(value == "true"),
        _ => toml_edit::value(value.as_str()),
    };
    // `tiles.max` is the older name of the composer's hint.
    let key = if key == "tiles.max" { "tiles.compose_hint" } else { key.as_str() };
    match key.split_once('.') {
        Some((sec, k)) => {
            if sec == "tiles" && k == "compose_hint" {
                if let Some(t) = doc.get_mut("tiles").and_then(|t| t.as_table_like_mut()) {
                    t.remove("max");
                }
            }
            if !doc.contains_key(sec) {
                doc[sec] = toml_edit::table();
            }
            if sec == "label" && doc[sec].is_str() {
                let en = doc[sec].as_str().unwrap_or("").to_string();
                let mut t = toml_edit::InlineTable::new();
                t.insert("en", en.into());
                doc[sec] = toml_edit::value(t);
            }
            doc[sec][k] = item;
        }
        None => doc[key] = item,
    }
    write_proposal(paths, name, &doc.to_string())
}

fn propose_new(paths: &Paths, rest: &[String]) -> i32 {
    let Some(name) = rest.first() else { return usage() };
    let Some(brief) = opt(rest, "--brief") else { return usage() };
    // The number is always the lowest free one (in the bar, on the shelf or in another pending proposal),
    // so workspaces stay 1, 2, 3... without gaps; a requested `--index` is only a wish.
    let Some(index) = defs::lowest_free(&defs::taken_indexes(paths, name)) else {
        eprintln!("os-ws propose: every workspace number 1-9 is taken");
        return 1;
    };
    if let Some(wish) = opt(rest, "--index").and_then(|i| i.parse::<i64>().ok()).filter(|w| *w != index) {
        eprintln!("os-ws propose: {name} takes workspace {index}, the lowest free number (asked for {wish})");
    }
    let mode = opt(rest, "--mode").unwrap_or_else(|| "floating".into());
    // Without a hue the new workspace takes the first one no other workspace uses.
    let hue = opt(rest, "--hue").unwrap_or_else(|| {
        let loaded = defs::load_all(paths);
        defs::free_hue(loaded.defs.iter().filter(|d| d.name != *name).filter_map(|d| d.hue.as_deref())).to_string()
    });
    // The logo of a proposed workspace: an icon name, or an SVG kept now (sanitised) and shown once the
    // user accepts the proposal (a logo file alone changes nothing).
    let icon = match (opt(rest, "--logo"), opt(rest, "--icon")) {
        (Some(svg), _) => {
            if !defs::name_ok(name) {
                eprintln!("os-ws propose: invalid name");
                return 2;
            }
            let written = crate::userset::read_svg(&svg)
                .and_then(|clean| util::write_atomic(&os_wsfiles::logo::logo_path_in(&paths.logos, name), clean.as_bytes()).map_err(|e| e.to_string()));
            if let Err(e) = written {
                eprintln!("os-ws propose: {e}");
                return 1;
            }
            Some(os_wsfiles::logo::CUSTOM.to_string())
        }
        (None, Some(i)) if os_wsfiles::logo::icon_word_ok(&i) && i != os_wsfiles::logo::CUSTOM => Some(i),
        (None, Some(_)) => {
            eprintln!("os-ws propose: --icon must be a Lucide icon name or dot");
            return 2;
        }
        (None, None) => None,
    };
    let mut doc = toml_edit::DocumentMut::new();
    doc["name"] = toml_edit::value(name.as_str());
    doc["index"] = toml_edit::value(index);
    if let Some(i) = icon {
        doc["icon"] = toml_edit::value(i);
    }
    doc["hue"] = toml_edit::value(hue.as_str());
    doc["brief"] = toml_edit::value(brief.as_str());
    doc["layout"] = toml_edit::table();
    doc["layout"]["mode"] = toml_edit::value(mode.as_str());
    // The rest of a complete workspace (os-mcp workspace_create): a JSON file the definition is built
    // from, checked below with the same rules as any definition.
    if let Some(file) = opt(rest, "--spec") {
        let spec = match util::read_limited(std::path::Path::new(&file), 64 * 1024).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            Some(v) if v.is_object() => v,
            _ => {
                eprintln!("os-ws propose: --spec must be a JSON object file of at most 64 KB");
                return 2;
            }
        };
        if let Err(e) = apply_spec(&mut doc, &spec) {
            eprintln!("os-ws propose: {e}");
            return 1;
        }
    }
    write_proposal(paths, name, &doc.to_string())
}

/// Keys a `--spec` file may carry; name, index, brief, mode, hue and the logo come from the flags.
const SPEC_KEYS: &[&str] = &[
    "label", "type", "agent", "open_apps", "refresh_ttl", "columns", "default_slot", "apps", "urls", "hints", "local", "web", "policy",
    "compose_hint", "show_global", "seed",
];

/// A JSON value as a TOML value (null has none).
fn toml_of(v: &Value) -> Option<toml_edit::Value> {
    Some(match v {
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.into(),
            None => n.as_f64()?.into(),
        },
        Value::String(s) => s.as_str().into(),
        Value::Array(a) => {
            let mut out = toml_edit::Array::new();
            for x in a {
                out.push(toml_of(x)?);
            }
            out.into()
        }
        Value::Object(o) => {
            let mut t = toml_edit::InlineTable::new();
            for (k, x) in o {
                t.insert(k, toml_of(x)?);
            }
            t.into()
        }
        Value::Null => return None,
    })
}

fn strings(v: &Value, key: &str) -> Result<toml_edit::Item, String> {
    match v.as_array() {
        Some(a) if a.iter().all(Value::is_string) => Ok(toml_edit::value(toml_of(v).ok_or_else(|| format!("{key}: invalid"))?)),
        _ => Err(format!("{key} must be a list of strings")),
    }
}

/// Writes a `--spec` object into a new definition: the per-workspace agent instructions, the layout
/// columns, the apps and browser tabs it opens, the tile settings and the catalog tiles it starts
/// with (`[[tiles.seed]]`). Values are checked by `parse_def` afterwards; here only their shape.
fn apply_spec(doc: &mut toml_edit::DocumentMut, spec: &Value) -> Result<(), String> {
    let o = spec.as_object().ok_or("the spec must be an object")?;
    if let Some(k) = o.keys().find(|k| !SPEC_KEYS.contains(&k.as_str())) {
        return Err(format!("unknown spec key {k} (one of {})", SPEC_KEYS.join(", ")));
    }
    let str_of = |k: &str| -> Result<Option<String>, String> {
        match o.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(format!("{k} must be a string")),
        }
    };
    let bool_of = |k: &str| -> Result<Option<bool>, String> {
        match o.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(_) => Err(format!("{k} must be true or false")),
        }
    };
    match o.get("label") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) => {
            let mut t = toml_edit::InlineTable::new();
            t.insert("en", s.as_str().into());
            doc["label"] = toml_edit::value(t);
        }
        Some(Value::Object(l)) => {
            let mut t = toml_edit::InlineTable::new();
            for lang in ["en", "tr"] {
                if let Some(s) = l.get(lang).and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
                    t.insert(lang, s.trim().into());
                }
            }
            doc["label"] = toml_edit::value(t);
        }
        Some(_) => return Err("label must be a string or {en, tr}".into()),
    }
    for k in ["type", "agent", "refresh_ttl"] {
        if let Some(s) = str_of(k)?.filter(|s| !s.trim().is_empty()) {
            doc[k] = toml_edit::value(s.trim());
        }
    }
    if let Some(b) = bool_of("open_apps")? {
        doc["open_apps"] = toml_edit::value(b);
    }
    if let Some(c) = o.get("columns").filter(|v| !v.is_null()) {
        doc["layout"]["columns"] = strings(c, "columns")?;
    }
    if let Some(s) = str_of("default_slot")? {
        doc["layout"]["default_slot"] = toml_edit::value(s);
    }
    if let Some(apps) = o.get("apps").filter(|v| !v.is_null()) {
        let list = apps.as_array().ok_or("apps must be a list of {app, slot?}")?;
        let mut aot = toml_edit::ArrayOfTables::new();
        for a in list {
            let (app, slot) = match a {
                Value::String(s) => (s.as_str(), None),
                Value::Object(m) => (m.get("app").and_then(Value::as_str).unwrap_or(""), m.get("slot").and_then(Value::as_str)),
                _ => return Err("apps must be a list of {app, slot?}".into()),
            };
            let mut t = toml_edit::Table::new();
            t["app"] = toml_edit::value(app);
            if let Some(s) = slot {
                t["slot"] = toml_edit::value(s);
            }
            aot.push(t);
        }
        if !aot.is_empty() {
            doc["apps"] = toml_edit::Item::ArrayOfTables(aot);
        }
    }
    if let Some(u) = o.get("urls").filter(|v| !v.is_null()) {
        doc["browser"] = toml_edit::table();
        doc["browser"]["urls"] = strings(u, "urls")?;
    }
    let mut tiles = toml_edit::Table::new();
    if let Some(p) = str_of("policy")? {
        tiles["policy"] = toml_edit::value(p);
    }
    match o.get("compose_hint") {
        None | Some(Value::Null) => {}
        Some(v) => tiles["compose_hint"] = toml_edit::value(v.as_i64().ok_or("compose_hint must be a number")?),
    }
    if let Some(b) = bool_of("show_global")? {
        tiles["show_global"] = toml_edit::value(b);
    }
    if let Some(b) = bool_of("web")? {
        tiles["web"] = toml_edit::value(b);
    }
    for k in ["hints", "local"] {
        if let Some(v) = o.get(k).filter(|v| !v.is_null()) {
            tiles[k] = strings(v, k)?;
        }
    }
    if let Some(seed) = o.get("seed").filter(|v| !v.is_null()) {
        let list = seed.as_array().ok_or("seed must be a list of {entry, params?, size?, id?}")?;
        let mut aot = toml_edit::ArrayOfTables::new();
        for s in list {
            let m = s.as_object().ok_or("seed must be a list of {entry, params?, size?, id?}")?;
            let mut t = toml_edit::Table::new();
            for (k, v) in m {
                if v.is_null() {
                    continue;
                }
                let tv = toml_of(v).ok_or_else(|| format!("seed.{k}: null is not allowed inside it"))?;
                t[k.as_str()] = toml_edit::value(tv);
            }
            aot.push(t);
        }
        if !aot.is_empty() {
            tiles["seed"] = toml_edit::Item::ArrayOfTables(aot);
        }
    }
    if !tiles.is_empty() {
        doc["tiles"] = toml_edit::Item::Table(tiles);
    }
    Ok(())
}

fn write_proposal(paths: &Paths, name: &str, text: &str) -> i32 {
    let allow = defs::Allowlist::load(paths);
    match defs::parse_def(name, text, &allow) {
        Ok(_) => {}
        Err(errs) => {
            for e in errs {
                eprintln!("os-ws propose: {e}");
            }
            return 1;
        }
    }
    let p = paths.proposals_dir().join(format!("{name}.toml"));
    if let Err(e) = util::write_atomic(&p, text.as_bytes()) {
        eprintln!("os-ws propose: {e}");
        return 1;
    }
    let shown = ctl::notice(paths, "proposal", Some(name));
    util::log(paths, &format!("proposal written ws={name}"));
    println!(
        "proposal for {name} saved; {}",
        if shown { "the user decides in the shell" } else { "it is shown to the user when the shell supports proposals" }
    );
    0
}

fn settings(paths: &Paths, rest: &[String], json_mode: bool) -> i32 {
    let s = Settings::load(paths);
    match rest {
        [] => {
            let (c, _) = state::effective_consent(paths, None);
            let file_consent = util::read_limited(&paths.consent, 64 * 1024).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
            out(json_mode, json!({ "settings": s, "consent_file": file_consent, "consent_without_shell": c }), || {
                format!("{}\nconsent.json: {}", serde_json::to_string_pretty(&s).unwrap_or_default(), file_consent.map(|v| v.to_string()).unwrap_or_else(|| "(none)".into()))
            });
            0
        }
        [key] => {
            let v = serde_json::to_value(&s).unwrap_or(Value::Null);
            match v.get(key.as_str()) {
                Some(x) => {
                    println!("{x}");
                    0
                }
                None => {
                    eprintln!("os-ws settings: unknown key");
                    2
                }
            }
        }
        [key, value] => {
            if state::rank(key, value).is_some() {
                // Consent: only downwards, and only the shell writes consent.json.
                let current = util::read_limited(&paths.consent, 64 * 1024)
                    .ok()
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    .and_then(|v| v.get(key.as_str()).and_then(|x| x.as_str()).map(String::from));
                if let Some(cur) = current {
                    if state::rank(key, value) > state::rank(key, &cur) {
                        eprintln!("os-ws settings: consent can only be raised in the shell (Settings)");
                        return 1;
                    }
                }
                if ctl::send(paths, json!({ "op": "consent_lower", "key": key, "value": value })) {
                    println!("asked the shell to lower {key} to {value}");
                    0
                } else {
                    eprintln!("os-ws settings: the shell is not reachable; consent is written only by the shell");
                    1
                }
            } else if state::SETTING_KEYS.contains(&key.as_str()) {
                let Ok(n) = value.parse::<i64>() else { return usage() };
                let p = paths.config.join("settings.toml");
                let mut doc: toml_edit::DocumentMut = std::fs::read_to_string(&p).unwrap_or_default().parse().unwrap_or_default();
                doc[key.as_str()] = toml_edit::value(n);
                if let Err(e) = util::write_atomic(&p, doc.to_string().as_bytes()) {
                    eprintln!("os-ws settings: {e}");
                    return 1;
                }
                println!("{key} = {n}");
                0
            } else {
                eprintln!("os-ws settings: unknown key");
                2
            }
        }
        _ => usage(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> toml_edit::DocumentMut {
        "name = \"dev\"\nindex = 4\nhue = \"mint\"\nbrief = \"Rust work\"\n[layout]\nmode = \"tiled\"\n".parse().unwrap()
    }

    fn allow() -> defs::Allowlist {
        let mut allow = defs::Allowlist::default();
        allow.apps.insert("os-term".into(), defs::AppSpec { argv: vec!["/usr/local/bin/os-term".into()], class: "os-terminal".into() });
        allow.applications_dir = std::path::PathBuf::from("/nonexistent");
        allow
    }

    #[test]
    fn a_spec_builds_the_whole_workspace() {
        let spec = json!({
            "label": { "en": "Dev", "tr": "Geliştirme" }, "type": "tiles", "agent": "Be terse; ask before pushing.",
            "open_apps": true, "columns": ["main:0.6", "side:0.4"], "default_slot": "main",
            "apps": [{ "app": "os-term", "slot": "side" }], "urls": ["https://docs.rs/"], "hints": ["CI of the os repo"],
            "local": ["projects"], "policy": "fixed",
            "seed": [{ "entry": "gh-repo", "params": { "repo": "rust-lang/rust", "n": 3 }, "size": "2x2" }, { "entry": "coding-agents" }],
        });
        let mut doc = base();
        apply_spec(&mut doc, &spec).unwrap();
        let text = doc.to_string();
        let d = defs::parse_def("dev", &text, &allow()).unwrap_or_else(|e| panic!("{e:?}\n{text}"));
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
        assert_eq!((d.label_en.as_str(), d.label_tr.as_str()), ("Dev", "Geliştirme"));
        assert_eq!(d.sens.agent, "Be terse; ask before pushing.");
        assert!(d.launches_apps() && d.apps[0].slot == "side" && d.columns.len() == 2);
        assert_eq!(d.sens.urls, vec!["https://docs.rs/".to_string()]);
        assert_eq!(d.sens.seed.len(), 2);
        assert_eq!(d.sens.seed[0]["params"], json!({ "repo": "rust-lang/rust", "n": 3 }));
        assert_eq!(d.policy, defs::Policy::Fixed);
        // The flags' fields stay as they were.
        assert_eq!((d.index, d.hue.as_deref(), d.sens.brief.as_str()), (4, Some("mint"), "Rust work"));
    }

    #[test]
    fn a_spec_cannot_set_the_name_number_or_unknown_keys() {
        for bad in [json!({ "index": 1 }), json!({ "name": "work" }), json!({ "exec": "sh" }), json!({ "apps": "os-term" }), json!({ "urls": [1] })] {
            assert!(apply_spec(&mut base(), &bad).is_err(), "{bad}");
        }
        // An app outside the allowlist passes the shape check and fails the definition's rules.
        let mut doc = base();
        apply_spec(&mut doc, &json!({ "apps": [{ "app": "htop" }] })).unwrap();
        assert!(defs::parse_def("dev", &doc.to_string(), &allow()).is_err());
    }
}
