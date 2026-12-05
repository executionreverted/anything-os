//! Two commands for the shell's first-run setup, so a key pasted there goes through this app's own
//! code (agent.rs writes secrets.env 0600, providers.rs keeps the provider list and runs the test):
//! - `os-settings key-set <provider>`: the key comes on stdin (never in argv, never echoed); it is
//!   written as the provider's variable and the provider goes first in the list, on, with a model
//!   (its saved one, else the first paid model OpenCode's cache lists, else the first). Prints the model.
//! - `os-settings key-test <provider>`: the one-request check of Settings' TEST; prints the round trip
//!   in ms, or the provider's error on stderr.
//! - `os-settings region keyboard|zone|locale <value>` and `os-settings region detect`: the region steps
//!   of setup (region.rs).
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

fn catalog(provider: &str) -> Result<&'static providers::Provider, String> {
    providers::CATALOG.iter().find(|p| p.id == provider && p.env.is_some()).ok_or_else(|| format!("{provider}: not a provider with a key"))
}

/// The model a provider gets when its key arrives: the one it has, else a paid one (the user brought a
/// key for the stronger models), else any.
fn pick_model(saved: &str, listed: &[(String, String)], free: impl Fn(&str) -> bool) -> Option<String> {
    if !saved.is_empty() {
        return Some(saved.to_string());
    }
    listed.iter().map(|(id, _)| id).find(|id| !free(id)).or_else(|| listed.first().map(|(id, _)| id)).cloned()
}

fn key_set(provider: &str) -> Result<String, String> {
    let info = catalog(provider)?;
    let mut key = String::new();
    std::io::stdin().read_line(&mut key).map_err(|e| e.to_string())?;
    agent::write_key(info.env.expect("a key provider"), Some(key))?;
    let p = providers::load();
    let mut entries = p.entries.clone();
    let i = entries.iter().position(|e| e.info().id == provider).expect("every catalog provider has an entry");
    let listed = providers::models(provider).unwrap_or_default();
    let cache = providers::cache();
    let Some(model) = pick_model(&entries[i].model, &listed, |m| providers::is_free(&cache, provider, m)) else {
        // The key is saved; Settings > Agent picks the model once OpenCode has listed the provider's.
        return Ok(String::new());
    };
    let mut e = entries.remove(i);
    e.model = model.clone();
    e.on = true;
    entries.insert(0, e);
    providers::save(&entries, &p.local_url, &p.tasks)?;
    Ok(format!("{provider}/{model}"))
}

fn key_test(provider: &str) -> Result<String, String> {
    catalog(provider)?;
    let p = providers::load();
    let e = p.entries.iter().find(|e| e.info().id == provider && !e.model.is_empty()).ok_or_else(|| crate::i18n::t("test_no_route").to_string())?;
    providers::test(e, &p.local_url).map(|ms| ms.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_key_gets_a_paid_model() {
        let listed = vec![("a-free".to_string(), String::new()), ("big".to_string(), String::new()), ("bigger".to_string(), String::new())];
        assert_eq!(pick_model("", &listed, |m| m.ends_with("-free")).as_deref(), Some("big"));
        assert_eq!(pick_model("mine", &listed, |_| false).as_deref(), Some("mine"));
        assert_eq!(pick_model("", &listed[..1], |m| m.ends_with("-free")).as_deref(), Some("a-free"));
        assert_eq!(pick_model("", &[], |_| false), None);
        assert!(run(&["open".into()]).is_none(), "a section name opens the window");
        assert!(catalog("ollama").is_err() && catalog("anthropic").is_ok());
    }
}
