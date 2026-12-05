//! A workspace tab's settings menu (right click on a tab in the top bar, bar/wstabs.rs): its name, colour,
//! its type (a tile board or an app workspace, wstype.rs; an app workspace has no tile rows), logo (the dot or one of the curated icons, os-wsfiles logo.rs; an agent-drawn SVG shows as "own"), window layout, its tile history (the bar's dropdown under the tab, bar/history.rs), who adds its tiles, whether it shows the global tiles, how many tiles the agent makes
//! by itself, and "reset to default". It is a context menu (menu.rs) drawn as the top bar's dropdown
//! under the tab (`Module::WsMenu`, above every window); a row with choices opens its page in its place
//! and the dropdown morphs to the page's size.
//!
//! Every change goes through `os-ws set NAME KEY VALUE` (`os-ws reset NAME` for the reset): os-ws writes
//! the key into `~/.config/os/workspaces/<name>.toml`, which overrides the default key by key, and syncs
//! defs.json, which the shell watches. The shell never writes the definition itself.
use crate::menu::{Action, Item};
use crate::workspaces::WsDef;
use crate::wstype::{self, WsType};
use crate::{desktop::Part, i18n, Shell};
use gpui::Context;
use os_ui::icons::Icon;

/// Hints the menu offers (tiles the agent makes by itself on entry; never a limit).
pub(crate) const HINTS: &[i64] = &[0, 2, 4, 6, 8, 12];
const MODES: &[&str] = &["tiled", "monocle", "floating"];
const POLICIES: &[&str] = &["agent", "fixed", "none"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Main,
    Hue,
    Logo,
    Type,
    Layout,
    Tiles,
    Hint,
}

/// What a row of the menu does.
#[derive(Clone, Debug, PartialEq)]
pub enum WsAct {
    /// Show this page of the workspace's menu.
    Open(String, Page),
    /// `os-ws set WS KEY VALUE`.
    Set { ws: String, key: &'static str, value: String },
    /// Type a new name in the input (Enter sets it).
    Rename(String),
    /// `os-ws reset WS`.
    Reset(String),
    /// The workspace's tile history (tilehist.rs), as the bar's dropdown under its tab.
    History(String),
    /// `os-ws order NAME...`: the bar's cartridges in this order (Move left/right, a drag in the bar).
    Order(Vec<String>),
    /// A temporary workspace becomes a definition on its number (workspaces.rs `kept_definition`).
    Keep(i64),
}

impl WsAct {
    /// The os-ws argv this row runs (None: it opens a page or the input).
    pub fn argv(&self) -> Option<Vec<String>> {
        match self {
            WsAct::Set { ws, key, value } => Some(vec!["set".into(), ws.clone(), key.to_string(), value.clone()]),
            WsAct::Reset(ws) => Some(vec!["reset".into(), ws.clone()]),
            WsAct::Order(names) => Some(std::iter::once("order".to_string()).chain(names.iter().cloned()).collect()),
            _ => None,
        }
    }
}

/// One row: its label, icon, what it does (None: a separator), and whether it is a danger row.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub label: String,
    pub icon: Option<Icon>,
    pub act: Option<WsAct>,
    pub danger: bool,
    /// A logo's dot glyph at the row's end.
    pub logo: Option<crate::bar::ui::Rows>,
    /// Shown faint and not usable (Move left on the first cartridge, Move right on the last).
    pub disabled: bool,
}

fn row(label: impl Into<String>, icon: Option<Icon>, act: WsAct) -> Row {
    Row { label: label.into(), icon, act: Some(act), danger: false, logo: None, disabled: false }
}

fn sep() -> Row {
    Row { label: String::new(), icon: None, act: None, danger: false, logo: None, disabled: false }
}

/// The bar's order with `ws` one place left (`left`) or right; None at that end (or not in the bar).
pub(crate) fn shifted(order: &[String], ws: &str, left: bool) -> Option<Vec<String>> {
    let at = order.iter().position(|n| n == ws)?;
    let to = if left { at.checked_sub(1)? } else { Some(at + 1).filter(|t| *t < order.len())? };
    let mut out = order.to_vec();
    out.swap(at, to);
    Some(out)
}

/// Move left and Move right for `ws` in the bar's `order`; a row that cannot move is disabled.
fn move_rows(ws: &str, order: &[String]) -> [Row; 2] {
    let one = |left: bool, key: &'static str, icon: Icon| match shifted(order, ws, left) {
        Some(o) => row(i18n::t(key), Some(icon), WsAct::Order(o)),
        None => Row { disabled: true, ..row(i18n::t(key), Some(icon), WsAct::Order(order.to_vec())) },
    };
    [one(true, "wsm_move_left", Icon::ArrowLeft), one(false, "wsm_move_right", Icon::ArrowRight)]
}

fn hue_name(h: &str) -> &'static str {
    i18n::t(match h {
        "yellow" => "hue_yellow",
        "sky" => "hue_sky",
        "mint" => "hue_mint",
        "pink" => "hue_pink",
        "lilac" => "hue_lilac",
        "stone" => "hue_stone",
        "blue" => "hue_blue",
        "orange" => "hue_orange",
        _ => "hue_none",
    })
}

/// A logo's name in the menu (the icon shows beside it).
pub(crate) fn logo_name(l: &str) -> &'static str {
    i18n::t(match l {
        "dot" => "logo_dot",
        "house" | "home" => "logo_house",
        "briefcase" => "logo_briefcase",
        "code" => "logo_code",
        "terminal" => "logo_terminal",
        "palette" => "logo_palette",
        "music" => "logo_music",
        "gamepad-2" | "gamepad" => "logo_gamepad",
        "scroll-text" => "logo_scroll",
        "file-text" => "logo_file",
        "sparkles" | "sparkle" => "logo_sparkles",
        "crosshair" | "target" => "logo_target",
        "image" => "logo_image",
        "film" => "logo_film",
        "star" => "logo_star",
        "mail" => "logo_mail",
        "calendar" => "logo_calendar",
        "custom" => "logo_custom",
        _ => "logo_other",
    })
}

/// The pick list's name for an icon a definition holds ("target" is the crosshair).
fn canonical_logo(icon: &str) -> &str {
    match icon {
        "target" => "crosshair",
        "sparkle" => "sparkles",
        "gamepad" => "gamepad-2",
        "home" => "house",
        i => i,
    }
}

fn mode_name(m: &str) -> &'static str {
    i18n::t(match m {
        "monocle" => "mode_monocle",
        "floating" => "mode_floating",
        _ => "mode_tiled",
    })
}

fn policy_name(p: &str) -> &'static str {
    i18n::t(match p {
        "fixed" => "pol_fixed",
        "none" => "pol_none",
        _ => "pol_agent",
    })
}

fn hint_name(n: i64) -> String {
    if n == 0 {
        i18n::t("wsm_hint_0").to_string()
    } else {
        i18n::tf("wsm_hint_n", n)
    }
}

/// The label key the UI language edits.
fn label_key() -> &'static str {
    match i18n::lang() {
        i18n::Lang::Tr => "label.tr",
        i18n::Lang::En => "label.en",
    }
}

/// The rows of `page` for workspace `d`; `order` is the bar's order (names), for Move left/right. A
/// choice row marks the current value with a check.
pub fn rows(d: &WsDef, page: Page, order: &[String]) -> Vec<Row> {
    let ws = d.name.clone();
    let set = |key: &'static str, value: &str| WsAct::Set { ws: ws.clone(), key, value: value.to_string() };
    let check = |on: bool| on.then_some(Icon::Check);
    let hue = d.hue.map(|h| h.key()).unwrap_or("");
    let back = || row(i18n::t("wsm_back"), Some(Icon::ChevronLeft), WsAct::Open(ws.clone(), Page::Main));
    // An app workspace shows no tiles: who adds them and the globals do not apply (their values stay).
    let tiles = d.kind == WsType::Tiles;
    match page {
        Page::Main => vec![
            row(i18n::t("wsm_rename"), Some(Icon::Rename), WsAct::Rename(ws.clone())),
            row(i18n::tf("wsm_colour", hue_name(hue)), Some(Icon::Palette), WsAct::Open(ws.clone(), Page::Hue)),
            Row { logo: crate::bar::wstabs::mark_of(&d.icon, &d.name, d.index), ..row(i18n::tf("wsm_logo", logo_name(canonical_logo(&d.icon))), Some(Icon::Image), WsAct::Open(ws.clone(), Page::Logo)) },
            row(i18n::tf("wsm_type", d.kind.name()), Some(d.kind.icon()), WsAct::Open(ws.clone(), Page::Type)),
            row(i18n::tf("wsm_layout", mode_name(&d.mode)), Some(Icon::Grid), WsAct::Open(ws.clone(), Page::Layout)),
            sep(),
            row(i18n::t("wsm_history"), Some(Icon::Clock), WsAct::History(ws.clone())),
        ]
        .into_iter()
        .chain(
            tiles
                .then(|| {
                    [
                        row(i18n::tf("wsm_tiles", policy_name(&d.policy)), Some(Icon::Sparkles), WsAct::Open(ws.clone(), Page::Tiles)),
                        row(i18n::tf("wsm_hint", hint_name(d.compose_hint)), Some(Icon::Sparkles), WsAct::Open(ws.clone(), Page::Hint)),
                        if d.show_global {
                            row(i18n::t("wsm_global_hide"), Some(Icon::EyeOff), set("tiles.show_global", "false"))
                        } else {
                            row(i18n::t("wsm_global_show"), Some(Icon::Eye), set("tiles.show_global", "true"))
                        },
                    ]
                })
                .into_iter()
                .flatten(),
        )
        .chain([sep()])
        // Its place in the bar (the same `os-ws order` a drag runs, bar/wsorder.rs).
        .chain(move_rows(&ws, order))
        .chain([sep()])
        // Out of the bar onto the shelf (bar/cartridge.rs); Home stays, wherever it sits.
        .chain((d.name != "work").then(|| row(i18n::t("wsm_eject"), Some(Icon::Archive), set("enabled", "false"))))
        .chain([Row { danger: true, ..row(i18n::t("wsm_reset"), Some(Icon::Refresh), WsAct::Reset(ws.clone())) }])
        .collect(),
        Page::Hue => {
            let mut out = vec![back(), sep(), row(hue_name(""), check(hue.is_empty()), set("hue", ""))];
            out.extend(os_wsfiles::HUES.iter().map(|h| row(hue_name(h), check(*h == hue), set("hue", h))));
            out
        }
        Page::Logo => {
            // The dot, then the curated icons; an agent's drawing stays checked at the top while it is the logo.
            let current = canonical_logo(&d.icon);
            let mut out = vec![back(), sep()];
            if current == os_wsfiles::logo::CUSTOM {
                out.push(Row { logo: crate::bar::wstabs::mark_of(&d.icon, &d.name, d.index), ..row(logo_name(current), Some(Icon::Check), set("icon", current)) });
            }
            out.extend(os_wsfiles::logo::LOGOS.iter().map(|l| {
                // The check on the current one; each logo's dot glyph at the row's end.
                Row { logo: crate::bar::wstabs::logo_rows(l), ..row(logo_name(l), (*l == current).then_some(Icon::Check), set("icon", l)) }
            }));
            out
        }
        Page::Type => {
            // Each type with its own icon; the current one carries the check (as the logo page).
            let mut out = vec![back(), sep()];
            out.extend(wstype::ALL.iter().map(|t| row(t.name(), Some(if *t == d.kind { Icon::Check } else { t.icon() }), set("type", t.key()))));
            out
        }
        Page::Layout => {
            let mut out = vec![back(), sep()];
            out.extend(MODES.iter().map(|m| row(mode_name(m), check(*m == d.mode), set("layout.mode", m))));
            out
        }
        Page::Tiles => {
            let mut out = vec![back(), sep()];
            out.extend(POLICIES.iter().map(|p| row(policy_name(p), check(*p == d.policy), set("tiles.policy", p))));
            out
        }
        Page::Hint => {
            let mut out = vec![back(), sep()];
            out.extend(HINTS.iter().map(|n| row(hint_name(*n), check(*n == d.compose_hint), set("tiles.compose_hint", &n.to_string()))));
            out
        }
    }
}

/// The menu of a temporary workspace (no definition): Keep turns it into one on its number; disabled
/// when it cannot be kept as it is (a number past 9, or a shelved definition holds it). The other rows
/// change a definition and come with it.
pub fn temp_rows(index: i64, keepable: bool) -> Vec<Row> {
    let keep = row(i18n::t("ws_temp_keep"), Some(Icon::Pin), WsAct::Keep(index));
    vec![Row { disabled: !keepable, ..keep }]
}

/// A menu row being edited in place: the workspace's Rename row and the text typed so far.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuEdit {
    pub row: usize,
    pub ws: String,
    pub text: os_ui::keyfield::KeyField,
}

/// What a key did to the row being edited.
#[derive(Clone, Debug, PartialEq)]
pub enum EditKey {
    /// Typed, erased or ignored: the field stays.
    Typing,
    /// Esc: the field closes, the menu stays.
    Cancel,
    /// Enter with a usable name: the `set` to run.
    Save(WsAct),
}

/// The longest label (os-ws takes 1-32 characters).
const LABEL_MAX: usize = 32;

impl MenuEdit {
    pub fn key(&mut self, key: &str, typed: Option<&str>, m: &gpui::Modifiers, clipboard: &mut dyn os_ui::edit::Clipboard) -> EditKey {
        match key {
            "escape" => EditKey::Cancel,
            "enter" => rename(&self.ws, self.text.text()).map_or(EditKey::Typing, EditKey::Save),
            _ => {
                self.text.set_max_chars(Some(LABEL_MAX));
                self.text.key(key, typed, m.control, m.alt, m.shift, m.platform, clipboard);
                EditKey::Typing
            }
        }
    }
}

/// The bar dropdown to open for workspace `ws`'s menu when the menu in the bar now is `shown`'s (None:
/// none): a page of the same menu stays in its open dropdown, which morphs to the page; another tab's
/// menu (or none) opens the dropdown under `ws`'s tab, whether or not windows cover the desktop.
pub(crate) fn bar_dropdown(shown: Option<i64>, ws: i64) -> Option<crate::topbar::Module> {
    (shown != Some(ws)).then_some(crate::topbar::Module::WsMenu(ws))
}

/// A picked row that keeps its menu open: a page of the workspace menu replaces the rows in place, so
/// `ws_menu_page` still sees the menu (and the bar dropdown) it morphs. Every other row closes the menu
/// before it runs. Were the menu dropped first, the page would ask the bar to open the dropdown that is
/// already open, and the bar's request toggles it shut.
pub(crate) fn keeps_menu(action: &Action) -> bool {
    matches!(action, Action::Ws(WsAct::Open(..)))
}

/// The new name typed for workspace `ws`: the `set` it runs (None: nothing usable was typed).
pub fn rename(ws: &str, text: &str) -> Option<WsAct> {
    let name: String = text.trim().chars().filter(|c| !c.is_control()).take(32).collect();
    (!name.is_empty()).then(|| WsAct::Set { ws: ws.to_string(), key: label_key(), value: name })
}

impl Shell {
    /// Right click on a workspace tab at window x `x`: its settings menu opens under the tab.
    pub(crate) fn ws_tab_menu(&mut self, ws: &str, x: f32) {
        self.ws.menu_x = x;
        self.ws_menu_page(ws, Page::Main);
    }

    fn ws_menu_page(&mut self, ws: &str, page: Page) {
        let (index, title, rows) = match crate::workspaces::temp_index(ws) {
            Some(index) => {
                let keepable = crate::workspaces::kept_definition(index, &self.ws.defs, &self.ws.saved).is_some();
                (index, i18n::tf("overview_ws", index), temp_rows(index, keepable))
            }
            None => {
                let Some(d) = self.ws.by_name(ws).cloned() else { return };
                let order = self.ws.bar_order();
                (d.index, d.label().to_string(), rows(&d, page, &order))
            }
        };
        let items = rows
            .into_iter()
            .map(|r| match r.act {
                None => Item::sep(),
                Some(act) => {
                    let mut it = Item::new(r.label, Action::Ws(act));
                    it.icon = r.icon;
                    it.logo = r.logo;
                    it.disabled = r.disabled;
                    if r.danger {
                        it = it.danger();
                    }
                    it
                }
            })
            .collect();
        self.desk.menu_extra.clear();
        // The menu is the top bar's dropdown under the tab (`Module::WsMenu`): the bar's surface is above
        // every window, so with or without windows it opens there and grows out of the tab like the
        // bar's other dropdowns. A page of the same menu morphs inside the open dropdown.
        let open = bar_dropdown(self.desk.menu.as_ref().and_then(|m| m.bar), index);
        self.open_menu(Part::Desktop, self.ws.menu_x, crate::topbar::BAR_H, title, items);
        if let Some(m) = self.desk.menu.as_mut() {
            m.bar = Some(index);
        }
        if let Some(module) = open {
            self.open_bar_module(module);
        }
    }

    /// Keep on a temporary workspace: its definition is written (confirmed, as the overview's empty one)
    /// and os-ws syncs it; defs.json then brings it into the bar as a cartridge of its own.
    pub(crate) fn keep_temporary(&mut self, index: i64) {
        let Some((name, text)) = crate::workspaces::kept_definition(index, &self.ws.defs, &self.ws.saved) else {
            self.show_caption(i18n::t("card_no_slot"), "", true, 3.0);
            return;
        };
        let tx = self.ws.done_tx.clone();
        std::thread::spawn(move || match os_wsfiles::write_definition(&name, &text, "a temporary workspace kept") {
            Ok(()) => {
                crate::workspaces::os_ws(&["sync"]);
            }
            Err(e) => {
                log::warn!("[ws] keep {name}: {e}");
                let _ = tx.send(crate::workspaces::Done::Failed);
            }
        });
        self.show_caption(i18n::t("ws_temp_kept"), &i18n::tf("overview_ws", index), false, 2.5);
    }

    /// Runs a row of the workspace menu.
    pub(crate) fn ws_act(&mut self, act: WsAct, cx: &mut Context<Self>) {
        match act {
            WsAct::Open(ws, page) => self.ws_menu_page(&ws, page),
            WsAct::History(ws) => self.open_history(&ws),
            // Rename is edited in its own row of the open menu (`menu_rename`); without the menu, nothing.
            WsAct::Rename(_) => {}
            WsAct::Order(names) => self.ws_reorder(names),
            WsAct::Keep(index) => self.keep_temporary(index),
            act => self.ws_run(act),
        }
        cx.notify();
    }

    /// Rename on row `row`: the row becomes a field holding the workspace's label; the menu stays open
    /// and takes the typing (`menu_edit_key`).
    pub(crate) fn menu_rename(&mut self, row: usize, ws: String) {
        let text = self.ws.label_of(&ws);
        if let Some(m) = self.desk.menu.as_mut() {
            m.hover = Some(row);
            m.edit = Some(MenuEdit { row, ws, text: os_ui::keyfield::KeyField::with_text(text) });
            // The keys go to the surface (the dock's own handle when the menu is the Island's segment); in
            // the bar's dropdown the bar has them already and passes them on (`bar_menu_key`).
            if !self.desk.typing && m.bar.is_none() {
                self.desk.focus_input = Some(false);
            }
        }
    }

    /// A key for the row being edited: Enter saves through os-ws and closes the menu, Esc leaves the
    /// field (the menu stays). False when no row is being edited.
    pub(crate) fn menu_edit_key(&mut self, key: &str, typed: Option<&str>, m: &gpui::Modifiers, cx: &mut gpui::App) -> bool {
        let Some(edit) = self.desk.menu.as_mut().and_then(|m| m.edit.as_mut()) else { return false };
        match edit.key(key, typed, m, &mut os_ui::keyfield::AppClipboard(cx)) {
            EditKey::Save(act) => {
                self.desk.menu = None;
                self.ws_run(act);
            }
            EditKey::Cancel => {
                if let Some(m) = self.desk.menu.as_mut() {
                    m.edit = None;
                }
            }
            EditKey::Typing => {}
        }
        true
    }

    /// The bar's cartridges in a new order: shown at once (`Ws::bar_order`), then `os-ws order` renumbers
    /// them and defs.json brings the real numbers; a failure puts the old order back.
    pub(crate) fn ws_reorder(&mut self, mut names: Vec<String>) {
        // Temporary cartridges keep their place by number: only the definitions reorder.
        names.retain(|n| crate::workspaces::temp_index(n).is_none());
        if names == self.ws.bar_order() {
            return;
        }
        self.ws.order_pending = Some((names.clone(), std::time::Instant::now()));
        self.ws_run(WsAct::Order(names));
    }

    /// `os-ws set` / `os-ws reset` / `os-ws order` off the UI thread; a failure shows as a caption.
    pub(crate) fn ws_run(&mut self, act: WsAct) {
        let Some(argv) = act.argv() else { return };
        let tx = self.ws.done_tx.clone();
        std::thread::spawn(move || {
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            let (code, _) = crate::workspaces::os_ws(&refs);
            if code != 0 && code != 3 {
                log::warn!("[ws] os-ws {} exited {code}", refs.join(" "));
                let _ = tx.send(crate::workspaces::Done::Failed);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_is_the_bar_dropdown_under_its_tab() {
        use crate::topbar::Module;
        // Nothing open (on a bare desktop or over windows alike): the dropdown under the tab.
        assert_eq!(bar_dropdown(None, 3), Some(Module::WsMenu(3)));
        // A page of the open menu: it stays in its dropdown (which morphs to the page).
        assert_eq!(bar_dropdown(Some(3), 3), None);
        // Another tab's menu: the dropdown moves across to this tab.
        assert_eq!(bar_dropdown(Some(2), 3), Some(Module::WsMenu(3)));
    }

    /// The bar whose menu is still shown after row `act` is picked in the dropdown under tab `ws`.
    fn after_pick(ws: i64, act: &WsAct) -> Option<i64> {
        keeps_menu(&Action::Ws(act.clone())).then_some(ws)
    }

    #[test]
    fn a_page_row_in_the_bar_dropdown_opens_its_page_and_the_dropdown_stays_open() {
        let d = def();
        // Every row that opens a page (and every page's Back row) keeps the menu: the page asks the bar
        // for no dropdown (a request for the open one toggles it shut) and morphs inside the open one.
        let mut pages = 0;
        for page in [Page::Main, Page::Hue, Page::Logo, Page::Type, Page::Layout, Page::Tiles, Page::Hint] {
            for act in acts(&rows(&d, page, &[])) {
                if let WsAct::Open(..) = act {
                    pages += 1;
                    assert_eq!(bar_dropdown(after_pick(d.index, &act), d.index), None, "{page:?}: {act:?}");
                }
            }
        }
        assert!(pages >= 12, "the main page's six page rows and every page's Back row: {pages}");
        // Rows that run something close the menu (the bar tucks its dropdown away).
        for act in acts(&rows(&d, Page::Hue, &[])).into_iter().filter(|a| matches!(a, WsAct::Set { .. })) {
            assert!(!keeps_menu(&Action::Ws(act)));
        }
        assert!(!keeps_menu(&Action::Ws(WsAct::Keep(7))), "Keep on a temporary workspace runs and closes");
        assert!(!keeps_menu(&Action::Ws(WsAct::History("work".into()))), "the history is a dropdown of its own");
    }

    fn def() -> WsDef {
        crate::workspaces::parse_defs(&serde_json::json!({ "workspaces": [
            { "name": "work", "index": 1, "label": { "en": "Work" }, "hue": "sky", "mode": "tiled",
              "tiles": { "policy": "agent", "compose_hint": 4, "show_global": false } }
        ] }))
        .remove(0)
    }

    #[test]
    fn a_temporary_workspace_offers_keep() {
        assert_eq!(acts(&temp_rows(7, true)), vec![WsAct::Keep(7)]);
        assert_eq!(acts(&temp_rows(12, false)), Vec::<WsAct>::new(), "past 9: shown, not usable");
        assert_eq!(temp_rows(7, true)[0].label, i18n::t("ws_temp_keep"));
        assert_eq!(WsAct::Keep(7).argv(), None, "the shell writes the definition, not os-ws set");
    }

    /// What the usable rows do (a disabled row does nothing).
    fn acts(rows: &[Row]) -> Vec<WsAct> {
        rows.iter().filter(|r| !r.disabled).filter_map(|r| r.act.clone()).collect()
    }

    fn sets(rows: &[Row]) -> Vec<Vec<String>> {
        acts(rows).iter().filter_map(WsAct::argv).collect()
    }

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn the_main_page_opens_the_pages_and_toggles_globals() {
        let d = def();
        let main = rows(&d, Page::Main, &[]);
        let a = acts(&main);
        assert_eq!(a[0], WsAct::Rename("work".into()));
        for p in [Page::Hue, Page::Logo, Page::Type, Page::Layout, Page::Tiles, Page::Hint] {
            assert!(a.contains(&WsAct::Open("work".into(), p)), "{p:?}");
        }
        assert_eq!(sets(&main), vec![v(&["set", "work", "tiles.show_global", "true"]), v(&["reset", "work"])], "Home is never ejected");
        let mut fun = d.clone();
        fun.name = "fun".into();
        assert_eq!(sets(&rows(&fun, Page::Main, &[]))[1], v(&["set", "fun", "enabled", "false"]), "eject: onto the shelf, before reset");
        // Home moved off number 1 still never ejects; another workspace at 1 does.
        let mut home = d.clone();
        home.index = 3;
        assert!(!sets(&rows(&home, Page::Main, &[])).iter().any(|a| a.get(2).map(String::as_str) == Some("enabled")));
        fun.index = 1;
        assert!(sets(&rows(&fun, Page::Main, &[])).contains(&v(&["set", "fun", "enabled", "false"])));
        assert!(main.last().unwrap().danger, "reset is the danger row, last");
        // Showing them already: the row hides them.
        let mut shown = d.clone();
        shown.show_global = true;
        assert_eq!(sets(&rows(&shown, Page::Main, &[]))[0], v(&["set", "work", "tiles.show_global", "false"]));
    }

    #[test]
    fn move_left_and_right_are_disabled_at_the_ends() {
        let order = v(&["work", "focus", "fun"]);
        let moves = |name: &str| -> Vec<(String, bool, Option<WsAct>)> {
            let mut d = def();
            d.name = name.into();
            rows(&d, Page::Main, &order)
                .into_iter()
                .filter(|r| matches!(r.act, Some(WsAct::Order(_))))
                .map(|r| (r.label, r.disabled, r.act))
                .collect()
        };
        let first = moves("work");
        assert_eq!(first.len(), 2);
        assert_eq!((first[0].0.as_str(), first[0].1), (i18n::t("wsm_move_left"), true), "the first cannot go left");
        assert_eq!((first[1].0.as_str(), first[1].1), (i18n::t("wsm_move_right"), false));
        assert_eq!(first[1].2, Some(WsAct::Order(v(&["focus", "work", "fun"]))));
        let mid = moves("focus");
        assert!(!mid[0].1 && !mid[1].1, "the middle one goes both ways");
        assert_eq!(mid[0].2, Some(WsAct::Order(v(&["focus", "work", "fun"]))));
        assert_eq!(mid[1].2, Some(WsAct::Order(v(&["work", "fun", "focus"]))));
        let last = moves("fun");
        assert!(!last[0].1 && last[1].1, "the last cannot go right");
        // Not in the order (or the only one): both disabled.
        assert!(moves("other").iter().all(|m| m.1));
        // The command they run: the same `os-ws order` a drag does.
        assert_eq!(WsAct::Order(v(&["focus", "work"])).argv(), Some(v(&["order", "focus", "work"])));
        // The icons come from the OS set.
        let d = def();
        let r = rows(&d, Page::Main, &order);
        let icons: Vec<Option<Icon>> = r.iter().filter(|r| matches!(r.act, Some(WsAct::Order(_)))).map(|r| r.icon).collect();
        assert_eq!(icons, vec![Some(Icon::ArrowLeft), Some(Icon::ArrowRight)]);
    }

    #[test]
    fn the_history_row_opens_the_workspaces_history() {
        let main = rows(&def(), Page::Main, &[]);
        let h = main.iter().find(|r| r.act == Some(WsAct::History("work".into()))).expect("a History row");
        assert_eq!(h.label, i18n::t("wsm_history"));
        assert_eq!(h.icon, Some(Icon::Clock));
        assert!(!h.danger);
        assert_eq!(WsAct::History("work".into()).argv(), None, "it runs no os-ws command");
        // It sits with the tile rows, after the window rows.
        let at = |a: &WsAct| main.iter().position(|r| r.act.as_ref() == Some(a)).unwrap();
        assert!(at(&WsAct::Open("work".into(), Page::Layout)) < at(&WsAct::History("work".into())));
        assert!(at(&WsAct::History("work".into())) < at(&WsAct::Open("work".into(), Page::Tiles)));
    }

    #[test]
    fn every_choice_maps_to_an_os_ws_key_os_ws_accepts() {
        let d = def();
        let hue = sets(&rows(&d, Page::Hue, &[]));
        assert_eq!(hue[0], v(&["set", "work", "hue", ""]), "none: neutral");
        assert_eq!(hue.len(), 1 + os_wsfiles::HUES.len());
        assert!(hue.contains(&v(&["set", "work", "hue", "mint"])));
        assert_eq!(sets(&rows(&d, Page::Layout, &[])), vec![v(&["set", "work", "layout.mode", "tiled"]), v(&["set", "work", "layout.mode", "monocle"]), v(&["set", "work", "layout.mode", "floating"])]);
        assert_eq!(sets(&rows(&d, Page::Tiles, &[])), vec![v(&["set", "work", "tiles.policy", "agent"]), v(&["set", "work", "tiles.policy", "fixed"]), v(&["set", "work", "tiles.policy", "none"])]);
        let hints = sets(&rows(&d, Page::Hint, &[]));
        assert_eq!(hints.len(), HINTS.len());
        assert_eq!(hints[2], v(&["set", "work", "tiles.compose_hint", "4"]));
        let logos = sets(&rows(&d, Page::Logo, &[]));
        assert_eq!(logos.len(), os_wsfiles::logo::LOGOS.len(), "the dot and the curated icons");
        assert_eq!(logos[0], v(&["set", "work", "icon", "dot"]));
        assert!(logos.contains(&v(&["set", "work", "icon", "gamepad-2"])));
        // Only keys `os-ws set` takes (os-workspaces userset.rs SET_KEYS).
        let keys = ["label.en", "label.tr", "hue", "icon", "type", "layout.mode", "tiles.policy", "tiles.show_global", "tiles.compose_hint", "enabled"];
        for p in [Page::Main, Page::Hue, Page::Logo, Page::Type, Page::Layout, Page::Tiles, Page::Hint] {
            for a in acts(&rows(&d, p, &[])) {
                if let WsAct::Set { key, .. } = a {
                    assert!(keys.contains(&key), "{key}");
                }
            }
        }
    }

    #[test]
    fn the_current_value_is_checked_and_pages_lead_back() {
        let d = def();
        for (page, current) in [(Page::Hue, "hue_sky"), (Page::Type, "wst_tiles"), (Page::Layout, "mode_tiled"), (Page::Tiles, "pol_agent")] {
            let r = rows(&d, page, &[]);
            assert_eq!(r[0].act, Some(WsAct::Open("work".into(), Page::Main)), "{page:?}: back first");
            let checked: Vec<&Row> = r.iter().filter(|r| r.icon == Some(Icon::Check)).collect();
            assert_eq!(checked.len(), 1, "{page:?}");
            assert_eq!(checked[0].label, i18n::t(current));
        }
    }

    #[test]
    fn the_type_row_switches_between_tiles_and_apps() {
        let d = def();
        let main = rows(&d, Page::Main, &[]);
        let ty = main.iter().find(|r| r.act == Some(WsAct::Open("work".into(), Page::Type))).expect("a Type row");
        assert_eq!(ty.label, i18n::tf("wsm_type", i18n::t("wst_tiles")));
        assert_eq!(ty.icon, Some(Icon::Grid));
        let page = rows(&d, Page::Type, &[]);
        assert_eq!(sets(&page), vec![v(&["set", "work", "type", "tiles"]), v(&["set", "work", "type", "apps"])]);
        assert_eq!(page[2].icon, Some(Icon::Check), "the current type is checked");
        assert_eq!(page[3].icon, Some(Icon::AppWindow), "the other keeps its icon");
        // An app workspace: the type row says so, the check moves, and the tile rows go (their values stay).
        let mut apps = d.clone();
        apps.kind = WsType::Apps;
        let main = rows(&apps, Page::Main, &[]);
        let ty = main.iter().find(|r| r.act == Some(WsAct::Open("work".into(), Page::Type))).unwrap();
        assert_eq!(ty.icon, Some(Icon::AppWindow));
        let page = rows(&apps, Page::Type, &[]);
        assert_eq!((page[2].icon, page[3].icon), (Some(Icon::Grid), Some(Icon::Check)));
        let a = acts(&main);
        assert!(!a.contains(&WsAct::Open("work".into(), Page::Tiles)) && !a.contains(&WsAct::Open("work".into(), Page::Hint)));
        assert_eq!(sets(&main), vec![v(&["reset", "work"])], "no globals toggle");
        assert!(main.iter().any(|r| r.act == Some(WsAct::History("work".into()))), "the tile history stays");
    }

    #[test]
    fn the_logo_page_checks_the_current_logo() {
        let mut d = def();
        d.icon = "target".into();
        let r = rows(&d, Page::Logo, &[]);
        let checked: Vec<&Row> = r.iter().filter(|r| r.icon == Some(Icon::Check)).collect();
        assert_eq!(checked.len(), 1);
        assert_eq!(checked[0].act, Some(WsAct::Set { ws: "work".into(), key: "icon", value: "crosshair".into() }), "an older name is its icon");
        // An agent's drawing: its own row, checked, on top.
        d.icon = "custom".into();
        let r = rows(&d, Page::Logo, &[]);
        assert_eq!(r[2].icon, Some(Icon::Check));
        assert_eq!(r[2].label, logo_name("custom"));
        assert_eq!(r.len(), 3 + os_wsfiles::logo::LOGOS.len());
        // Home's dot.
        d.icon = "dot".into();
        assert_eq!(rows(&d, Page::Logo, &[])[2].icon, Some(Icon::Check));
    }

    #[test]
    fn rename_edits_the_row_in_place_until_enter_or_escape() {
        let no = gpui::Modifiers::default();
        let ctrl = gpui::Modifiers { control: true, ..Default::default() };
        let clip = &mut crate::field::TestClipboard::default();
        let mut e = MenuEdit { row: 0, ws: "work".into(), text: os_ui::keyfield::KeyField::with_text("Home") };
        assert_eq!(e.key("backspace", None, &no, clip), EditKey::Typing);
        assert_eq!(e.key("d", Some("d"), &no, clip), EditKey::Typing);
        assert_eq!(e.text.text(), "Homd");
        assert_eq!(e.key("up", None, &no, clip), EditKey::Typing, "arrows do not leave the field");
        assert_eq!(e.text.text(), "Homd");
        // The field edits like any other: a word goes with Ctrl+Backspace, Ctrl+Z brings it back.
        assert_eq!(e.key("backspace", None, &ctrl, clip), EditKey::Typing);
        assert_eq!(e.text.text(), "");
        e.key("z", None, &ctrl, clip);
        assert_eq!(e.text.text(), "Homd");
        assert_eq!(e.key("enter", None, &no, clip), EditKey::Save(WsAct::Set { ws: "work".into(), key: label_key(), value: "Homd".into() }));
        assert_eq!(e.key("escape", None, &no, clip), EditKey::Cancel);
        // Nothing usable: Enter keeps the field.
        let mut empty = MenuEdit { row: 0, ws: "work".into(), text: os_ui::keyfield::KeyField::with_text("x") };
        empty.key("backspace", None, &no, clip);
        assert_eq!(empty.key("enter", None, &no, clip), EditKey::Typing);
        // At most 32 characters.
        empty.key("a", Some(&"a".repeat(40)), &no, clip);
        assert_eq!(empty.text.text().chars().count(), 32);
        // Nothing typed in rename mode ever reaches the agent: the field is the menu row's own (the dock
        // input is never opened), and the only thing a key can produce is the label's `os-ws set`.
        let mut e = MenuEdit { row: 0, ws: "work".into(), text: os_ui::keyfield::KeyField::new() };
        for (k, typed) in [("a", Some("ask the agent")), ("enter", None), ("tab", None), ("space", Some(" ")), ("ctrl-enter", None), ("enter", None)] {
            match e.key(k, typed, &no, clip) {
                EditKey::Typing | EditKey::Cancel => {}
                EditKey::Save(WsAct::Set { ws, key, .. }) => assert!(ws == "work" && key.starts_with("label."), "{key}"),
                EditKey::Save(other) => panic!("rename produced {other:?}"),
            }
        }
    }

    #[test]
    fn a_rename_sets_the_label_in_the_ui_language() {
        assert_eq!(rename("work", "  Deep work \n"), Some(WsAct::Set { ws: "work".into(), key: label_key(), value: "Deep work".into() }));
        assert_eq!(rename("work", "   "), None);
        let long = "x".repeat(80);
        let Some(WsAct::Set { value, .. }) = rename("work", &long) else { panic!() };
        assert_eq!(value.chars().count(), 32);
    }
}
