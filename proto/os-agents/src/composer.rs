//! The OS agent's composer: a text input pinned under the transcript of the shell's current OS session.
//! Sending appends one line to the shell's inbox (the same file ASK writes), shows the message as a faint
//! pending bubble, and re-reads the transcript every second for a minute so the reply streams in.
//! "@path" opens a small picker listing the typed folder (home-relative); picking inserts the absolute path
//! in backticks.
//! While the input has focus every key goes to it first: the hub's list and reader shortcuts stay quiet.
use crate::actions;
use crate::i18n::t;
use crate::model::*;
use crate::{label, Hub};
use gpui::{actions, div, prelude::*, px, relative, AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding, MouseButton, SharedString, Window};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::style;
use std::path::PathBuf;
use std::time::Duration;

// Picker keys, bound only while the picker is open (they outrank the input's own up/down/enter/escape).
actions!(os_agents_picker, [PickerUp, PickerDown, PickerOpen, PickerPick, PickerClose]);

const PICKER_CONTEXT: &str = "AgentsPicker";
const PICKER_MAX: usize = 8;
/// After a send, the transcript is re-read every second for this long.
const FOLLOW_SECS: u32 = 60;

/// Registers the picker keys. Call once, after `os_ui::input::bind_keys`, so these win over the input's.
pub fn bind_keys(cx: &mut App) {
    let context = Some("AgentsPicker > OsTextInput");
    cx.bind_keys([
        KeyBinding::new("up", PickerUp, context),
        KeyBinding::new("down", PickerDown, context),
        KeyBinding::new("tab", PickerOpen, context),
        KeyBinding::new("enter", PickerPick, context),
        KeyBinding::new("escape", PickerClose, context),
    ]);
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
}

struct Picker {
    /// The typed folder part of the query ("" = home, "a/b/", "~/a/", "/etc/"), as typed.
    folder: String,
    entries: Vec<Entry>,
    sel: usize,
    gen: u64,
}

/// A sent message shown as a faint bubble until a reload of its session holds a new user turn.
pub struct Pending {
    pub key: (Harness, String),
    pub text: String,
    /// User turns in the transcript when it was sent (None: that transcript was not loaded yet).
    pub users_before: Option<usize>,
}

pub struct Composer {
    pub input: Entity<TextInput>,
    pub focus: FocusHandle,
    picker: Option<Picker>,
    picker_gen: u64,
    pub pending: Option<Pending>,
    follow_tok: u64,
}

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Hub>) -> Self {
        let input = cx.new(|cx| TextInput::new(cx, t("composer_ph")));
        let focus = input.read(cx).focus_handle(cx);
        cx.subscribe_in(&input, window, |this: &mut Hub, _input, ev: &TextInputEvent, window, cx| this.on_input(ev, window, cx)).detach();
        Self { input, focus, picker: None, picker_gen: 0, pending: None, follow_tok: 0 }
    }
}

pub fn user_turns(items: &[Item]) -> usize {
    items.iter().filter(|i| matches!(i, Item::User { .. })).count()
}

/// Entries of a folder listing that match `query` (case-insensitive substring): folders first, then names
/// that start with the query, then alphabetical; hidden names and names with control characters left out.
pub fn rank(names: Vec<(String, bool)>, query: &str) -> Vec<Entry> {
    let q = query.to_lowercase();
    let mut out: Vec<(bool, bool, String, Entry)> = names
        .into_iter()
        .filter(|(n, _)| !n.starts_with('.') && !n.chars().any(char::is_control))
        .filter_map(|(name, dir)| {
            let low = name.to_lowercase();
            low.contains(&q).then(|| (!dir, !low.starts_with(&q), low, Entry { name, dir }))
        })
        .collect();
    out.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    out.into_iter().take(PICKER_MAX).map(|e| e.3).collect()
}

/// Splits an @query into its folder part (up to the last '/') and the name being typed.
pub fn split_query(query: &str) -> (&str, &str) {
    match query.rfind('/') {
        Some(i) => (&query[..=i], &query[i + 1..]),
        None => ("", query),
    }
}

/// The folder an @query's folder part names: relative to home, "~/" too; an absolute path stays absolute.
pub fn folder_path(folder: &str) -> PathBuf {
    let rel = folder.strip_prefix('~').map_or(folder, |r| r.trim_start_matches('/'));
    home().join(rel)
}

/// The picker header: the listed folder as "~/a/b/" (absolute folders as typed).
fn shown_folder(folder: &str) -> String {
    if folder.starts_with('/') {
        folder.to_string()
    } else {
        format!("~/{}", folder.strip_prefix('~').unwrap_or(folder).trim_start_matches('/'))
    }
}

/// Lists a folder for the picker (file system: off the UI thread).
fn list_dir(folder: &str, needle: &str) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(folder_path(folder)) else { return Vec::new() };
    let names = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            // Follows symlinks, so a linked folder can be entered.
            let dir = std::fs::metadata(e.path()).map_or(false, |m| m.is_dir());
            Some((name, dir))
        })
        .collect();
    rank(names, needle)
}

impl Hub {
    /// The composer belongs to the reader while it shows the shell's current OS session (earlier OS
    /// sessions are listed under OS too, but read only).
    pub fn composer_on(&self) -> bool {
        self.reader.open && self.reader.key().map_or(false, |k| self.is_current_os(&k))
    }

    fn is_current_os(&self, key: &(Harness, String)) -> bool {
        key.0 == Harness::Os && self.snap.os_current.as_deref() == Some(key.1.as_str())
    }

    pub fn composer_focused(&self, window: &Window) -> bool {
        self.composer.focus.is_focused(window)
    }

    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.composer.focus, cx);
    }

    /// Hands the keyboard back to the list (the reader closed or moved to another session).
    pub fn blur_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer_focused(window) {
            self.composer.picker = None;
            window.focus(&self.focus, cx);
        }
    }

    fn on_input(&mut self, ev: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Submit(text) => self.send(text.clone(), window, cx),
            TextInputEvent::Cancel => self.blur_composer(window, cx),
            TextInputEvent::Changed => {}
            TextInputEvent::Mention(Some(('@', query))) => self.refresh_picker(query, cx),
            TextInputEvent::Mention(_) => self.composer.picker = None,
        }
        cx.notify();
    }

    /// Lists what the @query names. The old entries stay up until the new listing arrives.
    fn refresh_picker(&mut self, query: &str, cx: &mut Context<Self>) {
        let (folder, needle) = split_query(query);
        let (folder, needle) = (folder.to_string(), needle.to_string());
        self.composer.picker_gen += 1;
        let gen = self.composer.picker_gen;
        let p = self.composer.picker.get_or_insert_with(|| Picker { folder: String::new(), entries: Vec::new(), sel: 0, gen });
        p.gen = gen;
        self.bg(cx, move || (list_dir(&folder, &needle), folder), move |this, (entries, folder), _cx| {
            if let Some(p) = this.composer.picker.as_mut().filter(|p| p.gen == gen) {
                // Folder and entries change together, so a pick always joins matching parts.
                p.folder = folder;
                p.entries = entries;
                p.sel = 0;
            }
        });
    }

    fn picker_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(p) = self.composer.picker.as_mut().filter(|p| !p.entries.is_empty()) {
            let n = p.entries.len() as isize;
            p.sel = ((p.sel as isize + delta) % n + n) as usize % p.entries.len();
            cx.notify();
        }
    }

    /// Replaces the @query with the entry's absolute path in backticks (the input closes the picker).
    fn picker_pick(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.composer.picker.as_ref() else { return };
        let Some(e) = p.entries.get(i) else { return };
        let text = format!("`{}` ", folder_path(&p.folder).join(&e.name).display());
        self.composer.input.update(cx, |input, cx| input.replace_mention(&text, window, cx));
        cx.notify();
    }

    /// Tab: a folder is entered (the query becomes its path and the picker lists it), a file is picked.
    fn picker_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.composer.picker.as_ref() else { return };
        let sel = p.sel;
        let Some(e) = p.entries.get(sel) else { return };
        if !e.dir {
            self.picker_pick(sel, window, cx);
            return;
        }
        let text = format!("@{}{}/", p.folder, e.name);
        self.composer.input.update(cx, |input, cx| input.replace_mention(&text, window, cx));
        cx.notify();
    }

    fn send(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = actions::message_line(&text) else { return };
        let Some(key) = self.reader.key().filter(|k| self.is_current_os(k)) else { return };
        self.composer.picker = None;
        self.composer.input.update(cx, |input, cx| input.clear(window, cx));
        let users_before = self.reader.transcript.as_ref().filter(|_| self.reader_shows(&key)).map(|tr| user_turns(&tr.items));
        self.set_pending(Some(Pending { key: key.clone(), text: text.trim().to_string(), users_before }));
        let task = cx.background_executor().spawn(async move { actions::message_os_agent(&line) });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |v, window, cx| {
                match r {
                    Ok(()) => v.follow_reply(key, cx),
                    Err(e) => {
                        log::warn!("[send] {e}");
                        v.set_status(t("send_failed"), true);
                        // Give the words back unless something new was typed meanwhile.
                        if let Some(text) = v.composer.pending.as_ref().map(|p| p.text.clone()) {
                            v.set_pending(None);
                            if v.composer.input.read(cx).text().is_empty() {
                                v.composer.input.update(cx, |input, cx| input.set_text(text, window, cx));
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Re-reads the transcript every second for FOLLOW_SECS so the reply streams in; a newer send restarts
    /// the window. Afterwards the snapshot cadence takes over and a still-pending bubble is dropped.
    fn follow_reply(&mut self, key: (Harness, String), cx: &mut Context<Self>) {
        self.composer.follow_tok += 1;
        let tok = self.composer.follow_tok;
        cx.spawn(async move |this, cx| {
            for _ in 0..FOLLOW_SECS {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |v, cx| {
                    if v.composer.follow_tok != tok {
                        return false;
                    }
                    v.reload_now(&key, cx);
                    true
                });
                if !matches!(alive, Ok(true)) {
                    return;
                }
            }
            let _ = this.update(cx, |v, cx| {
                if v.composer.follow_tok == tok && v.composer.pending.is_some() {
                    v.set_pending(None);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn picker_el(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.composer.picker.as_ref()?;
        let rows = p.entries.iter().enumerate().map(|(i, e)| {
            let on = i == p.sel;
            div()
                .id(SharedString::from(format!("pick-{i}")))
                .h(px(26.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(if on { style::edge_lit() } else { crate::transparent() })
                .when(on, |d| d.bg(style::key_hover()))
                .when(!on, |d| d.hover(|s| s.bg(style::key())))
                .cursor_pointer()
                .child(label(if e.dir { "▸" } else { "·" }, style::faint()).w(px(10.0)).flex_none())
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(style::mono())
                        .text_size(px(11.5))
                        .text_color(if e.dir { style::text() } else { style::muted() })
                        .child(format!("{}{}{}", p.folder, e.name, if e.dir { "/" } else { "" })),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, w, cx| {
                        this.picker_pick(i, w, cx);
                        cx.stop_propagation();
                    }),
                )
        });
        let list = div().flex().flex_col().gap(px(2.0)).children(rows).when(p.entries.is_empty(), |d| d.child(div().h(px(26.0)).px(px(8.0)).flex().items_center().child(label(t("picker_empty"), style::faint()))));
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(relative(1.0))
                .pb(px(6.0))
                .child(
                    div()
                        .id("picker")
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .rounded(px(12.0))
                        .bg(style::bg())
                        .border_1()
                        .border_color(style::edge_lit())
                        .on_mouse_down(MouseButton::Left, |_e, _w, cx| cx.stop_propagation())
                        .child(
                            div()
                                .h(px(16.0))
                                .px(px(8.0))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(shown_folder(&p.folder)))
                                .child(label(t("picker_hint"), style::faint()).flex_none()),
                        )
                        .child(list),
                )
                .into_any_element(),
        )
    }

    /// The bottom of the reader: the composer on the current OS session, a one-line hint elsewhere.
    pub fn composer_el(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let key = self.reader.key();
        if !key.as_ref().map_or(false, |k| self.is_current_os(k)) {
            let hint = if key.map_or(false, |k| k.0 == Harness::Os) { t("os_earlier_hint") } else { t("resume_hint") };
            return div()
                .h(px(30.0))
                .flex_none()
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(12.0))
                .border_1()
                .border_color(style::edge())
                .child(label(hint, style::faint()).truncate())
                .into_any_element();
        }
        let can_send = !self.composer.input.read(cx).text().trim().is_empty();
        let send_key = div()
            .id("composer-send")
            .h(px(30.0))
            .px(px(10.0))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(9.0))
            .border_1()
            .border_color(style::edge())
            .font_family(style::mono())
            .text_size(px(10.5))
            .text_color(if can_send { style::text() } else { style::faint() })
            .when(can_send, |d| {
                d.bg(style::key()).cursor_pointer().hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit())).active(|s| s.bg(style::faint())).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, w, cx| {
                        let text = this.composer.input.read(cx).text().to_string();
                        this.send(text, w, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            })
            .child(t("send"));
        let picker = self.picker_el(cx);
        div()
            .relative()
            .flex_none()
            .when(picker.is_some(), |d| d.key_context(PICKER_CONTEXT))
            .on_action(cx.listener(|this, _: &PickerUp, _w, cx| this.picker_move(-1, cx)))
            .on_action(cx.listener(|this, _: &PickerDown, _w, cx| this.picker_move(1, cx)))
            .on_action(cx.listener(|this, _: &PickerOpen, w, cx| this.picker_open(w, cx)))
            .on_action(cx.listener(|this, _: &PickerPick, w, cx| {
                let sel = this.composer.picker.as_ref().map_or(0, |p| p.sel);
                this.picker_pick(sel, w, cx)
            }))
            .on_action(cx.listener(|this, _: &PickerClose, _w, cx| {
                this.composer.picker = None;
                cx.notify();
            }))
            .children(picker)
            .child(
                div()
                    .p(px(10.0))
                    .flex()
                    .items_end()
                    .gap(px(10.0))
                    .rounded(px(12.0))
                    .bg(style::tile())
                    .border_1()
                    .border_color(if self.composer_focused(window) { style::edge_lit() } else { style::edge() })
                    .child(div().flex_1().min_w_0().pb(px(4.0)).child(self.composer.input.clone()))
                    .child(send_key),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_puts_folders_and_prefixes_first() {
        let names = vec![
            ("notes.md".to_string(), false),
            ("Desktop".to_string(), true),
            (".config".to_string(), true),
            ("dev".to_string(), true),
            ("node.txt".to_string(), false),
            ("bad\nname".to_string(), false),
        ];
        let got: Vec<String> = rank(names.clone(), "de").into_iter().map(|e| e.name).collect();
        assert_eq!(got, vec!["Desktop", "dev", "node.txt"]);
        assert_eq!(rank(names, "").len(), 4);
        let many: Vec<(String, bool)> = (0..20).map(|i| (format!("f{i:02}"), false)).collect();
        assert_eq!(rank(many, "f").len(), PICKER_MAX);
    }

    #[test]
    fn queries_split_into_folder_and_name() {
        assert_eq!(split_query("Desk"), ("", "Desk"));
        assert_eq!(split_query("Desktop/os/no"), ("Desktop/os/", "no"));
        assert_eq!(split_query("~/"), ("~/", ""));
        assert_eq!(folder_path("~/a/"), home().join("a/"));
        assert_eq!(folder_path("a/"), home().join("a/"));
        assert_eq!(folder_path("/etc/"), PathBuf::from("/etc/"));
        assert_eq!(folder_path(""), home());
        assert_eq!(shown_folder(""), "~/");
        assert_eq!(shown_folder("~/a/"), "~/a/");
        assert_eq!(shown_folder("a/b/"), "~/a/b/");
        assert_eq!(shown_folder("/etc/"), "/etc/");
    }

    #[test]
    fn user_turns_counts_prompts_only() {
        let items = vec![Item::User { text: "a".into(), ts: None }, Item::Assistant { text: "b".into(), ts: None }, Item::User { text: "c".into(), ts: None }];
        assert_eq!(user_turns(&items), 2);
    }
}
