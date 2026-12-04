//! Transcript reader: grows out of the selected row and morphs into a right-hand module. The row's
//! keycap and title are a shared element: they travel and scale into the panel header while the row's
//! background becomes the panel; secondary content fades in after the geometry is mostly there.
//! Geometry rides an OPEN spring (CLOSE when it retracts), content opacity SNAP, expanding chips POP.
//! The transcript is a virtualized list (only the visible blocks are built per frame); after it come the
//! in-app chat's turns (streaming) and the OS composer's pending bubble. Frames only while something moves.
use crate::actions::{self, Why};
use crate::chat::Turn;
use crate::composer::user_turns;
use crate::i18n::t;
use crate::model::*;
use crate::{claude, codex, hhmm, keycap, label, opencode, Hub, INNER, PAD, ROW_H};
use gpui::{
    div, font, list, prelude::*, px, AnyElement, ClipboardItem, Context, Div, FollowMode, Font, FontWeight, ListAlignment, ListState, MouseButton,
    MouseDownEvent, SharedString, StyledText, TextRun, Window,
};
use os_ui::icons::{icon, tip, tip_keys, Icon};
use os_ui::motion::{Animated, Preset, Spring};
use os_ui::style;
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

/// While a session is live, its transcript is re-read at most this often.
const RELOAD_EVERY: Duration = Duration::from_secs(5);
/// Show READING… only when a load takes longer than this.
const READING_DELAY: Duration = Duration::from_millis(150);
/// Pressed-key feedback stays this long.
const FLASH: Duration = Duration::from_millis(1200);

/// Where the reader grows from: the rect, plus the shared elements (keycap, title) inside it.
#[derive(Clone, Copy)]
pub struct Origin {
    pub rect: (f32, f32, f32, f32),
    pub cap: (f32, f32),
    /// Title left, top, width.
    pub title: (f32, f32, f32),
    pub title_size: f32,
    pub radius: f32,
    pub bg: gpui::Rgba,
    /// A list row: its right-hand columns fade out as it grows.
    pub row: bool,
}

impl Origin {
    fn zero() -> Self {
        Origin { rect: (0.0, 0.0, 0.0, 0.0), cap: (0.0, 0.0), title: (0.0, 0.0, 0.0), title_size: 13.0, radius: 8.0, bg: style::key_hover(), row: true }
    }
}

#[derive(Clone, Copy)]
struct Flash {
    key: Key,
    ok: bool,
    tok: u64,
}

/// A rendered unit of the transcript: one item, or a run of consecutive tool calls.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Item(usize),
    Tools(usize, usize),
}

pub fn build_blocks(items: &[Item]) -> Vec<Block> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < items.len() {
        if matches!(items[i], Item::Tool { .. }) {
            let mut j = i;
            while j < items.len() && matches!(items[j], Item::Tool { .. }) {
                j += 1;
            }
            out.push(if j - i >= 2 { Block::Tools(i, j) } else { Block::Item(i) });
            i = j;
        } else {
            out.push(Block::Item(i));
            i += 1;
        }
    }
    out
}

/// The reader's keys, in Alt+digit order.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Resume,
    CopyId,
    OpenFolder,
    Ask,
    Rename,
    Export,
    Delete,
}

const KEYS: [(Key, Icon, &str); 7] = [
    (Key::Resume, Icon::Terminal, "resume"),
    (Key::CopyId, Icon::Copy, "copy_id"),
    (Key::OpenFolder, Icon::FolderOpen, "open_folder"),
    (Key::Ask, Icon::Ask, "ask"),
    (Key::Rename, Icon::Rename, "rename"),
    (Key::Export, Icon::Download, "export"),
    (Key::Delete, Icon::Trash, "delete"),
];

/// What the open session allows, checked off the UI thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Can {
    pub resume: Result<(), Why>,
    pub folder: Result<(), Why>,
    /// The in-app chat (an ACP agent for the harness, a folder to run it in).
    pub chat: Result<(), Why>,
}

pub struct Reader {
    pub open: bool,
    /// Geometry progress: 0 = the origin, 1 = the docked panel.
    p: Spring,
    /// Header content opacity.
    c: Spring,
    /// Transcript opacity (fades out while a new transcript loads, back in when it arrives).
    tx: Spring,
    origin: Origin,
    pub session: Option<Session>,
    pub transcript: Option<Transcript>,
    /// Session the shown transcript belongs to (it can lag behind `session` during a reselect).
    tx_key: Option<(Harness, String)>,
    blocks: Vec<Block>,
    pub list: ListState,
    gen: u64,
    /// A newer transcript is loading; the old one stays visible and fades.
    pending: bool,
    show_reading: bool,
    /// Expanded chips / notes / tool groups, by stable id, and their open/close springs.
    expanded: HashSet<String>,
    anim: HashMap<String, Spring>,
    pub can: Option<Can>,
    flash: Option<Flash>,
    flash_tok: u64,
    last_load: Option<Instant>,
    reload_queued: bool,
    /// List entries after the transcript blocks (chat turns, the pending bubble).
    tail_n: usize,
}

impl Reader {
    pub fn new() -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(600.0));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            open: false,
            p: Spring::ratio(Preset::Open, 0.0),
            c: Spring::ratio(Preset::Snap, 0.0),
            tx: Spring::ratio(Preset::Snap, 0.0),
            origin: Origin::zero(),
            session: None,
            transcript: None,
            tx_key: None,
            blocks: Vec::new(),
            list,
            gen: 0,
            pending: false,
            show_reading: false,
            expanded: HashSet::new(),
            anim: HashMap::new(),
            can: None,
            flash: None,
            flash_tok: 0,
            last_load: None,
            reload_queued: false,
            tail_n: 0,
        }
    }

    pub fn key(&self) -> Option<(Harness, String)> {
        self.session.as_ref().map(Session::key)
    }

    pub fn progress(&self) -> f32 {
        self.p.get().clamp(0.0, 1.0)
    }

    /// Expansion progress of an id (0 closed, 1 open).
    fn prog(&self, id: &str) -> f32 {
        match self.anim.get(id) {
            Some(s) => s.get().clamp(0.0, 1.0),
            None if self.expanded.contains(id) => 1.0,
            None => 0.0,
        }
    }

    fn toggle(&mut self, id: &str) {
        let open = !self.expanded.remove(id);
        if open {
            self.expanded.insert(id.to_string());
        }
        let s = self.anim.entry(id.to_string()).or_insert_with(|| Spring::ratio(Preset::Pop, if open { 0.0 } else { 1.0 }));
        s.to_with(if open { 1.0 } else { 0.0 }, if open { Preset::Pop } else { Preset::Close });
    }
}

/// Docked reader width for a main-area width.
pub fn reader_w(mw: f32) -> f32 {
    if overlays(mw) {
        return (mw - PAD * 2.0).max(1.0);
    }
    (mw * 0.58).clamp(380.0, 800.0).min((mw - PAD * 2.0 - 300.0).max(320.0))
}

/// Too narrow for the list and the reader side by side: the reader covers the list.
pub fn overlays(mw: f32) -> bool {
    mw < 640.0
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn mix(a: gpui::Rgba, b: gpui::Rgba, t: f32) -> gpui::Rgba {
    gpui::Rgba { r: lerp(a.r, b.r, t), g: lerp(a.g, b.g, t), b: lerp(a.b, b.b, t), a: lerp(a.a, b.a, t) }
}

pub fn why_text(w: Why) -> String {
    match w {
        Why::ShellOwned => t("why_shell").to_string(),
        Why::NoFolder => t("why_folder").to_string(),
        Why::NoProgram(p) => format!("{p} {}", t("why_program")),
        Why::BadId => t("why_id").to_string(),
        Why::Running => t("why_running").to_string(),
    }
}

/// i18n label of a note key; unknown keys (literal commands) are shown in ASCII upper case.
pub fn note_label(key: &str) -> String {
    const KNOWN: [&str; 21] = [
        "compacted",
        "api_error",
        "auth_error",
        "output_length",
        "context_overflow",
        "rate_limit",
        "aborted",
        "error",
        "skipped",
        "read_failed",
        "os_event",
        "os_heartbeat",
        "os_brief",
        "shell_input",
        "tools",
        "failed_n",
        "refused",
        "turn_limit",
        "agent_exited",
        "needs_signin",
        "chat_failed",
    ];
    KNOWN.iter().find(|k| **k == key).map(|k| t(k).to_string()).unwrap_or_else(|| key.to_ascii_uppercase())
}

/// The line icon of a tool, by its name or ACP kind.
pub fn tool_icon(name: &str) -> Icon {
    let n = name.to_ascii_lowercase();
    match n.as_str() {
        "bash" | "shell" | "exec_command" | "local_shell" | "execute" | "container.exec" => Icon::Terminal,
        "read" | "view" | "cat" => Icon::FileText,
        "edit" | "write" | "multiedit" | "apply_patch" | "patch" | "notebookedit" | "delete" | "move" => Icon::Rename,
        "grep" | "glob" | "search" | "list" | "ls" | "find" => Icon::Search,
        "webfetch" | "fetch" | "websearch" | "web_search" => Icon::Link,
        "todowrite" | "todo" | "think" | "task" | "agent" => Icon::List,
        _ => Icon::Wand,
    }
}

// ---------- minimal markdown ----------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Span {
    Plain,
    Bold,
    Code,
}

/// Inline markdown of one line: **bold**, __bold__, `code`, [text](url) -> text. Returns the visible text
/// and its runs as (byte length, kind), covering the text exactly.
pub fn inline_runs(line: &str) -> (String, Vec<(usize, Span)>) {
    let mut out = String::new();
    let mut runs: Vec<(usize, Span)> = Vec::new();
    fn push(out: &mut String, runs: &mut Vec<(usize, Span)>, s: &str, sp: Span) {
        if s.is_empty() {
            return;
        }
        out.push_str(s);
        match runs.last_mut() {
            Some(last) if last.1 == sp => last.0 += s.len(),
            _ => runs.push((s.len(), sp)),
        }
    }
    let mut rest = line;
    let mut bold: Option<&str> = None;
    while !rest.is_empty() {
        let cur = if bold.is_some() { Span::Bold } else { Span::Plain };
        let next = rest.char_indices().find(|(i, c)| matches!(c, '`' | '[') || rest[*i..].starts_with("**") || rest[*i..].starts_with("__"));
        let Some((i, c)) = next else {
            push(&mut out, &mut runs, rest, cur);
            break;
        };
        push(&mut out, &mut runs, &rest[..i], cur);
        let r = &rest[i..];
        if c == '`' {
            match r[1..].find('`') {
                Some(z) if z > 0 => {
                    push(&mut out, &mut runs, &r[1..1 + z], Span::Code);
                    rest = &r[2 + z..];
                }
                _ => {
                    push(&mut out, &mut runs, "`", cur);
                    rest = &r[1..];
                }
            }
        } else if c == '[' {
            let link = r.find("](").and_then(|close| r[close + 2..].find(')').map(|end| (close, close + 2 + end + 1)));
            match link {
                Some((close, after)) if close > 1 && !r[1..close].contains('[') => {
                    push(&mut out, &mut runs, &r[1..close], cur);
                    rest = &r[after..];
                }
                _ => {
                    push(&mut out, &mut runs, "[", cur);
                    rest = &r[1..];
                }
            }
        } else {
            let tok = &r[..2];
            let at_word_start = out.chars().last().map_or(true, |p| !p.is_alphanumeric() && p != '_');
            match bold {
                Some(open) if open == tok => {
                    bold = None;
                    rest = &r[2..];
                }
                None if (tok == "**" || at_word_start) && r[2..].contains(tok) && !r[2..].starts_with(' ') => {
                    bold = Some(if tok == "**" { "**" } else { "__" });
                    rest = &r[2..];
                }
                _ => {
                    push(&mut out, &mut runs, tok, cur);
                    rest = &r[2..];
                }
            }
        }
    }
    (out, runs)
}

fn styled(line: &str, color: gpui::Rgba, all_bold: bool) -> StyledText {
    let (text, runs) = inline_runs(line);
    let sans = font(style::sans());
    let runs = runs
        .into_iter()
        .map(|(len, sp)| {
            let f = match sp {
                Span::Code => font(style::mono()),
                Span::Bold => Font { weight: FontWeight::BOLD, ..sans.clone() },
                Span::Plain if all_bold => Font { weight: FontWeight::BOLD, ..sans.clone() },
                Span::Plain => sans.clone(),
            };
            TextRun {
                len,
                font: f,
                color: color.into(),
                background_color: (sp == Span::Code).then(|| style::key().into()),
                underline: None,
                strikethrough: None,
            }
        })
        .collect();
    StyledText::new(text).with_runs(runs)
}

/// Markdown-ish text: headings, bullets, numbered items, quotes, inline styles, and fenced code in a
/// framed block that scrolls sideways instead of clipping.
fn markdown(text: &str, size: f32, color: gpui::Rgba, id: &str) -> Div {
    let mut col = div().flex().flex_col().gap(px(3.0)).min_w_0();
    let mut code: Option<Vec<String>> = None;
    let mut blocks = 0;
    let lh = size + 6.0;
    let code_block = |lines: Vec<String>, n: usize| {
        div()
            .id(SharedString::from(format!("{id}-code-{n}")))
            .flex()
            .overflow_x_scroll()
            .rounded(px(8.0))
            .bg(style::bg())
            .border_1()
            .border_color(style::edge())
            .p(px(8.0))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .font_family(style::mono())
                    .text_size(px(size - 2.0))
                    .line_height(px(size + 3.0))
                    .text_color(style::muted())
                    .children(lines.into_iter().map(|l| div().whitespace_nowrap().child(if l.is_empty() { " ".to_string() } else { l }))),
            )
    };
    for raw in text.lines() {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("```") {
            match code.take() {
                Some(lines) => {
                    col = col.child(code_block(lines, blocks));
                    blocks += 1;
                }
                None => code = Some(Vec::new()),
            }
            continue;
        }
        if let Some(lines) = code.as_mut() {
            lines.push(raw.replace('\t', "    "));
            continue;
        }
        if trimmed.is_empty() {
            col = col.child(div().h(px(4.0)));
            continue;
        }
        let indent = ((raw.len() - trimmed.len()) / 2).min(4) as f32 * 14.0;
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            let bump = match hashes {
                1 => 3.0,
                2 => 2.0,
                _ => 1.0,
            };
            col = col.child(
                div().pt(px(4.0)).text_size(px(size + bump)).line_height(px(size + bump + 6.0)).text_color(style::text()).child(styled(trimmed[hashes..].trim(), style::text(), true)),
            );
            continue;
        }
        let bullet = ["- ", "* ", "+ "].iter().find_map(|b| trimmed.strip_prefix(b));
        let numbered = {
            let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
            (digits > 0 && digits < 4 && trimmed[digits..].starts_with(". ")).then(|| (&trimmed[..digits], &trimmed[digits + 2..]))
        };
        let line_el = |s: &str| div().flex_1().min_w_0().text_size(px(size)).line_height(px(lh)).text_color(color).child(styled(s, color, false));
        if let Some(rest) = bullet {
            col = col.child(
                div()
                    .flex()
                    .pl(px(indent + 2.0))
                    .gap(px(9.0))
                    .child(div().flex_none().h(px(lh)).flex().items_center().child(div().size(px(4.0)).rounded_full().bg(style::faint())))
                    .child(line_el(rest)),
            );
        } else if let Some((n, rest)) = numbered {
            col = col.child(
                div()
                    .flex()
                    .pl(px(indent))
                    .gap(px(7.0))
                    .child(div().flex_none().h(px(lh)).flex().items_center().child(label(format!("{n}."), style::faint())))
                    .child(line_el(rest)),
            );
        } else if let Some(q) = trimmed.strip_prefix("> ").or_else(|| (trimmed == ">").then_some("")) {
            col = col.child(div().flex().pl(px(10.0)).border_l_1().border_color(style::edge_lit()).child(line_el(q)));
        } else if trimmed.starts_with('|') {
            col = col.child(
                div().font_family(style::mono()).text_size(px(size - 2.0)).line_height(px(size + 3.0)).text_color(style::muted()).whitespace_nowrap().overflow_hidden().child(trimmed.to_string()),
            );
        } else {
            col = col.child(div().pl(px(indent)).text_size(px(size)).line_height(px(lh)).text_color(color).child(styled(trimmed, color, false)));
        }
    }
    if let Some(lines) = code {
        // Unclosed fence: still show it as code.
        col = col.child(code_block(lines, blocks));
    }
    col
}

/// An expandable section that grows on its spring: height capped by progress × an estimate, faded in.
fn grow(content: Div, prog: f32, est: f32) -> Div {
    div().overflow_hidden().opacity(prog.clamp(0.0, 1.0)).when(prog < 0.999, |d| d.max_h(px(est * prog))).child(content)
}

fn detail_el(detail: &str, error: bool) -> Div {
    div()
        .ml(px(10.0))
        .mt(px(4.0))
        .pl(px(10.0))
        .py(px(4.0))
        .border_l_1()
        // red: NEEDS-YOU (the output of a failed call)
        .border_color(if error { style::red() } else { style::edge_lit() })
        .flex()
        .flex_col()
        .font_family(style::mono())
        .text_size(px(10.5))
        .line_height(px(14.0))
        .text_color(style::muted())
        .children(detail.lines().map(|l| div().whitespace_nowrap().overflow_hidden().child(if l.is_empty() { " ".to_string() } else { l.to_string() })))
}

/// A sent message the transcript does not hold yet: the user bubble, faint.
/// A message waiting in the OS shell's inbox: the user bubble, faint.
fn pending_el(text: &str, width: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(4.0))
        .opacity(0.55)
        .child(div().flex().gap(px(8.0)).child(label(t("you"), style::faint())).child(label(t("queued"), style::faint())))
        .child(bubble(text, width, style::muted()))
}

fn bubble(text: &str, width: f32, color: gpui::Rgba) -> Div {
    div()
        .max_w(px(width * 0.86))
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(12.0))
        .bg(style::key())
        .border_1()
        .border_color(style::edge())
        .font_family(style::sans())
        .text_size(px(13.0))
        .line_height(px(19.0))
        .text_color(color)
        .child(text.to_string())
}

fn detail_est(detail: &str) -> f32 {
    detail.lines().count() as f32 * 14.0 + 16.0
}

/// "WHO  12:30" over a message.
fn stamp(who: String, ts: Option<i64>) -> Div {
    div().flex().gap(px(8.0)).child(label(who, style::faint())).children(ts.map(|ts| label(hhmm(ts), style::faint())))
}

impl Hub {
    /// On-screen rect of a session row at full list width, in main-area coordinates (clamped into the list).
    fn row_rect(&self, key: &(Harness, String)) -> (f32, f32, f32, f32) {
        let scroll_y = f32::from(self.scroll.0.borrow().base_handle.offset().y);
        let r = self.row_of(key).unwrap_or(0) as f32;
        let top = self.list_top;
        let y = (top + r * ROW_H + scroll_y).clamp(top, (self.main_h - PAD - ROW_H).max(top));
        (PAD + 1.0 + INNER, y, self.main_w - PAD * 2.0 - 2.0 - INNER * 2.0, ROW_H)
    }

    /// The row as a shared element: rect, keycap and title positions (matches list_rows' layout).
    fn row_origin(&self, key: &(Harness, String)) -> Origin {
        let (x, y, w, h) = self.row_rect(key);
        let lead = self.row_lead(key);
        let cols = crate::sessions::row_cols_w(w);
        Origin {
            rect: (x, y, w, h),
            cap: (x + 1.0 + 10.0 + lead, y + (ROW_H - 18.0) / 2.0),
            title: (x + 1.0 + crate::TITLE_X + lead, y + (ROW_H - 18.0) / 2.0, (w - crate::TITLE_X - 22.0 - cols - lead).max(80.0)),
            title_size: 13.0,
            radius: 8.0,
            bg: style::key_hover(),
            row: true,
        }
    }

    /// A session without a row (a fresh in-app chat): the panel pops in from a slightly smaller rect.
    fn pop_origin(&self) -> Origin {
        let rw = reader_w(self.main_w);
        let (fx, fy, fh) = (self.main_w - PAD - rw, PAD, self.main_h - PAD * 2.0);
        let (x, y, w, h) = (fx + rw * 0.04, fy + fh * 0.04, rw * 0.92, fh * 0.92);
        Origin { rect: (x, y, w, h), cap: (x + 17.0, y + 17.0), title: (x + 17.0, y + 45.0, w - 34.0), title_size: style::size::LEAD, radius: style::RADIUS, bg: style::tile(), row: false }
    }

    /// Opens the reader on the selected session (or re-targets it), growing out of `origin` or the row.
    pub fn show_reader(&mut self, origin: Option<Origin>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.selected().cloned() else { return };
        self.show_reader_for(s, origin, window, cx);
    }

    pub fn show_reader_for(&mut self, s: Session, origin: Option<Origin>, window: &mut Window, cx: &mut Context<Self>) {
        let fresh = !self.reader.open && self.reader.p.get() < 0.02;
        if fresh {
            let k = s.key();
            self.reader.origin = origin.unwrap_or_else(|| if self.row_of(&k).is_some() { self.row_origin(&k) } else { self.pop_origin() });
            self.reader.c.snap(0.0);
            self.reader.tx.snap(0.0);
        }
        self.reader.open = true;
        self.reader.p.to_with(1.0, Preset::Open);
        self.reader.c.to(1.0);
        self.reader.tx.to(1.0);
        if self.reader.key() != Some(s.key()) {
            self.blur_composer(window, cx);
            if !fresh {
                // Content morphs in place: the new header fades in from zero.
                self.reader.c.snap(0.0);
                self.reader.c.to(1.0);
            }
            self.reader.can = None;
            self.reader.flash = None;
            self.reader.session = Some(s.clone());
            let key = s.key();
            self.bg(
                cx,
                move || Can {
                    resume: actions::resume_check(&s).map(|_| ()),
                    folder: actions::folder_check(&s.cwd),
                    chat: actions::chat_check(&s),
                },
                move |this, can, _cx| {
                    if this.reader.key() == Some(key) {
                        this.reader.can = Some(can);
                    }
                },
            );
            self.load_transcript(cx);
        }
    }

    /// A session the in-app chat just opened: show it in the Sessions view with its composer focused.
    pub fn open_new_session(&mut self, s: Session, window: &mut Window, cx: &mut Context<Self>) {
        if self.view != crate::View::Sessions || self.harness.map_or(false, |h| h != s.harness) {
            self.go(crate::View::Sessions, None, window, cx);
        }
        if self.reader.open {
            self.hide_reader_now(window, cx);
        }
        self.sel = Some(s.key());
        self.show_reader_for(s, None, window, cx);
        self.focus_composer(window, cx);
    }

    /// Retracts the reader into the row that owns it (Esc, the close key, or a click on the open row).
    pub fn hide_reader(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.reader.open {
            return;
        }
        self.blur_composer(window, cx);
        if let Some(k) = self.reader.key().filter(|k| self.row_of(k).is_some()) {
            self.reader.origin = self.row_origin(&k);
        }
        self.reader.open = false;
        self.reader.p.to_with(0.0, Preset::Close);
        self.reader.c.to(0.0);
        self.reader.tx.to(0.0);
    }

    /// Closes the reader without motion (the view under it changes).
    pub fn hide_reader_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.blur_composer(window, cx);
        self.reader.open = false;
        self.reader.p.snap(0.0);
        self.reader.c.snap(0.0);
        self.reader.tx.snap(0.0);
        self.clear_reader();
    }

    fn clear_reader(&mut self) {
        let r = &mut self.reader;
        r.session = None;
        r.transcript = None;
        r.tx_key = None;
        r.blocks.clear();
        r.list.reset(0);
        r.tail_n = 0;
        r.pending = false;
    }

    fn load_transcript(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.reader.session.clone() else { return };
        self.reader.gen += 1;
        let gen = self.reader.gen;
        self.reader.last_load = Some(Instant::now());
        let key = s.key();
        let same = self.reader.tx_key.as_ref() == Some(&key);
        if !same {
            // Keep the old transcript on screen, fading out, until the new one is here.
            self.reader.pending = true;
            self.reader.show_reading = false;
            if self.reader.transcript.is_some() {
                self.reader.tx.to(0.0);
            }
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(READING_DELAY).await;
                let _ = this.update(cx, |v, cx| {
                    if v.reader.gen == gen && v.reader.pending {
                        v.reader.show_reading = true;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        let (harness, source, id) = (s.harness, s.source.clone(), s.id.clone());
        self.bg(
            cx,
            move || {
                let r = catch_unwind(AssertUnwindSafe(|| match harness {
                    Harness::Claude => claude::transcript(&source),
                    Harness::Codex => codex::transcript(&source),
                    Harness::OpenCode | Harness::Os => opencode::transcript(&source, &id),
                }));
                match r {
                    Ok(tr) => (tr, false),
                    Err(_) => {
                        let name = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        log::warn!("[reader] {} transcript parser failed on {name}", harness.slug());
                        (Transcript { items: vec![Item::note("read_failed", "", "", true, None)], ..Default::default() }, true)
                    }
                }
            },
            move |this, (tr, failed), cx| {
                if this.reader.gen != gen {
                    return;
                }
                if failed {
                    this.set_status(t("read_failed"), true, cx);
                }
                this.set_transcript(tr, key, same);
            },
        );
    }

    /// Whether the shown transcript is `key`'s.
    pub fn reader_shows(&self, key: &(Harness, String)) -> bool {
        self.reader.tx_key.as_ref() == Some(key)
    }

    /// Re-reads the open transcript now when it shows `key` (a reply landed in the harness's files).
    pub fn reload_now(&mut self, key: &(Harness, String), cx: &mut Context<Self>) {
        if self.reader.open && self.reader_shows(key) && !self.reader.pending && !self.chat_busy(key) {
            self.load_transcript(cx);
        }
    }

    /// The chat turns shown after the reader's transcript.
    fn tail_turns(&self) -> &[Turn] {
        match self.reader.tx_key.as_ref().and_then(|k| self.chat(k)) {
            Some(c) => &c.turns,
            None => &[],
        }
    }

    /// Whether the composer's pending bubble ends the shown transcript.
    fn bubble_shown(&self) -> bool {
        self.composer.pending.as_ref().map_or(false, |p| self.reader_shows(&p.key))
    }

    fn tail_len(&self) -> usize {
        self.tail_turns().len() + self.bubble_shown() as usize
    }

    /// Brings the list's tail entries in line with the chat turns and the pending bubble; every tail entry
    /// is measured again (streamed text changes their height).
    pub fn sync_tail(&mut self) {
        if self.reader.transcript.is_none() {
            return;
        }
        let want = self.tail_len();
        let n0 = self.reader.blocks.len() + self.reader.transcript.as_ref().map_or(0, |t| t.head_cut as usize);
        let following = self.reader.list.is_following_tail();
        self.reader.list.splice(n0..n0 + self.reader.tail_n, want);
        self.reader.tail_n = want;
        if following || want > 0 {
            self.reader.list.set_follow_mode(FollowMode::Tail);
        }
    }

    /// A chat's turns changed: re-measure them when the reader shows that session.
    pub fn tail_changed(&mut self, key: &(Harness, String)) {
        if self.reader_shows(key) {
            self.sync_tail();
        }
    }

    /// Sets (or clears) the OS composer's pending bubble.
    pub fn set_pending(&mut self, pending: Option<crate::composer::Pending>) {
        self.composer.pending = pending;
        self.sync_tail();
    }

    fn set_transcript(&mut self, tr: Transcript, key: (Harness, String), same: bool) {
        // The sent message is here once the session holds a new user turn.
        if self.composer.pending.as_ref().map_or(false, |p| p.key == key && p.users_before.map_or(false, |b| user_turns(&tr.items) > b)) {
            self.composer.pending = None;
        }
        self.reconcile_turns(&key, &tr);
        let r = &mut self.reader;
        r.blocks = build_blocks(&tr.items);
        r.transcript = Some(tr);
        r.tx_key = Some(key);
        r.pending = false;
        r.show_reading = false;
        let tail = self.tail_len();
        let r = &mut self.reader;
        let count = r.blocks.len() + r.transcript.as_ref().map_or(0, |t| t.head_cut as usize) + tail;
        r.tail_n = tail;
        if same {
            // Live tail: stay at the bottom when following, otherwise keep the reading position.
            let following = r.list.is_following_tail();
            let top = r.list.logical_scroll_top();
            r.list.reset(count);
            if following {
                r.list.set_follow_mode(FollowMode::Tail);
            } else {
                r.list.scroll_to(top);
            }
        } else {
            // A different session: open at its tail, fade the new content up.
            r.list.reset(count);
            r.list.set_follow_mode(FollowMode::Tail);
            r.expanded.clear();
            r.anim.clear();
            r.tx.snap(0.0);
            r.tx.to(if r.open { 1.0 } else { 0.0 });
        }
    }

    /// Snapshot arrived: refresh the open session's metadata and live-tail its transcript when it changed
    /// (at most every RELOAD_EVERY while it keeps changing; never while an in-app turn streams).
    pub fn reader_sync(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.reader.key() else { return };
        let Some(s) = self.session(&key).cloned() else { return };
        let changed = self.reader.session.as_ref().map_or(true, |old| old.updated_ms != s.updated_ms || old.messages != s.messages || old.source != s.source);
        self.reader.session = Some(s);
        if !(changed && self.reader.open && self.reader.transcript.is_some() && !self.reader.pending) || self.chat_busy(&key) {
            return;
        }
        let since = self.reader.last_load.map_or(RELOAD_EVERY, |l| l.elapsed());
        if since >= RELOAD_EVERY {
            self.load_transcript(cx);
        } else if !self.reader.reload_queued {
            self.reader.reload_queued = true;
            let wait = RELOAD_EVERY - since;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |v, cx| {
                    v.reader.reload_queued = false;
                    if v.reader.open && v.reader.key() == Some(key.clone()) && !v.reader.pending && !v.chat_busy(&key) {
                        v.load_transcript(cx);
                    }
                });
            })
            .detach();
        }
    }

    /// Advances the reader's springs. Returns true while any of them moves.
    pub fn reader_frame(&mut self, dt: f32, reduce: bool) -> bool {
        let r = &mut self.reader;
        let mut moving = r.p.step(dt, reduce);
        moving |= r.c.step(dt, reduce);
        moving |= r.tx.step(dt, reduce);
        r.anim.retain(|_, s| {
            let m = s.step(dt, reduce);
            moving |= m;
            m
        });
        if !moving && !self.reader.open && self.reader.p.get() <= 0.0005 && self.reader.session.is_some() {
            self.clear_reader();
        }
        moving
    }

    fn flash_key(&mut self, key: Key, ok: bool, cx: &mut Context<Self>) {
        self.reader.flash_tok += 1;
        let tok = self.reader.flash_tok;
        self.reader.flash = Some(Flash { key, ok, tok });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            let _ = this.update(cx, |v, cx| {
                if v.reader.flash.map_or(false, |f| f.tok == tok) {
                    v.reader.flash = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Whether a key can run now; Err(None) while its check is still running.
    fn key_enabled(&self, k: Key) -> Result<(), Option<Why>> {
        let s = self.reader.session.as_ref().ok_or(None)?;
        let live = self.snap.live.iter().any(|l| l.session.as_ref() == Some(&s.key()) && !l.in_app);
        match k {
            Key::CopyId | Key::Rename => Ok(()),
            Key::Export => self.reader.transcript.as_ref().filter(|_| self.reader_shows(&s.key())).map(|_| ()).ok_or(None),
            Key::Ask => valid_id(s.harness, &s.id).then_some(()).ok_or(Some(Why::BadId)),
            Key::Delete if s.harness == Harness::Os && self.snap.os_current.as_deref() == Some(s.id.as_str()) => Err(Some(Why::ShellOwned)),
            Key::Delete if live || self.chat_busy(&s.key()) => Err(Some(Why::Running)),
            Key::Delete => valid_id(s.harness, &s.id).then_some(()).ok_or(Some(Why::BadId)),
            Key::Resume => match &self.reader.can {
                None => Err(None),
                Some(c) => c.resume.map_err(Some),
            },
            Key::OpenFolder => match &self.reader.can {
                None => Err(None),
                Some(c) => c.folder.map_err(Some),
            },
        }
    }

    fn run_key(&mut self, k: Key, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.reader.session.clone() else { return };
        if self.key_enabled(k).is_err() {
            return;
        }
        let report = move |this: &mut Hub, r: std::io::Result<()>, what: &str, cx: &mut Context<Hub>| {
            if let Err(e) = &r {
                log::warn!("[{what}] {e}");
            }
            this.flash_key(k, r.is_ok(), cx);
        };
        match k {
            Key::Resume => self.bg(cx, move || actions::resume(&s), move |this, r, cx| report(this, r, "resume", cx)),
            Key::CopyId => {
                cx.write_to_clipboard(ClipboardItem::new_string(s.id.clone()));
                self.flash_key(k, true, cx);
            }
            Key::OpenFolder => {
                let dir = s.cwd.clone();
                self.bg(cx, move || actions::open_folder(&dir), move |this, r, cx| report(this, r, "open folder", cx));
            }
            Key::Ask => self.bg(cx, move || actions::ask_os_agent(&s), move |this, r, cx| report(this, r, "ask", cx)),
            Key::Rename => self.open_rename(window, cx),
            Key::Export => self.reader_export(cx),
            Key::Delete => self.ask_delete(cx),
        }
    }

    /// Writes the open transcript to a markdown file.
    pub fn reader_export(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.reader.session.clone() else { return };
        let Some(tr) = self.reader.transcript.clone().filter(|_| self.reader_shows(&s.key())) else { return };
        let title = crate::title_of(&s);
        self.bg(cx, move || actions::export(&s, &title, &tr), move |this, r, cx| match r {
            Ok(path) => {
                let shown = path.strip_prefix(home()).map(|p| format!("~/{}", p.display())).unwrap_or_else(|_| path.display().to_string());
                this.flash_key(Key::Export, true, cx);
                this.set_status(format!("{} {shown}", t("exported")), false, cx);
            }
            Err(e) => {
                log::warn!("[export] {e}");
                this.flash_key(Key::Export, false, cx);
            }
        });
    }

    /// Alt+1..7 from the keyboard.
    pub fn reader_key(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.reader.open {
            return;
        }
        if let Some((k, ..)) = KEYS.get(i) {
            self.run_key(*k, window, cx);
        }
    }

    // ---------- transcript blocks ----------

    /// A message whose right click opens the copy menu for its whole text.
    fn copyable(&self, el: Div, text: &str, cx: &mut Context<Self>) -> Div {
        let text = text.to_string();
        el.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                this.copy_menu.open(text.clone(), e.position, window.viewport_size());
                cx.stop_propagation();
                cx.notify();
            }),
        )
    }

    fn chip(&self, id: &str, name: &str, arg: &str, error: bool, cx: &mut Context<Self>) -> AnyElement {
        let open = self.reader.expanded.contains(id);
        let idc = id.to_string();
        // red: NEEDS-YOU (a failed tool call)
        let ink = if error { style::red() } else { style::muted() };
        div()
            .id(SharedString::from(format!("tool-{id}")))
            .max_w(px(320.0))
            .h(px(22.0))
            .px(px(7.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .bg(if open { style::key() } else { style::bg() })
            .border_1()
            .border_color(if open { style::edge_lit() } else if error { gpui::Rgba { a: 0.35, ..style::red() } } else { style::edge() }) // red: NEEDS-YOU
            .cursor_pointer()
            .hover(|s| s.bg(style::key()).border_color(style::edge_lit()))
            .active(|s| s.bg(style::key_hover()))
            .tooltip(tip(name.to_ascii_uppercase()))
            .child(icon(tool_icon(name), 12.0, ink))
            .when(!arg.is_empty(), |d| d.child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.5)).text_color(ink).child(arg.to_string())))
            .when(arg.is_empty(), |d| d.child(label(name.to_ascii_uppercase(), ink)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.reader.toggle(&idc);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// A row of compact chips plus the details of the open ones.
    fn tool_run(&self, items: &[Item], cx: &mut Context<Self>) -> Div {
        let mut chips = Vec::new();
        let mut details = Vec::new();
        for it in items {
            if let Item::Tool { id, name, arg, detail, error, .. } = it {
                chips.push(self.chip(id, name, arg, *error, cx));
                let p = self.reader.prog(id);
                if p > 0.002 && !detail.trim().is_empty() {
                    details.push(grow(detail_el(detail, *error), p, detail_est(detail)));
                }
            }
        }
        div().flex().flex_col().child(div().flex().flex_wrap().gap(px(4.0)).children(chips)).children(details)
    }

    fn note_el(&self, it: &Item, cx: &mut Context<Self>) -> AnyElement {
        let Item::Note { id, key, arg, detail, error, ts } = it else { return div().into_any_element() };
        let mut text = if key == "command" {
            arg.to_ascii_uppercase()
        } else if key == "skipped" {
            format!("{} ×{arg}", note_label(key))
        } else if arg.is_empty() {
            note_label(key)
        } else {
            format!("{}  {}", note_label(key), one_line(arg, 60))
        };
        if let Some(ts) = ts {
            text = format!("{text}  {}", hhmm(*ts));
        }
        // red: NEEDS-YOU (an error the session hit)
        let color = if *error { style::red() } else { style::faint() };
        let clickable = !detail.trim().is_empty();
        let p = self.reader.prog(id);
        let idc = id.clone();
        let rule = div()
            .id(SharedString::from(format!("note-{id}")))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().flex_1().h(px(1.0)).bg(if *error { gpui::Rgba { a: 0.25, ..style::red() } } else { style::edge() }))
            // red: NEEDS-YOU (an error the session hit)
            .child(label(text, color).when(clickable, |d| d.text_color(if *error { style::red() } else { style::muted() })))
            .child(div().flex_1().h(px(1.0)).bg(if *error { gpui::Rgba { a: 0.25, ..style::red() } } else { style::edge() }))
            .when(clickable, |d| {
                d.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.reader.toggle(&idc);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
            });
        let summary = key.starts_with("os_") && clickable && p < 0.5;
        div()
            .flex()
            .flex_col()
            .child(rule)
            .when(summary, |d| {
                d.child(
                    div()
                        .mt(px(3.0))
                        .px(px(24.0))
                        .flex()
                        .justify_center()
                        .opacity(1.0 - p * 2.0)
                        .child(div().min_w_0().truncate().font_family(style::sans()).text_size(px(11.5)).text_color(style::faint()).child(one_line(detail, 160))),
                )
            })
            .when(p > 0.002, |d| d.child(grow(detail_el(detail, *error), p, detail_est(detail))))
            .into_any_element()
    }

    fn item_el(&self, it: &Item, harness: Harness, width: f32, ix: &str, cx: &mut Context<Self>) -> AnyElement {
        match it {
            Item::User { text, ts } => div()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(4.0))
                .child(stamp(t("you").to_string(), *ts))
                .child(self.copyable(
                    div()
                        .max_w(px(width * 0.86))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(12.0))
                        .bg(style::key())
                        .border_1()
                        .border_color(style::edge())
                        .child(markdown(text, 13.0, style::text(), &format!("u{ix}"))),
                    text,
                    cx,
                ))
                .into_any_element(),
            Item::Assistant { text, ts } => div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(stamp(harness.cap().to_string(), *ts))
                .child(self.copyable(markdown(text, 13.0, style::text(), &format!("a{ix}")), text, cx))
                .into_any_element(),
            Item::Tool { .. } => self.tool_run(std::slice::from_ref(it), cx).into_any_element(),
            Item::Note { .. } => self.note_el(it, cx),
        }
    }

    /// Items laid out as blocks (runs of tools folded), for a chat turn.
    fn items_col(&self, items: &[Item], harness: Harness, width: f32, prefix: &str, cx: &mut Context<Self>) -> Div {
        let mut col = div().flex().flex_col().gap(px(14.0));
        for b in build_blocks(items) {
            col = col.child(match b {
                Block::Item(i) => self.item_el(&items[i], harness, width, &format!("{prefix}{i}"), cx),
                Block::Tools(a, z) => self.tool_group(&items[a..z], cx),
            });
        }
        col
    }

    /// One chat turn: the prompt, what streamed back, and while it runs, what the agent is doing.
    fn turn_el(&self, turn: &Turn, ix: usize, harness: Harness, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let busy = !turn.done;
        let doing = turn.items.iter().rev().find_map(|i| match i {
            Item::Tool { name, arg, .. } => Some(if arg.is_empty() { name.to_ascii_uppercase() } else { one_line(arg, 60) }),
            _ => None,
        });
        let elapsed = self.chat(&(harness, self.reader.tx_key.as_ref().map(|k| k.1.clone()).unwrap_or_default())).and_then(|c| c.turn_started).map(|s| s.elapsed().as_secs());
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(4.0))
                    .child(stamp(t("you").to_string(), Some(turn.at)))
                    .child(self.copyable(bubble(&turn.user, width, style::text()), &turn.user, cx))
                    .when(!turn.files.is_empty(), |d| {
                        d.child(div().flex().flex_wrap().justify_end().gap(px(4.0)).children(turn.files.iter().map(|f| {
                            let name = f.rsplit('/').next().unwrap_or(f).to_string();
                            div().flex().items_center().gap(px(4.0)).px(px(6.0)).h(px(20.0)).rounded(px(6.0)).border_1().border_color(style::edge()).child(icon(Icon::Paperclip, 11.0, style::faint())).child(label(name, style::muted()))
                        })))
                    }),
            )
            .child(self.items_col(&turn.items, harness, width, &format!("t{ix}-"), cx))
            .when(busy, |d| {
                let secs = elapsed.unwrap_or(0);
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon(Icon::Loader, 14.0, style::text()))
                        .child(label(t("working"), style::text()))
                        .child(label(format!("{}:{:02}", secs / 60, secs % 60), style::muted()))
                        .children(doing.map(|d| label(d, style::muted()).truncate())),
                )
            })
            .into_any_element()
    }

    /// One list entry of the reader (virtualized: called only for visible entries).
    fn block_el(&mut self, ix: usize, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let Some(tr) = self.reader.transcript.as_ref() else { return div().into_any_element() };
        let off = tr.head_cut as usize;
        if tr.head_cut && ix == 0 {
            return div().pb(px(14.0)).flex().justify_center().child(label(t("head_cut"), style::faint())).into_any_element();
        }
        let harness = self.reader.tx_key.as_ref().map_or(Harness::Os, |k| k.0);
        let n = self.reader.blocks.len();
        if ix - off >= n {
            let t_ix = ix - off - n;
            let turns = self.tail_turns().to_vec();
            if let Some(turn) = turns.get(t_ix) {
                return div().w(px(width)).pb(px(14.0)).child(self.turn_el(turn, t_ix, harness, width, cx)).into_any_element();
            }
            return match &self.composer.pending {
                Some(p) => {
                    let text = p.text.clone();
                    div().w(px(width)).pb(px(14.0)).child(self.copyable(pending_el(&text, width), &text, cx)).into_any_element()
                }
                None => div().into_any_element(),
            };
        }
        let Some(block) = self.reader.blocks.get(ix - off).cloned() else { return div().into_any_element() };
        let el = match block {
            Block::Item(i) => match tr.items.get(i) {
                Some(it) => {
                    let it = it.clone();
                    self.item_el(&it, harness, width, &i.to_string(), cx)
                }
                None => div().into_any_element(),
            },
            Block::Tools(a, b) => {
                let items: Vec<Item> = tr.items[a..b.min(tr.items.len())].to_vec();
                self.tool_group(&items, cx)
            }
        };
        div().w(px(width)).pb(px(14.0)).child(el).into_any_element()
    }

    /// Two or three calls: a wrapping row of chips. More: one summary chip that expands in place.
    fn tool_group(&self, items: &[Item], cx: &mut Context<Self>) -> AnyElement {
        if items.len() <= 3 {
            return self.tool_run(items, cx).into_any_element();
        }
        let Some(Item::Tool { id: first, .. }) = items.first() else { return div().into_any_element() };
        let gid = format!("g:{first}");
        let p = self.reader.prog(&gid);
        let mut names: Vec<String> = Vec::new();
        let mut failed = 0;
        for it in items {
            if let Item::Tool { name, error, .. } = it {
                let n = name.to_ascii_uppercase();
                if !names.contains(&n) {
                    names.push(n);
                }
                failed += *error as usize;
            }
        }
        let more = names.len() > 3;
        names.truncate(3);
        let summary = format!("{}{}", names.join(", "), if more { ", …" } else { "" });
        let open = self.reader.expanded.contains(&gid);
        let gidc = gid.clone();
        let head = div()
            .id(SharedString::from(format!("group-{gid}")))
            .max_w(px(420.0))
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(7.0))
            .rounded(px(7.0))
            .bg(if open { style::key() } else { style::bg() })
            .border_1()
            .border_color(if open { style::edge_lit() } else { style::edge() })
            .cursor_pointer()
            .hover(|s| s.bg(style::key()).border_color(style::edge_lit()))
            .active(|s| s.bg(style::key_hover()))
            .child(icon(Icon::Wand, 12.0, style::faint()))
            .child(label(format!("{} {}", items.len(), t("tools")), style::text()).flex_none().font_weight(FontWeight::BOLD))
            .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.5)).text_color(style::muted()).child(summary))
            // red: NEEDS-YOU (failed tool calls in the run)
            .when(failed > 0, |d| d.child(label(format!("{failed} {}", t("failed_n")), style::red()).flex_none()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    this.reader.toggle(&gidc);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        let est = items.len() as f32 * 26.0
            + items
                .iter()
                .map(|it| match it {
                    Item::Tool { id, detail, .. } if self.reader.expanded.contains(id) => detail_est(detail),
                    _ => 0.0,
                })
                .sum::<f32>();
        div()
            .flex()
            .flex_col()
            .child(div().flex().child(head))
            .when(p > 0.002, |d| d.child(grow(div().pt(px(6.0)).pl(px(10.0)).child(self.tool_run(items, cx)), p, est + 12.0)))
            .into_any_element()
    }

    pub fn render_reader(&mut self, mw: f32, mh: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.reader.progress();
        let s = self.reader.session.clone()?;
        if p < 0.0005 && !self.reader.open {
            return None;
        }
        let rw = reader_w(mw);
        let o = self.reader.origin;
        let (ox, oy, ow, oh) = o.rect;
        let (fx, fy, fw, fh) = (mw - PAD - rw, PAD, rw, mh - PAD * 2.0);
        let (x, y, w, h) = (lerp(ox, fx, p), lerp(oy, fy, p), lerp(ow, fw, p), lerp(oh, fh, p));
        let radius = lerp(o.radius, style::RADIUS, p);
        // Secondary content appears late in the open and leaves early in the close.
        let reveal = ((p - 0.45) / 0.55).clamp(0.0, 1.0);
        let opacity = (self.reader.c.get() * reveal).clamp(0.0, 1.0);
        let t_opacity = (self.reader.tx.get() * reveal).clamp(0.0, 1.0);
        let inner_w = rw - 2.0 - 32.0;
        let morphing = p < 0.999 || !self.reader.open;
        let title = crate::title_of(&s);

        // Facts: project, branch, model, messages, date.
        let model = self.reader.transcript.as_ref().and_then(|t| t.model.clone()).or_else(|| s.model.clone());
        let mut meta: Vec<String> = Vec::new();
        if !s.project().is_empty() {
            meta.push(s.project().to_ascii_uppercase());
        }
        if let Some(b) = &s.branch {
            meta.push(b.to_ascii_uppercase());
        }
        if let Some(m) = model {
            meta.push(m.to_ascii_uppercase());
        }
        meta.push(format!("{}{} {}", if s.approx { "~" } else { "" }, s.messages, t("msgs")));
        let (_, mo, d, ..) = local(s.updated_ms);
        meta.push(format!("{d:02} {} {}", crate::i18n::month(mo), hhmm(s.updated_ms)));
        meta.push(crate::i18n::age(now_ms() - s.updated_ms));

        // Keys: icons with their words (and why a key is off) as the tooltip; a pressed key turns into a
        // check, or a red mark when it failed.
        let mut key_els: Vec<AnyElement> = Vec::new();
        for (i, (k, ic, words)) in KEYS.iter().enumerate() {
            let enabled = self.key_enabled(*k);
            let flash = self.reader.flash.filter(|f| f.key == *k);
            let tip_text = match enabled {
                Ok(()) => format!("{}  ALT+{}", t(words), i + 1),
                Err(None) => format!("{}  {}", t(words), t("checking")),
                Err(Some(why)) => format!("{}  {}", t(words), why_text(why)),
            };
            let on = enabled.is_ok();
            let kk = *k;
            let (ic, ink) = match flash {
                Some(f) if f.ok => (Icon::Check, style::text()),
                // red: NEEDS-YOU (the action failed)
                Some(_) => (Icon::Close, style::red()),
                None => (*ic, if on { style::text() } else { style::faint() }),
            };
            let destructive = *k == Key::Delete;
            key_els.push(
                div()
                    .id(SharedString::from(format!("rkey-{i}")))
                    .flex_none()
                    .size(px(30.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(style::edge())
                    .tooltip(tip(tip_text))
                    .child(icon(ic, 16.0, ink))
                    .when(on, |d| {
                        d.bg(style::key())
                            .cursor_pointer()
                            // red: DESTRUCTIVE (delete, shown only while hovered)
                            .hover(move |s| if destructive { s.bg(style::key_hover()).border_color(style::red()) } else { s.bg(style::key_hover()).border_color(style::edge_lit()) })
                            .active(|s| s.bg(style::faint()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, w, cx| {
                                    this.run_key(kk, w, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                    })
                    .into_any_element(),
            );
            // Destructive keys stand apart.
            if *k == Key::Export {
                key_els.push(div().flex_1().into_any_element());
            }
        }

        let tail = self.tail_len();
        let body: AnyElement = match &self.reader.transcript {
            _ if self.reader.pending && self.reader.show_reading => {
                div().flex_1().flex().items_center().justify_center().child(label(t("reading"), style::faint())).into_any_element()
            }
            None => div().flex_1().into_any_element(),
            Some(tr) if tr.items.is_empty() && tail == 0 => div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .opacity(t_opacity)
                .child(label(t("empty_transcript"), style::faint()))
                .into_any_element(),
            Some(_) => div()
                .flex_1()
                .min_h_0()
                .opacity(t_opacity)
                .child(list(self.reader.list.clone(), cx.processor(move |this: &mut Hub, ix: usize, _w, cx| this.block_el(ix, inner_w, cx))).size_full())
                .into_any_element(),
        };

        let composer = self.composer_el(window, cx);
        let close_key = div()
            .id("reader-close")
            .size(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .border_1()
            .border_color(style::edge())
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
            .active(|s| s.bg(style::faint()))
            .tooltip(tip_keys(t("close"), "ESC"))
            .child(icon(Icon::Close, 14.0, style::muted()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, w, cx| {
                    this.hide_reader(w, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );

        let content = div()
            .w(px(rw - 2.0))
            .h(px(fh - 2.0))
            .flex_none()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .h(px(18.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(keycap(s.harness, true).opacity(if morphing { 0.0 } else { 1.0 }))
                    .child(close_key.opacity(opacity)),
            )
            .child(
                div()
                    .opacity(if morphing { 0.0 } else { 1.0 })
                    .font_family(style::sans())
                    .text_size(px(style::size::LEAD))
                    .line_height(px(22.0))
                    .max_h(px(44.0))
                    .overflow_hidden()
                    .text_color(style::text())
                    .child(title.clone()),
            )
            .child(div().flex().flex_wrap().gap_x(px(14.0)).gap_y(px(2.0)).opacity(opacity).children(meta.into_iter().map(|m| label(m, style::muted()))))
            .child(label(s.id.clone(), style::faint()).opacity(opacity))
            .child(div().flex().gap(px(6.0)).opacity(opacity).children(key_els))
            .child(div().h(px(1.0)).bg(style::edge()))
            .child(body)
            .child(div().flex_none().opacity(opacity).child(composer));

        // Shared elements: the origin's keycap and title travel into the header and scale up.
        let (cx0, cy0) = o.cap;
        let (cap_x, cap_y) = (lerp(cx0, fx + 17.0, p) - x - 1.0, lerp(cy0, fy + 17.0, p) - y - 1.0);
        let (tx0, ty0, tw0) = o.title;
        let size = lerp(o.title_size, style::size::LEAD, p);
        let lh = lerp(18.0, 22.0, p);
        let (t_x, t_y, t_w) = (lerp(tx0, fx + 17.0, p) - x - 1.0, lerp(ty0, fy + 45.0, p) - y - 1.0, lerp(tw0, rw - 34.0, p));
        let t_max = lerp(18.0, 44.0, p);
        let row_fade = (1.0 - p / 0.25).clamp(0.0, 1.0);
        let count = if s.approx { format!("~{}", s.messages) } else { s.messages.to_string() };
        let cols = crate::sessions::row_cols(ow);

        Some(
            div()
                .id("reader")
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .rounded(px(radius))
                .bg(mix(o.bg, style::tile(), p))
                .border_1()
                .border_color(if p < 0.98 { style::edge_lit() } else { style::edge() })
                .overflow_hidden()
                // Clicks inside the reader must not reach the list behind it.
                .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                .child(div().absolute().top_0().left(px(radius)).right(px(radius)).h(px(1.0)).bg(style::bevel()).opacity(p))
                .child(content)
                .when(morphing, |d| {
                    d.child(div().absolute().left(px(cap_x)).top(px(cap_y)).child(keycap(s.harness, true)))
                        .child(
                            div()
                                .absolute()
                                .left(px(t_x))
                                .top(px(t_y))
                                .w(px(t_w))
                                .max_h(px(t_max))
                                .overflow_hidden()
                                .font_family(style::sans())
                                .text_size(px(size))
                                .line_height(px(lh))
                                .text_color(style::text())
                                .child(title),
                        )
                        .when(o.row && row_fade > 0.0, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .right(px(10.0))
                                    .top(px(0.0))
                                    .h(px(ROW_H - 2.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .opacity(row_fade)
                                    .when(cols.0, |d| d.child(label(s.project().to_ascii_uppercase(), style::muted()).w(px(120.0)).truncate()))
                                    .when(cols.1, |d| d.child(label(format!("{count} {}", t("msgs")), style::faint()).w(px(72.0)).text_right()))
                                    .child(label(hhmm(s.updated_ms), style::muted()).w(px(44.0)).text_right()),
                            )
                        })
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_window_reads_over_the_list() {
        // 420 px window: a rail, then the reader covers the main area.
        let mw = 420.0 - crate::side_w(420.0);
        assert_eq!(crate::side_w(420.0), crate::RAIL_W);
        assert!(overlays(mw));
        assert_eq!(reader_w(mw), mw - PAD * 2.0);
        // A full window keeps the list beside the reader, which is never narrower than 320.
        let mw = 1180.0 - crate::side_w(1180.0);
        assert_eq!(crate::side_w(1180.0), crate::SIDE_W);
        assert!(!overlays(mw));
        assert!(reader_w(mw) >= 320.0 && reader_w(mw) < mw - 300.0);
        assert_eq!(crate::side_w(600.0), crate::SIDE_W);
        assert_eq!(crate::side_w(599.0), crate::RAIL_W);
    }

    #[test]
    fn inline_markdown() {
        let (t, r) = inline_runs("a **bold** and `code` [link](http://x) end");
        assert_eq!(t, "a bold and code link end");
        assert_eq!(r, vec![(2, Span::Plain), (4, Span::Bold), (5, Span::Plain), (4, Span::Code), (9, Span::Plain)]);
        let (t, r) = inline_runs("snake__case__name and __init__");
        assert_eq!(t, "snake__case__name and init");
        assert_eq!(r.iter().map(|x| x.0).sum::<usize>(), t.len());
        let (t, _) = inline_runs("2 ** 3 and a * b");
        assert_eq!(t, "2 ** 3 and a * b");
        let (t, _) = inline_runs("unclosed `tick and [bracket");
        assert_eq!(t, "unclosed `tick and [bracket");
        let (t, r) = inline_runs("çok **güzel** ü");
        assert_eq!(t, "çok güzel ü");
        assert_eq!(r.iter().map(|x| x.0).sum::<usize>(), t.len());
    }

    #[test]
    fn blocks_group_tool_runs() {
        let tool = |id: &str| Item::Tool { id: id.into(), name: "bash".into(), arg: String::new(), detail: String::new(), error: false, ts: None };
        let user = Item::User { text: "x".into(), ts: None };
        let items = vec![user.clone(), tool("a"), user.clone(), tool("b"), tool("c"), tool("d"), user];
        assert_eq!(build_blocks(&items), vec![Block::Item(0), Block::Item(1), Block::Item(2), Block::Tools(3, 6), Block::Item(6)]);
    }
}
