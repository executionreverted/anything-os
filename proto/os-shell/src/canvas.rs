//! Artifact store and the shell's os-genui host.
//! ~/artifacts/<id>/view.json: {"id","title","size":"2x1","spec":{...}}
//! The user's layout (order and sizes) lives in ~/artifacts/.layout.json and wins over the agent's.
//! Component rendering itself lives in os-genui; this file supplies what it needs from the shell.
use crate::menu::{Action, Item};
use crate::Shell;
use gpui::{AnyElement, Context};
use os_genui::{action::Run, FixedMeasure, GenuiHost, ImageCache, ImageState, Lang, Lint, Look, MenuExtra, RunState, Scope, Tier};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

pub struct ArtifactView {
    pub title: String,
    pub size: (u32, u32),
    pub spec: Value,
    /// Optional richer focus view (same element tree as `spec`), shown when the tile is opened.
    pub detail: Option<Value>,
    /// Optional live data source (see datasrc.rs); the OS polls it and binds {{paths}} in the spec.
    pub source: Option<Value>,
    /// Agent-defined context menu items for the tile (see menu.rs).
    pub menu: Option<Value>,
    pub changed_at: Instant,
    /// Tile drawn by the OS itself (no spec; rendered by native.rs).
    pub native: bool,
    /// `"tone": "inverse"`: a light module (#f2f2f2, black ink) for the one or two most important tiles.
    pub inverse: bool,
    modified: SystemTime,
}

pub struct Canvas {
    dir: PathBuf,
    pub views: BTreeMap<String, ArtifactView>,
    /// Display order (newest first). The user can edit it.
    pub order: Vec<String>,
    /// Sizes the user set by hand.
    pub user_sizes: HashMap<String, (u32, u32)>,
    last_scan: Instant,
    /// Number of folder scans so far (the first one reports every artifact on disk as "added").
    pub scans: u64,
    /// Images that Image components show (fetched, processed and cached off the render thread).
    pub images: ImageCache,
}

pub fn parse_size(s: &str) -> (u32, u32) {
    let mut it = s.split('x').filter_map(|n| n.trim().parse::<u32>().ok());
    match (it.next(), it.next()) {
        (Some(w), Some(h)) => (w.clamp(1, 6), h.clamp(1, 3)),
        _ => (2, 1),
    }
}

pub const SIZE_CYCLE: &[(u32, u32)] = &[(1, 1), (2, 1), (2, 2), (3, 1), (3, 2), (1, 2), (4, 2), (6, 1)];

impl Canvas {
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&dir);
        let mut c = Self {
            dir,
            views: BTreeMap::new(),
            order: Vec::new(),
            user_sizes: HashMap::new(),
            last_scan: Instant::now() - std::time::Duration::from_secs(10),
            scans: 0,
            images: ImageCache::for_home(crate::home_dir()),
        };
        c.load_layout();
        for (id, title_key, size) in crate::native::NATIVE {
            c.views.insert(
                id.to_string(),
                ArtifactView {
                    title: crate::i18n::t(title_key).to_string(),
                    size: *size,
                    spec: Value::Null,
                    detail: None,
                    source: None,
                    menu: None,
                    changed_at: Instant::now() - std::time::Duration::from_secs(60),
                    native: true,
                    // The clock is the desktop's anchor: an inverse (light) module by default.
                    inverse: *id == "os-clock",
                    modified: SystemTime::UNIX_EPOCH,
                },
            );
            if !c.order.iter().any(|x| x == id) {
                c.order.push(id.to_string());
            }
        }
        c
    }

    fn layout_path(&self) -> PathBuf {
        self.dir.join(".layout.json")
    }

    fn load_layout(&mut self) {
        let Ok(text) = std::fs::read_to_string(self.layout_path()) else { return };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { return };
        let mut seen = HashSet::new();
        self.order = v["order"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).filter(|id| seen.insert(id.clone())).collect())
            .unwrap_or_default();
        if let Some(m) = v["sizes"].as_object() {
            for (k, s) in m {
                self.user_sizes.insert(k.clone(), parse_size(s.as_str().unwrap_or("2x1")));
            }
        }
    }

    pub fn save_layout(&self) {
        let sizes: serde_json::Map<String, Value> =
            self.user_sizes.iter().map(|(k, (w, h))| (k.clone(), json!(format!("{w}x{h}")))).collect();
        let _ = std::fs::write(self.layout_path(), json!({ "order": self.order, "sizes": sizes }).to_string());
    }

    pub fn size_of(&self, id: &str) -> (u32, u32) {
        self.user_sizes.get(id).copied().or_else(|| self.views.get(id).map(|v| v.size)).unwrap_or((2, 1))
    }

    /// Scans the folder every 500 ms; returns ids that were added. A tile whose image just finished
    /// loading counts as changed, so it is drawn again.
    pub fn scan(&mut self) -> Vec<String> {
        for id in self.images.take_ready() {
            if let Some(v) = self.views.get_mut(&id) {
                v.changed_at = Instant::now();
            }
        }
        if self.last_scan.elapsed().as_millis() < 500 {
            return Vec::new();
        }
        self.last_scan = Instant::now();
        self.scans += 1;
        let mut seen = Vec::new();
        let mut added = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.dir) {
            for e in entries.flatten() {
                let path = e.path().join("view.json");
                let Ok(meta) = std::fs::metadata(&path) else { continue };
                let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                let id = e.file_name().to_string_lossy().into_owned();
                // Native tile ids are reserved: an artifact folder with the same name never replaces them.
                if self.views.get(&id).map_or(false, |v| v.native) {
                    continue;
                }
                seen.push(id.clone());
                if self.views.get(&id).map_or(false, |v| v.modified == modified) {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                for f in os_genui::bind::unknown_filters(&v) {
                    log::warn!("[canvas] {id}: unknown binding filter '{f}'");
                }
                if !self.views.contains_key(&id) {
                    added.push(id.clone());
                }
                self.views.insert(
                    id.clone(),
                    ArtifactView {
                        title: v["title"].as_str().unwrap_or(&id).to_string(),
                        size: parse_size(v["size"].as_str().unwrap_or("2x1")),
                        spec: v["spec"].clone(),
                        detail: v.get("detail").filter(|x| x.is_object()).cloned(),
                        source: v.get("source").filter(|x| x.is_object()).cloned(),
                        menu: v.get("menu").filter(|x| x.is_array()).cloned(),
                        changed_at: Instant::now(),
                        native: false,
                        inverse: v["tone"].as_str() == Some("inverse"),
                        modified,
                    },
                );
            }
        }
        self.views.retain(|id, v| v.native || seen.contains(id));
        // Order: new tiles go to the top; removed ones drop out.
        let before = self.order.clone();
        self.order.retain(|id| self.views.contains_key(id));
        for id in self.views.keys() {
            if !self.order.contains(id) && !added.contains(id) {
                self.order.push(id.clone());
            }
        }
        // On startup every artifact on disk looks "added"; don't duplicate ids already in the saved layout.
        for id in added.iter().rev() {
            if !self.order.contains(id) {
                self.order.insert(0, id.clone());
            }
        }
        if self.order != before {
            self.save_layout();
        }
        added
    }

    pub fn remove(&mut self, id: &str) {
        if self.views.get(id).map_or(false, |v| v.native) {
            return; // native tiles can't be deleted (they may become hideable later)
        }
        // Never deleted outright: the tile goes to the attic (purged after a few days).
        if let Err(e) = crate::attic::discard(&self.dir.join(id), "removed from the desktop by the user") {
            log::warn!("[attic] {id}: {e}");
            let _ = std::fs::remove_file(self.dir.join(id).join("view.json"));
        }
        self.views.remove(id);
        self.order.retain(|x| x != id);
        self.save_layout();
    }
}

pub use os_genui::{Est, Palette};

/// Text metrics for layout estimates outside a frame (close to Inter and JetBrains Mono).
const MEASURE: FixedMeasure = FixedMeasure { sans_em: 0.52, mono_em: 0.65 };

/// Estimated height of an element tree at `width`, and whether the compact rendering clips it.
pub fn estimate(el: &Value, width: f32, compact: bool) -> Est {
    os_genui::estimate(el, width, compact, &MEASURE)
}

/// The UI language as the renderer and the binding filters see it.
pub(crate) fn genui_lang() -> Lang {
    match crate::i18n::lang() {
        crate::i18n::Lang::Tr => Lang::Tr,
        _ => Lang::En,
    }
}

/// The prompt a list item asks when the user wants to know more about it.
fn tell_more(text: &str) -> String {
    format!("Tell me more about this (use a tile if useful): {text}")
}

/// How long a changed dot-matrix number stays marked: a 450 ms white flash on Full, one 120 ms
/// dot-off step on Lean.
fn fresh_ms(tier: Tier) -> u128 {
    match tier {
        Tier::Full => 450,
        Tier::Lean => 120,
    }
}

impl GenuiHost for Shell {
    fn body(&self) -> (f32, f32) {
        self.desk.body.get()
    }

    fn set_body(&self, body: (f32, f32)) {
        self.desk.body.set(body);
    }

    /// Previous value of a dot-matrix number while its change is still "fresh", else None.
    /// A fresh change keeps the desktop drawing until the flash is over.
    fn changed_prev(&self, key: &str, value: &str) -> Option<String> {
        let mut memory = self.desk.dot_memory.borrow_mut();
        let now = Instant::now();
        let Some(entry) = memory.get_mut(key) else {
            memory.insert(key.to_string(), (value.to_string(), None, now));
            return None;
        };
        if entry.0 != value {
            entry.1 = Some(std::mem::replace(&mut entry.0, value.to_string()));
            entry.2 = now;
        }
        let prev = if entry.2.elapsed().as_millis() < fresh_ms(self.tier()) { entry.1.clone() } else { None };
        if prev.is_some() {
            self.desk.flash_live.set(true);
        }
        prev
    }

    fn on_prompt(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.user_prompt(prompt);
        cx.notify();
    }

    fn on_run(&mut self, artifact: String, key: String, run: Run, cx: &mut Context<Self>) {
        self.actions.start(artifact, key, run);
        cx.notify();
    }

    fn run_state(&self, key: &str) -> RunState {
        self.actions.state(key)
    }

    fn on_item(&mut self, text: String, cx: &mut Context<Self>) {
        self.user_prompt(tell_more(&text));
        cx.notify();
    }

    fn on_menu(&mut self, menu: MenuExtra) {
        let items = match menu {
            MenuExtra::Spec(v) => crate::menu::from_json(&v),
            MenuExtra::Item(text) => vec![
                Item::new(crate::i18n::t("m_tell_more"), Action::Prompt(tell_more(&text))),
                Item::new(crate::i18n::t("m_copy"), Action::Copy(text)),
            ],
        };
        if items.is_empty() {
            return;
        }
        self.desk.menu_extra.extend(items);
        self.desk.menu_extra.push(Item::sep());
    }

    fn image_path(&self, artifact: &str, src: &str, look: Look) -> ImageState {
        self.canvas.images.get_look(artifact, &self.canvas.dir.join(artifact), src, look)
    }

    fn lint(&self, lint: Lint) {
        log::debug!("[genui] {lint}");
    }

    fn tier(&self) -> Tier {
        os_ui::look::look().tier
    }
}

impl Shell {
    /// Tiles whose fast data sources may poll now (see datasrc.rs).
    pub(crate) fn visible_tiles(&self) -> HashSet<String> {
        self.desk.on_screen(self.running.desktop_covered())
    }

    /// The tile's spec with live data and the clock bound in. Every tile binds, so `{{clock|...}}`
    /// works without a source; the desktop redraws each second, which turns the minute over.
    pub(crate) fn bound_spec(&self, id: &str) -> Value {
        let Some(view) = self.canvas.views.get(id) else { return Value::Null };
        crate::datasrc::bind(&view.spec, self.source_data(id))
    }

    /// The tile's focus view (`detail`) with live data and the clock bound in, if it has one.
    pub(crate) fn bound_detail(&self, id: &str) -> Option<Value> {
        let detail = self.canvas.views.get(id)?.detail.as_ref()?;
        Some(crate::datasrc::bind(detail, self.source_data(id)))
    }

    /// The latest data of a tile's source (None without a source or before the first fetch).
    fn source_data(&self, id: &str) -> Option<&Value> {
        self.canvas.views.get(id)?.source.as_ref()?;
        self.sources.states.get(id)?.data.as_ref()
    }

    /// Health of a data-bound tile: (error, stale). Stale = no good data for 3x its refresh interval.
    pub(crate) fn source_health(&self, id: &str) -> (bool, bool) {
        let Some(src) = self.canvas.views.get(id).and_then(|v| v.source.as_ref()) else { return (false, false) };
        let Some(st) = self.sources.states.get(id) else { return (false, false) };
        (st.error.is_some(), crate::datasrc::is_stale(st, src))
    }

    /// Status of a data-bound tile: ("5M", false) or (SOURCE ERROR, true). None for plain tiles.
    pub(crate) fn source_status(&self, id: &str) -> Option<(String, bool)> {
        self.canvas.views.get(id)?.source.as_ref()?;
        let st = self.sources.states.get(id)?;
        if st.error.is_some() {
            return Some((crate::i18n::t("source_error").to_string(), true));
        }
        st.last_ok.map(|t| (crate::i18n::tf("updated_ago", &crate::datasrc::ago(t)), false))
    }

    /// Renders a tile body (`path` = the tile id) or a focus view (`path` = "x-<id>") through os-genui.
    /// `compact`: inside a tile (text is clamped); `pal`: the module's ink and paper.
    pub(crate) fn render_el(&self, el: &Value, path: &str, compact: bool, pal: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let artifact = path.strip_prefix("x-").unwrap_or(path);
        let scope = Scope { artifact, compact, pal: *pal, lang: genui_lang() };
        os_genui::render_spec(self, el, path, &scope, cx)
    }
}
