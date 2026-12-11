//! Updates. The OS itself (os-update): signed releases from GitHub, CHECK, INSTALL (now, or at the
//! next start), channel, daily check, ROLL BACK, what a release changes and the history. System
//! packages: `checkupdates` counts what is pending (against a private copy of the package databases);
//! Update opens a terminal in front of Settings running `os-update system apply` (Arch news first, a
//! confirmation, keyring first, full upgrades only). It stays a terminal on purpose: pacman's prompts
//! (replacing packages, importing keys, conflicts) and its output are pacman's own, and the user reads
//! the news and answers there. Nothing updates silently.
use super::{list_row, opts, Body, Ctl, Val};
use crate::{account, i18n, osupdate, sys, ui, Load, Settings};
use gpui::{div, prelude::*, px, Context};
use os_ui::style;
use serde_json::Value;

/// "4.12.2026 09:00".
fn day_time(at: u64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_opt(at as i64, 0).single().map(|t| t.format("%-d.%m.%Y %H:%M").to_string()).unwrap_or_default()
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

impl Settings {
    pub(crate) fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.updates = Some(Load::Loading);
        self.bg(cx, account::pending_updates, |this, r, _| this.updates = Some(r.into()));
    }

    /// Opening the section: the OS status every time (a local read), packages once.
    pub(crate) fn enter_updates(&mut self, cx: &mut Context<Self>) {
        self.load_os_update(cx);
        if self.updates.is_none() {
            self.check_updates(cx);
        }
    }

    fn load_os_update(&mut self, cx: &mut Context<Self>) {
        if self.osup.is_none() {
            self.osup = Some(Load::Loading);
        }
        self.bg(cx, osupdate::status, |this, r, _| {
            this.osup = Some(match r {
                Ok(v) => Load::Ready(v),
                Err(e) => Load::Failed(e),
            })
        });
    }

    /// Runs an os-update verb in the background with the row showing work, then reloads the status.
    fn os_work(&mut self, id: &'static str, cx: &mut Context<Self>, work: impl FnOnce() -> Result<String, String> + Send + 'static) {
        self.osup_busy = Some(id);
        self.bg(cx, work, move |this, r, cx| {
            this.osup_busy = None;
            this.row_msg = match r {
                Ok(m) if m.is_empty() => None,
                Ok(m) => Some((id, Ok(m))),
                Err(e) => Some((id, Err(e))),
            };
            this.load_os_update(cx);
        });
    }

    fn os_status(&self) -> Option<&Value> {
        self.osup.as_ref().and_then(Load::ready)
    }

    pub(super) fn updates_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.rows(b, Some(i18n::t("upd_os")), &["upd_version", "upd_check", "upd_install", "upd_when", "upd_channel", "upd_auto", "upd_rollback"], cx);
        self.offer_module(b);
        self.history_module(b);
        self.rows(b, Some(i18n::t("upd_packages")), &["updates_check", "updates_run"], cx);
    }

    /// What the offered release changes: its notes and what installing it restarts.
    fn offer_module(&self, b: &mut Body) {
        let Some(o) = self.os_status().map(|v| &v["offer"]).filter(|o| o.is_object()) else { return };
        let c = &o["changes"];
        let names = |k: &str| c[k].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        let mut effects: Vec<String> = Vec::new();
        for (k, key) in [("shell", "upd_fx_shell"), ("backdrop", "upd_fx_backdrop"), ("hypr", "upd_fx_hypr")] {
            if c[k].as_bool() == Some(true) {
                effects.push(i18n::t(key).to_string());
            }
        }
        if !names("next_launch").is_empty() {
            effects.push(i18n::tf("upd_fx_apps", names("next_launch")));
        }
        if !names("next_session").is_empty() {
            effects.push(i18n::tf("upd_fx_session", names("next_session")));
        }
        let notes = s(&o["changelog"]);
        b.push(
            ui::module()
                .child(ui::head(&i18n::tf("upd_whats_new", s(&o["version"]))))
                .when(!notes.is_empty(), |d| d.child(ui::note(notes)))
                .children(effects.into_iter().map(|e| list_row().child(ui::label(e).text_color(style::muted())))),
        );
    }

    /// Applied, confirmed, rolled back: newest first.
    fn history_module(&self, b: &mut Body) {
        let Some(log) = self.os_status().and_then(|v| v["history"].as_array()).filter(|l| !l.is_empty()) else { return };
        b.push(ui::module().child(ui::head(i18n::t("upd_history"))).child(div().flex().flex_col().children(log.iter().map(|e| {
            let kind = match e["kind"].as_str().unwrap_or("") {
                "applied" => i18n::t("upd_k_applied"),
                "rolled_back" => i18n::t("upd_k_rolled_back"),
                "healthy" => i18n::t("upd_k_healthy"),
                "staged" => i18n::t("upd_k_staged"),
                _ => i18n::t("upd_k_failed"),
            };
            // Red only where something had to be undone (needs-you).
            let failed = matches!(e["kind"].as_str(), Some("rolled_back" | "failed"));
            let detail = s(&e["detail"]);
            list_row()
                .child(ui::mono(s(&e["version"])).w(px(96.0)).text_color(style::text()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(ui::label(kind).text_color(if failed { style::red() } else { style::muted() }))
                        .when(!detail.is_empty(), |d| d.child(div().font_family(style::sans()).text_size(px(12.0)).text_color(style::faint()).truncate().child(detail))),
                )
                .child(ui::label(day_time(e["at"].as_u64().unwrap_or(0))).text_color(style::faint()))
        }))));
    }

    pub(super) fn updates_ctl(&self, id: &str) -> Ctl {
        if id.starts_with("upd_") {
            return self.os_ctl(id);
        }
        match id {
            "updates_check" => {
                let value = match &self.updates {
                    None => String::new(),
                    Some(Load::Loading) => return Ctl::Loading,
                    Some(Load::Failed(e)) => e.clone(),
                    Some(Load::Ready(0)) => i18n::t("up_to_date").to_string(),
                    Some(Load::Ready(n)) => i18n::tf("n_pending", n),
                };
                Ctl::Action { icon: os_ui::icons::Icon::Refresh, label: i18n::t("check").to_string(), value, danger: false }
            }
            "updates_run" => Ctl::Action { icon: os_ui::icons::Icon::Download, label: i18n::t("update").to_string(), value: String::new(), danger: false },
            _ => Ctl::Hidden,
        }
    }

    fn os_ctl(&self, id: &str) -> Ctl {
        let st = match &self.osup {
            None | Some(Load::Loading) => return if id == "upd_version" { Ctl::Loading } else { Ctl::Hidden },
            Some(Load::Failed(e)) => return if id == "upd_version" { Ctl::Off(e.clone()) } else { Ctl::Hidden },
            Some(Load::Ready(v)) => v,
        };
        if self.osup_busy == Some(id) {
            return Ctl::Loading;
        }
        let offer = st["offer"].as_object();
        match id {
            "upd_version" => {
                let v = s(&st["version"]);
                let text = if st["release"].is_null() { i18n::tf("upd_image", v) } else { v };
                Ctl::Info(format!("{text} · {}", os_ui::sentence(&s(&st["channel"]))))
            }
            _ if st["key_installed"].as_bool() != Some(true) => {
                if id == "upd_check" {
                    Ctl::Off(i18n::t("upd_no_key").to_string())
                } else {
                    Ctl::Hidden
                }
            }
            "upd_check" => {
                let value = if let Some(o) = offer {
                    i18n::tf("upd_available", s(&o["version"]))
                } else if let Some(e) = st["last_check"]["error"].as_str() {
                    e.to_string()
                } else if let Some(at) = st["last_check"]["at"].as_u64() {
                    format!("{} · {}", i18n::t("up_to_date"), day_time(at))
                } else {
                    String::new()
                };
                Ctl::Action { icon: os_ui::icons::Icon::Refresh, label: i18n::t("check").to_string(), value, danger: false }
            }
            "upd_install" => match (st["pending_boot"].as_str(), offer) {
                (Some(v), _) => Ctl::Info(i18n::tf("upd_at_restart", v)),
                (None, Some(o)) => {
                    let mb = o["size"].as_u64().unwrap_or(0).div_ceil(1 << 20);
                    let value = if o["downloaded"].as_bool() == Some(true) { i18n::t("upd_downloaded").to_string() } else { format!("{mb} MB") };
                    Ctl::Action { icon: os_ui::icons::Icon::Download, label: i18n::t("upd_install").to_string(), value, danger: false }
                }
                _ => Ctl::Hidden,
            },
            "upd_when" => Ctl::Choice(opts(&[("now", "upd_now"), ("restart", "upd_restart")]), s(&st["install"])),
            "upd_channel" => Ctl::Choice(opts(&[("stable", "upd_stable"), ("beta", "upd_beta")]), s(&st["channel"])),
            "upd_auto" => Ctl::Toggle(st["auto_check"].as_bool().unwrap_or(true)),
            "upd_rollback" if st["can_rollback"].as_bool() == Some(true) => {
                let to = st["previous"][0].as_str().map(|p| if p == "image" { i18n::t("upd_image_short").to_string() } else { p.to_string() }).unwrap_or_default();
                Ctl::Action { icon: os_ui::icons::Icon::Undo, label: i18n::t("upd_rollback").to_string(), value: i18n::tf("upd_to", to), danger: true }
            }
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn updates_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("updates_check", Val::Press) => self.check_updates(cx),
            ("updates_run", Val::Press) => {
                let title = i18n::t("sec_updates").to_string();
                // The terminal itself comes up in front; only a failure to open it is worth words here.
                self.row_work(id, None, cx, move || sys::terminal(&title, account::UPDATE_SCRIPT).map_err(|e| e.text()), |this, _| this.updates = None);
            }
            ("upd_check", Val::Press) => self.os_work(id, cx, || osupdate::check().map(|_| String::new())),
            ("upd_install", Val::Press) => {
                let now = self.os_status().is_some_and(|s| s["install"] == "now");
                self.os_work(id, cx, move || osupdate::install(now));
            }
            ("upd_rollback", Val::Press) => self.os_work(id, cx, osupdate::rollback),
            ("upd_when", Val::Pick(p)) => self.os_work(id, cx, move || osupdate::set(&format!("install={p}")).map(|_| String::new())),
            ("upd_channel", Val::Pick(p)) => self.os_work(id, cx, move || osupdate::set(&format!("channel={p}")).map(|_| String::new())),
            ("upd_auto", Val::Bool(on)) => self.os_work(id, cx, move || osupdate::set(if on { "auto_check=1" } else { "auto_check=0" }).map(|_| String::new())),
            _ => {}
        }
    }
}
