//! Calendar: the CalDAV accounts the OS keeps in two-way sync (os-calendar), each with the state of its
//! last sync; CONNECT ACCOUNT opens a sheet (iCloud, Fastmail, Nextcloud or ownCloud, any CalDAV server,
//! or Google's read-only secret address); per calendar whether it shows and which one new events go to;
//! and the local changes a sync replaced with the server's version (the local copy is kept).
//!
//! Passwords go to the keyring (or a file only the user can read when no keyring answers) and nowhere
//! else: never into accounts.json, the vdirsyncer config, a log or this view's state after CONNECT.
//! Google's two-way access would need an OAuth client of the user's own and a Python module the OS
//! does not ship, so Google is offered as its "secret address in iCal format": settings.json
//! `calendar_url`, which the shell fetches read-only.
use super::{list_row, text_box, Body, Ctl, Val};
use crate::{i18n, sys, ui, Field, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, SharedString};
use os_calendar::account::{Account, Config, Provider, SecretStore, PROVIDERS};
use os_calendar::status::{AccountStatus, Status};
use os_calendar::vdir::{self, Calendar};
use os_calendar::{secret, sync, Paths};
use os_ui::icons::Icon;
use os_ui::style;
use serde_json::{json, Map};
use std::path::Path;

/// The sheet's text fields.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CalText {
    Url,
    User,
    Password,
    Google,
}

/// What the sheet connects.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    Dav(Provider),
    Google,
}

/// The Connect account sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub pick: Pick,
    /// One per CalText, in that order.
    pub texts: [String; 4],
}

impl Form {
    fn new() -> Self {
        Form { pick: Pick::Dav(Provider::ICloud), texts: Default::default() }
    }

    pub fn text(&self, t: CalText) -> &str {
        &self.texts[t as usize]
    }

    pub fn text_mut(&mut self, t: CalText) -> &mut String {
        &mut self.texts[t as usize]
    }

    /// The fields the sheet shows for its pick, in typing order.
    fn fields(&self) -> Vec<CalText> {
        match self.pick {
            Pick::Google => vec![CalText::Google],
            Pick::Dav(p) if p.fixed_url().is_some() => vec![CalText::User, CalText::Password],
            Pick::Dav(_) => vec![CalText::Url, CalText::User, CalText::Password],
        }
    }
}

/// What the page shows, read off the UI thread.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CalData {
    pub cfg: Config,
    pub cals: Vec<Calendar>,
    pub status: Status,
    /// settings.json `calendar_url` ("" when none).
    pub url: String,
}

#[derive(Default)]
pub struct CalPage {
    pub data: Option<CalData>,
    pub form: Option<Form>,
    /// A connect or remove is running.
    pub busy: bool,
    pub msg: crate::Msg,
}

/// The state a sync left an account in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SyncState {
    Syncing,
    Synced,
    Failed,
    Never,
}

/// An account's sync state and the words for it (`now` in unix seconds).
pub fn account_state(st: Option<&AccountStatus>, running: bool, now: u64) -> (SyncState, String) {
    let st = st.cloned().unwrap_or_default();
    if running && st.last_try.is_none_or(|t| now.saturating_sub(t) < 600) {
        return (SyncState::Syncing, i18n::t("cal_syncing").to_string());
    }
    if let Some(e) = st.error {
        return (SyncState::Failed, e);
    }
    match st.last_ok {
        Some(t) => (SyncState::Synced, i18n::tf("cal_synced", ago(now.saturating_sub(t)))),
        None => (SyncState::Never, i18n::t("cal_not_synced").to_string()),
    }
}

/// "just now", "5 min ago", "3 h ago", "2 d ago" (the part after "Synced").
fn ago(secs: u64) -> String {
    match secs {
        0..=59 => i18n::t("cal_just_now").to_string(),
        60..=3599 => i18n::tf("cal_min_ago", secs / 60),
        3600..=86_399 => i18n::tf("cal_h_ago", secs / 3600),
        _ => i18n::tf("cal_d_ago", secs / 86_400),
    }
}

/// Checks the sheet for a CalDAV account: the server URL to use, or the i18n key of what is missing.
pub fn check_dav(provider: Provider, url: &str, user: &str, password: &str) -> Result<String, &'static str> {
    let url = provider.server_url(url).map_err(|_| "cal_bad_url")?;
    if user.trim().is_empty() {
        return Err("cal_need_user");
    }
    if password.is_empty() {
        return Err("cal_need_password");
    }
    Ok(url)
}

/// A calendar address as the shell fetches it: https, http or webcal, nothing else.
pub fn check_ics_url(url: &str) -> Result<String, &'static str> {
    let u = url.trim();
    let ok = (u.starts_with("https://") || u.starts_with("http://") || u.starts_with("webcal://")) && !u.chars().any(|c| c.is_whitespace() || c.is_control());
    if ok && u.len() > 12 {
        Ok(u.to_string())
    } else {
        Err("cal_bad_ics")
    }
}

/// What a secret address shows: its host and a hint of the rest, never the private part.
fn url_shown(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split('/').next().unwrap_or(rest);
    if rest.len() > host.len() {
        format!("{host}/…")
    } else {
        host.to_string()
    }
}

/// Writes (Some) or removes (None) settings.json `calendar_url`, keeping every other key.
pub fn write_calendar_url(path: &Path, url: Option<&str>) -> Result<(), String> {
    match url {
        Some(u) => {
            let mut m = Map::new();
            m.insert("calendar_url".into(), json!(u));
            sys::merge_json(path, m)
        }
        None => sys::remove_json_key(path, "calendar_url"),
    }
}

/// Drops account `id` from the config: its default and hidden calendars too.
pub fn drop_account(cfg: &mut Config, id: &str) {
    cfg.accounts.retain(|a| a.id != id);
    let prefix = format!("{id}/");
    if cfg.default.as_ref().is_some_and(|d| d.starts_with(&prefix)) {
        cfg.default = None;
    }
    cfg.hidden.retain(|h| !h.starts_with(&prefix));
}

/// Shows or hides calendar `cal`; hiding the default calendar leaves no default.
pub fn set_shown(cfg: &mut Config, cal: &str, shown: bool) {
    cfg.hidden.retain(|h| h != cal);
    if !shown {
        cfg.hidden.push(cal.to_string());
        if cfg.default.as_deref() == Some(cal) {
            cfg.default = None;
        }
    }
}

/// New events go to `cal` (which then shows).
pub fn set_default(cfg: &mut Config, cal: &str) {
    cfg.hidden.retain(|h| h != cal);
    cfg.default = Some(cal.to_string());
}

fn paths() -> Paths {
    Paths::new(&os_calendar::home())
}

fn read() -> CalData {
    let p = paths();
    let url = sys::read_json(&sys::settings_path()).ok().and_then(|v| v["calendar_url"].as_str().map(str::to_string)).unwrap_or_default();
    CalData { cfg: Config::load(&p), cals: vdir::calendars(&p), status: Status::load(&p), url }
}

/// Connects a CalDAV account: the password to the keyring (or the private file), the account to the
/// config, the timer on, a first sync asked for. Returns where the password went.
fn connect(provider: Provider, url: String, user: String, password: String) -> Result<SecretStore, String> {
    let p = paths();
    let mut cfg = Config::load(&p);
    let id = cfg.new_id(provider);
    let store = secret::store(&p, &id, &password)?;
    drop(password);
    cfg.accounts.push(Account { id: id.clone(), provider, url, username: user.trim().to_string(), secret: store });
    if let Err(e) = cfg.save(&p) {
        secret::remove(&p, &id);
        return Err(e);
    }
    sync::enable_timer(true).map_err(|e| format!("{}: {e}", i18n::t("cal_timer_failed")))?;
    sync::request(&p);
    Ok(store)
}

/// Removes an account: its password, its entry and config, its local copies; the timer goes off with
/// the last account.
fn remove(id: String) -> Result<(), String> {
    let p = paths();
    secret::remove(&p, &id);
    let mut cfg = Config::load(&p);
    drop_account(&mut cfg, &id);
    cfg.save(&p)?;
    vdir::remove_account(&p, &id)?;
    if cfg.accounts.is_empty() {
        let _ = sync::enable_timer(false);
    }
    Ok(())
}

impl Settings {
    pub(crate) fn load_calendar(&mut self, cx: &mut Context<Self>) {
        self.read_once("calendar", cx, read, |this, d, _| {
            let changed = this.cal.data.as_ref() != Some(&d);
            this.cal.data = Some(d);
            changed
        });
    }

    /// Changes the config off the UI thread and reads the page again.
    fn cal_config(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Config) + Send + 'static) {
        self.bg(
            cx,
            move || {
                let p = paths();
                let mut cfg = Config::load(&p);
                change(&mut cfg);
                cfg.save(&p)
            },
            |this, r, cx| {
                if let Err(e) = r {
                    this.cal.msg = Some(Err(e));
                }
                this.load_calendar(cx);
            },
        );
    }

    pub(crate) fn close_cal_form(&mut self) {
        self.cal.form = None;
        if matches!(self.field, Some(Field::Cal(_))) {
            self.field = None;
        }
    }

    fn open_cal_form(&mut self) {
        let f = Form::new();
        self.field = f.fields().first().map(|t| Field::Cal(*t));
        self.cal.form = Some(f);
        self.cal.msg = None;
    }

    fn pick_provider(&mut self, pick: Pick) {
        if let Some(f) = self.cal.form.as_mut() {
            f.pick = pick;
            self.field = f.fields().first().map(|t| Field::Cal(*t));
        }
    }

    /// Tab in the sheet: the next field it shows.
    pub(crate) fn cal_tab(&mut self) {
        let Some(f) = self.cal.form.as_ref() else { return };
        let fields = f.fields();
        let at = match self.field {
            Some(Field::Cal(t)) => fields.iter().position(|x| *x == t).map_or(0, |i| (i + 1) % fields.len()),
            _ => 0,
        };
        self.field = fields.get(at).map(|t| Field::Cal(*t));
    }

    /// Enter in a field: the next one, or CONNECT from the last.
    pub(crate) fn cal_submit(&mut self, t: CalText, cx: &mut Context<Self>) {
        let Some(f) = self.cal.form.as_ref() else { return };
        let fields = f.fields();
        match fields.iter().position(|x| *x == t) {
            Some(i) if i + 1 < fields.len() => self.field = Some(Field::Cal(fields[i + 1])),
            _ => self.cal_connect(cx),
        }
    }

    pub(crate) fn cal_connect(&mut self, cx: &mut Context<Self>) {
        if self.cal.busy {
            return;
        }
        let Some(f) = self.cal.form.clone() else { return };
        match f.pick {
            Pick::Google => {
                let url = match check_ics_url(f.text(CalText::Google)) {
                    Ok(u) => u,
                    Err(k) => return self.cal.msg = Some(Err(i18n::t(k).to_string())),
                };
                self.close_cal_form();
                self.cal.busy = true;
                self.bg(cx, move || write_calendar_url(&sys::settings_path(), Some(&url)), |this, r, cx| {
                    this.cal.busy = false;
                    this.cal.msg = Some(r.map(|_| i18n::t("cal_google_added").to_string()));
                    this.load_calendar(cx);
                });
            }
            Pick::Dav(provider) => {
                let url = match check_dav(provider, f.text(CalText::Url), f.text(CalText::User), f.text(CalText::Password)) {
                    Ok(u) => u,
                    Err(k) => return self.cal.msg = Some(Err(i18n::t(k).to_string())),
                };
                let user = f.text(CalText::User).to_string();
                // The password leaves the view state now; it only lives in the store call.
                let password = f.text(CalText::Password).to_string();
                self.close_cal_form();
                self.cal.busy = true;
                self.cal.msg = Some(Ok(i18n::t("cal_connecting").to_string()));
                self.bg(cx, move || connect(provider, url, user, password), |this, r, cx| {
                    this.cal.busy = false;
                    this.cal.msg = Some(r.map(|store| i18n::t(if store == SecretStore::File { "cal_connected_file" } else { "cal_connected" }).to_string()));
                    this.load_calendar(cx);
                });
            }
        }
    }

    pub(super) fn calendar_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        let Some(d) = self.cal.data.clone() else { return b.push(super::loading()) };
        b.push(self.cal_accounts(&d, cx));
        if !d.cals.is_empty() {
            b.push(self.cal_calendars(&d, cx));
        }
        if !d.url.is_empty() {
            b.push(self.cal_url_module(&d.url, cx));
        }
        if !d.status.conflicts.is_empty() {
            b.push(cal_conflicts(&d.status));
        }
    }

    fn cal_accounts(&mut self, d: &CalData, cx: &mut Context<Self>) -> AnyElement {
        let open = self.cal.form.is_some();
        let add = ui::icon_key("cal-add", if open { Icon::Close } else { Icon::Plus }, i18n::t(if open { "cancel" } else { "cal_connect" }))
            .when(open, |k| k.border_color(style::edge_lit()))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if open {
                    this.close_cal_form();
                } else {
                    this.open_cal_form();
                }
                cx.notify();
            }));
        let mut m = ui::module().child(ui::head(i18n::t("l_calendar_accounts")).child(add)).child(ui::note(i18n::t("cal_note")));
        if open {
            m = m.child(self.cal_form(cx));
        }
        if let Some(msg) = ui::message(&self.cal.msg) {
            m = m.child(msg);
        }
        if d.cfg.accounts.is_empty() {
            return m.when(!open, |m| m.child(ui::status(i18n::t("cal_none")))).into_any_element();
        }
        let now = os_calendar::now_secs();
        for a in &d.cfg.accounts {
            let (state, text) = account_state(d.status.accounts.get(&a.id), d.status.running, now);
            let id = a.id.clone();
            let line = match state {
                SyncState::Failed => ui::error(&text),
                _ => ui::label(&text).text_color(style::faint()),
            };
            let left = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(style::text()).child(a.provider.name()))
                .child(ui::mono(a.username.clone()).text_color(style::muted()).truncate())
                .child(line);
            let sync_now = ui::icon_key(SharedString::from(format!("cal-sync-{id}")), Icon::Refresh, i18n::t("cal_sync_now")).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.bg(cx, || sync::request(&paths()), |this, _, cx| {
                    this.cal.msg = Some(Ok(i18n::t("cal_sync_asked").to_string()));
                    this.load_calendar(cx);
                });
                cx.notify();
            }));
            let rm = {
                let id = id.clone();
                self.armed_key(format!("cal-rm-{id}"), i18n::t("remove"), cx, move |this, cx| {
                    let id = id.clone();
                    this.cal.busy = true;
                    this.bg(cx, move || remove(id), |this, r, cx| {
                        this.cal.busy = false;
                        this.cal.msg = Some(r.map(|_| i18n::t("cal_removed").to_string()));
                        this.load_calendar(cx);
                    });
                })
            };
            // The dot is the sync's real state: lit once the last sync went through.
            m = m.child(list_row().child(ui::dot(state == SyncState::Synced)).child(left).child(sync_now).child(rm));
        }
        m.into_any_element()
    }

    fn cal_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(f) = self.cal.form.as_ref() else { return div().into_any_element() };
        let choices: Vec<(Pick, &str)> = PROVIDERS
            .iter()
            .map(|p| (Pick::Dav(*p), if *p == Provider::CalDav { i18n::t("cal_other") } else { p.name() }))
            .chain(std::iter::once((Pick::Google, "Google")))
            .collect();
        let seg = ui::segmented().children(choices.into_iter().enumerate().map(|(i, (pick, label))| {
            let on = f.pick == pick;
            ui::segment(SharedString::from(format!("cal-pick-{i}")), label, on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.pick_provider(pick);
                cx.notify();
            }))
        }));
        let hint = match f.pick {
            Pick::Dav(Provider::ICloud) => "cal_hint_icloud",
            Pick::Dav(Provider::Fastmail) => "cal_hint_fastmail",
            Pick::Dav(Provider::Nextcloud) => "cal_hint_nextcloud",
            Pick::Dav(Provider::CalDav) => "cal_hint_caldav",
            Pick::Google => "cal_hint_google",
        };
        let field = |t: CalText, label: &'static str| {
            let f = Field::Cal(t);
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(ui::label(i18n::t(label)))
                .child(text_box(SharedString::from(format!("cal-field-{t:?}")), self.input(f), self.field == Some(f)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.field = Some(f);
                    cx.notify();
                })))
        };
        let labels = |t: CalText| match t {
            CalText::Url => if f.pick == Pick::Dav(Provider::Nextcloud) { "cal_server" } else { "cal_url" },
            CalText::User => "cal_user",
            CalText::Password => if matches!(f.pick, Pick::Dav(Provider::ICloud | Provider::Fastmail)) { "cal_app_password" } else { "password" },
            CalText::Google => "cal_google_url",
        };
        let busy = self.cal.busy;
        // The sheet sits under a hairline in the module, not in a box of its own.
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .pt(px(12.0))
            .border_t_1()
            .border_color(style::edge())
            .child(div().flex().child(seg))
            .child(ui::note(i18n::t(hint)))
            .children(f.fields().into_iter().map(|t| field(t, labels(t))))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(if busy {
                        ui::key_off("cal-connect", i18n::t("cal_connecting"))
                    } else {
                        ui::key("cal-connect", i18n::t("connect"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cal_connect(cx);
                            cx.notify();
                        }))
                    })
                    .child(ui::key("cal-cancel", i18n::t("cancel"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_cal_form();
                        cx.notify();
                    }))),
            )
            .into_any_element()
    }

    fn cal_calendars(&mut self, d: &CalData, cx: &mut Context<Self>) -> AnyElement {
        let default = d.cfg.default.clone().or_else(|| d.cals.iter().find(|c| !d.cfg.hidden.contains(&c.id)).map(|c| c.id.clone()));
        let mut m = ui::module().child(ui::head(i18n::t("l_calendar_list"))).child(ui::note(i18n::t("cal_list_note")));
        for (i, c) in d.cals.iter().enumerate() {
            let shown = !d.cfg.hidden.contains(&c.id);
            let is_default = default.as_deref() == Some(c.id.as_str());
            let account = d.cfg.account(&c.account).map(|a| a.label()).unwrap_or_else(|| c.account.clone());
            let left = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(if shown { style::text() } else { style::muted() }).truncate().child(c.name.clone()))
                .child(ui::label(account).text_color(style::faint()).truncate());
            let def = {
                let id = c.id.clone();
                ui::icon_key(SharedString::from(format!("cal-def-{i}")), Icon::Check, i18n::t(if is_default { "cal_is_default" } else { "cal_make_default" }))
                    .when(is_default, |k| k.border_color(style::edge_lit()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !is_default {
                            let id = id.clone();
                            this.cal_config(cx, move |cfg| set_default(cfg, &id));
                        }
                        cx.notify();
                    }))
            };
            let switch = {
                let id = c.id.clone();
                ui::switch(SharedString::from(format!("cal-show-{i}")), shown).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let id = id.clone();
                    this.cal_config(cx, move |cfg| set_shown(cfg, &id, !shown));
                    cx.notify();
                }))
            };
            m = m.child(
                list_row()
                    .child(left)
                    .when(is_default, |r| r.child(ui::label(i18n::t("cal_default_tag")).text_color(style::muted())))
                    .child(def)
                    .child(switch),
            );
        }
        m.into_any_element()
    }

    fn cal_url_module(&mut self, url: &str, cx: &mut Context<Self>) -> AnyElement {
        let rm = self.armed_key("cal-url-rm".into(), i18n::t("remove"), cx, |this, cx| {
            this.bg(cx, || write_calendar_url(&sys::settings_path(), None), |this, r, cx| {
                this.cal.msg = Some(r.map(|_| i18n::t("cal_url_removed").to_string()));
                this.load_calendar(cx);
            });
        });
        ui::module()
            .child(ui::head(i18n::t("cal_url_head")))
            .child(ui::note(i18n::t("cal_url_note")))
            .child(list_row().child(ui::mono(url_shown(url)).flex_1().min_w_0().truncate()).child(ui::label(i18n::t("cal_read_only")).text_color(style::faint())).child(rm))
            .into_any_element()
    }

    pub(super) fn calendar_ctl(&self, id: &str) -> Ctl {
        let Some(d) = self.cal.data.as_ref() else { return Ctl::Loading };
        match id {
            "calendar_accounts" => Ctl::Open(i18n::tf("n_items", d.cfg.accounts.len())),
            "calendar_list" => Ctl::Open(i18n::tf("n_items", d.cals.len())),
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn calendar_set(&mut self, _id: &'static str, _v: Val, _cx: &mut Context<Self>) {}

    /// The grid key's line: the accounts, or that none is connected.
    pub(crate) fn calendar_summary(&self) -> String {
        match self.cal.data.as_ref() {
            Some(d) if d.cfg.accounts.is_empty() && d.url.is_empty() => i18n::t("cal_none_short").to_string(),
            Some(d) if d.cfg.accounts.is_empty() => i18n::t("cal_read_only").to_string(),
            Some(d) => d.cfg.accounts.iter().map(|a| a.provider.name()).collect::<Vec<_>>().join(", "),
            None => String::new(),
        }
    }
}

/// The local changes a sync replaced with the server's version, newest first; their copies stay.
fn cal_conflicts(st: &Status) -> AnyElement {
    let mut m = ui::module().child(ui::head(i18n::t("cal_conflicts"))).child(ui::note(i18n::t("cal_conflicts_note")));
    for c in st.conflicts.iter().rev().take(8) {
        let title = if c.title.is_empty() { c.uid.clone() } else { c.title.clone() };
        let kept = c.kept.replace(&os_calendar::home().to_string_lossy().to_string(), "~");
        m = m.child(
            list_row().child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(style::text()).truncate().child(title))
                    .child(ui::mono(kept).text_color(style::muted()).truncate()),
            ),
        );
    }
    m.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_calendar::status::AccountStatus;

    #[test]
    fn every_string_is_translated() {
        for k in [
            "sec_calendar", "l_calendar_accounts", "l_calendar_list", "cal_note", "cal_none", "cal_none_short", "cal_connect", "cal_connecting", "cal_connected", "cal_connected_file",
            "cal_timer_failed", "cal_removed", "cal_sync_now", "cal_sync_asked", "cal_syncing", "cal_synced", "cal_not_synced", "cal_just_now", "cal_min_ago", "cal_h_ago", "cal_d_ago",
            "cal_other", "cal_hint_icloud", "cal_hint_fastmail", "cal_hint_nextcloud", "cal_hint_caldav", "cal_hint_google", "cal_server", "cal_url", "cal_user", "cal_app_password",
            "cal_google_url", "cal_google_added", "cal_bad_url", "cal_need_user", "cal_need_password", "cal_bad_ics", "cal_list_note", "cal_is_default", "cal_make_default",
            "cal_default_tag", "cal_url_head", "cal_url_note", "cal_url_removed", "cal_read_only", "cal_conflicts", "cal_conflicts_note",
        ] {
            assert!(i18n::has(k), "{k}");
        }
    }

    #[test]
    fn states_of_an_account() {
        let now = 10_000;
        let ok = AccountStatus { last_try: Some(now - 300), last_ok: Some(now - 300), error: None, discovered: None };
        assert_eq!(account_state(Some(&ok), false, now).0, SyncState::Synced);
        assert!(account_state(Some(&ok), false, now).1.contains('5'), "five minutes ago");
        let bad = AccountStatus { error: Some("The server refused the username or password.".into()), ..ok.clone() };
        assert_eq!(account_state(Some(&bad), false, now), (SyncState::Failed, "The server refused the username or password.".into()));
        assert_eq!(account_state(None, false, now).0, SyncState::Never);
        assert_eq!(account_state(None, true, now).0, SyncState::Syncing);
        // A run that died long ago does not keep the account syncing.
        let stale = AccountStatus { last_try: Some(now - 5000), ..ok };
        assert_eq!(account_state(Some(&stale), true, now).0, SyncState::Synced);
    }

    #[test]
    fn the_sheet_checks_what_it_needs() {
        assert_eq!(check_dav(Provider::ICloud, "", "me@icloud.com", "abcd-efgh").unwrap(), "https://caldav.icloud.com/");
        assert_eq!(check_dav(Provider::Nextcloud, "cloud.example.org", "me", "pw").unwrap(), "https://cloud.example.org/remote.php/dav/");
        assert_eq!(check_dav(Provider::CalDav, "", "me", "pw"), Err("cal_bad_url"));
        assert_eq!(check_dav(Provider::Fastmail, "", " ", "pw"), Err("cal_need_user"));
        assert_eq!(check_dav(Provider::Fastmail, "", "me", ""), Err("cal_need_password"));
        assert!(check_ics_url("webcal://calendar.google.com/calendar/ical/x/private-y/basic.ics").is_ok());
        assert_eq!(check_ics_url("file:///etc/passwd"), Err("cal_bad_ics"));
        assert_eq!(check_ics_url("https://a b"), Err("cal_bad_ics"));
        assert_eq!(url_shown("https://calendar.google.com/calendar/ical/me/private-abc/basic.ics"), "calendar.google.com/…");
        let mut f = Form::new();
        assert_eq!(f.fields(), vec![CalText::User, CalText::Password]);
        f.pick = Pick::Dav(Provider::CalDav);
        assert_eq!(f.fields(), vec![CalText::Url, CalText::User, CalText::Password]);
        f.pick = Pick::Google;
        assert_eq!(f.fields(), vec![CalText::Google]);
    }

    #[test]
    fn config_changes() {
        let acct = |id: &str| Account { id: id.into(), provider: Provider::ICloud, url: "https://caldav.icloud.com/".into(), username: "u".into(), secret: SecretStore::Keyring };
        let mut cfg = Config { accounts: vec![acct("icloud"), acct("icloud-2")], default: Some("icloud/home".into()), hidden: vec!["icloud/bdays".into(), "icloud-2/x".into()] };
        set_shown(&mut cfg, "icloud/home", false);
        assert_eq!((cfg.default.clone(), cfg.hidden.contains(&"icloud/home".to_string())), (None, true), "hiding the default leaves none");
        set_default(&mut cfg, "icloud/home");
        assert_eq!(cfg.default.as_deref(), Some("icloud/home"));
        assert!(!cfg.hidden.contains(&"icloud/home".to_string()), "the default shows");
        drop_account(&mut cfg, "icloud");
        assert_eq!(cfg.accounts.len(), 1);
        assert_eq!(cfg.default, None);
        assert_eq!(cfg.hidden, vec!["icloud-2/x".to_string()]);
    }

    #[test]
    fn the_calendar_url_keeps_other_settings() {
        let dir = std::env::temp_dir().join(format!("os-settings-calurl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, r#"{"lang": "tr", "attic_days": 9}"#).unwrap();
        write_calendar_url(&path, Some("https://example.org/a.ics")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!((v["lang"].as_str(), v["attic_days"].as_u64(), v["calendar_url"].as_str()), (Some("tr"), Some(9), Some("https://example.org/a.ics")));
        write_calendar_url(&path, None).unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(v.get("calendar_url").is_none() && v["lang"] == "tr");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
