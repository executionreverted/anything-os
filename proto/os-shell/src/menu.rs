//! Right-click context menus. Everything has one: tiles, elements inside tiles, the desktop, the orb, dock apps.
//! The OS adds built-in items; the agent can add its own through render_ui (`menu` on the tile, or
//! `props.menu` on any element): [{"label": "...", "prompt": "..."} | {"label", "url"} | {"label", "copy"} | {"label", "ask"}].
use crate::fx::Fx;
use crate::i18n::Upper;
use crate::{apps, canvas::SIZE_CYCLE, desktop::Part, i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, ClipboardItem, Context, MouseButton};
use serde_json::Value;

const MENU_W: f32 = 248.0;
const ITEM_H: f32 = 32.0;
const SEP_H: f32 = 9.0;
const HEAD_H: f32 = 28.0;
const PAD: f32 = 6.0;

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
}

#[derive(Clone)]
pub struct Item {
    pub label: String,
    /// None draws a separator.
    pub action: Option<Action>,
    pub danger: bool,
}

impl Item {
    pub fn new(label: impl Into<String>, action: Action) -> Self {
        Self { label: label.into(), action: Some(action), danger: false }
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn sep() -> Self {
        Self { label: String::new(), action: None, danger: false }
    }
}

pub struct Menu {
    pub part: Part,
    pub x: f32,
    pub y: f32,
    pub title: String,
    pub items: Vec<Item>,
    t: f32,
}

impl Menu {
    /// True while the menu still fades in. `dt` is the frame step in seconds.
    pub fn animating(&mut self, _dt: f32) -> bool {
        self.t < 0.99
    }
}

/// Parses agent-defined items (at most 8; unknown shapes are skipped).
pub fn from_json(v: &Value) -> Vec<Item> {
    let Some(arr) = v.as_array() else { return Vec::new() };
    arr.iter()
        .filter_map(|x| {
            let label = x["label"].as_str()?.to_string();
            let action = if let Some(p) = x["prompt"].as_str() {
                Action::Prompt(p.to_string())
            } else if let Some(u) = x["url"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
                Action::Url(u.to_string())
            } else if let Some(c) = x["copy"].as_str() {
                Action::Copy(c.to_string())
            } else if let Some(a) = x["ask"].as_str() {
                Action::Ask(a.to_string())
            } else {
                return None;
            };
            let item = Item::new(label, action);
            Some(if x["danger"].as_bool() == Some(true) { item.danger() } else { item })
        })
        .take(8)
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
        self.desk.menu = Some(Menu { part, x, y, title, items, t: 0.0 });
        self.fx(Fx::MenuOpen, Some((x, y)));
    }

    pub(crate) fn tile_menu(&mut self, id: &str, x: f32, y: f32) {
        let extra = std::mem::take(&mut self.desk.menu_extra);
        let Some(view) = self.canvas.views.get(id) else { return };
        let mut items = extra;
        items.push(Item::sep());
        if let Some(m) = &view.menu {
            // Agent items can bind live data too.
            let data = self.sources.states.get(id).and_then(|s| s.data.as_ref());
            items.extend(from_json(&crate::datasrc::bind(m, data)));
            items.push(Item::sep());
        }
        let title = view.title.clone();
        if self.desk.expanded.as_ref().map_or(true, |e| e.id != id) && self.can_expand(id) {
            items.push(Item::new(i18n::t("m_open"), Action::OpenTile(id.to_string())));
        }
        items.push(Item::new(i18n::t("m_refer"), Action::Refer(id.to_string())));
        if view.source.is_some() {
            items.push(Item::new(i18n::t("m_refresh_now"), Action::Refresh(id.to_string())));
        } else if !view.native {
            items.push(Item::new(i18n::t("m_refresh_agent"), Action::Refresh(id.to_string())));
            items.push(Item::new(i18n::t("m_make_live"), Action::Prompt(format!(
                "Convert the '{title}' tile (id: {id}) into a live tile: give it a source (url or command) and bind its values, so the OS keeps it updated."
            ))));
        }
        let (w, h) = self.canvas.size_of(id);
        items.push(Item::sep());
        items.push(Item::new(i18n::tf("m_resize", format!("{w}×{h}")), Action::Resize(id.to_string())));
        items.push(Item::new(if self.desk.edit { i18n::t("m_done_edit") } else { i18n::t("m_edit_layout") }, Action::ToggleEdit));
        if !view.native {
            items.push(Item::sep());
            items.push(Item::new(i18n::t("m_remove"), Action::Remove(id.to_string())).danger());
        }
        self.open_menu(Part::Desktop, x, y, title, items);
    }

    pub(crate) fn desktop_menu(&mut self, x: f32, y: f32) {
        self.desk.menu_extra.clear();
        let items = vec![
            Item::new(i18n::t("m_new_tile"), Action::Ask(i18n::t("m_new_tile_prefill").to_string())),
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
        let items = vec![
            Item::new(i18n::t("m_talk"), Action::Ask(String::new())),
            Item::new(i18n::t("m_heartbeat"), Action::Slash("/heartbeat")),
            Item::sep(),
            Item::new(i18n::t("app_settings"), Action::Settings),
            Item::sep(),
            Item::new(i18n::t("m_new_session"), Action::Slash("/new")).danger(),
        ];
        self.open_menu(Part::Dock, x, y, i18n::t("agent").to_string(), items);
    }

    pub(crate) fn app_menu(&mut self, app: &'static apps::App, x: f32, y: f32) {
        let label = i18n::t(app.label_key);
        let mut items = Vec::new();
        if app.cmd.is_empty() {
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
                    self.user_prompt(format!("Refresh the '{title}' tile (id: {id}) with up-to-date data."));
                }
            }
            Action::Resize(id) => {
                let cur = self.canvas.size_of(&id);
                let i = SIZE_CYCLE.iter().position(|s| *s == cur).unwrap_or(0);
                self.canvas.user_sizes.insert(id, SIZE_CYCLE[(i + 1) % SIZE_CYCLE.len()]);
                self.canvas.save_layout();
            }
            Action::Remove(id) => {
                if self.desk.expanded.as_ref().map_or(false, |e| e.id == id) {
                    self.desk.expanded = None;
                }
                self.canvas.remove(&id);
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
            Action::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.show_caption(i18n::t("m_copied"), "", false, 1.2);
            }
        }
        cx.notify();
    }

    /// Transparent layer under the open text input: a left click outside it closes the input and goes
    /// nowhere else (so the click doesn't also open a tile). The draft stays for the next time.
    pub(crate) fn render_input_catcher(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.desk.typing || self.desk.menu.is_some() {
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
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .into_any_element(),
        )
    }

    /// Transparent layer under an open menu: a left click anywhere else closes it (and goes nowhere else).
    pub(crate) fn render_menu_catcher(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.desk.menu.as_ref()?;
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

    /// The menu itself if it belongs to this part; returns it with its on-screen rect (for input regions).
    pub(crate) fn render_menu(&mut self, part: Part, vw: f32, vh: f32, k: f32, cx: &mut Context<Self>) -> Option<(AnyElement, (f32, f32, f32, f32))> {
        let m = self.desk.menu.as_mut()?;
        if !(m.part == part || part == Part::All) {
            return None;
        }
        m.t += (1.0 - m.t) * (k * 1.6).min(1.0);
        if m.t < 0.99 {
            self.desk.busy = true;
        }
        let e = 1.0 - (1.0 - m.t).powi(3);
        let h = height(&m.items);
        let x = m.x.min(vw - MENU_W - 8.0).max(8.0);
        // Open downwards when there is room, otherwise upwards (always upwards from the dock).
        let y = if m.part != Part::Dock && m.y + h + 8.0 < vh { m.y } else { (m.y - h).max(8.0) };
        let title = m.title.upper();
        let items = m.items.clone();
        let mut n = 0;
        let rows: Vec<AnyElement> = items
            .into_iter()
            .enumerate()
            .map(|(i, it)| {
                let Some(action) = it.action else {
                    return div().h(px(SEP_H)).flex().items_center().px(px(10.0)).child(div().h(px(1.0)).w_full().bg(style::edge())).into_any_element();
                };
                n += 1;
                let danger = it.danger;
                div()
                    .id(gpui::SharedString::from(format!("menu-item-{i}")))
                    .h(px(ITEM_H))
                    .px(px(10.0))
                    .rounded(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .text_color(style::text())
                    .hover(move |s| {
                        let s = s.bg(style::key_hover());
                        if danger { s.text_color(style::red()) } else { s } // red: DESTRUCTIVE
                    })
                    .active(|s| s.bg(style::faint()))
                    .child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(format!("{n:02}")))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(style::mono())
                            .text_size(px(11.0))
                            .child(it.label.upper()),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.desk.menu = None;
                            this.fx(Fx::MenuSelect, None);
                            this.run_action(action.clone(), cx);
                            cx.stop_propagation();
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let el = div()
            .id("context-menu")
            .absolute()
            .left(px(x))
            .top(px(y + (1.0 - e) * 6.0))
            .w(px(MENU_W))
            .p(px(PAD))
            .opacity(e)
            .flex()
            .flex_col()
            .rounded(px(16.0))
            .bg(style::tile())
            .border_1()
            .border_color(gpui::rgb(0x3a3a3a))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, 0.7),
                offset: gpui::point(px(0.0), px(18.0)),
                blur_radius: px(48.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            // Right clicks on the menu itself must not open another menu below it.
            .on_mouse_down(MouseButton::Right, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
            .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
            .child(
                div()
                    .h(px(HEAD_H))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_none().size(px(5.0)).rounded_full().bg(style::text()))
                    .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(title)),
            )
            .children(rows)
            .into_any_element();
        Some((el, (x, y, MENU_W, h)))
    }
}
