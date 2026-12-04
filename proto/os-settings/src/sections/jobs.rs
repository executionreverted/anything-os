//! Scheduled jobs (Settings > Automations): agent prompts on a schedule (os-rules job.rs). The module
//! lists each job with its switch, schedule, next and last run, where its result goes and a preview of
//! the last result, with RUN NOW, EDIT, HISTORY and DELETE; above the list, today's agent runs against
//! the daily cap (- / + change the cap). NEW SCHEDULED JOB and EDIT open the form: a name, the prompt,
//! a schedule (once at, daily at, weekdays at, every N hours, cron), the model class, where the result
//! goes, what context to attach and quiet hours, with the next run computed as the user types. The form
//! is a plain value (`JobForm`) turned into rule JSON, so its logic is tested without a window.
use super::{list_row, text_box};
use crate::{i18n, sys, ui, Field, Settings};
use chrono::{DateTime, Local, NaiveDate};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, SharedString};
use os_rules::describe::{self, Lang};
use os_rules::engine::next_run;
use os_rules::job::{self, Budget, MAX_CAP};
use os_rules::model::{slug, Action, Trigger};
use os_rules::schedule::{Days, DAY_NAMES};
use os_rules::store;
use os_rules::Rule;
use os_ui::style;
use serde_json::{json, Value};

/// The form's text fields.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum JobText {
    Name,
    Prompt,
    Date,
    Time,
    Cron,
    Target,
    Quiet,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sched {
    Once,
    Daily,
    Weekdays,
    Every,
    Advanced,
}

const SCHEDS: [(Sched, &str); 5] = [(Sched::Once, "job_once"), (Sched::Daily, "job_daily"), (Sched::Weekdays, "job_weekdays"), (Sched::Every, "job_every"), (Sched::Advanced, "job_advanced")];
const TASK_KEYS: [(&str, &str); 3] = [("automation", "job_task_automation"), ("background", "job_task_background"), ("chat", "job_task_chat")];
const DELIVER_KEYS: [(&str, &str); 6] = [("island", "job_d_island"), ("notify", "job_d_notify"), ("scroll", "job_d_scroll"), ("note", "job_d_note"), ("tile", "job_d_tile"), ("collection", "job_d_collection")];
const WITH_KEYS: [(&str, &str); 4] = [("calendar", "job_w_calendar"), ("reminders", "job_w_reminders"), ("notifications", "job_w_notifications"), ("weather", "job_w_weather")];
/// An interval job runs at most this often, and steps by this much (minutes).
const EVERY_STEP: u32 = 60;
/// Characters of the last result shown under a job.
const RESULT_SHOWN: usize = 240;

/// A job being made or changed.
#[derive(Clone, Debug, PartialEq)]
pub struct JobForm {
    /// The rule it changes; None: a new job.
    pub id: Option<String>,
    /// One per JobText, in that order.
    pub texts: [String; 7],
    pub sched: Sched,
    /// Every: minutes.
    pub every: u32,
    pub task: &'static str,
    pub deliver: &'static str,
    pub with: Vec<&'static str>,
    pub quiet: bool,
    /// The last save's error.
    pub err: Option<String>,
}

fn known(list: &[(&'static str, &'static str)], v: &str) -> &'static str {
    list.iter().find(|(k, _)| *k == v).map_or(list[0].0, |(k, _)| k)
}

impl JobForm {
    pub fn new(today: NaiveDate) -> JobForm {
        let tomorrow = today.succ_opt().unwrap_or(today);
        JobForm {
            id: None,
            texts: [String::new(), String::new(), tomorrow.format("%Y-%m-%d").to_string(), "08:30".into(), "0 9 * * 1-5".into(), String::new(), "22:00-07:00".into()],
            sched: Sched::Daily,
            every: 2 * EVERY_STEP,
            task: "automation",
            deliver: "island",
            with: Vec::new(),
            quiet: false,
            err: None,
        }
    }

    pub fn text(&self, t: JobText) -> &str {
        &self.texts[t as usize]
    }

    pub fn text_mut(&mut self, t: JobText) -> &mut String {
        &mut self.texts[t as usize]
    }

    /// The form for a saved job (or an agent rule made into one).
    pub fn from_rule(r: &Rule, today: NaiveDate) -> JobForm {
        let mut f = JobForm::new(today);
        f.id = Some(r.id.clone());
        f.texts[JobText::Name as usize] = r.name.clone();
        f.texts[JobText::Prompt as usize] = r.prompt().unwrap_or_default().to_string();
        match &r.trigger {
            Trigger::Once(at) => {
                f.sched = Sched::Once;
                f.texts[JobText::Date as usize] = at.format("%Y-%m-%d").to_string();
                f.texts[JobText::Time as usize] = at.format("%H:%M").to_string();
            }
            Trigger::At { at, days } if *days == Days::ALL || *days == Days::WEEKDAYS => {
                f.sched = if *days == Days::ALL { Sched::Daily } else { Sched::Weekdays };
                f.texts[JobText::Time as usize] = at.text();
            }
            Trigger::At { at, days } => {
                f.sched = Sched::Advanced;
                let names: Vec<&str> = days.list().into_iter().map(|i| DAY_NAMES[i]).collect();
                f.texts[JobText::Cron as usize] = format!("{} {} * * {}", at.m, at.h, names.join(","));
            }
            Trigger::Every { minutes } => {
                f.sched = Sched::Every;
                f.every = *minutes;
            }
            Trigger::Cron(c) => {
                f.sched = Sched::Advanced;
                f.texts[JobText::Cron as usize] = c.src.clone();
            }
            _ => {}
        }
        if let Some(j) = &r.job {
            f.task = known(&TASK_KEYS, &j.task);
            f.deliver = known(&DELIVER_KEYS, j.deliver.kind());
            f.texts[JobText::Target as usize] = j.deliver.target().unwrap_or_default().to_string();
            f.with = WITH_KEYS.iter().map(|(k, _)| *k).filter(|k| j.with.iter().any(|w| w == k)).collect();
            if let Some((a, b)) = j.quiet {
                f.quiet = true;
                f.texts[JobText::Quiet as usize] = format!("{}-{}", a.text(), b.text());
            }
        }
        f
    }

    fn trigger(&self) -> Result<Value, String> {
        let time = self.text(JobText::Time).trim();
        Ok(match self.sched {
            Sched::Once => json!({ "type": "once", "at": format!("{} {time}", self.text(JobText::Date).trim()) }),
            Sched::Daily => json!({ "type": "time", "at": time, "days": "daily" }),
            Sched::Weekdays => json!({ "type": "time", "at": time, "days": "weekdays" }),
            Sched::Every => json!({ "type": "every", "minutes": self.every }),
            Sched::Advanced => json!({ "type": "cron", "expr": self.text(JobText::Cron).trim() }),
        })
    }

    fn job(&self) -> Result<Value, String> {
        let mut j = json!({ "task": self.task, "deliver": self.deliver });
        if matches!(self.deliver, "note" | "collection") {
            j["target"] = json!(self.text(JobText::Target).trim());
        }
        if !self.with.is_empty() {
            j["with"] = json!(self.with);
        }
        if self.quiet {
            let q = self.text(JobText::Quiet).replace(['–', '—'], "-");
            let (a, b) = q.split_once('-').ok_or_else(|| i18n::t("job_quiet_bad").to_string())?;
            j["quiet"] = json!({ "from": a.trim(), "to": b.trim() });
        }
        Ok(j)
    }

    /// The rule JSON for a new job, or the patch for `old` (its other actions and conditions stay; the
    /// first agent prompt is replaced).
    pub fn to_json(&self, old: Option<&Rule>) -> Result<Value, String> {
        let name = self.text(JobText::Name).trim();
        let prompt = self.text(JobText::Prompt).trim();
        if prompt.is_empty() {
            return Err(i18n::t("job_need_prompt").into());
        }
        let name = if name.is_empty() { prompt.chars().take(40).collect::<String>().trim().to_string() } else { name.to_string() };
        let mut actions: Vec<Value> = old.map(|r| r.actions.iter().map(os_rules::model::action_json).collect()).unwrap_or_default();
        match old.and_then(|r| r.actions.iter().position(|a| matches!(a, Action::Agent(_)))) {
            Some(i) => actions[i] = json!({ "type": "agent", "prompt": prompt }),
            None => actions.push(json!({ "type": "agent", "prompt": prompt })),
        }
        let mut v = json!({ "name": name, "trigger": self.trigger()?, "actions": actions, "job": self.job()? });
        if old.is_none() {
            v["created_by"] = json!("user");
            v["enabled"] = json!(true);
        }
        Ok(v)
    }

    /// The rule as it would be saved, or the first problem in the user's words.
    pub fn check(&self, old: Option<&Rule>, home: &std::path::Path) -> Result<Rule, String> {
        let mut v = self.to_json(old)?;
        if let Some(o) = old {
            let full = o.to_json();
            for k in ["id", "conditions", "created_by", "enabled"] {
                v[k] = full[k].clone();
            }
        }
        Rule::parse(&v, home).map_err(|e| e.join("; "))
    }

    /// When the job would run next (a one-off in the past is refused).
    pub fn next(&self, old: Option<&Rule>, home: &std::path::Path, now: &DateTime<Local>) -> Result<DateTime<Local>, String> {
        let r = Rule { enabled: true, last_run: None, last_seen: None, ..self.check(old, home)? };
        next_run(&r, now).ok_or_else(|| i18n::t(if matches!(r.trigger, Trigger::Once(_)) { "job_past" } else { "job_never" }).to_string())
    }
}

fn lang() -> Lang {
    if i18n::lang() == i18n::Lang::Tr {
        Lang::Tr
    } else {
        Lang::En
    }
}

/// "Mon 7 Dec 08:30" (en) or "7.12 Pzt 08:30" (tr): the local time of an instant.
fn when(t: &DateTime<Local>) -> String {
    let today = Local::now().date_naive();
    let d = t.date_naive();
    if d == today {
        return t.format("%H:%M").to_string();
    }
    let day = describe::days(Days(1 << t.format("%u").to_string().parse::<u8>().unwrap_or(1).saturating_sub(1)), lang());
    format!("{day} {} {}", t.format("%-d.%m"), t.format("%H:%M"))
}

impl Settings {
    /// Today's agent runs and the cap, from the files the engine and this section keep.
    pub(crate) fn job_budget(&self) -> (u32, u32) {
        let b: &Budget = &self.auto.budget;
        (b.used_on(Local::now().date_naive()), b.cap)
    }

    fn set_cap(&mut self, cap: u32, cx: &mut Context<Self>) {
        self.auto.budget.cap = cap;
        self.debounce("job-cap", 400, cx, move |this, cx| this.auto_work(cx, move || store::write_cap(&sys::home_dir(), cap)));
    }

    pub(super) fn open_job(&mut self, r: Option<&Rule>, cx: &mut Context<Self>) {
        let today = Local::now().date_naive();
        self.auto.form = Some(r.map_or_else(|| JobForm::new(today), |r| JobForm::from_rule(r, today)));
        self.field = Some(Field::Job(if r.is_some() { JobText::Prompt } else { JobText::Name }));
        cx.notify();
    }

    pub(crate) fn close_job(&mut self) {
        self.auto.form = None;
        if matches!(self.field, Some(Field::Job(_))) {
            self.field = None;
        }
    }

    pub(crate) fn save_job(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.auto.form.clone() else { return };
        let home = sys::home_dir();
        let old = form.id.as_ref().and_then(|id| self.auto.list.as_ref()?.iter().find(|r| r.id == *id).cloned());
        if let Err(e) = form.next(old.as_ref(), &home, &Local::now()) {
            if let Some(f) = self.auto.form.as_mut() {
                f.err = Some(e);
            }
            return;
        }
        let v = match form.to_json(old.as_ref()) {
            Ok(v) => v,
            Err(e) => {
                if let Some(f) = self.auto.form.as_mut() {
                    f.err = Some(e);
                }
                return;
            }
        };
        self.close_job();
        self.auto_work(cx, move || {
            let h = sys::home_dir();
            match &form.id {
                Some(id) => store::update(&h, id, &v).map(|_| ()),
                None => store::create(&h, &v).map(|_| ()),
            }
            .map_err(|e| e.join("; "))
        });
    }

    /// The module: budget, NEW SCHEDULED JOB, the form when open, the jobs.
    pub(super) fn jobs_module(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let new = ui::key("job-new", i18n::t("jobs_new"), self.auto.form.as_ref().is_some_and(|f| f.id.is_none())).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            if this.auto.form.as_ref().is_some_and(|f| f.id.is_none()) {
                this.close_job();
            } else {
                this.open_job(None, cx);
            }
            cx.notify();
        }));
        let mut m = ui::module().child(ui::head(i18n::t("jobs_title")).child(new)).child(ui::note(i18n::t("jobs_note"))).child(self.budget_row(cx));
        if self.auto.form.as_ref().is_some_and(|f| f.id.is_none()) {
            m = m.child(self.job_form(cx));
        }
        let Some(list) = self.auto.list.clone() else { return m.into_any_element() };
        let jobs: Vec<Rule> = list.into_iter().filter(|r| r.job.is_some()).collect();
        if jobs.is_empty() && self.auto.form.is_none() {
            m = m.child(ui::status(i18n::t("jobs_none")));
        }
        for r in jobs {
            let editing = self.auto.form.as_ref().and_then(|f| f.id.as_deref()) == Some(r.id.as_str());
            m = m.child(self.job_row(&r, editing, cx));
            if editing {
                m = m.child(self.job_form(cx));
            }
            if self.auto.open.as_deref() == Some(r.id.as_str()) {
                m = m.child(self.automation_history());
            }
        }
        m.into_any_element()
    }

    fn budget_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (used, cap) = self.job_budget();
        let minus = ui::key("job-cap-minus", "-", false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            let c = this.auto.budget.cap;
            this.set_cap(c.saturating_sub(1), cx);
            cx.notify();
        }));
        let plus = ui::key("job-cap-plus", "+", false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            let c = this.auto.budget.cap;
            this.set_cap((c + 1).min(MAX_CAP), cx);
            cx.notify();
        }));
        let cells = div().flex().gap(px(3.0)).children((0..cap.min(24)).map(|i| div().w(px(6.0)).h(px(14.0)).rounded(px(2.0)).bg(if i < used { style::accent() } else { style::dot_off_tile() })));
        list_row()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(ui::label(i18n::t("jobs_budget")))
                    .child(div().flex().items_center().gap(px(12.0)).child(ui::dots(&format!("{used}/{cap}"), 3.0)).child(cells))
                    .child(ui::label(i18n::t("jobs_budget_note")).text_color(style::faint())),
            )
            .child(div().flex().gap(px(6.0)).child(minus).child(plus))
            .into_any_element()
    }

    fn job_row(&mut self, r: &Rule, editing: bool, cx: &mut Context<Self>) -> AnyElement {
        let l = lang();
        let id = r.id.clone();
        let next = match next_run(r, &Local::now()) {
            Some(t) => i18n::tf("jobs_next", when(&t)),
            None if matches!(r.trigger, Trigger::Once(_)) && r.last_run.is_some() => i18n::t("jobs_done").to_string(),
            None => i18n::t("jobs_paused").to_string(),
        };
        let last = r.last_run.and_then(|at| chrono::TimeZone::timestamp_opt(&Local, at as i64, 0).single()).map(|t| i18n::tf("auto_last_run", when(&t)));
        let meta = [Some(next), last].into_iter().flatten().collect::<Vec<_>>().join("   ");
        let class = TASK_KEYS.iter().find(|(k, _)| Some(*k) == r.job.as_ref().map(|j| j.task.as_str())).map_or("", |(_, t)| i18n::t(t));
        let goes = r.job.as_ref().map(|j| format!("{}. {}", describe::job(j, l), class)).unwrap_or_default();
        let result = r.last_result.clone().filter(|_| r.last_run.is_some()).map(|t| describe::result(&t, l, &|_| None));
        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(if r.enabled { style::text() } else { style::muted() }).child(r.name.clone()))
            .child(div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(style::muted()).child(describe::summary(r, l)))
            .child(div().font_family(style::sans()).text_size(px(12.0)).text_color(style::muted()).child(goes))
            .child(ui::label(meta).text_color(style::faint()))
            .when_some(result, |d, res| {
                // The agent's words, marked as the agent's (a blue rule), at most RESULT_SHOWN characters.
                let short: String = res.chars().take(RESULT_SHOWN).collect();
                let short = if short.len() < res.len() { format!("{}…", short.trim_end()) } else { short };
                d.child(
                    div()
                        .mt(px(2.0))
                        .flex()
                        .gap(px(10.0))
                        .child(div().w(px(2.0)).flex_none().rounded(px(1.0)).bg(style::agent()))
                        .child(div().flex_1().min_w_0().font_family(style::sans()).text_size(px(12.0)).line_height(px(17.0)).text_color(style::muted()).child(short)),
                )
            });
        let switch = {
            let (id, on) = (id.clone(), r.enabled);
            ui::switch(SharedString::from(format!("job-on-{id}")), on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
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
            ui::key(SharedString::from(format!("job-run-{id}")), i18n::t("auto_run_now"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let id = id.clone();
                this.auto_work(cx, move || crate::agent::inbox(&format!("/rule-run {id}")));
                cx.notify();
            }))
        };
        let edit = {
            let r = r.clone();
            ui::key(SharedString::from(format!("job-edit-{id}")), i18n::t("jobs_edit"), editing).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.auto.form.as_ref().and_then(|f| f.id.as_deref()) == Some(r.id.as_str()) {
                    this.close_job();
                } else {
                    this.open_job(Some(&r), cx);
                }
                cx.notify();
            }))
        };
        let history = {
            let id = id.clone();
            let open = self.auto.open.as_deref() == Some(id.as_str());
            ui::key(SharedString::from(format!("job-hist-{id}")), i18n::t("auto_history"), open).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.auto.open = if this.auto.open.as_deref() == Some(id.as_str()) { None } else { Some(id.clone()) };
                this.auto.history.clear();
                this.load_automations(cx);
                cx.notify();
            }))
        };
        let delete = {
            let id = id.clone();
            self.armed_key(format!("job-del-{id}"), i18n::t("auto_delete"), cx, move |this, cx| {
                let id = id.clone();
                if this.auto.open.as_deref() == Some(id.as_str()) {
                    this.auto.open = None;
                }
                if this.auto.form.as_ref().and_then(|f| f.id.as_deref()) == Some(id.as_str()) {
                    this.close_job();
                }
                this.auto_work(cx, move || store::delete(&sys::home_dir(), &id));
            })
        };
        let keys = div().flex().flex_col().items_end().gap(px(8.0)).child(switch).child(div().flex().gap(px(8.0)).child(run).child(edit).child(history).child(delete));
        list_row().items_start().child(left).child(keys).into_any_element()
    }

    /// A text field of the form.
    fn job_text(&self, t: JobText, label: &str, cx: &mut Context<Self>) -> gpui::Div {
        let f = Field::Job(t);
        let mut field = text_box(SharedString::from(format!("job-text-{t:?}")), self.input(f), self.field == Some(f)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.field = Some(f);
            cx.notify();
        }));
        if t == JobText::Prompt {
            field = field.h(px(96.0)).py(px(10.0)).items_start();
        }
        div().flex().flex_col().gap(px(6.0)).child(ui::label(label)).child(field)
    }

    /// One segmented row: `pick` gets the chosen key.
    fn job_segments(&self, id: &'static str, label: &str, keys: &[(&'static str, &'static str)], on: &dyn Fn(&str) -> bool, cx: &mut Context<Self>, pick: fn(&mut JobForm, &'static str)) -> gpui::Div {
        let seg = ui::segmented().children(keys.iter().map(|(k, t)| {
            let k: &'static str = k;
            ui::segment(SharedString::from(format!("{id}-{k}")), i18n::t(t), on(k)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(f) = this.auto.form.as_mut() {
                    pick(f, k);
                    f.err = None;
                }
                cx.notify();
            }))
        }));
        div().flex().flex_col().gap(px(6.0)).child(ui::label(label)).child(div().flex().child(seg))
    }

    fn job_form(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(f) = self.auto.form.clone() else { return div().into_any_element() };
        let home = sys::home_dir();
        let old = f.id.as_ref().and_then(|id| self.auto.list.as_ref()?.iter().find(|r| r.id == *id).cloned());
        let sched_keys: Vec<(&'static str, &'static str)> = SCHEDS.iter().map(|(s, t)| (sched_id(*s), *t)).collect();
        let sched = self.job_segments("job-sched", i18n::t("job_when"), &sched_keys, &|k| k == sched_id(f.sched), cx, |f, k| {
            f.sched = SCHEDS.iter().find(|(s, _)| sched_id(*s) == k).map_or(Sched::Daily, |(s, _)| *s);
        });
        let when_fields: gpui::Div = match f.sched {
            Sched::Once => div().flex().gap(px(12.0)).child(self.job_text(JobText::Date, i18n::t("job_date"), cx).flex_1()).child(self.job_text(JobText::Time, i18n::t("job_time"), cx).w(px(140.0))),
            Sched::Daily | Sched::Weekdays => div().flex().child(self.job_text(JobText::Time, i18n::t("job_time"), cx).w(px(140.0))),
            Sched::Every => {
                let step = |id: &'static str, text: &'static str, d: i32| {
                    ui::key(id, text, false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(f) = this.auto.form.as_mut() {
                            let n = f.every as i32 + d * EVERY_STEP as i32;
                            f.every = n.clamp(EVERY_STEP as i32, 24 * 60) as u32;
                        }
                        cx.notify();
                    }))
                };
                let shown = if f.every % 60 == 0 { i18n::tf("job_every_n", f.every / 60) } else { format!("{} {}", f.every, i18n::t("min")) };
                div().flex().items_center().gap(px(10.0)).child(step("job-every-minus", "-", -1)).child(ui::mono(shown)).child(step("job-every-plus", "+", 1))
            }
            Sched::Advanced => div().flex().child(self.job_text(JobText::Cron, i18n::t("job_cron"), cx).flex_1()),
        };
        let preview = match f.next(old.as_ref(), &home, &Local::now()) {
            Ok(t) => ui::status(i18n::tf("job_next_preview", when(&t))),
            Err(e) => ui::label(e).text_color(style::faint()),
        };
        let task = self.job_segments("job-task", i18n::t("job_model"), &TASK_KEYS, &|k| k == f.task, cx, |f, k| f.task = k);
        let deliver = self.job_segments("job-deliver", i18n::t("job_result"), &DELIVER_KEYS, &|k| k == f.deliver, cx, |f, k| {
            if f.deliver != k {
                let name = slug(if f.text(JobText::Name).trim().is_empty() { "job" } else { f.text(JobText::Name) });
                *f.text_mut(JobText::Target) = match k {
                    "note" => format!("~/Notes/{name}.md"),
                    "collection" => name.replace('-', "_"),
                    _ => String::new(),
                };
            }
            f.deliver = k;
        });
        let target = match f.deliver {
            "note" => Some(self.job_text(JobText::Target, i18n::t("job_target_note"), cx)),
            "collection" => Some(self.job_text(JobText::Target, i18n::t("job_target_collection"), cx)),
            "tile" => Some(div().child(ui::label(i18n::tf("job_tile_id", job::tile_id(f.id.as_deref().unwrap_or("…")))).text_color(style::faint()))),
            _ => None,
        };
        let with = ui::segmented().children(WITH_KEYS.iter().map(|(k, t)| {
            let k: &'static str = k;
            let on = f.with.contains(&k);
            ui::segment(SharedString::from(format!("job-with-{k}")), i18n::t(t), on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(f) = this.auto.form.as_mut() {
                    if let Some(i) = f.with.iter().position(|w| *w == k) {
                        f.with.remove(i);
                    } else {
                        f.with.push(k);
                    }
                }
                cx.notify();
            }))
        }));
        let quiet_switch = ui::switch("job-quiet", f.quiet).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            if let Some(f) = this.auto.form.as_mut() {
                f.quiet = !f.quiet;
            }
            cx.notify();
        }));
        let quiet = div()
            .flex()
            .items_end()
            .gap(px(12.0))
            .child(div().flex().flex_col().gap(px(6.0)).child(ui::label(i18n::t("job_quiet"))).child(div().h(px(38.0)).flex().items_center().child(quiet_switch)))
            .when(f.quiet, |d| d.child(self.job_text(JobText::Quiet, i18n::t("job_quiet_hint"), cx).w(px(200.0))));
        let save = ui::key("job-save", i18n::t("job_save"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.save_job(cx);
            cx.notify();
        }));
        let cancel = ui::key("job-cancel", i18n::t("job_cancel"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.close_job();
            cx.notify();
        }));
        let title = if f.id.is_some() { i18n::t("job_edit_title") } else { i18n::t("job_new_title") };
        div()
            .my(px(6.0))
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .rounded(px(style::RADIUS))
            .bg(style::bg())
            .border_1()
            .border_color(style::edge())
            .child(ui::label(title).text_color(style::text()))
            .child(self.job_text(JobText::Name, i18n::t("job_name"), cx))
            .child(self.job_text(JobText::Prompt, i18n::t("job_prompt"), cx))
            .child(sched)
            .child(when_fields)
            .child(preview)
            .child(task)
            .child(ui::label(i18n::t("job_model_note")).text_color(style::faint()))
            .child(deliver)
            .children(target)
            .child(div().flex().flex_col().gap(px(6.0)).child(ui::label(i18n::t("job_with"))).child(div().flex().child(with)))
            .child(quiet)
            .when_some(f.err.clone(), |d, e| d.child(ui::error(e)))
            .child(div().flex().gap(px(8.0)).child(save).child(cancel))
            .into_any_element()
    }
}

fn sched_id(s: Sched) -> &'static str {
    match s {
        Sched::Once => "once",
        Sched::Daily => "daily",
        Sched::Weekdays => "weekdays",
        Sched::Every => "every",
        Sched::Advanced => "advanced",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_rules::job::Deliver;
    use os_rules::model::trigger_json;
    use std::path::Path;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 4).unwrap()
    }

    fn home() -> &'static Path {
        Path::new("/home/u")
    }

    #[test]
    fn a_new_job_from_the_form() {
        let mut f = JobForm::new(day());
        assert!(f.to_json(None).is_err(), "a prompt is required");
        *f.text_mut(JobText::Prompt) = "Summarise the news I follow".into();
        f.sched = Sched::Weekdays;
        *f.text_mut(JobText::Time) = "07:45".into();
        f.deliver = "note";
        *f.text_mut(JobText::Target) = "~/Notes/news.md".into();
        f.with = vec!["calendar", "weather"];
        f.quiet = true;
        let r = f.check(None, home()).unwrap();
        assert_eq!(r.name, "Summarise the news I follow", "the prompt names an unnamed job");
        assert_eq!(trigger_json(&r.trigger), json!({ "type": "time", "at": "07:45", "days": "weekdays" }));
        assert_eq!(r.job.as_ref().map(|j| j.deliver.clone()), Some(Deliver::Note("~/Notes/news.md".into())));
        assert_eq!(r.job.as_ref().unwrap().quiet.map(|(a, b)| (a.text(), b.text())), Some(("22:00".into(), "07:00".into())));
        assert_eq!((r.created_by.as_str(), r.enabled), ("user", true));
        // Round trip through the form.
        let back = JobForm::from_rule(&r, day());
        assert_eq!((back.sched, back.text(JobText::Time), back.deliver, back.with.clone(), back.quiet), (Sched::Weekdays, "07:45", "note", vec!["calendar", "weather"], true));
    }

    #[test]
    fn schedules_and_their_next_runs() {
        let mut f = JobForm::new(day());
        *f.text_mut(JobText::Prompt) = "x".into();
        let now = chrono::TimeZone::from_local_datetime(&Local, &day().and_hms_opt(12, 0, 0).unwrap()).earliest().unwrap();
        f.sched = Sched::Once;
        *f.text_mut(JobText::Date) = "2026-12-04".into();
        *f.text_mut(JobText::Time) = "09:00".into();
        assert!(f.next(None, home(), &now).is_err(), "a one-off in the past");
        *f.text_mut(JobText::Date) = "2026-12-05".into();
        assert_eq!(f.next(None, home(), &now).unwrap().format("%d %H:%M").to_string(), "05 09:00");
        f.sched = Sched::Every;
        f.every = 3 * 60;
        assert_eq!(f.next(None, home(), &now).unwrap().format("%H:%M").to_string(), "15:00");
        f.sched = Sched::Advanced;
        *f.text_mut(JobText::Cron) = "*/5 * * * *".into();
        assert!(f.next(None, home(), &now).unwrap_err().contains("30"), "an agent prompt at most every 30 minutes");
        *f.text_mut(JobText::Cron) = "0 17 * * fri".into();
        assert_eq!(f.next(None, home(), &now).unwrap().format("%a %H:%M").to_string(), "Fri 17:00");
        f.quiet = true;
        *f.text_mut(JobText::Quiet) = "late".into();
        assert!(f.to_json(None).is_err());
    }

    #[test]
    fn editing_keeps_other_actions_and_turns_days_into_cron() {
        let r = Rule::parse(
            &json!({ "name": "Work", "trigger": { "type": "time", "at": "09:00", "days": ["mon", "wed"] },
                     "actions": [ { "type": "workspace", "to": "work" }, { "type": "agent", "prompt": "agenda" } ], "job": { "task": "chat" } }),
            home(),
        )
        .unwrap();
        let mut f = JobForm::from_rule(&r, day());
        assert_eq!((f.sched, f.text(JobText::Cron), f.task), (Sched::Advanced, "0 9 * * mon,wed", "chat"));
        *f.text_mut(JobText::Prompt) = "agenda and mail".into();
        let saved = f.check(Some(&r), home()).unwrap();
        assert_eq!(saved.actions.len(), 2);
        assert_eq!(saved.prompt(), Some("agenda and mail"));
        assert!(matches!(saved.actions[0], Action::Workspace(_)));
        assert!(f.to_json(Some(&r)).unwrap().get("created_by").is_none(), "an edit never claims the rule");
    }

    #[test]
    fn every_string_is_translated() {
        let keys = [
            "jobs_title", "jobs_note", "jobs_new", "jobs_none", "jobs_budget", "jobs_budget_note", "jobs_next", "jobs_done", "jobs_paused", "jobs_edit", "job_new_title",
            "job_edit_title", "job_name", "job_prompt", "job_when", "job_date", "job_time", "job_cron", "job_every_n", "job_model", "job_model_note", "job_result",
            "job_target_note", "job_target_collection", "job_tile_id", "job_with", "job_quiet", "job_quiet_hint", "job_quiet_bad", "job_save", "job_cancel",
            "job_next_preview", "job_past", "job_never", "job_need_prompt",
        ];
        let tables = SCHEDS.iter().map(|(_, k)| *k).chain(TASK_KEYS.iter().map(|(_, k)| *k)).chain(DELIVER_KEYS.iter().map(|(_, k)| *k)).chain(WITH_KEYS.iter().map(|(_, k)| *k));
        for k in keys.into_iter().chain(tables) {
            assert!(i18n::has(k), "{k}");
        }
    }
}
