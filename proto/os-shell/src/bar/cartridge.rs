//! Cartridges: the intent workspaces as calm keys at the left of the top bar (bar/wstabs.rs draws
//! them with the bar's own key frame, `topbar::key_frame`): the workspace's logo and its label
//! (`HOME`), on the same axis, height, radius and text size as the clock and the right-side modules.
//! The active one has the bar's pressed-key fill and its logo in the workspace's plate hue; hovering
//! shows the key's hover fill. The `+` key after them opens the shelf.
//!
//! This module holds what can be said without a window:
//! - the label (`sticker`): the name, no number; the logo alone on inactive keys when the bar is crowded;
//! - the hover card's content (`card`): the intent (the definition's `brief`), its rules from os-rules
//!   (`ws_rules`: rules that switch to it, what runs on entry, Do Not Disturb), its apps and pinned tiles,
//!   and its icon keys (switch to, edit, duplicate). The card is a plain bar dropdown;
//! - the shelf behind the `+` key (`shelf`): saved cartridges (disabled definitions, `defs.json`
//!   `saved`), "new workspace", and the agent's pending `workspace_create` proposals (faint until
//!   accepted, with accept and dismiss keys).
//!
//! The shelf's dropdown and the card's actions (duplicate, accept, dismiss) are the bar's (`impl Bar`).
use super::panels::{Rows, HEAD, LABEL_H, ROW};
use super::ui::{button_row, icon_key, label, line, value};
use crate::i18n::{self, Upper};
use crate::topbar::{key_frame, short, Bar, Module, Snap};
use crate::workspaces::{SavedDef, WsDef};
use crate::style;
use gpui::{canvas, div, prelude::*, px, AnyElement, Context, MouseButton, Window};
use os_rules::{describe, Action, Condition, Rule, Trigger};
use os_ui::icons::{icon, tip, Icon};
use os_ui::style::Plate;

/// The shelf's width (the history dropdown's, its nearest sibling).
pub(crate) const SHELF_W: f32 = super::history::PANEL_W;
/// Workspaces 1-9 (os-ws).
const SLOTS: std::ops::RangeInclusive<i64> = 1..=9;

/// A cartridge's label: the workspace's name (no number); none on an inactive cartridge when the bar is
/// crowded (the logo alone, the name as its tooltip).
pub(crate) fn sticker(label: &str, compact: bool) -> Option<String> {
    (!compact).then(|| label.upper())
}

/// More cartridges than this: the inactive ones show only their logo.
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
    /// The workspace's name: `FOCUS`.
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
    Card { title: label.upper(), kind: d.kind, brief, facts, keys }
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

/// A shelf row's logo: the workspace's own, in its plate hue (faint for a proposal).
fn shelf_logo(c: &ShelfCart) -> AnyElement {
    let ink = match c.origin {
        Origin::Proposed => style::faint(),
        Origin::Saved => c.hue.map_or(style::muted(), |p| p.fill()),
    };
    let custom = || if c.origin == Origin::Saved { super::wstabs::custom_logo(&c.name) } else { None };
    super::wstabs::logo_el(&super::wstabs::resolve(&c.icon, &c.name, c.index, custom), ink)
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

    /// The shelf's rows: the saved cartridges, "new workspace", the suggested ones; laid out as the
    /// history dropdown's (`line` rows, icon keys on the right).
    pub(super) fn shelf_panel(&mut self, _shell: &Snap, cx: &mut Context<Self>) -> Rows {
        let shelf = {
            let s = self.shell.read(cx);
            shelf(&s.ws.defs, &s.ws.saved, &self.ws_tabs.proposals)
        };
        let mut r = Rows::new();
        r.add(HEAD, line(label(i18n::t("shelf_title"), style::muted()), div()));
        r.add(LABEL_H, line(label(i18n::t("shelf_saved"), style::faint()), div()));
        for c in &shelf.saved {
            let keys = if c.slot_taken {
                label(i18n::tf("shelf_slot_taken", c.index), style::faint()).into_any_element()
            } else {
                let ws = c.name.clone();
                icon_key(format!("shelf-in-{}", c.name), Icon::ArrowUp, "shelf_insert", true)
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
            r.add(ROW, shelf_row(c, keys));
        }
        // A new one: the overview's "describe a new workspace" card takes the sentence for the agent.
        let new = button_row("shelf-new")
            .child(line(div().flex().items_center().gap(px(10.0)).child(icon(Icon::Plus, 13.0, style::text())).child(value(i18n::t("shelf_new"), style::text())), div()))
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
        r.add(ROW, new);
        r.add(LABEL_H, line(label(i18n::t("shelf_suggested"), style::faint()), div()));
        if shelf.suggested.is_empty() {
            r.add(ROW, line(value(i18n::t("shelf_none_suggested"), style::faint()), div()));
        }
        for c in &shelf.suggested {
            let (a, d) = (c.name.clone(), c.name.clone());
            let keys = div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .when(c.slot_taken, |k| k.child(label(i18n::tf("shelf_slot_taken", c.index), style::faint())))
                .when(!c.slot_taken, |k| {
                    k.child(icon_key(format!("shelf-ok-{}", c.name), Icon::Check, "shelf_accept", true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |bar, _, _, cx| {
                            cx.stop_propagation();
                            bar.shelf_decide(a.clone(), true, cx);
                        }),
                    ))
                })
                .child(icon_key(format!("shelf-no-{}", c.name), Icon::Close, "shelf_dismiss", true).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |bar, _, _, cx| {
                        cx.stop_propagation();
                        bar.shelf_decide(d.clone(), false, cx);
                    }),
                ))
                .into_any_element();
            r.add(ROW, shelf_row(c, keys));
        }
        r
    }

    /// The `+` key after the cartridges, a bar key like the others; a pending new-workspace proposal
    /// puts the busy dot on it.
    pub(crate) fn shelf_slot(&self, cx: &mut Context<Self>) -> AnyElement {
        let pending = {
            let s = self.shell.read(cx);
            s.ws.notices.iter().any(|n| n.kind == crate::workspaces::NoticeKind::Proposal && n.ws.as_ref().is_some_and(|w| s.ws.by_name(w).is_none()))
        };
        let open = self.open_module() == Some(Module::Shelf);
        let modules = self.rects.clone();
        key_frame("ws-shelf".into(), open)
            .tooltip(tip(i18n::t("shelf_open")))
            .child(icon(Icon::Plus, 13.0, if open { style::text() } else { style::muted() }))
            .when(pending, |d| d.child(super::wstabs::busy_dot(style::text())))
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

/// A shelf row: the workspace's logo, its label (`TRAVEL`) and its intent, the keys.
fn shelf_row(c: &ShelfCart, keys: AnyElement) -> AnyElement {
    let ink = if c.origin == Origin::Proposed { style::muted() } else { style::text() };
    let left = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(shelf_logo(c))
        .child(value(c.label.upper(), ink))
        .when(!c.brief.trim().is_empty(), |d| d.child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::muted()).child(short(c.brief.trim(), 44))));
    line(left, keys).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stickers() {
        assert_eq!(sticker("Home", false).as_deref(), Some("HOME"), "the name, no number");
        assert_eq!(sticker("Focus", true), None, "crowded: the logo alone");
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
        assert_eq!(c.title, "FOCUS");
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
