//! Settings sections installed apps (or the agent) add in settings.d (os-setext). This holds what was
//! loaded, the rows' values and status lines, and the reads and writes behind them; the INSTALLED page
//! draws them (sections/installed.rs) and search finds their rows like built-in ones.
//!
//! A row's id is "x:<section>:<key>", interned once so it can travel as `&'static str` like the
//! built-in ids. Nothing of a section in the user's folder is read, written or run until the user has
//! enabled that exact file (its SHA-256 is kept in settings.json); system sections need no review.
//! The two folders are checked every few seconds while Settings is open: a changed, added or removed
//! file reloads, a broken one shows its errors.
use crate::sections::{Ctl, Val};
use crate::{i18n, prefs, sys, Field, Settings};
use gpui::{Context, Task};
use os_setext::backend::{self, Input};
use os_setext::store::{self, Dirs, Loaded, REVIEWED_KEY};
use os_setext::{Env, Ext, Kind, Row};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How often the folders are checked for changes.
const WATCH_SECS: u64 = 3;

pub struct ExtPage {
    pub env: Env,
    pub dirs: Dirs,
    pub loaded: Vec<Loaded>,
    /// settings.json at the last load (the user's reviews).
    pub settings: Value,
    /// A value row's read: None while it runs; Ok(None) when the backend has no value.
    pub values: HashMap<&'static str, Option<Result<Option<Value>, String>>>,
    /// A status row's last line and when it was read.
    pub status: HashMap<&'static str, (Instant, Result<String, String>)>,
    pub status_busy: HashSet<&'static str>,
    /// The text row being typed and its buffer.
    pub edit: Option<(&'static str, String)>,
    /// The section to scroll to when INSTALLED opens from a search hit.
    pub focus: Option<String>,
    sig: Vec<(std::path::PathBuf, u64, Option<std::time::SystemTime>)>,
    watch: Option<Task<()>>,
}

impl Default for ExtPage {
    fn default() -> Self {
        let env = Env::current();
        let dirs = Dirs::current(&env.home);
        ExtPage {
            env,
            dirs,
            loaded: Vec::new(),
            settings: Value::Null,
            values: HashMap::new(),
            status: HashMap::new(),
            status_busy: HashSet::new(),
            edit: None,
            focus: None,
            sig: Vec::new(),
            watch: None,
        }
    }
}

/// The row id for a section's row (interned: each distinct id is allocated once per process).
pub fn rid(section: &str, key: &str) -> &'static str {
    static IDS: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let s = format!("x:{section}:{key}");
    let mut ids = IDS.lock().unwrap_or_else(|e| e.into_inner());
    let set = ids.get_or_insert_with(HashSet::new);
    if let Some(found) = set.get(s.as_str()) {
        return found;
    }
    let leaked: &'static str = Box::leak(s.into_boxed_str());
    set.insert(leaked);
    leaked
}

/// (section, key) of an extension row id.
pub fn split(id: &str) -> Option<(&str, &str)> {
    id.strip_prefix("x:")?.split_once(':')
}

fn tr() -> bool {
    i18n::lang() == i18n::Lang::Tr
}

/// A row's value as words ("80 %", "auto").
fn shown(row: &Row, v: &Value) -> String {
    let t = backend::text_of(v);
    match &row.kind {
        Kind::Number { suffix, .. } if !suffix.is_empty() => format!("{t} {suffix}"),
        _ => t,
    }
}

impl ExtPage {
    /// Valid sections, in load order.
    pub fn valid(&self) -> impl Iterator<Item = &Ext> {
        self.loaded.iter().filter_map(|l| l.ext.as_ref().ok())
    }

    pub fn find(&self, section: &str) -> Option<&Loaded> {
        // A user file that collides with a system one is an error entry; the system one wins.
        self.loaded.iter().find(|l| l.id == section && l.ext.is_ok())
    }

    /// The section may run: valid, and system or reviewed.
    pub fn usable(&self, l: &Loaded) -> bool {
        l.ext.is_ok() && !l.needs_review(&self.settings)
    }

    pub fn row(&self, id: &str) -> Option<(&Loaded, &Row)> {
        let (s, k) = split(id)?;
        let l = self.find(s)?;
        Some((l, l.ext.as_ref().ok()?.row(k)?))
    }

    pub fn waiting(&self) -> usize {
        self.loaded.iter().filter(|l| l.ext.is_ok() && l.needs_review(&self.settings)).count()
    }
}

impl Settings {
    /// Loads both folders and the reviews, then the values of the sections that may run.
    pub fn load_ext(&mut self, cx: &mut Context<Self>) {
        let (dirs, env) = (self.ext.dirs.clone(), self.ext.env.clone());
        self.bg(
            cx,
            move || (store::load(&dirs, &env), sys::read_json(&sys::settings_path()).unwrap_or(Value::Null), store::signature(&dirs)),
            |this, (loaded, settings, sig), cx| {
                this.ext.loaded = loaded;
                this.ext.settings = settings;
                this.ext.sig = sig;
                this.ext.values.clear();
                this.ext.status.clear();
                this.read_ext_values(cx);
                // Once per load (search shows them too); while INSTALLED is open its poll re-reads them.
                this.refresh_status(cx);
            },
        );
        if self.ext.watch.is_none() {
            self.ext.watch = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_secs(WATCH_SECS)).await;
                let Ok(dirs) = this.update(cx, |v, _| v.ext.dirs.clone()) else { break };
                let sig = cx.background_executor().spawn(async move { store::signature(&dirs) }).await;
                if this.update(cx, |v, cx| if v.ext.sig != sig { v.load_ext(cx) }).is_err() {
                    break;
                }
            }));
        }
    }

    /// Reads every value row of the sections that may run (one background read per section).
    fn read_ext_values(&mut self, cx: &mut Context<Self>) {
        let usable: Vec<Ext> = self.ext.loaded.iter().filter(|l| self.ext.usable(l)).filter_map(|l| l.ext.clone().ok()).collect();
        for x in usable {
            let rows: Vec<(&'static str, Row)> = x.rows.iter().filter(|r| r.kind.has_value()).map(|r| (rid(&x.id, &r.key), r.clone())).collect();
            for (id, _) in &rows {
                self.ext.values.insert(id, None);
            }
            let env = self.ext.env.clone();
            self.bg(cx, move || rows.into_iter().map(|(id, r)| (id, backend::read(&r, &env))).collect::<Vec<_>>(), |this, out, _| {
                for (id, v) in out {
                    this.ext.values.insert(id, Some(v));
                }
            });
        }
    }

    /// Re-reads the status lines that are due (each at most every `every` seconds, one run at a time).
    pub fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let mut due = Vec::new();
        for l in self.ext.loaded.iter().filter(|l| self.ext.usable(l)) {
            for r in &l.ext.as_ref().expect("usable").rows {
                if let Kind::Status { every, .. } = r.kind {
                    let id = rid(&l.id, &r.key);
                    let fresh = self.ext.status.get(id).is_some_and(|(at, _)| now.duration_since(*at) < Duration::from_secs(every));
                    if !fresh && !self.ext.status_busy.contains(id) {
                        due.push((id, r.clone()));
                    }
                }
            }
        }
        for (id, row) in due {
            self.ext.status_busy.insert(id);
            let env = self.ext.env.clone();
            self.bg(cx, move || backend::status(&row, &env), move |this, r, _| {
                this.ext.status_busy.remove(id);
                this.ext.status.insert(id, (Instant::now(), r));
            });
        }
    }

    /// (label, hint, section title) of an extension row.
    pub fn ext_meta(&self, id: &str) -> Option<(String, String, String)> {
        let (l, row) = self.ext.row(id)?;
        let x = l.ext.as_ref().ok()?;
        Some((row.label.get(tr()).to_string(), row.hint.get(tr()).to_string(), x.title.get(tr()).to_string()))
    }

    pub fn ext_ctl(&self, id: &str) -> Ctl {
        let Some((l, row)) = self.ext.row(id) else { return Ctl::Hidden };
        if !self.ext.usable(l) {
            return Ctl::Off(i18n::t("ext_review_first").to_string());
        }
        let value = |v: &Option<Value>| v.clone().or_else(|| row.default.clone());
        let read = self.ext.values.get(id);
        match &row.kind {
            Kind::Info(t) => return Ctl::Info(t.get(tr()).to_string()),
            Kind::Status { .. } => {
                return match self.ext.status.get(id) {
                    None => Ctl::Loading,
                    Some((_, Ok(s))) if row.secret && !s.is_empty() => Ctl::Info("••••••••".into()),
                    Some((_, Ok(s))) => Ctl::Info(s.clone()),
                    Some((_, Err(e))) => Ctl::Off(e.clone()),
                }
            }
            Kind::Action { button, .. } => return Ctl::Action { icon: os_ui::icons::Icon::ArrowRight, label: button.get(tr()).to_string(), value: String::new(), danger: row.confirm },
            _ => {}
        }
        let v = match read {
            None | Some(None) => return Ctl::Loading,
            Some(Some(Err(e))) => return Ctl::Off(e.clone()),
            Some(Some(Ok(v))) => value(v),
        };
        match &row.kind {
            Kind::Toggle { .. } => Ctl::Toggle(v.as_ref().and_then(|v| backend::as_bool(row, v)).unwrap_or(false)),
            Kind::Choice(opts) => Ctl::Choice(opts.iter().map(|o| (o.value.clone(), o.label.get(tr()).to_string())).collect(), v.map(|v| backend::text_of(&v)).unwrap_or_default()),
            Kind::Number { min, max, step, .. } => {
                let n = v.as_ref().and_then(Value::as_f64).unwrap_or(*min).clamp(*min, *max);
                let text = v.as_ref().map(|v| shown(row, v)).unwrap_or_else(|| i18n::t("ext_not_set").to_string());
                Ctl::Level { v: n, min: *min, max: *max, step: *step, text }
            }
            _ => Ctl::Text { value: v.map(|v| backend::text_of(&v)).unwrap_or_default(), masked: row.secret, color: matches!(row.kind, Kind::Color) },
        }
    }

    pub fn ext_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        let Some((l, row)) = self.ext.row(id) else { return };
        if !self.ext.usable(l) {
            return;
        }
        let row = row.clone();
        let env = self.ext.env.clone();
        if let Val::Press = v {
            let ok_msg = Some(i18n::t("ext_done").to_string());
            self.bg(cx, move || backend::action(&row, &env), move |this, r, _| {
                this.row_msg = Some((id, r.map(|out| if out.is_empty() { ok_msg.unwrap_or_default() } else { out })));
            });
            return;
        }
        if row.confirm && !self.confirm(id) {
            self.row_msg = Some((id, Ok(i18n::t("ext_press_again").to_string())));
            return;
        }
        let input = match v {
            Val::Bool(b) => Input::Bool(b),
            Val::Num(n) => Input::Num(n),
            Val::Pick(s) => Input::Text(s),
            Val::Press => unreachable!(),
        };
        let value = match backend::check(&row, &input) {
            Ok(value) => value,
            Err(e) => {
                self.row_msg = Some((id, Err(e)));
                return;
            }
        };
        // The control shows the new value at once; the write follows (a stepped number once it rests).
        self.ext.values.insert(id, Some(Ok(Some(value.clone()))));
        let write = move |this: &mut Self, cx: &mut Context<Self>| {
            let env2 = env.clone();
            let row2 = row.clone();
            this.row_work(id, None, cx, move || backend::write(&row, &value, &env), move |this, cx| {
                this.bg(cx, move || backend::read(&row2, &env2), move |this, r, _| {
                    this.ext.values.insert(id, Some(r));
                });
            });
        };
        if matches!(input, Input::Num(_)) {
            self.debounce(id, 400, cx, write);
        } else {
            write(self, cx);
        }
    }

    /// Starts typing a text row's value (masked for secrets, which start empty).
    pub fn ext_edit(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let Some((_, row)) = self.ext.row(id) else { return };
        let secret = row.secret;
        let current = match self.ext_ctl(id) {
            Ctl::Text { value, .. } if !secret => value,
            _ => String::new(),
        };
        self.input(Field::Ext).update(cx, |i, cx| i.set_masked(secret, cx));
        self.ext.edit = Some((id, current));
        self.field = Some(Field::Ext);
    }

    pub fn save_ext_text(&mut self, cx: &mut Context<Self>) {
        let Some((id, text)) = self.ext.edit.take() else { return };
        self.field = None;
        self.ext_set(id, Val::Pick(text), cx);
    }

    pub fn close_ext_edit(&mut self) {
        self.ext.edit = None;
        self.field = None;
    }

    /// The user enabled a section: its file as it is now is reviewed.
    pub fn ext_enable(&mut self, section: String, cx: &mut Context<Self>) {
        let Some(l) = self.ext.loaded.iter().find(|l| l.id == section && !l.system) else { return };
        let digest = l.digest.clone();
        self.bg(
            cx,
            move || {
                let mut map: Map<String, Value> = sys::read_json(&sys::settings_path()).ok().and_then(|v| v[REVIEWED_KEY].as_object().cloned()).unwrap_or_default();
                map.insert(section, Value::String(digest));
                prefs::set(REVIEWED_KEY, Value::Object(map))
            },
            |this, r, cx| {
                if let Err(e) = r {
                    log::warn!("[ext] review: {e}");
                }
                this.load_ext(cx);
            },
        );
    }

    /// Removes a user (or agent) section: its file goes to the attic.
    pub fn ext_remove(&mut self, file: std::path::PathBuf, cx: &mut Context<Self>) {
        let home = self.ext.env.home.clone();
        self.bg(cx, move || store::to_attic(&home, &file, "settings section removed"), |this, r, cx| {
            if let Err(e) = r {
                log::warn!("[ext] remove: {e}");
            }
            this.load_ext(cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_ids_are_interned_and_split() {
        let a = rid("mpv", "volume");
        assert!(std::ptr::eq(a, rid("mpv", "volume")));
        assert_eq!(split(a), Some(("mpv", "volume")));
        assert_eq!(split("volume"), None);
    }

    #[test]
    fn built_in_ids_are_reserved() {
        for s in crate::catalog::SECTIONS.iter() {
            assert!(os_setext::RESERVED.contains(&s.id), "{}", s.id);
        }
    }
}
