//! Dictation, in the Sound section: on / off, the language, the speech models suggested for that
//! language and this computer (download, use, remove) and the user's own model file. The transfers
//! and the checks are in sttmodel.rs; what is suggested is os_stt::catalog.
//!
//! The settings (settings.json): "dictation_language", "dictation_model" (a catalog id or "custom")
//! and "dictation_custom" (the file). os-stt reads them for every dictation.
use super::{list_row, text_box, Ctl, Val};
use crate::sttmodel::{self, Download, Failure, State};
use crate::{i18n, prefs, sys, ui, Field, Settings};
use gpui::{div, prelude::*, px, ClickEvent, Context, Div, SharedString};
use os_stt::catalog::{self, mb, Accuracy, Family, Model, Speed, Tier};
use os_stt::{lang, model as header};
use os_ui::style;
use serde_json::json;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// What the dictation part of Settings keeps besides the preferences.
pub struct SttUi {
    /// Free bytes where the models go.
    pub free: Option<u64>,
    /// The path typed for a custom model.
    pub typed: String,
    /// The custom model is being checked.
    pub checking: bool,
    /// This computer: logical cores and memory in MiB.
    pub machine: (usize, u64),
}

impl SttUi {
    pub fn new() -> Self {
        SttUi { free: None, typed: String::new(), checking: false, machine: catalog::machine() }
    }
}

/// The i18n key of a language's name.
pub fn lang_key(code: &str) -> &'static str {
    match code {
        "en" => "dict_lang_en",
        "zh" => "dict_lang_zh",
        "hi" => "dict_lang_hi",
        "es" => "dict_lang_es",
        "fr" => "dict_lang_fr",
        "ar" => "dict_lang_ar",
        "bn" => "dict_lang_bn",
        "pt" => "dict_lang_pt",
        "ru" => "dict_lang_ru",
        "ur" => "dict_lang_ur",
        "tr" => "dict_lang_tr",
        "de" => "dict_lang_de",
        "ja" => "dict_lang_ja",
        "id" => "dict_lang_id",
        _ => "dict_auto",
    }
}

/// The language row's options: the languages, then auto-detect.
pub fn language_options() -> Vec<(String, String)> {
    lang::codes().into_iter().map(|c| (c.to_string(), i18n::t(lang_key(c)).to_string())).collect()
}

fn family_key(f: Family) -> &'static str {
    match f {
        Family::Tiny => "dict_fam_tiny",
        Family::Base => "dict_fam_base",
        Family::Small => "dict_fam_small",
        Family::Medium => "dict_fam_medium",
        Family::LargeTurbo => "dict_fam_turbo",
    }
}

/// "Small" or "Small · English only", then the size.
pub fn model_name(m: &Model) -> String {
    let name = i18n::t(family_key(m.family));
    if m.english_only {
        format!("{name} · {}", i18n::t("dict_english_only"))
    } else {
        name.to_string()
    }
}

/// Speed and accuracy in words.
pub fn model_hint(m: &Model) -> String {
    let speed = match m.speed() {
        Speed::Fastest => "dict_speed_fastest",
        Speed::Fast => "dict_speed_fast",
        Speed::Medium => "dict_speed_medium",
        Speed::Slow => "dict_speed_slow",
    };
    let accuracy = match m.accuracy() {
        Accuracy::Basic => "dict_acc_basic",
        Accuracy::Fair => "dict_acc_fair",
        Accuracy::Good => "dict_acc_good",
        Accuracy::Better => "dict_acc_better",
        Accuracy::Best => "dict_acc_best",
    };
    format!("{} · {}", i18n::t(speed), i18n::t(accuracy))
}

/// What is listed for a language: its candidates, then any downloaded model that is not among them
/// (so a model one has can always be used or removed).
pub fn listed(language: &str, installed: impl Fn(&Model) -> bool) -> Vec<&'static Model> {
    let mut list = catalog::candidates(language);
    for m in &catalog::MODELS {
        if installed(m) && !list.contains(&m) {
            list.push(m);
        }
    }
    list
}

/// Why dictation would not work in this language with an English-only model (None when it would).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mismatch {
    /// Another language than English.
    Language,
    /// Auto-detect: the model can only do English.
    Auto,
}

pub fn mismatch(language: &str, english_only: bool) -> Option<Mismatch> {
    match (english_only, language) {
        (false, _) | (true, "en") => None,
        (true, "auto") => Some(Mismatch::Auto),
        (true, _) => Some(Mismatch::Language),
    }
}

/// The model's state as words beside its key.
fn progress_text(st: State) -> Option<String> {
    match st {
        State::Downloading { done, total } => Some(format!("{}% · {} / {} MB", sttmodel::percent(done, total), mb(done), mb(total))),
        State::Verifying => Some(i18n::t("dict_verifying").to_string()),
        _ => None,
    }
}

impl Settings {
    /// The language dictation transcribes now: the setting, else the UI language.
    pub(crate) fn stt_language(&self) -> &'static str {
        let set = Some(self.prefs.dictation_language.as_str()).filter(|l| !l.is_empty());
        lang::resolve(set, i18n::lang().code())
    }

    pub(crate) fn stt_tier(&self) -> Tier {
        let (cores, ram) = self.stt.machine;
        Tier::detect(self.prefs.performance == "turbo", cores, ram)
    }

    fn custom_active(&self) -> bool {
        self.prefs.dictation_model == "custom"
    }

    /// Whether the model in use can only do English.
    fn english_only_in_use(&self) -> bool {
        if self.custom_active() {
            let typed = self.prefs.dictation_custom.as_str();
            return !typed.is_empty() && header::inspect(std::path::Path::new(typed)).is_ok_and(|i| !i.multilingual);
        }
        catalog::chosen(Some(&self.prefs.dictation_model)).english_only
    }

    pub(crate) fn load_stt_free(&mut self, cx: &mut Context<Self>) {
        let dir = catalog::models_dir(&sys::home_dir());
        self.bg(cx, move || sttmodel::free_bytes(&dir), |this, free, _| this.stt.free = free);
    }

    pub(super) fn dictation_ctl(&self, id: &str) -> Ctl {
        match id {
            "dictation" => Ctl::Toggle(self.prefs.dictation),
            "dictation_language" if !self.prefs.dictation => Ctl::Hidden,
            "dictation_language" => Ctl::Choice(language_options(), self.stt_language().to_string()),
            "dictation_models" | "dictation_custom" if !self.prefs.dictation => Ctl::Hidden,
            "dictation_models" => Ctl::Open(if self.custom_active() { i18n::t("dict_your_model").to_string() } else { model_name(catalog::chosen(Some(&self.prefs.dictation_model))) }),
            _ => Ctl::Open(String::new()),
        }
    }

    pub(super) fn dictation_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        match (id, v) {
            ("dictation", Val::Bool(on)) => {
                self.prefs.dictation = on;
                let value = json!(if on { "on" } else { "off" });
                self.row_work(id, None, cx, move || prefs::set("dictation", value), |_, _| {});
            }
            ("dictation_language", Val::Pick(code)) if lang::is_valid(&code) => {
                self.prefs.dictation_language = code.clone();
                self.row_work(id, None, cx, move || prefs::set("dictation_language", json!(code)), |_, _| {});
            }
            _ => {}
        }
    }

    pub(super) fn dictation_section(&mut self, b: &mut super::Body, cx: &mut Context<Self>) {
        // Dictation is a setting of its own: it shows even without an audio server.
        self.rows(b, Some(i18n::t("grp_dictation")), &["dictation", "dictation_language"], cx);
        if self.prefs.dictation {
            let (models, custom) = (self.models_module(cx), self.custom_module(cx));
            b.push(models);
            b.push(custom);
        }
    }

    // -- the catalog

    /// Makes a downloaded model the one dictation uses.
    fn stt_use(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.prefs.dictation_model = id.to_string();
        self.row_work("dictation_models", None, cx, move || prefs::set("dictation_model", json!(id)), |_, _| {});
    }

    fn stt_remove(&mut self, m: &'static Model, cx: &mut Context<Self>) {
        let home = sys::home_dir();
        self.row_work("dictation_models", Some(i18n::t("dict_removed").to_string()), cx, move || sttmodel::remove(&home, m), |this, cx| this.load_stt_free(cx));
    }

    /// Downloads a model (or continues a partial one) with its progress shown, and uses it when what
    /// was in use is not there.
    fn stt_download(&mut self, m: &'static Model, cx: &mut Context<Self>) {
        const ID: &str = "dictation_models";
        if self.stt_dl.is_some() {
            return;
        }
        let home = sys::home_dir();
        let dl = Arc::new(Download::new(m));
        self.stt_dl = Some(dl.clone());
        self.row_msg = None;
        // Redraw the progress while it runs.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let going = this
                .update(cx, |view, cx| {
                    cx.notify();
                    view.stt_dl.is_some()
                })
                .unwrap_or(false);
            if !going {
                break;
            }
        })
        .detach();
        let worker = dl.clone();
        let work_home = home.clone();
        self.bg(cx, move || sttmodel::download(&work_home, &worker), move |this, r, cx| {
            if this.stt_dl.as_ref().is_some_and(|d| Arc::ptr_eq(d, &dl)) {
                this.stt_dl = None;
            }
            this.load_stt_free(cx);
            this.row_msg = Some((
                ID,
                match r {
                    Ok(()) => {
                        // The first model that arrives is the one in use, unless one is chosen and there.
                        let in_use_ready = if this.custom_active() { true } else { catalog::chosen(Some(&this.prefs.dictation_model)).installed(&home) };
                        if !in_use_ready {
                            this.prefs.dictation_model = m.id.to_string();
                            this.bg(cx, move || prefs::set("dictation_model", json!(m.id)), |_, _, _| {});
                        }
                        Ok(i18n::t("dict_downloaded").to_string())
                    }
                    Err(Failure::Cancelled) => Ok(i18n::t("dict_cancelled").to_string()),
                    Err(Failure::Failed(e)) => {
                        log::warn!("[dictation] model download: {e}");
                        Err(format!("{}: {e}", i18n::t("dict_dl_failed")))
                    }
                },
            ));
        });
    }

    fn models_module(&mut self, cx: &mut Context<Self>) -> Div {
        let language = self.stt_language();
        let suggested = catalog::suggest(language, self.stt_tier());
        let home = sys::home_dir();
        let list = listed(language, |m| m.installed(&home));
        let free = self.stt.free;
        let mut module = ui::module()
            .child(ui::head(i18n::t("l_dictation_models")).when_some(free, |h, f| h.child(ui::label(i18n::tf("dict_free", sys::fmt_bytes(f))).text_color(style::faint()))))
            .child(ui::note(i18n::t("dict_models_note")));
        let warning = mismatch(language, self.english_only_in_use()).map(|w| match w {
            Mismatch::Language => i18n::tf("dict_warn_english_only", i18n::t(lang_key(language))),
            Mismatch::Auto => i18n::t("dict_warn_auto_english").to_string(),
        });
        module = module.when_some(warning, |d, w| d.child(div().font_family(style::sans()).text_size(px(12.0)).line_height(px(17.0)).text_color(style::red()).child(w))); // red: NEEDS-YOU
        for m in list {
            module = module.child(self.model_row(m, m == suggested, free, cx));
        }
        let msg = self.row_msg.as_ref().filter(|(r, _)| *r == "dictation_models").map(|(_, m)| m.clone());
        module.when_some(ui::message(&msg), |d, m| d.child(m))
    }

    fn model_row(&self, m: &'static Model, is_suggested: bool, free: Option<u64>, cx: &mut Context<Self>) -> Div {
        let home = sys::home_dir();
        let installed = m.installed(&home);
        let st = sttmodel::state(m, installed, self.stt_dl.as_deref());
        let active = !self.custom_active() && self.prefs.dictation_model == m.id;
        let have = std::fs::metadata(m.part_path(&home)).map(|p| p.len()).unwrap_or(0);
        let fits = free.is_none_or(|f| f >= sttmodel::needed(m.size, have));
        let mut hint = model_hint(m);
        if is_suggested {
            hint = format!("{} · {hint}", i18n::t("dict_suggested"));
        }
        let left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(ui::mono(format!("{} · {} MB", model_name(m), mb(m.size))).truncate().text_color(if installed || active { style::text() } else { style::muted() }))
            .child(ui::label(hint).text_color(style::faint()).truncate());
        let mut keys = div().flex().flex_none().items_center().gap(px(10.0));
        if let Some(text) = progress_text(st) {
            keys = keys.child(ui::mono(text).text_color(style::muted())).child(ui::key(SharedString::from(format!("stt-cancel-{}", m.id)), i18n::t("cancel"), false).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    if let Some(dl) = &this.stt_dl {
                        dl.cancel.store(true, Ordering::Relaxed);
                    }
                    cx.notify();
                },
            )));
        } else if installed {
            let id = m.id;
            keys = keys
                .child(if active {
                    ui::key(SharedString::from(format!("stt-use-{id}")), i18n::t("dict_in_use"), true)
                } else {
                    ui::key(SharedString::from(format!("stt-use-{id}")), i18n::t("use"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.stt_use(id, cx);
                        cx.notify();
                    }))
                })
                .child(self.armed_key(format!("stt-rm-{id}"), i18n::t("remove"), cx, move |this, cx| this.stt_remove(m, cx)));
        } else if self.stt_dl.is_some() {
            keys = keys.child(ui::key_off(SharedString::from(format!("stt-dl-{}", m.id)), i18n::t("dict_download")));
        } else if !fits {
            keys = keys
                .child(ui::label(i18n::tf("dict_needs_free", sys::fmt_bytes(sttmodel::needed(m.size, have)))).text_color(style::red())) // red: NEEDS-YOU
                .child(ui::key_off(SharedString::from(format!("stt-dl-{}", m.id)), i18n::t("dict_download")));
        } else {
            keys = keys.child(ui::key(SharedString::from(format!("stt-dl-{}", m.id)), i18n::t("dict_download"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.stt_download(m, cx);
                cx.notify();
            })));
        }
        list_row().child(left).child(keys)
    }

    // -- the user's own model

    pub(crate) fn add_custom_model(&mut self, cx: &mut Context<Self>) {
        const ID: &str = "dictation_custom";
        if self.stt.checking {
            return;
        }
        let (typed, home) = (self.stt.typed.clone(), sys::home_dir());
        self.stt.checking = true;
        self.row_msg = None;
        self.field = None;
        self.bg(
            cx,
            move || {
                let checked = sttmodel::check_custom(&typed, &home)?;
                prefs::set("dictation_custom", json!(checked.path.to_string_lossy()))?;
                prefs::set("dictation_model", json!("custom"))?;
                Ok::<_, String>(checked)
            },
            |this, r, _| {
                this.stt.checking = false;
                this.row_msg = Some((
                    ID,
                    match r {
                        Ok(c) => {
                            this.prefs.dictation_custom = c.path.to_string_lossy().into_owned();
                            this.prefs.dictation_model = "custom".into();
                            this.stt.typed.clear();
                            let how = i18n::t(if c.loaded { "dict_custom_loaded" } else { "dict_custom_header_only" });
                            Ok(i18n::tf("dict_custom_ok", format!("{}, {how}", describe(&c.info))))
                        }
                        Err(e) => Err(e),
                    },
                ));
            },
        );
    }

    fn use_custom(&mut self, cx: &mut Context<Self>) {
        self.prefs.dictation_model = "custom".into();
        self.row_work("dictation_custom", None, cx, || prefs::set("dictation_model", json!("custom")), |_, _| {});
    }

    /// Forgets the custom model (the file stays); dictation goes back to the default one when it was in use.
    fn forget_custom(&mut self, cx: &mut Context<Self>) {
        let was_active = self.custom_active();
        self.prefs.dictation_custom.clear();
        if was_active {
            self.prefs.dictation_model = catalog::DEFAULT.to_string();
        }
        self.row_work(
            "dictation_custom",
            Some(i18n::t("dict_custom_removed").to_string()),
            cx,
            move || {
                prefs::set("dictation_custom", json!(""))?;
                if was_active {
                    prefs::set("dictation_model", json!(catalog::DEFAULT))?;
                }
                Ok(())
            },
            |_, _| {},
        );
    }

    fn custom_module(&mut self, cx: &mut Context<Self>) -> Div {
        let typing = self.field == Some(Field::SttPath);
        let add = if self.stt.checking {
            ui::key_off("stt-add", i18n::t("dict_checking"))
        } else {
            ui::key("stt-add", i18n::t("dict_add_file"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.add_custom_model(cx);
                cx.notify();
            }))
        };
        let field = div().flex().items_center().gap(px(10.0)).child(
            div().flex_1().min_w_0().child(text_box("stt-path", self.input(Field::SttPath), typing).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.field = Some(Field::SttPath);
                cx.notify();
            }))),
        );
        let mut module = ui::module().child(ui::head(i18n::t("l_dictation_custom"))).child(ui::note(i18n::t("dict_custom_help"))).child(field.child(add));
        let msg = self.row_msg.as_ref().filter(|(r, _)| *r == "dictation_custom").map(|(_, m)| m.clone());
        module = module.when_some(ui::message(&msg), |d, m| d.child(m)).child(ui::label(i18n::t("dict_custom_note")).text_color(style::faint()));
        if !self.prefs.dictation_custom.is_empty() {
            let path = std::path::PathBuf::from(&self.prefs.dictation_custom);
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.prefs.dictation_custom.clone());
            let detail = match header::inspect(&path) {
                Ok(info) => ui::label(describe(&info)).text_color(style::faint()).truncate(),
                Err(e) => ui::error(e.to_string()).truncate(),
            };
            let active = self.custom_active();
            let left = div().flex_1().min_w_0().flex().flex_col().child(ui::mono(name).truncate()).child(detail);
            let use_key = if active {
                ui::key("stt-use-custom", i18n::t("dict_in_use"), true)
            } else {
                ui::key("stt-use-custom", i18n::t("use"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.use_custom(cx);
                    cx.notify();
                }))
            };
            let keys = div().flex().flex_none().items_center().gap(px(10.0)).child(use_key).child(self.armed_key("stt-rm-custom".to_string(), i18n::t("remove"), cx, |this, cx| this.forget_custom(cx)));
            module = module.child(list_row().child(left).child(keys));
        }
        module
    }
}

/// "Multilingual · small · q5_1 · 190 MB".
pub fn describe(info: &header::Info) -> String {
    let kind = i18n::t(if info.multilingual { "dict_multilingual" } else { "dict_english_only" });
    format!("{kind} · {} · {} · {} MB", info.size_name, info.quant, mb(info.bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_stt::catalog::by_id;

    #[test]
    fn every_language_has_its_name_in_both_languages() {
        for code in lang::codes() {
            let key = lang_key(code);
            assert!(i18n::has(key), "{code}");
            let (en, tr) = i18n::both(key);
            assert!(!en.is_empty() && !tr.is_empty() && en != key, "{code}");
        }
        assert_eq!(language_options().len(), 15);
        assert_eq!(language_options().last().map(|(c, _)| c.as_str()), Some("auto"));
    }

    #[test]
    fn the_list_is_the_candidates_plus_what_is_downloaded() {
        let ids = |l: Vec<&Model>| l.iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids(listed("tr", |_| false)), ["tiny-q5_1", "base-q5_1", "small-q5_1", "medium-q5_0", "large-v3-turbo-q5_0"]);
        // An English-only model one still has stays listed under another language.
        let tiny_en = by_id("tiny.en-q5_1").unwrap();
        assert_eq!(ids(listed("tr", |m| m == tiny_en)).last(), Some(&"tiny.en-q5_1"));
        assert_eq!(ids(listed("en", |m| m == tiny_en)).len(), 5);
    }

    #[test]
    fn an_english_only_model_warns_for_other_languages() {
        assert_eq!(mismatch("tr", true), Some(Mismatch::Language));
        assert_eq!(mismatch("auto", true), Some(Mismatch::Auto));
        assert_eq!((mismatch("en", true), mismatch("tr", false), mismatch("auto", false)), (None, None, None));
    }

    #[test]
    fn a_model_says_its_name_and_hints() {
        let small_en = by_id("small.en-q5_1").unwrap();
        assert_eq!(model_name(small_en), "Small · English only");
        assert_eq!(model_name(by_id("small-q5_1").unwrap()), "Small");
        assert_eq!(model_hint(by_id("tiny-q5_1").unwrap()), "Fastest · Basic accuracy");
        assert_eq!(model_hint(by_id("large-v3-turbo-q5_0").unwrap()), "Moderate speed · Best accuracy");
        let info = header::Info { bytes: 190_085_487, multilingual: true, size_name: "small", quant: "q5_1" };
        assert_eq!(describe(&info), "Multilingual · small · q5_1 · 190 MB");
    }

    #[test]
    fn progress_reads_as_percent_and_megabytes() {
        assert_eq!(progress_text(State::Downloading { done: 95_000_000, total: 190_000_000 }).as_deref(), Some("50% · 95 / 190 MB"));
        assert_eq!(progress_text(State::Verifying).as_deref(), Some("Verifying…"));
        assert_eq!(progress_text(State::Missing), None);
    }
}
