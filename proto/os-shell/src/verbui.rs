//! The Verb Launcher: the launcher's apps mode, two-handed. On the left a compact 4 × 3 keypad of pinned
//! apps, each printed with the letter that starts it (keypad.rs), a one-line readout (the selected file's
//! type and size) and the recents (recents.rs: projects, agent sessions, files; Left moves there, Enter
//! opens one); on the right a mono input over the results: an instant answer (answers.rs) when the text is
//! a sum, a conversion, a date, a time somewhere or a colour; the DO row in agent blue (what the text
//! implies: Enter runs it, Tab hands the text to the agent's input to refine); then grouped results
//! (APPS, WINDOWS, FILES, SETTINGS) that a leading verb narrows (verbs.rs). A footer prints the keys.
//!
//! Pins: right-click an app row to pin it, drag an app row onto a pad to put it there, right-click a
//! pad to empty it.
use crate::answers::{self, Answer, Kind};
use crate::findex::FileHit;
use crate::fx::Fx;
use crate::island::{slab_el, Target};
use crate::keypad;
use crate::room::dense;
use crate::launcher::{mono, Entry};
use crate::verbs::{self, Act, Group, Setting, Verb};
use crate::i18n::Sentence;
use crate::{apps, i18n, style, Shell};
use gpui::{div, img, prelude::*, px, AnyElement, Context, MouseButton, StyledImage, Window};
use os_ui::icons::{icon, tip_keys, Icon};
use std::rc::Rc;
use std::sync::Arc;

const W: f32 = 1000.0;
/// The launcher's full height (a room shorter than it is compact, room.rs).
pub(crate) const H: f32 = 620.0;
const PAD: f32 = 14.0;
const KEY: f32 = 56.0;
const KEY_GAP: f32 = 8.0;
const LEFT_W: f32 = KEY * 4.0 + KEY_GAP * 3.0;
const COL_GAP: f32 = 18.0;
const LABEL_H: f32 = 22.0;
const INPUT_H: f32 = 48.0;
const FOOT_H: f32 = 34.0;
const ROW_H: f32 = 36.0;
const HEAD_H: f32 = 26.0;
const DO_H: f32 = 48.0;
const ANS_H: f32 = 64.0;
const LIST_GAP: f32 = 8.0;
/// The readout under the pads: one line.
const READOUT_H: f32 = 32.0;
/// A recent's row, and the gap between the left column's parts.
const REC_H: f32 = 28.0;
const LEFT_GAP: f32 = 10.0;

/// Rows a group lists at most (a verb that narrows to one group lists more of it).
fn cap(g: Group, alone: bool) -> usize {
    match (g, alone) {
        (_, true) => 12,
        (Group::Apps, _) => 4,
        (Group::Windows, _) => 5,
        (Group::Files, _) => 4,
        (Group::People, _) => 3,
        (Group::Settings, _) => 3,
    }
}

/// One result.
#[derive(Clone)]
pub(crate) enum Item {
    App(Arc<Entry>),
    Window(apps::OpenWindow),
    File(FileHit),
    Setting(&'static Setting),
}

impl Item {
    fn name(&self) -> String {
        match self {
            Item::App(e) => e.name.clone(),
            Item::Window(w) => if w.title.trim().is_empty() { w.class.clone() } else { w.title.clone() },
            Item::File(f) => f.name.clone(),
            Item::Setting(s) => i18n::t(s.key).to_string(),
        }
    }

    /// The faint text on the right of the row.
    fn detail(&self) -> String {
        match self {
            Item::App(e) => e.generic.clone(),
            Item::Window(w) => w.class.clone(),
            Item::File(f) => crate::mention::display_path(f.path.parent().unwrap_or(&f.path), &crate::home_dir()),
            Item::Setting(_) => i18n::t("verb_settings_app").to_string(),
        }
    }

    /// What the agent is told the action is about.
    fn context(&self) -> String {
        match self {
            Item::App(e) => format!("app {} ({})", e.name, e.id),
            Item::Window(w) => format!("window {:?} of class {} (Hyprland address {})", w.title, w.class, w.address),
            Item::File(f) => format!("{} {}", if f.dir { "folder" } else { "file" }, f.path.display()),
            Item::Setting(s) => format!("settings page {} (os-settings {})", i18n::t(s.key), s.id),
        }
    }
}

/// What the DO row runs.
#[derive(Clone)]
enum DoRun {
    /// Opens the agent's input (an empty query).
    Ask,
    /// Opens a result here.
    Open(Item),
    /// Sends an action request to the agent.
    Agent(String),
}

#[derive(Clone)]
struct DoLine {
    label: String,
    /// The faint tag on the right: AGENT or the group the result comes from.
    tag: String,
    run: DoRun,
}

#[derive(Clone)]
enum Row {
    Answer(Answer),
    Do(DoLine),
    Item(Item),
    /// Opens the all-apps list: every app (an empty query) or every match, this many.
    AllApps(usize),
}

/// The right column's rows for one query: selectable rows in order, the headers before some of them,
/// and each row's top and height in the list.
pub(crate) struct View {
    rows: Vec<Row>,
    heads: Vec<(usize, Group, usize)>,
    ys: Vec<(f32, f32)>,
    verb: Option<&'static Verb>,
}

impl View {
    pub fn len(&self) -> usize {
        self.rows.len()
    }
}

fn row_h(r: &Row) -> f32 {
    match r {
        Row::Answer(_) => dense(ANS_H),
        Row::Do(_) => dense(DO_H),
        Row::Item(_) | Row::AllApps(_) => dense(ROW_H),
    }
}

/// How well a lowercased query matches a lowercased name and its other words.
fn score(q: &str, name: &str, hay: &str) -> Option<i32> {
    if q.is_empty() {
        return Some(0);
    }
    if name.starts_with(q) {
        return Some(1000);
    }
    if name.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q)) {
        return Some(800);
    }
    if name.contains(q) {
        return Some(600);
    }
    if hay.split_whitespace().any(|w| w.starts_with(q)) {
        return Some(400);
    }
    (q.chars().count() >= 3).then(|| crate::launcher::subsequence(q, name).map(|g| 300 - g.min(250) as i32)).flatten()
}

/// The ink that reads on an agent-blue fill (the Signal theme's agent is a light cyan).
fn on_agent() -> gpui::Rgba {
    let c = style::tokens().agent;
    let (r, g, b) = (((c >> 16) & 0xff) as f32, ((c >> 8) & 0xff) as f32, (c & 0xff) as f32);
    if 0.2126 * r + 0.7152 * g + 0.0722 * b > 150.0 {
        style::accent_ink()
    } else {
        gpui::rgb(0xFFFFFF)
    }
}

impl Shell {
    /// The Verb Launcher's height: up to 620, less on a short screen (the room above the dock, room.rs).
    fn verb_h(&self) -> f32 {
        H.min(self.stand_h(false))
    }

    pub(crate) fn verb_target(&self, vw: f32) -> Target {
        Target::new((vw - 80.0).min(W), self.verb_h(), style::RADIUS_PANEL)
    }

    /// The list's height: the panel less the input, the chips' strip and the footer.
    fn list_budget(&self) -> f32 {
        self.verb_h() - dense(PAD) * 2.0 - dense(FOOT_H) - dense(INPUT_H) - dense(LIST_GAP) - self.island.launcher.strip_h()
    }

    /// The rows for the current query (cached until the query, the budget or the sources change).
    pub(crate) fn verb_view(&self) -> Rc<View> {
        let l = &self.island.launcher;
        let budget = self.list_budget();
        let key = format!("{}\u{1}{}\u{1}{}\u{1}{}", l.query.text(), budget, l.files.generation(), l.entries_len());
        if let Some((k, v)) = l.view_cache.borrow().as_ref() {
            if *k == key {
                return v.clone();
            }
        }
        let view = Rc::new(self.build_view(budget));
        *l.view_cache.borrow_mut() = Some((key, view.clone()));
        view
    }

    fn build_view(&self, budget: f32) -> View {
        let l = &self.island.launcher;
        let query = l.query.text().trim().to_string();
        // The untrimmed end keeps "open " a verb with nothing after it yet.
        let (verb, rest) = verbs::parse(l.query.text().trim_start());
        let q = i18n::lower(rest.trim());
        let answer = if verb.is_none() { answers::answer(&query, chrono::Local::now().fixed_offset()) } else { None };
        let groups = verbs::groups(verb, false);
        let alone = groups.len() == 1;
        // Every group's candidates, best first; how many apps there are in all.
        let mut found: Vec<(Group, Vec<Item>)> = Vec::new();
        let mut apps_total = 0;
        for g in groups {
            let items: Vec<Item> = match g {
                Group::Apps => {
                    let all = l.rank_apps(&q, crate::launcher::MAX_MATCHES);
                    apps_total = if q.is_empty() { l.entries_len() } else { all.len() };
                    all.into_iter().take(cap(g, alone)).map(Item::App).collect()
                }
                Group::Windows => {
                    let mut ws: Vec<(i32, &apps::OpenWindow)> =
                        l.windows.iter().filter_map(|w| Some((score(&q, &i18n::lower(&w.title), &i18n::lower(&w.class))?, w))).collect();
                    ws.sort_by_key(|(s, w)| (-s, w.focus));
                    ws.into_iter().take(cap(g, alone)).map(|(_, w)| Item::Window(w.clone())).collect()
                }
                Group::Files => {
                    // An empty query lists recent files only without a verb; under one it lists none
                    // until there is something to look for.
                    if q.is_empty() && verb.is_some() {
                        Vec::new()
                    } else {
                        let keep = |p: &std::path::Path, dir: bool| verbs::takes_file(verb, p, dir);
                        let mut hits = l.files.search(&q, cap(g, alone), keep);
                        // "mail deniz the ci log": the file is named by the last words, so shorter
                        // tails are tried until one finds something.
                        let words: Vec<&str> = q.split_whitespace().collect();
                        for start in 1..words.len() {
                            if !hits.is_empty() {
                                break;
                            }
                            hits = l.files.search(&words[start..].join(" "), cap(g, alone), keep);
                        }
                        hits.into_iter().map(Item::File).collect()
                    }
                }
                Group::Settings if q.is_empty() && verb.is_none() => Vec::new(),
                Group::Settings => {
                    let mut ss: Vec<(i32, &'static Setting)> =
                        verbs::SETTINGS.iter().filter_map(|s| Some((score(&q, &i18n::lower(i18n::t(s.key)), s.words)?, s))).collect();
                    ss.sort_by_key(|(s, _)| -s);
                    ss.into_iter().take(cap(g, alone)).map(|(_, s)| Item::Setting(s)).collect()
                }
                Group::People => Vec::new(),
            };
            if !items.is_empty() {
                found.push((g, items));
            }
        }
        let do_line = self.do_line(&query, verb, rest.trim(), &q, &found);
        let mut rows = Vec::new();
        let mut ys = Vec::new();
        let mut heads = Vec::new();
        let mut y = 0.0;
        let mut push = |rows: &mut Vec<Row>, r: Row, y: &mut f32| {
            let h = row_h(&r);
            ys.push((*y, h));
            *y += h;
            rows.push(r);
        };
        if let Some(a) = answer {
            push(&mut rows, Row::Answer(a), &mut y);
            y += 4.0;
        }
        push(&mut rows, Row::Do(do_line), &mut y);
        y += 6.0;
        for (g, items) in found {
            if y + dense(HEAD_H) + dense(ROW_H) > budget {
                break;
            }
            let fit = ((budget - y - dense(HEAD_H)) / dense(ROW_H)).floor().max(0.0) as usize;
            let shown = items.len().min(fit);
            let total = if g == Group::Apps { apps_total } else { items.len() };
            heads.push((rows.len(), g, total));
            y += dense(HEAD_H);
            for it in items.into_iter().take(fit) {
                push(&mut rows, Row::Item(it), &mut y);
            }
            // More apps than listed: a row opens them all.
            if g == Group::Apps && total > shown && y + dense(ROW_H) <= budget {
                push(&mut rows, Row::AllApps(total), &mut y);
            }
        }
        View { rows, heads, ys, verb }
    }

    /// The action the text implies.
    fn do_line(&self, query: &str, verb: Option<&'static Verb>, rest: &str, q: &str, found: &[(Group, Vec<Item>)]) -> DoLine {
        let agent_tag = i18n::t("agent").to_string();
        if query.is_empty() {
            return DoLine { label: i18n::t("launcher_ask_empty").to_string(), tag: agent_tag, run: DoRun::Ask };
        }
        let top = found.first().and_then(|(g, items)| Some((*g, items.first()?.clone())));
        let ask = |label: String, ctx: Option<&Item>| DoLine {
            label,
            tag: agent_tag.clone(),
            run: DoRun::Agent(action_prompt(query, ctx)),
        };
        match verb {
            Some(v) if v.act == Act::Open => match top {
                Some((g, item)) if !rest.is_empty() => DoLine { label: i18n::tf(v.do_key, item.name()), tag: i18n::t(g.title_key()).to_string(), run: DoRun::Open(item) },
                _ => ask(i18n::tf("verb_do_agent", query), None),
            },
            Some(_) => {
                // The user's own words, with what they point at.
                let mut label = capitalise(query);
                let target = top.as_ref().filter(|_| !rest.is_empty()).map(|(_, it)| it);
                if let Some(it) = target {
                    label.push_str(" · ");
                    label.push_str(&it.name());
                }
                ask(label, target)
            }
            None => {
                // A plain name: an app (or a settings page) that starts with it opens.
                let strong = found.iter().find_map(|(g, items)| match items.first()? {
                    it @ Item::App(e) if e.strong(q) => Some((*g, it.clone())),
                    it @ Item::Setting(s) if i18n::lower(i18n::t(s.key)).starts_with(q) => Some((*g, it.clone())),
                    _ => None,
                });
                match strong {
                    Some((g, item)) => DoLine { label: i18n::tf("verb_do_open", item.name()), tag: i18n::t(g.title_key()).to_string(), run: DoRun::Open(item) },
                    None => ask(i18n::tf("verb_do_agent", query), None),
                }
            }
        }
    }

    /// Opens the launcher's apps mode: the files index, the pins and the open windows.
    pub(crate) fn verb_open(&mut self) {
        let windows = self.running.switch_list();
        let recents = crate::recents::load(self.recent_sessions(), crate::launcher::recents_cleared());
        let l = &mut self.island.launcher;
        l.files.refresh();
        l.load_pins();
        l.windows = windows;
        l.recents = recents;
        l.recent_sel = None;
        l.view_cache.take();
    }

    /// How many recents fit under the pads and the readout.
    fn recents_fit(&self) -> usize {
        let left_h = self.verb_h() - dense(PAD) - dense(FOOT_H);
        let fixed = dense(LABEL_H) * 2.0 + dense(KEY) * 3.0 + dense(KEY_GAP) * 2.0 + dense(READOUT_H) + dense(LEFT_GAP) * 4.0;
        (((left_h - fixed) / dense(REC_H)).floor().max(0.0) as usize).min(self.island.launcher.recents.len())
    }

    /// Enter (or a click) on recent `i`: a project opens in Files, a session loads into the conversation,
    /// a file opens in its app.
    fn open_recent(&mut self, i: usize) {
        let Some(r) = self.island.launcher.recents.get(i).cloned() else { return };
        self.close_launcher();
        self.fx(Fx::MenuSelect, None);
        match r.kind {
            crate::recents::Kind::Project => apps::spawn(&format!("os-files {}", crate::launcher::quote(&r.target))),
            crate::recents::Kind::Session => {
                self.open_session(r.target);
            }
            crate::recents::Kind::File => apps::spawn(&format!("xdg-open {}", crate::launcher::quote(&r.target))),
        }
    }

    /// Alt+a pad letter: starts that pad's pin. Plain letters always type, so a query is never
    /// swallowed by its first letter.
    pub(crate) fn verb_pad_key(&mut self, key: &str) {
        if let Some(pad) = keypad::pad_of(&key.to_ascii_lowercase()) {
            self.launch_pad(pad);
        }
    }

    /// Clears the recents (the key in their header, or Delete on them).
    fn clear_recents(&mut self) {
        self.island.launcher.clear_recents();
        self.fx(Fx::KeyBack, None);
        self.show_caption(i18n::t("verb_recents_cleared"), "", false, 1.5);
    }

    /// Rows of the all-apps list in view: the list's height less its header.
    fn apps_visible(&self) -> usize {
        ((self.list_budget() - dense(HEAD_H)) / dense(ROW_H)).floor().max(1.0) as usize
    }

    /// Starts app `k` of the all-apps list.
    fn launch_listed(&mut self, k: usize) {
        let Some(e) = self.island.launcher.all_apps_list().get(k).cloned() else { return };
        self.close_launcher();
        self.fx(Fx::MenuSelect, None);
        self.island.launcher.launch(&e);
    }

    /// Opens or leaves the all-apps list (Tab on an empty query, its row, the key in the input line).
    fn toggle_all_apps(&mut self) {
        let on = !self.island.launcher.all_apps;
        self.island.launcher.show_all_apps(on);
        self.fx(if on { Fx::MenuOpen } else { Fx::KeyBack }, None);
    }

    /// Keys in the all-apps list: the arrows and the page keys move (the list scrolls with them), Enter
    /// starts the app, typing narrows the list; Esc, Left, Tab or Backspace on an empty query go back.
    fn all_apps_key(&mut self, key: &str, typed: Option<&str>, m: &gpui::Modifiers, cx: &mut Context<Self>) {
        let plain = crate::field::plain(m);
        let n = self.island.launcher.all_apps_list().len();
        let vis = self.apps_visible();
        let l = &mut self.island.launcher;
        let sel = l.sel.min(n.saturating_sub(1));
        let last = n.saturating_sub(1);
        let to = match key {
            "escape" | "tab" => return self.toggle_all_apps(),
            "left" if plain && l.query.caret() == 0 => return self.toggle_all_apps(),
            "enter" => return self.launch_listed(sel),
            "backspace" if l.query.is_empty() => return self.toggle_all_apps(),
            "up" => {
                if sel == 0 {
                    last
                } else {
                    sel - 1
                }
            }
            "down" => {
                if sel >= last {
                    0
                } else {
                    sel + 1
                }
            }
            "pageup" => sel.saturating_sub(vis),
            "pagedown" => (sel + vis).min(last),
            "home" if plain => 0,
            "end" if plain => last,
            _ => {
                if crate::field::key(&mut l.query, key, typed, m, cx) != os_ui::keyfield::Keyed::Changed {
                    return;
                }
                self.fx(crate::launcher::key_fx(key), None);
                0
            }
        };
        // The list may have changed with the query: the selection is kept in view of the new one.
        let n = self.island.launcher.all_apps_list().len();
        let l = &mut self.island.launcher;
        l.sel = to;
        l.apps_top = crate::launcher::keep_in_view(to, l.apps_top, vis, n);
    }

    /// Keys in the apps mode.
    pub(crate) fn verb_key(&mut self, key: &str, typed: Option<&str>, m: &gpui::Modifiers, cx: &mut Context<Self>) {
        if self.island.launcher.all_apps {
            return self.all_apps_key(key, typed, m, cx);
        }
        let plain = crate::field::plain(m);
        let fit = self.recents_fit();
        // On the recents: up and down move there, Enter opens, Delete clears them all, Right goes back to
        // the results; a typed letter goes back too and types.
        if let Some(r) = self.island.launcher.recent_sel {
            let r = r.min(fit.saturating_sub(1));
            match key {
                "escape" => return self.close_launcher(),
                "enter" => return self.open_recent(r),
                "delete" => return self.clear_recents(),
                "left" => return,
                "right" => {
                    self.island.launcher.recent_sel = None;
                    return;
                }
                k => match crate::recents::step(r, k, fit) {
                    Some(next) => {
                        self.island.launcher.recent_sel = Some(next);
                        return;
                    }
                    None => self.island.launcher.recent_sel = None,
                },
            }
        }
        let rows = self.verb_view().len().max(1);
        let l = &mut self.island.launcher;
        let sel = l.sel.min(rows - 1);
        match key {
            "escape" => self.close_launcher(),
            "left" if fit > 0 && plain && l.query.caret() == 0 => l.recent_sel = Some(0),
            "enter" => self.verb_activate(sel, cx),
            // Tab: all the apps on an empty query, the agent refining the text otherwise.
            "tab" if l.query.text().trim().is_empty() => self.toggle_all_apps(),
            "tab" => self.verb_refine(cx),
            "up" => l.sel = (sel + rows - 1) % rows,
            "down" => l.sel = (sel + 1) % rows,
            _ => {
                if crate::field::key(&mut l.query, key, typed, m, cx) == os_ui::keyfield::Keyed::Changed {
                    l.sel = 0;
                    self.fx(crate::launcher::key_fx(key), None);
                }
            }
        }
    }

    /// Starts the app pinned on a pad. False when the pad is empty (or its app is gone).
    pub(crate) fn launch_pad(&mut self, pad: usize) -> bool {
        let Some(e) = self.island.launcher.pin_entry(pad) else { return false };
        self.close_launcher();
        self.fx(Fx::MenuSelect, None);
        self.island.launcher.launch(&e);
        true
    }

    /// Tab: the text goes to the agent's input to refine.
    fn verb_refine(&mut self, cx: &mut Context<Self>) {
        let text = self.island.launcher.query.text().trim().to_string();
        self.close_launcher();
        self.open_input();
        if !text.is_empty() {
            self.with_input(cx, move |input, window, cx| input.set_text(text, window, cx));
        }
    }

    /// Enter (or a click) on row `i`.
    pub(crate) fn verb_activate(&mut self, i: usize, cx: &mut Context<Self>) {
        let view = self.verb_view();
        let Some(row) = view.rows.get(i).cloned() else { return };
        if let Row::AllApps(_) = row {
            return self.toggle_all_apps();
        }
        let query = self.island.launcher.query.text().trim().to_string();
        let verb = view.verb;
        self.close_launcher();
        self.fx(Fx::MenuSelect, None);
        match row {
            Row::Answer(a) => {
                apps::spawn(&format!("wl-copy -- {}", crate::launcher::quote(&a.copy)));
                self.show_caption(i18n::t("copied"), &a.copy, false, 1.5);
            }
            Row::Do(d) => match d.run {
                DoRun::Ask => self.open_input(),
                DoRun::Open(item) => self.open_item(item),
                DoRun::Agent(prompt) => self.user_prompt(prompt),
            },
            Row::Item(item) if verb.map_or(false, |v| v.act == Act::Agent) => self.user_prompt(action_prompt(&query, Some(&item))),
            Row::Item(item) => self.open_item(item),
            Row::AllApps(_) => {}
        }
        let _ = cx;
    }

    fn open_item(&mut self, item: Item) {
        match item {
            Item::App(e) => self.island.launcher.launch(&e),
            Item::Window(w) => w.raise(),
            Item::File(f) => apps::spawn(&format!("xdg-open {}", crate::launcher::quote(&f.path.to_string_lossy()))),
            Item::Setting(s) => apps::spawn(&format!("os-settings {}", s.id)),
        }
    }

    /// Right-click on an app row: pins it on the first empty pad.
    fn pin_app(&mut self, id: &str) {
        let l = &mut self.island.launcher;
        match l.pins.pin(id) {
            Some(pad) => {
                l.save_pins();
                self.fx(Fx::MenuSelect, None);
                self.show_caption(i18n::t("verb_pinned"), &keypad::letter(pad).to_string(), false, 1.5);
            }
            None => self.show_caption(i18n::t("verb_pads_full"), "", false, 1.8),
        }
    }

    /// The Verb Launcher.
    pub(crate) fn render_verb(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let view = self.verb_view();
        let all = self.island.launcher.all_apps;
        let (apps_n, vis) = (self.island.launcher.all_apps_list().len(), self.apps_visible());
        let rows = if all { apps_n.max(1) } else { view.len().max(1) };
        let l = &mut self.island.launcher;
        l.sel = l.sel.min(rows - 1);
        let sel = l.sel;
        l.apps_top = l.apps_top.min(apps_n.saturating_sub(vis));
        let top = l.apps_top;
        // The slab marks result rows (the answer and DO rows mark themselves), or the all-apps row in
        // view.
        let on_recents = l.recent_sel.is_some();
        let strip_h = l.strip_h();
        let list_top = dense(INPUT_H) + strip_h + dense(LIST_GAP);
        let (slab_row, slab_y, rh) = if all {
            let shown = apps_n > 0 && sel >= top && sel < top + vis;
            (shown.then_some(sel), list_top + dense(HEAD_H) + sel.saturating_sub(top) as f32 * dense(ROW_H), dense(ROW_H))
        } else {
            let (ry, rh) = view.ys.get(sel).copied().unwrap_or((0.0, dense(ROW_H)));
            ((matches!(view.rows.get(sel), Some(Row::Item(_) | Row::AllApps(_))) && !on_recents).then_some(sel), list_top + ry, rh)
        };
        if l.slab.to(slab_row, slab_y) {
            self.island.wake();
        }
        let slab_y = self.island.launcher.slab.y();
        // The readout follows the results only (an all-apps row has none).
        let left = self.render_pads(&view, if all { usize::MAX } else { sel }, cx);
        let list = if all {
            self.render_all_apps(sel, top, vis, cx)
        } else {
            // On the recents no result row is marked.
            self.render_verb_rows(&view, if on_recents { usize::MAX } else { sel }, cx)
        };
        let right = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .flex()
            .flex_col()
            .when(slab_row.is_some(), |d| d.child(slab_el(0.0, 0.0, slab_y, rh)))
            .child(self.render_verb_input(&view, cx))
            .when(strip_h > 0.0, |d| d.child(self.render_chips(cx)))
            .child(div().h(px(dense(LIST_GAP))))
            .child(list);
        let empty = self.island.launcher.query.text().trim().is_empty();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().p(px(dense(PAD))).pb(px(0.0)).flex().gap(px(dense(COL_GAP))).child(left).child(right))
            .child(render_footer(all, empty))
            .into_any_element()
    }

    /// The all-apps list: a header with the count, then the rows in view (the wheel scrolls them).
    fn render_all_apps(&self, sel: usize, top: usize, vis: usize, cx: &mut Context<Self>) -> AnyElement {
        let l = &self.island.launcher;
        let list = l.all_apps_list();
        let title = if l.query.text().trim().is_empty() { "verb_all_apps" } else { "verb_all_matching" };
        let head = div()
            .h(px(dense(HEAD_H)))
            .flex_none()
            .px(px(12.0))
            .flex()
            .items_end()
            .pb(px(5.0))
            .gap(px(8.0))
            .child(mono(10.0, style::faint(), i18n::t(title).to_string()))
            .child(div().flex_1().h(px(1.0)).mb(px(4.0)).bg(style::edge()))
            .child(mono(10.0, style::faint(), list.len().to_string()));
        let mut rows = div()
            .id("all-apps")
            .flex()
            .flex_col()
            .on_scroll(cx.listener(move |this, e: &gpui::ScrollEvent, _w, cx| {
                let n = this.island.launcher.all_apps_list().len();
                let vis = this.apps_visible();
                let l = &mut this.island.launcher;
                // dy > 0 is towards the top; whole rows move, the rest waits for the next step.
                l.wheel_rest -= f32::from(e.delta.pixel_delta(px(dense(ROW_H))).y);
                let steps = (l.wheel_rest / dense(ROW_H)).trunc();
                l.wheel_rest -= steps * dense(ROW_H);
                l.apps_top = crate::launcher::scrolled(l.apps_top, steps as i32, vis, n);
                cx.stop_propagation();
                cx.notify();
            }));
        if list.is_empty() {
            rows = rows.child(
                div().h(px(dense(ROW_H))).px(px(12.0)).flex().items_center().font_family(style::sans()).text_size(px(13.0)).text_color(style::muted()).child(i18n::t("launcher_no_match")),
            );
        }
        for (k, e) in list.iter().enumerate().skip(top).take(vis) {
            rows = rows.child(self.all_app_row(k, e, k == sel, cx));
        }
        div().flex().flex_col().child(head).child(rows).into_any_element()
    }

    /// One app of the all-apps list: its icon, name and kind; hovering selects it, a click starts it,
    /// a right-click or a drag pins it like a result row.
    fn all_app_row(&self, k: usize, e: &Arc<Entry>, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let row = div()
            .id(("all-app", k))
            .h(px(dense(ROW_H)))
            .flex_none()
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                let l = &mut this.island.launcher;
                if *hovered && (l.sel != k || l.recent_sel.is_some()) {
                    l.sel = k;
                    l.recent_sel = None;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _e, _w, cx| {
                this.launch_listed(k);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(div().flex_none().size(px(22.0)).flex().items_center().justify_center().child(app_icon(e, 20.0)))
            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(e.name.clone()))
            .child(div().flex_none().max_w(px(220.0)).truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(e.generic.clone()));
        let mut row = self.pinnable(row, e, cx);
        if on {
            row = row.child(mono(11.0, style::muted(), "⏎".into()));
        }
        row.into_any_element()
    }

    /// An app row's pinning: dragged onto a pad, or right-clicked onto the first empty one; its pad's
    /// letter when it has one.
    fn pinnable(&self, row: gpui::Stateful<gpui::Div>, e: &Entry, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let (id, name, icon_path) = (e.id.clone(), e.name.clone(), e.icon.clone());
        let pin_id = e.id.clone();
        let mut row = row.on_drag(PinDrag { id, name, icon: icon_path }, |d: &PinDrag, _offset, _w, cx| cx.new(|_| d.clone())).on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, _e, _w, cx| {
                this.pin_app(&pin_id);
                cx.stop_propagation();
                cx.notify();
            }),
        );
        if let Some(pad) = self.island.launcher.pins.pad_of_id(&e.id).filter(|_| self.island.launcher.pins.saved) {
            row = row.child(mono(9.0, style::faint(), format!("[{}]", keypad::letter(pad))));
        }
        row
    }

    /// The "all apps" row under the APPS results.
    fn all_apps_row(&self, i: usize, total: usize, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let label = if self.island.launcher.query.text().trim().is_empty() { "verb_all_apps" } else { "verb_all_matching" };
        self.verb_row(i, dense(ROW_H), cx)
            .child(div().flex_none().size(px(22.0)).flex().items_center().justify_center().child(icon(Icon::Grid, 16.0, style::muted())))
            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::muted()).child(i18n::t(label)))
            .child(mono(10.0, style::faint(), total.to_string()))
            .when(on, |r| r.child(mono(11.0, style::muted(), "⏎".into())))
            .into_any_element()
    }

    fn render_verb_input(&self, view: &View, cx: &mut Context<Self>) -> AnyElement {
        let field = &self.island.launcher.query;
        let query = field.text().to_string();
        let caret = || div().flex_none().w(px(2.0)).h(px(18.0)).bg(style::text());
        let mut line = div().h(px(dense(INPUT_H))).px(px(12.0)).flex().items_center().gap(px(10.0)).rounded(px(style::RADIUS_KEY)).bg(style::key()).border_1().border_color(style::edge());
        line = line.child(mono(13.0, style::faint(), "›".into()));
        if query.is_empty() {
            // On a narrow screen the hint gives way to the all-apps key, with an ellipsis.
            let hint = div().flex_1().min_w_0().truncate().font_family(style::mono()).text_size(px(11.0)).text_color(style::muted()).child(i18n::t("verb_placeholder").to_string());
            line = line.child(caret()).child(hint);
        } else {
            // A recognised verb is printed as a tag in the action colour, the rest as typed.
            let (verb_word, rest) = match view.verb {
                Some(_) => {
                    let t = query.trim_start();
                    let (w, r) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
                    (Some(w.to_string()), r.to_string())
                }
                None => (None, query.clone()),
            };
            let mut text = div().flex_1().min_w_0().flex().items_center().gap(px(8.0)).overflow_hidden();
            if let Some(w) = verb_word {
                text = text.child(
                    div().flex_none().h(px(22.0)).px(px(7.0)).flex().items_center().rounded(px(style::RADIUS_INDEX)).border_1().border_color(style::accent_text()).child(mono(11.0, style::accent_text(), w.sentence())),
                );
            }
            // The field from where the tag ends (all of it without a verb), caret and selection drawn.
            let from = query.len() - rest.trim_start().len();
            text = text.child(crate::field::view_from(field, from, style::mono(), 15.0, style::text(), Some(caret().into_any_element())));
            line = line.child(text);
        }
        if let Some(v) = view.verb {
            line = line.child(mono(9.0, style::faint(), v.id.sentence()));
        }
        // The all-apps key: lit while the list is shown (a press goes back).
        let on = self.island.launcher.all_apps;
        let all = div()
            .id("all-apps-key")
            .flex_none()
            .size(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(style::RADIUS_INDEX))
            .cursor_pointer()
            .when(on, |d| d.bg(style::key_hover()))
            .hover(|s| s.bg(style::key_hover()))
            .tooltip(tip_keys(i18n::t("verb_all_apps"), "TAB"))
            .child(icon(Icon::Grid, 14.0, if on { style::text() } else { style::faint() }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.toggle_all_apps();
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        line.child(all).into_any_element()
    }

    fn render_verb_rows(&self, view: &View, sel: usize, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col().relative();
        for (i, row) in view.rows.iter().enumerate() {
            if let Some((_, g, total)) = view.heads.iter().find(|(at, _, _)| *at == i) {
                list = list.child(
                    div()
                        .h(px(dense(HEAD_H)))
                        .px(px(12.0))
                        .flex()
                        .items_end()
                        .pb(px(5.0))
                        .gap(px(8.0))
                        .child(mono(10.0, style::faint(), i18n::t(g.title_key()).to_string()))
                        .child(div().flex_1().h(px(1.0)).mb(px(4.0)).bg(style::edge()))
                        .child(mono(10.0, style::faint(), total.to_string())),
                );
            }
            let on = i == sel;
            let el = match row {
                Row::Answer(a) => self.answer_row(i, a, on, cx),
                Row::Do(d) => self.do_row(i, d, on, cx),
                Row::Item(it) => self.item_row(i, it, on, cx),
                Row::AllApps(total) => self.all_apps_row(i, *total, on, cx),
            };
            list = list.child(el);
            if matches!(row, Row::Answer(_)) {
                list = list.child(div().h(px(4.0)));
            }
            if matches!(row, Row::Do(_)) {
                list = list.child(div().h(px(6.0)));
            }
        }
        list.into_any_element()
    }

    /// Hovering selects a row; a click activates it.
    fn verb_row(&self, i: usize, h: f32, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        div()
            .id(("verb", i))
            .h(px(h))
            .flex_none()
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                let l = &mut this.island.launcher;
                if *hovered && (l.sel != i || l.recent_sel.is_some()) {
                    l.sel = i;
                    l.recent_sel = None;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _e, _w, cx| {
                this.verb_activate(i, cx);
                cx.stop_propagation();
                cx.notify();
            }))
    }

    fn answer_row(&self, i: usize, a: &Answer, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let kind = match a.kind {
            Kind::Math => "ans_k_math",
            Kind::Unit => "ans_k_unit",
            Kind::Date => "ans_k_date",
            Kind::Zone => "ans_k_zone",
            Kind::Colour => "ans_k_colour",
        };
        let mut row = self.verb_row(i, dense(ANS_H), cx).rounded(px(style::RADIUS_KEY)).border_1().border_color(if on { style::accent() } else { style::edge() }).bg(style::key());
        if let Some(c) = a.swatch {
            row = row.child(div().flex_none().size(px(40.0)).rounded(px(style::RADIUS_KEY)).border_1().border_color(style::edge()).bg(gpui::rgb(c)));
        }
        row.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(mono(10.0, style::faint(), format!("{} · {}", i18n::t(kind), a.detail)))
                .child(div().truncate().font_family(style::sans()).font_features(style::tabular()).text_size(px(26.0)).text_color(style::text()).child(a.value.clone())),
        )
        .child(key_hint("⏎", i18n::t("verb_copy"), on))
        .into_any_element()
    }

    fn do_row(&self, i: usize, d: &DoLine, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let ink = on_agent();
        self.verb_row(i, dense(DO_H), cx)
            .rounded(px(style::RADIUS_KEY))
            .bg(style::agent())
            .when(!on, |r| r.opacity(0.86))
            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(15.0)).text_color(ink).child(d.label.clone()))
            .child(mono(9.0, ink, d.tag.clone()))
            .child(mono(13.0, ink, "⏎".into()))
            .into_any_element()
    }

    fn item_row(&self, i: usize, it: &Item, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let glyph = |g: Icon| icon(g, 16.0, style::muted()).into_any_element();
        let lead = match it {
            Item::App(e) => app_icon(e, 20.0),
            Item::Window(_) => glyph(Icon::AppWindow),
            Item::File(f) if f.dir => glyph(Icon::Folder),
            Item::File(f) => glyph(file_icon(&f.path)),
            Item::Setting(s) => glyph(s.icon),
        };
        let mut row = self
            .verb_row(i, dense(ROW_H), cx)
            .child(div().flex_none().size(px(22.0)).flex().items_center().justify_center().child(lead))
            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(it.name()))
            .child(div().flex_none().max_w(px(220.0)).truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(it.detail()));
        if let Item::App(e) = it {
            row = self.pinnable(row, e, cx);
        }
        if on {
            row = row.child(mono(11.0, style::muted(), "⏎".into()));
        }
        row.into_any_element()
    }

    /// The left half: the pad, and the readout of the selected row.
    fn render_pads(&self, view: &View, sel: usize, cx: &mut Context<Self>) -> AnyElement {
        let l = &self.island.launcher;
        let mut grid = div().flex().flex_col().gap(px(dense(KEY_GAP)));
        for r in 0..keypad::PADS / keypad::COLS {
            let mut line = div().flex().gap(px(dense(KEY_GAP)));
            for c in 0..keypad::COLS {
                let pad = r * keypad::COLS + c;
                line = line.child(self.pad_key(pad, l.pin_entry(pad), cx));
            }
            grid = grid.child(line);
        }
        let label = |key: &'static str, keys: &'static str| {
            div()
                .h(px(dense(LABEL_H)))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(mono(10.0, style::faint(), i18n::t(key).to_string()))
                .child(div().flex_1().h(px(1.0)).bg(style::edge()))
                .child(mono(10.0, style::faint(), keys.into()))
        };
        let fit = self.recents_fit();
        // The recents' header ends in the key that clears them.
        let clear = div()
            .id("recents-clear")
            .flex_none()
            .size(px(dense(LABEL_H)))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(style::RADIUS_INDEX))
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .tooltip(tip_keys(i18n::t("verb_clear_recents"), "DEL"))
            .child(icon(Icon::Trash, 12.0, style::faint()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.clear_recents();
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        div()
            .w(px(dense(LEFT_W)))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(dense(LEFT_GAP)))
            .child(label("verb_pads", "Q–V"))
            .child(grid)
            .child(self.render_readout(view, sel))
            .when(fit > 0, |d| d.child(label("verb_recent", "←").child(clear)).child(self.render_recents(fit, cx)))
            .into_any_element()
    }

    /// The recents: one row each, its dot glyph, its name and where it is. Hovering selects one, a click
    /// opens it.
    fn render_recents(&self, fit: usize, cx: &mut Context<Self>) -> AnyElement {
        let l = &self.island.launcher;
        let sel = l.recent_sel;
        let mut list = div().flex().flex_col();
        for (i, r) in l.recents.iter().take(fit).enumerate() {
            let on = sel == Some(i);
            let rows = crate::apps::glyph_rows(r.glyph()).unwrap_or_default();
            let ink = if on { style::text() } else { style::muted() };
            list = list.child(
                div()
                    .id(("recent", i))
                    .h(px(dense(REC_H)))
                    .flex_none()
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(style::RADIUS_KEY))
                    .cursor_pointer()
                    .when(on, |d| d.bg(style::key_hover()))
                    .child(crate::bar::ui::glyph(rows, rows, ink, crate::bar::ui::dim()))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::text()).child(r.name.clone()))
                    .child(div().flex_none().max_w(px(90.0)).truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(r.detail.clone()))
                    .when(on, |d| d.child(mono(11.0, style::muted(), "⏎".into())))
                    .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                        if *hovered && this.island.launcher.recent_sel != Some(i) {
                            this.island.launcher.recent_sel = Some(i);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _e, _w, cx| {
                        this.open_recent(i);
                        cx.stop_propagation();
                        cx.notify();
                    })),
            );
        }
        list.into_any_element()
    }

    fn pad_key(&self, pad: usize, entry: Option<Arc<Entry>>, cx: &mut Context<Self>) -> AnyElement {
        let letter = keypad::letter(pad).to_string();
        let mut key = div()
            .id(("pad", pad))
            .relative()
            .size(px(dense(KEY)))
            .flex_none()
            .rounded(px(style::RADIUS_KEY))
            .border_1()
            .border_color(style::edge())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(3.0))
            .child(div().absolute().top(px(4.0)).left(px(6.0)).child(mono(10.0, if entry.is_some() { style::text() } else { style::faint() }, letter)))
            .drag_over::<PinDrag>(|s, _, _, _| s.bg(style::key_hover()).border_color(style::accent()))
            .on_drop(cx.listener(move |this, d: &PinDrag, _w, cx| {
                let l = &mut this.island.launcher;
                l.pins.put(pad, &d.id);
                l.save_pins();
                this.fx(Fx::MenuSelect, None);
                cx.notify();
            }));
        match entry {
            Some(e) => {
                key = key
                    .bg(style::key())
                    .cursor_pointer()
                    .hover(|s| s.bg(style::key_hover()))
                    .child(app_icon(&e, 22.0))
                    .child(div().max_w(px(dense(KEY) - 12.0)).truncate().font_family(style::mono()).text_size(px(8.0)).text_color(style::muted()).child(e.name.sentence()))
                    .on_click(cx.listener(move |this, _e, _w, cx| {
                        this.launch_pad(pad);
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _e, _w, cx| {
                            let l = &mut this.island.launcher;
                            l.pins.unpin(pad);
                            l.save_pins();
                            this.fx(Fx::KeyBack, None);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    );
            }
            None => {
                key = key.bg(style::peg()).child(icon(Icon::Plus, 14.0, style::faint()));
            }
        }
        key.into_any_element()
    }

    /// The readout: one line, the selected file's type and size (nothing for other rows).
    fn render_readout(&self, view: &View, sel: usize) -> AnyElement {
        let line = div().h(px(dense(READOUT_H))).flex_none().px(px(12.0)).flex().items_center().gap(px(10.0)).rounded(px(style::RADIUS_KEY));
        let file = match view.rows.get(sel) {
            Some(Row::Item(Item::File(f))) if self.island.launcher.recent_sel.is_none() => Some(f),
            _ => None,
        };
        // Nothing to read out: the place stays (the pads don't move), without an empty outline.
        let Some(f) = file else { return line.into_any_element() };
        let line = line.border_1().border_color(style::edge());
        let size = if f.dir { None } else { std::fs::metadata(&f.path).ok().map(|m| m.len()) };
        let (kind, size) = readout(&f.path, f.dir, size);
        line.child(icon(if f.dir { Icon::Folder } else { file_icon(&f.path) }, 14.0, style::muted()))
            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::text()).child(kind))
            .child(div().flex_none().font_family(style::mono()).font_features(style::tabular()).text_size(px(10.0)).text_color(style::muted()).child(size))
            .into_any_element()
    }
}

/// A file's type and size as the readout prints them: "PNG image", "2.4 MB"; a folder is "Folder".
fn readout(path: &std::path::Path, dir: bool, size: Option<u64>) -> (String, String) {
    if dir {
        return (i18n::t("verb_folder").to_string(), String::new());
    }
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_uppercase).filter(|e| !e.is_empty());
    let kind = match file_icon(path) {
        Icon::FileImage => "verb_t_image",
        Icon::FileVideo => "verb_t_video",
        Icon::FileAudio => "verb_t_audio",
        Icon::FileArchive => "verb_t_archive",
        Icon::FileCode => "verb_t_code",
        _ => "verb_t_file",
    };
    let kind = match ext {
        Some(e) => format!("{e} {}", i18n::t(kind)),
        None => i18n::t(kind).to_string(),
    };
    (kind, size.map(human_size).unwrap_or_default())
}

/// Bytes in the largest unit that keeps them at least 1: "512 B", "2.4 MB".
fn human_size(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else if v < 10.0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.0} {}", UNITS[u])
    }
}

/// The request the agent gets for an action: the words, then what they point at.
fn action_prompt(query: &str, item: Option<&Item>) -> String {
    let ctx = item.map(|it| format!(" Target: {}.", it.context())).unwrap_or_default();
    format!("{query}\n\n[Launcher action request: carry this out now rather than discussing it.{ctx}]")
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn app_icon(e: &Entry, size: f32) -> AnyElement {
    let dot = || div().size(px(5.0)).rounded_full().bg(style::muted()).into_any_element();
    match &e.icon {
        Some(path) => img(path.clone()).size(px(size)).with_fallback(dot).into_any_element(),
        None => div().size(px(size)).flex().items_center().justify_center().child(dot()).into_any_element(),
    }
}

fn file_icon(path: &std::path::Path) -> Icon {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" => Icon::FileImage,
        "mp4" | "mkv" | "webm" | "mov" | "avi" => Icon::FileVideo,
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" => Icon::FileAudio,
        "zip" | "tar" | "gz" | "xz" | "zst" | "7z" => Icon::FileArchive,
        "rs" | "py" | "js" | "ts" | "sh" | "c" | "h" | "go" | "toml" | "json" => Icon::FileCode,
        _ => Icon::FileText,
    }
}

/// A key and what it does, as the footer and the answer row print them.
fn key_hint(cap: &str, label: &str, lit: bool) -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(
            div()
                .h(px(18.0))
                .min_w(px(18.0))
                .px(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(style::RADIUS_INDEX))
                .border_1()
                .border_color(if lit { style::accent_text() } else { style::cap() })
                .child(mono(9.0, if lit { style::accent_text() } else { style::muted() }, cap.to_string())),
        )
        .child(mono(9.0, style::faint(), label.to_string()))
}

/// The footer's keys: the results' (Tab lists all the apps on an empty query), or the all-apps list's.
fn render_footer(all: bool, empty: bool) -> AnyElement {
    let keys: &[(&str, &str)] = if all {
        &[("⏎", "verb_k_run"), ("↑↓", "verb_k_move"), ("PG ↑↓", "verb_k_page"), ("ALT Q–V", "verb_k_pads"), ("RMB", "verb_k_pin"), ("ESC TAB", "verb_k_back")]
    } else {
        &[
            ("⏎", "verb_k_run"),
            ("TAB", if empty { "verb_all_apps" } else { "verb_k_refine" }),
            ("↑↓", "verb_k_move"),
            ("← →", "verb_k_recent"),
            ("ALT Q–V", "verb_k_pads"),
            ("⇧", "verb_k_type"),
            ("RMB", "verb_k_pin"),
            ("ESC", "verb_k_close"),
        ]
    };
    // One line of hints (a hint's keycap is 18 px): on a narrow screen the ones that do not fit wrap onto
    // a hidden second line, whole, instead of being cut mid-word.
    let mut line = div().w_full().h(px(18.0)).flex().flex_wrap().items_center().gap_x(px(16.0)).overflow_hidden();
    for &(cap, key) in keys {
        line = line.child(key_hint(cap, i18n::t(key), false));
    }
    div().h(px(dense(FOOT_H))).flex_none().mx(px(dense(PAD))).border_t_1().border_color(style::edge()).flex().items_center().child(line).into_any_element()
}

/// An app row being dragged onto a pad.
#[derive(Clone)]
pub(crate) struct PinDrag {
    id: String,
    name: String,
    icon: Option<std::path::PathBuf>,
}

impl gpui::Render for PinDrag {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let dot = || div().size(px(5.0)).rounded_full().bg(style::muted()).into_any_element();
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(style::RADIUS_KEY))
            .bg(style::key_hover())
            .border_1()
            .border_color(style::accent())
            .child(match &self.icon {
                Some(p) => img(p.clone()).size(px(16.0)).with_fallback(dot).into_any_element(),
                None => dot(),
            })
            .child(div().max_w(px(200.0)).truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::text()).child(self.name.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_score_by_prefix_then_words() {
        assert_eq!(score("dis", "display", ""), Some(1000));
        assert_eq!(score("light", "night light", ""), Some(800));
        assert_eq!(score("wifi", "network", "internet wifi wi-fi"), Some(400));
        assert_eq!(score("zzz", "network", "internet"), None);
        assert_eq!(score("", "anything", ""), Some(0));
    }

    #[test]
    fn the_action_prompt_carries_the_target() {
        let p = action_prompt("resize firefox", None);
        assert!(p.starts_with("resize firefox\n\n[Launcher action request"));
        assert_eq!(capitalise("mail deniz"), "Mail deniz");
    }

    #[test]
    fn the_readout_is_the_files_type_and_size_only() {
        use std::path::Path;
        assert_eq!(readout(Path::new("/h/a.png"), false, Some(2_516_582)), ("PNG image".into(), "2.4 MB".into()));
        assert_eq!(readout(Path::new("/h/notes"), false, Some(512)), ("file".into(), "512 B".into()));
        assert_eq!(readout(Path::new("/h/src"), true, None), ("Folder".into(), String::new()));
        assert_eq!(human_size(30 * 1024), "30 KB");
    }

    #[test]
    fn the_left_column_fits_the_pads_the_readout_and_some_recents() {
        // At the launcher's full height (620) the compact pads leave room for several recent rows.
        let left_h = H - dense(PAD) - dense(FOOT_H);
        let fixed = dense(LABEL_H) * 2.0 + dense(KEY) * 3.0 + dense(KEY_GAP) * 2.0 + dense(READOUT_H) + dense(LEFT_GAP) * 4.0;
        assert!(((left_h - fixed) / dense(REC_H)).floor() >= 9.0);
    }

    #[test]
    fn the_launcher_fits_the_room_and_its_pads_fit_the_launcher() {
        use crate::{dockscale, room};
        let c = os_ui::style::compact;
        for h in [720.0, 768.0, 800.0, 900.0, 1080.0] {
            for pct in [75, 100, 150] {
                let band = dockscale::zone(dockscale::effective(pct, h));
                let room = room::panel_room(h, band);
                let stand = room::stand(room, false);
                // verb_h: the full height where the room has it, else the room.
                let verb_h = H.min(stand);
                assert!(verb_h <= stand && (verb_h / os_ui::style::GRID).ceil() * os_ui::style::GRID <= stand, "{h} {pct}");
                // Short of the full height the density is compact, and the pads and the readout still fit.
                let compact = room::compact_for(room);
                assert_eq!(compact, verb_h < H, "{h} {pct}");
                let d = |v: f32| if compact { c(v) } else { v };
                let left_h = verb_h - d(PAD) - d(FOOT_H);
                let fixed = d(LABEL_H) * 2.0 + d(KEY) * 3.0 + d(KEY_GAP) * 2.0 + d(READOUT_H) + d(LEFT_GAP) * 4.0;
                assert!(left_h >= fixed + d(REC_H) * 2.0, "{h} {pct}: {left_h} < {fixed}");
                // The list keeps the DO row and a group of rows.
                let list = verb_h - d(PAD) * 2.0 - d(FOOT_H) - d(INPUT_H) - d(LIST_GAP);
                assert!(list >= d(DO_H) + d(HEAD_H) + d(ROW_H) * 4.0, "{h} {pct}: {list}");
            }
        }
    }
}
