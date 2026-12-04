//! `os-ws set NAME KEY VALUE` and `os-ws reset NAME`: the plain settings a user changes directly (the
//! shell's workspace tab menu). They go into the user file `~/.config/os/workspaces/<name>.toml`, which
//! overrides the root default key by key (defs.rs `with_defaults`), so the file holds only what the user
//! changed. None of these keys is sensitive (nothing here starts programs, opens URLs or reaches a
//! prompt), so a change needs no review; brief, hints, URLs and apps stay with Settings and proposals.
//!
//! The logo: `icon` takes a Lucide name of the OS icon set or `dot` (the built-in round dot); `logo`
//! takes the path of an SVG file, which is sanitised (os-wsfiles logo.rs) and kept as
//! `~/.local/share/os/workspaces/logos/<name>.svg`, and sets `icon = "custom"`. An empty `logo` removes
//! the file (and a `custom` icon); `reset` removes it too.
use toml_edit::{value, DocumentMut, InlineTable, Item, Table};

use crate::defs;
use crate::paths::Paths;
use crate::util;
use os_wsfiles::logo;

/// The keys `set` takes, as the shell's menu names them.
/// `enabled` takes a cartridge out of the bar and puts it back (the bar's shelf, wsmenu.rs "Eject").
pub const SET_KEYS: &[&str] = &["label.en", "label.tr", "hue", "icon", "logo", "type", "layout.mode", "tiles.policy", "tiles.show_global", "tiles.compose_hint", "enabled", "index"];
// `index` renumbers a workspace (closing a gap: `os-ws set daily index 4`); its windows follow (cli.rs).

/// Keys `reset` removes from the user file (`tiles.max` is the older name of `tiles.compose_hint`).
const RESET_KEYS: &[&str] = &["label", "hue", "icon", "type", "layout.mode", "tiles.policy", "tiles.show_global", "tiles.compose_hint", "tiles.max"];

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
        "icon" if v.is_empty() => {
            doc.remove("icon");
        }
        "icon" if logo::icon_word_ok(v) => doc["icon"] = value(v),
        "icon" => return Err("icon must be a Lucide icon name or dot (lowercase letters, digits and -)".into()),
        // The file itself is written by `set` (it needs the workspace's paths); here only the marker.
        "logo" if v.is_empty() => {
            if doc.get("icon").and_then(Item::as_str) == Some(logo::CUSTOM) {
                doc.remove("icon");
            }
        }
        "logo" => doc["icon"] = value(logo::CUSTOM),
        // Tiles or apps: only the key changes; policy, apps and the rest stay, so switching back loses nothing.
        "type" if defs::WsType::parse(v).is_some() => doc["type"] = value(v),
        "type" => return Err("type must be tiles or apps".into()),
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
        "index" => {
            let n: i64 = v.parse().map_err(|_| "index must be a number 1-9".to_string())?;
            if !(1..=9).contains(&n) {
                return Err("index must be 1-9".into());
            }
            doc["index"] = value(n);
        }
        "enabled" => {
            doc["enabled"] = value(bool_of(v)?);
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

/// A definition put back in the bar keeps its number: refused while an enabled one uses it (the loader
/// would disable the later file).
fn slot_free(paths: &Paths, name: &str) -> Result<(), String> {
    let loaded = defs::load_all(paths);
    let Some(index) = loaded.saved.iter().find(|d| d.name == name).map(|d| d.index) else { return Ok(()) };
    match loaded.defs.iter().find(|d| d.index == index && d.name != name) {
        Some(other) => Err(format!("workspace {index} is already used by {}", other.name)),
        None => Ok(()),
    }
}

/// A new number must be free: no other definition, in the bar or on the shelf, has it.
fn index_free(paths: &Paths, name: &str, index: i64) -> Result<(), String> {
    let loaded = defs::load_all(paths);
    match loaded.defs.iter().chain(&loaded.saved).find(|d| d.index == index && d.name != name) {
        Some(other) => Err(format!("workspace {index} is already used by {}", other.name)),
        None => Ok(()),
    }
}

thread_local! {
    /// The number a workspace had before `set NAME index N` (its windows move from there).
    static LAST_INDEX: std::cell::RefCell<Option<(String, i64)>> = const { std::cell::RefCell::new(None) };
}

/// The number workspace `name` had before the last `set NAME index N` in this process.
pub fn last_index(name: &str) -> Option<i64> {
    LAST_INDEX.with(|l| l.borrow().as_ref().filter(|(n, _)| n == name).map(|(_, i)| *i))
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
    let v = v.trim();
    // `logo PATH`: the SVG is read and sanitised before anything is written.
    let svg = match key {
        "logo" if !v.is_empty() => Some(read_svg(v)?),
        _ => None,
    };
    if key == "icon" && v == logo::CUSTOM && !logo::logo_path_in(&paths.logos, name).is_file() {
        return Err("this workspace has no logo file; set logo to an SVG file first".into());
    }
    set_key(&mut doc, key, v)?;
    let text = doc.to_string();
    check(paths, name, &text)?;
    if key == "enabled" && bool_of(v)? {
        slot_free(paths, name)?;
    }
    if key == "index" {
        index_free(paths, name, v.parse().unwrap_or(0))?;
        let loaded = defs::load_all(paths);
        let old = loaded.defs.iter().chain(&loaded.saved).find(|d| d.name == name).map(|d| (name.to_string(), d.index));
        LAST_INDEX.with(|l| *l.borrow_mut() = old);
    }
    match (key, svg) {
        (_, Some(svg)) => util::write_atomic(&logo::logo_path_in(&paths.logos, name), svg.as_bytes()).map_err(|e| e.to_string())?,
        ("logo", None) => {
            logo::remove_logo_in(&paths.logos, name);
        }
        _ => {}
    }
    util::write_atomic(&paths.config.join(format!("{name}.toml")), text.as_bytes()).map_err(|e| e.to_string())?;
    util::log(paths, &format!("set ws={name} key={key}"));
    Ok(())
}

/// The SVG file at `path`, sanitised (refused when it is too large or not a clean drawing).
pub fn read_svg(path: &str) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("logo: {e}"))?;
    if !meta.is_file() || meta.len() as usize > logo::MAX_BYTES {
        return Err(format!("logo: not a file of at most {} KB", logo::MAX_BYTES / 1024));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("logo: {e}"))?;
    logo::sanitize(&text).map_err(|e| format!("logo: {e}"))
}

/// `os-ws reset NAME`: the plain settings back to the default. Nothing else in the user file changes;
/// a file left with nothing of its own is removed. False when there was nothing to reset.
pub fn reset(paths: &Paths, name: &str) -> Result<bool, String> {
    if !known(paths, name) {
        return Err(format!("unknown workspace {name}"));
    }
    // The custom logo is a plain setting too.
    let had_logo = logo::remove_logo_in(&paths.logos, name);
    let path = paths.config.join(format!("{name}.toml"));
    if !path.is_file() {
        return Ok(had_logo);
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
    fn icon_and_logo_keys() {
        let mut d = doc("name = \"work\"
");
        set_key(&mut d, "icon", "gamepad-2").unwrap();
        assert_eq!(d["icon"].as_str(), Some("gamepad-2"));
        set_key(&mut d, "icon", "dot").unwrap();
        assert_eq!(d["icon"].as_str(), Some("dot"));
        for bad in ["House", "../x", "a b", "x\"y", &"a".repeat(25)] {
            assert!(set_key(&mut d, "icon", bad).is_err(), "{bad}");
        }
        set_key(&mut d, "logo", "/some/file.svg").unwrap();
        assert_eq!(d["icon"].as_str(), Some("custom"), "a logo file is the custom icon");
        set_key(&mut d, "logo", "").unwrap();
        assert!(!d.contains_key("icon"), "no logo: the default icon again");
        set_key(&mut d, "icon", "code").unwrap();
        set_key(&mut d, "logo", "").unwrap();
        assert_eq!(d["icon"].as_str(), Some("code"), "clearing the logo keeps an icon that is not custom");
        set_key(&mut d, "icon", "").unwrap();
        assert!(!d.contains_key("icon"));
        assert!(reset_keys(&mut doc("name = \"work\"
icon = \"code\"
")), "the icon is a plain setting");
    }

    /// A scratch home: the image's root defaults, an empty config, logos and state.
    fn scratch(tag: &str) -> Paths {
        let root = std::env::temp_dir().join(format!("os-ws-userset-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let defaults = root.join("defaults");
        std::fs::create_dir_all(&defaults).unwrap();
        let etc = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../image/rootfs/etc/os/workspaces");
        for f in ["work.toml", "focus.toml", "fun.toml", "apps.toml"] {
            std::fs::copy(etc.join(f), defaults.join(f)).unwrap();
        }
        Paths {
            home: root.clone(),
            defaults,
            config: root.join("config"),
            state: root.join("state"),
            ctl: root.join("ctl.sock"),
            consent: root.join("consent.json"),
            confirmed_hashes: root.join("confirmed.json"),
            artifacts: root.join("artifacts"),
            mcp: root.join("os-mcp"),
            applications: root.join("applications"),
            attic: root.join("attic"),
            logos: root.join("logos"),
        }
    }

    #[test]
    fn set_writes_the_logo_file_and_reset_removes_it() {
        let p = scratch("logo");
        let svg = p.home.join("leaf.svg");
        std::fs::write(&svg, "<svg viewBox=\"0 0 24 24\"><circle cx=\"12\" cy=\"12\" r=\"8\"/><title>x</title></svg>").unwrap();
        assert!(set(&p, "focus", "icon", "custom").is_err(), "custom needs a logo file first");
        set(&p, "focus", "logo", svg.to_str().unwrap()).unwrap();
        let file = logo::logo_path_in(&p.logos, "focus");
        let kept = std::fs::read_to_string(&file).unwrap();
        assert!(kept.contains("<circle") && !kept.contains("title"), "{kept}");
        let loaded = defs::load_all(&p);
        assert_eq!(loaded.by_name("focus").unwrap().icon, "custom");
        // A bad SVG is refused and changes nothing.
        let bad = p.home.join("bad.svg");
        std::fs::write(&bad, "<svg viewBox=\"0 0 1 1\"><script>x</script></svg>").unwrap();
        assert!(set(&p, "focus", "logo", bad.to_str().unwrap()).unwrap_err().contains("not allowed"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), kept);
        // An icon from the set, then back to the logo file, then the default.
        set(&p, "focus", "icon", "music").unwrap();
        assert_eq!(defs::load_all(&p).by_name("focus").unwrap().icon, "music");
        set(&p, "focus", "icon", "custom").unwrap();
        assert!(reset(&p, "focus").unwrap());
        assert!(!file.exists(), "reset removes the logo");
        assert_eq!(defs::load_all(&p).by_name("focus").unwrap().icon, "target");
        assert!(set(&p, "nope", "icon", "dot").is_err());
        let _ = std::fs::remove_dir_all(&p.home);
    }

    #[test]
    fn home_is_index_one_and_keeps_the_name_work() {
        // The first workspace is Home with the dot, under its old internal name: tiles and user files
        // that say "work" stay on it.
        let p = scratch("home");
        let home = defs::load_all(&p);
        let d = home.by_index(1).unwrap();
        assert_eq!((d.name.as_str(), d.label("en"), d.icon.as_str()), ("work", "Home", "dot"));
        assert!(d.show_global, "Home holds the main tile desktop");
        // An older user file (a rename and a hue from the tab menu) still applies over the new default.
        std::fs::create_dir_all(&p.config).unwrap();
        std::fs::write(p.config.join("work.toml"), "name = \"work\"
label = { en = \"Desk\" }
hue = \"mint\"
").unwrap();
        let loaded = defs::load_all(&p);
        let d = loaded.by_name("work").unwrap();
        assert_eq!((d.index, d.label("en"), d.icon.as_str(), d.hue.as_deref()), (1, "Desk", "dot", Some("mint")));
        assert!(d.confirmed, "plain settings need no review");
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        let _ = std::fs::remove_dir_all(&p.home);
    }

    #[test]
    fn the_type_switches_and_resets_without_losing_anything() {
        let p = scratch("type");
        let focus = |p: &Paths| defs::load_all(p).by_name("focus").cloned().unwrap();
        let home = defs::load_all(&p).by_name("work").cloned().unwrap();
        assert_eq!((home.kind, home.kind_set), (defs::WsType::Tiles, true), "Home is a tile board");
        let f = focus(&p);
        assert_eq!(f.kind, defs::WsType::Apps, "Focus opens its terminal over an empty desktop");
        let apps_before: Vec<String> = f.apps.iter().map(|a| a.app.clone()).collect();
        set(&p, "focus", "type", "tiles").unwrap();
        let t = focus(&p);
        assert_eq!(t.kind, defs::WsType::Tiles);
        assert!(!t.launches_apps());
        assert_eq!((t.policy, t.show_global), (f.policy, f.show_global), "only the key changed");
        assert_eq!(t.apps.iter().map(|a| a.app.clone()).collect::<Vec<_>>(), apps_before, "its apps are kept");
        assert!(t.confirmed, "a plain setting: nothing to review");
        let file = std::fs::read_to_string(p.config.join("focus.toml")).unwrap();
        assert!(file.contains("type = \"tiles\"") && !file.contains("[[apps]]"), "{file}");
        set(&p, "focus", "type", "apps").unwrap();
        assert_eq!(focus(&p).kind, defs::WsType::Apps);
        assert!(set(&p, "focus", "type", "both").is_err());
        set(&p, "focus", "type", "tiles").unwrap();
        assert!(reset(&p, "focus").unwrap());
        assert_eq!(focus(&p).kind, defs::WsType::Apps, "reset: the default's type again");
        assert!(!p.config.join("focus.toml").exists(), "nothing of the user's left");
        let _ = std::fs::remove_dir_all(&p.home);
    }

    #[test]
    fn eject_puts_a_cartridge_on_the_shelf_and_back() {
        let p = scratch("eject");
        set(&p, "fun", "enabled", "false").unwrap();
        let loaded = defs::load_all(&p);
        assert!(loaded.by_name("fun").is_none(), "ejected: not in the bar");
        let saved: Vec<(&str, i64)> = loaded.saved.iter().map(|d| (d.name.as_str(), d.index)).collect();
        assert_eq!(saved, [("fun", 3)], "on the shelf with its own number");
        let dj = crate::sync::defs_json(&loaded, &serde_json::json!({}));
        assert_eq!(dj["saved"][0]["name"], "fun");
        assert_eq!(dj["saved"][0]["index"], 3);
        assert!(dj["workspaces"].as_array().unwrap().iter().all(|w| w["name"] != "fun"));
        assert!(dj["workspaces"][0]["brief"].is_string() && dj["workspaces"][0]["apps"].is_array(), "the card's intent and apps");
        // Its number taken meanwhile: it stays on the shelf.
        std::fs::write(p.config.join("games.toml"), "name = \"games\"
index = 3
").unwrap();
        assert!(set(&p, "fun", "enabled", "true").unwrap_err().contains("games"));
        std::fs::remove_file(p.config.join("games.toml")).unwrap();
        set(&p, "fun", "enabled", "true").unwrap();
        let loaded = defs::load_all(&p);
        assert_eq!(loaded.by_name("fun").map(|d| d.index), Some(3));
        assert!(loaded.saved.is_empty());
        assert!(set_key(&mut doc(""), "enabled", "maybe").is_err());
        let _ = std::fs::remove_dir_all(&p.home);
    }

    #[test]
    fn renumbering_takes_only_a_free_number() {
        let p = scratch("index");
        assert!(set(&p, "fun", "index", "2").unwrap_err().contains("focus"), "2 is focus's");
        assert!(set(&p, "fun", "index", "12").is_err());
        set(&p, "fun", "index", "4").unwrap();
        assert_eq!(last_index("fun"), Some(3), "the windows move from 3");
        assert_eq!(defs::load_all(&p).by_name("fun").map(|d| d.index), Some(4));
        // A new workspace takes the lowest free number: 3 now.
        assert_eq!(defs::lowest_free(&defs::taken_indexes(&p, "new")), Some(3));
        std::fs::create_dir_all(p.proposals_dir()).unwrap();
        std::fs::write(p.proposals_dir().join("taxes.toml"), "name = \"taxes\"
index = 3
").unwrap();
        assert_eq!(defs::lowest_free(&defs::taken_indexes(&p, "new")), Some(5), "a pending proposal holds its number");
        assert_eq!(defs::lowest_free(&defs::taken_indexes(&p, "taxes")), Some(3), "but not against itself");
        let _ = std::fs::remove_dir_all(&p.home);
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
