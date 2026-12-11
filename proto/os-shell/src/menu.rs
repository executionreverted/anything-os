//! Right-click context menus. Everything has one: tiles, elements inside tiles, the desktop, the orb, dock apps.
//! The OS adds built-in items; the agent can add its own through render_ui (`menu` on the tile, or
//! `props.menu` on any element): [{"label", "icon"?, one of "prompt" | "url" | "file" | "copy" |
//! "refresh": true | "ask", "danger"?, "confirm"?}]. A tile's own items sit under a separator; the ones
//! that run through the agent carry its sparkles icon and reference the tile; a `confirm` question is
//! asked first (os-mcp only accepts a destructive item that way).
//!
//! A desktop menu is a mini-island: G2 glass that grows from the pointer (POP; on Lean it opens in
//! two steps), its rows sharing one highlight slab that slides to the hovered row (SLAB). A danger
//! row turns red only while hovered (R3). Dock menus (orb, app keys) are the Island's top segment.
use crate::fx::Fx;
use crate::i18n::Sentence;
use crate::island::{slab_el, Slab, Target};
use crate::{apps, desktop::Part, i18n, style, Shell};
use gpui::{div, point, prelude::*, px, size, AnyElement, Bounds, ClipboardItem, Context, MouseButton};
use os_genui::Local;
use os_ui::icons::{icon, Icon};
use os_ui::look::{look, Tier};
use os_ui::motion::{melt, reveal, Animated, Clock, Preset, RectSpring, REVEAL_SHIFT};
use serde_json::Value;
use std::time::{Duration, Instant};

pub(crate) const MENU_W: f32 = 248.0;
const ITEM_H: f32 = 32.0;
const SEP_H: f32 = 9.0;
const HEAD_H: f32 = 28.0;
const PAD: f32 = 6.0;
/// A desktop menu grows out of a pill this size at the pointer.
const BUD: f32 = 24.0;
/// On Lean a menu opens in two steps: half grown, then whole after this long.
const LEAN_STEP: Duration = Duration::from_millis(40);

#[derive(Clone)]
pub enum Action {
    /// Send a prompt to the agent.
    Prompt(String),
    /// Open the text input prefilled with this text.
    Ask(String),
    /// Run a shell slash command (/new, /heartbeat...).
    Slash(&'static str),
    OpenTile(String),
    Refresh(String),
    Resize(String),
    Remove(String),
    ToggleEdit,
    Settings,
    Launch(&'static str),
    Url(String),
    Copy(String),
    /// Attach a tile to the next message (like an @mention).
    Refer(String),
    /// Mark a workspace stale and compose it now (tiles of intent workspaces).
    WsRefresh(String),
    /// A link from a workspace tile: show its host first (the composer may have read it on the web).
    UrlAsk(String),
    /// Open the app launcher.
    Launcher,
    /// Open the tile catalog (catalog.rs).
    Catalog,
    /// A tile's Info view: where it came from, its sources, its history (info.rs).
    Info(String),
    /// Pin or unpin a tile (pinned tiles stay; keep.rs).
    Pin(String),
    /// Turn a running tile's autoplay on or off (play.rs).
    Autoplay(String, bool),
    /// Open a file or folder with its default app.
    OpenFile(String),
    /// A prompt about a tile (an agent item of its menu): the tile is referenced, `confirm` asked first.
    TilePrompt { id: String, prompt: String, confirm: Option<String> },
    /// Write the tile's .tile file to ~/Documents/Tiles (portable.rs).
    Export(String),
    /// A row of a workspace tab's settings menu (wsmenu.rs).
    Ws(crate::wsmenu::WsAct),
    /// Focus this window (a row of an app key's window list).
    Focus(apps::OpenWindow),
    /// Open a tile's edit sheet, at a field if one is named (tileedit.rs).
    Edit(String, Option<String>),
}

#[derive(Clone)]
pub struct Item {
    pub label: String,
    /// None draws a separator.
    pub action: Option<Action>,
    pub danger: bool,
    /// A line icon before the label; when any row of a menu has one, every row keeps its slot.
    pub icon: Option<Icon>,
    /// A workspace logo's dot glyph at the row's end (the workspace menu's logo rows).
    pub logo: Option<crate::bar::ui::Rows>,
    /// Shown but not usable (the workspace menu's Move left on the first cartridge): faint, never
    /// hovered, selected or run.
    pub disabled: bool,
}

impl Item {
    pub fn new(label: impl Into<String>, action: Action) -> Self {
        Self { label: label.into(), action: Some(action), danger: false, icon: None, logo: None, disabled: false }
    }
    /// Whether the row can be hovered, selected and run.
    pub fn usable(&self) -> bool {
        self.action.is_some() && !self.disabled
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn sep() -> Self {
        Self { label: String::new(), action: None, danger: false, icon: None, logo: None, disabled: false }
    }
}

/// A closed desktop menu tucking back into the point it grew from: its rows leave at once, the
/// empty glass folds in (TUCK) and melts away. Full tier only; Lean menus close in one frame.
pub struct MenuTrail {
    part: Part,
    rect: RectSpring,
    start: Bounds<gpui::Pixels>,
    clock: Clock,
}

pub struct Menu {
    pub part: Part,
    pub x: f32,
    pub y: f32,
    pub title: String,
    pub items: Vec<Item>,
    /// The hovered (or keyboard-selected) item, an index into `items`.
    pub hover: Option<usize>,
    /// The window list of this app key (its id): pressing the key again opens a new window.
    pub instances: Option<&'static str>,
    /// A row being edited in place (the workspace menu's Rename, wsmenu.rs): the menu stays open
    /// and takes the typing until Enter or Esc.
    pub edit: Option<crate::wsmenu::MenuEdit>,
    /// Drawn in the top bar's dropdown under this workspace's tab (the workspace menu, wsmenu.rs): the
    /// bar's surface is above every window, so it always opens where it was asked for.
    pub bar: Option<i64>,
    /// The mini-island's rect (desktop menus; it starts as a pill at the pointer).
    rect: Option<RectSpring>,
    slab: Slab,
    clock: Clock,
    opened: Instant,
    moving: bool,
}

impl Menu {
    /// True while the menu still grows or its slab slides. `dt` is the frame step in seconds.
    pub fn animating(&mut self, _dt: f32) -> bool {
        self.moving
    }

    /// Moves the keyboard selection to the next (or previous) item that has an action.
    pub fn move_hover(&mut self, delta: isize) {
        let rows: Vec<usize> = self.items.iter().enumerate().filter(|(_, it)| it.usable()).map(|(i, _)| i).collect();
        if rows.is_empty() {
            return;
        }
        let at = self.hover.and_then(|h| rows.iter().position(|r| *r == h));
        let next = match at {
            Some(p) => (p as isize + delta).rem_euclid(rows.len() as isize) as usize,
            None if delta < 0 => rows.len() - 1,
            None => 0,
        };
        self.hover = Some(rows[next]);
    }

    /// The hovered item's action.
    pub fn hovered_action(&self) -> Option<Action> {
        self.hover.and_then(|h| self.items.get(h)).filter(|it| it.usable()).and_then(|it| it.action.clone())
    }

    /// Top of each item inside the menu (below the padding and the title).
    fn tops(&self) -> Vec<f32> {
        let mut y = PAD + HEAD_H;
        self.items
            .iter()
            .map(|it| {
                let top = y;
                y += if it.action.is_some() { ITEM_H } else { SEP_H };
                top
            })
            .collect()
    }
}

/// Agent items at most per menu (os-mcp allows six per tile; an element adds its own).
const AGENT_ITEMS: usize = 8;

/// The action of a local step (a chip or a menu item that does not need the agent) on tile `id`.
pub fn local_action(id: &str, step: Local) -> Action {
    match step {
        Local::Url(u) => Action::Url(u),
        Local::File(f) => Action::OpenFile(f),
        Local::Copy(c) => Action::Copy(c),
        Local::Refresh => Action::Refresh(id.to_string()),
        Local::Edit(field) => Action::Edit(id.to_string(), Some(field).filter(|f| !f.is_empty())),
    }
}

/// The prompt that asks the agent to refresh a plain tile: the id quoted exactly as the tile has it, so
/// the agent passes that string as render_ui's or tile_patch's `id` (never the title or the file path).
pub fn refresh_prompt(title: &str, id: &str) -> String {
    let title = if title.trim().is_empty() { id } else { title.trim() };
    format!(
        "Refresh the tile \"{title}\" with up-to-date data. Its id is \"{id}\": pass exactly id: \"{id}\" to \
         tile_patch or render_ui, keeping its size and place."
    )
}

/// Parses agent-defined items (unknown shapes are skipped). On a tile (`tile` = its id) a prompt
/// references the tile and `refresh` refreshes it; an element's menu has no tile of its own.
pub fn from_json(v: &Value, tile: Option<&str>) -> Vec<Item> {
    let Some(arr) = v.as_array() else { return Vec::new() };
    arr.iter()
        .filter_map(|x| {
            let label = x["label"].as_str()?.to_string();
            let named = x["icon"].as_str().and_then(|n| Icon::ALL.iter().copied().find(|i| i.name() == n));
            let (action, glyph) = if let Some(p) = x["prompt"].as_str() {
                let confirm = x["confirm"].as_str().map(str::trim).filter(|c| !c.is_empty()).map(String::from);
                let action = match tile {
                    Some(id) => Action::TilePrompt { id: id.to_string(), prompt: p.to_string(), confirm },
                    None => Action::Prompt(p.to_string()),
                };
                (action, Icon::Sparkles)
            } else if let Some(a) = x["ask"].as_str() {
                (Action::Ask(a.to_string()), Icon::Ask)
            } else {
                let step = Local::of(x).filter(|s| tile.is_some() || *s != Local::Refresh)?;
                let glyph = match &step {
                    Local::Url(_) => Icon::ExternalLink,
                    Local::File(_) => Icon::File,
                    Local::Copy(_) => Icon::Copy,
                    Local::Refresh => Icon::Refresh,
                    Local::Edit(_) => Icon::Rename,
                };
                (local_action(tile.unwrap_or_default(), step), named.unwrap_or(glyph))
            };
            let item = Item::new(label, action).icon(glyph);
            Some(if x["danger"].as_bool() == Some(true) { item.danger() } else { item })
        })
        .take(AGENT_ITEMS)
        .collect()
}

fn height(items: &[Item]) -> f32 {
    PAD * 2.0 + HEAD_H + items.iter().map(|i| if i.action.is_some() { ITEM_H } else { SEP_H }).sum::<f32>()
}

/// Drops leading, trailing and doubled separators.
fn tidy(items: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for it in items {
        if it.action.is_none() && out.last().map_or(true, |l| l.action.is_none()) {
            continue;
        }
        out.push(it);
    }
    while out.last().map_or(false, |l| l.action.is_none()) {
        out.pop();
    }
    out
}

impl Shell {
    pub(crate) fn open_menu(&mut self, part: Part, x: f32, y: f32, title: String, items: Vec<Item>) {
        let items = tidy(items);
        if items.is_empty() {
            return;
        }
        self.desk.menu = Some(Menu {
            part,
            x,
            y,
            title,
            items,
            hover: None,
            instances: None,
            edit: None,
            bar: None,
            rect: None,
            slab: Slab::new(),
            clock: Clock::new(),
            opened: Instant::now(),
            moving: true,
        });
        self.fx(Fx::MenuOpen, Some((x, y)));
    }

    pub(crate) fn tile_menu(&mut self, id: &str, x: f32, y: f32) {
        let extra = std::mem::take(&mut self.desk.menu_extra);
        self.canvas.keep.touch(id);
        let Some(view) = self.canvas.views.get(id) else { return };
        // Edit… is always the first row: the same place on every tile (tileedit.rs).
        let mut items = Vec::new();
        if !view.deck {
            items.push(Item::new(i18n::t("m_edit"), Action::Edit(id.to_string(), None)).icon(Icon::Rename));
            items.push(Item::sep());
        }
        items.extend(extra);
        items.push(Item::sep());
        if let Some(m) = &view.menu {
            // Agent items can bind live data too.
            let data = self.sources.states.get(id).and_then(|s| s.data.as_ref());
            items.extend(from_json(&crate::datasrc::bind(m, data, Some(&view.state)), Some(id)));
            items.push(Item::sep());
        }
        let title = view.title.clone();
        let ws = self.tile_ws(id);
        if ws.is_some() {
            for it in items.iter_mut() {
                if let Some(Action::Url(u)) = &it.action {
                    it.action = Some(Action::UrlAsk(u.clone()));
                }
            }
        }
        let open_here = self.desk.expanded.as_ref().filter(|e| e.id == id);
        if open_here.map_or(true, |e| e.info.is_some()) && self.can_expand(id) {
            items.push(Item::new(i18n::t("m_open"), Action::OpenTile(id.to_string())).icon(Icon::Maximize));
        }
        if open_here.map_or(true, |e| e.info.is_none()) {
            items.push(Item::new(i18n::t("m_info"), Action::Info(id.to_string())).icon(Icon::Info));
        }
        let pinned = self.canvas.keep.is_pinned(id);
        if ws.is_none() && !view.deck {
            let (label, glyph) = if pinned { (i18n::t("m_unpin"), Icon::PinOff) } else { (i18n::t("m_pin"), Icon::Pin) };
            items.push(Item::new(label, Action::Pin(id.to_string())).icon(glyph));
        }
        if self.ticks(id) {
            let on = self.autoplay_on(id);
            let (label, glyph) = if on { (i18n::t("m_autoplay_off"), Icon::Pause) } else { (i18n::t("m_autoplay_on"), Icon::Play) };
            items.push(Item::new(label, Action::Autoplay(id.to_string(), !on)).icon(glyph));
        }
        items.push(Item::new(i18n::t("m_refer"), Action::Refer(id.to_string())).icon(Icon::Paperclip));
        if !view.deck {
            items.push(Item::new(i18n::t("m_export"), Action::Export(id.to_string())).icon(Icon::Share));
        }
        if view.source.is_some() {
            items.push(Item::new(i18n::t("m_refresh_now"), Action::Refresh(id.to_string())).icon(Icon::Refresh));
        } else {
            items.push(Item::new(i18n::t("m_refresh_agent"), Action::Refresh(id.to_string())).icon(Icon::Refresh));
            items.push(Item::new(i18n::t("m_make_live"), Action::Prompt(format!(
                "Convert the '{title}' tile (id: {id}) into a live tile: give it a source (url or command) and bind its values, so the OS keeps it updated."
            ))).icon(Icon::Sparkles));
        }
        if let Some(ws) = ws {
            items.push(Item::new(i18n::t("workspace_refresh"), Action::WsRefresh(ws)).icon(Icon::Refresh));
        }
        let (w, h) = self.canvas.size_of(id);
        items.push(Item::sep());
        items.push(Item::new(i18n::tf("m_resize", format!("{w}×{h}")), Action::Resize(id.to_string())).icon(Icon::Maximize));
        items.push(Item::new(if self.desk.edit { i18n::t("m_done_edit") } else { i18n::t("m_edit_layout") }, Action::ToggleEdit).icon(Icon::Grid));
        items.push(Item::sep());
        items.push(Item::new(i18n::t("m_remove"), Action::Remove(id.to_string())).danger().icon(Icon::Trash));
        self.open_menu(Part::Desktop, x, y, title, items);
    }

    pub(crate) fn desktop_menu(&mut self, x: f32, y: f32) {
        self.desk.menu_extra.clear();
        let items = vec![
            Item::new(i18n::t("m_new_tile"), Action::Catalog),
            Item::new(i18n::t("m_talk"), Action::Ask(String::new())),
            Item::sep(),
            Item::new(if self.desk.edit { i18n::t("m_done_edit") } else { i18n::t("m_edit_layout") }, Action::ToggleEdit),
            Item::new(i18n::t("m_heartbeat"), Action::Slash("/heartbeat")),
            Item::sep(),
            Item::new(i18n::t("app_settings"), Action::Settings),
        ];
        self.open_menu(Part::Desktop, x, y, i18n::t("m_desktop").to_string(), items);
    }

    pub(crate) fn orb_menu(&mut self, x: f32, y: f32) {
        let mut items = vec![Item::new(i18n::t("m_talk"), Action::Ask(String::new())), Item::new(i18n::t("m_sessions"), Action::Slash("/sessions"))];
        if let Some(effort) = self.effort_label() {
            items.push(Item::new(format!("{} {effort}", i18n::t("m_effort")), Action::Slash("/effort")));
        }
        items.extend([
            Item::new(i18n::t("m_heartbeat"), Action::Slash("/heartbeat")),
            Item::sep(),
            Item::new(i18n::t("app_settings"), Action::Settings),
            Item::sep(),
            Item::new(i18n::t("m_new_session"), Action::Slash("/new")).danger(),
        ]);
        self.open_menu(Part::Dock, x, y, i18n::t("agent").to_string(), items);
    }

    pub(crate) fn app_menu(&mut self, app: &'static apps::App, x: f32, y: f32) {
        let label = i18n::t(app.label_key);
        let mut items = Vec::new();
        if app.id == "catalog" {
            items.push(Item::new(i18n::t("m_open"), Action::Launcher));
        } else if app.cmd.is_empty() {
            if app.id == "settings" {
                items.push(Item::new(i18n::t("m_open"), Action::Settings));
            }
        } else {
            let open = self.running.is_open(app.class);
            items.push(Item::new(if open { i18n::t("m_new_window") } else { i18n::t("m_open") }, Action::Launch(app.cmd)));
        }
        items.push(Item::new(i18n::t("m_ask_about"), Action::Ask(format!("[{label}] "))));
        self.open_menu(Part::Dock, x, y, label.to_string(), items);
    }

    pub(crate) fn run_action(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::Prompt(p) => self.user_prompt(p),
            Action::Ask(prefill) => {
                self.open_input();
                self.with_input(cx, move |input, window, cx| input.set_text(prefill, window, cx));
            }
            Action::Slash(cmd) => self.command_or_prompt(cmd.to_string()),
            Action::OpenTile(id) => {
                self.open_tile(&id);
            }
            Action::Refresh(id) => {
                if !self.sources.refresh_now(&id) {
                    let title = self.canvas.views.get(&id).map(|v| v.title.clone()).unwrap_or_default();
                    self.user_prompt(refresh_prompt(&title, &id));
                }
            }
            Action::Resize(id) => self.cycle_size(&id),
            Action::Remove(id) => {
                if self.desk.expanded.as_ref().map_or(false, |e| e.id == id) {
                    self.desk.expanded = None;
                }
                self.remove_tile(&id);
                self.fx(Fx::AtticIn, None);
            }
            Action::ToggleEdit => self.toggle_edit(),
            Action::Settings => {
                self.settings_open = !self.settings_open;
                self.settings_filter.clear();
            }
            Action::Launch(cmd) => apps::spawn(cmd),
            Action::Url(u) => apps::spawn(&format!("xdg-open '{}'", u.replace('\'', "%27"))),
            Action::Refer(id) => self.refer(&id),
            Action::WsRefresh(ws) => self.refresh_workspace(ws),
            Action::UrlAsk(u) => {
                self.ws.notify(crate::workspaces::NoticeKind::OpenUrl(u), None, None);
            }
            Action::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.show_caption(i18n::t("m_copied"), "", false, 1.2);
            }
            Action::Launcher => self.open_launcher(crate::launcher::Mode::Apps),
            Action::Catalog => self.open_catalog(),
            Action::Info(id) => self.open_info(&id),
            Action::Pin(id) => self.canvas.keep.toggle_pin(&id),
            Action::Autoplay(id, on) => self.canvas.keep.set_autoplay(&id, on),
            Action::OpenFile(path) => crate::info::open_file(&path),
            Action::TilePrompt { id, prompt, confirm } => self.tile_prompt(&id, prompt, confirm),
            Action::Export(id) => self.export_tile(&id),
            Action::Ws(act) => self.ws_act(act, cx),
            Action::Focus(w) => w.raise(),
            Action::Edit(id, at) => self.open_tile_edit(&id, at),
        }
        cx.notify();
    }

    /// A prompt about a tile (a chip, a Button or an agent menu item): the tile counts as used and is
    /// referenced in the message; a confirm question goes to the Island first, as Yes / Cancel chips.
    pub(crate) fn tile_prompt(&mut self, id: &str, prompt: String, confirm: Option<String>) {
        self.canvas.keep.touch(id);
        let title = self.canvas.views.get(id).map(|v| v.title.clone()).unwrap_or_default();
        let text = format!("{prompt}\n\n[About the tile \"{title}\" (id: {id})]");
        match confirm {
            Some(question) => {
                let chip = |label: &str, action, primary| crate::island::Choice { label: label.to_string(), action, primary };
                self.island.choices = Some(crate::island::Choices {
                    title: question,
                    items: vec![chip(i18n::t("confirm_yes"), crate::island::ChoiceAction::Send(text), true), chip(i18n::t("cancel"), crate::island::ChoiceAction::Dismiss, false)],
                    transient: false,
                });
            }
            None => self.user_prompt(text),
        }
    }

    /// Runs the open menu's hovered item (Enter).
    pub(crate) fn run_hovered(&mut self, cx: &mut Context<Self>) {
        let hover = self.desk.menu.as_ref().and_then(|m| m.hover);
        if let (Some(i), Some(Action::Ws(crate::wsmenu::WsAct::Rename(ws)))) = (hover, self.desk.menu.as_ref().and_then(Menu::hovered_action)) {
            self.menu_rename(i, ws);
            return;
        }
        if let Some(action) = self.desk.menu.as_ref().and_then(Menu::hovered_action) {
            self.pick_menu_row(action, cx);
        }
    }

    /// Runs a picked row of the open menu: the menu closes first, unless the row opens a page of the
    /// workspace menu, which replaces the rows in place (`wsmenu::keeps_menu`).
    fn pick_menu_row(&mut self, action: Action, cx: &mut Context<Self>) {
        if !crate::wsmenu::keeps_menu(&action) {
            self.desk.menu = None;
        }
        self.fx(Fx::MenuSelect, None);
        self.run_action(action, cx);
    }

    /// Transparent layer under the open text input or launcher: a left click outside closes it and goes
    /// nowhere else (so the click doesn't also open a tile). The draft stays for the next time.
    pub(crate) fn render_input_catcher(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !(self.desk.typing || self.island.launcher.open) || self.desk.menu.is_some() {
            return None;
        }
        Some(
            div()
                .id("input-catcher")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.close_input();
                        this.close_launcher();
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .into_any_element(),
        )
    }

    /// Transparent layer under an open menu: a left click anywhere else closes it (and goes nowhere else).
    pub(crate) fn render_menu_catcher(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The bar's dropdown has its own catcher.
        self.desk.menu.as_ref().filter(|m| m.bar.is_none())?;
        Some(
            div()
                .id("menu-catcher")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.desk.menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .into_any_element(),
        )
    }

    /// A desktop menu as a mini-island growing from the pointer. Dock menus are
    /// the Island's top segment (`render_menu_rows`), so this draws nothing for them.
    pub(crate) fn render_menu(&mut self, part: Part, vw: f32, vh: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.desk.menu.as_mut()?;
        if m.part == Part::Dock || m.bar.is_some() || !(m.part == part || part == Part::All) {
            return None;
        }
        let h = height(&m.items);
        let x = m.x.min(vw - MENU_W - 8.0).max(8.0);
        // Open downwards when there is room, otherwise upwards; always between the bar's strip and the
        // dock's band, whose surfaces lie above the desktop's (surfaces.rs "Stacking").
        let (ceil, floor) = (crate::topbar::BAR_H + 8.0, vh - crate::dockscale::zone_now() - 8.0);
        let down = m.y + h < floor;
        let y = if down { m.y.max(ceil) } else { (m.y - h).clamp(ceil, (floor - h).max(ceil)) };
        let target = Bounds::new(point(px(x), px(y)), size(px(MENU_W), px(h)));
        let bud_x = m.x.clamp(x, x + MENU_W - BUD);
        let bud = Bounds::new(point(px(bud_x), px(if down { m.y } else { m.y - BUD / 2.0 })), size(px(BUD), px(BUD / 2.0)));
        let (cur, radius, travel) = m.step(Some((bud, target)))?;
        if m.moving {
            self.desk.busy = true;
        }
        let trail = m.rect.filter(|_| look().tier == Tier::Full).map(|mut rect| {
            rect.to_with(bud, style::RADIUS, Preset::Tuck);
            MenuTrail { part: m.part, rect, start: cur, clock: Clock::new() }
        });
        self.desk.menu_trail = trail;
        let alpha = reveal(travel);
        let tier = look().tier;
        let glass = style::surface(style::Level::Popover, tier);
        let rows = self.render_menu_rows(cx);
        let el = div()
            .id("context-menu")
            .absolute()
            .left(cur.origin.x)
            .top(cur.origin.y)
            .w(cur.size.width)
            .h(cur.size.height)
            .rounded(px(radius))
            .overflow_hidden()
            .bg(glass.fill)
            .border_1()
            .border_color(glass.edge)
            .when_some(style::shadow_island(tier), |d, s| {
                d.shadow(vec![gpui::BoxShadow {
                    color: style::shadow_color(s.alpha),
                    offset: point(px(s.x), px(s.y)),
                    blur_radius: px(s.blur),
                    spread_radius: px(0.0),
                    inset: false,
                }])
            })
            // Clicks on the menu itself must not reach the desktop (or open another menu below it).
            .on_mouse_down(MouseButton::Right, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
            .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(radius))
                    .right(px(radius))
                    .h(px(1.0))
                    .bg(gpui::linear_gradient(90.0, gpui::linear_color_stop(glass.bevel_l, 0.0), gpui::linear_color_stop(glass.bevel_r, 1.0))),
            )
            // Laid out at its final size, anchored to the corner it grows from.
            .child(
                div()
                    .absolute()
                    .left(px(x - f32::from(cur.origin.x)))
                    .when(down, |d| d.top(px(-(1.0 - alpha) * REVEAL_SHIFT)))
                    .when(!down, |d| d.bottom(px(-(1.0 - alpha) * REVEAL_SHIFT)))
                    .opacity(alpha)
                    .child(rows),
            )
            .into_any_element();
        Some(el)
    }

    /// The glass of a desktop menu that just closed, tucking into its bud (`MenuTrail`).
    pub(crate) fn render_menu_trail(&mut self, part: Part) -> Option<AnyElement> {
        if self.desk.menu.is_some() {
            return None;
        }
        let t = self.desk.menu_trail.as_mut().filter(|t| t.part == part || part == Part::All)?;
        let moving = t.rect.step(t.clock.tick(), look().reduce_motion);
        let cur = t.rect.bounds();
        let total = spread(t.start, t.rect.target_bounds());
        let done = if total < 1.0 { 1.0 } else { 1.0 - spread(cur, t.rect.target_bounds()) / total };
        let radius = t.rect.radius();
        if !moving {
            self.desk.menu_trail = None;
            return None;
        }
        self.desk.busy = true;
        let glass = style::surface(style::Level::Popover, look().tier);
        Some(
            div()
                .absolute()
                .left(cur.origin.x)
                .top(cur.origin.y)
                .w(cur.size.width)
                .h(cur.size.height)
                .rounded(px(radius))
                .bg(glass.fill)
                .border_1()
                .border_color(glass.edge)
                .opacity(melt(done))
                .into_any_element(),
        )
    }

    /// The open menu's title and rows over the shared slab (also the dock menus' Island content).
    pub(crate) fn render_menu_rows(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(m) = self.desk.menu.as_ref() else { return div().into_any_element() };
        let hover = m.hover;
        let editing = m.edit.clone();
        let slab_y = m.slab.y();
        let title = m.title.sentence();
        let items = m.items.clone();
        let icons = items.iter().any(|it| it.icon.is_some());
        let rows: Vec<AnyElement> = items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let Some(action) = it.action.clone() else {
                    return div().h(px(SEP_H)).flex().items_center().px(px(10.0)).child(div().h(px(1.0)).w_full().bg(style::edge())).into_any_element();
                };
                let disabled = it.disabled;
                let hot = hover == Some(i) && !disabled;
                let ink = if disabled {
                    style::faint()
                } else if it.danger && hot {
                    style::red() // red: DESTRUCTIVE (hovered only)
                } else {
                    style::text()
                };
                // The row being renamed: its text with the overview's caret, typed in place.
                let edit = editing.as_ref().filter(|e| e.row == i);
                let text = match edit {
                    Some(e) => div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .font_family(style::mono())
                        .text_size(px(11.0))
                        .child(crate::field::view(&e.text, style::mono(), 11.0, style::text(), Some(div().flex_none().w(px(2.0)).h(px(14.0)).bg(style::text()).into_any_element()))),
                    None => div().flex_1().min_w_0().truncate().font_family(style::mono()).text_size(px(11.0)).child(it.label.sentence()),
                };
                div()
                    .id(gpui::SharedString::from(format!("menu-item-{i}")))
                    .h(px(ITEM_H))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .when(!disabled, |d| d.cursor_pointer())
                    .text_color(ink)
                    .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                        if let Some(m) = this.desk.menu.as_mut() {
                            if *hovered && disabled {
                                // A disabled row takes no slab; the pointer on it leaves the others.
                                m.hover = None;
                            } else if *hovered {
                                m.hover = Some(i);
                            } else if m.hover == Some(i) {
                                m.hover = None;
                            }
                            cx.notify();
                        }
                    }))
                    .when(icons, |d| {
                        d.child(match it.icon {
                            Some(glyph) => icon(glyph, 14.0, if hot || disabled { ink } else { style::muted() }).into_any_element(),
                            None => div().flex_none().size(px(14.0)).into_any_element(),
                        })
                    })
                    .child(text)
                    .when_some(it.logo, |d, rows| d.child(crate::bar::ui::glyph(rows, rows, if hot { ink } else { style::muted() }, crate::bar::ui::dim())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            cx.stop_propagation();
                            if disabled {
                                return;
                            }
                            // Rename edits the row in place; the menu stays.
                            if let Action::Ws(crate::wsmenu::WsAct::Rename(ws)) = &action {
                                this.menu_rename(i, ws.clone());
                                cx.notify();
                                return;
                            }
                            if this.desk.menu.as_ref().is_some_and(|m| m.edit.is_some()) {
                                return;
                            }
                            this.pick_menu_row(action.clone(), cx);
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .relative()
            .w(px(MENU_W))
            .h(px(height(&items)))
            .p(px(PAD))
            .flex()
            .flex_col()
            .when(hover.is_some(), |d| d.child(slab_el(PAD, PAD, slab_y, ITEM_H)))
            .child(
                div()
                    .h(px(HEAD_H))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(title)),
            )
            .children(rows)
            .into_any_element()
    }

    /// The dock menu in the Island: its size, after stepping its slab.
    pub(crate) fn dock_menu_target(&mut self) -> Option<Target> {
        let m = self.desk.menu.as_mut().filter(|m| m.part == Part::Dock && m.bar.is_none())?;
        m.step(None);
        let t = Target::new(MENU_W, height(&m.items), style::RADIUS);
        if m.moving {
            self.island.wake();
        }
        Some(t)
    }
}

impl Shell {
    /// The workspace menu drawn in the bar's dropdown under tab `ws`: its rows (title, rows, slab) at
    /// their size, after stepping the slab, and whether the slab still slides. None: no such menu.
    pub(crate) fn bar_menu_rows(&mut self, ws: i64, cx: &mut Context<Self>) -> Option<(AnyElement, f32, f32, bool)> {
        let m = self.desk.menu.as_mut().filter(|m| m.bar == Some(ws))?;
        m.step(None);
        let (h, moving) = (height(&m.items), m.moving);
        Some((self.render_menu_rows(cx), MENU_W, h, moving))
    }

    /// A key for the workspace menu in the bar (the bar has the keyboard): a row being renamed takes
    /// every key; Up/Down move the slab, Enter runs the row under it. True when it was used.
    pub(crate) fn bar_menu_key(&mut self, key: &str, typed: Option<&str>, m: &gpui::Modifiers, cx: &mut Context<Self>) -> bool {
        if self.desk.menu.as_ref().map_or(true, |m| m.bar.is_none()) {
            return false;
        }
        if self.menu_edit_key(key, typed, m, cx) {
            cx.notify();
            return true;
        }
        let Some(menu) = self.desk.menu.as_mut() else { return false };
        match key {
            "up" => menu.move_hover(-1),
            "down" => menu.move_hover(1),
            "enter" => self.run_hovered(cx),
            _ => return false,
        }
        cx.notify();
        true
    }
}

impl Menu {
    /// Advances the menu one frame: the slab toward the hovered row and, for a desktop menu, the
    /// mini-island from its bud toward `grow`'s target. Returns the rect as drawn, its radius and how
    /// far it has grown (0..1).
    fn step(&mut self, grow: Option<(Bounds<gpui::Pixels>, Bounds<gpui::Pixels>)>) -> Option<(Bounds<gpui::Pixels>, f32, f32)> {
        let reduce = look().reduce_motion;
        let dt = self.clock.tick();
        let slab_y = self.hover.and_then(|h| self.tops().get(h).copied()).unwrap_or(0.0);
        let mut moving = self.slab.to(self.hover, slab_y) | self.slab.step(dt, reduce);
        let drawn = grow.map(|(bud, target)| {
            let rect = self.rect.get_or_insert_with(|| RectSpring::new(Preset::Pop, bud, style::RADIUS));
            if rect.target_bounds() != target {
                rect.to(target, style::RADIUS);
            }
            if look().tier == Tier::Lean && !reduce {
                // Two steps: half grown, then whole.
                rect.snap(target, style::RADIUS);
                let half = self.opened.elapsed() < LEAN_STEP;
                moving |= half;
                if half {
                    let b = mix(bud, target, 0.5);
                    (b, style::RADIUS.min(f32::from(b.size.height) / 2.0), 0.0)
                } else {
                    (target, style::RADIUS, 1.0)
                }
            } else {
                moving |= rect.step(dt, reduce);
                let cur = rect.bounds();
                let total = spread(bud, target);
                let travel = if total < 1.0 { 1.0 } else { 1.0 - spread(cur, target) / total };
                (cur, rect.radius(), travel)
            }
        });
        self.moving = moving;
        if !moving {
            self.clock.rest();
        }
        drawn.or(Some((Bounds::default(), 0.0, 1.0)))
    }
}

/// The largest coordinate difference between two rects.
fn spread(a: Bounds<gpui::Pixels>, b: Bounds<gpui::Pixels>) -> f32 {
    let d = |p: gpui::Pixels, q: gpui::Pixels| f32::from(p - q).abs();
    d(a.origin.x, b.origin.x).max(d(a.origin.y, b.origin.y)).max(d(a.size.width, b.size.width)).max(d(a.size.height, b.size.height))
}

fn mix(a: Bounds<gpui::Pixels>, b: Bounds<gpui::Pixels>, t: f32) -> Bounds<gpui::Pixels> {
    let l = |p: gpui::Pixels, q: gpui::Pixels| p + (q - p) * t;
    Bounds::new(point(l(a.origin.x, b.origin.x), l(a.origin.y, b.origin.y)), size(l(a.size.width, b.size.width), l(a.size.height, b.size.height)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refresh_prompt_quotes_the_exact_id() {
        let p = refresh_prompt("Life", "life");
        assert!(p.contains("id: \"life\""), "{p}");
        assert!(p.starts_with("Refresh the tile \"Life\""), "{p}");
        assert!(refresh_prompt("", "ws-dev-notes").contains("tile \"ws-dev-notes\""));
    }

    fn menu(items: Vec<Item>) -> Menu {
        Menu { part: Part::Desktop, x: 0.0, y: 0.0, title: String::new(), items, hover: None, instances: None, edit: None, bar: None, rect: None, slab: Slab::new(), clock: Clock::new(), opened: Instant::now(), moving: false }
    }

    #[test]
    fn a_disabled_row_is_never_selected_or_run() {
        let off = Item { disabled: true, ..Item::new("Move left", Action::Slash("/a")) };
        let on = Item::new("Move right", Action::Slash("/b"));
        assert!(!off.usable() && on.usable() && !Item::sep().usable());
        let mut m = menu(vec![off, Item::sep(), on]);
        m.move_hover(1);
        assert_eq!(m.hover, Some(2), "the keyboard skips the disabled row");
        m.move_hover(1);
        assert_eq!(m.hover, Some(2), "and wraps past it");
        m.hover = Some(0);
        assert!(m.hovered_action().is_none(), "Enter on it runs nothing");
    }
}
