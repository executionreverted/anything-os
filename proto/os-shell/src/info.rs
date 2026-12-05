//! A tile's Info view: why it is on the desktop (the prompt that made it), its sources (open a page or
//! file, copy a command), when it was updated and when it refreshes next, the agent and model that
//! own it, whether it stays (pinned) or goes when unused, and its history with restore. It is the
//! focus view's panel in another mode (expanded.rs), so it morphs out of the tile the same way.
//! What it shows comes from the tile's `provenance` (os-mcp provenance.rs) and its history ring
//! (~/artifacts/<id>/history/NNN.json: {"at", "note", "view"}); restore runs `os-mcp tile-revert`.
//! Each version shows when it was made, how (kit, recipe, patch or spec) and in one line how it differs
//! from the tile as it is now.
use crate::canvas::Palette;
use crate::i18n::{self, Sentence};
use crate::{style, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, MouseDownEvent, SharedString};
use os_ui::icons::{icon, tip, Icon};
use os_ui::textmenu::CopyMenu;
use serde_json::Value;
use std::time::{Duration, SystemTime};

/// Versions listed (the ring keeps 30).
const VERSIONS: usize = 8;
/// The label column and the gap between sections.
const LABEL_W: f32 = 96.0;
const GAP: f32 = 18.0;
const LINE: f32 = 18.0;
const ROW: f32 = 26.0;
/// A history row: the words that made the version over how and what differs.
const VERSION_ROW: f32 = 40.0;

pub struct Info {
    versions: Vec<Version>,
    /// The view.json the versions were read for: a newer one (a restore, the agent's update) reads them again.
    read_for: SystemTime,
    /// A line's right-click menu.
    menu: CopyMenu,
}

struct Version {
    n: u32,
    /// When that version was written.
    at: u64,
    /// The words that made it, else its title.
    what: String,
    /// How it was made and how it differs from now: "KIT HABITS · WAS 2X1 · 2 FEWER ELEMENTS".
    how: String,
}

/// Elements in a spec tree.
fn elements(el: &Value) -> usize {
    usize::from(el.get("type").is_some()) + el["children"].as_array().map_or(0, |c| c.iter().map(elements).sum())
}

/// How version `old` differs from the tile `now`, in a few mono words (empty parts left out).
pub(crate) fn diff_line(old: &Value, now: &Value) -> String {
    let mut parts = Vec::new();
    if old["title"] != now["title"] {
        parts.push(i18n::tf("diff_title", old["title"].as_str().unwrap_or("")));
    }
    if old["size"] != now["size"] {
        parts.push(i18n::tf("diff_size", old["size"].as_str().unwrap_or("2x1")));
    }
    if old["plate"] != now["plate"] {
        parts.push(match old["plate"].as_str() {
            Some(p) => i18n::tf("diff_plate", p),
            None => i18n::t("diff_no_plate").to_string(),
        });
    }
    let (a, b) = (elements(&old["spec"]), elements(&now["spec"]));
    if a > b {
        parts.push(i18n::tf("diff_more", a - b));
    } else if a < b {
        parts.push(i18n::tf("diff_fewer", b - a));
    } else if old["spec"] != now["spec"] || old["detail"] != now["detail"] {
        parts.push(i18n::t("diff_content").to_string());
    }
    if old["source"] != now["source"] {
        parts.push(i18n::t("diff_source").to_string());
    }
    if parts.is_empty() {
        i18n::t("diff_same").to_string()
    } else {
        parts.join(" · ")
    }
}

/// How a version was made, from its `provenance.gen.via` ("kit habits", "recipe weather", "patch", "spec").
fn via_word(view: &Value) -> Option<String> {
    let via = view["provenance"]["gen"]["via"].as_str()?;
    let (kind, name) = via.split_once(' ').unwrap_or((via, ""));
    Some(match kind {
        "kit" => i18n::tf("gen_kit", name),
        "recipe" => i18n::tf("info_recipe", name),
        "patch" => i18n::t("gen_patch").to_string(),
        _ => i18n::t("gen_spec").to_string(),
    })
}

/// The tile's earlier versions, newest first, each compared with `now` (the current view.json).
fn read_versions(dir: &std::path::Path, now: &Value) -> Vec<Version> {
    let mut numbers: Vec<u32> = std::fs::read_dir(dir.join("history"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".json")?.parse().ok())
        .collect();
    numbers.sort_unstable_by(|a, b| b.cmp(a));
    numbers
        .into_iter()
        .take(VERSIONS)
        .filter_map(|n| {
            let e: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("history").join(format!("{n:03}.json"))).ok()?).ok()?;
            let view = &e["view"];
            let at = view["provenance"]["updated"]["at"].as_u64().or_else(|| view["updated"].as_u64()).or_else(|| e["at"].as_u64()).unwrap_or(0);
            let turn = &view["provenance"]["updated"];
            let what = match (turn["prompt"].as_str(), turn["kind"].as_str()) {
                (Some(words), _) => words.to_string(),
                (None, Some("heartbeat")) => i18n::t("hist_heartbeat").to_string(),
                (None, Some("os")) => i18n::t("hist_os").to_string(),
                (None, Some("compose")) => i18n::t("hist_compose").to_string(),
                (None, Some("import")) => i18n::tf("hist_import", turn["file"].as_str().unwrap_or("")),
                _ => view["title"].as_str().unwrap_or_default().to_string(),
            };
            let how = via_word(view).into_iter().chain([diff_line(view, now)]).collect::<Vec<_>>().join(" · ");
            Some(Version { n, at, what, how })
        })
        .collect()
}

/// "5 MIN", "3 H", "2 D" (localized).
pub(crate) fn span(secs: u64) -> String {
    if secs < 3600 {
        i18n::tf("span_min", (secs / 60).max(1))
    } else if secs < 48 * 3600 {
        i18n::tf("span_h", secs / 3600)
    } else {
        i18n::tf("span_d", secs / 86_400)
    }
}

/// "3 DEC 14:32" in the UI language.
fn stamp(secs: u64) -> String {
    use chrono::{Datelike, TimeZone};
    match chrono::Local.timestamp_opt(secs as i64, 0).single() {
        Some(t) => format!("{} {} {}", t.day(), i18n::months_short()[t.month0() as usize], t.format("%H:%M")),
        None => String::new(),
    }
}

fn ago(secs: u64) -> String {
    i18n::tf("updated_ago", span(crate::keep::now_secs().saturating_sub(secs)))
}

/// A path as the user reads it: the home folder as ~.
pub(crate) fn shown_path(path: &str) -> String {
    let home = crate::home_dir();
    match std::path::Path::new(path).strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.to_string(),
    }
}

/// Opens a file or folder (absolute or ~/) with its default app.
pub fn open_file(path: &str) {
    let full = match path.strip_prefix("~/") {
        Some(rest) => crate::home_dir().join(rest),
        None => std::path::PathBuf::from(path),
    };
    let mut c = std::process::Command::new("setsid");
    crate::childenv::for_app(&mut c).arg("-f").arg("xdg-open").arg(full).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    if let Ok(mut child) = c.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Section label (left column).
fn label(text: &str, pal: &Palette) -> gpui::Div {
    div().flex_none().w(px(LABEL_W)).pt(px(2.0)).font_family(style::mono()).text_size(px(10.0)).text_color(pal.muted).child(text.sentence())
}

fn section(name: &str, body: impl IntoElement, pal: &Palette) -> AnyElement {
    div().flex().items_start().gap(px(16.0)).child(label(name, pal)).child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.0)).child(body)).into_any_element()
}

/// "KIT HABITS  1.4 S  2 CALLS  0.9 KB": how the tile was last generated (via, time since the turn
/// began, tool calls of the turn, spec size). None for tiles from before it was recorded.
pub(crate) fn gen_line(g: &Value) -> Option<String> {
    let via = g["via"].as_str()?;
    let (kind, name) = via.split_once(' ').unwrap_or((via, ""));
    let mut parts = vec![match kind {
        "kit" => i18n::tf("gen_kit", name),
        "recipe" => i18n::tf("info_recipe", name),
        "patch" => i18n::t("gen_patch").to_string(),
        _ => i18n::t("gen_spec").to_string(),
    }];
    if let Some(ms) = g["ms"].as_u64() {
        let secs = format!("{:.1}", ms as f64 / 1000.0);
        let secs = if matches!(i18n::lang(), i18n::Lang::Tr) { secs.replace('.', ",") } else { secs };
        parts.push(i18n::tf("gen_secs", secs));
    }
    if let Some(n) = g["calls"].as_u64().filter(|n| *n > 0) {
        parts.push(i18n::tf("gen_calls", n));
    }
    if let Some(b) = g["bytes"].as_u64() {
        parts.push(format!("{:.1} KB", b as f64 / 1024.0));
    }
    Some(parts.join("  "))
}

fn sub(text: String, pal: &Palette) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(10.0)).text_color(pal.muted).child(text.sentence())
}

fn body(text: String, pal: &Palette) -> gpui::Div {
    div().font_family(style::sans()).text_size(px(13.0)).line_height(px(LINE)).text_color(pal.fg).child(text)
}

impl Shell {
    /// Opens the Info view of a tile: from the focus view it changes mode in place, otherwise it morphs out
    /// of the tile.
    pub(crate) fn open_info(&mut self, id: &str) {
        self.canvas.keep.touch(id);
        if self.desk.expanded.as_ref().map_or(true, |e| e.id != id || e.closing) {
            self.desk.open_tile(id);
        }
        if let Some(ex) = self.desk.expanded.as_mut() {
            ex.info = Some(Info { versions: Vec::new(), read_for: SystemTime::UNIX_EPOCH, menu: CopyMenu::new() });
        }
    }

    /// The open Info view's copy menu.
    pub(crate) fn info_menu(&mut self) -> Option<&mut CopyMenu> {
        self.desk.expanded.as_mut()?.info.as_mut().map(|i| &mut i.menu)
    }

    /// A line of the Info view whose right click opens the copy menu for its text (asking about it refers
    /// to the tile).
    fn copyable(el: gpui::Div, text: String, id: &str, cx: &mut Context<Self>) -> gpui::Div {
        let tile = id.to_string();
        el.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                if let Some(menu) = this.info_menu() {
                    crate::voice::open_copy_menu(menu, text.clone(), Some(tile.clone()), e, window, cx);
                }
            }),
        )
    }

    /// Restores a version (os-mcp keeps the history; the replaced version becomes the newest entry).
    fn restore_version(&mut self, id: String, n: u32) {
        self.canvas.keep.touch(&id);
        let exe = crate::os_mcp_path();
        std::thread::spawn(move || match std::process::Command::new(exe).args(["tile-revert", &id, &n.to_string()]).output() {
            Ok(o) if o.status.success() => log::info!("[info] {id} restored to version {n}"),
            Ok(o) => log::warn!("[info] restore {id} {n}: {}", String::from_utf8_lossy(&o.stderr).trim()),
            Err(e) => log::warn!("[info] restore {id} {n}: {e}"),
        });
    }

    /// Why the tile is here: the user's words, or what kind of turn made it.
    fn why(p: &Value, workspace: Option<&str>) -> String {
        if let Some(words) = p["created"]["prompt"].as_str() {
            return format!("“{words}”");
        }
        match p["created"]["kind"].as_str() {
            Some("heartbeat") => i18n::t("why_heartbeat").to_string(),
            Some("os") => i18n::t("why_os").to_string(),
            Some("compose") => i18n::tf("why_compose", workspace.unwrap_or_default()),
            Some("import") => i18n::tf("why_import", p["created"]["file"].as_str().unwrap_or("")),
            Some(_) => i18n::t("why_agent").to_string(),
            None => i18n::t("why_unknown").to_string(),
        }
    }

    /// The Info view's content for the panel's inner width, and its estimated height.
    pub(crate) fn render_info(&mut self, id: &str, width: f32, pal: &Palette, cx: &mut Context<Self>) -> (AnyElement, f32) {
        let Some(view) = self.canvas.views.get(id) else { return (div().into_any_element(), 0.0) };
        let pal = *pal;
        let dir = crate::artifacts_dir().join(id);
        if let Some(info) = self.desk.expanded.as_mut().and_then(|e| e.info.as_mut()).filter(|i| i.read_for != view.modified) {
            let now: Value = std::fs::read_to_string(dir.join("view.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            info.versions = read_versions(&dir, &now);
            info.read_for = view.modified;
        }
        let p = &view.provenance;
        let text_w = (width - LABEL_W - 16.0).max(120.0);
        let lines = |s: &str| (s.chars().count() as f32 * 7.0 / text_w).ceil().max(1.0);
        let mut h = 0.0;
        let mut sections = Vec::new();

        // Why it is here.
        let why = Self::why(p, view.workspace.as_deref());
        let made = p["created"]["at"].as_u64().unwrap_or(view.updated);
        h += lines(&why) * LINE + 6.0 + 14.0;
        let made = i18n::tf("info_made", stamp(made));
        let why = Self::copyable(body(why.clone(), &pal), why, id, cx);
        let made = Self::copyable(sub(made.clone(), &pal), made, id, cx);
        sections.push(section(i18n::t("info_why"), div().flex().flex_col().gap(px(6.0)).child(why).child(made), &pal));

        // Sources: pages and files open, a command copies.
        let sources: Vec<Value> = p["sources"].as_array().cloned().unwrap_or_default();
        let rows: Vec<AnyElement> = sources
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let (glyph, text, action) = if let Some(u) = s["url"].as_str() {
                    (Icon::Link, u.to_string(), crate::menu::Action::Url(u.to_string()))
                } else if let Some(f) = s["file"].as_str() {
                    (Icon::File, shown_path(f), crate::menu::Action::OpenFile(f.to_string()))
                } else if let Some(c) = s["command"].as_str() {
                    (Icon::Terminal, c.to_string(), crate::menu::Action::Copy(c.to_string()))
                } else {
                    let player = s["media"].as_str().filter(|m| !m.is_empty()).unwrap_or("MPRIS");
                    (Icon::Music, player.to_string(), crate::menu::Action::Refresh(id.to_string()))
                };
                let action = match action {
                    crate::menu::Action::Url(u) if view.workspace.is_some() => crate::menu::Action::UrlAsk(u),
                    other => other,
                };
                let hint = match &action {
                    crate::menu::Action::Copy(_) => i18n::t("m_copy"),
                    crate::menu::Action::Refresh(_) => i18n::t("refresh"),
                    _ => i18n::t("m_open"),
                };
                div()
                    .id(SharedString::from(format!("info-src-{i}")))
                    .h(px(ROW))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .hover(move |d| d.bg(pal.key))
                    .tooltip(tip(hint))
                    .child(icon(glyph, 14.0, pal.muted))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::mono()).text_size(px(11.0)).text_color(pal.fg).child(text.clone()))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener({
                            let tile = id.to_string();
                            move |this, e: &MouseDownEvent, window, cx| {
                                if let Some(menu) = this.info_menu() {
                                    crate::voice::open_copy_menu(menu, text.clone(), Some(tile.clone()), e, window, cx);
                                }
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.run_action(action.clone(), cx);
                            cx.stop_propagation();
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        h += GAP + (rows.len().max(1) as f32) * ROW;
        let sources_body = if rows.is_empty() { div().child(body(i18n::t("info_no_sources").to_string(), &pal)) } else { div().flex().flex_col().ml(px(-8.0)).children(rows) };
        sections.push(section(i18n::t("info_sources"), sources_body, &pal));

        // Updated, and when it refreshes next.
        let updated = p["updated"]["at"].as_u64().unwrap_or(view.updated);
        let mut upd = div().flex().flex_col().gap(px(6.0)).child(Self::copyable(body(ago(updated), &pal), ago(updated), id, cx));
        h += GAP + LINE;
        if let Some(words) = p["updated"]["prompt"].as_str().filter(|w| Some(*w) != p["created"]["prompt"].as_str()) {
            h += lines(words) * LINE + 6.0;
            let words = format!("“{words}”");
            upd = upd.child(Self::copyable(div().font_family(style::sans()).text_size(px(12.0)).line_height(px(LINE)).text_color(pal.muted).child(words.clone()), words, id, cx));
        }
        let next = match (&view.source, self.sources.states.get(id).and_then(|s| s.last_ok)) {
            (Some(src), Some(last)) => {
                let every = crate::datasrc::every(src);
                let left = every.saturating_sub(last.elapsed()).as_secs();
                Some(format!("{}  {}", i18n::tf("info_every", span(every.as_secs())), i18n::tf("info_next_in", span(left))))
            }
            (Some(src), None) => Some(i18n::tf("info_every", span(crate::datasrc::every(src).as_secs()))),
            (None, _) if view.workspace.is_none() => self.heartbeat_now().map(|every| {
                let left = every.saturating_sub(self.last_heartbeat.elapsed());
                i18n::tf("info_next_heartbeat", span(left.max(Duration::from_secs(60)).as_secs()))
            }),
            (None, _) => None,
        };
        if let Some(next) = next {
            h += 6.0 + 14.0;
            upd = upd.child(Self::copyable(sub(next.clone(), &pal), next, id, cx));
        }
        sections.push(section(i18n::t("info_updated"), upd, &pal));

        // The agent and model that own it, and its recipe.
        let owner: Vec<String> = ["agent", "model"].iter().filter_map(|k| p[*k].as_str().map(String::from)).collect();
        let owner = if owner.is_empty() { i18n::t("info_owner_unknown").to_string() } else { owner.join(", ") };
        let mut own = div().flex().flex_col().gap(px(6.0)).child(Self::copyable(body(owner.clone(), &pal), owner, id, cx));
        h += GAP + LINE;
        if let Some(r) = &view.recipe {
            h += 6.0 + 14.0;
            let recipe = i18n::tf("info_recipe", r);
            own = own.child(Self::copyable(sub(recipe.clone(), &pal), recipe, id, cx));
        }
        // How it was generated: one mono line (os-mcp provenance.rs `gen`).
        if let Some(line) = gen_line(&p["gen"]) {
            h += 6.0 + 14.0;
            own = own.child(Self::copyable(sub(line.clone(), &pal), line, id, cx));
        }
        sections.push(section(i18n::t("info_agent"), own, &pal));

        // Whether it stays.
        let kept = if view.workspace.is_some() {
            i18n::t("kept_ws").to_string()
        } else if view.deck {
            i18n::t("kept_deck").to_string()
        } else if self.canvas.keep.is_pinned(id) {
            i18n::t("kept_pinned").to_string()
        } else {
            match crate::keep::idle_days(&crate::keep::settings()) {
                Some(days) => i18n::tf("kept_days", days),
                None => i18n::t("kept_off").to_string(),
            }
        };
        h += GAP + LINE;
        sections.push(section(i18n::t("info_kept"), Self::copyable(body(kept.clone(), &pal), kept, id, cx), &pal));

        // History: each earlier version with the words that made it, and restore.
        let versions = self.desk.expanded.as_ref().and_then(|e| e.info.as_ref()).map(|i| i.versions.iter().map(|v| (v.n, v.at, v.what.clone(), v.how.clone())).collect::<Vec<_>>()).unwrap_or_default();
        let rows: Vec<AnyElement> = versions
            .into_iter()
            .map(|(n, at, what, how)| {
                let id_restore = id.to_string();
                let words = Self::copyable(div().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(pal.fg).child(what.clone()), what, id, cx);
                let how = div().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(pal.muted).child(how.sentence());
                div()
                    .h(px(VERSION_ROW))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(div().flex_none().w(px(92.0)).font_family(style::mono()).text_size(px(10.0)).text_color(pal.muted).child(stamp(at).sentence()))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.0)).child(words).child(how))
                    .child(
                        div()
                            .id(SharedString::from(format!("info-restore-{n}")))
                            .flex_none()
                            .size(px(24.0))
                            .rounded(px(7.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |d| d.bg(pal.key_hover))
                            .tooltip(tip(i18n::t("info_restore")))
                            .child(icon(Icon::Restore, 14.0, pal.fg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.restore_version(id_restore.clone(), n);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        h += GAP + if rows.is_empty() { ROW } else { rows.len() as f32 * VERSION_ROW };
        let history = if rows.is_empty() { div().child(body(i18n::t("info_no_history").to_string(), &pal)) } else { div().flex().flex_col().children(rows) };
        sections.push(section(i18n::t("info_history"), history, &pal));

        (div().flex().flex_col().gap(px(GAP)).children(sections).into_any_element(), h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_version_says_how_it_differs_from_now() {
        let metric = json!({ "type": "Metric", "props": { "value": "1" } });
        let now = json!({ "title": "Water", "size": "2x2", "plate": "sky", "spec": { "type": "Stack", "children": [metric.clone(), metric.clone()] } });
        assert_eq!(diff_line(&now, &now), i18n::t("diff_same"));
        let old = json!({ "title": "Cups", "size": "2x1", "spec": { "type": "Stack", "children": [metric.clone()] } });
        let line = diff_line(&old, &now);
        for part in [i18n::tf("diff_title", "Cups"), i18n::tf("diff_size", "2x1"), i18n::t("diff_no_plate").to_string(), i18n::tf("diff_fewer", 1)] {
            assert!(line.contains(&part), "{part} missing in {line}");
        }
        let mut edited = now.clone();
        edited["spec"]["children"][0]["props"]["value"] = json!("2");
        edited["source"] = json!({ "url": "https://x" });
        assert_eq!(diff_line(&edited, &now), format!("{} · {}", i18n::t("diff_content"), i18n::t("diff_source")));
    }

    #[test]
    fn a_version_says_how_it_was_made() {
        assert_eq!(via_word(&json!({ "provenance": { "gen": { "via": "kit habits" } } })), Some(i18n::tf("gen_kit", "habits")));
        assert_eq!(via_word(&json!({ "provenance": { "gen": { "via": "patch" } } })), Some(i18n::t("gen_patch").to_string()));
        assert_eq!(via_word(&json!({})), None);
    }
}
