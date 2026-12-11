//! Starter workspaces from setup's "What do you do?" (onboard.rs): each intent is a template, expanded
//! locally with no model: an intent workspace definition (its hue and brief), a starter
//! desktop of kit tiles on it (os-mcp `render_many` with kit calls) and, for the first one, an example
//! automation that is off ("every weekday at 9 open Work", Settings > Automations). The agent can
//! refine all of it later; the definitions compose only on request, so nothing replaces the starter
//! tiles behind the user's back.
//!
//! Setup's "Your workspaces" step edits the result before anything is written (`Draft`): Home (workspace
//! 1, the main desktop, the round dot), the picked intents and workspaces the user adds, each with its
//! name, logo, hue and type (tiles or apps, wstype.rs). Home changes go through `os-ws set`; the others
//! are new definitions.
use crate::wstype::WsType;
use os_ui::icons::Icon;
use serde_json::{json, Value};
use std::path::Path;

/// At most this many intents become workspaces (the first ones picked).
pub(crate) const MAX_WORKSPACES: usize = 2;
/// Home's internal name: workspace 1 keeps the name it had since the first release, so tiles, user
/// files and automations that say "work" stay on Home (image/rootfs/etc/os/workspaces/work.toml).
pub(crate) const HOME: &str = "work";
/// Home's logo and hue in the image.
pub(crate) const HOME_LOGO: &str = os_wsfiles::logo::DOT;
pub(crate) const HOME_HUE: &str = "stone";
/// Rows the workspaces step holds at most: Home and five more (Focus and Fun keep 2 and 3).
pub(crate) const MAX_ROWS: usize = 6;
/// Hues a workspace takes in setup: never blue or orange, the agent and action role accents.
pub(crate) const PICK_HUES: &[&str] = &["yellow", "sky", "mint", "pink", "lilac", "stone"];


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
    // Not "work": that is Home's internal name (HOME).
    Intent {
        id: "office",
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

/// One workspace's definition text.
struct DefText<'a> {
    name: &'a str,
    index: i64,
    en: &'a str,
    tr: &'a str,
    icon: &'a str,
    hue: Option<&'a str>,
    brief: &'a str,
    hints: Vec<String>,
    kind: WsType,
    /// Where it came from, for the comment on top.
    from: &'a str,
}

impl DefText<'_> {
    /// Its hue and brief, its tiles under the windows, composed only on request (the starter tiles stay
    /// until the user or the agent changes them).
    fn text(&self) -> String {
        let hints: Vec<String> = self.hints.iter().map(|h| q(h)).collect();
        format!(
            "# Made by first-run setup from \"{from}\"; edit it in Settings > Workspaces.\n\
             name = {name}\nindex = {index}\nlabel = {{ en = {en}, tr = {tr} }}\nicon = {icon}\n{hue}type = {kind}\nbrief = {brief}\n\
             compose = \"manual\"\nrefresh_ttl = \"daily\"\nbackground_refresh = false\n\n\
             [layout]\nmode = \"tiled\"\ncolumns = [\"main:1\"]\ndefault_slot = \"main\"\n\n\
             [tiles]\npolicy = \"agent\"\ncompose_hint = {hint}\nshow_global = false\nweb = false\nhints = [{hints}]\n\n\
             [habits]\nlearn = false\n",
            from = self.from.replace('"', ""),
            name = q(self.name),
            index = self.index,
            en = q(self.en),
            tr = q(self.tr),
            icon = q(self.icon),
            hue = self.hue.map(|h| format!("hue = {}\n", q(h))).unwrap_or_default(),
            kind = q(self.kind.key()),
            brief = q(self.brief),
            hints = hints.join(", "),
            // Only how many the agent makes by itself: a workspace takes any number of tiles.
            hint = self.hints.len(),
        )
    }
}

fn intent_def(it: &Intent, index: i64, d: &Draft) -> String {
    let (en, tr) = if d.renamed { (d.label.as_str(), d.label.as_str()) } else { (it.label.0, it.label.1) };
    DefText {
        name: it.id,
        index,
        en,
        tr,
        icon: &d.logo,
        hue: d.hue.as_deref(),
        brief: it.brief,
        hints: it.tiles.iter().map(|t| format!("{} ({} kit)", t.title.0, t.kit)).collect(),
        kind: d.kind,
        from: it.label.0,
    }
    .text()
}

/// Where a row of the workspaces step comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Origin {
    /// Workspace 1 (`HOME`): changed with `os-ws set`, never removed.
    Home,
    /// A picked intent (an index into INTENTS).
    Intent(usize),
    /// One the user added.
    Own,
}

/// A workspace as the workspaces step edits it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Draft {
    pub origin: Origin,
    /// Its name in the UI language.
    pub label: String,
    /// The user typed the name (it then stands in both languages).
    pub renamed: bool,
    /// `dot` or a Lucide name (os-wsfiles logo.rs LOGOS).
    pub logo: String,
    pub hue: Option<String>,
    /// A tile board (the starter tiles show) or an app workspace (its apps open, no tiles).
    pub kind: WsType,
}

/// Home as defs.json has it now: its label in the UI language, its icon, hue and type.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HomeNow {
    pub label: String,
    pub icon: String,
    pub hue: Option<String>,
    pub kind: WsType,
}

impl Draft {
    fn of_intent(i: usize, tr: bool) -> Draft {
        let it = &INTENTS[i];
        Draft { origin: Origin::Intent(i), label: it.label(tr).to_string(), renamed: false, logo: it.glyph.to_string(), hue: Some(it.hue.to_string()), kind: WsType::Tiles }
    }

    fn home(now: Option<&HomeNow>, tr: bool) -> Draft {
        match now {
            Some(h) => Draft { origin: Origin::Home, label: h.label.clone(), renamed: false, logo: if h.icon.is_empty() { HOME_LOGO.into() } else { h.icon.clone() }, hue: h.hue.clone(), kind: h.kind },
            None => Draft { origin: Origin::Home, label: if tr { "Ev" } else { "Home" }.into(), renamed: false, logo: HOME_LOGO.into(), hue: Some(HOME_HUE.into()), kind: WsType::Tiles },
        }
    }

    /// Types into its name (`None`: one character back; `Some("")`: cleared).
    pub fn edit(&mut self, typed: Option<&str>) {
        if !self.renamed {
            self.renamed = true;
        }
        match typed {
            None => {
                self.label.pop();
            }
            Some("") => self.label.clear(),
            Some(t) => {
                for c in t.chars().filter(|c| !c.is_control()) {
                    if self.label.chars().count() < 32 {
                        self.label.push(c);
                    }
                }
            }
        }
    }

    /// The next (or previous) logo of the pick list.
    pub fn cycle_logo(&mut self, step: isize) {
        let all = os_wsfiles::logo::LOGOS;
        let at = all.iter().position(|l| *l == self.logo);
        let n = all.len() as isize;
        let next = match at {
            Some(i) => (i as isize + step).rem_euclid(n),
            None => 0,
        };
        self.logo = all[next as usize].to_string();
    }

    /// Tiles to apps and back.
    pub fn toggle_kind(&mut self) {
        self.kind = self.kind.other();
    }

    /// The next hue (after the last one: none, neutral).
    pub fn cycle_hue(&mut self) {
        let at = self.hue.as_deref().and_then(|h| PICK_HUES.iter().position(|p| *p == h));
        self.hue = match at {
            Some(i) if i + 1 < PICK_HUES.len() => Some(PICK_HUES[i + 1].to_string()),
            Some(_) => None,
            None => Some(PICK_HUES[0].to_string()),
        };
    }
}

/// The rows for the picked intents: Home first, then the intents in the order picked, then the user's
/// own; rows already edited keep their edits, intents no longer picked go.
pub(crate) fn sync_drafts(drafts: &mut Vec<Draft>, picked: &[usize], home: Option<&HomeNow>, tr: bool) {
    if drafts.first().map(|d| d.origin) != Some(Origin::Home) {
        drafts.retain(|d| d.origin != Origin::Home);
        drafts.insert(0, Draft::home(home, tr));
    }
    drafts.retain(|d| !matches!(d.origin, Origin::Intent(i) if !picked.contains(&i)));
    let mut at = 1;
    for &i in picked.iter().take(MAX_WORKSPACES) {
        match drafts.iter().position(|d| d.origin == Origin::Intent(i)) {
            Some(p) => {
                let d = drafts.remove(p);
                drafts.insert(at, d);
            }
            None if INTENTS.get(i).is_some() => drafts.insert(at, Draft::of_intent(i, tr)),
            None => continue,
        }
        at += 1;
    }
    drafts.truncate(MAX_ROWS);
}

/// Adds a workspace of the user's own named `label`, with a logo and a hue no other row uses. Its row,
/// or None when the step is full.
pub(crate) fn add_own(drafts: &mut Vec<Draft>, label: String) -> Option<usize> {
    if drafts.len() >= MAX_ROWS {
        return None;
    }
    let logo = os_wsfiles::logo::LOGOS.iter().skip(1).find(|l| !drafts.iter().any(|d| d.logo == **l)).unwrap_or(&"star");
    let hue = PICK_HUES.iter().find(|h| !drafts.iter().any(|d| d.hue.as_deref() == Some(**h))).unwrap_or(&PICK_HUES[0]);
    drafts.push(Draft { origin: Origin::Own, label, renamed: true, logo: logo.to_string(), hue: Some(hue.to_string()), kind: WsType::Tiles });
    Some(drafts.len() - 1)
}

/// Removes row `i` (never Home). Its origin, so a removed intent is unpicked too.
pub(crate) fn remove(drafts: &mut Vec<Draft>, i: usize) -> Option<Origin> {
    (drafts.get(i)?.origin != Origin::Home).then(|| drafts.remove(i).origin)
}

/// A workspace name for a label: ASCII, lowercase, words joined by '-', unique among `taken`.
pub(crate) fn slug(label: &str, taken: &[String]) -> String {
    let mut s = String::new();
    for c in label.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'ı' => 'i',
            'ş' => 's',
            'ğ' => 'g',
            'ü' | 'û' => 'u',
            'ö' => 'o',
            'ç' => 'c',
            'â' | 'à' | 'á' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'í' => 'i',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if (c.is_whitespace() || c.is_ascii_punctuation()) && !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
    }
    let mut base: String = s.trim_matches('-').chars().take(20).collect();
    base = base.trim_end_matches('-').to_string();
    if !base.starts_with(|c: char| c.is_ascii_lowercase()) || base == "all" {
        base = if base.is_empty() { "space".into() } else { format!("ws-{base}").chars().take(20).collect() };
    }
    let mut name = base.clone();
    let mut n = 2;
    while taken.contains(&name) || !os_wsfiles::name_ok(&name) {
        name = format!("{base}-{n}");
        n += 1;
    }
    name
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
    /// `os-ws` argv for Home's changes (`set work KEY VALUE`).
    pub sets: Vec<Vec<String>>,
    /// os-mcp render_many arguments (None: no tiles).
    pub tiles: Option<Value>,
    /// The example automation (a rule file's JSON, off).
    pub rule: Option<Value>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.workspaces.is_empty() && self.sets.is_empty()
    }
}

/// TOML basic string.
fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The plan for the intents picked (indices into INTENTS, in the order picked; only the first
/// MAX_WORKSPACES count), as the template has them.
pub(crate) fn plan(picked: &[usize], listed: &[(String, i64)], tr: bool) -> Plan {
    let mut drafts = Vec::new();
    sync_drafts(&mut drafts, picked, None, tr);
    plan_drafts(&drafts, listed, None, tr)
}

/// The plan for the workspaces step's rows. `listed`: the workspaces there are (name, index). An intent
/// whose workspace exists keeps its index; a new one takes the lowest free index from 4 (1-3 are the
/// built-in Home, Focus and Fun), then any free one; with none free it is left out. Home's changes
/// against `home` (what defs.json says now; None: the image's) become `os-ws set` calls.
pub(crate) fn plan_drafts(drafts: &[Draft], listed: &[(String, i64)], home: Option<&HomeNow>, tr: bool) -> Plan {
    let intents: Vec<(&Intent, &Draft)> = drafts.iter().filter_map(|d| match d.origin {
        Origin::Intent(i) => INTENTS.get(i).map(|it| (it, d)),
        _ => None,
    }).collect();
    let mut names: Vec<String> = listed.iter().map(|(n, _)| n.clone()).chain(intents.iter().map(|(it, _)| it.id.to_string())).collect();
    let mut taken: Vec<i64> = listed.iter().filter(|(n, _)| !intents.iter().any(|(c, _)| c.id == n)).map(|(_, i)| *i).collect();
    fn free_index(own: Option<i64>, taken: &mut Vec<i64>) -> Option<i64> {
        let index = own.filter(|i| !taken.contains(i)).or_else(|| (4..=9).chain(1..=3).find(|i| !taken.contains(i)))?;
        taken.push(index);
        Some(index)
    }
    let mut workspaces = Vec::new();
    let mut tiles = Vec::new();
    let mut sets = Vec::new();
    for d in drafts {
        match d.origin {
            Origin::Home => {
                let now = home.cloned().unwrap_or_else(|| HomeNow { label: Draft::home(None, tr).label, icon: HOME_LOGO.into(), hue: Some(HOME_HUE.into()), kind: WsType::Tiles });
                let mut set = |k: &str, v: &str| sets.push(vec!["set".to_string(), HOME.to_string(), k.to_string(), v.to_string()]);
                let label = d.label.trim();
                if d.renamed && !label.is_empty() && label != now.label {
                    set("label.en", label);
                    set("label.tr", label);
                }
                if d.logo != now.icon && !(now.icon.is_empty() && d.logo == HOME_LOGO) {
                    set("icon", &d.logo);
                }
                if d.hue != now.hue {
                    set("hue", d.hue.as_deref().unwrap_or(""));
                }
                if d.kind != now.kind {
                    set("type", d.kind.key());
                }
            }
            Origin::Intent(i) => {
                let Some(it) = INTENTS.get(i) else { continue };
                let own = listed.iter().find(|(n, _)| n == it.id).map(|(_, i)| *i);
                let Some(index) = free_index(own, &mut taken) else { continue };
                let label = if d.renamed && !d.label.trim().is_empty() { d.label.trim().to_string() } else { it.label(tr).to_string() };
                let d = Draft { label: label.clone(), renamed: d.renamed && !d.label.trim().is_empty(), ..d.clone() };
                workspaces.push(WsPlan { name: it.id.to_string(), index, label, toml: intent_def(it, index, &d) });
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
            Origin::Own => {
                let label = d.label.trim();
                if label.is_empty() {
                    continue;
                }
                let name = slug(label, &names);
                let Some(index) = free_index(None, &mut taken) else { continue };
                names.push(name.clone());
                let toml = DefText { name: &name, index, en: label, tr: label, icon: &d.logo, hue: d.hue.as_deref(), brief: "", hints: Vec::new(), kind: d.kind, from: label }.text();
                workspaces.push(WsPlan { name, index, label: label.to_string(), toml });
            }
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
    Plan { workspaces, sets, tiles: (!tiles.is_empty()).then(|| json!({ "tiles": tiles })), rule }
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
/// them after a user's choice), `os-ws sync` so the workspaces exist, Home's changes (`os-ws set`), the
/// starter tiles through os-mcp and the example automation. A rule that exists already (setup run
/// again) is left as it is.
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
    for argv in &plan.sets {
        let out = std::process::Command::new(os_wsfiles::os_ws_bin()).args(argv).stdin(std::process::Stdio::null()).output().map_err(|e| format!("os-ws: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(err.lines().next().unwrap_or("os-ws set failed").to_string());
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

/// Home's starter (work.toml's `fresh` seeds: clock, CPU, the welcome note, the guide) waits for setup:
/// when setup ends, os-mcp places it in the language setup chose (`lang`), and only on a fresh desktop.
/// Off the UI thread; os-mcp keeps its own ledger, so running it again places nothing twice.
pub(crate) fn seed_home(mcp: std::path::PathBuf, lang: &'static str) {
    std::thread::spawn(move || {
        let out = std::process::Command::new(&mcp)
            .args(["seed-tiles", "--defs"])
            .arg(os_wsfiles::defs_json_path())
            .env("OS_LANG", lang)
            .stdin(std::process::Stdio::null())
            .output();
        match out {
            Ok(o) if o.status.success() => log::info!("[onboard] {}", String::from_utf8_lossy(&o.stdout).trim().replace('\n', "; ")),
            Ok(o) => log::warn!("[onboard] os-mcp seed-tiles: {}", String::from_utf8_lossy(&o.stderr).trim()),
            Err(e) => log::warn!("[onboard] os-mcp seed-tiles: {e}"),
        }
    });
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
        let mut listed = defaults();
        listed.push(("office".into(), 6));
        let p = plan(&[at("code"), at("office"), at("music")], &listed, false);
        let names: Vec<(&str, i64)> = p.workspaces.iter().map(|w| (w.name.as_str(), w.index)).collect();
        // Only the first two count; office keeps its index, code takes the first free one from 4.
        assert_eq!(names, vec![("code", 4), ("office", 6)]);
        assert!(p.sets.is_empty(), "Home is left as it is");
        let tiles = p.tiles.as_ref().unwrap()["tiles"].as_array().unwrap().clone();
        assert_eq!(tiles.len(), 8, "four kit tiles each, render_many's limit");
        for t in &tiles {
            let ws = t["workspace"].as_str().unwrap();
            assert!(t["id"].as_str().unwrap().starts_with(&format!("ws-{ws}-")), "{t}");
            assert!(t["kit"].is_string() && t["params"].is_object() && !t["title"].as_str().unwrap().is_empty());
        }
        // The same picks always give the same plan (no model, no clock).
        assert_eq!(plan(&[at("code"), at("office")], &listed, false), p);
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
            assert!(p.workspaces[0].toml.contains(&format!("compose_hint = {}", it.tiles.len())), "{}: a hint, not a cap", it.id);
            assert!(!p.workspaces[0].toml.contains("max ="), "{}: no tile limit", it.id);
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
    fn no_intent_takes_over_home() {
        // The Work intent is its own workspace: Home (workspace 1, "work") stays Home.
        assert!(INTENTS.iter().all(|i| i.id != HOME));
        let p = plan(&[at("office")], &defaults(), false);
        assert_eq!(p.workspaces.iter().map(|w| (w.name.as_str(), w.index)).collect::<Vec<_>>(), vec![("office", 4)]);
        assert!(p.workspaces.iter().all(|w| w.index != 1));
    }

    #[test]
    fn each_row_takes_a_type() {
        let mut d = Vec::new();
        sync_drafts(&mut d, &[at("code")], Some(&home_now()), false);
        add_own(&mut d, "Garden".into()).unwrap();
        assert!(d.iter().all(|r| r.kind == WsType::Tiles), "Home, the picks and new rows start as tile boards");
        let p = plan_drafts(&d, &defaults(), Some(&home_now()), false);
        assert!(p.sets.is_empty(), "Home unchanged: nothing to set");
        assert!(p.workspaces.iter().all(|w| w.toml.contains("type = \"tiles\"")));
        // Toggled: Home through `os-ws set`, the others in their definition.
        for r in d.iter_mut() {
            r.toggle_kind();
        }
        let p = plan_drafts(&d, &defaults(), Some(&home_now()), false);
        assert_eq!(p.sets, vec![vec!["set".to_string(), HOME.into(), "type".into(), "apps".into()]]);
        assert!(p.workspaces.iter().all(|w| w.toml.contains("type = \"apps\"")), "{:?}", p.workspaces);
        // Home already an app workspace in defs.json: its row starts so, and keeping it sets nothing.
        let apps_home = HomeNow { kind: WsType::Apps, ..home_now() };
        let mut d = Vec::new();
        sync_drafts(&mut d, &[], Some(&apps_home), false);
        assert_eq!(d[0].kind, WsType::Apps);
        assert!(plan_drafts(&d, &defaults(), Some(&apps_home), false).sets.is_empty());
    }

    fn home_now() -> HomeNow {
        HomeNow { label: "Home".into(), icon: "dot".into(), hue: Some("stone".into()), kind: WsType::Tiles }
    }

    #[test]
    fn the_workspaces_step_starts_with_home_and_the_picks() {
        let mut d = Vec::new();
        sync_drafts(&mut d, &[at("code"), at("music")], Some(&home_now()), false);
        let origins: Vec<Origin> = d.iter().map(|d| d.origin).collect();
        assert_eq!(origins, vec![Origin::Home, Origin::Intent(at("code")), Origin::Intent(at("music"))]);
        assert_eq!((d[0].label.as_str(), d[0].logo.as_str()), ("Home", "dot"));
        assert_eq!((d[1].label.as_str(), d[1].logo.as_str(), d[1].hue.as_deref()), ("Code", "code", Some("lilac")));
        // Edits stay when the picks change; an unpicked intent goes; Home is never removed.
        d[1].edit(Some("!"));
        add_own(&mut d, "Garden".into()).unwrap();
        sync_drafts(&mut d, &[at("code")], Some(&home_now()), false);
        assert_eq!(d.iter().map(|d| d.label.as_str()).collect::<Vec<_>>(), vec!["Home", "Code!", "Garden"]);
        assert_eq!(remove(&mut d, 0), None);
        assert_eq!(remove(&mut d, 1), Some(Origin::Intent(at("code"))));
        assert_eq!(d.len(), 2);
        // At most MAX_ROWS.
        while add_own(&mut d, "x".into()).is_some() {}
        assert_eq!(d.len(), MAX_ROWS);
        // Added rows take logos and hues no other row uses.
        let hues: Vec<_> = d.iter().skip(1).map(|d| d.hue.clone()).collect();
        let mut uniq = hues.clone();
        uniq.dedup();
        assert_eq!(hues.len(), uniq.len(), "{hues:?}");
        assert!(d.iter().skip(1).all(|r| r.logo != "dot"));
    }

    #[test]
    fn logos_and_hues_cycle_through_the_pick_lists() {
        let mut d = Draft::home(None, false);
        assert_eq!(d.logo, "dot");
        d.cycle_logo(1);
        assert_eq!(d.logo, os_wsfiles::logo::LOGOS[1]);
        d.cycle_logo(-2);
        assert_eq!(d.logo, *os_wsfiles::logo::LOGOS.last().unwrap(), "wraps around");
        d.logo = "custom".into();
        d.cycle_logo(1);
        assert_eq!(d.logo, "dot", "an icon off the list starts the list");
        d.hue = None;
        let mut seen = Vec::new();
        for _ in 0..=PICK_HUES.len() {
            d.cycle_hue();
            seen.push(d.hue.clone());
        }
        assert_eq!(seen.last().unwrap(), &None, "after the last hue: neutral");
        assert!(seen.iter().flatten().all(|h| os_wsfiles::HUES.contains(&h.as_str()) && h != "blue" && h != "orange"));
        d.edit(None);
        d.edit(Some(""));
        d.edit(Some(&"x".repeat(40)));
        assert_eq!(d.label.chars().count(), 32);
    }

    #[test]
    fn home_changes_are_os_ws_sets_and_the_rest_are_definitions() {
        let tr = false;
        let mut d = Vec::new();
        sync_drafts(&mut d, &[at("study")], Some(&home_now()), tr);
        // Nothing edited: nothing for Home.
        assert!(plan_drafts(&d, &defaults(), Some(&home_now()), tr).sets.is_empty());
        d[0].edit(Some("!"));
        d[0].logo = "house".into();
        d[0].hue = None;
        d[1].label = "School".into();
        d[1].renamed = true;
        d[1].logo = "star".into();
        d[1].hue = Some("pink".into());
        add_own(&mut d, "Çiçek Bahçesi".into()).unwrap();
        let p = plan_drafts(&d, &defaults(), Some(&home_now()), tr);
        let set = |k: &str, v: &str| vec!["set".to_string(), "work".into(), k.into(), v.into()];
        assert_eq!(p.sets, vec![set("label.en", "Home!"), set("label.tr", "Home!"), set("icon", "house"), set("hue", "")]);
        assert_eq!(p.workspaces.iter().map(|w| (w.name.as_str(), w.index)).collect::<Vec<_>>(), vec![("study", 4), ("cicek-bahcesi", 5)]);
        // The user's name, logo and hue are in the definitions, which os-ws reads.
        let study = os_wsfiles::parse_form(&p.workspaces[0].toml).unwrap();
        assert_eq!((study.label_en.as_str(), study.label_tr.as_str(), study.hue.as_str()), ("School", "School", "pink"));
        assert!(p.workspaces[0].toml.contains("icon = \"star\""));
        let own = os_wsfiles::parse_form(&p.workspaces[1].toml).unwrap();
        assert_eq!((own.label_en.as_str(), own.brief.as_str()), ("Çiçek Bahçesi", ""));
        assert!(p.workspaces[1].toml.contains("name = \"cicek-bahcesi\"") && p.workspaces[1].toml.contains("compose_hint = 0"));
        // Tiles only for the intent; the example automation for the first workspace made.
        assert!(p.tiles.unwrap()["tiles"].as_array().unwrap().iter().all(|t| t["workspace"] == "study"));
        assert_eq!(p.rule.unwrap()["actions"][0]["to"], "study");
        // A Home that is only Home: an empty plan, nothing to write.
        let mut only = Vec::new();
        sync_drafts(&mut only, &[], Some(&home_now()), tr);
        assert!(plan_drafts(&only, &defaults(), Some(&home_now()), tr).is_empty());
    }

    #[test]
    fn names_for_labels() {
        let none: Vec<String> = Vec::new();
        assert_eq!(slug("Garden", &none), "garden");
        assert_eq!(slug("  Deep   work!! ", &none), "deep-work");
        assert_eq!(slug("İş Yeri", &none), "is-yeri");
        assert_eq!(slug("3D", &none), "ws-3d");
        assert_eq!(slug("✨", &none), "space");
        assert_eq!(slug("all", &none), "ws-all");
        assert_eq!(slug("garden", &["garden".into(), "garden-2".into()]), "garden-3");
        for l in ["a very long workspace name indeed", "ÖÇŞĞÜİ", "--", "Work"] {
            assert!(os_wsfiles::name_ok(&slug(l, &none)), "{l}");
        }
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
