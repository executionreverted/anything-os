//! Artifact store and component rendering.
//! ~/artifacts/<id>/view.json: {"id","title","size":"2x1","spec":{...}}
//! The user's layout (order and sizes) lives in ~/artifacts/.layout.json and wins over the agent's.
use crate::i18n::Upper;
use crate::{dotmatrix, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton};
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

    /// Scans the folder every 500 ms; returns ids that were added.
    pub fn scan(&mut self) -> Vec<String> {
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

/// Ink and paper for one module. Dark tiles are the default; inverse tiles are light with black ink.
/// Red is not part of the palette: it stays the same everywhere and only carries meaning.
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: gpui::Rgba,
    pub fg: gpui::Rgba,
    pub muted: gpui::Rgba,
    pub faint: gpui::Rgba,
    /// Unlit matrix dots.
    pub off: gpui::Rgba,
    /// Lit matrix dots (drops to `muted` when the tile's data is stale).
    pub dot: gpui::Rgba,
    pub edge: gpui::Rgba,
    pub edge_lit: gpui::Rgba,
    pub key: gpui::Rgba,
    pub key_hover: gpui::Rgba,
    /// Keycap outlines (tile index).
    pub cap: gpui::Rgba,
    pub bevel: gpui::Rgba,
    /// Hairlines inside the module (dividers).
    pub rule: gpui::Rgba,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            bg: style::tile(),
            fg: style::text(),
            muted: style::muted(),
            faint: style::faint(),
            off: style::dot_off_tile(),
            dot: style::text(),
            edge: style::edge(),
            edge_lit: style::edge_lit(),
            key: style::key(),
            key_hover: style::key_hover(),
            cap: style::cap(),
            bevel: style::bevel(),
            rule: style::edge(),
        }
    }

    pub fn inverse() -> Self {
        Self {
            bg: gpui::rgb(0xf2f2f2),
            fg: gpui::rgb(0x000000),
            muted: gpui::rgb(0x5c5c5c),
            faint: gpui::rgb(0x9a9a9a),
            off: gpui::rgb(0xdcdcdc),
            dot: gpui::rgb(0x000000),
            edge: gpui::rgb(0xf2f2f2),
            edge_lit: gpui::rgb(0xffffff),
            key: gpui::rgb(0xe2e2e2),
            key_hover: gpui::rgb(0xd6d6d6),
            cap: gpui::rgb(0xbdbdbd),
            bevel: gpui::rgba(0xffffffcc),
            rule: gpui::rgb(0xdcdcdc),
        }
    }

    pub fn for_tile(inverse: bool) -> Self {
        if inverse {
            Self::inverse()
        } else {
            Self::dark()
        }
    }

    /// Stale data: lit dots drop to the muted ink.
    pub fn stale(mut self) -> Self {
        self.dot = self.muted;
        self
    }
}

fn s<'a>(el: &'a Value, key: &str) -> &'a str {
    el.pointer(&format!("/props/{key}")).and_then(|v| v.as_str()).unwrap_or("")
}

fn sval(el: &Value, key: &str) -> String {
    match el.pointer(&format!("/props/{key}")) {
        Some(Value::String(x)) => x.replace("**", ""),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// Estimated layout of an element tree: height in px, and whether the compact (in-tile) rendering
/// cuts anything off (clamped text, truncated list items, cells or values).
pub struct Est {
    pub h: f32,
    pub cut: bool,
}

/// Lines a text needs at `width` (sans, ~0.52 em average glyph width).
fn text_lines(text: &str, size: f32, width: f32) -> usize {
    let per_line = (width / (size * 0.52)).max(1.0) as usize;
    text.split('\n').map(|l| l.chars().count().max(1).div_ceil(per_line)).sum::<usize>().max(1)
}

fn prop_strings(el: &Value, key: &str) -> Vec<String> {
    el.pointer(&format!("/props/{key}"))
        .and_then(|i| i.as_array())
        .map(|a| a.iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect())
        .unwrap_or_default()
}

/// Mirrors render_el's layout closely enough to tell whether a tile is clipped and how tall its
/// focus view is. `compact`: in-tile rendering (clamps and truncation) vs the expanded view.
pub fn estimate(el: &Value, width: f32, compact: bool) -> Est {
    let ty = el.get("type").and_then(|t| t.as_str()).unwrap_or("");
    let kids: Vec<&Value> = el.get("children").and_then(|c| c.as_array()).map(|a| a.iter().collect()).unwrap_or_default();
    let gap = el.pointer("/props/gap").and_then(|g| g.as_f64()).unwrap_or(10.0) as f32;
    let width = width.max(40.0);
    match ty {
        "Stack" => {
            let n = kids.len().max(1) as f32;
            if s(el, "direction") == "horizontal" {
                let cw = (width - gap * (n - 1.0)) / n;
                let ests: Vec<Est> = kids.iter().map(|k| estimate(k, cw, compact)).collect();
                Est { h: ests.iter().map(|e| e.h).fold(0.0, f32::max), cut: ests.iter().any(|e| e.cut) }
            } else {
                let ests: Vec<Est> = kids.iter().map(|k| estimate(k, width, compact)).collect();
                Est { h: ests.iter().map(|e| e.h).sum::<f32>() + gap * (n - 1.0), cut: ests.iter().any(|e| e.cut) }
            }
        }
        "Card" => {
            let ests: Vec<Est> = kids.iter().map(|k| estimate(k, width, compact)).collect();
            let title = if s(el, "title").is_empty() { 0.0 } else { 22.0 };
            let n = kids.len() as f32;
            Est { h: title + ests.iter().map(|e| e.h).sum::<f32>() + 8.0 * (n - 1.0).max(0.0), cut: ests.iter().any(|e| e.cut) }
        }
        "Heading" => {
            let level = el.pointer("/props/level").and_then(|l| l.as_u64()).unwrap_or(2);
            let size = match level { 1 | 2 => style::size::TITLE, _ => style::size::LEAD };
            let lines = text_lines(&sval(el, "text"), size, width);
            let shown = if compact { lines.min(2) } else { lines };
            Est { h: shown as f32 * size * 1.3, cut: compact && lines > 2 }
        }
        "Text" | "Markdown" => {
            let size = match s(el, "size") { "sm" => 13.0, "lg" => style::size::LEAD, _ => style::size::BODY };
            let lines = text_lines(&sval(el, "text"), size, width);
            let shown = if compact { lines.min(3) } else { lines };
            Est { h: shown as f32 * size * 1.45, cut: compact && lines > 3 }
        }
        // Dot numerals shrink to fit inside a tile; in the focus view they get up to 9 px dots.
        "Metric" => {
            let delta = if s(el, "delta").is_empty() { 0.0 } else { 22.0 };
            Est { h: 22.0 + if compact { 31.0 } else { 92.0 } + delta, cut: false }
        }
        "Badge" => Est { h: 20.0, cut: false },
        "Progress" => Est { h: 6.0 + if s(el, "label").is_empty() { 0.0 } else { 22.0 }, cut: false },
        "Divider" => Est { h: 1.0, cut: false },
        "Button" => Est { h: 34.0, cut: false },
        "List" => {
            let items = prop_strings(el, "items");
            let n = items.len() as f32;
            if compact {
                let cut = items.iter().any(|t| text_lines(t, style::size::BODY, width - 32.0) > 1);
                Est { h: n * 20.0 + (n - 1.0).max(0.0) * 10.0, cut }
            } else {
                let h: f32 = items.iter().map(|t| 16.0 + text_lines(t, style::size::BODY, width - 62.0) as f32 * 20.0).sum();
                Est { h: h + (n - 1.0).max(0.0) * 4.0, cut: false }
            }
        }
        "KeyValue" => {
            let rows: Vec<(String, String)> = el
                .pointer("/props/items")
                .and_then(|i| i.as_array())
                .map(|a| {
                    a.iter()
                        .map(|x| {
                            let v = match &x["value"] { Value::String(s) => s.clone(), other => other.to_string() };
                            (x["key"].as_str().unwrap_or("").to_string(), v)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let n = rows.len() as f32;
            let cut = compact && rows.iter().any(|(k, v)| k.chars().count() as f32 * 6.5 + v.chars().count() as f32 * 7.3 + 16.0 > width);
            let h: f32 = rows
                .iter()
                .map(|(k, v)| if compact { 20.0 } else { text_lines(v, 14.0, (width - k.chars().count() as f32 * 6.5 - 16.0).max(60.0)) as f32 * 24.0 })
                .sum();
            Est { h: h + (n - 1.0).max(0.0) * 8.0, cut }
        }
        "Table" => {
            let cols = prop_strings(el, "columns").len().max(1) as f32;
            let rows: Vec<Vec<String>> = el
                .pointer("/props/rows")
                .and_then(|r| r.as_array())
                .map(|a| a.iter().map(|row| row.as_array().map(|c| c.iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect()).unwrap_or_default()).collect())
                .unwrap_or_default();
            let cw = (width - 8.0 * (cols - 1.0)) / cols;
            let cut = compact && rows.iter().flatten().any(|c| c.chars().count() as f32 * 6.8 > cw);
            let h: f32 = rows
                .iter()
                .map(|r| if compact { 18.0 } else { r.iter().map(|c| text_lines(c, 13.0, cw)).max().unwrap_or(1) as f32 * 18.0 })
                .sum();
            Est { h: 16.0 + (rows.len() as f32) * 6.0 + h, cut }
        }
        _ => Est { h: 16.0, cut: false },
    }
}

fn label(text: String, pal: &Palette) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.muted).child(text.upper())
}

/// Big value: dot matrix when possible, otherwise large thin text.
fn big_value(text: &str, dot: f32, color: gpui::Rgba, off: gpui::Rgba) -> AnyElement {
    if dotmatrix::supports(text) {
        dotmatrix::dot_text(text, dot, color, off)
    } else {
        div().font_family(style::sans()).text_size(px(dot * 7.0)).text_color(color).child(text.to_string()).into_any_element()
    }
}

impl Shell {
    /// Previous value of a dot-matrix number while its change is still "fresh" (450 ms), else None.
    fn changed_prev(&self, key: &str, value: &str) -> Option<String> {
        let mut memory = self.desk.dot_memory.borrow_mut();
        let now = Instant::now();
        match memory.get_mut(key) {
            None => {
                memory.insert(key.to_string(), (value.to_string(), None, now));
                None
            }
            Some(entry) => {
                if entry.0 != value {
                    entry.1 = Some(std::mem::replace(&mut entry.0, value.to_string()));
                    entry.2 = now;
                }
                if entry.2.elapsed().as_millis() < 450 {
                    entry.1.clone()
                } else {
                    None
                }
            }
        }
    }

    /// The tile's spec with live data bound in (unchanged for tiles without a source).
    pub(crate) fn bound_spec(&self, id: &str) -> Value {
        let Some(view) = self.canvas.views.get(id) else { return Value::Null };
        if view.source.is_none() {
            return view.spec.clone();
        }
        let data = self.sources.states.get(id).and_then(|st| st.data.as_ref());
        crate::datasrc::bind(&view.spec, data)
    }

    /// The tile's focus view (`detail`) with live data bound in, if it has one.
    pub(crate) fn bound_detail(&self, id: &str) -> Option<Value> {
        let view = self.canvas.views.get(id)?;
        let detail = view.detail.as_ref()?;
        let data = self.sources.states.get(id).and_then(|st| st.data.as_ref());
        Some(if view.source.is_some() { crate::datasrc::bind(detail, data) } else { detail.clone() })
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

    /// `compact`: inside a tile (text is clamped); false in the expanded detail view.
    /// Any element may carry `props.menu`: its items join the tile's context menu when right-clicked.
    /// `pal` is the module's ink and paper (dark or inverse; lit dots muted when the data is stale).
    pub(crate) fn render_el(&self, el: &Value, path: &str, compact: bool, pal: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let inner = self.render_el_inner(el, path, compact, pal, cx);
        let Some(items) = el.pointer("/props/menu").map(crate::menu::from_json).filter(|i| !i.is_empty()) else { return inner };
        div()
            .id(gpui::SharedString::from(format!("menu-{path}")))
            .min_w_0()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _e, _w, _cx| {
                    this.desk.menu_extra.extend(items.iter().cloned());
                    this.desk.menu_extra.push(crate::menu::Item::sep());
                }),
            )
            .child(inner)
            .into_any_element()
    }

    fn render_el_inner(&self, el: &Value, path: &str, compact: bool, pal: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let ty = el.get("type").and_then(|t| t.as_str()).unwrap_or("");
        // Children of a Stack share its space: content that scales (dot numerals) sizes to its share.
        let saved = self.desk.body.get();
        if ty == "Stack" {
            let n = el.get("children").and_then(|c| c.as_array()).map_or(1, |a| a.len().max(1)) as f32;
            let gap = el.pointer("/props/gap").and_then(|g| g.as_f64()).unwrap_or(10.0) as f32;
            if s(el, "direction") == "horizontal" {
                self.desk.body.set(((saved.0 - gap * (n - 1.0)) / n, saved.1));
            } else {
                self.desk.body.set((saved.0, (saved.1 - gap * (n - 1.0)) / n));
            }
        }
        let children: Vec<AnyElement> = el
            .get("children")
            .and_then(|c| c.as_array())
            .map(|arr| arr.iter().enumerate().map(|(i, c)| self.render_el(c, &format!("{path}.{i}"), compact, pal, cx)).collect())
            .unwrap_or_default();
        self.desk.body.set(saved);
        let tone = s(el, "tone");

        match ty {
            "Stack" => {
                let gap = el.pointer("/props/gap").and_then(|g| g.as_f64()).unwrap_or(10.0) as f32;
                let d = div().flex().gap(px(gap));
                let d = if s(el, "direction") == "horizontal" { d.flex_row().flex_wrap().items_start() } else { d.flex_col() };
                d.children(children).into_any_element()
            }
            // The OS draws the tile frame; a nested Card is just a labeled group.
            "Card" => {
                let mut d = div().flex().flex_col().gap_2();
                if !s(el, "title").is_empty() {
                    d = d.child(label(sval(el, "title"), pal));
                }
                d.children(children).into_any_element()
            }
            "Heading" => {
                let level = el.pointer("/props/level").and_then(|l| l.as_u64()).unwrap_or(2);
                let size = match level { 1 | 2 => style::size::TITLE, _ => style::size::LEAD };
                let d = div().min_w_0().font_family(style::sans()).text_size(px(size)).text_color(pal.fg).child(sval(el, "text"));
                if compact { d.line_clamp(2) } else { d }.into_any_element()
            }
            "Text" | "Markdown" => {
                let size = match s(el, "size") { "sm" => 13.0, "lg" => style::size::LEAD, _ => style::size::BODY };
                let color = match tone {
                    "bad" | "warn" | "accent" => style::red(),
                    "muted" => pal.muted,
                    _ => pal.fg,
                };
                let d = div().min_w_0().font_family(style::sans()).text_size(px(size)).text_color(color).child(sval(el, "text"));
                if compact { d.line_clamp(3) } else { d }.into_any_element()
            }
            "Metric" => {
                let color = if tone == "bad" || tone == "warn" || tone == "accent" { style::red() } else { pal.dot };
                // Hero numerals: the dot size follows the space this metric has, not a constant.
                let value = sval(el, "value");
                let (bw, bh) = self.desk.body.get();
                let chars = value.chars().count().max(1);
                let mut dot = ((bh - 40.0) / (7.0 * 1.45)).clamp(3.0, 9.0);
                while dot > 2.5 && dotmatrix::width_for(chars, dot) > bw - 4.0 {
                    dot -= 0.25;
                }
                let big = if dotmatrix::supports(&value) {
                    // Dots that just turned on are red for one beat.
                    let prev = self.changed_prev(path, &value);
                    if prev.is_some() {
                        self.desk.flash_live.set(true);
                    }
                    dotmatrix::dot_text_diff(&value, prev.as_deref(), dot, color, pal.off, style::red())
                } else {
                    big_value(&value, dot, color, pal.off)
                };
                let mut d = div().flex().flex_col().gap(px(8.0)).child(label(sval(el, "label"), pal)).child(big);
                if !s(el, "delta").is_empty() {
                    d = d.child(div().font_family(style::mono()).text_size(px(11.0)).text_color(pal.muted).child(sval(el, "delta")));
                }
                d.into_any_element()
            }
            "Badge" => {
                let plain = tone.is_empty() || tone == "muted" || tone == "good";
                div()
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(if plain { pal.faint } else { style::red() })
                    .font_family(style::mono())
                    .text_size(px(10.0))
                    .text_color(if plain { pal.muted } else { style::red() })
                    .child(sval(el, "text").upper())
                    .into_any_element()
            }
            "Progress" => {
                // Segmented dot bar.
                let v = el.pointer("/props/value").and_then(|v| v.as_f64()).unwrap_or(0.0).clamp(0.0, 100.0);
                let lit = ((v / 100.0) * 16.0).round() as usize;
                let on = if tone == "bad" || tone == "warn" || v >= 85.0 { style::red() } else { pal.dot };
                let off = pal.off;
                let mut d = div().flex().flex_col().gap(px(6.0));
                if !s(el, "label").is_empty() {
                    d = d.child(
                        div().flex().justify_between().child(label(sval(el, "label"), pal)).child(
                            div().font_family(style::mono()).text_size(px(11.0)).text_color(pal.muted).child(format!("{v:.0}%")),
                        ),
                    );
                }
                d.child(div().flex().gap(px(4.0)).children((0..16).map(move |i| {
                    div().size(px(6.0)).rounded_full().bg(if i < lit { on } else { off })
                })))
                .into_any_element()
            }
            "List" => {
                let items: Vec<String> = el
                    .pointer("/props/items")
                    .and_then(|i| i.as_array())
                    .map(|a| a.iter().map(|x| x.as_str().map(|s| s.replace("**", "")).unwrap_or_else(|| x.to_string())).collect())
                    .unwrap_or_default();
                let path = path.to_string();
                let pal = *pal;
                div()
                    .flex()
                    .flex_col()
                    .gap(px(if compact { 10.0 } else { 4.0 }))
                    .children(items.into_iter().enumerate().map(|(i, t)| {
                        let text = div().flex_1().min_w_0().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(pal.fg).child(t.clone());
                        let row = div()
                            .id(gpui::SharedString::from(format!("li-{path}-{i}")))
                            .flex()
                            .items_start()
                            .gap(px(12.0))
                            .child(div().flex_none().pt(px(2.0)).font_family(style::mono()).text_size(px(11.0)).text_color(pal.faint).child(format!("{:02}", i + 1)))
                            .on_mouse_down(MouseButton::Right, {
                                let t = t.clone();
                                cx.listener(move |this, _e, _w, _cx| {
                                    use crate::menu::{Action, Item};
                                    this.desk.menu_extra.push(Item::new(
                                        crate::i18n::t("m_tell_more"),
                                        Action::Prompt(format!("Tell me more about this (use a tile if useful): {t}")),
                                    ));
                                    this.desk.menu_extra.push(Item::new(crate::i18n::t("m_copy"), Action::Copy(t.clone())));
                                    this.desk.menu_extra.push(Item::sep());
                                })
                            });
                        if compact {
                            row.child(text.truncate()).into_any_element()
                        } else {
                            // Detail view: each item is a key that asks the agent about it.
                            row.px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(10.0))
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.key))
                                .active(move |s| s.bg(pal.key_hover))
                                .child(text)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _e, _w, cx| {
                                        this.user_prompt(format!("Tell me more about this (use a tile if useful): {t}"));
                                        cx.stop_propagation();
                                        cx.notify();
                                    }),
                                )
                                .into_any_element()
                        }
                    }))
                    .into_any_element()
            }
            "KeyValue" => {
                let rows: Vec<(String, String)> = el
                    .pointer("/props/items")
                    .and_then(|i| i.as_array())
                    .map(|a| {
                        a.iter()
                            .map(|x| {
                                let v = match &x["value"] { Value::String(s) => s.clone(), other => other.to_string() };
                                (x["key"].as_str().unwrap_or("").to_string(), v)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(rows.into_iter().map(|(k, v)| {
                        let value = div().min_w_0().text_right().font_family(style::sans()).text_size(px(14.0)).text_color(pal.fg).child(v);
                        div()
                            .flex()
                            .justify_between()
                            .items_start()
                            .gap_4()
                            .child(label(k, pal).flex_none().pt(px(2.0)))
                            .child(if compact { value.truncate() } else { value })
                    }))
                    .into_any_element()
            }
            "Table" => {
                let cols: Vec<String> = el
                    .pointer("/props/columns")
                    .and_then(|c| c.as_array())
                    .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
                    .unwrap_or_default();
                let rows: Vec<Vec<String>> = el
                    .pointer("/props/rows")
                    .and_then(|r| r.as_array())
                    .map(|a| {
                        a.iter()
                            .map(|row| {
                                row.as_array()
                                    .map(|cells| cells.iter().map(|c| c.as_str().map(str::to_string).unwrap_or_else(|| c.to_string())).collect())
                                    .unwrap_or_default()
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(div().flex().gap_2().children(cols.into_iter().map(|c| div().flex_1().child(label(c, pal)))))
                    .children(rows.into_iter().map(|r| {
                        div().flex().gap_2().children(r.into_iter().map(|c| {
                            let cell = div().flex_1().min_w_0().font_family(style::sans()).text_size(px(13.0)).text_color(pal.fg).child(c);
                            if compact { cell.truncate() } else { cell }
                        }))
                    }))
                    .into_any_element()
            }
            "Divider" => div().h(px(1.0)).w_full().bg(pal.rule).into_any_element(),
            // Teenage Engineering style key.
            "Button" => {
                let prompt = sval(el, "prompt");
                let accent = tone == "accent" || tone == "bad";
                let pal = *pal;
                div()
                    .id(gpui::SharedString::from(format!("btn-{path}")))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(10.0))
                    .bg(pal.key)
                    .border_1()
                    .border_color(pal.edge)
                    .cursor_pointer()
                    .hover(move |st| st.bg(pal.key_hover).border_color(pal.faint))
                    .active(move |st| st.bg(pal.faint))
                    .child(div().size(px(6.0)).rounded_full().bg(if accent { style::red() } else { pal.muted }))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(pal.fg).child(sval(el, "label").upper()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _ev, _w, cx| {
                            if !prompt.is_empty() {
                                this.user_prompt(prompt.clone());
                                cx.notify();
                            }
                        }),
                    )
                    .into_any_element()
            }
            other => div()
                .font_family(style::mono())
                .text_size(px(11.0))
                .text_color(style::red())
                .child(format!("? {other}"))
                .into_any_element(),
        }
    }
}
