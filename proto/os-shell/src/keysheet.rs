//! The keyboard shortcuts sheet (Super+/ or Super+K, `os-ctl keys`): an Island top segment listing the
//! binds Hyprland really has (`hyprctl binds -j`, read off the UI thread each time it opens), so it never
//! drifts from hyprland.lua. A bind shows when it has a `description` of the form `group.id`: the group
//! picks the column block (apps, windows, workspaces, media, capture, system; anything else is "other")
//! and `bind_<group>_<id>` its label (en/tr; an unknown id is shown as words). Binds that share a
//! description merge into one row: digit runs and arrows into one key ("SUPER 1–9", "SUPER ← → ↑ ↓"),
//! other keys side by side ("SUPER / · SUPER K"). Binds inside submaps are not listed.
//! Typing filters; Esc closes.
use crate::i18n::{self, Upper};
use crate::island::Target;
use crate::segments::keycap;
use crate::{style, Shell};
use gpui::{div, prelude::*, px, AnyElement};
use os_ui::icons::{icon, Icon};
use std::sync::{Arc, Mutex};

const PAD: f32 = 14.0;
const HEAD_H: f32 = 40.0;
const GROUP_H: f32 = 30.0;
const ROW_H: f32 = 28.0;
const COL_GAP: f32 = 28.0;
/// Groups in the order they are shown.
const GROUPS: [&str; 7] = ["apps", "window", "workspace", "media", "capture", "system", "other"];

/// One row: a label and the key combinations that do it.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Row {
    pub group: &'static str,
    pub label: String,
    /// Each combination: its modifiers and its key (merged digits read "1–9", arrows "← → ↑ ↓").
    pub combos: Vec<(Vec<&'static str>, String)>,
}

impl Row {
    /// Everything a filter matches against.
    fn hay(&self) -> String {
        let keys: Vec<String> = self.combos.iter().map(|(m, k)| format!("{} {k}", m.join(" "))).collect();
        i18n::lower(&format!("{} {} {}", self.label, group_title(self.group), keys.join(" ")))
    }
}

pub(crate) struct KeySheet {
    pub open: bool,
    pub query: String,
    rows: Vec<Row>,
    /// A finished read of Hyprland's binds.
    read: Arc<Mutex<Option<Vec<Row>>>>,
}

impl KeySheet {
    pub fn new() -> Self {
        Self { open: false, query: String::new(), rows: Vec::new(), read: Arc::default() }
    }

    /// Reads the binds on a worker thread (the last list shows until it answers).
    fn load(&self) {
        let read = self.read.clone();
        std::thread::spawn(move || {
            let out = std::process::Command::new("hyprctl").args(["-j", "binds"]).output();
            let rows = out.ok().and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok()).map(|v| rows(&v)).unwrap_or_default();
            *read.lock().unwrap_or_else(|e| e.into_inner()) = Some(rows);
        });
    }

    /// Takes a finished read. True when the sheet changed.
    pub fn tick(&mut self) -> bool {
        let Some(rows) = self.read.lock().unwrap_or_else(|e| e.into_inner()).take() else { return false };
        let changed = rows != self.rows;
        self.rows = rows;
        changed && self.open
    }

    fn shown(&self) -> Vec<&Row> {
        let q = i18n::lower(self.query.trim());
        self.rows.iter().filter(|r| q.is_empty() || r.hay().contains(&q)).collect()
    }

    /// The shown rows in columns of whole groups, balanced by height. Each column: (group, rows).
    fn columns(&self, n: usize) -> Vec<Vec<(&'static str, Vec<&Row>)>> {
        let shown = self.shown();
        let groups: Vec<(&'static str, Vec<&Row>)> = GROUPS
            .iter()
            .map(|g| (*g, shown.iter().copied().filter(|r| r.group == *g).collect::<Vec<_>>()))
            .filter(|(_, rows)| !rows.is_empty())
            .collect();
        let height = |rows: &[&Row]| GROUP_H + rows.len() as f32 * ROW_H;
        let total: f32 = groups.iter().map(|(_, r)| height(r)).sum();
        let mut cols: Vec<Vec<(&'static str, Vec<&Row>)>> = vec![Vec::new()];
        let mut h = 0.0;
        for (g, rows) in groups {
            let gh = height(&rows);
            if h > 0.0 && h + gh / 2.0 > total / n as f32 && cols.len() < n {
                cols.push(Vec::new());
                h = 0.0;
            }
            h += gh;
            cols.last_mut().expect("a column").push((g, rows));
        }
        cols
    }
}

fn column_h(col: &[(&'static str, Vec<&Row>)]) -> f32 {
    col.iter().map(|(_, rows)| GROUP_H + rows.len() as f32 * ROW_H).sum()
}

fn group_title(group: &str) -> &'static str {
    i18n::lookup(&format!("keys_g_{group}")).unwrap_or("")
}

/// Modifier names in the order they are pressed (Hyprland's modmask bits).
fn mods(mask: u64) -> Vec<&'static str> {
    [(64, "SUPER"), (4, "CTRL"), (8, "ALT"), (1, "SHIFT")].into_iter().filter(|(bit, _)| mask & bit != 0).map(|(_, name)| name).collect()
}

/// A key as a keycap reads it.
fn key_name(key: &str) -> String {
    let known = match key {
        "Return" => "ENTER",
        "space" | "Space" => "SPACE",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "Escape" => "ESC",
        "Tab" => "TAB",
        "left" | "Left" => "←",
        "right" | "Right" => "→",
        "up" | "Up" => "↑",
        "down" | "Down" => "↓",
        "Print" => "PRINT",
        "mouse:272" => "LMB",
        "mouse:273" => "RMB",
        "XF86AudioRaiseVolume" => "VOL+",
        "XF86AudioLowerVolume" => "VOL−",
        "XF86AudioMute" => "MUTE",
        "XF86AudioMicMute" => "MIC",
        "XF86MonBrightnessUp" => "BRIGHT+",
        "XF86MonBrightnessDown" => "BRIGHT−",
        "XF86AudioPlay" => "PLAY",
        "XF86AudioPause" => "PAUSE",
        "XF86AudioNext" => "NEXT",
        "XF86AudioPrev" => "PREV",
        other => return other.strip_prefix("XF86").unwrap_or(other).upper(),
    };
    known.to_string()
}

/// The keys one modifier set does an action with: a digit run reads "1–9" and arrows share one cap;
/// any other keys stay separate.
fn merge_keys(keys: &[String]) -> Vec<String> {
    let digits: Option<Vec<u32>> = keys.iter().map(|k| k.parse::<u32>().ok().filter(|_| k.len() == 1)).collect();
    match digits {
        Some(d) if d.len() > 2 && d.windows(2).all(|w| w[1] == w[0] + 1) => vec![format!("{}–{}", d[0], d[d.len() - 1])],
        _ if keys.len() > 1 && keys.iter().all(|k| ["←", "→", "↑", "↓"].contains(&k.as_str())) => vec![keys.join(" ")],
        _ => keys.to_vec(),
    }
}

/// The label of `group.id`: its i18n key, else the id as words.
fn label(group: &str, id: &str) -> String {
    i18n::lookup(&format!("bind_{group}_{id}")).map(str::to_string).unwrap_or_else(|| {
        let words = id.replace(['_', '-'], " ");
        let mut chars = words.chars();
        chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
    })
}

/// The rows of `hyprctl binds -j`, in config order.
pub(crate) fn rows(binds: &serde_json::Value) -> Vec<Row> {
    let mut out: Vec<(String, Row, Vec<(u64, Vec<String>)>)> = Vec::new();
    for b in binds.as_array().into_iter().flatten() {
        let desc = b["description"].as_str().unwrap_or("").trim();
        if desc.is_empty() || !b["submap"].as_str().unwrap_or("").is_empty() {
            continue;
        }
        let key = b["key"].as_str().unwrap_or("");
        if key.is_empty() {
            continue;
        }
        let mask = b["modmask"].as_u64().unwrap_or(0);
        let i = match out.iter().position(|(d, _, _)| d == desc) {
            Some(i) => i,
            None => {
                let (group, id) = desc.split_once('.').unwrap_or(("other", desc));
                let group = GROUPS.iter().copied().find(|g| *g == group).unwrap_or("other");
                let text = if group == "other" && !desc.contains('.') { desc.to_string() } else { label(group, id) };
                out.push((desc.to_string(), Row { group, label: text, combos: Vec::new() }, Vec::new()));
                out.len() - 1
            }
        };
        let masks = &mut out[i].2;
        let name = key_name(key);
        match masks.iter_mut().find(|(m, _)| *m == mask) {
            Some((_, keys)) if !keys.contains(&name) => keys.push(name),
            Some(_) => {}
            None => masks.push((mask, vec![name])),
        }
    }
    out.into_iter()
        .map(|(_, mut row, masks)| {
            row.combos = masks.into_iter().flat_map(|(m, keys)| merge_keys(&keys).into_iter().map(move |k| (mods(m), k))).collect();
            row
        })
        .collect()
}

impl Shell {
    /// `/keys`: opens the sheet (reading the binds again) or closes it.
    pub(crate) fn toggle_keysheet(&mut self) {
        let k = &mut self.island.keysheet;
        if k.open {
            k.open = false;
            return;
        }
        k.open = true;
        k.query.clear();
        k.load();
        self.close_launcher();
        self.settings_open = false;
        self.desk.menu = None;
        self.close_input();
        self.desk.focus_input = Some(false);
        self.fx(crate::fx::Fx::MenuOpen, None);
    }

    /// Keys while the sheet is open (it takes every key): typing filters, Esc closes.
    pub(crate) fn keysheet_key(&mut self, key: &str, typed: Option<&str>) {
        let k = &mut self.island.keysheet;
        match key {
            "escape" => k.open = false,
            "backspace" => {
                k.query.pop();
            }
            _ => {
                if let Some(ch) = typed {
                    k.query.push_str(ch);
                }
            }
        }
    }

    fn keysheet_cols(vw: f32) -> usize {
        if vw >= 1100.0 { 3 } else if vw >= 760.0 { 2 } else { 1 }
    }

    pub(crate) fn keysheet_target(&self, vw: f32) -> Option<Target> {
        let k = &self.island.keysheet;
        if !k.open {
            return None;
        }
        let n = Self::keysheet_cols(vw);
        let body = k.columns(n).iter().map(|c| column_h(c)).fold(ROW_H, f32::max);
        let w = (vw - 120.0).min(n as f32 * 340.0);
        Some(Target::new(w, PAD * 2.0 + HEAD_H + body, style::RADIUS_PANEL).detached())
    }

    /// The query line, then the groups in balanced columns: a label and its keycaps per row.
    pub(crate) fn render_keysheet(&self, vw: f32) -> AnyElement {
        let k = &self.island.keysheet;
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        let query = if k.query.is_empty() {
            div().flex_1().flex().items_center().gap(px(6.0)).child(div().w(px(2.0)).h(px(14.0)).bg(style::text())).child(mono(10.0, style::faint(), i18n::t("keys_filter").to_string()))
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(1.0))
                .child(div().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(k.query.clone()))
                .child(div().flex_none().w(px(2.0)).h(px(14.0)).bg(style::text()))
        };
        let head = div()
            .h(px(HEAD_H))
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(icon(Icon::Keyboard, 14.0, style::muted()))
            .child(mono(10.0, style::muted(), i18n::t("keys_title").to_string()))
            .child(query)
            .child(keycap("ESC"));
        let columns = k.columns(Self::keysheet_cols(vw));
        let combo = |(m, key): &(Vec<&'static str>, String)| div().flex().items_center().gap(px(3.0)).children(m.iter().map(|m| keycap(m))).child(keycap(key));
        let body = if columns.iter().all(|c| c.is_empty()) {
            div().h(px(ROW_H)).flex().items_center().child(mono(10.0, style::faint(), i18n::t("keys_none").to_string()))
        } else {
            div().flex().gap(px(COL_GAP)).children(columns.into_iter().map(|col| {
                div().flex_1().min_w_0().flex().flex_col().children(col.into_iter().map(|(g, rows)| {
                    div()
                        .flex()
                        .flex_col()
                        .child(div().h(px(GROUP_H)).flex().items_end().pb(px(6.0)).child(mono(10.0, style::faint(), group_title(g).to_string())))
                        .children(rows.into_iter().map(|r| {
                            let mut keys = div().flex_none().flex().items_center().gap(px(6.0));
                            for (i, c) in r.combos.iter().enumerate() {
                                if i > 0 {
                                    keys = keys.child(mono(9.0, style::faint(), "/".into()));
                                }
                                keys = keys.child(combo(c));
                            }
                            div()
                                .h(px(ROW_H))
                                .flex()
                                .items_center()
                                .gap(px(12.0))
                                .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(r.label.clone()))
                                .child(keys)
                        }))
                }))
            }))
        };
        div().size_full().px(px(PAD + 4.0)).py(px(PAD)).flex().flex_col().child(head).child(body).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bind(mask: u64, key: &str, desc: &str, submap: &str) -> serde_json::Value {
        json!({ "modmask": mask, "key": key, "description": desc, "has_description": !desc.is_empty(), "submap": submap })
    }

    #[test]
    fn binds_merge_into_rows() {
        let mut binds = vec![bind(64, "Return", "apps.terminal", ""), bind(64, "Q", "", "")];
        binds.extend((1..=9).map(|i| bind(64, &i.to_string(), "workspace.go", "")));
        binds.extend(["left", "right", "up", "down"].map(|k| bind(64, k, "window.focus", "")));
        binds.push(bind(8, "Tab", "window.switch", ""));
        binds.push(bind(64, "Tab", "window.switch", ""));
        binds.push(bind(8, "Tab", "window.switch", "os-switch"));
        binds.push(bind(64, "Print", "capture.screen_region", ""));
        binds.push(bind(65, "X", "Run my script", ""));
        let rows = rows(&json!(binds));
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0].combos, vec![(vec!["SUPER"], "ENTER".to_string())]);
        assert_eq!(rows[1].group, "workspace");
        assert_eq!(rows[1].combos, vec![(vec!["SUPER"], "1–9".to_string())]);
        assert_eq!(rows[2].combos, vec![(vec!["SUPER"], "← → ↑ ↓".to_string())]);
        // Two modifiers for one action are two combinations; the submap's copy is not listed.
        assert_eq!(rows[3].combos, vec![(vec!["ALT"], "TAB".to_string()), (vec!["SUPER"], "TAB".to_string())]);
        // Another agent's group and an unknown id: the group is known, the label is the id as words.
        assert_eq!((rows[4].group, rows[4].label.as_str()), ("capture", "Screen region"));
        assert_eq!((rows[5].group, rows[5].label.as_str()), ("other", "Run my script"));
        assert_eq!(rows[5].combos[0].0, vec!["SUPER", "SHIFT"]);
    }

    #[test]
    fn filtering_and_columns() {
        let rows = rows(&json!([bind(64, "Return", "apps.terminal", ""), bind(64, "F", "window.fullscreen", ""), bind(64, "L", "system.lock", "")]));
        let mut k = KeySheet::new();
        k.rows = rows;
        assert_eq!(k.columns(2).len(), 2);
        assert_eq!(k.columns(1).len(), 1);
        k.query = "zzz".into();
        assert!(k.columns(2).iter().all(|c| c.is_empty()));
        k.query = "enter".into();
        assert_eq!(k.shown().len(), 1);
        assert_eq!(merge_keys(&["1".into(), "3".into()]), ["1", "3"]);
        assert_eq!(merge_keys(&["/".into(), "K".into()]), ["/", "K"]);
    }
}
