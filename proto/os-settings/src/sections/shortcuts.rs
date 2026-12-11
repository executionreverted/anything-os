//! Keyboard shortcuts: every system action of /etc/os/hypr/binds.lua by group with its keys as keycaps,
//! and the user's own shortcuts (a command, an os-ctl verb or a prompt for the agent). Clicking a
//! combination records a new one in this window (Esc cancels, Backspace clears it); one that another
//! shortcut has shows who, with swap or replace. Every change writes ~/.config/os/keybinds.json and
//! reloads Hyprland, so it applies at once, and leaves an undo notice. While recording, Hyprland sits in
//! the os-record submap so the keys reach this window (os_keybinds::recording).
use super::{list_row, text_box, Body, Ctl, Val};
use crate::catalog::fold;
use crate::i18n::{self, Sentence};
use crate::{ui, Field, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Div, Keystroke, SharedString, Stateful};
use os_keybinds::{Combo, Owner, Problem, Run, Shortcuts, User, GROUPS, VERBS};
use os_ui::icons::{tip, Icon};
use os_ui::style;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Hyprland is in the os-record submap (reset when the window closes mid-recording).
static RECORDING: AtomicBool = AtomicBool::new(false);
/// A recording that gets no keys ends by itself (the window may have lost the keyboard).
const RECORD_SECS: u64 = 15;

/// What a recorded combination is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// An entry of a shortcut (None: one more entry).
    Entry(Owner, Option<String>),
    /// The keys of the shortcut being added.
    Form,
}

/// A recorded combination that another shortcut already has.
#[derive(Clone, Debug)]
pub struct Clash {
    pub target: Target,
    pub new: String,
    pub with: Vec<(Owner, String)>,
}

/// The "add a shortcut" form.
#[derive(Clone, Debug)]
pub struct Form {
    pub name: String,
    /// "command", "osctl" or "ask".
    pub kind: &'static str,
    /// The command or the prompt.
    pub text: String,
    pub verb: &'static str,
    pub keys: String,
}

impl Form {
    fn run(&self) -> Option<Run> {
        let text = if self.kind == "osctl" { self.verb.to_string() } else { self.text.trim().to_string() };
        (!text.is_empty()).then(|| Run::from_kind(self.kind, text)).flatten()
    }

    fn ready(&self) -> bool {
        !self.name.trim().is_empty() && !self.keys.is_empty() && self.run().is_some()
    }
}

#[derive(Default)]
pub struct KeysPage {
    pub table: Option<Result<Shortcuts, String>>,
    pub rec: Option<Target>,
    rec_gen: u64,
    pub clash: Option<Clash>,
    /// A message under one row (what was wrong with the recorded keys).
    pub note: Option<(Target, String)>,
    /// The file before the last change and what the change was.
    pub undo: Option<(User, String)>,
    /// Applying failed.
    pub msg: crate::Msg,
    pub form: Option<Form>,
    /// The row a search result opened.
    pub focus: Option<Owner>,
}

/// Resets the submap if the window goes away while recording.
pub fn window_closed() {
    if RECORDING.swap(false, Ordering::SeqCst) {
        os_keybinds::recording(false);
    }
}

fn tr() -> bool {
    i18n::lang() == i18n::Lang::Tr
}

/// GPUI's key name as an xkb key name.
fn xkb_key(key: &str) -> Result<String, Problem> {
    let named = match key {
        "enter" => "Return",
        "backspace" => "BackSpace",
        "pageup" => "Prior",
        "pagedown" => "Next",
        "printscreen" | "print" => "Print",
        "," => "comma",
        "." => "period",
        "/" => "slash",
        "\\" => "backslash",
        "-" => "minus",
        "=" => "equal",
        "+" => "plus",
        "*" => "asterisk",
        ";" => "semicolon",
        "'" => "apostrophe",
        "`" => "grave",
        "[" => "bracketleft",
        "]" => "bracketright",
        "<" => "less",
        "\"" => "quotedbl",
        "ç" | "Ç" => "ccedilla",
        "ş" | "Ş" => "scedilla",
        "ğ" | "Ğ" => "gbreve",
        "ü" | "Ü" => "udiaeresis",
        "ö" | "Ö" => "odiaeresis",
        "ı" => "idotless",
        "İ" => "I",
        other => other,
    };
    os_keybinds::canon_key(named)
}

fn problem_text(p: &Problem) -> String {
    match p {
        Problem::UnknownKey(_) => i18n::t("sc_p_key").to_string(),
        Problem::NeedsModifier => i18n::t("sc_p_modifier").to_string(),
        other => other.to_string(),
    }
}

/// Keycap texts of one entry: its modifiers, then its key (or the action's fixed keys).
fn caps(t: &Shortcuts, owner: &Owner, entry: &str) -> Vec<String> {
    let action = match owner {
        Owner::Action(id) => t.action(id),
        Owner::Custom(_) => None,
    };
    match action.filter(|a| a.modifiers_only()) {
        Some(a) => Combo::parse_mods(entry).map(|c| c.mod_names().into_iter().map(String::from).chain([a.each_cap()]).collect()).unwrap_or_else(|_| vec![entry.to_string()]),
        None => Combo::parse(entry).map(|c| c.mod_names().into_iter().map(String::from).chain([os_keybinds::cap(&c.key)]).collect()).unwrap_or_else(|_| vec![entry.to_string()]),
    }
}

fn keycap(text: &str, lit: bool) -> Div {
    div()
        .flex_none()
        .h(px(22.0))
        .min_w(px(24.0))
        .px(px(7.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(if lit { style::text() } else { style::key() })
        .border_1()
        .border_color(if lit { style::text() } else { style::cap() })
        .font_family(style::mono())
        .text_size(px(10.0))
        .text_color(if lit { style::bg() } else { style::text() })
        .child(text.to_string())
}

/// One combination as a row of keycaps; a click records a new one in its place.
fn combo_key(id: String, caps: &[String]) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.0))
        .p(px(3.0))
        .rounded(px(9.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .hover(|s| s.border_color(style::edge_lit()).bg(style::tile_hover()))
        .children(caps.iter().map(|c| keycap(c, false)))
}

/// A quiet square key (one per row, so it stays in the background until pointed at).
fn ghost_key(id: String, glyph: Icon, words: &str) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .size(px(ui::KEY_H))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(9.0))
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .hover(|s| s.bg(style::key()).border_color(style::edge_lit()))
        .tooltip(tip(words.sentence()))
        .child(os_ui::icons::icon(glyph, 14.0, style::muted()))
}

/// The box that waits for keys.
fn recording_box(mods_only: bool) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.0))
        .h(px(30.0))
        .px(px(10.0))
        .rounded(px(9.0))
        .border_1()
        .border_color(style::edge_lit())
        .bg(style::tile_hover())
        .child(div().size(px(6.0)).rounded_full().bg(style::text()))
        .child(ui::mono(i18n::t(if mods_only { "sc_press_mods" } else { "sc_press" }).sentence()))
        .child(div().flex().items_center().gap(px(4.0)).child(keycap("ESC", false)).child(ui::label(i18n::t("cancel"))))
        .child(div().flex().items_center().gap(px(4.0)).child(keycap("⌫", false)).child(ui::label(i18n::t("sc_clear"))))
}

impl Settings {
    pub(crate) fn load_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, Shortcuts::load, |this, r, _| this.keys.table = Some(r));
    }

    fn table(&self) -> Option<&Shortcuts> {
        self.keys.table.as_ref().and_then(|t| t.as_ref().ok())
    }

    // ----- recording ---------------------------------------------------------------------------

    fn start_recording(&mut self, target: Target, cx: &mut Context<Self>) {
        self.field = None;
        self.keys.clash = None;
        self.keys.note = None;
        self.keys.rec = Some(target);
        self.keys.rec_gen += 1;
        let gen = self.keys.rec_gen;
        if !RECORDING.swap(true, Ordering::SeqCst) {
            std::thread::spawn(|| os_keybinds::recording(true));
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(RECORD_SECS)).await;
            let _ = this.update(cx, |view, cx| {
                if view.keys.rec.is_some() && view.keys.rec_gen == gen {
                    view.stop_recording();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Ends a recording (and the os-record submap).
    pub(crate) fn stop_recording(&mut self) {
        self.keys.rec = None;
        if RECORDING.swap(false, Ordering::SeqCst) {
            std::thread::spawn(|| os_keybinds::recording(false));
        }
    }

    pub(crate) fn recording(&self) -> bool {
        self.keys.rec.is_some()
    }

    /// A key while recording: Esc cancels, Backspace clears, anything else with its modifiers is the
    /// new combination (modifiers only for an action over a fixed key set).
    pub(crate) fn record_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) {
        let Some(target) = self.keys.rec.clone() else { return };
        let m = &ks.modifiers;
        let key = ks.key.as_str();
        if matches!(key, "shift" | "control" | "alt" | "platform" | "super" | "function" | "capslock") {
            return;
        }
        let plain = !(m.control || m.alt || m.platform || m.shift);
        if plain && key == "escape" {
            return self.stop_recording();
        }
        if plain && key == "backspace" {
            self.stop_recording();
            return self.clear(target, cx);
        }
        let mut mods = 0;
        for (on, bit) in [(m.platform, os_keybinds::SUPER), (m.control, os_keybinds::CTRL), (m.alt, os_keybinds::ALT), (m.shift, os_keybinds::SHIFT)] {
            if on {
                mods |= bit;
            }
        }
        let mods_only = self.mods_only(&target);
        let entry = if mods_only {
            Ok(Combo { mods, key: String::new() }.to_string())
        } else {
            xkb_key(key).map(|k| Combo { mods, key: k }.to_string())
        };
        let checked = entry.and_then(|e| match &target {
            Target::Entry(Owner::Action(id), _) => self.table().and_then(|t| t.action(id)).ok_or(Problem::UnknownAction(id.clone())).and_then(|a| a.entry(&e)),
            _ => Combo::parse(&e).and_then(|c| c.check().map(|_| c.to_string())),
        });
        match checked {
            Ok(entry) => {
                self.stop_recording();
                self.recorded(target, entry, cx);
            }
            // Wrong keys: say why and keep listening.
            Err(p) => self.keys.note = Some((target, problem_text(&p))),
        }
    }

    fn mods_only(&self, target: &Target) -> bool {
        match target {
            Target::Entry(Owner::Action(id), _) => self.table().and_then(|t| t.action(id)).is_some_and(|a| a.modifiers_only()),
            _ => false,
        }
    }

    fn recorded(&mut self, target: Target, entry: String, cx: &mut Context<Self>) {
        let Some(t) = self.table() else { return };
        let owner = match &target {
            Target::Entry(o, _) => o.clone(),
            // The form's shortcut does not exist yet: compare with everything.
            Target::Form => Owner::Custom(usize::MAX),
        };
        if let Target::Entry(_, Some(old)) = &target {
            if *old == entry {
                return;
            }
        }
        let with = t.conflicts(&owner, &entry);
        if !with.is_empty() {
            self.keys.clash = Some(Clash { target, new: entry, with });
            return;
        }
        self.put(target, entry, cx);
    }

    /// Gives the target its new combination.
    fn put(&mut self, target: Target, entry: String, cx: &mut Context<Self>) {
        match target {
            Target::Form => {
                if let Some(f) = self.keys.form.as_mut() {
                    f.keys = entry;
                }
            }
            Target::Entry(owner, old) => {
                let what = self.table().map(|t| t.label(&owner, tr())).unwrap_or_default();
                self.change(i18n::tf("sc_changed", what), cx, move |t| t.replace(&owner, old.as_deref().unwrap_or(""), Some(&entry)));
            }
        }
    }

    fn clear(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Form => {
                if let Some(f) = self.keys.form.as_mut() {
                    f.keys.clear();
                }
            }
            Target::Entry(owner, Some(old)) => {
                let what = self.table().map(|t| t.label(&owner, tr())).unwrap_or_default();
                self.change(i18n::tf("sc_changed", what), cx, move |t| t.replace(&owner, &old, None));
            }
            Target::Entry(_, None) => {}
        }
    }

    /// Resolves a clash: `swap` gives the other shortcut the old keys, else they lose them.
    fn settle(&mut self, swap: bool, cx: &mut Context<Self>) {
        let Some(c) = self.keys.clash.take() else { return };
        if let Target::Form = c.target {
            let with = c.with.clone();
            let what = self.table().map(|t| with.iter().map(|(o, _)| t.label(o, tr())).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            self.change(i18n::tf("sc_changed", what), cx, move |t| with.iter().try_for_each(|(o, e)| t.replace(o, e, None)));
            if let Some(f) = self.keys.form.as_mut() {
                f.keys = c.new;
            }
            return;
        }
        let Target::Entry(owner, old) = c.target else { return };
        let what = self.table().map(|t| t.label(&owner, tr())).unwrap_or_default();
        let (new, with) = (c.new, c.with);
        self.change(i18n::tf("sc_changed", what), cx, move |t| {
            for (o, theirs) in &with {
                let give = if swap { old.as_deref() } else { None };
                t.replace(o, theirs, give)?;
            }
            t.replace(&owner, old.as_deref().unwrap_or(""), Some(&new))
        });
    }

    // ----- changes -----------------------------------------------------------------------------

    /// Edits a copy of the table; if it changed, writes the user's file, reloads Hyprland and keeps
    /// the previous file for undo.
    fn change(&mut self, what: String, cx: &mut Context<Self>, edit: impl FnOnce(&mut Shortcuts) -> Result<(), Problem>) {
        let Some(t) = self.table() else { return };
        let mut next = t.clone();
        if let Err(p) = edit(&mut next) {
            self.keys.msg = Some(Err(problem_text(&p)));
            return;
        }
        let before = t.user.clone();
        if next.user == before {
            return;
        }
        let user = next.user.clone();
        self.keys.table = Some(Ok(next));
        self.keys.undo = Some((before, what));
        self.write(user, cx);
    }

    fn write(&mut self, user: User, cx: &mut Context<Self>) {
        self.keys.msg = None;
        self.bg(cx, move || user.save().and_then(|_| os_keybinds::reload()), |this, r, _| this.keys.msg = r.err().map(Err));
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some((before, _)) = self.keys.undo.take() else { return };
        let Some(Ok(t)) = self.keys.table.as_mut() else { return };
        t.user = before.clone();
        self.keys.clash = None;
        self.write(before, cx);
    }

    pub(crate) fn add_custom(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.keys.form.clone().filter(Form::ready) else { return };
        let Some(run) = f.run() else { return };
        self.field = None;
        self.keys.form = None;
        let name = f.name.trim().to_string();
        self.change(i18n::tf("sc_added", &name), cx, move |t| t.add_custom(&name, &f.keys, run));
    }

    // ----- search ------------------------------------------------------------------------------

    /// Shortcuts matching `query` by action name (both languages, any part of a word) or by keys (whole
    /// keys of one combination: "super q", "ctrl+alt+t"): (owner, label, the keycaps shown).
    pub(crate) fn shortcut_hits(&self, query: &str) -> Vec<(Owner, String, Vec<String>)> {
        let Some(t) = self.table() else { return Vec::new() };
        let folded = fold(query);
        let tokens: Vec<&str> = folded.split_whitespace().collect();
        let keys: Vec<&str> = folded.split(|c: char| c.is_whitespace() || c == '+').filter(|k| !k.is_empty()).collect();
        if tokens.is_empty() {
            return Vec::new();
        }
        t.owners()
            .into_iter()
            .filter_map(|o| {
                let entries = t.entries(&o);
                let names = match &o {
                    Owner::Action(id) => os_keybinds::labels(id).map(|(en, tr)| format!("{en} {tr}")).unwrap_or_else(|| id.clone()),
                    Owner::Custom(i) => t.user.custom[*i].name.clone(),
                };
                let names = fold(&names);
                let by_keys = entries.iter().find(|e| {
                    let words: Vec<String> = caps(t, &o, e).iter().map(|c| fold(c)).chain(e.split('+').map(|w| fold(w.trim()))).collect();
                    !keys.is_empty() && keys.iter().all(|k| words.iter().any(|w| w == k))
                });
                let shown = match by_keys {
                    Some(e) => caps(t, &o, e),
                    None if tokens.iter().all(|tok| names.contains(tok)) => entries.first().map(|e| caps(t, &o, e)).unwrap_or_default(),
                    None => return None,
                };
                Some((o.clone(), t.label(&o, tr()), shown))
            })
            .collect()
    }

    /// A search result that opens the section on its row.
    pub(crate) fn shortcut_hit_row(&mut self, n: usize, owner: Owner, label: String, keys: Vec<String>, cx: &mut Context<Self>) -> AnyElement {
        let index = self.nav.len();
        let sec = crate::catalog::section_index("shortcuts");
        self.nav.push(super::Nav { id: "", module: n, sec });
        let on = self.kbd && self.cursor == index;
        div()
            .id(SharedString::from(format!("sc-hit-{n}")))
            .flex()
            .items_center()
            .gap(px(16.0))
            .px(px(14.0))
            .py(px(10.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(if on { gpui::Hsla::from(style::edge_lit()) } else { gpui::transparent_black() })
            .when(on, |d| d.bg(style::tile_hover()))
            .cursor_pointer()
            .hover(|s| s.bg(style::tile_hover()))
            .child(os_ui::icons::icon(Icon::Keyboard, 16.0, style::muted()))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(3.0)).child(ui::label(i18n::t("sec_shortcuts")).text_color(style::faint())).child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(style::text()).truncate().child(label)))
            .child(div().flex().gap(px(3.0)).children(keys.iter().map(|k| keycap(k, false))))
            .child(os_ui::icons::icon(Icon::ChevronRight, 16.0, style::muted()))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(i) = sec {
                    this.open_section(i, cx);
                    this.keys.focus = Some(owner.clone());
                }
                cx.notify();
            }))
            .into_any_element()
    }

    pub(crate) fn shortcuts_summary(&self) -> String {
        match self.table() {
            Some(t) if t.user.binds.is_empty() && t.user.custom.is_empty() => i18n::t("sc_defaults").to_string(),
            Some(t) => i18n::tf("sc_changed_n", t.user.binds.len() + t.user.custom.len()),
            None => String::new(),
        }
    }

    // ----- the section -------------------------------------------------------------------------

    pub(super) fn shortcuts_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        let t = match &self.keys.table {
            None => return b.push(super::loading()),
            Some(Err(e)) => return b.push(super::failed(i18n::t("sec_shortcuts"), e)),
            Some(Ok(t)) => t.clone(),
        };
        let mut head = ui::module().child(ui::note(i18n::t("sc_note")));
        if let Some((_, what)) = self.keys.undo.clone() {
            head = head.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(ui::status(what).flex_1().min_w_0().truncate())
                    .child(ui::key("sc-undo", i18n::t("sc_undo"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.undo(cx);
                        cx.notify();
                    }))),
            );
        }
        b.push(head.when_some(ui::message(&self.keys.msg), |d, m| d.child(m)));

        for group in GROUPS {
            let owners: Vec<Owner> = if group == "custom" {
                (0..t.user.custom.len()).map(Owner::Custom).collect()
            } else {
                t.actions.iter().filter(|a| a.group() == group).map(|a| Owner::Action(a.id.clone())).collect()
            };
            let mut m = ui::module().gap(px(0.0)).child(ui::head(os_keybinds::group_title(group, tr())).pb(px(6.0)).when(group == "custom" && self.keys.form.is_none(), |d| {
                d.child(ui::key("sc-add", i18n::t("l_shortcut_add"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.keys.form = Some(Form { name: String::new(), kind: "command", text: String::new(), verb: VERBS[0].0, keys: String::new() });
                    this.field = Some(Field::KeyName);
                    cx.notify();
                })))
            }));
            if group == "custom" {
                if let Some(f) = self.keys.form.clone() {
                    m = m.child(self.form_view(&f, cx));
                }
                if owners.is_empty() && self.keys.form.is_none() {
                    m = m.child(ui::status(i18n::t("sc_custom_none")));
                }
            }
            for o in owners {
                m = m.child(self.shortcut_row(&t, o, cx));
            }
            b.push(m);
        }
        self.rows(b, None, &["shortcuts_reset"], cx);
    }

    fn shortcut_row(&mut self, t: &Shortcuts, owner: Owner, cx: &mut Context<Self>) -> Div {
        let entries = t.entries(&owner);
        let label = t.label(&owner, tr());
        let key = match &owner {
            Owner::Action(id) => id.clone(),
            Owner::Custom(i) => format!("custom-{i}"),
        };
        let mods_only = matches!(&owner, Owner::Action(id) if t.action(id).is_some_and(|a| a.modifiers_only()));
        let changed = matches!(&owner, Owner::Action(id) if t.changed(id));
        let sub = match &owner {
            Owner::Custom(i) => {
                let c = &t.user.custom[*i];
                let what = match &c.run {
                    Run::OsCtl(v) => os_keybinds::verb_label(v, tr()),
                    other => other.text().to_string(),
                };
                Some(format!("{} {}", i18n::t(match c.run.kind() {
                    "command" => "sc_kind_command",
                    "osctl" => "sc_kind_osctl",
                    _ => "sc_kind_ask",
                }), what))
            }
            Owner::Action(_) => None,
        };
        let rec = self.keys.rec.clone();
        let recording_here = |old: Option<&String>| rec.as_ref() == Some(&Target::Entry(owner.clone(), old.cloned()));
        let mut keys = div().flex().flex_none().flex_wrap().justify_end().items_center().gap(px(4.0));
        for (n, e) in entries.iter().enumerate() {
            if recording_here(Some(e)) {
                keys = keys.child(recording_box(mods_only));
                continue;
            }
            let (o, e2) = (owner.clone(), e.clone());
            keys = keys.child(combo_key(format!("sc-{key}-{n}"), &caps(t, &owner, e)).tooltip(tip(i18n::t("sc_record_tip").sentence())).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.start_recording(Target::Entry(o.clone(), Some(e2.clone())), cx);
                cx.notify();
            })));
        }
        if recording_here(None) {
            keys = keys.child(recording_box(mods_only));
        } else if entries.is_empty() {
            let o = owner.clone();
            keys = keys.child(
                div()
                    .id(SharedString::from(format!("sc-{key}-none")))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(style::edge())
                    .cursor_pointer()
                    .hover(|s| s.border_color(style::edge_lit()))
                    .child(ui::label(i18n::t("sc_none")).text_color(style::faint()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.start_recording(Target::Entry(o.clone(), None), cx);
                        cx.notify();
                    })),
            );
        }
        let is_custom = matches!(owner, Owner::Custom(_));
        let o_add = owner.clone();
        let row = list_row()
            .when(self.keys.focus.as_ref() == Some(&owner), |d| d.bg(style::tile_hover()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(style::text()).truncate().child(label))
                    .when_some(sub, |d, s| d.child(div().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).truncate().child(s))),
            )
            .when(changed, |d| d.child(ui::label(i18n::t("sc_changed_mark")).text_color(style::faint())))
            .child(keys)
            // A custom shortcut has one combination: an empty slot keeps the columns aligned.
            .when(is_custom || entries.is_empty(), |d| d.child(div().size(px(ui::KEY_H)).flex_none()))
            .when(!is_custom && !entries.is_empty(), |d| {
                d.child(ghost_key(format!("sc-{key}-add"), Icon::Plus, i18n::t("sc_add_keys")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.start_recording(Target::Entry(o_add.clone(), None), cx);
                    cx.notify();
                })))
            })
            .child(match &owner {
                Owner::Action(id) if changed => {
                    let id = id.clone();
                    ui::icon_key(SharedString::from(format!("sc-{key}-reset")), Icon::Undo, i18n::t("reset")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let what = os_keybinds::label(&id, tr());
                        let id = id.clone();
                        this.change(i18n::tf("sc_reset_one", what), cx, move |t| {
                            t.reset(&id);
                            Ok(())
                        });
                        cx.notify();
                    }))
                }
                Owner::Custom(i) => {
                    let i = *i;
                    ui::icon_key(SharedString::from(format!("sc-{key}-rm")), Icon::Trash, i18n::t("remove")).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let what = this.table().map(|t| t.label(&Owner::Custom(i), tr())).unwrap_or_default();
                        this.change(i18n::tf("sc_removed", what), cx, move |t| {
                            t.user.custom.remove(i);
                            Ok(())
                        });
                        cx.notify();
                    }))
                }
                // Keeps the column of keys aligned.
                _ => div().id(SharedString::from(format!("sc-{key}-pad"))).size(px(ui::KEY_H)).flex_none(),
            });
        let mut out = div().flex().flex_col().child(row);
        if let Some(c) = self.keys.clash.clone().filter(|c| matches!(&c.target, Target::Entry(o, _) if *o == owner)) {
            out = out.child(self.clash_view(t, &c, cx));
        }
        if let Some((_, note)) = self.keys.note.clone().filter(|(tg, _)| matches!(tg, Target::Entry(o, _) if *o == owner)) {
            out = out.child(div().pb(px(8.0)).flex().justify_end().child(ui::error(note)));
        }
        out
    }

    /// "SUPER + Q is used by Close window": swap, replace or cancel.
    fn clash_view(&self, t: &Shortcuts, c: &Clash, cx: &mut Context<Self>) -> Div {
        let owner = match &c.target {
            Target::Entry(o, _) => Some(o.clone()),
            Target::Form => None,
        };
        let names = c.with.iter().map(|(o, _)| t.label(o, tr())).collect::<Vec<_>>().join(", ");
        let new_caps = match &owner {
            Some(o) => caps(t, o, &c.new),
            None => caps(t, &Owner::Custom(usize::MAX), &c.new),
        };
        let has_old = matches!(&c.target, Target::Entry(_, Some(_)));
        let swap = has_old && c.with.len() == 1 && owner.as_ref().is_some_and(|o| t.can_swap(o, &c.with[0].0));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .pb(px(10.0))
            .child(div().flex().gap(px(3.0)).children(new_caps.iter().map(|k| keycap(k, true))))
            .child(ui::label(i18n::tf("sc_used_by", names)).text_color(style::text()))
            .when(swap, |d| {
                d.child(ui::key("sc-swap", i18n::t("sc_swap"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.settle(true, cx);
                    cx.notify();
                })))
            })
            .child(ui::key("sc-replace", i18n::t("sc_replace"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.settle(false, cx);
                cx.notify();
            })))
            .child(ui::key("sc-cancel", i18n::t("cancel"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.keys.clash = None;
                cx.notify();
            })))
    }

    fn form_view(&self, f: &Form, cx: &mut Context<Self>) -> Div {
        let kinds = ui::segmented().children([("command", "sc_kind_command"), ("osctl", "sc_kind_osctl"), ("ask", "sc_kind_ask")].map(|(kind, label)| {
            ui::segment(SharedString::from(format!("sc-kind-{kind}")), i18n::t(label), f.kind == kind).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(f) = this.keys.form.as_mut() {
                    f.kind = kind;
                }
                this.field = (kind != "osctl").then_some(Field::KeyText);
                cx.notify();
            }))
        }));
        let what: AnyElement = if f.kind == "osctl" {
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.0))
                .children(VERBS.iter().map(|(verb, en, tr_)| {
                    let verb: &'static str = verb;
                    ui::key(SharedString::from(format!("sc-verb-{verb}")), if tr() { *tr_ } else { *en }, f.verb == verb).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(f) = this.keys.form.as_mut() {
                            f.verb = verb;
                        }
                        cx.notify();
                    }))
                }))
                .into_any_element()
        } else {
            text_box("sc-text", self.input(Field::KeyText), self.field == Some(Field::KeyText))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.field = Some(Field::KeyText);
                    cx.notify();
                }))
                .into_any_element()
        };
        let recording = self.keys.rec == Some(Target::Form);
        let keys: AnyElement = if recording {
            recording_box(false).into_any_element()
        } else if f.keys.is_empty() {
            ui::key("sc-form-keys", i18n::t("sc_record"), false)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.start_recording(Target::Form, cx);
                    cx.notify();
                }))
                .into_any_element()
        } else {
            let caps = caps(self.table().expect("table"), &Owner::Custom(usize::MAX), &f.keys);
            combo_key("sc-form-keys".into(), &caps)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.start_recording(Target::Form, cx);
                    cx.notify();
                }))
                .into_any_element()
        };
        let clash = self.keys.clash.clone().filter(|c| c.target == Target::Form);
        let note = self.keys.note.clone().filter(|(tg, _)| *tg == Target::Form).map(|(_, n)| n);
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .py(px(12.0))
            .border_t_1()
            .border_color(style::edge())
            .child(
                div().flex().flex_col().gap(px(6.0)).child(ui::label(i18n::t("sc_name"))).child(text_box("sc-name", self.input(Field::KeyName), self.field == Some(Field::KeyName)).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.field = Some(Field::KeyName);
                        cx.notify();
                    },
                ))),
            )
            .child(div().flex().flex_col().gap(px(6.0)).child(ui::label(i18n::t("sc_does"))).child(div().flex().child(kinds)))
            .child(div().flex().flex_col().gap(px(6.0)).child(ui::label(i18n::t(match f.kind {
                "command" => "sc_command",
                "osctl" => "sc_kind_osctl",
                _ => "sc_prompt",
            }))).child(what))
            .child(div().flex().flex_col().gap(px(6.0)).child(ui::label(i18n::t("sc_keys"))).child(div().flex().child(keys)))
            .when_some(clash.map(|c| self.clash_view(self.table().expect("table"), &c, cx)), |d, v| d.child(v))
            .when_some(note, |d, n| d.child(ui::error(n)))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(if f.ready() {
                        ui::key("sc-form-add", i18n::t("sc_add"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.add_custom(cx);
                            cx.notify();
                        }))
                    } else {
                        ui::key_off("sc-form-add", i18n::t("sc_add"))
                    })
                    .child(ui::key("sc-form-cancel", i18n::t("cancel"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_form();
                        cx.notify();
                    }))),
            )
    }

    pub(crate) fn close_form(&mut self) {
        self.keys.form = None;
        self.field = None;
        if self.keys.rec == Some(Target::Form) {
            self.stop_recording();
        }
        if self.keys.clash.as_ref().is_some_and(|c| c.target == Target::Form) {
            self.keys.clash = None;
        }
    }

    // ----- generic rows (search) ---------------------------------------------------------------

    pub(super) fn shortcuts_ctl(&self, id: &str) -> Ctl {
        let t = match &self.keys.table {
            None => return Ctl::Loading,
            Some(Err(e)) => return Ctl::Off(e.clone()),
            Some(Ok(t)) => t,
        };
        match id {
            "shortcut_list" => Ctl::Open(self.shortcuts_summary()),
            "shortcut_add" => Ctl::Open(i18n::tf("sc_custom_n", t.user.custom.len())),
            "shortcuts_reset" if t.user.binds.is_empty() => Ctl::Off(i18n::t("sc_defaults").to_string()),
            "shortcuts_reset" => Ctl::Action { icon: os_ui::icons::Icon::Restore, label: i18n::t("reset").to_string(), value: i18n::tf("sc_changed_n", t.user.binds.len()), danger: true },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn shortcuts_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        if let ("shortcuts_reset", Val::Press) = (id, v) {
            self.change(i18n::t("sc_all_reset").to_string(), cx, |t| {
                t.reset_all();
                Ok(())
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpui_keys_become_xkb_names() {
        assert_eq!(xkb_key("q"), Ok("Q".into()));
        assert_eq!(xkb_key("enter"), Ok("Return".into()));
        assert_eq!(xkb_key(","), Ok("comma".into()));
        assert_eq!(xkb_key("ş"), Ok("scedilla".into()));
        assert_eq!(xkb_key("f5"), Ok("F5".into()));
        assert_eq!(xkb_key("space"), Ok("Space".into()));
        assert_eq!(xkb_key("pageup"), Ok("Prior".into()));
        assert!(xkb_key("€").is_err());
    }

    #[test]
    fn the_form_is_ready_with_a_name_keys_and_what_it_runs() {
        let mut f = Form { name: "Notes".into(), kind: "command", text: " ".into(), verb: VERBS[0].0, keys: "SUPER + N".into() };
        assert!(!f.ready());
        f.text = "mousepad".into();
        assert_eq!(f.run(), Some(Run::Command("mousepad".into())));
        f.kind = "osctl";
        assert_eq!(f.run(), Some(Run::OsCtl("prompt".into())));
        f.keys.clear();
        assert!(!f.ready());
    }
}
