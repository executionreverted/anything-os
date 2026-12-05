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
//! - `os-settings agent local-url [URL]`: the local model endpoint (any OpenAI-compatible server); with
//!   no URL prints the saved one, else saves it as `http(s)://host:port/v1` and prints that.
//! - `os-settings theme NAME`: the colour theme (a shipped one or one of the user's own, os_ui::theme_file),
//!   applied by os-theme too, as Settings > Appearance switches it.
//! - `os-settings theme-list`: every theme, `NAME<TAB>DISPLAY NAME<TAB>shipped|custom|overridden<TAB>FAMILY`.
//! - `os-settings theme-resolve [NAME] [--os-theme|--toml]`: the theme (the current one by default) with
//!   its whole chain applied: `--os-theme` prints os-theme's `KEY=VALUE` lines (what /usr/bin/os-theme
//!   reads), `--toml` (the default) a complete theme file. Warnings about the files go to stderr.
//! - `os-settings theme-new [FROM]`: copies a theme (the current one by default) into
//!   ~/.config/os/themes/<from>-custom/theme.toml with every key documented; prints `NAME<TAB>PATH`.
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
    if let Some(r) = agent_command(args) {
        return Some(match r {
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
    if let Some(r) = theme_command(args) {
        return Some(match r {
            Ok(out) => {
                print!("{out}");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        });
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

/// `agent local-url [URL]`: prints the saved local endpoint, or saves URL (host:port, with or without
/// scheme and /v1) and prints it normalised. None: not an agent command.
fn agent_command(args: &[String]) -> Option<Result<String, String>> {
    let rest: Vec<&str> = args.iter().map(String::as_str).collect();
    match rest.as_slice() {
        ["agent", "local-url"] => Some(Ok(match providers::saved_local_url() {
            u if u.is_empty() => providers::LOCAL_URLS[0].to_string(),
            u => u,
        })),
        ["agent", "local-url", url] => Some(providers::save_local_url(url)),
        ["agent", ..] => Some(Err("usage: os-settings agent local-url [URL]".into())),
        _ => None,
    }
}

/// The theme commands (None: not one of them). Ok holds what to print.
fn theme_command(args: &[String]) -> Option<Result<String, String>> {
    use os_ui::theme_file::{self as tf, Dirs};
    let (cmd, rest) = args.split_first()?;
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
    let dirs = Dirs::system();
    let named = |n: Option<&&str>| n.map_or_else(|| os_ui::look::theme_name().to_string(), |n| n.to_string());
    Some(match (cmd.as_str(), rest.as_slice()) {
        // The colour theme as Settings > Appearance switches it: settings.json, then the palette of
        // everything outside the GPUI apps (Hyprland's borders, the lock screen, the launcher, GTK).
        ("theme", [name]) => {
            let name = name.trim().to_ascii_lowercase();
            crate::theme::use_theme(&name).map(|()| format!("{name}\n"))
        }
        ("theme-list", []) => Ok(tf::list(&dirs)
            .into_iter()
            .map(|e| {
                let kind = if e.custom { "custom" } else if e.overridden { "overridden" } else { "shipped" };
                format!("{}\t{}\t{kind}\t{}\n", e.name, e.display, e.family.key())
            })
            .collect()),
        ("theme-resolve", rest) if rest.len() <= 2 => {
            let flags: Vec<&str> = rest.iter().copied().filter(|a| a.starts_with("--")).collect();
            let names: Vec<&str> = rest.iter().copied().filter(|a| !a.starts_with("--")).collect();
            if names.len() > 1 || flags.len() > 1 || flags.iter().any(|f| !matches!(*f, "--os-theme" | "--toml")) {
                return Some(Err("usage: os-settings theme-resolve [NAME] [--os-theme|--toml]".into()));
            }
            let r = tf::resolve(&named(names.first()), &dirs);
            for w in &r.warnings {
                eprintln!("warning: {w}");
            }
            Ok(match flags.first() {
                Some(&"--os-theme") => tf::os_theme_values(&r).into_iter().map(|(k, v)| format!("{k}={v}\n")).collect(),
                _ => tf::to_toml(&r, &r.name, None),
            })
        }
        ("theme-new", rest) if rest.len() <= 1 => tf::create_from(&named(rest.first()), &dirs).map(|(name, path)| format!("{name}\t{}\n", path.display())),
        _ => return None,
    })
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
        assert_eq!(run(&["theme-resolve".into(), "--bogus".into()]), Some(1));
        assert_eq!(run(&["theme-resolve".into(), "paper".into(), "--os-theme".into()]), Some(0));
    }
    #[test]
    fn local_url_command_and_round_trip() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(agent_command(&a(&["theme", "x"])).is_none());
        assert!(agent_command(&a(&["agent"])).unwrap().is_err());
        assert!(agent_command(&a(&["agent", "local-url", "a", "b"])).unwrap().is_err());
        assert!(agent_command(&a(&["agent", "local-url", "ftp://x:1"])).unwrap().is_err(), "a bad address saves nothing");
        // One test owns HOME: set, print, and the chain survives the save.
        let home = std::env::temp_dir().join(format!("os-settings-localurl-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".config/os")).unwrap();
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CACHE_HOME", home.join("cache"));
        std::fs::write(home.join(".config/os/providers.json"), r#"{"chain":[{"model":"ollama/zai-org/glm-4.7-flash","on":true}]}"#).unwrap();
        assert_eq!(agent_command(&a(&["agent", "local-url"])).unwrap().unwrap(), providers::LOCAL_URLS[0]);
        assert_eq!(agent_command(&a(&["agent", "local-url", "192.168.1.5:1234"])).unwrap().unwrap(), "http://192.168.1.5:1234/v1");
        assert_eq!(agent_command(&a(&["agent", "local-url"])).unwrap().unwrap(), "http://192.168.1.5:1234/v1");
        assert_eq!(providers::saved_local_url(), "http://192.168.1.5:1234/v1");
        let text = std::fs::read_to_string(home.join(".config/os/providers.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let e = providers::entries(&v);
        assert_eq!(e[0].value(), "ollama/zai-org/glm-4.7-flash");
        assert!(e[0].on, "the chain is kept when the endpoint changes");
        let _ = std::fs::remove_dir_all(&home);
    }
}
