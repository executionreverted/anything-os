//! The account: who is signed in, and its password, which unlocks the lock screen (a PIN is fine).
//! Set password / Change opens a sheet over Settings: the current password (only when there is one),
//! the new one and the new one again, masked unless shown. Save hands them to the helper os-passwd on
//! its stdin (account.rs, pwcode.rs); the fields are wiped when the sheet closes. Without a password
//! the lock still blanks the screen but opens with Enter.
use super::{text_box, Body, Ctl, Val};
use crate::pwcode::Outcome;
use crate::{account, i18n, ui, Field, Load, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, SharedString};
use os_ui::icons::Icon;
use os_ui::kit;
use os_ui::motion::{Presence, Preset};
use os_ui::style;

/// The sheet's fields, in typing order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PwText {
    Current = 0,
    New = 1,
    Confirm = 2,
}

/// The password sheet.
pub struct PwSheet {
    pub open: bool,
    /// Change (the account has a password: ask for it first) rather than Set.
    pub change: bool,
    pub texts: [String; 3],
    /// The passwords show as typed instead of bullets.
    pub show: bool,
    pub busy: bool,
    /// Save was pressed: the checks show from then on.
    pub tried: bool,
    /// What the helper said, when it refused.
    pub outcome: Option<Outcome>,
    pub presence: Presence,
    /// Open the sheet once the account is read (`os-settings password`).
    pub on_load: bool,
}

impl Default for PwSheet {
    fn default() -> Self {
        PwSheet { open: false, change: false, texts: Default::default(), show: false, busy: false, tried: false, outcome: None, presence: Presence::new(Preset::Pop), on_load: false }
    }
}

impl PwSheet {
    /// The fields it shows: the current password only for a change.
    pub fn fields(&self) -> &'static [PwText] {
        if self.change {
            &[PwText::Current, PwText::New, PwText::Confirm]
        } else {
            &[PwText::New, PwText::Confirm]
        }
    }

    pub fn text(&self, t: PwText) -> &str {
        &self.texts[t as usize]
    }

    /// The first problem the form can see by itself (None: Save may run), and the field it belongs to.
    pub fn problem(&self) -> Option<(PwText, &'static str)> {
        if self.change && self.text(PwText::Current).is_empty() {
            return Some((PwText::Current, "pw_need_current"));
        }
        let (new, confirm) = (self.text(PwText::New), self.text(PwText::Confirm));
        match crate::pwcode::precheck(new, confirm) {
            Ok(()) => None,
            Err(Outcome::BadInput) if new.is_empty() => Some((PwText::New, "pw_need_new")),
            Err(Outcome::BadInput) => Some((PwText::New, "pw_bad_input")),
            Err(_) if confirm.is_empty() => Some((PwText::Confirm, "pw_need_confirm")),
            Err(_) => Some((PwText::Confirm, "pw_mismatch")),
        }
    }

    /// Where Enter in field `t` goes: the next field still empty, or None to save.
    pub fn enter_from(&self, t: PwText) -> Option<PwText> {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == t)?;
        fields[at + 1..].iter().copied().find(|f| self.text(*f).is_empty())
    }

    /// The field after `t` (Tab), wrapping.
    pub fn next(&self, t: PwText) -> PwText {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == t).unwrap_or(0);
        fields[(at + 1) % fields.len()]
    }

    /// Zeroes and clears every field.
    pub fn wipe(&mut self) {
        for t in self.texts.iter_mut() {
            crate::pwcode::wipe_string(t);
        }
    }
}

/// The words for what the helper said (an error, under the field it is about), or None for success.
pub fn outcome_text(o: Outcome) -> Option<(Option<PwText>, &'static str)> {
    match o {
        Outcome::Done => None,
        Outcome::WrongCurrent => Some((Some(PwText::Current), "pw_wrong_current")),
        Outcome::Mismatch => Some((Some(PwText::Confirm), "pw_mismatch")),
        Outcome::BadInput => Some((Some(PwText::New), "pw_bad_input")),
        Outcome::NoPermission => Some((None, "pw_no_permission")),
        Outcome::Failed => Some((None, "pw_failed")),
    }
}

/// The sheet's width: room for the fields, never wider than the window allows.
const SHEET_W: f32 = 420.0;

impl Settings {
    pub(crate) fn load_user(&mut self, cx: &mut Context<Self>) {
        self.read_once("user", cx, account::user, |this, r, cx| match r {
            Ok(u) => {
                let change = u.has_password;
                let changed = this.user.replace(u);
                if std::mem::take(&mut this.pw.on_load) {
                    this.open_pw(change, cx);
                    return true;
                }
                changed
            }
            Err(e) => {
                this.pw.on_load = false;
                this.user = Load::Failed(e.text());
                true
            }
        });
    }

    pub(super) fn user_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, None, &["user_name", "password"], cx);
    }

    pub(super) fn user_ctl(&self, id: &str) -> Ctl {
        let u = match &self.user {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(u) => u,
        };
        match id {
            "user_name" => {
                let role = i18n::t(if u.admin { "administrator" } else { "standard_user" });
                Ctl::Info(if u.full_name.is_empty() { format!("{} ({role})", u.login) } else { format!("{} ({}, {role})", u.full_name, u.login) })
            }
            "password" if u.has_password => Ctl::Action { icon: Icon::Rename, label: i18n::t("change").to_string(), value: i18n::t("pw_is_set").to_string(), danger: false },
            "password" => Ctl::Action { icon: Icon::Lock, label: i18n::t("set_password").to_string(), value: i18n::t("no_password").to_string(), danger: false },
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn user_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        if let ("password", Val::Press) = (id, v) {
            let Some(u) = self.user.ready() else { return };
            let change = u.has_password;
            self.open_pw(change, cx);
        }
    }

    /// Opens the password sheet on its first field.
    pub(crate) fn open_pw(&mut self, change: bool, cx: &mut Context<Self>) {
        let p = &mut self.pw;
        p.wipe();
        p.open = true;
        p.change = change;
        p.busy = false;
        p.tried = false;
        p.outcome = None;
        self.set_pw_shown(false, cx);
        self.field = Some(Field::Pw(self.pw.fields()[0]));
        self.row_msg = None;
    }

    /// Closes the sheet; the fields are wiped (the inputs follow on the next draw).
    pub(crate) fn close_pw(&mut self) {
        if self.pw.busy {
            return;
        }
        self.pw.open = false;
        self.pw.wipe();
        if matches!(self.field, Some(Field::Pw(_))) {
            self.field = None;
        }
    }

    pub(crate) fn set_pw_shown(&mut self, show: bool, cx: &mut Context<Self>) {
        self.pw.show = show;
        for t in [PwText::Current, PwText::New, PwText::Confirm] {
            self.input(Field::Pw(t)).update(cx, |i, cx| i.set_masked(!show, cx));
        }
    }

    /// Enter in a field: on to the next empty one, else Save.
    pub(crate) fn pw_enter(&mut self, t: PwText, cx: &mut Context<Self>) {
        match self.pw.enter_from(t) {
            Some(next) => self.field = Some(Field::Pw(next)),
            None => self.save_pw(cx),
        }
    }

    /// Checks the form, then runs the helper off the UI thread.
    pub(crate) fn save_pw(&mut self, cx: &mut Context<Self>) {
        if self.pw.busy {
            return;
        }
        self.pw.tried = true;
        self.pw.outcome = None;
        if let Some((t, _)) = self.pw.problem() {
            self.field = Some(Field::Pw(t));
            return;
        }
        self.pw.busy = true;
        let current = if self.pw.change { self.pw.text(PwText::Current).to_string() } else { String::new() };
        let new = self.pw.text(PwText::New).to_string();
        let confirm = self.pw.text(PwText::Confirm).to_string();
        let change = self.pw.change;
        self.bg(
            cx,
            move || {
                let (mut current, mut new, mut confirm) = (current, new, confirm);
                let o = account::set_password(&current, &new, &confirm);
                for s in [&mut current, &mut new, &mut confirm] {
                    crate::pwcode::wipe_string(s);
                }
                o
            },
            move |this, o, cx| {
                this.pw.busy = false;
                if o == Outcome::Done {
                    this.close_pw();
                    this.row_msg = Some(("password", Ok(i18n::t(if change { "pw_changed" } else { "pw_set" }).to_string())));
                    this.load_user(cx);
                    return;
                }
                this.pw.outcome = Some(o);
                if let Some((Some(t), _)) = outcome_text(o) {
                    // A wrong current password is typed again from scratch.
                    if t == PwText::Current {
                        crate::pwcode::wipe_string(&mut this.pw.texts[0]);
                    }
                    this.field = Some(Field::Pw(t));
                }
            },
        );
    }

    /// The error shown under field `t`, if any: the form's own check once Save was pressed (a mismatch
    /// as soon as the confirmation is as long as the new one), else what the helper said.
    fn pw_error(&self, t: PwText) -> Option<&'static str> {
        let p = &self.pw;
        if let Some(o) = p.outcome {
            return outcome_text(o).and_then(|(f, k)| (f == Some(t)).then_some(k));
        }
        let (new, confirm) = (p.text(PwText::New), p.text(PwText::Confirm));
        if t == PwText::Confirm && !confirm.is_empty() && confirm.chars().count() >= new.chars().count() && confirm != new {
            return Some("pw_mismatch");
        }
        p.problem().filter(|(f, _)| p.tried && *f == t).map(|(_, k)| k)
    }

    /// The sheet over the window (None when it is gone). `p` is its presence this frame.
    pub(crate) fn pw_sheet(&mut self, p: f32, cx: &mut Context<Self>) -> AnyElement {
        let (scrim, body) = kit::sheet("pw-sheet", SHEET_W.min(self.viewport.0 - 32.0), p);
        let change = self.pw.change;
        let title = i18n::t(if change { "pw_change_title" } else { "pw_set_title" });
        let head = kit::sheet_head(title, i18n::t("cancel"), cx.listener(|this, _: &ClickEvent, _, cx| {
            this.close_pw();
            cx.notify();
        }));
        let field = |this: &Self, t: PwText, cx: &mut Context<Self>| {
            let label = match t {
                PwText::Current => "pw_current",
                PwText::New => "pw_new",
                PwText::Confirm => "pw_confirm",
            };
            let focused = this.field == Some(Field::Pw(t));
            let err = this.pw_error(t);
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(ui::label(i18n::t(label)))
                .child(text_box(SharedString::from(format!("pw-{}", t as usize)), this.input(Field::Pw(t)), focused).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.field = Some(Field::Pw(t));
                    cx.notify();
                })))
                .children(err.map(|k| ui::error(i18n::t(k))))
        };
        let fields: Vec<AnyElement> = self.pw.fields().iter().map(|t| field(self, *t, cx).into_any_element()).collect();
        let general = self.pw.outcome.and_then(outcome_text).filter(|(f, _)| f.is_none()).map(|(_, k)| k);
        let show = self.pw.show;
        let busy = self.pw.busy;
        let content = div()
            .p(px(kit::m::SECTION_PAD + 4.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(ui::note(i18n::t("pw_note")))
            .children(fields)
            .children(general.map(|k| ui::error(i18n::t(k))));
        let foot = div()
            .h(px(56.0))
            .px(px(kit::m::SECTION_PAD + 4.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .border_t_1()
            .border_color(style::edge())
            .child(ui::icon_key("pw-show", if show { Icon::EyeOff } else { Icon::Eye }, i18n::t(if show { "pw_hide" } else { "pw_show" })).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_pw_shown(!show, cx);
                cx.notify();
            })))
            .child(kit::spacer())
            .child(ui::text_key("pw-cancel", Icon::Close, i18n::t("cancel")).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_pw();
                cx.notify();
            })))
            .child(if busy {
                ui::key_off("pw-save", i18n::t("pw_saving"))
            } else {
                ui::text_key("pw-save", Icon::Check, i18n::t("save")).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.save_pw(cx);
                    cx.notify();
                }))
            });
        scrim
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_pw();
                cx.notify();
            }))
            .child(body.child(head).child(content).child(foot))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(change: bool, texts: [&str; 3]) -> PwSheet {
        PwSheet { change, texts: texts.map(String::from), ..Default::default() }
    }

    #[test]
    fn set_asks_twice_change_asks_three_times() {
        assert_eq!(sheet(false, ["", "", ""]).fields(), &[PwText::New, PwText::Confirm]);
        assert_eq!(sheet(true, ["", "", ""]).fields(), &[PwText::Current, PwText::New, PwText::Confirm]);
    }

    #[test]
    fn the_form_says_what_is_missing() {
        assert_eq!(sheet(false, ["", "", ""]).problem(), Some((PwText::New, "pw_need_new")));
        assert_eq!(sheet(false, ["", "1234", ""]).problem(), Some((PwText::Confirm, "pw_need_confirm")));
        assert_eq!(sheet(false, ["", "1234", "1243"]).problem(), Some((PwText::Confirm, "pw_mismatch")));
        assert_eq!(sheet(false, ["", "1234", "1234"]).problem(), None);
        // A change needs the current one; a set ignores it.
        assert_eq!(sheet(true, ["", "1234", "1234"]).problem(), Some((PwText::Current, "pw_need_current")));
        assert_eq!(sheet(true, ["old", "1234", "1234"]).problem(), None);
        assert_eq!(sheet(false, ["", "12\t34", "12\t34"]).problem(), Some((PwText::New, "pw_bad_input")));
    }

    #[test]
    fn enter_moves_on_then_saves() {
        let s = sheet(true, ["old", "", ""]);
        assert_eq!(s.enter_from(PwText::Current), Some(PwText::New));
        let s = sheet(true, ["old", "1234", ""]);
        assert_eq!(s.enter_from(PwText::New), Some(PwText::Confirm));
        assert_eq!(s.enter_from(PwText::Confirm), None);
        let s = sheet(false, ["", "1234", "1234"]);
        assert_eq!(s.enter_from(PwText::New), None);
        assert_eq!(s.next(PwText::Confirm), PwText::New);
        assert_eq!(sheet(true, ["", "", ""]).next(PwText::Confirm), PwText::Current);
    }

    #[test]
    fn helper_outcomes_land_under_their_field() {
        assert_eq!(outcome_text(Outcome::Done), None);
        assert_eq!(outcome_text(Outcome::WrongCurrent), Some((Some(PwText::Current), "pw_wrong_current")));
        assert_eq!(outcome_text(Outcome::NoPermission), Some((None, "pw_no_permission")));
        assert_eq!(outcome_text(Outcome::Failed), Some((None, "pw_failed")));
    }

    #[test]
    fn wiping_clears_every_field() {
        let mut s = sheet(true, ["old", "new", "new"]);
        s.wipe();
        assert!(s.texts.iter().all(String::is_empty));
    }
}
