//! Cartridges: the intent workspaces as small flat objects in a bay at the left of the top bar
//! (bar/wstabs.rs draws the bay). Each is drawn in 1 px lines, no gloss: a notched top-right corner, a
//! spine in the workspace's plate hue, a label sticker (`01 HOME`) with its logo, and three grip ridges.
//! The active one sits `SEAT` px lower, seated in its slot.
//!
//! This module holds what can be said without a window:
//! - the geometry (`outline`, `fill_rects`, `spine`, `ridges`, `dashed`), whole logical pixels, painted
//!   as quads (`paint`), so the 45° notch is a pixel staircase like the bar's dot glyphs;
//! - the hover card's content (`card`): the intent (the definition's `brief`), its rules from os-rules
//!   (`ws_rules`: rules that switch to it, what runs on entry, Do Not Disturb), its apps and pinned tiles,
//!   and its icon keys (switch to, edit, duplicate);
//! - the shelf behind the `+` slot (`shelf`): saved cartridges (disabled definitions, `defs.json`
//!   `saved`), "new workspace", and the agent's pending `workspace_create` proposals (dashed outline,
//!   accept and dismiss).
//!
//! The shelf's dropdown and the card's actions (duplicate, accept, dismiss) are the bar's (`impl Bar`).
use super::panels::{Rows, HEAD, LABEL_H, ROW};
use super::ui::{label, value};
use crate::i18n::{self, Upper};
use crate::topbar::{short, Bar, Module, Snap};
use crate::workspaces::{SavedDef, WsDef};
use crate::style;
use gpui::{canvas, div, fill as quad, point, prelude::*, px, size, AnyElement, Bounds, Context, MouseButton, Pixels, Rgba, Window};
use os_rules::{describe, Action, Condition, Rule, Trigger};
use os_ui::icons::{icon, tip, Icon};
use os_ui::style::Plate;

/// A rect in local logical pixels: x, y, w, h.
pub(crate) type R = (f32, f32, f32, f32);

/// A cartridge's height, its notch, its spine, how far the active one is seated, and the room the
/// ridges take on its right.
pub(crate) const CART_H: f32 = 30.0;
pub(crate) const NOTCH: f32 = 6.0;
pub(crate) const SPINE: f32 = 3.0;
pub(crate) const SEAT: f32 = 3.0;
pub(crate) const RIDGES_W: f32 = 13.0;
/// The bay: its padding over the cartridges and its height (the cartridge, the seat and a lip), well
/// inside the bar's 56 px.
pub(crate) const BAY_PAD: f32 = 3.0;
pub(crate) const BAY_H: f32 = BAY_PAD + CART_H + SEAT + 2.0;
/// The card's notch at its full size.
pub(crate) const CARD_NOTCH: f32 = 14.0;
/// The shelf's width.
pub(crate) const SHELF_W: f32 = 380.0;
const SHELF_ROW: f32 = 42.0;
/// Workspaces 1-9 (os-ws).
const SLOTS: std::ops::RangeInclusive<i64> = 1..=9;

// ---------------------------------------------------------------------------------------------------
// Geometry

/// The notch that fits a `w`×`h` outline: at most `want`, at most half of either side, whole px.
pub(crate) fn notch(w: f32, h: f32, want: f32) -> f32 {
    want.min((w / 2.0).floor()).min((h / 2.0).floor()).max(0.0).floor()
}

/// The panel's notch while it grows out of a cartridge into the card: the cartridge's at its size, the
/// card's at its size.
pub(crate) fn panel_notch(h: f32) -> f32 {
    (h * 0.04).clamp(NOTCH, CARD_NOTCH).round()
}

/// The 1 px outline of a `w`×`h` body with its top-right corner cut by `n` px at 45°: top, left,
/// bottom and right edges, and the cut as a staircase of single pixels.
pub(crate) fn outline(w: f32, h: f32, n: f32) -> Vec<R> {
    let n = notch(w, h, n);
    let mut v = vec![(0.0, 0.0, w - n, 1.0), (0.0, 0.0, 1.0, h), (0.0, h - 1.0, w, 1.0), (w - 1.0, n, 1.0, h - n)];
    v.extend((0..n as usize).map(|i| (w - n + i as f32, i as f32, 1.0, 1.0)));
    v
}

/// The inside of the outline: a row per pixel of the cut, then the body under it.
pub(crate) fn fill_rects(w: f32, h: f32, n: f32) -> Vec<R> {
    let n = notch(w, h, n);
    let mut v: Vec<R> = (1..n as usize).map(|y| (1.0, y as f32, w - n + y as f32 - 1.0, 1.0)).collect();
    v.push((1.0, n.max(1.0), w - 2.0, h - n.max(1.0) - 1.0));
    v
}

/// The spine: a band on the left, inside the outline.
pub(crate) fn spine(h: f32) -> R {
    (1.0, 1.0, SPINE, h - 2.0)
}

/// Three grip ridges on the right, under the cut.
pub(crate) fn ridges(w: f32, h: f32, n: f32) -> [R; 3] {
    let n = notch(w, h, n);
    let (y0, y1) = (n + 4.0, h - 5.0);
    [0.0, 1.0, 2.0].map(|i| (w - 5.0 - 2.0 * i, y0, 1.0, (y1 - y0).max(1.0)))
}

/// Pixels of `rects` in a 3-on 2-off dash, by position (so the dashes run on across the corners).
pub(crate) fn dashed(rects: &[R]) -> Vec<R> {
    let on = |p: i64| p.rem_euclid(5) < 3;
    let mut out = Vec::new();
    for &(x, y, w, h) in rects {
        let horizontal = w >= h;
        let (start, len) = if horizontal { (x as i64, w as i64) } else { (y as i64, h as i64) };
        let other = if horizontal { y as i64 } else { x as i64 };
        let mut run: Option<i64> = None;
        for p in start..=start + len {
            let lit = p < start + len && on(p + other);
            match (lit, run) {
                (true, None) => run = Some(p),
                (false, Some(s)) => {
                    let l = (p - s) as f32;
                    out.push(if horizontal { (s as f32, y, l, h) } else { (x, s as f32, w, l) });
                    run = None;
                }
                _ => {}
            }
        }
    }
    out
}

/// How a cartridge (or the card) is painted.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Look {
    pub fill: Option<Rgba>,
    pub edge: Rgba,
    pub spine: Option<Rgba>,
    pub ridges: Option<Rgba>,
    pub dashed: bool,
    pub notch: f32,
}

/// Paints the shape in `b`, snapped to the display's pixels.
pub(crate) fn paint(window: &mut Window, b: Bounds<Pixels>, l: &Look) {
    let s = window.scale_factor();
    let snap = |v: f32| (v * s).round() / s;
    let (x0, y0) = (snap(f32::from(b.origin.x)), snap(f32::from(b.origin.y)));
    let (w, h) = (snap(f32::from(b.size.width)).round(), snap(f32::from(b.size.height)).round());
    if w < 4.0 || h < 4.0 {
        return;
    }
    let q = |window: &mut Window, (x, y, ww, hh): R, c: Rgba| {
        if ww > 0.0 && hh > 0.0 {
            window.paint_quad(quad(Bounds::new(point(px(x0 + x), px(y0 + y)), size(px(ww), px(hh))), c));
        }
    };
    if let Some(c) = l.fill {
        for r in fill_rects(w, h, l.notch) {
            q(window, r, c);
        }
    }
    if let Some(c) = l.spine {
        q(window, spine(h), c);
    }
    if let Some(c) = l.ridges {
        for r in ridges(w, h, l.notch) {
            q(window, r, c);
        }
    }
    let edges = outline(w, h, l.notch);
    for r in if l.dashed { dashed(&edges) } else { edges } {
        q(window, r, l.edge);
    }
}

/// The shape as an element filling its parent (put it first: it paints under the parent's content).
pub(crate) fn shape(l: Look) -> AnyElement {
    canvas(|_, _, _| {}, move |b, _, window, _| paint(window, b, &l)).absolute().top_0().left_0().size_full().into_any_element()
}

/// The sticker's text: `01 HOME`; only the number on an inactive cartridge when the bay is crowded.
pub(crate) fn sticker(index: i64, label: &str, compact: bool) -> String {
    if compact {
        format!("{index:02}")
    } else {
        format!("{index:02} {}", label.upper())
    }
}

/// More cartridges than this: the inactive ones show only their number.
pub(crate) const ROOMY: usize = 5;

// ---------------------------------------------------------------------------------------------------
// The card

/// What os-rules says about a workspace.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct WsRules {
    /// When a rule switches to it ("Weekdays at 09:00").
    pub auto: Vec<String>,
    /// What runs when you switch to it (Do Not Disturb apart).
    pub on_entry: Vec<String>,
    /// A rule turns Do Not Disturb on when you switch to it.
    pub dnd: bool,
}

/// The rules language for the UI's.
pub(crate) fn rules_lang() -> describe::Lang {
    match i18n::lang() {
        i18n::Lang::Tr => describe::Lang::Tr,
        i18n::Lang::En => describe::Lang::En,
    }
}

/// The enabled rules about workspace `ws`: those that switch to it (their trigger and conditions), and
/// those that run when it is entered (switched to, or with a condition on it). `label` names a
/// workspace by its label.
pub(crate) fn ws_rules(rules: &[Rule], ws: &str, lang: describe::Lang, label: &dyn Fn(&str) -> Option<String>) -> WsRules {
    let mut out = WsRules::default();
    for r in rules.iter().filter(|r| r.enabled) {
        if r.actions.iter().any(|a| matches!(a, Action::Workspace(w) if w == ws)) {
            let mut when = describe::trigger(&r.trigger, lang);
            for c in &r.conditions {
                when.push_str(" · ");
                when.push_str(&describe::condition(c, lang));
            }
            out.auto.push(when);
        }
        let entered = matches!(&r.trigger, Trigger::WorkspaceSwitched(Some(w)) if w == ws) || r.conditions.iter().any(|c| matches!(c, Condition::Workspace(w) if w == ws));
        if !entered {
            continue;
        }
        for a in &r.actions {
            match a {
                Action::Setting { key, value } if key == "dnd" => out.dnd |= value == "on",
                Action::Workspace(_) => {}
                a => out.on_entry.push(describe::action_with(a, lang, label)),
            }
        }
    }
    out
}

/// The card's icon keys.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CardKey {
    Switch,
    Edit,
    Duplicate,
}

/// The hover card's content.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Card {
    /// The sticker: `02 FOCUS`.
    pub title: String,
    /// Tiles or apps, a small tag beside the sticker.
    pub kind: crate::wstype::WsType,
    /// The intent in plain sans (None: none written).
    pub brief: Option<String>,
    /// (label key, text): AUTO, ON ENTRY, DO NOT DISTURB, APPS, PINNED; RULES "None" without any rule.
    pub facts: Vec<(&'static str, String)>,
    pub keys: Vec<CardKey>,
}

/// Lines of a kind shown at most.
const MAX_LINES: usize = 2;

/// The card of workspace `d` (`label` in the UI language). `free`: a number a duplicate could take.
pub(crate) fn card(d: &WsDef, label: &str, rules: &WsRules, active: bool, free: Option<i64>) -> Card {
    let brief = Some(d.brief.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|b| !b.is_empty());
    let mut facts: Vec<(&'static str, String)> = Vec::new();
    let lines = |v: &[String]| {
        let mut s: Vec<String> = v.iter().take(MAX_LINES).cloned().collect();
        if v.len() > MAX_LINES {
            s.push(format!("+{}", v.len() - MAX_LINES));
        }
        s.join("\n")
    };
    if !rules.auto.is_empty() {
        facts.push(("card_schedule", lines(&rules.auto)));
    }
    if rules.dnd {
        facts.push(("card_dnd", i18n::t("card_dnd_on").to_string()));
    }
    if !rules.on_entry.is_empty() {
        facts.push(("card_on_entry", lines(&rules.on_entry)));
    }
    if facts.is_empty() {
        facts.push(("card_rules", i18n::t("card_no_rules").to_string()));
    }
    if !d.apps.is_empty() {
        facts.push(("card_apps", d.apps.join(", ")));
    }
    if !d.pinned.is_empty() {
        let n = d.pinned.len();
        facts.push(("card_pinned", if n == 1 { i18n::t("card_one_pinned").to_string() } else { i18n::tf("card_n_pinned", n) }));
    }
    let mut keys = Vec::new();
    if !active {
        keys.push(CardKey::Switch);
    }
    keys.push(CardKey::Edit);
    if free.is_some() {
        keys.push(CardKey::Duplicate);
    }
    Card { title: sticker(d.index, label, false), kind: d.kind, brief, facts, keys }
}

/// The lowest number 1-9 no definition (in the bar or on the shelf) and no window uses.
pub(crate) fn free_slot(used: &[i64], busy: &[i64]) -> Option<i64> {
    SLOTS.into_iter().find(|n| !used.contains(n) && !busy.contains(n))
}

/// A copy's labels: the original's with the copy's number ("Focus 2"); no Turkish label without one.
pub(crate) fn copy_labels(d: &WsDef, new: &str) -> (String, String) {
    let n = new.rsplit('-').next().unwrap_or("2");
    let en = if d.label_en.is_empty() { d.name.clone() } else { d.label_en.clone() };
    let tr = if d.label_tr.is_empty() { String::new() } else { format!("{} {n}", d.label_tr) };
    (format!("{en} {n}"), tr)
}

// ---------------------------------------------------------------------------------------------------
// The shelf

/// Where a shelf cartridge comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Origin {
    /// A disabled definition: "put in the bar" enables it.
    Saved,
    /// The agent's proposal: accept or dismiss; drawn dashed.
    Proposed,
}

/// One cartridge on the shelf.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShelfCart {
    pub origin: Origin,
    pub name: String,
    pub index: i64,
    pub label: String,
    pub icon: String,
    pub hue: Option<Plate>,
    pub brief: String,
    /// A workspace in the bar uses its number: it cannot go in as it is.
    pub slot_taken: bool,
}

/// The shelf: the saved cartridges ("new workspace" always follows them) and the suggested ones.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shelf {
    pub saved: Vec<ShelfCart>,
    pub suggested: Vec<ShelfCart>,
}

/// Maps the saved definitions and the pending proposals to the shelf. A proposal for a workspace that
/// exists (in the bar or saved) is a change, reviewed by its notice: not a cartridge.
pub(crate) fn shelf(defs: &[WsDef], saved: &[SavedDef], proposals: &[os_wsfiles::Proposed]) -> Shelf {
    let taken = |i: i64| defs.iter().any(|d| d.index == i);
    let mut s = Shelf {
        saved: saved
            .iter()
            .filter(|d| !defs.iter().any(|x| x.name == d.name))
            .map(|d| ShelfCart { origin: Origin::Saved, name: d.name.clone(), index: d.index, label: d.label().to_string(), icon: d.icon.clone(), hue: d.hue, brief: d.brief.clone(), slot_taken: taken(d.index) })
            .collect(),
        suggested: proposals
            .iter()
            .filter(|p| !defs.iter().any(|d| d.name == p.name) && !saved.iter().any(|d| d.name == p.name))
            .map(|p| ShelfCart {
                origin: Origin::Proposed,
                name: p.name.clone(),
                index: p.index,
                label: crate::workspaces::pick_label(&p.label_en, &p.label_tr, &p.name).to_string(),
                icon: p.icon.clone(),
                hue: p.hue.as_deref().and_then(Plate::parse),
                brief: p.brief.clone(),
                slot_taken: taken(p.index),
            })
            .collect(),
    };
    s.saved.sort_by_key(|c| c.index);
    s.suggested.sort_by_key(|c| c.index);
    s
}

// ---------------------------------------------------------------------------------------------------
// Drawing helpers

/// An icon key: a square 1 px frame with a line icon, its name as a tooltip.
pub(crate) fn icon_key(id: impl Into<gpui::SharedString>, i: Icon, name: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex_none()
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(style::edge())
        .cursor_pointer()
        .hover(|s| s.bg(style::key_hover()))
        .tooltip(tip(i18n::t(name)))
        .child(icon(i, 13.0, style::text()))
}

/// A small cartridge for the shelf's rows: spine, number, ridges; dashed for a proposal.
fn mini_cart(c: &ShelfCart) -> AnyElement {
    let look = Look {
        fill: Some(style::tile()),
        edge: if c.origin == Origin::Proposed { style::muted() } else { style::edge_lit() },
        spine: Some(c.hue.map_or(style::faint(), |p| p.fill())),
        ridges: Some(style::edge()),
        dashed: c.origin == Origin::Proposed,
        notch: 4.0,
    };
    div()
        .relative()
        .flex_none()
        .w(px(46.0))
        .h(px(24.0))
        .flex()
        .items_center()
        .pl(px(1.0 + SPINE + 5.0))
        .child(shape(look))
        .child(div().font_family(style::mono()).text_size(px(10.0)).text_color(style::text()).child(format!("{:02}", c.index)))
        .into_any_element()
}

impl Bar {
    /// Reads the proposals off the UI thread for the shelf.
    pub(crate) fn shelf_load(&mut self, cx: &mut Context<Self>) {
        let read = cx.background_executor().spawn(async { os_wsfiles::proposals() });
        cx.spawn(async move |this, cx| {
            let list = read.await;
            let _ = this.update(cx, |bar, cx| {
                bar.ws_tabs.proposals = list;
                cx.notify();
            });
        })
        .detach();
    }

    /// The `+` slot: opens the shelf (reading the proposals again).
    pub(crate) fn shelf_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_module() != Some(Module::Shelf) {
            self.shelf_load(cx);
        }
        self.toggle(Module::Shelf, window, cx);
    }

    /// Accepts or dismisses a proposal off the UI thread; its notice goes with it.
    fn shelf_decide(&mut self, name: String, accept: bool, cx: &mut Context<Self>) {
        let n = name.clone();
        let work = cx.background_executor().spawn(async move {
            let r = if accept { os_wsfiles::accept_proposal(&n) } else { os_wsfiles::reject_proposal(&n) };
            if r.is_ok() && accept {
                crate::workspaces::os_ws(&["sync"]);
            }
            r
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |bar, cx| {
                bar.shell.update(cx, |s, cx| {
                    match &result {
                        Ok(()) => s.ws.notices.retain(|x| !(x.kind == crate::workspaces::NoticeKind::Proposal && x.ws.as_deref() == Some(name.as_str()))),
                        Err(e) => {
                            log::warn!("[shelf] {name}: {e}");
                            s.show_caption(i18n::t("wsm_failed"), "", true, 3.0);
                        }
                    }
                    cx.notify();
                });
                bar.shelf_load(cx);
            });
        })
        .detach();
    }

    /// "Duplicate" on a card: a copy on the lowest free number, under the first free copy name.
    pub(crate) fn duplicate_ws(&mut self, name: &str, cx: &mut Context<Self>) {
        let job = {
            let s = self.shell.read(cx);
            let Some(d) = s.ws.by_name(name).cloned() else { return };
            let used: Vec<i64> = s.ws.defs.iter().map(|d| d.index).chain(s.ws.saved.iter().map(|d| d.index)).collect();
            let busy: Vec<i64> = s.ws.active.view().windows.iter().map(|w| w.ws).collect();
            let names: Vec<String> = s.ws.defs.iter().map(|d| d.name.clone()).chain(s.ws.saved.iter().map(|d| d.name.clone())).collect();
            let new = os_wsfiles::copy_name(name, |c| names.iter().any(|n| n == c));
            free_slot(&used, &busy).zip(new).map(|(slot, new)| {
                let (en, tr) = copy_labels(&d, &new);
                (slot, new, en, tr)
            })
        };
        self.close(cx);
        let Some((slot, new, en, tr)) = job else {
            self.shell.update(cx, |s, cx| {
                s.show_caption(i18n::t("card_no_slot"), "", true, 3.0);
                cx.notify();
            });
            return;
        };
        let from = name.to_string();
        let label = en.clone();
        let work = cx.background_executor().spawn(async move {
            let r = os_wsfiles::duplicate(&from, &new, slot, &en, &tr);
            if r.is_ok() {
                crate::workspaces::os_ws(&["sync"]);
            }
            r
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |bar, cx| {
                bar.shell.update(cx, |s, cx| {
                    match result {
                        Ok(()) => s.show_caption(i18n::t("card_duplicated"), &label, false, 3.0),
                        Err(e) => {
                            log::warn!("[card] duplicate: {e}");
                            s.show_caption(i18n::t("wsm_failed"), "", true, 3.0);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// The shelf's rows: the saved cartridges, "new workspace", the suggested ones.
    pub(super) fn shelf_panel(&mut self, _shell: &Snap, cx: &mut Context<Self>) -> Rows {
        let shelf = {
            let s = self.shell.read(cx);
            shelf(&s.ws.defs, &s.ws.saved, &self.ws_tabs.proposals)
        };
        let mut r = Rows::new();
        r.add(HEAD, div().size_full().flex().items_center().px(px(10.0)).child(label(i18n::t("shelf_title"), style::muted())));
        r.add(LABEL_H, div().size_full().flex().items_end().px(px(10.0)).pb(px(4.0)).child(label(i18n::t("shelf_saved"), style::faint())));
        for c in &shelf.saved {
            let keys = if c.slot_taken {
                label(i18n::tf("shelf_slot_taken", c.index), style::faint()).into_any_element()
            } else {
                let ws = c.name.clone();
                icon_key(format!("shelf-in-{}", c.name), Icon::ArrowUp, "shelf_insert")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |bar, _, _, cx| {
                            cx.stop_propagation();
                            bar.close(cx);
                            let act = crate::wsmenu::WsAct::Set { ws: ws.clone(), key: "enabled", value: "true".into() };
                            bar.shell.update(cx, |s, _| s.ws_run(act));
                        }),
                    )
                    .into_any_element()
            };
            r.add(SHELF_ROW, shelf_row(c, keys));
        }
        // A new one: the overview's "describe a new workspace" card takes the sentence for the agent.
        let new = div()
            .id("shelf-new")
            .size_full()
            .mx(px(4.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .child(div().flex_none().w(px(46.0)).h(px(24.0)).flex().items_center().justify_center().border_1().border_color(style::edge()).child(icon(Icon::Plus, 13.0, style::text())))
            .child(value(i18n::t("shelf_new"), style::text()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|bar, _, _, cx| {
                    cx.stop_propagation();
                    bar.close(cx);
                    bar.shell.update(cx, |s, cx| {
                        s.describe_new_workspace(cx);
                        cx.notify();
                    });
                }),
            );
        r.add(SHELF_ROW, new);
        r.add(LABEL_H, div().size_full().flex().items_end().px(px(10.0)).pb(px(4.0)).child(label(i18n::t("shelf_suggested"), style::faint())));
        if shelf.suggested.is_empty() {
            r.add(ROW, div().size_full().flex().items_center().px(px(10.0)).child(value(i18n::t("shelf_none_suggested"), style::faint())));
        }
        for c in &shelf.suggested {
            let (a, d) = (c.name.clone(), c.name.clone());
            let keys = div()
                .flex()
                .gap(px(4.0))
                .when(c.slot_taken, |k| k.child(label(i18n::tf("shelf_slot_taken", c.index), style::faint())))
                .when(!c.slot_taken, |k| {
                    k.child(icon_key(format!("shelf-ok-{}", c.name), Icon::Check, "shelf_accept").on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |bar, _, _, cx| {
                            cx.stop_propagation();
                            bar.shelf_decide(a.clone(), true, cx);
                        }),
                    ))
                })
                .child(icon_key(format!("shelf-no-{}", c.name), Icon::Close, "shelf_dismiss").on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |bar, _, _, cx| {
                        cx.stop_propagation();
                        bar.shelf_decide(d.clone(), false, cx);
                    }),
                ))
                .into_any_element();
            r.add(SHELF_ROW, shelf_row(c, keys));
        }
        r
    }

    /// The `+` slot after the cartridges: a dashed empty cartridge; a pending new-workspace proposal
    /// puts a dot on it.
    pub(crate) fn shelf_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        let pending = {
            let s = self.shell.read(cx);
            s.ws.notices.iter().any(|n| n.kind == crate::workspaces::NoticeKind::Proposal && n.ws.as_ref().is_some_and(|w| s.ws.by_name(w).is_none()))
        };
        let open = self.open_module() == Some(Module::Shelf);
        let modules = self.rects.clone();
        let look = Look { fill: None, edge: if open { style::text() } else { style::muted() }, spine: None, ridges: None, dashed: true, notch: NOTCH };
        div()
            .id("ws-shelf")
            .relative()
            .flex_none()
            .w(px(30.0))
            .h(px(CART_H))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .tooltip(tip(i18n::t("shelf_open")))
            .child(shape(look))
            .child(icon(Icon::Plus, 12.0, style::text()))
            .when(pending, |d| d.child(div().absolute().top(px(3.0)).left(px(4.0)).size(px(4.0)).rounded_full().bg(style::text())))
            .child(canvas(move |b, _, _| {
                modules.borrow_mut().insert(Module::Shelf, b);
            }, |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|bar, _, window, cx| {
                    cx.stop_propagation();
                    bar.shelf_toggle(window, cx);
                }),
            )
            .into_any_element()
    }
}

/// A shelf row: the small cartridge, the label and the intent, the keys.
fn shelf_row(c: &ShelfCart, keys: AnyElement) -> AnyElement {
    let brief = if c.brief.trim().is_empty() { String::new() } else { short(c.brief.trim(), 44) };
    div()
        .size_full()
        .px(px(10.0))
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(mini_cart(c))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .child(value(c.label.upper(), style::text()))
                .when(!brief.is_empty(), |d| d.child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().font_family(style::sans()).text_size(px(11.0)).text_color(style::muted()).child(brief))),
        )
        .child(keys)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn covers(rects: &[R], px: f32, py: f32) -> bool {
        rects.iter().any(|&(x, y, w, h)| px >= x && px < x + w && py >= y && py < y + h)
    }

    #[test]
    fn the_outline_is_closed_with_a_45_degree_notch() {
        let (w, h, n) = (80.0, CART_H, NOTCH);
        let o = outline(w, h, n);
        // Every border pixel of the body is on the outline, except the cut corner.
        for x in 0..w as i32 {
            let x = x as f32;
            assert!(covers(&o, x, h - 1.0), "bottom {x}");
            assert_eq!(covers(&o, x, 0.0), x <= w - n, "top {x}: open over the cut");
        }
        for y in 0..h as i32 {
            let y = y as f32;
            assert!(covers(&o, 0.0, y), "left {y}");
            assert_eq!(covers(&o, w - 1.0, y), y >= n - 1.0, "right {y}: starts at the cut");
        }
        // The cut is a staircase: one pixel per row, stepping right by one.
        for i in 0..n as i32 {
            let i = i as f32;
            assert!(covers(&o, w - n + i, i), "cut {i}");
            assert!(!covers(&o, w - n + i + 1.0, i) || i == n - 1.0, "only one pixel per row {i}");
        }
        // Lines are 1 px.
        assert!(o.iter().all(|&(_, _, w, h)| w == 1.0 || h == 1.0));
    }

    #[test]
    fn the_fill_stays_inside_the_outline_and_out_of_the_cut() {
        let (w, h, n) = (80.0, CART_H, NOTCH);
        let f = fill_rects(w, h, n);
        let o = outline(w, h, n);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let (x, y) = (x as f32, y as f32);
                let inside = x >= 1.0 && x < w - 1.0 && y >= 1.0 && y < h - 1.0 && x < w - n + y;
                assert_eq!(covers(&f, x, y), inside, "({x}, {y})");
                assert!(!(covers(&f, x, y) && covers(&o, x, y)), "fill over the line at ({x}, {y})");
            }
        }
    }

    #[test]
    fn spine_and_ridges_sit_inside_clear_of_the_cut() {
        let (w, h, n) = (64.0, CART_H, NOTCH);
        let (sx, sy, sw, sh) = spine(h);
        assert_eq!((sx, sw), (1.0, SPINE));
        assert!(sy >= 1.0 && sy + sh <= h - 1.0);
        let r = ridges(w, h, n);
        assert_eq!(r.len(), 3);
        for (x, y, rw, rh) in r {
            assert_eq!(rw, 1.0);
            assert!(x > w - RIDGES_W && x < w - 1.0, "within the ridge room: {x}");
            assert!(y > n && y + rh < h - 1.0, "under the cut, above the bottom");
        }
        assert!(r[0].0 - r[1].0 == 2.0 && r[1].0 - r[2].0 == 2.0, "evenly spaced");
        // The seated cartridge still fits the bay, and the bay the bar.
        assert!(BAY_PAD + SEAT + CART_H <= BAY_H && BAY_H < crate::topbar::BAR_H);
    }

    #[test]
    fn notches_fit_and_the_panel_grows_its_own() {
        assert_eq!(notch(80.0, 30.0, 6.0), 6.0);
        assert_eq!(notch(8.0, 30.0, 6.0), 4.0, "half the width at most");
        assert_eq!(notch(80.0, 3.0, 6.0), 1.0);
        assert_eq!(panel_notch(CART_H), NOTCH, "a cartridge's notch at its size");
        assert_eq!(panel_notch(360.0), CARD_NOTCH, "the card's at its size");
        assert!(panel_notch(200.0) > NOTCH && panel_notch(200.0) < CARD_NOTCH);
    }

    #[test]
    fn dashes_lie_on_the_outline_and_leave_gaps() {
        let o = outline(60.0, CART_H, NOTCH);
        let d = dashed(&o);
        let len = |v: &[R]| v.iter().map(|&(_, _, w, h)| w * h).sum::<f32>();
        assert!(len(&d) < len(&o) * 0.7 && len(&d) > len(&o) * 0.4, "{} of {}", len(&d), len(&o));
        for &(x, y, w, h) in &d {
            assert!(w <= 3.0 && h <= 3.0, "no dash longer than 3 px");
            assert!(covers(&o, x, y) && covers(&o, x + w - 1.0, y + h - 1.0), "on the outline");
        }
    }

    #[test]
    fn stickers() {
        assert_eq!(sticker(1, "Home", false), "01 HOME");
        assert_eq!(sticker(2, "Focus", true), "02");
    }

    fn def(brief: &str) -> WsDef {
        crate::workspaces::parse_defs(&json!({ "workspaces": [
            { "name": "focus", "index": 2, "label": { "en": "Focus" }, "brief": brief, "apps": ["zed", "os-term"],
              "tiles": { "pinned": ["clock"] } }
        ] }))
        .remove(0)
    }

    fn rule(v: serde_json::Value) -> Rule {
        Rule::parse(&v, std::path::Path::new("/home/u")).expect("rule")
    }

    fn rules() -> Vec<Rule> {
        vec![
            rule(json!({ "name": "Mornings", "trigger": { "type": "time", "at": "09:00", "days": "weekdays" }, "actions": [ { "type": "workspace", "to": "focus" } ] })),
            rule(json!({ "name": "Quiet", "trigger": { "type": "workspace_switched", "workspace": "focus" },
                         "actions": [ { "type": "setting", "key": "dnd", "value": "on" }, { "type": "notify", "text": "Deep work" } ] })),
            rule(json!({ "name": "Other", "trigger": { "type": "time", "at": "10:00" }, "actions": [ { "type": "workspace", "to": "fun" } ] })),
            rule(json!({ "name": "Off", "enabled": false, "trigger": { "type": "time", "at": "11:00" }, "actions": [ { "type": "workspace", "to": "focus" } ] })),
        ]
    }

    #[test]
    fn a_workspaces_rules_are_its_schedule_entry_and_dnd() {
        let lang = describe::Lang::En;
        let r = ws_rules(&rules(), "focus", lang, &|_| None);
        assert_eq!(r.auto, vec![describe::trigger(&rules()[0].trigger, lang)], "only enabled rules that switch to it");
        assert!(r.auto[0].contains("09:00"), "{:?}", r.auto);
        assert!(r.dnd, "a dnd setting on entry");
        assert_eq!(r.on_entry.len(), 1, "the notify, not the dnd: {:?}", r.on_entry);
        assert_eq!(ws_rules(&rules(), "work", lang, &|_| None), WsRules::default());
        // A condition on the workspace counts as on entry too.
        let cond = rule(json!({ "name": "c", "trigger": { "type": "app_opened", "class": "zed" }, "conditions": [ { "type": "workspace", "is": "focus" } ],
                                "actions": [ { "type": "setting", "key": "dnd", "value": "off" } ] }));
        let r = ws_rules(&[cond], "focus", lang, &|_| None);
        assert!(!r.dnd && r.on_entry.is_empty());
    }

    #[test]
    fn the_card_shows_intent_rules_apps_and_keys() {
        let r = ws_rules(&rules(), "focus", describe::Lang::En, &|_| None);
        let c = card(&def("Deep work on os-shell.\n  Silence everything."), "Focus", &r, false, Some(5));
        assert_eq!(c.title, "02 FOCUS");
        assert_eq!(c.kind, crate::wstype::WsType::Tiles, "no type and the default policy: a tile board");
        let mut apps = def("x");
        apps.kind = crate::wstype::WsType::Apps;
        assert_eq!(card(&apps, "Focus", &r, false, None).kind, crate::wstype::WsType::Apps);
        assert_eq!(c.brief.as_deref(), Some("Deep work on os-shell. Silence everything."), "plain text on one line");
        let labels: Vec<&str> = c.facts.iter().map(|(k, _)| *k).collect();
        assert_eq!(labels, ["card_schedule", "card_dnd", "card_on_entry", "card_apps", "card_pinned"]);
        assert_eq!(c.facts[3].1, "zed, os-term");
        assert_eq!(c.facts[4].1, i18n::t("card_one_pinned"));
        assert_eq!(c.keys, [CardKey::Switch, CardKey::Edit, CardKey::Duplicate]);
        // Active: no switch; no free number: no duplicate; no rules and no brief.
        let mut bare = def("  ");
        bare.apps.clear();
        bare.pinned.clear();
        let c = card(&bare, "Focus", &WsRules::default(), true, None);
        assert_eq!(c.brief, None);
        assert_eq!(c.facts, vec![("card_rules", i18n::t("card_no_rules").to_string())]);
        assert_eq!(c.keys, [CardKey::Edit]);
        // Many lines: two and a count.
        let many = WsRules { auto: vec!["a".into(), "b".into(), "c".into()], ..Default::default() };
        assert_eq!(card(&bare, "F", &many, true, None).facts[0].1, "a\nb\n+1");
    }

    #[test]
    fn duplicates_take_a_free_number_and_a_numbered_label() {
        assert_eq!(free_slot(&[1, 2, 3], &[4]), Some(5));
        assert_eq!(free_slot(&[1, 2, 3, 4, 5, 6, 7, 8], &[9]), None);
        let d = def("x");
        assert_eq!(copy_labels(&d, "focus-2"), ("Focus 2".into(), String::new()));
        let mut tr = d.clone();
        tr.label_tr = "Odak".into();
        assert_eq!(copy_labels(&tr, "focus-3").1, "Odak 3");
    }

    #[test]
    fn the_shelf_maps_saved_definitions_and_new_proposals() {
        let defs = crate::workspaces::parse_defs(&json!({ "workspaces": [
            { "name": "work", "index": 1 }, { "name": "focus", "index": 2 }
        ] }));
        let saved = crate::workspaces::parse_saved(&json!({ "saved": [
            { "name": "fun", "index": 3, "label": { "en": "Fun" }, "icon": "gamepad-2", "hue": "pink", "brief": "Games" },
            { "name": "old", "index": 2, "label": { "en": "Old" } },
            { "name": "BAD", "index": 4 }
        ] }));
        let p = |name: &str, index: i64, hue: Option<&str>| os_wsfiles::Proposed {
            name: name.into(),
            index,
            label_en: String::new(),
            label_tr: String::new(),
            icon: "file-text".into(),
            hue: hue.map(String::from),
            brief: "Taxes 2026, drafted from your mail".into(),
        };
        let proposals = [p("taxes", 6, Some("mint")), p("focus", 2, None), p("fun", 3, None), p("late", 1, Some("nope"))];
        let s = shelf(&defs, &saved, &proposals);
        let names = |v: &[ShelfCart]| v.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&s.saved), ["old", "fun"], "by number; a bad name is dropped");
        assert!(s.saved.iter().all(|c| c.origin == Origin::Saved));
        assert!(s.saved[0].slot_taken, "focus holds 2");
        assert_eq!((s.saved[1].label.as_str(), s.saved[1].hue, s.saved[1].slot_taken), ("Fun", Plate::parse("pink"), false));
        assert_eq!(names(&s.suggested), ["late", "taxes"], "a change to an existing or saved workspace is not a cartridge");
        let taxes = &s.suggested[1];
        assert_eq!((taxes.origin, taxes.index, taxes.label.as_str(), taxes.hue), (Origin::Proposed, 6, "taxes", Plate::parse("mint")));
        assert_eq!(taxes.brief, "Taxes 2026, drafted from your mail");
        assert!(s.suggested[0].slot_taken && s.suggested[0].hue.is_none(), "an unknown hue is neutral");
        assert_eq!(shelf(&defs, &[], &[]), Shelf::default());
    }
}
