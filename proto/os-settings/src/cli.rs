//! Commands for the shell's first-run setup, so what is picked there goes through this app's own
//! code (agent.rs writes secrets.env 0600, providers.rs keeps the provider list and runs the test):
//! - `os-settings key-set <provider>`: the key comes on stdin (never in argv, never echoed); it is
//!   written as the provider's variable and the provider goes first in the list, on, with a model
//!   (its saved one, else the newest paid model OpenCode's cache lists, else the first; the cache is
//!   fetched when OpenCode has not written it yet). Prints the model.
//! - `os-settings key-test <provider>`: the one-request check of Settings' TEST; prints the round trip
//!   in ms, or the provider's error on stderr.
//! - `os-settings region keyboard|zone|locale <value>` and `os-settings region detect`: the region steps
//!   of setup (region.rs).
//! - `os-settings theme paper|graphite|signal`: the colour theme with its os-theme palette, as
//!   Settings > Appearance switches it.
use crate::{agent, providers};

/// Runs a CLI command; None when the arguments are not one (the window opens).
pub fn run(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) == Some("region") {
        let rest: Vec<&str> = args[1..].iter().map(String::as_str).collect();
        return Some(match crate::region::run(&rest) {
            Ok(out) => {
                println!("{out}");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        });
    }
    if let [cmd, key] = args {
        if cmd == "theme" {
            return Some(match color_theme(key) {
                Ok(()) => {
                    println!("{key}");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            });
        }
    }
    let (cmd, provider) = match args {
        [cmd, p] if cmd == "key-set" || cmd == "key-test" => (cmd.as_str(), p.as_str()),
        _ => return None,
    };
    let result = match cmd {
        "key-set" => key_set(provider),
        _ => key_test(provider),
    };
    Some(match result {
        Ok(out) => {
            println!("{out}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    })
}

/// The colour theme as Settings > Appearance switches it: settings.json, then the palette of everything
/// outside the GPUI apps (Hyprland's borders, the lock screen, the launcher, GTK light or dark).
fn color_theme(key: &str) -> Result<(), String> {
    let t = os_ui::look::Theme::parse(key).ok_or_else(|| format!("not a theme: {key}"))?;
    crate::prefs::set("theme", serde_json::json!(t.key()))?;
    crate::theme::set_palette(t).map_err(|e| e.text())
}

fn catalog(provider: &str) -> Result<&'static providers::Provider, String> {
    providers::CATALOG.iter().find(|p| p.id == provider && p.env.is_some()).ok_or_else(|| format!("{provider}: not a provider with a key"))
}

/// The model a provider gets when its key arrives: the one it has, else the newest paid one (the user
/// brought a key for the stronger models; the oldest ones are often retired), else any.
/// `listed`: newest first (providers::newest_first).
fn pick_model(saved: &str, listed: &[String], free: impl Fn(&str) -> bool) -> Option<String> {
    if !saved.is_empty() {
        return Some(saved.to_string());
    }
    listed.iter().find(|id| !free(id)).or_else(|| listed.first()).cloned()
}

fn key_set(provider: &str) -> Result<String, String> {
    let info = catalog(provider)?;
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).map_err(|e| e.to_string())?;
    agent::write_key(info.env.expect("a key provider"), Some(key))?;
    match assign_model(provider)? {
        Ok(value) => Ok(value),
        // The key is saved; the test (or Settings > Agent) picks the model once the list is there.
        Err(_) => Ok(String::new()),
    }
}

/// Puts the provider first in the list, on, with a model (pick_model). The inner Err: no model to give
/// it, with why (OpenCode has not cached the model list and fetching it failed: offline).
fn assign_model(provider: &str) -> Result<Result<String, String>, String> {
    let p = providers::load();
    let mut entries = p.entries.clone();
    let i = entries.iter().position(|e| e.info().id == provider).expect("every catalog provider has an entry");
    let mut cache = providers::cache();
    let mut why = crate::i18n::t("test_no_route").to_string();
    if providers::newest_first(&cache, provider).is_empty() {
        // OpenCode has not cached the model list yet (it was offline when it started): fetch it now.
        match providers::refresh_cache() {
            Ok(v) => cache = v,
            Err(e) => why = e,
        }
    }
    let listed = providers::newest_first(&cache, provider);
    let Some(model) = pick_model(&entries[i].model, &listed, |m| providers::is_free(&cache, provider, m)) else {
        return Ok(Err(why));
    };
    let mut e = entries.remove(i);
    e.model = model.clone();
    e.on = true;
    entries.insert(0, e);
    providers::save(&entries, &p.local_url, &p.tasks)?;
    Ok(Ok(format!("{provider}/{model}")))
}

fn key_test(provider: &str) -> Result<String, String> {
    catalog(provider)?;
    let has_model = |p: &providers::Providers| p.entries.iter().any(|e| e.info().id == provider && !e.model.is_empty());
    if !has_model(&providers::load()) {
        // The key came while the model list was missing: try once more (the network may be up now).
        assign_model(provider)??;
    }
    let p = providers::load();
    let e = p.entries.iter().find(|e| e.info().id == provider && !e.model.is_empty()).ok_or_else(|| crate::i18n::t("test_no_route").to_string())?;
    providers::test(e, &p.local_url).map(|ms| ms.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_key_gets_a_paid_model() {
        let listed = vec!["a-free".to_string(), "big".to_string(), "bigger".to_string()];
        assert_eq!(pick_model("", &listed, |m| m.ends_with("-free")).as_deref(), Some("big"));
        assert_eq!(pick_model("mine", &listed, |_| false).as_deref(), Some("mine"));
        assert_eq!(pick_model("", &listed[..1], |m| m.ends_with("-free")).as_deref(), Some("a-free"));
        assert_eq!(pick_model("", &[], |_| false), None);
        assert!(run(&["open".into()]).is_none(), "a section name opens the window");
        assert!(catalog("ollama").is_err() && catalog("anthropic").is_ok());
        assert_eq!(run(&["theme".into(), "plaid".into()]), Some(1), "an unknown theme changes nothing");
    }
}
