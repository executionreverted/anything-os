//! Right-click context menus. Everything has one: tiles, elements inside tiles, the desktop, the orb, dock apps.
//! The OS adds built-in items; the agent can add its own through render_ui (`menu` on the tile, or
//! `props.menu` on any element): [{"label": "...", "prompt": "..."} | {"label", "url"} | {"label", "copy"} | {"label", "ask"}].
//!
//! A desktop menu is a mini-island: G2 glass that grows from the pointer (POP; on Lean it opens in
//! two steps), its rows sharing one highlight slab that slides to the hovered row (SLAB). A danger
//! row turns red only while hovered (R3). Dock menus (orb, app keys) are the Island's top segment.
use crate::fx::Fx;
use crate::i18n::Upper;
use crate::island::{slab_el, Slab, Target};
use crate::{apps, canvas::SIZE_CYCLE, desktop::Part, i18n, style, Shell};
use gpui::{div, point, prelude::*, px, size, AnyElement, Bounds, ClipboardItem, Context, MouseButton};
use os_ui::look::{look, Tier};
use os_ui::motion::{Animated, Clock, Preset, RectSpring};
use serde_json::Value;
use std::time::{Duration, Instant};

const MENU_W: f32 = 248.0;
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
    /// The hovered (or keyboard-selected) item, an index into `items`.
    pub hover: Option<usize>,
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
        let rows: Vec<usize> = self.items.iter().enumerate().filter(|(_, it)| it.action.is_some()).map(|(i, _)| i).collect();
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
        self.hover.and_then(|h| self.items.get(h)).and_then(|it| it.action.clone())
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
        self.desk.menu = Some(Menu {
            part,
            x,
            y,
            title,
            items,
            hover: None,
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
        let Some(view) = self.canvas.views.get(id) else { return };
        let mut items = extra;
        items.push(Item::sep());
        if let Some(m) = &view.menu {
            // Agent items can bind live data too.
            let data = self.sources.states.get(id).and_then(|s| s.data.as_ref());
            items.extend(from_json(&crate::datasrc::bind(m, data, Some(&view.state))));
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
        if let Some(ws) = ws {
            items.push(Item::new(i18n::t("workspace_refresh"), Action::WsRefresh(ws)));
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
            Action::Launcher => self.open_launcher(),
        }
        cx.notify();
    }

    /// Runs the open menu's hovered item (Enter).
    pub(crate) fn run_hovered(&mut self, cx: &mut Context<Self>) {
        if let Some(action) = self.desk.menu.as_ref().and_then(Menu::hovered_action) {
            self.desk.menu = None;
            self.fx(Fx::MenuSelect, None);
            self.run_action(action, cx);
        }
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

    /// A desktop menu as a mini-island growing from the pointer. Dock menus are
    /// the Island's top segment (`render_menu_rows`), so this draws nothing for them.
    pub(crate) fn render_menu(&mut self, part: Part, vw: f32, vh: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.desk.menu.as_mut()?;
        if m.part == Part::Dock || !(m.part == part || part == Part::All) {
            return None;
        }
        let h = height(&m.items);
        let x = m.x.min(vw - MENU_W - 8.0).max(8.0);
        // Open downwards when there is room, otherwise upwards.
        let down = m.y + h + 8.0 < vh;
        let y = if down { m.y } else { (m.y - h).max(8.0) };
        let target = Bounds::new(point(px(x), px(y)), size(px(MENU_W), px(h)));
        let bud_x = m.x.clamp(x, x + MENU_W - BUD);
        let bud = Bounds::new(point(px(bud_x), px(if down { m.y } else { m.y - BUD / 2.0 })), size(px(BUD), px(BUD / 2.0)));
        let (cur, radius, travel) = m.step(Some((bud, target)))?;
        if m.moving {
            self.desk.busy = true;
        }
        let tier = look().tier;
        let glass = style::g2(tier, false);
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
                    color: gpui::hsla(0.0, 0.0, 0.0, s.alpha),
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
                    .when(down, |d| d.top_0())
                    .when(!down, |d| d.bottom_0())
                    .opacity(((travel - 0.6) / 0.4).clamp(0.0, 1.0))
                    .child(rows),
            )
            .into_any_element();
        Some(el)
    }

    /// The open menu's title and rows over the shared slab (also the dock menus' Island content).
    pub(crate) fn render_menu_rows(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(m) = self.desk.menu.as_ref() else { return div().into_any_element() };
        let hover = m.hover;
        let slab_y = m.slab.y();
        let title = m.title.upper();
        let items = m.items.clone();
        let danger_hovered = hover.and_then(|h| items.get(h)).map_or(false, |it| it.danger);
        let mut n = 0;
        let rows: Vec<AnyElement> = items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let Some(action) = it.action.clone() else {
                    return div().h(px(SEP_H)).flex().items_center().px(px(10.0)).child(div().h(px(1.0)).w_full().bg(style::edge())).into_any_element();
                };
                n += 1;
                let hot = hover == Some(i);
                div()
                    .id(gpui::SharedString::from(format!("menu-item-{i}")))
                    .h(px(ITEM_H))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .text_color(if it.danger && hot { style::red() } else { style::text() }) // red: DESTRUCTIVE (hovered only)
                    .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                        if let Some(m) = this.desk.menu.as_mut() {
                            if *hovered {
                                m.hover = Some(i);
                            } else if m.hover == Some(i) {
                                m.hover = None;
                            }
                            cx.notify();
                        }
                    }))
                    .child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(format!("{n:02}")))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::mono()).text_size(px(11.0)).child(it.label.upper()))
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
        div()
            .relative()
            .w(px(MENU_W))
            .h(px(height(&items)))
            .p(px(PAD))
            .flex()
            .flex_col()
            .when(hover.is_some(), |d| d.child(slab_el(PAD, PAD, slab_y, ITEM_H, danger_hovered)))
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
            .into_any_element()
    }

    /// The dock menu in the Island: its size, after stepping its slab.
    pub(crate) fn dock_menu_target(&mut self) -> Option<Target> {
        let m = self.desk.menu.as_mut().filter(|m| m.part == Part::Dock)?;
        m.step(None);
        let t = Target::new(MENU_W, height(&m.items), style::RADIUS);
        if m.moving {
            self.island.wake();
        }
        Some(t)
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
