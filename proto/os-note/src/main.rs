//! os-note: the note view. `os-note <note>` opens one note of the user's vault (os-notes: ~/Notes, or the
//! vault Obsidian has open) in the OS's look; `<note>` is a vault path ("Projects/Plan.md") or a
//! `[[wikilink]]` target ("Plan"). The Markdown is os-ui's (md.rs, the reader the scroll and the note
//! tiles use): headings, lists, task boxes, quotes, code, tables, rules; `[[wikilinks]]` navigate in
//! place (the back key returns), `#tags` read as links, a task box ticks its line in the file (one
//! character, so Obsidian sees it at once) and the notes that link here are listed at the foot.
//!
//! The note's file is watched (inotify): a save in Obsidian shows at once. Keys: Esc or Ctrl+W closes,
//! Alt+Left goes back, arrows and Page keys scroll. Hyprland floats it (window rule `os-note`).
mod i18n;

use gpui::{
    div, font, point, prelude::*, px, size, App, Bounds, Context, FocusHandle, FontWeight, InteractiveText, KeyDownEvent, MouseButton, ScrollHandle,
    SharedString, TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use i18n::t;
use os_notes::Vault;
use os_ui::icons::{icon, tip, Icon};
use os_ui::md::{self, Block, Marker};
use os_ui::style;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

const HEAD_H: f32 = 44.0;
/// The reading column.
const COLUMN: f32 = 640.0;
const BODY: f32 = style::size::BODY;
const LH: f32 = 22.0;
const GAP: f32 = 10.0;
const ITEM_GAP: f32 = 4.0;
const MARK_W: f32 = 22.0;
const INDENT: f32 = 18.0;
/// One arrow key's scroll (px).
const STEP: f32 = 64.0;

/// What the view shows: a note that exists, or the name of one not written yet.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Opened {
    /// Vault-relative path (with .md).
    pub rel: String,
    pub exists: bool,
}

/// The note `arg` names: an existing vault path, else the note a wikilink to it reaches, else a new
/// note of that name (shown empty, written only when the user asks).
pub(crate) fn resolve(vault: &Vault, arg: &str) -> Result<Opened, String> {
    let arg = arg.trim().trim_start_matches("wiki:");
    let arg = arg.split(['#', '|']).next().unwrap_or(arg).trim();
    if let Ok(p) = vault.path(arg) {
        if p.is_file() {
            return Ok(Opened { rel: vault.rel(&p).unwrap_or_else(|| arg.to_string()), exists: true });
        }
    }
    let notes = vault.notes();
    if let Some(rel) = vault.find(arg, &notes) {
        return Ok(Opened { rel, exists: true });
    }
    let clean = Vault::clean(arg)?;
    Ok(Opened { rel: clean.to_string_lossy().replace('\\', "/"), exists: false })
}

/// Obsidian's address for a note of a vault (its vault is named by its folder).
pub(crate) fn obsidian_uri(vault: &std::path::Path, rel: &str) -> String {
    let name = vault.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    format!("obsidian://open?vault={}&file={}", encode(&name), encode(rel.trim_end_matches(".md")))
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

struct Note {
    vault: Vault,
    open: Opened,
    text: String,
    title: String,
    blocks: Vec<(Block, usize)>,
    backlinks: Vec<(String, String)>,
    history: Vec<String>,
    error: Option<String>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The watcher's channel: a write to the shown note wakes the view.
    watch: async_channel::Sender<PathBuf>,
}

impl Note {
    fn load(&mut self) {
        self.error = None;
        self.text = if self.open.exists { self.vault.read(&self.open.rel).unwrap_or_else(|e| {
            self.error = Some(e);
            String::new()
        }) } else { String::new() };
        self.title = os_notes::title(&self.open.rel, &self.text);
        self.blocks = md::blocks_with(&self.text, true);
        self.backlinks = if self.open.exists {
            self.vault
                .links_of(&self.open.rel)
                .map(|l| l.backlinks.into_iter().map(|b| (os_notes::title(&b, &self.vault.read(&b).unwrap_or_default()), b)).collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if let Ok(p) = self.vault.path(&self.open.rel) {
            let _ = self.watch.try_send(p);
        }
    }

    fn go(&mut self, target: &str, cx: &mut Context<Self>) {
        match resolve(&self.vault, target) {
            Ok(open) if open.rel != self.open.rel => {
                self.history.push(self.open.rel.clone());
                self.open = open;
                self.scroll.set_offset(point(px(0.0), px(0.0)));
                self.load();
            }
            Ok(_) => {}
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.history.pop() {
            if let Ok(open) = resolve(&self.vault, &prev) {
                self.open = open;
                self.scroll.set_offset(point(px(0.0), px(0.0)));
                self.load();
            }
        }
        cx.notify();
    }

    fn tick(&mut self, line: usize, cx: &mut Context<Self>) {
        match self.vault.toggle(&self.open.rel, line) {
            Ok(_) => self.load(),
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    /// Writes the note not made yet: its name as a heading.
    fn create(&mut self, cx: &mut Context<Self>) {
        let name = self.open.rel.rsplit('/').next().unwrap_or(&self.open.rel).trim_end_matches(".md").to_string();
        match self.vault.create(&self.open.rel, &format!("# {name}\n\n")) {
            Ok(rel) => {
                self.open = Opened { rel, exists: true };
                self.load();
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    fn link(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Some(target) = url.strip_prefix("wiki:") {
            self.go(target, cx);
        } else if url.starts_with("https://") || url.starts_with("http://") {
            spawn(Command::new("xdg-open").arg(url));
        } else if !url.starts_with("tag:") && url.ends_with(".md") && !url.contains("://") {
            // A Markdown link to another note, relative to the vault.
            self.go(&url.replace("%20", " "), cx);
        }
    }

    fn scroll_by(&mut self, dy: f32, cx: &mut Context<Self>) {
        let (now, max) = (self.scroll.offset(), self.scroll.max_offset());
        let y = (f32::from(now.y) - dy).clamp(-f32::from(max.y), 0.0);
        self.scroll.set_offset(point(now.x, px(y)));
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let page = f32::from(self.scroll.bounds().size.height) - 2.0 * STEP;
        match ks.key.as_str() {
            "escape" => window.remove_window(),
            "w" if ks.modifiers.control => window.remove_window(),
            "left" if ks.modifiers.alt => self.back(cx),
            "up" | "k" => self.scroll_by(-STEP, cx),
            "down" | "j" => self.scroll_by(STEP, cx),
            "pageup" => self.scroll_by(-page.max(STEP), cx),
            "pagedown" | "space" => self.scroll_by(if ks.modifiers.shift { -page.max(STEP) } else { page.max(STEP) }, cx),
            "home" => self.scroll_by(f32::MIN / 4.0, cx),
            "end" => self.scroll_by(f32::MAX / 4.0, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// A header key: 24 px, icon-first, its words in the tooltip (the scroll's keys).
    fn key(id: &'static str, glyph: Icon, words: &'static str) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(24.0))
            .rounded(px(6.0))
            .bg(style::key())
            .border_1()
            .border_color(style::edge())
            .cursor_pointer()
            .hover(|s| s.border_color(style::edge_lit()))
            .tooltip(tip(words))
            .child(icon(glyph, 13.0, style::text()))
    }

    fn header(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let mut head = div()
            .id("head")
            .h(px(HEAD_H))
            .flex_none()
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .on_mouse_down(MouseButton::Left, |_e, window, _cx| window.start_window_move());
        if !self.history.is_empty() {
            head = head.child(Self::key("back", Icon::ArrowLeft, t("back")).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    cx.stop_propagation();
                    this.back(cx);
                }),
            ));
        } else {
            head = head.child(icon(Icon::FileText, 14.0, style::muted()));
        }
        head.child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(self.title.clone()))
            .child(div().flex_none().max_w(px(220.0)).truncate().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(self.open.rel.clone()))
            .child(div().w(px(4.0)))
            .when(!self.open.exists, |d| {
                d.child(Self::key("create", Icon::FilePlus, t("create")).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        cx.stop_propagation();
                        this.create(cx);
                    }),
                ))
            })
            .child(Self::key("obsidian", Icon::ExternalLink, t("obsidian")).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    cx.stop_propagation();
                    spawn(Command::new("xdg-open").arg(obsidian_uri(&this.vault.root, &this.open.rel)));
                }),
            ))
            .child(
                // red: DESTRUCTIVE (only while hovered, like the window controls)
                Self::key("close", Icon::Close, t("close")).hover(|s| s.border_color(style::red())).on_mouse_down(MouseButton::Left, |_e, window, cx| {
                    cx.stop_propagation();
                    window.remove_window();
                }),
            )
    }

    /// One block's inline Markdown, its links pressable (wikilinks navigate, tags are links too).
    fn inline(&self, src: &str, size: f32, lh: f32, ink: gpui::Rgba, weight: FontWeight, id: String, cx: &mut Context<Self>) -> gpui::AnyElement {
        let (text, runs, links) = md::inline_vault(src);
        let base = gpui::Font { weight, ..font(style::sans()) };
        let styled = md::styled_runs(text, &runs, base, font(style::mono()), ink.into(), style::muted().into(), style::key().into());
        let d = div().min_w_0().text_size(px(size)).line_height(px(lh)).text_color(ink);
        if links.is_empty() {
            return d.child(styled).into_any_element();
        }
        let (ranges, urls): (Vec<_>, Vec<_>) = links.into_iter().unzip();
        let view = cx.entity().downgrade();
        let text = InteractiveText::new(SharedString::from(id), styled).on_click(ranges, move |ix, _w, app| {
            let url = urls[ix].clone();
            let _ = view.update(app, |v, cx| v.link(&url, cx));
        });
        d.child(text).into_any_element()
    }

    fn label(text: &str) -> gpui::Div {
        div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(style::muted()).child(text.to_uppercase())
    }

    fn block(&self, b: &Block, line: usize, n: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let id = |s: &str| format!("b{n}-{s}");
        match b {
            Block::Heading(1, t) => div().pt(px(6.0)).child(self.inline(t, style::size::TITLE, 30.0, style::text(), FontWeight::SEMIBOLD, id("h"), cx)).into_any_element(),
            Block::Heading(2, t) => div().pt(px(10.0)).child(self.inline(t, style::size::LEAD, 24.0, style::text(), FontWeight::SEMIBOLD, id("h"), cx)).into_any_element(),
            // A deeper heading is a mono label, the instrument's voice.
            Block::Heading(_, t) => div().pt(px(8.0)).h(px(LH)).flex().items_center().child(Self::label(&md::inline(t).0)).into_any_element(),
            Block::Para(t) => self.inline(t, BODY, LH, style::text(), FontWeight::NORMAL, id("p"), cx),
            Block::Item { depth, marker, text: t } => {
                let mark = div().flex_none().w(px(MARK_W)).h(px(LH)).flex().items_center();
                let (mark, done) = match marker {
                    Marker::Bullet => (mark.child(div().size(px(4.0)).bg(style::muted())), false),
                    Marker::Number(n) => (mark.child(Self::label(n)), false),
                    Marker::Task(done) => {
                        let tick = div().size(px(14.0)).rounded(px(4.0)).border_1().flex().items_center().justify_center();
                        let tick = if *done { tick.bg(style::text()).border_color(style::text()).child(icon(Icon::Check, 11.0, style::bg())) } else { tick.border_color(style::faint()) };
                        let key = div().id(SharedString::from(id("task"))).rounded(px(4.0)).cursor_pointer().hover(|s| s.bg(style::key())).child(tick).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                cx.stop_propagation();
                                this.tick(line, cx);
                            }),
                        );
                        (mark.child(key), *done)
                    }
                };
                // A done task reads as the Checklist's: muted and struck through.
                let (ink, shown) = if done { (style::muted(), format!("~~{t}~~")) } else { (style::text(), t.clone()) };
                div().flex().pl(px(*depth as f32 * INDENT)).child(mark).child(div().flex_1().min_w_0().child(self.inline(&shown, BODY, LH, ink, FontWeight::NORMAL, id("i"), cx))).into_any_element()
            }
            // The quote bar is the Markdown quote's own mark.
            Block::Quote(t) => div()
                .flex()
                .gap(px(12.0))
                .child(div().flex_none().w(px(2.0)).rounded_full().bg(style::faint()))
                .child(div().flex_1().min_w_0().child(self.inline(t, BODY, LH, style::muted(), FontWeight::NORMAL, id("q"), cx)))
                .into_any_element(),
            Block::Code { lines, .. } => div()
                .id(SharedString::from(id("code")))
                .overflow_x_scroll()
                .p(px(10.0))
                .rounded(px(10.0))
                .bg(style::key())
                .font_family(style::mono())
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(style::text())
                .children(lines.iter().map(|x| div().whitespace_nowrap().child(if x.is_empty() { " ".to_string() } else { x.clone() })))
                .into_any_element(),
            Block::Table { head, rows, .. } => {
                let cells = |r: &[String], head: bool| {
                    div().flex().gap(px(GAP)).children(r.iter().map(|c| {
                        let cell = div().flex_1().min_w_0().h(px(LH)).flex().items_center().overflow_hidden();
                        if head {
                            cell.child(Self::label(&md::inline(c).0))
                        } else {
                            cell.child(div().truncate().font_family(style::sans()).text_size(px(BODY)).text_color(style::text()).child(md::inline(c).0))
                        }
                    }))
                };
                div().flex().flex_col().child(cells(head, true)).children(rows.iter().map(|r| div().border_t_1().border_color(style::edge()).child(cells(r, false)))).into_any_element()
            }
            Block::Rule => div().py(px(6.0)).child(div().h(px(1.0)).w_full().bg(style::edge())).into_any_element(),
        }
    }

    fn page(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut col = div().w_full().max_w(px(COLUMN)).px(px(36.0)).pt(px(24.0)).pb(px(40.0)).flex().flex_col();
        let line = |s: &'static str| div().font_family(style::sans()).text_size(px(BODY)).text_color(style::muted()).child(s);
        if let Some(e) = &self.error {
            col = col.child(div().pb(px(GAP)).font_family(style::sans()).text_size(px(BODY)).text_color(style::red()).child(e.clone()));
        }
        if !self.open.exists {
            return col.child(line(t("missing")));
        }
        if self.blocks.is_empty() {
            col = col.child(line(t("empty")));
        }
        for (n, (b, at)) in self.blocks.iter().enumerate() {
            let tight = n > 0 && matches!(b, Block::Item { .. }) && matches!(self.blocks[n - 1].0, Block::Item { .. });
            let gap = if n == 0 { 0.0 } else if tight { ITEM_GAP } else { GAP };
            col = col.child(div().pt(px(gap)).min_w_0().child(self.block(b, *at, n, cx)));
        }
        if !self.backlinks.is_empty() {
            col = col.child(div().mt(px(28.0)).h(px(1.0)).bg(style::edge())).child(div().pt(px(14.0)).pb(px(6.0)).child(Self::label(t("backlinks"))));
            for (i, (title, rel)) in self.backlinks.iter().enumerate() {
                let rel = rel.clone();
                col = col.child(
                    div()
                        .id(SharedString::from(format!("back-{i}")))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(8.0))
                        .h(px(30.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(style::key()))
                        .child(icon(Icon::FileText, 13.0, style::muted()))
                        .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(BODY)).text_color(style::text()).child(title.clone()))
                        .child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(rel.clone()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                cx.stop_propagation();
                                this.go(&rel, cx);
                            }),
                        ),
                );
            }
        }
        col
    }
}

impl gpui::Render for Note {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.page(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(os_ui::chrome::window_fill())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(self.header(cx))
            .child(
                div().flex_1().min_h_0().mx(px(8.0)).mb(px(8.0)).rounded(px(8.0)).overflow_hidden().bg(style::tile()).border_1().border_color(style::edge()).child(
                    div().id("page").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(div().w_full().flex().justify_center().child(page)),
                ),
            )
    }
}

/// Starts a program and reaps it on its own thread (no zombie, the UI never waits).
fn spawn(cmd: &mut Command) {
    if let Ok(mut child) = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let Some(arg) = std::env::args().nth(1).filter(|a| !a.starts_with('-')) else {
        eprintln!("{}", t("usage"));
        std::process::exit(2);
    };
    let vault = Vault::open();
    if !vault.exists() {
        eprintln!("os-note: {}", t("no_vault"));
        std::process::exit(1);
    }
    let open = match resolve(&vault, &arg) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("os-note: {e}");
            std::process::exit(2);
        }
    };
    gpui_platform::application().run(move |cx: &mut App| {
        os_ui::look::watch(cx);
        let bounds = Bounds::centered(None, size(px(720.0), px(820.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some(t("title").into()), ..Default::default() }),
            app_id: Some("os-note".into()),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        // The note shown is watched; each note opened sends its path here (one watcher thread each).
        let (path_tx, path_rx) = async_channel::unbounded::<PathBuf>();
        let (wake_tx, wake_rx) = async_channel::bounded::<()>(1);
        let window = cx
            .open_window(options, |window, cx| {
                let view = cx.new(|cx| {
                    let mut n = Note {
                        vault: vault.clone(),
                        open: open.clone(),
                        text: String::new(),
                        title: String::new(),
                        blocks: Vec::new(),
                        backlinks: Vec::new(),
                        history: Vec::new(),
                        error: None,
                        focus: cx.focus_handle(),
                        scroll: ScrollHandle::new(),
                        watch: path_tx.clone(),
                    };
                    n.load();
                    n
                });
                window.focus(&view.read(cx).focus.clone(), cx);
                view
            })
            .expect("could not open the note window");
        std::thread::spawn(move || {
            let mut watched = std::collections::HashSet::new();
            while let Ok(path) = path_rx.recv_blocking() {
                if watched.insert(path.clone()) {
                    let tx = wake_tx.clone();
                    let _ = os_ui::fswatch::spawn(vec![path], move || {
                        let _ = tx.try_send(());
                    });
                }
            }
        });
        cx.spawn(async move |cx| {
            while wake_rx.recv().await.is_ok() {
                // Let a save settle (Obsidian writes through a temp file).
                cx.background_executor().timer(Duration::from_millis(80)).await;
                let _ = window.update(cx, |view, _w, cx| {
                    view.load();
                    cx.notify();
                });
            }
        })
        .detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(files: &[(&str, &str)]) -> (PathBuf, Vault) {
        let dir = std::env::temp_dir().join(format!("os-note-test-{}-{}", std::process::id(), files.len()));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        std::fs::create_dir_all(&dir).unwrap();
        (dir.clone(), Vault::at(dir))
    }

    #[test]
    fn a_note_is_found_by_path_or_by_its_wikilink_name() {
        let (dir, v) = temp(&[("Projects/Garden Plan.md", "# Garden"), ("Home.md", "x")]);
        assert_eq!(resolve(&v, "Projects/Garden Plan.md").unwrap(), Opened { rel: "Projects/Garden Plan.md".into(), exists: true });
        assert_eq!(resolve(&v, "garden plan").unwrap().rel, "Projects/Garden Plan.md");
        assert_eq!(resolve(&v, "wiki:Home#Top").unwrap().rel, "Home.md");
        assert_eq!(resolve(&v, "New idea").unwrap(), Opened { rel: "New idea.md".into(), exists: false });
        assert!(resolve(&v, "../etc/passwd").is_err());
        if dir.to_string_lossy().contains("os-note-test-") {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn obsidian_opens_the_same_note() {
        assert_eq!(obsidian_uri(std::path::Path::new("/home/ada/Notes"), "Projects/Garden Plan.md"), "obsidian://open?vault=Notes&file=Projects%2FGarden%20Plan");
    }
}
