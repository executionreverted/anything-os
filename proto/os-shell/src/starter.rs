//! Starter workspaces from setup's "What do you do?" (onboard.rs): each intent is a template, expanded
//! locally with no model: an intent workspace definition (its hue, brief and a tile column), a starter
//! desktop of kit tiles on it (os-mcp `render_many` with kit calls) and, for the first one, an example
//! automation that is off ("every weekday at 9 open Work", Settings > Automations). The agent can
//! refine all of it later; the definitions compose only on request, so nothing replaces the starter
//! tiles behind the user's back.
use os_ui::icons::Icon;
use serde_json::{json, Value};
use std::path::Path;

/// At most this many intents become workspaces (the first ones picked).
pub(crate) const MAX_WORKSPACES: usize = 2;

/// Room an intent workspace keeps above its starter tiles: the user's first requests add tiles there
/// (os-mcp refuses a new tile on a full workspace).
const ROOM: usize = 2;

/// A starter tile: a kit, its title and its params (`tr`: the UI is Turkish).
pub(crate) struct Starter {
    pub kit: &'static str,
    pub title: (&'static str, &'static str),
    pub params: fn(bool) -> Value,
}

pub(crate) struct Intent {
    /// The workspace name (also the chip's id).
    pub id: &'static str,
    pub label: (&'static str, &'static str),
    pub icon: Icon,
    /// The definition's icon name (the top bar draws its dot glyph from it).
    pub glyph: &'static str,
    /// Never blue or orange: those are the agent and action role accents.
    pub hue: &'static str,
    /// What the workspace is for, in the agent's words (the definition's brief).
    pub brief: &'static str,
    pub tiles: &'static [Starter],
}

fn none(_: bool) -> Value {
    json!({})
}

fn pomodoro(_: bool) -> Value {
    json!({ "mode": "pomodoro", "minutes": 25 })
}

fn todo(tr: bool) -> Value {
    json!({ "placeholder": if tr { "Yapılacak ekle…" } else { "Add a to-do…" } })
}

fn note(tr: bool) -> Value {
    json!({ "placeholder": if tr { "Bir not yaz…" } else { "Write a note…" } })
}

fn dev_links(_: bool) -> Value {
    json!({ "links": [{ "label": "GitHub", "url": "https://github.com" }, { "label": "DevDocs", "url": "https://devdocs.io" }, { "label": "Stack Overflow", "url": "https://stackoverflow.com" }] })
}

fn design_links(_: bool) -> Value {
    json!({ "links": [{ "label": "Figma", "url": "https://www.figma.com" }, { "label": "Coolors", "url": "https://coolors.co" }, { "label": "Google Fonts", "url": "https://fonts.google.com" }] })
}

fn music_links(_: bool) -> Value {
    json!({ "links": [{ "label": "Bandcamp", "url": "https://bandcamp.com" }, { "label": "SoundCloud", "url": "https://soundcloud.com" }, { "label": "Genius", "url": "https://genius.com" }] })
}

fn game_links(_: bool) -> Value {
    json!({ "links": [{ "label": "Steam", "url": "https://store.steampowered.com" }, { "label": "itch.io", "url": "https://itch.io" }, { "label": "ProtonDB", "url": "https://www.protondb.com" }] })
}

fn board(tr: bool) -> Value {
    json!({ "columns": if tr { ["Fikir", "Yapılıyor", "Bitti"] } else { ["Ideas", "Doing", "Done"] } })
}

fn reading(tr: bool) -> Value {
    json!({ "placeholder": if tr { "Kitap ya da makale…" } else { "A book or an article…" } })
}

fn backlog(tr: bool) -> Value {
    json!({ "placeholder": if tr { "Oynanacak oyun…" } else { "A game to play…" } })
}

fn pages(tr: bool) -> Value {
    json!({ "label": if tr { "Sayfa" } else { "Pages" }, "goal": 3 })
}

fn shopping(tr: bool) -> Value {
    json!({ "placeholder": if tr { "Alışveriş listesine ekle…" } else { "Add to the shopping list…" } })
}

fn budget(_: bool) -> Value {
    json!({})
}

fn chores(tr: bool) -> Value {
    json!({ "habits": if tr { ["Çiçekleri sula", "Çöpü çıkar", "Faturalar"] } else { ["Water the plants", "Take out the trash", "Pay the bills"] } })
}

const fn s(kit: &'static str, en: &'static str, tr: &'static str, params: fn(bool) -> Value) -> Starter {
    Starter { kit, title: (en, tr), params }
}

pub(crate) const INTENTS: [Intent; 8] = [
    Intent {
        id: "work",
        label: ("Work", "İş"),
        icon: Icon::Briefcase,
        glyph: "briefcase",
        hue: "sky",
        brief: "Work: what is on my plate today, a focus timer and quick notes.",
        tiles: &[s("tasks", "Today", "Bugün", todo), s("timer", "Focus", "Odak", pomodoro), s("notes", "Notes", "Notlar", note), s("calculator", "Calculator", "Hesap makinesi", none)],
    },
    Intent {
        id: "study",
        label: ("Study", "Ders"),
        icon: Icon::ScrollText,
        glyph: "scroll-text",
        hue: "mint",
        brief: "Studying: assignments, a pomodoro timer, a reading list and notes.",
        tiles: &[s("tasks", "Assignments", "Ödevler", todo), s("timer", "Pomodoro", "Pomodoro", pomodoro), s("reading", "Reading", "Okuma", reading), s("notes", "Notes", "Notlar", note)],
    },
    Intent {
        id: "code",
        label: ("Code", "Kod"),
        icon: Icon::Code,
        glyph: "code",
        hue: "lilac",
        brief: "Programming: tasks, the machine's load, a focus timer and the docs I use.",
        tiles: &[s("tasks", "Tasks", "Görevler", todo), s("sysmon", "System", "Sistem", none), s("timer", "Focus", "Odak", pomodoro), s("links", "Docs", "Belgeler", dev_links)],
    },
    Intent {
        id: "design",
        label: ("Design", "Tasarım"),
        icon: Icon::Palette,
        glyph: "palette",
        hue: "pink",
        brief: "Design work: a board of ideas, notes and the tools I open.",
        tiles: &[s("kanban", "Board", "Pano", board), s("notes", "Ideas", "Fikirler", note), s("links", "Tools", "Araçlar", design_links)],
    },
    Intent {
        id: "writing",
        label: ("Writing", "Yazı"),
        icon: Icon::FileText,
        glyph: "file-text",
        hue: "stone",
        brief: "Writing: a daily page goal, a timer, notes and what I am reading.",
        tiles: &[s("counter", "Pages today", "Bugünkü sayfa", pages), s("timer", "Sprint", "Sprint", pomodoro), s("notes", "Notes", "Notlar", note), s("reading", "Reading", "Okuma", reading)],
    },
    Intent {
        id: "music",
        label: ("Music", "Müzik"),
        icon: Icon::Music,
        glyph: "music",
        hue: "sky",
        brief: "Music: what is playing, lyrics and ideas, and where I find new music.",
        tiles: &[s("nowplaying", "Now playing", "Çalan", none), s("notes", "Ideas", "Fikirler", note), s("links", "Listen", "Dinle", music_links)],
    },
    Intent {
        id: "games",
        label: ("Gaming", "Oyun"),
        icon: Icon::Gamepad,
        glyph: "gamepad",
        hue: "yellow",
        brief: "Gaming: my backlog, the machine's load while playing and the stores I use.",
        tiles: &[s("reading", "Backlog", "Oynanacaklar", backlog), s("sysmon", "System", "Sistem", none), s("links", "Stores", "Mağazalar", game_links)],
    },
    Intent {
        id: "family",
        label: ("Family", "Aile"),
        icon: Icon::Home,
        glyph: "home",
        hue: "pink",
        brief: "Home and family: the shopping list, the household budget and the chores.",
        tiles: &[s("tasks", "Shopping", "Alışveriş", shopping), s("expenses", "Budget", "Bütçe", budget), s("habits", "Chores", "Ev işleri", chores)],
    },
];

impl Intent {
    pub fn label(&self, tr: bool) -> &'static str {
        if tr {
            self.label.1
        } else {
            self.label.0
        }
    }
}

/// One workspace to write.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WsPlan {
    pub name: String,
    pub index: i64,
    pub label: String,
    pub toml: String,
}

/// Everything setup makes for the picked intents.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Plan {
    pub workspaces: Vec<WsPlan>,
    /// os-mcp render_many arguments (None: no tiles).
    pub tiles: Option<Value>,
    /// The example automation (a rule file's JSON, off).
    pub rule: Option<Value>,
}

/// TOML basic string.
fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The definition of an intent workspace: its hue and brief, a tile column left of the windows, composed
/// only on request (the starter tiles stay until the user or the agent changes them).
pub(crate) fn definition(it: &Intent, index: i64) -> String {
    let hints: Vec<String> = it.tiles.iter().map(|t| q(&format!("{} ({} kit)", t.title.0, t.kit))).collect();
    format!(
        "# Made by first-run setup from \"{label}\"; edit it in Settings > Workspaces.\n\
         name = {name}\nindex = {index}\nlabel = {{ en = {en}, tr = {tr} }}\nicon = {glyph}\nhue = {hue}\nbrief = {brief}\n\
         compose = \"manual\"\nrefresh_ttl = \"daily\"\nbackground_refresh = false\n\n\
         [layout]\nmode = \"tiled\"\ncolumns = [\"tiles:0.3\", \"main:0.7\"]\ndefault_slot = \"main\"\n\n\
         [tiles]\npolicy = \"agent\"\nmax = {max}\nregion = \"tiles\"\nshow_global = false\nweb = false\nhints = [{hints}]\n\n\
         [habits]\nlearn = false\n",
        label = it.label.0,
        name = q(it.id),
        en = q(it.label.0),
        tr = q(it.label.1),
        glyph = q(it.glyph),
        hue = q(it.hue),
        brief = q(it.brief),
        hints = hints.join(", "),
        max = it.tiles.len() + ROOM,
    )
}

/// The plan for the intents picked (indices into INTENTS, in the order picked; only the first
/// MAX_WORKSPACES count). `listed`: the workspaces there are (name, index). An intent whose workspace
/// exists keeps its index; a new one takes the lowest free index from 4 (1-3 are the built-in Work,
/// Focus and Fun), then any free one; with none free it is left out.
pub(crate) fn plan(picked: &[usize], listed: &[(String, i64)], tr: bool) -> Plan {
    let chosen: Vec<&Intent> = picked.iter().filter_map(|i| INTENTS.get(*i)).take(MAX_WORKSPACES).collect();
    let mut taken: Vec<i64> = listed.iter().filter(|(n, _)| !chosen.iter().any(|c| c.id == n)).map(|(_, i)| *i).collect();
    let mut workspaces = Vec::new();
    let mut tiles = Vec::new();
    for it in chosen {
        let own = listed.iter().find(|(n, _)| n == it.id).map(|(_, i)| *i).filter(|i| !taken.contains(i));
        let Some(index) = own.or_else(|| (4..=9).chain(1..=3).find(|i| !taken.contains(i))) else { continue };
        taken.push(index);
        workspaces.push(WsPlan { name: it.id.to_string(), index, label: it.label(tr).to_string(), toml: definition(it, index) });
        for t in it.tiles {
            tiles.push(json!({
                "kit": t.kit,
                "params": (t.params)(tr),
                "id": format!("ws-{}-{}", it.id, t.kit),
                "title": if tr { t.title.1 } else { t.title.0 },
                "workspace": it.id,
            }));
        }
    }
    let rule = workspaces.first().map(|w| {
        json!({
            "id": format!("weekday-{}", w.name),
            "name": if tr { format!("Hafta içi 9'da {} aç", w.label) } else { format!("Open {} on weekdays at 9", w.label) },
            "enabled": false,
            "trigger": { "type": "time", "at": "09:00", "days": "weekdays" },
            "actions": [{ "type": "workspace", "to": w.name }],
            "created_by": "user",
        })
    });
    Plan { workspaces, tiles: (!tiles.is_empty()).then(|| json!({ "tiles": tiles })), rule }
}

/// What applying a plan made.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Made {
    pub workspaces: Vec<String>,
    pub tiles: usize,
    /// The example automation's name (it exists, off).
    pub rule: Option<String>,
}

/// Writes the plan (blocking; run it off the UI thread): the definitions (confirmed, as Settings writes
/// them after a user's choice), `os-ws sync` so the workspaces exist, the starter tiles through os-mcp
/// and the example automation. A rule that exists already (setup run again) is left as it is.
pub(crate) fn apply(plan: &Plan, home: &Path, mcp: &Path) -> Result<Made, String> {
    for w in &plan.workspaces {
        os_wsfiles::write_definition(&w.name, &w.toml, "replaced by first-run setup").map_err(|e| format!("{}: {e}", w.name))?;
    }
    if !plan.workspaces.is_empty() {
        let out = std::process::Command::new(os_wsfiles::os_ws_bin()).arg("sync").stdin(std::process::Stdio::null()).output();
        if !out.as_ref().is_ok_and(|o| o.status.success()) {
            log::warn!("[onboard] os-ws sync did not succeed; the daemon syncs on its next look");
        }
    }
    let mut tiles = 0;
    if let Some(args) = &plan.tiles {
        let out = std::process::Command::new(mcp)
            .args(["tool", "render_many", &args.to_string()])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("os-mcp: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(err.lines().take(3).collect::<Vec<_>>().join(" "));
        }
        tiles = args["tiles"].as_array().map_or(0, Vec::len);
    }
    let rule = match &plan.rule {
        Some(r) => {
            let id = r["id"].as_str().unwrap_or_default();
            match os_rules::store::get(home, id) {
                Some(old) => Some(old.name),
                None => Some(os_rules::store::create(home, r).map_err(|e| e.join("; "))?.name),
            }
        }
        None => None,
    };
    Ok(Made { workspaces: plan.workspaces.iter().map(|w| w.label.clone()).collect(), tiles, rule })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> Vec<(String, i64)> {
        vec![("work".into(), 1), ("focus".into(), 2), ("fun".into(), 3)]
    }

    fn at(id: &str) -> usize {
        INTENTS.iter().position(|i| i.id == id).unwrap()
    }

    #[test]
    fn two_intents_make_two_workspaces_with_their_tiles() {
        let p = plan(&[at("code"), at("work"), at("music")], &defaults(), false);
        let names: Vec<(&str, i64)> = p.workspaces.iter().map(|w| (w.name.as_str(), w.index)).collect();
        // Only the first two count; work keeps its index, code takes the first free one from 4.
        assert_eq!(names, vec![("code", 4), ("work", 1)]);
        let tiles = p.tiles.as_ref().unwrap()["tiles"].as_array().unwrap().clone();
        assert_eq!(tiles.len(), 8, "four kit tiles each, render_many's limit");
        for t in &tiles {
            let ws = t["workspace"].as_str().unwrap();
            assert!(t["id"].as_str().unwrap().starts_with(&format!("ws-{ws}-")), "{t}");
            assert!(t["kit"].is_string() && t["params"].is_object() && !t["title"].as_str().unwrap().is_empty());
        }
        // The same picks always give the same plan (no model, no clock).
        assert_eq!(plan(&[at("code"), at("work")], &defaults(), false), p);
    }

    #[test]
    fn every_intent_is_a_valid_starter() {
        let kits = ["tasks", "timer", "notes", "calculator", "reading", "sysmon", "links", "kanban", "counter", "nowplaying", "expenses", "habits"];
        let ids: Vec<&str> = INTENTS.iter().map(|i| i.id).collect();
        for (k, it) in INTENTS.iter().enumerate() {
            assert!(os_wsfiles::name_ok(it.id) && ids.iter().filter(|i| **i == it.id).count() == 1);
            assert!((3..=4).contains(&it.tiles.len()), "{}: 3-4 starter tiles", it.id);
            assert!(it.tiles.iter().all(|t| kits.contains(&t.kit)), "{}", it.id);
            assert!(os_wsfiles::HUES.contains(&it.hue) && !["blue", "orange"].contains(&it.hue), "{}", it.id);
            let p = plan(&[k], &defaults(), true);
            let form = os_wsfiles::parse_form(&p.workspaces[0].toml).unwrap_or_else(|| panic!("{}: not a definition", it.id));
            assert_eq!(form.hue, it.hue);
            assert_eq!(form.brief, it.brief);
            assert!(p.workspaces[0].toml.contains("compose = \"manual\""));
            assert!(p.workspaces[0].toml.contains(&format!("max = {}", it.tiles.len() + ROOM)), "{}: room for the user's tiles", it.id);
            // Turkish titles and params when the UI is Turkish.
            let first = &p.tiles.unwrap()["tiles"][0];
            assert_eq!(first["title"].as_str(), Some(it.tiles[0].title.1));
        }
    }

    #[test]
    fn the_example_automation_is_off_and_valid() {
        let p = plan(&[at("study")], &defaults(), false);
        let rule = p.rule.unwrap();
        let home = std::env::temp_dir();
        let r = os_rules::model::Rule::parse(&rule, &home).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(!r.enabled);
        assert_eq!(r.name, "Open Study on weekdays at 9");
        assert_eq!(r.actions, vec![os_rules::model::Action::Workspace("study".into())]);
        assert!(plan(&[], &defaults(), false).rule.is_none());
    }

    #[test]
    fn indices_avoid_the_ones_in_use() {
        let mut listed = defaults();
        listed.extend((4..=8).map(|i| (format!("w{i}"), i)));
        let p = plan(&[at("design"), at("family")], &listed, false);
        assert_eq!(p.workspaces.iter().map(|w| w.index).collect::<Vec<_>>(), vec![9]);
        assert_eq!(p.tiles.unwrap()["tiles"].as_array().unwrap().len(), 3, "the left-out workspace gets no tiles");
        assert_eq!(plan(&[], &defaults(), false).tiles, None);
    }
}
