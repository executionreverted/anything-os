//! The reader's composer. On the shell's current OS session it messages the OS agent through the shell's
//! inbox (a faint pending bubble until the transcript holds the message); on any session of a harness
//! with an ACP agent it is the in-app chat (chat.rs): replies stream in, a permission ask shows its keys,
//! the send key becomes a stop key while a turn runs (Esc stops too), and the harness's settings (model,
//! mode, effort) sit under the input. "@path" opens a small picker listing the typed folder; a picked file
//! becomes an attachment chip, a folder is entered. The paperclip opens the picker.
//! While the input has focus every key goes to it first: the hub's list and reader shortcuts stay quiet.
use crate::actions;
use crate::chat::Phase;
use crate::i18n::t;
use crate::model::*;
use crate::reader::why_text;
use crate::{label, Hub};
use gpui::{actions, div, prelude::*, px, relative, AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyBinding, MouseButton, SharedString, Window};
use os_ui::icons::{icon, tip, tip_keys, Icon};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::style;
use std::path::PathBuf;
use std::time::Duration;

// Picker keys, bound only while the picker is open (they outrank the input's own up/down/enter/escape).
actions!(os_agents_picker, [PickerUp, PickerDown, PickerOpen, PickerPick, PickerClose]);

const PICKER_CONTEXT: &str = "AgentsPicker";
const PICKER_MAX: usize = 8;
/// After a send to the OS agent, the transcript is re-read every second for this long.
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

/// A message sent to the OS agent, shown as a faint bubble until a reload of its session holds a new user turn.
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
    /// Attached files (chips above the input).
    pub files: Vec<PathBuf>,
    /// The open settings menu (index into the chat's picks).
    pick_menu: Option<usize>,
}

/// What the composer does for the open session.
#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    /// Messages go to the OS agent through the shell's inbox.
    Os,
    /// The in-app chat.
    Chat,
    /// No messages here; the hint says why (an i18n text).
    Off(String),
}

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Hub>) -> Self {
        let input = cx.new(|cx| {
            let mut i = TextInput::new(cx, t("composer_ph"));
            // The conversation composer grows with the message, then scrolls.
            i.set_max_rows(8, cx);
            i
        });
        let focus = input.read(cx).focus_handle(cx);
        cx.subscribe_in(&input, window, |this: &mut Hub, _input, ev: &TextInputEvent, window, cx| this.on_input(ev, window, cx)).detach();
        Self { input, focus, picker: None, picker_gen: 0, pending: None, follow_tok: 0, files: Vec::new(), pick_menu: None }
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


/// A small key in the composer (icon, optional words).
fn small_key(id: impl Into<SharedString>, ic: Icon, words: Option<String>, enabled: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .flex_none()
        .h(px(30.0))
        .min_w(px(30.0))
        .px(px(if words.is_some() { 10.0 } else { 0.0 }))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .rounded(px(9.0))
        .border_1()
        .border_color(style::edge())
        .child(icon(ic, 15.0, if enabled { style::text() } else { style::faint() }))
        .children(words.map(|w| div().font_family(style::mono()).text_size(px(10.5)).text_color(if enabled { style::text() } else { style::faint() }).child(w)))
        .when(enabled, |d| d.bg(style::key()).cursor_pointer().hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit())).active(|s| s.bg(style::faint())))
}

impl Hub {
    /// What the composer does for the reader's session.
    pub fn composer_mode(&self) -> Mode {
        let Some(key) = self.reader.key() else { return Mode::Off(String::new()) };
        if self.is_current_os(&key) {
            return Mode::Os;
        }
        if key.0 == Harness::Os {
            return Mode::Off(t("os_earlier_hint").to_string());
        }
        if self.chat(&key).is_some() {
            return Mode::Chat;
        }
        if self.snap.live.iter().any(|l| l.session.as_ref() == Some(&key) && !l.in_app) {
            return Mode::Off(t("running_hint").to_string());
        }
        match self.reader.can.map(|c| c.chat) {
            Some(Ok(())) => Mode::Chat,
            Some(Err(why)) => Mode::Off(format!("{}  {}", why_text(why), t("resume_hint"))),
            None => Mode::Off(t("checking").to_string()),
        }
    }

    /// Whether the composer takes messages for the open session.
    pub fn composer_on(&self) -> bool {
        self.reader.open && matches!(self.composer_mode(), Mode::Os | Mode::Chat)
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
        self.composer.pick_menu = None;
        if self.composer_focused(window) {
            self.composer.picker = None;
            window.focus(&self.focus, cx);
        }
    }

    /// A permission ask arrived: the keyboard goes to the hub so Enter / S / A / Esc answer it.
    pub fn perm_arrived(&mut self, cx: &mut Context<Self>) {
        self.composer.picker = None;
        self.composer.pick_menu = None;
        self.perm_wants_focus = true;
        cx.notify();
    }

    fn on_input(&mut self, ev: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Submit(text) => self.send(text.clone(), window, cx),
            TextInputEvent::Cancel => match self.reader.key().filter(|k| self.chat_busy(k)) {
                Some(k) => self.chat_cancel(&k),
                None => self.blur_composer(window, cx),
            },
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

    /// A file becomes an attachment chip (the @query is removed); a folder is entered.
    fn picker_pick(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.composer.picker.as_ref() else { return };
        let Some(e) = p.entries.get(i) else { return };
        if e.dir {
            self.picker_open_at(i, window, cx);
            return;
        }
        let path = folder_path(&p.folder).join(&e.name);
        if !self.composer.files.contains(&path) {
            self.composer.files.push(path);
        }
        self.composer.input.update(cx, |input, cx| input.replace_mention("", window, cx));
        self.composer.picker = None;
        cx.notify();
    }

    fn picker_open_at(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.composer.picker.as_ref() else { return };
        let Some(e) = p.entries.get(i) else { return };
        if !e.dir {
            self.picker_pick(i, window, cx);
            return;
        }
        let text = format!("@{}{}/", p.folder, e.name);
        self.composer.input.update(cx, |input, cx| input.replace_mention(&text, window, cx));
        cx.notify();
    }

    /// The paperclip: opens the picker at home.
    fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_composer(window, cx);
        self.composer.input.update(cx, |input, cx| input.insert_at_caret("@", window, cx));
    }

    fn send(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.reader.key() else { return };
        if text.trim().is_empty() && self.composer.files.is_empty() {
            return;
        }
        match self.composer_mode() {
            Mode::Os => self.send_os(key, text, window, cx),
            Mode::Chat => {
                let cwd = self.reader.session.as_ref().map(|s| s.cwd.clone()).unwrap_or_default();
                let files = std::mem::take(&mut self.composer.files);
                let msg = if text.trim().is_empty() { t("see_files").to_string() } else { text.trim().to_string() };
                if self.chat_send(&key, &cwd, msg, files.clone(), cx) {
                    self.composer.picker = None;
                    self.composer.input.update(cx, |input, cx| input.clear(window, cx));
                } else {
                    self.composer.files = files;
                    self.set_status(t("chat_wait"), false, cx);
                }
            }
            Mode::Off(_) => {}
        }
    }

    /// The OS agent's inbox takes one line: attachments ride along as backticked paths.
    fn send_os(&mut self, key: (Harness, String), text: String, window: &mut Window, cx: &mut Context<Self>) {
        let mut full = text.trim().to_string();
        for f in std::mem::take(&mut self.composer.files) {
            full.push_str(&format!(" `{}`", f.display()));
        }
        let Some(line) = actions::message_line(&full) else { return };
        self.composer.picker = None;
        self.composer.input.update(cx, |input, cx| input.clear(window, cx));
        let users_before = self.reader.transcript.as_ref().filter(|_| self.reader_shows(&key)).map(|tr| user_turns(&tr.items));
        self.set_pending(Some(Pending { key: key.clone(), text: full.trim().to_string(), users_before }));
        let task = cx.background_executor().spawn(async move { actions::message_os_agent(&line) });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |v, window, cx| {
                match r {
                    Ok(()) => v.follow_reply(key, cx),
                    Err(e) => {
                        log::warn!("[send] {e}");
                        v.set_status(t("send_failed"), true, cx);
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

    /// Re-reads the transcript every second for FOLLOW_SECS so the OS agent's reply streams in; a newer
    /// send restarts the window. Afterwards the snapshot cadence takes over and a still-pending bubble is dropped.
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
                .child(icon(if e.dir { Icon::Folder } else { Icon::File }, 14.0, style::faint()))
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

    /// The chat's settings (model, mode, effort) as small dropdown keys, and the open menu.
    fn picks_el(&self, key: &(Harness, String), cx: &mut Context<Self>) -> (Option<AnyElement>, Option<AnyElement>) {
        let Some(c) = self.chat(key) else { return (None, None) };
        if c.picks.is_empty() {
            return (None, None);
        }
        let keys = c.picks.iter().enumerate().map(|(i, p)| {
            let open = self.composer.pick_menu == Some(i);
            div()
                .id(SharedString::from(format!("pickkey-{i}")))
                .h(px(24.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(if open { style::edge_lit() } else { style::edge() })
                .cursor_pointer()
                .hover(|s| s.bg(style::key()))
                .tooltip(tip(os_ui::sentence(&p.name)))
                .child(div().max_w(px(200.0)).truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(os_ui::sentence(&p.current_name())))
                .child(icon(Icon::ChevronDown, 12.0, style::faint()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.composer.pick_menu = if this.composer.pick_menu == Some(i) { None } else { Some(i) };
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        });
        let row = div().flex().flex_wrap().gap(px(6.0)).children(keys).into_any_element();
        let menu = self.composer.pick_menu.and_then(|i| c.picks.get(i).map(|p| (i, p))).map(|(i, p)| {
            let kc = key.clone();
            let opts = p.options.iter().map(|(v, n)| {
                let on = *v == p.current;
                let (v, kc) = (v.clone(), kc.clone());
                div()
                    .id(SharedString::from(format!("opt-{i}-{v}")))
                    .h(px(26.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(7.0))
                    .when(on, |d| d.bg(style::key_hover()))
                    .hover(|s| s.bg(style::key()))
                    .cursor_pointer()
                    .child(div().w(px(14.0)).when(on, |d| d.child(icon(Icon::Check, 14.0, style::text()))))
                    .child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(12.5)).text_color(if on { style::text() } else { style::muted() }).child(n.clone()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.chat_set(&kc, i, &v);
                            this.composer.pick_menu = None;
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
            });
            div()
                .absolute()
                .left_0()
                .bottom(relative(1.0))
                .pb(px(6.0))
                .child(
                    div()
                        .id("pick-menu")
                        .w(px(320.0))
                        .max_h(px(300.0))
                        .overflow_y_scroll()
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .rounded(px(12.0))
                        .bg(style::bg())
                        .border_1()
                        .border_color(style::edge_lit())
                        .on_mouse_down(MouseButton::Left, |_e, _w, cx| cx.stop_propagation())
                        .children(opts),
                )
                .into_any_element()
        });
        (Some(row), menu)
    }

    /// The permission ask of the open chat: what the agent wants and the answer keys.
    fn perm_el(&self, key: &(Harness, String)) -> Option<AnyElement> {
        let p = self.chat(key)?.perm.as_ref()?;
        let k = |cap: &str, words: &'static str| div().flex().items_center().gap(px(6.0)).child(div().px(px(5.0)).h(px(18.0)).flex().items_center().rounded(px(5.0)).border_1().border_color(style::edge_lit()).child(label(cap.to_string(), style::text()))).child(label(t(words), style::muted()));
        Some(
            div()
                .p(px(10.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .rounded(px(12.0))
                .bg(style::key())
                .border_1()
                // red: NEEDS-YOU (the agent waits for a permission answer)
                .border_color(style::red())
                .child(div().flex().items_center().gap(px(8.0)).child(label(t("allow_q"), style::red())).child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(p.title.clone())))
                .child(div().flex().flex_wrap().gap(px(14.0)).child(k("ENTER", "allow_once")).child(k("S", "allow_kind")).child(k("A", "allow_all")).child(k("ESC", "deny")))
                .into_any_element(),
        )
    }

    /// The line over the input: the chat's state, context use and cost.
    fn chat_status_el(&self, key: &(Harness, String), cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.chat(key)?;
        let (text, color, signin): (String, gpui::Rgba, bool) = match &c.phase {
            Phase::Starting => (t("chat_starting").into(), style::muted(), false),
            Phase::Loading => (t("chat_loading").into(), style::muted(), false),
            // red: NEEDS-YOU (the chat stopped working)
            Phase::Failed(k) => (t(k).into(), style::red(), *k == "needs_signin"),
            Phase::Ready | Phase::Busy => (String::new(), style::muted(), false),
        };
        let mut facts: Vec<String> = Vec::new();
        if let Some((used, size)) = c.context.filter(|c| c.1 > 0) {
            facts.push(format!("{} {} / {}", t("context"), crate::usage::tokens(used), crate::usage::tokens(size)));
        }
        if let Some((a, cur)) = &c.cost {
            facts.push(crate::usage::money(*a, cur));
        }
        if text.is_empty() && facts.is_empty() {
            return None;
        }
        let h = c.harness;
        let tok = c.tok;
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .px(px(4.0))
                .when(!text.is_empty(), |d| d.child(label(text, color)))
                .when(signin, |d| {
                    d.child(small_key("chat-signin", if crate::signin::in_app(h) { Icon::Lock } else { Icon::Terminal }, Some(t("sign_in").into()), true).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, w, cx| {
                            this.start_sign_in(h, w, cx);
                            this.chat_close(tok);
                            cx.stop_propagation();
                        }),
                    ))
                })
                .child(div().flex_1())
                .children(facts.into_iter().map(|f| label(f, style::faint())))
                .into_any_element(),
        )
    }

    /// The bottom of the reader: the composer where the session takes messages, a one-line hint elsewhere.
    pub fn composer_el(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(key) = self.reader.key() else { return div().into_any_element() };
        let mode = self.composer_mode();
        if let Mode::Off(hint) = mode {
            return div()
                .h(px(30.0))
                .flex_none()
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(style::edge())
                .child(icon(Icon::Info, 14.0, style::faint()))
                .child(label(hint, style::faint()).truncate())
                .into_any_element();
        }
        let busy = self.chat_busy(&key);
        let has_text = !self.composer.input.read(cx).text().trim().is_empty() || !self.composer.files.is_empty();
        let send_key = if busy {
            small_key("composer-stop", Icon::Stop, None, true).tooltip(tip_keys(t("stop"), "ESC")).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    if let Some(k) = this.reader.key() {
                        this.chat_cancel(&k);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
        } else {
            small_key("composer-send", Icon::ArrowUp, None, has_text).tooltip(tip_keys(t("send"), "ENTER")).when(has_text, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, w, cx| {
                        let text = this.composer.input.read(cx).text().to_string();
                        this.send(text, w, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            })
        };
        let attach_key = small_key("composer-attach", Icon::Paperclip, None, true).tooltip(tip(t("attach"))).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _e, w, cx| {
                this.attach(w, cx);
                cx.stop_propagation();
                cx.notify();
            }),
        );
        let chips = (!self.composer.files.is_empty()).then(|| {
            div().flex().flex_wrap().gap(px(4.0)).children(self.composer.files.iter().enumerate().map(|(i, f)| {
                let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                div()
                    .id(SharedString::from(format!("chip-{i}")))
                    .h(px(22.0))
                    .pl(px(7.0))
                    .pr(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(7.0))
                    .bg(style::key())
                    .border_1()
                    .border_color(style::edge())
                    .tooltip(tip(f.display().to_string()))
                    .child(icon(Icon::Paperclip, 12.0, style::muted()))
                    .child(label(name, style::text()))
                    .child(
                        div()
                            .id(SharedString::from(format!("chip-x-{i}")))
                            .size(px(16.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(style::key_hover()))
                            .child(icon(Icon::Close, 11.0, style::muted()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    if i < this.composer.files.len() {
                                        this.composer.files.remove(i);
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    )
            }))
        });
        let picker = self.picker_el(cx);
        let (picks, pick_menu) = if mode == Mode::Chat { self.picks_el(&key, cx) } else { (None, None) };
        let perm = self.perm_el(&key);
        let status = self.chat_status_el(&key, cx);
        div()
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .when(picker.is_some(), |d| d.key_context(PICKER_CONTEXT))
            .on_action(cx.listener(|this, _: &PickerUp, _w, cx| this.picker_move(-1, cx)))
            .on_action(cx.listener(|this, _: &PickerDown, _w, cx| this.picker_move(1, cx)))
            .on_action(cx.listener(|this, _: &PickerOpen, w, cx| {
                let sel = this.composer.picker.as_ref().map_or(0, |p| p.sel);
                this.picker_open_at(sel, w, cx)
            }))
            .on_action(cx.listener(|this, _: &PickerPick, w, cx| {
                let sel = this.composer.picker.as_ref().map_or(0, |p| p.sel);
                this.picker_pick(sel, w, cx)
            }))
            .on_action(cx.listener(|this, _: &PickerClose, _w, cx| {
                this.composer.picker = None;
                cx.notify();
            }))
            .children(perm)
            .children(status)
            .children(chips)
            .child(
                div()
                    .relative()
                    .children(picker)
                    .child(
                        div()
                            .p(px(8.0))
                            .pl(px(10.0))
                            .flex()
                            .items_end()
                            .gap(px(8.0))
                            .rounded(px(12.0))
                            .bg(style::bg()) // the field being typed in: sunken on the desk
                            .border_1()
                            .border_color(if self.composer_focused(window) { style::edge_lit() } else { style::edge() })
                            .child(div().flex_1().min_w_0().pb(px(6.0)).child(self.composer.input.clone()))
                            .child(attach_key)
                            .child(send_key),
                    ),
            )
            .children(picks.map(|p| div().relative().children(pick_menu).child(p)))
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
