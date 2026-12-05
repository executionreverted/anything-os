//! The Sessions view: every session of every harness, newest first, grouped by day; look-alike sessions
//! of a day fold into their newest. Search (Ctrl+F or just type), a harness filter (the sidebar) and a
//! project filter narrow it; on a harness's own page an account strip sits above the list. Enter opens
//! the reader, Delete deletes (after a confirm), F2 renames, Ctrl+E exports.
use crate::i18n::t;
use crate::model::*;
use crate::usage::{self, Limits};
use crate::{hhmm, icon_key, keycap, label, module, title_of, transparent, Hub, View, BAR_H, GAP, INNER, MEMBER_LEAD, PAD, ROW_H, STRIP_H};
use gpui::{div, prelude::*, px, uniform_list, AnyElement, Context, Div, MouseButton, ScrollStrategy, SharedString, Window};
use os_ui::icons::{icon, Icon};
use os_ui::motion::{Preset, Spring};
use os_ui::style;
use std::collections::HashMap;
use std::ops::Range;

#[derive(Clone, Debug)]
pub enum Row {
    Day(String, usize),
    /// Index into snap.sessions; `member` rows belong to an open group, `fade` is their appear progress.
    Item { ix: usize, member: bool, fade: f32 },
    /// The newest of a run of look-alike sessions (same day, harness, title, project), hiding `more`.
    Group { ix: usize, more: usize, open: bool },
}

fn row_ix(r: &Row) -> Option<usize> {
    match r {
        Row::Item { ix, .. } | Row::Group { ix, .. } => Some(*ix),
        Row::Day(..) => None,
    }
}

/// Which optional columns a row of this width shows: (project, message count). The title keeps ≥ ~180 px.
pub fn row_cols(row_w: f32) -> (bool, bool) {
    (row_w >= 560.0, row_w >= 440.0)
}

/// Width taken by a row's right-hand columns (with their gaps).
pub fn row_cols_w(row_w: f32) -> f32 {
    let (p, m) = row_cols(row_w);
    56.0 + if p { 132.0 } else { 0.0 } + if m { 84.0 } else { 0.0 }
}

/// The projects to filter by: folders of the newest sessions, most recent first.
pub fn projects(sessions: &[Session], harness: Option<Harness>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in sessions.iter().filter(|s| harness.map_or(true, |h| s.harness == h) && !s.cwd.is_empty()) {
        if !out.contains(&s.cwd) {
            out.push(s.cwd.clone());
        }
        if out.len() >= 12 {
            break;
        }
    }
    out
}

/// Last path component of a folder ("~" for home).
pub fn folder_name(cwd: &str) -> String {
    let c = cwd.trim_end_matches('/');
    if Some(c) == home().to_str().map(|h| h.trim_end_matches('/')) {
        return "~".into();
    }
    c.rsplit('/').next().unwrap_or(c).to_string()
}

impl Hub {
    fn matches(&self, s: &Session, needle: &str) -> bool {
        if self.harness.map_or(false, |h| s.harness != h) || self.project.as_ref().map_or(false, |p| &s.cwd != p) {
            return false;
        }
        needle.is_empty()
            || s.title.to_lowercase().contains(needle)
            || s.cwd.to_lowercase().contains(needle)
            || s.harness.slug().contains(needle)
            || s.id.to_lowercase().starts_with(needle)
            || s.model.as_deref().map_or(false, |m| m.to_lowercase().contains(needle))
    }

    fn filtered_count(&self) -> usize {
        let needle = self.filter.text().to_lowercase();
        self.snap.sessions.iter().filter(|s| self.matches(s, &needle)).count()
    }

    pub fn rebuild_rows(&mut self) {
        let needle = self.filter.text().to_lowercase();
        let today = local(now_ms()).5;
        // Sessions are newest first, so each day is one contiguous run.
        let mut days: Vec<(i64, Vec<usize>)> = Vec::new();
        for (i, s) in self.snap.sessions.iter().enumerate() {
            if !self.matches(s, &needle) {
                continue;
            }
            let day = local(s.updated_ms).5;
            if days.last().map(|d| d.0) != Some(day) {
                days.push((day, Vec::new()));
            }
            if let Some(d) = days.last_mut() {
                d.1.push(i);
            }
        }
        let mut rows = Vec::new();
        let mut heads = HashMap::new();
        for (_, ixs) in &days {
            let first = &self.snap.sessions[ixs[0]];
            rows.push(Row::Day(crate::day_label(first.updated_ms, today), ixs.len()));
            // Look-alike sessions of the same day collapse into their newest.
            let mut order: Vec<Vec<usize>> = Vec::new();
            let mut at: HashMap<(Harness, String, String), usize> = HashMap::new();
            for &i in ixs {
                let s = &self.snap.sessions[i];
                let gk = (s.harness, title_of(s).to_lowercase(), s.cwd.clone());
                match at.get(&gk) {
                    Some(&g) => order[g].push(i),
                    None => {
                        at.insert(gk, order.len());
                        order.push(vec![i]);
                    }
                }
            }
            for g in order {
                if g.len() == 1 {
                    rows.push(Row::Item { ix: g[0], member: false, fade: 1.0 });
                    continue;
                }
                let head = self.snap.sessions[g[0]].key();
                for &m in &g[1..] {
                    heads.insert(self.snap.sessions[m].key(), head.clone());
                }
                let sp = self.groups.get(&head).copied();
                rows.push(Row::Group { ix: g[0], more: g.len() - 1, open: sp.map_or(false, |s| s.target() > 0.5) });
                if let Some(sp) = sp {
                    let shown = (g.len() - 1) as f32 * sp.get().clamp(0.0, 1.0);
                    for (j, &m) in g[1..].iter().enumerate() {
                        if (j as f32) < shown {
                            rows.push(Row::Item { ix: m, member: true, fade: (shown - j as f32).clamp(0.0, 1.0) });
                        }
                    }
                }
            }
        }
        self.rows = rows;
        self.heads = heads;
        let keep = self.sel.clone().and_then(|k| if self.row_of(&k).is_some() { Some(k) } else { self.heads.get(&k).cloned() });
        // A fresh in-app session is not scanned yet: keep it selected while its reader shows it.
        let fresh = self.sel.clone().filter(|k| self.reader.key().as_ref() == Some(k) && self.session(k).is_none());
        self.sel = keep.filter(|k| self.row_of(k).is_some()).or(fresh).or_else(|| self.first_item());
    }

    fn first_item(&self) -> Option<(Harness, String)> {
        self.rows.iter().find_map(|r| row_ix(r).map(|i| self.snap.sessions[i].key()))
    }

    pub fn row_of(&self, key: &(Harness, String)) -> Option<usize> {
        self.rows.iter().position(|r| row_ix(r).map_or(false, |i| self.snap.sessions[i].harness == key.0 && self.snap.sessions[i].id == key.1))
    }

    /// Extra indent of the row holding `key` (group members are indented).
    pub fn row_lead(&self, key: &(Harness, String)) -> f32 {
        match self.row_of(key).and_then(|r| self.rows.get(r)) {
            Some(Row::Item { member: true, .. }) => MEMBER_LEAD,
            _ => 0.0,
        }
    }

    fn move_sel(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<usize> = self.rows.iter().enumerate().filter(|(_, r)| row_ix(r).is_some()).map(|(i, _)| i).collect();
        if items.is_empty() {
            return;
        }
        let cur = self.sel.as_ref().and_then(|k| self.row_of(k)).and_then(|r| items.iter().position(|&x| x == r));
        let next = match cur {
            None => 0,
            Some(c) => (c as isize + delta).clamp(0, items.len() as isize - 1) as usize,
        };
        let row = items[next];
        if let Some(i) = row_ix(&self.rows[row]) {
            self.sel = Some(self.snap.sessions[i].key());
        }
        // Keep the day header visible above the first item.
        self.scroll.scroll_to_item(if next == 0 { 0 } else { row }, ScrollStrategy::Nearest);
        if self.reader.open {
            self.show_reader(None, window, cx);
        }
    }

    /// Opens (or closes) the group whose newest session is `head`; its rows grow out of it on a spring.
    fn set_group(&mut self, head: (Harness, String), open: bool) {
        let s = self.groups.entry(head).or_insert_with(|| Spring::ratio(Preset::Layout, 0.0));
        s.to(if open { 1.0 } else { 0.0 });
    }

    fn group_key(&mut self, open: bool) {
        let Some(sel) = self.sel.clone() else { return };
        let Some(r) = self.row_of(&sel) else { return };
        match (&self.rows[r], open) {
            (Row::Group { .. }, _) => self.set_group(sel, open),
            (Row::Item { member: true, .. }, false) => {
                if let Some(head) = self.heads.get(&sel).cloned() {
                    self.sel = Some(head.clone());
                    self.set_group(head, false);
                }
            }
            _ => {}
        }
    }

    fn set_filter(&mut self, f: impl FnOnce(&mut os_ui::keyfield::KeyField)) {
        f(&mut self.filter);
        self.rebuild_rows();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    pub fn set_project(&mut self, p: Option<String>) {
        self.project = p;
        self.project_menu = false;
        self.rebuild_rows();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// Selects a session wherever it is (clearing filters that hide it) and opens its reader.
    pub fn open_session(&mut self, key: (Harness, String), window: &mut Window, cx: &mut Context<Self>) {
        if self.session(&key).is_none() {
            return;
        }
        if self.view != View::Sessions {
            self.go(View::Sessions, None, window, cx);
        }
        if self.row_of(&key).is_none() {
            self.filter.clear();
            self.harness = None;
            self.project = None;
            if let Some(head) = self.heads.get(&key).cloned() {
                self.groups.insert(head, Spring::ratio(Preset::Layout, 1.0));
            }
            self.rebuild_rows();
        }
        self.sel = Some(key.clone());
        if let Some(r) = self.row_of(&key) {
            self.scroll.scroll_to_item(r, ScrollStrategy::Nearest);
        }
        self.show_reader(None, window, cx);
    }

    /// Keys of the Sessions view. Returns whether the key was used.
    /// A key for the search line (Ctrl+F): it edits like any field. True when the field took it.
    pub fn search_field_key(&mut self, key: &str, typed: Option<&str>, m: &gpui::Modifiers, cx: &mut Context<Self>) -> bool {
        use os_ui::keyfield::{AppClipboard, Keyed};
        match self.filter.key(key, typed, m.control, m.alt, m.shift, m.platform, &mut AppClipboard(cx)) {
            Keyed::Ignored => false,
            Keyed::Moved => true,
            Keyed::Changed => {
                self.set_filter(|_| {});
                true
            }
        }
    }

    pub fn sessions_key(&mut self, key: &str, m: &gpui::Modifiers, typed: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (alt, shift) = (m.alt, m.shift);
        if alt {
            if let Some(d) = key.parse::<usize>().ok().filter(|d| (1..=9).contains(d)) {
                self.reader_key(d - 1, window, cx);
                return true;
            }
            return false;
        }
        if self.searching {
            match key {
                "enter" | "down" => self.searching = false,
                "escape" => {
                    self.searching = false;
                    self.set_filter(|f| f.clear());
                }
                "tab" => self.cycle_side(shift, window, cx),
                _ => return self.search_field_key(key, typed.as_deref(), m, cx),
            }
            return true;
        }
        match key {
            "tab" => self.cycle_side(shift, window, cx),
            "up" => self.move_sel(-1, window, cx),
            "down" => self.move_sel(1, window, cx),
            "pageup" => self.move_sel(-10, window, cx),
            "pagedown" => self.move_sel(10, window, cx),
            "home" if self.filter.is_empty() => self.move_sel(-100_000, window, cx),
            "end" if self.filter.is_empty() => self.move_sel(100_000, window, cx),
            "right" => self.group_key(true),
            "left" => self.group_key(false),
            "space" if self.filter.is_empty() => self.group_key(true),
            // Enter on an open session that takes messages moves into its composer.
            "enter" if self.composer_on() && self.reader.key() == self.sel => self.focus_composer(window, cx),
            "enter" => self.show_reader(None, window, cx),
            "f2" => self.open_rename(window, cx),
            "delete" => self.ask_delete(cx),
            "escape" => {
                if self.project_menu {
                    self.project_menu = false;
                } else if self.reader.open {
                    self.hide_reader(window, cx);
                } else if !self.filter.is_empty() {
                    self.set_filter(|f| f.clear());
                } else if self.project.is_some() {
                    self.set_project(None);
                } else if self.harness.is_some() {
                    self.go(View::Sessions, None, window, cx);
                } else {
                    self.go(View::Overview, None, window, cx);
                }
            }
            // Typing in the list starts the search with what was typed; Backspace edits it.
            "backspace" => {
                self.search_field_key(key, None, m, cx);
            }
            _ => {
                let Some(c) = typed else { return false };
                if c == " " && self.filter.is_empty() {
                    self.group_key(true);
                } else {
                    self.searching = true;
                    self.search_field_key(key, Some(&c), m, cx);
                }
            }
        }
        true
    }

    pub fn export_selected(&mut self, cx: &mut Context<Self>) {
        if self.reader.open {
            self.reader_export(cx);
        } else {
            self.set_status(t("open_to_export"), false, cx);
        }
    }

    // ---------- rendering ----------

    fn list_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let live_keys: Vec<(Harness, String)> = self.snap.live.iter().filter_map(|l| l.session.clone()).collect();
        let (show_project, show_msgs) = row_cols(self.row_w);
        range
            .filter_map(|ri| {
                let row = self.rows.get(ri)?.clone();
                Some(match row {
                    Row::Day(text, n) => div()
                        .h(px(ROW_H))
                        .px(px(10.0))
                        .flex()
                        .items_end()
                        .pb(px(6.0))
                        .gap(px(10.0))
                        .child(label(text, style::muted()))
                        .child(div().flex_1().h(px(1.0)).mb(px(4.0)).bg(style::edge()))
                        .child(label(n.to_string(), style::faint()))
                        .into_any_element(),
                    Row::Item { ix, .. } | Row::Group { ix, .. } => {
                        let (member, fade, group) = match row {
                            Row::Item { member, fade, .. } => (member, fade, None),
                            Row::Group { more, open, .. } => (false, 1.0, Some((more, open))),
                            Row::Day(..) => unreachable!(),
                        };
                        let s = &self.snap.sessions[ix];
                        let key = s.key();
                        let selected = self.sel.as_ref() == Some(&key);
                        let is_live = live_keys.contains(&key) || self.chat_busy(&key);
                        let title = title_of(s);
                        let count = if s.approx { format!("~{}", s.messages) } else { s.messages.to_string() };
                        // Probe-sized sessions (a prompt and an answer at most) read quieter than real work.
                        let tiny = s.messages <= 2 && !is_live;
                        let title_color = if selected {
                            style::text()
                        } else if tiny {
                            style::muted()
                        } else {
                            style::blend(style::text(), style::muted(), 0.25)
                        };
                        let gkey = key.clone();
                        div()
                            .id(SharedString::from(format!("row-{ri}")))
                            .w_full()
                            .h(px(ROW_H))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .gap(px(12.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(if selected { style::edge_lit() } else { transparent() })
                            .when(selected, |d| d.bg(style::key_hover()))
                            .when(!selected, |d| d.hover(|s| s.bg(style::key())))
                            .when(member, |d| d.pl(px(10.0 + MEMBER_LEAD)).opacity(fade).top(px(-(1.0 - fade) * ROW_H * 0.5)))
                            .cursor_pointer()
                            .child(div().w(px(70.0)).flex_none().flex().child(keycap(s.harness, selected)))
                            .child(div().w(px(6.0)).flex_none().when(is_live, |d| d.child(div().size(px(5.0)).rounded_full().bg(style::text()))))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(title_color).child(title))
                                    .when_some(group, |d, (more, open)| {
                                        d.child(
                                            div()
                                                .id(SharedString::from(format!("grp-{ri}")))
                                                .flex_none()
                                                .h(px(18.0))
                                                .px(px(6.0))
                                                .flex()
                                                .items_center()
                                                .rounded(px(5.0))
                                                .border_1()
                                                .border_color(if open { style::edge_lit() } else { style::edge() })
                                                .cursor_pointer()
                                                .hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
                                                .child(label(format!("×{}", more + 1), if open { style::muted() } else { style::faint() }))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _e, _w, cx| {
                                                        this.set_group(gkey.clone(), !open);
                                                        cx.stop_propagation();
                                                        cx.notify();
                                                    }),
                                                ),
                                        )
                                    }),
                            )
                            .when(show_project, |d| d.child(label(s.project().to_string(), style::muted()).flex_none().w(px(120.0)).truncate()))
                            .when(show_msgs, |d| d.child(label(format!("{count} {}", t("msgs")), style::faint()).flex_none().w(px(72.0)).text_right()))
                            // The day header gives the date; the row gives the time of day.
                            .child(label(hhmm(s.updated_ms), style::muted()).flex_none().w(px(44.0)).text_right())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, w, cx| {
                                    // A click on the open row retracts the reader into it.
                                    if this.reader.open && this.reader.key() == Some(key.clone()) {
                                        this.hide_reader(w, cx);
                                    } else {
                                        this.sel = Some(key.clone());
                                        this.show_reader(None, w, cx);
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .into_any_element()
                    }
                })
            })
            .collect()
    }

    fn render_bar(&self, cx: &mut Context<Self>) -> Div {
        let narrow = self.row_w < 620.0;
        let search = div()
            .id("search")
            .flex_1()
            .min_w(px(120.0))
            .max_w(px(420.0))
            .h(px(30.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(9.0))
            .bg(if self.searching { style::key() } else { style::bg() })
            .border_1()
            .border_color(if self.searching { style::edge_lit() } else { style::edge() })
            .cursor_text()
            .child(icon(Icon::Search, 14.0, if self.searching { style::text() } else { style::faint() }))
            .child(if self.filter.is_empty() {
                label(t("search_ph"), style::faint()).into_any_element()
            } else {
                // The text with its caret (solid, no blink) while searching, and the selection washed.
                self.filter
                    .view(
                        |text| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(text).into_any_element(),
                        self.searching.then(|| div().flex_none().w(px(1.5)).h(px(13.0)).bg(style::text()).into_any_element()),
                    )
                    .into_any_element()
            })
            // An empty search shows its caret before the placeholder.
            .when(self.searching && self.filter.is_empty(), |d| d.child(div().w(px(1.5)).h(px(13.0)).bg(style::text())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.searching = true;
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        let project_name = self.project.as_deref().map(folder_name).unwrap_or_else(|| t("all_projects").to_string());
        let project = div()
            .id("project")
            .flex_none()
            .h(px(30.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(if self.project.is_some() || self.project_menu { style::edge_lit() } else { style::edge() })
            .bg(if self.project.is_some() { style::key_hover() } else { style::key() })
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()))
            .child(icon(Icon::Folder, 14.0, style::muted()))
            .child(div().max_w(px(160.0)).truncate().font_family(style::mono()).text_size(px(10.5)).text_color(style::text()).child(project_name.to_string()))
            .child(icon(Icon::ChevronDown, 14.0, style::faint()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    this.project_menu = !this.project_menu;
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        let narrowed = !self.filter.is_empty() || self.project.is_some();
        let count = if narrowed && self.loaded { format!("{} / {}", self.filtered_count(), self.snap.sessions.iter().filter(|s| self.harness.map_or(true, |h| s.harness == h)).count()) } else { String::new() };
        div()
            .h(px(BAR_H))
            .flex_none()
            .px(px(INNER + 2.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .border_b_1()
            .border_color(style::edge())
            .child(search)
            .child(project)
            .child(div().flex_1())
            .when(!narrow, |d| d.child(label(count, style::faint())))
    }

    fn project_menu_el(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.project_menu {
            return None;
        }
        let list = projects(&self.snap.sessions, self.harness);
        let mut rows: Vec<AnyElement> = Vec::new();
        let entry = |i: usize, text: String, on: bool, p: Option<String>, cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(format!("proj-{i}")))
                .h(px(28.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(7.0))
                .when(on, |d| d.bg(style::key_hover()))
                .hover(|s| s.bg(style::key()))
                .cursor_pointer()
                .child(div().w(px(14.0)).when(on, |d| d.child(icon(Icon::Check, 14.0, style::text()))))
                .child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(12.5)).text_color(if on { style::text() } else { style::muted() }).child(text))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.set_project(p.clone());
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .into_any_element()
        };
        rows.push(entry(0, t("all_projects").to_string(), self.project.is_none(), None, cx));
        for (i, p) in list.into_iter().enumerate() {
            let on = self.project.as_deref() == Some(p.as_str());
            let text = format!("{}  {}", folder_name(&p), p);
            rows.push(entry(i + 1, text, on, Some(p), cx));
        }
        Some(
            div()
                .id("project-menu")
                .absolute()
                .top(px(BAR_H - 4.0))
                .left(px(INNER + 2.0 + 130.0))
                .w(px(380.0))
                .p(px(6.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .rounded(px(12.0))
                .bg(style::bg())
                .border_1()
                .border_color(style::edge_lit())
                .on_mouse_down(MouseButton::Left, |_e, _w, cx| cx.stop_propagation())
                .children(rows)
                .into_any_element(),
        )
    }

    /// The account strip of a harness page: sign-in, plan windows, today and the period.
    fn render_strip(&self, h: Harness, cx: &mut Context<Self>) -> Div {
        let Some(a) = self.account(h).cloned() else { return module().h(px(STRIP_H)) };
        let mut parts: Vec<AnyElement> = Vec::new();
        parts.push(self.signin_el(&a, cx));
        match &a.limits {
            Limits::Windows { list, .. } => {
                for w in list.iter().take(3) {
                    parts.push(crate::overview::meter(w, 200.0).into_any_element());
                }
            }
            Limits::Unknown(why) => parts.push(label(t(why), style::faint()).into_any_element()),
            Limits::None => {}
        }
        let today = a.today();
        let period = a.period();
        let money = |c: f64| usage::money(c, "USD");
        let figure = |k: &'static str, v: String| div().flex().flex_col().gap(px(4.0)).child(label(t(k), style::faint())).child(div().font_family(style::mono()).text_size(px(15.0)).text_color(style::text()).child(v));
        parts.push(figure("today", if a.has_cost { format!("{}  {}", usage::tokens(today.tokens.total()), money(today.usd)) } else { usage::tokens(today.tokens.total()) }).into_any_element());
        parts.push(figure("days_14", if a.has_cost { format!("{}  {}", usage::tokens(period.tokens.total()), money(period.usd)) } else { usage::tokens(period.tokens.total()) }).into_any_element());
        module().h(px(STRIP_H)).flex_none().px(px(16.0)).flex().items_center().gap(px(28.0)).overflow_hidden().children(parts)
    }

    pub fn render_sessions(&mut self, shift: f32, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let strip = self.harness.filter(|h| *h != Harness::Os || self.loaded).map(|h| self.render_strip(h, cx));
        let strip_h = if strip.is_some() { STRIP_H + GAP } else { 0.0 };
        self.list_top = PAD + strip_h + 1.0 + BAR_H;
        let bar = self.render_bar(cx);
        let menu = self.project_menu_el(cx);
        let empty = |big: String, small: Option<&'static str>| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(label(big, style::muted()))
                .children(small.map(|s| label(s, style::faint())))
                .into_any_element()
        };
        let body: AnyElement = if !self.loaded {
            empty(t("scanning").into(), None)
        } else if self.rows.is_empty() {
            match self.harness {
                Some(h) if !self.snap.installed.has(h) => empty(
                    format!("{} {}", h.cap(), t("not_installed")),
                    Some(match h {
                        Harness::Claude => t("missing_claude"),
                        Harness::Codex => t("missing_codex"),
                        _ => t("missing_opencode"),
                    }),
                ),
                _ if !self.filter.is_empty() || self.project.is_some() => empty(t("no_match").into(), None),
                Some(_) => empty(t("no_sessions").into(), Some(t("new_hint"))),
                None => empty(t("no_sessions_any").into(), Some(t("new_hint"))),
            }
        } else {
            uniform_list("sessions", self.rows.len(), cx.processor(|this, range: Range<usize>, _w, cx| this.list_rows(range, cx)))
                .track_scroll(&self.scroll)
                .flex_1()
                .px(px(INNER))
                .pb(px(INNER))
                .into_any_element()
        };
        div()
            .absolute()
            .top(px(PAD))
            .left(px(PAD))
            .bottom(px(PAD))
            .right(px(PAD + shift))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .children(strip)
            .child(module().flex_1().min_h_0().flex().flex_col().child(bar).child(body).children(menu))
    }

    /// Sign-in state of an account with its one action (sign in, or install hint).
    pub fn signin_el(&self, a: &usage::Account, cx: &mut Context<Self>) -> AnyElement {
        use usage::SignIn;
        let h = a.harness;
        let (text, color, action) = if !a.installed {
            (t("not_installed"), style::faint(), false)
        } else {
            match a.signin {
                SignIn::Yes => (t("signed_in"), style::text(), false),
                SignIn::ApiKey => (t("api_key"), style::text(), false),
                SignIn::Expired => (t("signin_expired"), style::muted(), h != Harness::Os),
                SignIn::No if matches!(h, Harness::OpenCode | Harness::Os) => (t("free_models"), style::muted(), h == Harness::OpenCode),
                SignIn::No => (t("not_signed_in"), style::muted(), true),
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(div().flex().items_center().gap(px(8.0)).child(keycap(h, true)).when_some(a.plan.clone(), |d, p| d.child(label(p, style::text()))))
            .child(
                div().flex().items_center().gap(px(8.0)).child(label(text, color)).when(action, |d| {
                    d.child(
                        icon_key(SharedString::from(format!("signin-{}", h.slug())), if crate::signin::in_app(h) { Icon::Lock } else { Icon::Terminal }, t(if crate::signin::in_app(h) { "sign_in" } else { "sign_in_tip" }), true)
                            .size(px(24.0))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, w, cx| {
                                    this.start_sign_in(h, w, cx);
                                    cx.stop_propagation();
                                }),
                            ),
                    )
                }),
            )
            .into_any_element()
    }
}
