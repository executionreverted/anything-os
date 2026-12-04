//! `os-ws set NAME KEY VALUE` and `os-ws reset NAME`: the plain settings a user changes directly (the
//! shell's workspace tab menu). They go into the user file `~/.config/os/workspaces/<name>.toml`, which
//! overrides the root default key by key (defs.rs `with_defaults`), so the file holds only what the user
//! changed. None of these keys is sensitive (nothing here starts programs, opens URLs or reaches a
//! prompt), so a change needs no review; brief, hints, URLs and apps stay with Settings and proposals.
use toml_edit::{value, DocumentMut, InlineTable, Item, Table};

use crate::defs;
use crate::paths::Paths;
use crate::util;

/// The keys `set` takes, as the shell's menu names them.
pub const SET_KEYS: &[&str] = &["label.en", "label.tr", "hue", "layout.mode", "tiles.policy", "tiles.show_global", "tiles.compose_hint"];

/// Keys `reset` removes from the user file (`tiles.max` is the older name of `tiles.compose_hint`).
const RESET_KEYS: &[&str] = &["label", "hue", "layout.mode", "tiles.policy", "tiles.show_global", "tiles.compose_hint", "tiles.max"];

fn bool_of(v: &str) -> Result<bool, String> {
    match v {
        "true" | "on" | "1" => Ok(true),
        "false" | "off" | "0" => Ok(false),
        _ => Err(format!("{v} is not true or false")),
    }
}

fn table<'a>(doc: &'a mut DocumentMut, key: &str) -> &'a mut Table {
    if !doc.get(key).is_some_and(Item::is_table) {
        let mut t = Table::new();
        t.set_implicit(false);
        doc[key] = Item::Table(t);
    }
    doc[key].as_table_mut().expect("table")
}

/// Sets one key in the user file's document. Values are checked here; the whole definition is checked
/// again (merged over the default) before it is written.
pub fn set_key(doc: &mut DocumentMut, key: &str, v: &str) -> Result<(), String> {
    let v = v.trim();
    match key {
        "label.en" | "label.tr" => {
            if v.is_empty() || v.chars().count() > 32 || v.chars().any(char::is_control) {
                return Err("a label is 1-32 characters".into());
            }
            let lang = &key[6..];
            // `label` may be a plain string (English) or a table; it becomes an inline table.
            let mut t = match doc.get("label") {
                Some(Item::Value(toml_edit::Value::InlineTable(t))) => t.clone(),
                Some(l) if l.is_str() => {
                    let mut t = InlineTable::new();
                    t.insert("en", l.as_str().unwrap_or("").into());
                    t
                }
                Some(Item::Table(t)) => t.clone().into_inline_table(),
                _ => InlineTable::new(),
            };
            t.insert(lang, v.into());
            doc["label"] = value(t);
        }
        "hue" if v.is_empty() || v == "none" => {
            doc.remove("hue");
        }
        "hue" if defs::HUES.contains(&v) => doc["hue"] = value(v),
        "hue" => return Err(format!("hue must be one of {}", defs::HUES.join(", "))),
        "layout.mode" if ["floating", "tiled", "monocle"].contains(&v) => table(doc, "layout")["mode"] = value(v),
        "layout.mode" => return Err("layout.mode must be floating, tiled or monocle".into()),
        "tiles.policy" if ["agent", "fixed", "none"].contains(&v) => table(doc, "tiles")["policy"] = value(v),
        "tiles.policy" => return Err("tiles.policy must be agent, fixed or none".into()),
        "tiles.show_global" => table(doc, "tiles")["show_global"] = value(bool_of(v)?),
        "tiles.compose_hint" | "tiles.max" => {
            let n: i64 = v.parse().map_err(|_| "tiles.compose_hint must be a number".to_string())?;
            if !(0..=defs::COMPOSE_HINT_MAX).contains(&n) {
                return Err(format!("tiles.compose_hint must be 0-{}", defs::COMPOSE_HINT_MAX));
            }
            let t = table(doc, "tiles");
            t.remove("max");
            t["compose_hint"] = value(n);
        }
        _ => return Err(format!("key must be one of {}", SET_KEYS.join(", "))),
    }
    Ok(())
}

/// Removes the keys `set` writes, so the default applies again. True when nothing of the user's own is
/// left (only `name`/`index`, or nothing): the file can go.
pub fn reset_keys(doc: &mut DocumentMut) -> bool {
    for key in RESET_KEYS {
        match key.split_once('.') {
            Some((sec, k)) => {
                if let Some(t) = doc.get_mut(sec).and_then(Item::as_table_like_mut) {
                    t.remove(k);
                    if t.is_empty() {
                        doc.remove(sec);
                    }
                }
            }
            None => {
                doc.remove(key);
            }
        }
    }
    doc.iter().all(|(k, _)| k == "name" || k == "index")
}

/// The user file's text, or a new one that names the workspace.
fn base(paths: &Paths, name: &str) -> Result<DocumentMut, String> {
    match std::fs::read_to_string(paths.config.join(format!("{name}.toml"))) {
        Ok(t) => t.parse().map_err(|_| "the user definition is not valid TOML".into()),
        Err(_) => {
            let mut d = DocumentMut::new();
            d["name"] = value(name);
            Ok(d)
        }
    }
}

/// The merged definition must still load before the file is written.
fn check(paths: &Paths, name: &str, text: &str) -> Result<(), String> {
    let default = std::fs::read_to_string(paths.defaults.join(format!("{name}.toml"))).ok();
    let merged = match &default {
        Some(d) => defs::with_defaults(text, d),
        None => text.to_string(),
    };
    defs::parse_def(name, &merged, &defs::Allowlist::load(paths)).map(|_| ()).map_err(|e| e.join("; "))
}

fn known(paths: &Paths, name: &str) -> bool {
    defs::name_ok(name) && (paths.config.join(format!("{name}.toml")).is_file() || paths.defaults.join(format!("{name}.toml")).is_file())
}

/// `os-ws set NAME KEY VALUE`.
pub fn set(paths: &Paths, name: &str, key: &str, v: &str) -> Result<(), String> {
    if !known(paths, name) {
        return Err(format!("unknown workspace {name}"));
    }
    let mut doc = base(paths, name)?;
    set_key(&mut doc, key, v)?;
    let text = doc.to_string();
    check(paths, name, &text)?;
    util::write_atomic(&paths.config.join(format!("{name}.toml")), text.as_bytes()).map_err(|e| e.to_string())?;
    util::log(paths, &format!("set ws={name} key={key}"));
    Ok(())
}

/// `os-ws reset NAME`: the plain settings back to the default. Nothing else in the user file changes;
/// a file left with nothing of its own is removed. False when there was nothing to reset.
pub fn reset(paths: &Paths, name: &str) -> Result<bool, String> {
    if !known(paths, name) {
        return Err(format!("unknown workspace {name}"));
    }
    let path = paths.config.join(format!("{name}.toml"));
    if !path.is_file() {
        return Ok(false);
    }
    let mut doc = base(paths, name)?;
    if reset_keys(&mut doc) {
        if !paths.defaults.join(format!("{name}.toml")).is_file() {
            // A workspace the user made: its file is all there is; only the plain keys go.
            let text = doc.to_string();
            check(paths, name, &text)?;
            util::write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())?;
        } else {
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
    } else {
        let text = doc.to_string();
        check(paths, name, &text)?;
        util::write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())?;
    }
    util::log(paths, &format!("reset ws={name}"));
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(t: &str) -> DocumentMut {
        t.parse().unwrap()
    }

    #[test]
    fn sets_only_what_it_is_given() {
        let mut d = doc("name = \"work\"\n");
        set_key(&mut d, "label.en", "Deep").unwrap();
        set_key(&mut d, "label.tr", "Derin").unwrap();
        set_key(&mut d, "hue", "mint").unwrap();
        set_key(&mut d, "layout.mode", "monocle").unwrap();
        set_key(&mut d, "tiles.policy", "none").unwrap();
        set_key(&mut d, "tiles.show_global", "true").unwrap();
        set_key(&mut d, "tiles.compose_hint", "10").unwrap();
        let t: toml::Table = d.to_string().parse().unwrap();
        assert_eq!(t["label"]["en"].as_str(), Some("Deep"));
        assert_eq!(t["label"]["tr"].as_str(), Some("Derin"));
        assert_eq!(t["hue"].as_str(), Some("mint"));
        assert_eq!(t["layout"]["mode"].as_str(), Some("monocle"));
        assert_eq!(t["tiles"]["policy"].as_str(), Some("none"));
        assert_eq!(t["tiles"]["show_global"].as_bool(), Some(true));
        assert_eq!(t["tiles"]["compose_hint"].as_integer(), Some(10));
        assert!(t.get("brief").is_none() && t["layout"].get("columns").is_none(), "nothing else is written");
        set_key(&mut d, "hue", "").unwrap();
        assert!(!d.contains_key("hue"), "empty hue: neutral, the default's again");
    }

    #[test]
    fn rejects_bad_values_and_unknown_keys() {
        let mut d = doc("");
        assert!(set_key(&mut d, "brief", "x").is_err(), "sensitive keys are not settable here");
        assert!(set_key(&mut d, "browser.urls", "https://a.example/").is_err());
        assert!(set_key(&mut d, "hue", "chartreuse").is_err());
        assert!(set_key(&mut d, "layout.mode", "stacked").is_err());
        assert!(set_key(&mut d, "tiles.policy", "all").is_err());
        assert!(set_key(&mut d, "tiles.show_global", "maybe").is_err());
        assert!(set_key(&mut d, "tiles.compose_hint", "-1").is_err());
        assert!(set_key(&mut d, "label.en", "").is_err());
    }

    #[test]
    fn a_hint_replaces_an_older_max() {
        let mut d = doc("[tiles]\nmax = 4\nweb = false\n");
        set_key(&mut d, "tiles.compose_hint", "6").unwrap();
        let t: toml::Table = d.to_string().parse().unwrap();
        assert!(t["tiles"].get("max").is_none());
        assert_eq!(t["tiles"]["compose_hint"].as_integer(), Some(6));
        assert_eq!(t["tiles"]["web"].as_bool(), Some(false), "other keys stay");
    }

    #[test]
    fn a_plain_label_becomes_a_table() {
        let mut d = doc("label = \"Work\"\n");
        set_key(&mut d, "label.tr", "İş").unwrap();
        let t: toml::Table = d.to_string().parse().unwrap();
        assert_eq!(t["label"]["en"].as_str(), Some("Work"));
        assert_eq!(t["label"]["tr"].as_str(), Some("İş"));
    }

    #[test]
    fn reset_keeps_the_users_other_settings() {
        let mut d = doc("name = \"work\"\nhue = \"mint\"\nbrief = \"mine\"\n[layout]\nmode = \"monocle\"\n[tiles]\nmax = 2\npolicy = \"none\"\n");
        assert!(!reset_keys(&mut d), "the brief is the user's own");
        let t: toml::Table = d.to_string().parse().unwrap();
        assert_eq!(t["brief"].as_str(), Some("mine"));
        assert!(t.get("hue").is_none() && t.get("layout").is_none() && t.get("tiles").is_none(), "{t:?}");
        let mut only = doc("name = \"work\"\nhue = \"mint\"\n[tiles]\nshow_global = true\n");
        assert!(reset_keys(&mut only), "nothing of the user's own is left");
    }
}
