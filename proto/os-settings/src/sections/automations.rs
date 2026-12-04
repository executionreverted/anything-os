//! Automations: the rules the agent made from the user's sentences (os-rules, ~/.config/os/rules).
//! Each rule shows its name, what sets it off in plain words, what it does, its last run and result,
//! an on/off switch, RUN NOW (the shell's engine runs it through the inbox), its history and DELETE
//! (two presses; the file goes to the attic). The list follows the engine's runs while open.
//! Scheduled jobs (rules with a job block) have their own module above (jobs.rs).
use super::list_row;
use crate::{i18n, sys, ui, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, SharedString};
use os_rules::describe::{self, Lang};
use os_rules::store::{self, Entry};
use os_rules::Rule;
use os_ui::style;

/// History lines shown under a rule.
const HISTORY_SHOWN: usize = 12;

#[derive(Default)]
pub struct AutoPage {
    /// None until read.
    pub list: Option<Vec<Rule>>,
    /// Files that are not valid rules, with why.
    pub broken: Vec<(String, String)>,
    /// The rule whose history is open, and its lines (newest first).
    pub open: Option<String>,
    pub history: Vec<Entry>,
    /// (workspace name, label en, label tr) from defs.json, to name workspaces by their labels.
    pub labels: Vec<(String, String, String)>,
    pub msg: crate::Msg,
    /// The scheduled job being made or changed (jobs.rs).
    pub form: Option<super::jobs::JobForm>,
    /// Today's agent runs and the daily cap.
    pub budget: os_rules::job::Budget,
}

fn lang() -> Lang {
    match i18n::lang() {
        i18n::Lang::Tr => Lang::Tr,
        _ => Lang::En,
    }
}

/// A workspace's label in the current language, if defs.json has one.
fn ws_label(labels: &[(String, String, String)], name: &str) -> Option<String> {
    let (_, en, tr) = labels.iter().find(|(n, _, _)| n == name)?;
    let l = if i18n::lang() == i18n::Lang::Tr && !tr.is_empty() { tr } else { en };
    (!l.is_empty()).then(|| l.clone())
}

/// "09:00" today, "3.12 09:00" before.
fn when(at: u64) -> String {
    use chrono::TimeZone;
    let Some(t) = chrono::Local.timestamp_opt(at as i64, 0).single() else { return String::new() };
    if t.date_naive() == chrono::Local::now().date_naive() {
        t.format("%H:%M").to_string()
    } else {
        t.format("%-d.%m %H:%M").to_string()
    }
}

/// "LAST RUN 09:00   12 RUNS" or "NEVER RAN".
fn meta(r: &Rule) -> String {
    match r.last_run {
        Some(at) => format!("{}   {}", i18n::tf("auto_last_run", when(at)), i18n::tf("auto_runs", r.run_count)),
        None => i18n::t("auto_never").to_string(),
    }
}

impl Settings {
    pub(crate) fn load_automations(&mut self, cx: &mut Context<Self>) {
        let open = self.auto.open.clone();
        self.read_once(
            "automations",
            cx,
            move || {
                let home = sys::home_dir();
                let l = store::load(&home);
                let history = open.map(|id| store::history(&home, &id, HISTORY_SHOWN)).unwrap_or_default();
                let labels = os_wsfiles::listed().into_iter().map(|(n, _, en, tr)| (n, en, tr)).collect::<Vec<_>>();
                (l.rules, l.broken, history, labels, store::read_budget(&home))
            },
            |this, (rules, broken, history, labels, budget), _| {
                let changed = this.auto.list.as_ref() != Some(&rules) || this.auto.broken != broken || this.auto.history != history || this.auto.labels != labels || this.auto.budget != budget;
                this.auto.budget = budget;
                this.auto.labels = labels;
                this.auto.list = Some(rules);
                this.auto.broken = broken;
                this.auto.history = history;
                changed
            },
        );
    }

    /// Runs a rule change in the background, then re-reads the list; errors show in the module.
    pub(super) fn auto_work(&mut self, cx: &mut Context<Self>, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
        self.bg(cx, work, |this, r, cx| {
            this.auto.msg = r.err().map(Err);
            this.load_automations(cx);
        });
    }

    pub(super) fn automations_section(&mut self, b: &mut super::Body, cx: &mut Context<Self>) {
        b.push(self.jobs_module(cx));
        b.push(self.automations_module(cx));
    }

    fn automations_module(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut m = ui::module().child(ui::head(i18n::t("l_automations"))).child(ui::note(i18n::t("auto_note")));
        if let Some(msg) = ui::message(&self.auto.msg) {
            m = m.child(msg);
        }
        let Some(list) = self.auto.list.clone() else {
            return m.child(ui::status(i18n::t("loading"))).into_any_element();
        };
        let list: Vec<Rule> = list.into_iter().filter(|r| r.job.is_none()).collect();
        if list.is_empty() && self.auto.broken.is_empty() {
            return m.child(ui::status(i18n::t("auto_none"))).into_any_element();
        }
        for r in list {
            let open = self.auto.open.as_deref() == Some(r.id.as_str());
            m = m.child(self.automation_row(&r, open, cx));
            if open {
                m = m.child(self.automation_history());
            }
        }
        for (file, why) in self.auto.broken.clone() {
            m = m.child(list_row().child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.0)).child(ui::mono(file)).child(ui::error(why))));
        }
        m.into_any_element()
    }

    fn automation_row(&mut self, r: &Rule, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let l = lang();
        let id = r.id.clone();
        let label = |n: &str| ws_label(&self.auto.labels, n);
        let does: Vec<String> = r.actions.iter().map(|a| describe::action_with(a, l, &label)).collect();
        let result = r.last_result.as_deref().filter(|_| r.last_run.is_some()).map(|t| describe::result(t, l, &label));
        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(if r.enabled { style::text() } else { style::muted() }).child(r.name.clone()))
            .child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(style::muted()).child(describe::summary(r, l)))
            .child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(style::muted()).child(does.join(", ")))
            .child(ui::label(meta(r)).text_color(style::faint()))
            .when_some(result, |d, res| d.child(ui::mono(res).truncate().text_color(style::faint())));
        let switch = {
            let (id, on) = (id.clone(), r.enabled);
            ui::switch(SharedString::from(format!("auto-on-{id}")), on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let id = id.clone();
                if let Some(x) = this.auto.list.as_mut().and_then(|l| l.iter_mut().find(|x| x.id == id)) {
                    x.enabled = !on;
                }
                this.auto_work(cx, move || store::set_enabled(&sys::home_dir(), &id, !on).map(|_| ()));
                cx.notify();
            }))
        };
        let run = {
            let id = id.clone();
            ui::key(SharedString::from(format!("auto-run-{id}")), i18n::t("auto_run_now"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let id = id.clone();
                this.auto_work(cx, move || crate::agent::inbox(&format!("/rule-run {id}")));
                cx.notify();
            }))
        };
        let history = {
            let id = id.clone();
            ui::key(SharedString::from(format!("auto-hist-{id}")), i18n::t("auto_history"), open).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.auto.open = if this.auto.open.as_deref() == Some(id.as_str()) { None } else { Some(id.clone()) };
                this.auto.history.clear();
                this.load_automations(cx);
                cx.notify();
            }))
        };
        let delete = {
            let id = id.clone();
            self.armed_key(format!("auto-del-{id}"), i18n::t("auto_delete"), cx, move |this, cx| {
                let id = id.clone();
                if this.auto.open.as_deref() == Some(id.as_str()) {
                    this.auto.open = None;
                }
                this.auto_work(cx, move || store::delete(&sys::home_dir(), &id));
            })
        };
        let keys = div().flex().flex_col().items_end().gap(px(8.0)).child(switch).child(div().flex().gap(px(8.0)).child(run).child(history).child(delete));
        list_row().child(left).child(keys).into_any_element()
    }

    pub(super) fn automation_history(&self) -> AnyElement {
        let l = lang();
        let label = |n: &str| ws_label(&self.auto.labels, n);
        let mut h = div().pl(px(16.0)).pb(px(10.0)).flex().flex_col().gap(px(4.0));
        if self.auto.history.is_empty() {
            return h.child(ui::status(i18n::t("auto_no_history"))).into_any_element();
        }
        for e in &self.auto.history {
            let mark = if !e.ran { i18n::t("auto_skipped") } else if e.ok { i18n::t("auto_ok") } else { i18n::t("auto_failed") };
            let line = format!("{}   {mark}   {}   {}", when(e.at), describe::cause(&e.cause, l), describe::result(&e.result, l, &label));
            h = h.child(ui::mono(line).truncate().text_color(if e.ran && !e.ok { style::text() } else { style::muted() }));
        }
        h.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_string_is_translated() {
        for k in ["l_automations", "auto_note", "auto_none", "auto_last_run", "auto_runs", "auto_never", "auto_run_now", "auto_history", "auto_no_history", "auto_ok", "auto_failed", "auto_skipped", "sec_automations", "auto_delete", "l_automations_list"] {
            assert!(i18n::has(k), "{k}");
        }
    }
}
