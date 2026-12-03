//! Transcript reader: grows out of the selected row (or a live card) and morphs into a right-hand module.
//! The row's keycap and title are a shared element: they travel and scale into the panel header while the
//! row's background becomes the panel; secondary content fades in after the geometry is mostly there.
//! Motion is a critically damped spring (~280 ms settle). The transcript is a virtualized list (only the
//! visible blocks are built per frame), content morphs in place on reselect, and tool chips / notes expand
//! on springs. Frames only while something moves.
use crate::actions::{self, Why};
use crate::composer::{user_turns, Pending};
use crate::i18n::t;
use crate::model::*;
use crate::{claude, codex, hhmm, keycap, label, opencode, Hub, BAR_H, CARD_H, CARD_W, GAP, INNER, LIVE_EMPTY_H, LIVE_H, LIVE_LABEL_H, PAD, ROW_H};
use gpui::{
    div, font, list, prelude::*, px, AnyElement, ClipboardItem, Context, Div, FollowMode, Font, FontWeight, ListAlignment, ListState, MouseButton,
    SharedString, StyledText, TextRun, Window,
};
use os_ui::style;
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

/// Natural frequency for a critically damped spring that settles (2%) in ~280 ms: 5.8 / 0.28.
const OMEGA: f32 = 20.7;
/// While a session is live, its transcript is re-read at most this often.
const RELOAD_EVERY: Duration = Duration::from_secs(5);
/// Show READING… only when a load takes longer than this.
const READING_DELAY: Duration = Duration::from_millis(150);
/// Pressed-key feedback stays this long.
const FLASH: Duration = Duration::from_millis(1200);

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub x: f32,
    v: f32,
    pub target: f32,
}

impl Spring {
    pub fn new(x: f32) -> Self {
        Self { x, v: 0.0, target: x }
    }

    /// Exact critically damped step; returns true while still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        let d = self.x - self.target;
        let scale = self.target.abs().max(1.0);
        if d.abs() < 0.0015 * scale && self.v.abs() < 0.01 * scale {
            self.x = self.target;
            self.v = 0.0;
            return false;
        }
        let e = (-OMEGA * dt).exp();
        let k = self.v + OMEGA * d;
        self.x = self.target + (d + k * dt) * e;
        self.v = (self.v - OMEGA * k * dt) * e;
        true
    }

    pub fn snap(&mut self, x: f32) {
        self.x = x;
        self.v = 0.0;
        self.target = x;
    }

    /// Restart from `x` toward the current target (content morph).
    pub fn kick(&mut self, x: f32) {
        self.x = x;
        self.v = 0.0;
    }
}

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
    key: usize,
    text: &'static str,
    bad: bool,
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

#[derive(Clone, Copy, PartialEq)]
enum Key {
    Resume = 0,
    CopyId = 1,
    OpenFolder = 2,
    Ask = 3,
}

const KEYS: [(Key, &str); 4] = [(Key::Resume, "resume"), (Key::CopyId, "copy_id"), (Key::OpenFolder, "open_folder"), (Key::Ask, "ask")];

pub struct Reader {
    pub open: bool,
    /// Geometry progress: 0 = the origin, 1 = the docked panel.
    p: Spring,
    /// Header content opacity.
    c: Spring,
    /// Transcript opacity (fades out while a new transcript loads, back in when it arrives).
    tx: Spring,
    origin: Origin,
    last: Option<Instant>,
    pub session: Option<Session>,
    pub transcript: Option<Transcript>,
    /// Session the shown transcript belongs to (it can lag behind `session` during a reselect).
    tx_key: Option<(Harness, String)>,
    blocks: Vec<Block>,
    list: ListState,
    gen: u64,
    /// A newer transcript is loading; the old one stays visible and fades.
    pending: bool,
    show_reading: bool,
    /// Expanded chips / notes / tool groups, by stable id, and their open/close springs.
    expanded: HashSet<String>,
    anim: HashMap<String, Spring>,
    /// (resume, open folder) availability, checked off the UI thread; None while checking.
    can: Option<(Result<(), Why>, Result<(), Why>)>,
    flash: Option<Flash>,
    flash_tok: u64,
    keyw: [Spring; 4],
    hover_key: Option<usize>,
    last_load: Option<Instant>,
    reload_queued: bool,
}

impl Reader {
    pub fn new() -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(600.0));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            open: false,
            p: Spring::new(0.0),
            c: Spring::new(0.0),
            tx: Spring::new(0.0),
            origin: Origin::zero(),
            last: None,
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
            keyw: [Spring::new(0.0); 4],
            hover_key: None,
            last_load: None,
            reload_queued: false,
        }
    }

    pub fn key(&self) -> Option<(Harness, String)> {
        self.session.as_ref().map(Session::key)
    }

    pub fn progress(&self) -> f32 {
        self.p.x.clamp(0.0, 1.0)
    }

    /// Expansion progress of an id (0 closed, 1 open).
    fn prog(&self, id: &str) -> f32 {
        match self.anim.get(id) {
            Some(s) => s.x.clamp(0.0, 1.0),
            None if self.expanded.contains(id) => 1.0,
            None => 0.0,
        }
    }

    fn toggle(&mut self, id: &str) {
        let open = !self.expanded.remove(id);
        if open {
            self.expanded.insert(id.to_string());
        }
        let s = self.anim.entry(id.to_string()).or_insert_with(|| Spring::new(if open { 0.0 } else { 1.0 }));
        s.target = if open { 1.0 } else { 0.0 };
        self.last = None;
    }
}

/// Docked reader width for a window width.
pub fn reader_w(vw: f32) -> f32 {
    (vw * 0.56).clamp(380.0, 780.0).min((vw - PAD * 2.0 - 300.0).max(320.0))
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn mix(a: gpui::Rgba, b: gpui::Rgba, t: f32) -> gpui::Rgba {
    gpui::Rgba { r: lerp(a.r, b.r, t), g: lerp(a.g, b.g, t), b: lerp(a.b, b.b, t), a: lerp(a.a, b.a, t) }
}

/// Width of a reader key for its label (JetBrains Mono advance is 0.6 em).
fn key_w(text: &str) -> f32 {
    46.0 + text.chars().count() as f32 * 6.3
}

fn why_text(w: Why) -> String {
    match w {
        Why::ShellOwned => t("why_shell").to_string(),
        Why::NoFolder => t("why_folder").to_string(),
        Why::NoProgram(p) => format!("{p} {}", t("why_program")),
        Why::BadId => t("why_id").to_string(),
    }
}

/// i18n label of a note key; unknown keys (literal commands) are shown in ASCII upper case.
pub fn note_label(key: &str) -> String {
    const KNOWN: [&str; 16] = [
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
    ];
    KNOWN.iter().find(|k| **k == key).map(|k| t(k).to_string()).unwrap_or_else(|| key.to_ascii_uppercase())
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
fn pending_el(text: &str, width: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(4.0))
        .opacity(0.55)
        .child(label(format!("{} · {}", t("you"), t("queued")), style::faint()))
        .child(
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
                .text_color(style::muted())
                .child(text.to_string()),
        )
}

fn detail_est(detail: &str) -> f32 {
    detail.lines().count() as f32 * 14.0 + 16.0
}

impl Hub {
    /// On-screen rect of a session row at full list width, in body coordinates (clamped into the list).
    fn row_rect(&self, key: &(Harness, String), vw: f32, body_h: f32) -> (f32, f32, f32, f32) {
        let live_h = if self.snap.live.is_empty() { LIVE_EMPTY_H } else { LIVE_H };
        let scroll_y = f32::from(self.scroll.0.borrow().base_handle.offset().y);
        let r = self.row_of(key).unwrap_or(0) as f32;
        let top = PAD + live_h + GAP + 1.0 + BAR_H;
        let y = (top + r * ROW_H + scroll_y).clamp(top, (body_h - PAD - ROW_H).max(top));
        (PAD + 1.0 + INNER, y, vw - PAD * 2.0 - 2.0 - INNER * 2.0, ROW_H)
    }

    /// The row as a shared element: rect, keycap and title positions (matches list_rows' layout).
    pub fn row_origin(&self, key: &(Harness, String), vw: f32, body_h: f32) -> Origin {
        let (x, y, w, h) = self.row_rect(key, vw, body_h);
        let lead = self.row_lead(key);
        let cols = crate::row_cols_w(w);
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

    /// A live card as the origin: its keycap and title line become the panel header.
    pub fn card_origin(&self, card: usize) -> Origin {
        let x = PAD + 1.0 + INNER + card as f32 * (CARD_W + GAP);
        let y = PAD + 1.0 + LIVE_LABEL_H;
        Origin {
            rect: (x, y, CARD_W, CARD_H),
            cap: (x + 11.0, y + 12.0),
            title: (x + 11.0, y + 36.0, CARD_W - 22.0),
            title_size: 12.0,
            radius: 12.0,
            bg: style::bg(),
            row: false,
        }
    }

    /// Opens the reader on the selected session (or re-targets it), growing out of `origin` or the row.
    pub fn show_reader(&mut self, origin: Option<Origin>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.selected().cloned() else { return };
        let fresh = !self.reader.open && self.reader.p.x < 0.02;
        if fresh {
            let vp = window.viewport_size();
            let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
            self.reader.origin = origin.unwrap_or_else(|| self.row_origin(&s.key(), vw, vh - crate::HEADER_H));
            self.reader.c.snap(0.0);
            self.reader.tx.snap(0.0);
        }
        self.reader.open = true;
        self.reader.p.target = 1.0;
        self.reader.c.target = 1.0;
        self.reader.tx.target = 1.0;
        self.reader.last = None;
        if self.reader.key() != Some(s.key()) {
            self.blur_composer(window, cx);
            if !fresh {
                // Content morphs in place: the new header fades in from zero.
                self.reader.c.kick(0.0);
            }
            self.reader.can = None;
            self.reader.hover_key = None;
            self.reader.flash = None;
            self.reader.session = Some(s.clone());
            let key = s.key();
            self.bg(
                cx,
                move || (actions::resume_check(&s).map(|_| ()), actions::folder_check(&s.cwd)),
                move |this, can, _cx| {
                    if this.reader.key() == Some(key) {
                        this.reader.can = Some(can);
                    }
                },
            );
            self.load_transcript(cx);
        }
    }

    /// Retracts the reader into the row that owns it (Esc, the CLOSE key, or a click on the open row).
    pub fn hide_reader(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.reader.open {
            return;
        }
        self.blur_composer(window, cx);
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        if let Some(k) = self.reader.key().filter(|k| self.row_of(k).is_some()) {
            self.reader.origin = self.row_origin(&k, vw, vh - crate::HEADER_H);
        }
        self.reader.open = false;
        self.reader.p.target = 0.0;
        self.reader.c.target = 0.0;
        self.reader.tx.target = 0.0;
        self.reader.last = None;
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
                self.reader.tx.target = 0.0;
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
            move |this, (tr, failed), _cx| {
                if this.reader.gen != gen {
                    return;
                }
                if failed {
                    // A background failure, not tied to a key: the header status reports it.
                    this.set_status(t("read_failed"), true);
                }
                this.set_transcript(tr, key, same);
            },
        );
    }

    /// Whether the shown transcript is `key`'s.
    pub fn reader_shows(&self, key: &(Harness, String)) -> bool {
        self.reader.tx_key.as_ref() == Some(key)
    }

    /// Re-reads the open transcript now when it shows `key` (the composer following a reply).
    pub fn reload_now(&mut self, key: &(Harness, String), cx: &mut Context<Self>) {
        if self.reader.open && self.reader_shows(key) && !self.reader.pending {
            self.load_transcript(cx);
        }
    }

    /// Whether the composer's pending bubble ends the shown transcript (it is the list's last entry).
    fn bubble_shown(&self) -> bool {
        self.reader.transcript.is_some() && self.composer.pending.as_ref().map_or(false, |p| self.reader_shows(&p.key))
    }

    /// Sets (or clears) the pending bubble and grows or shrinks the transcript list by it.
    pub fn set_pending(&mut self, pending: Option<Pending>) {
        let before = self.bubble_shown();
        self.composer.pending = pending;
        let after = self.bubble_shown();
        let n = self.reader.blocks.len() + self.reader.transcript.as_ref().map_or(0, |t| t.head_cut as usize);
        match (before, after) {
            (false, true) => self.reader.list.splice(n..n, 1),
            (true, false) => self.reader.list.splice(n..n + 1, 0),
            (true, true) => self.reader.list.splice(n..n + 1, 1),
            (false, false) => {}
        }
        if after {
            self.reader.list.set_follow_mode(FollowMode::Tail);
        }
    }

    fn set_transcript(&mut self, tr: Transcript, key: (Harness, String), same: bool) {
        // The sent message is here once the session holds a new user turn.
        if self.composer.pending.as_ref().map_or(false, |p| p.key == key && p.users_before.map_or(false, |b| user_turns(&tr.items) > b)) {
            self.composer.pending = None;
        }
        let bubble = self.composer.pending.as_ref().map_or(false, |p| p.key == key);
        let r = &mut self.reader;
        r.blocks = build_blocks(&tr.items);
        let count = r.blocks.len() + tr.head_cut as usize + bubble as usize;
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
            r.tx.kick(0.0);
            r.tx.target = if r.open { 1.0 } else { 0.0 };
            r.last = None;
        }
        r.transcript = Some(tr);
        r.tx_key = Some(key);
        r.pending = false;
        r.show_reading = false;
    }

    /// Snapshot arrived: refresh the open session's metadata and live-tail its transcript when it changed
    /// (at most every RELOAD_EVERY while it keeps changing).
    pub fn reader_sync(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.reader.key() else { return };
        let Some(s) = self.session(&key).cloned() else { return };
        let changed = self.reader.session.as_ref().map_or(true, |old| old.updated_ms != s.updated_ms || old.messages != s.messages);
        self.reader.session = Some(s);
        if !(changed && self.reader.open && self.reader.transcript.is_some() && !self.reader.pending) {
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
                    if v.reader.open && v.reader.key() == Some(key) && !v.reader.pending {
                        v.load_transcript(cx);
                    }
                });
            })
            .detach();
        }
    }

    /// Advances the reader's springs. Returns true while any of them moves.
    pub fn reader_frame(&mut self, dt: f32) -> bool {
        let r = &mut self.reader;
        let mut moving = r.p.step(dt);
        moving |= r.c.step(dt);
        moving |= r.tx.step(dt);
        for k in r.keyw.iter_mut() {
            moving |= k.step(dt);
        }
        let mut done = Vec::new();
        for (id, s) in r.anim.iter_mut() {
            if s.step(dt) {
                moving = true;
            } else {
                done.push(id.clone());
            }
        }
        for id in done {
            r.anim.remove(&id);
        }
        if !moving && !r.open && r.p.x <= 0.0005 {
            r.session = None;
            r.transcript = None;
            r.tx_key = None;
            r.blocks.clear();
            r.list.reset(0);
            r.pending = false;
        }
        moving
    }

    fn flash_key(&mut self, key: Key, text: &'static str, bad: bool, cx: &mut Context<Self>) {
        self.reader.flash_tok += 1;
        let tok = self.reader.flash_tok;
        self.reader.flash = Some(Flash { key: key as usize, text, bad, tok });
        self.reader.last = None;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH).await;
            let _ = this.update(cx, |v, cx| {
                if v.reader.flash.map_or(false, |f| f.tok == tok) {
                    v.reader.flash = None;
                    v.reader.last = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn key_enabled(&self, k: Key) -> Result<(), Option<Why>> {
        let s = self.reader.session.as_ref().ok_or(None)?;
        match k {
            Key::CopyId => Ok(()),
            Key::Ask => valid_id(s.harness, &s.id).then_some(()).ok_or(Some(Why::BadId)),
            Key::Resume => match &self.reader.can {
                None => Err(None),
                Some((r, _)) => r.map_err(Some),
            },
            Key::OpenFolder => match &self.reader.can {
                None => Err(None),
                Some((_, f)) => f.map_err(Some),
            },
        }
    }

    fn run_key(&mut self, k: Key, cx: &mut Context<Self>) {
        let Some(s) = self.reader.session.clone() else { return };
        if self.key_enabled(k).is_err() {
            return;
        }
        match k {
            Key::Resume => {
                self.bg(cx, move || actions::resume(&s).map_err(|e| e.to_string()), move |this, r, cx| match r {
                    Ok(()) => this.flash_key(k, "opened_key", false, cx),
                    Err(e) => {
                        log::warn!("[resume] {e}");
                        this.flash_key(k, "failed", true, cx)
                    }
                });
            }
            Key::CopyId => {
                cx.write_to_clipboard(ClipboardItem::new_string(s.id.clone()));
                self.flash_key(k, "copied_key", false, cx);
            }
            Key::OpenFolder => {
                let dir = s.cwd.clone();
                self.bg(cx, move || actions::open_folder(&dir).map_err(|e| e.to_string()), move |this, r, cx| match r {
                    Ok(()) => this.flash_key(k, "opened_key", false, cx),
                    Err(e) => {
                        log::warn!("[open folder] {e}");
                        this.flash_key(k, "failed", true, cx)
                    }
                });
            }
            Key::Ask => {
                self.bg(cx, move || actions::ask_os_agent(&s).map_err(|e| e.to_string()), move |this, r, cx| match r {
                    Ok(()) => this.flash_key(k, "sent_key", false, cx),
                    Err(e) => {
                        log::warn!("[ask] {e}");
                        this.flash_key(k, "failed", true, cx)
                    }
                });
            }
        }
    }

    /// Alt+1..4 from the keyboard.
    pub fn reader_key(&mut self, i: usize, cx: &mut Context<Self>) {
        if !self.reader.open {
            return;
        }
        let k = KEYS[i.min(3)].0;
        self.run_key(k, cx);
    }

    // ---------- transcript blocks ----------

    fn chip(&self, id: &str, name: &str, arg: &str, error: bool, cx: &mut Context<Self>) -> AnyElement {
        let open = self.reader.expanded.contains(id);
        let idc = id.to_string();
        div()
            .id(SharedString::from(format!("tool-{id}")))
            .max_w(px(300.0))
            .h(px(22.0))
            .px(px(7.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(6.0))
            .bg(if open { style::key() } else { style::bg() })
            .border_1()
            .border_color(if open { style::edge_lit() } else if error { gpui::rgba(0xff2a1a55) } else { style::edge() })
            .cursor_pointer()
            .hover(|s| s.bg(style::key()).border_color(style::edge_lit()))
            .active(|s| s.bg(style::key_hover()))
            .child(label("⌁", if error { style::red() } else { style::faint() }).flex_none())
            .child(label(name.to_ascii_uppercase(), if error { style::red() } else { style::muted() }).flex_none().font_weight(FontWeight::BOLD))
            .when(!arg.is_empty(), |d| d.child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.5)).text_color(style::muted()).child(arg.to_string())))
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
            format!("{} · {}", note_label(key), one_line(arg, 60))
        };
        if let Some(ts) = ts {
            text = format!("{text} · {}", hhmm(*ts));
        }
        let color = if *error { style::red() } else { style::faint() };
        let clickable = !detail.trim().is_empty();
        let p = self.reader.prog(id);
        let idc = id.clone();
        let rule = div()
            .id(SharedString::from(format!("note-{id}")))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().flex_1().h(px(1.0)).bg(if *error { gpui::rgba(0xff2a1a40) } else { style::edge() }))
            .child(label(text, color).when(clickable, |d| d.text_color(if *error { style::red() } else { style::muted() })))
            .child(div().flex_1().h(px(1.0)).bg(if *error { gpui::rgba(0xff2a1a40) } else { style::edge() }))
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

    fn item_el(&self, it: &Item, harness: Harness, width: f32, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let stamp = |who: String, ts: Option<i64>| match ts {
            Some(ts) => format!("{who} · {}", hhmm(ts)),
            None => who,
        };
        match it {
            Item::User { text, ts } => div()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(4.0))
                .child(label(stamp(t("you").to_string(), *ts), style::faint()))
                .child(
                    div()
                        .max_w(px(width * 0.86))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(12.0))
                        .bg(style::key())
                        .border_1()
                        .border_color(style::edge())
                        .child(markdown(text, 13.0, style::text(), &format!("u{ix}"))),
                )
                .into_any_element(),
            Item::Assistant { text, ts } => div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(label(stamp(harness.cap().to_string(), *ts), style::faint()))
                .child(markdown(text, 13.0, gpui::rgba(0xdcdcdcff), &format!("a{ix}")))
                .into_any_element(),
            Item::Tool { .. } => self.tool_run(std::slice::from_ref(it), cx).into_any_element(),
            Item::Note { .. } => self.note_el(it, cx),
        }
    }

    /// One list entry of the transcript (virtualized: called only for visible blocks).
    fn block_el(&mut self, ix: usize, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let Some(tr) = self.reader.transcript.as_ref() else { return div().into_any_element() };
        let off = tr.head_cut as usize;
        if tr.head_cut && ix == 0 {
            return div().pb(px(14.0)).flex().justify_center().child(label(t("head_cut"), style::faint())).into_any_element();
        }
        if ix - off == self.reader.blocks.len() {
            return match &self.composer.pending {
                Some(p) => div().w(px(width)).pb(px(14.0)).child(pending_el(&p.text, width)).into_any_element(),
                None => div().into_any_element(),
            };
        }
        let harness = self.reader.tx_key.as_ref().map_or(Harness::Os, |k| k.0);
        let Some(block) = self.reader.blocks.get(ix - off).cloned() else { return div().into_any_element() };
        let el = match block {
            Block::Item(i) => match tr.items.get(i) {
                Some(it) => {
                    let it = it.clone();
                    self.item_el(&it, harness, width, i, cx)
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
            .child(label("⌁", style::faint()).flex_none())
            .child(label(format!("{} {}", items.len(), t("tools")), style::text()).flex_none().font_weight(FontWeight::BOLD))
            .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.5)).text_color(style::muted()).child(summary))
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

    pub fn render_reader(&mut self, vw: f32, body_h: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.reader.progress();
        let s = self.reader.session.clone()?;
        if p < 0.0005 && !self.reader.open {
            return None;
        }
        let rw = reader_w(vw);
        let o = self.reader.origin;
        let (ox, oy, ow, oh) = o.rect;
        let (fx, fy, fw, fh) = (vw - PAD - rw, PAD, rw, body_h - PAD * 2.0);
        let (x, y, w, h) = (lerp(ox, fx, p), lerp(oy, fy, p), lerp(ow, fw, p), lerp(oh, fh, p));
        let radius = lerp(o.radius, style::RADIUS, p);
        // Secondary content appears late in the open and leaves early in the close.
        let reveal = ((p - 0.45) / 0.55).clamp(0.0, 1.0);
        let opacity = (self.reader.c.x * reveal).clamp(0.0, 1.0);
        let t_opacity = (self.reader.tx.x * reveal).clamp(0.0, 1.0);
        let inner_w = rw - 2.0 - 32.0;
        let morphing = p < 0.999 || !self.reader.open;
        let title = crate::title_of(&s);

        // Meta: PROJECT · BRANCH · MODEL · N MSG · DATE
        let model = self.reader.transcript.as_ref().and_then(|t| t.model.clone()).or_else(|| s.model.clone());
        let mut meta: Vec<String> = vec![s.project().to_ascii_uppercase()];
        if let Some(b) = &s.branch {
            meta.push(b.to_ascii_uppercase());
        }
        if let Some(m) = model {
            meta.push(m.to_ascii_uppercase());
        }
        meta.push(format!("{}{} {}", if s.approx { "~" } else { "" }, s.messages, t("msgs")));
        let (_, mo, d, ..) = local(s.updated_ms);
        meta.push(format!("{d:02} {} {} · {}", crate::i18n::month(mo), hhmm(s.updated_ms), crate::i18n::age(now_ms() - s.updated_ms)));

        // Keys: the pressed key itself reports what happened; disabled keys lose their face and say why on hover.
        let mut any_disabled = false;
        let mut reason: Option<String> = None;
        let mut key_els = Vec::new();
        for (i, (k, text)) in KEYS.iter().enumerate() {
            let enabled = self.key_enabled(*k);
            let flash = self.reader.flash.filter(|f| f.key == i);
            let shown = flash.map_or(t(text), |f| t(f.text));
            let target = key_w(shown);
            let sp = &mut self.reader.keyw[i];
            if sp.target == 0.0 {
                sp.snap(target);
            } else if (sp.target - target).abs() > 0.1 {
                sp.target = target;
                window.request_animation_frame();
            }
            let width = sp.x;
            if let Err(why) = enabled {
                any_disabled = true;
                if self.reader.hover_key == Some(i) {
                    reason = Some(why.map_or_else(|| t("checking").to_string(), why_text));
                }
            }
            let on = enabled.is_ok();
            let kk = *k;
            let text_color = match flash {
                Some(f) if f.bad => style::red(),
                Some(_) => style::text(),
                None if on => style::text(),
                None => style::faint(),
            };
            key_els.push(
                div()
                    .id(SharedString::from(format!("rkey-{i}")))
                    .w(px(width))
                    .h(px(30.0))
                    .px(px(10.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(match flash {
                        Some(f) if f.bad => style::red(),
                        Some(_) => style::edge_lit(),
                        None => style::edge(),
                    })
                    .when(on, |d| {
                        d.bg(style::key()).cursor_pointer().hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit())).active(|s| s.bg(style::faint())).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.run_key(kk, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _w, cx| {
                        let next = if *hovered { Some(i) } else if this.reader.hover_key == Some(i) { None } else { this.reader.hover_key };
                        if next != this.reader.hover_key {
                            this.reader.hover_key = next;
                            cx.notify();
                        }
                    }))
                    .child(label(format!("{:02}", i + 1), style::faint()).flex_none())
                    .child(div().font_family(style::mono()).text_size(px(10.5)).text_color(text_color).child(shown)),
            );
        }

        let body: AnyElement = match &self.reader.transcript {
            _ if self.reader.pending && self.reader.show_reading => {
                div().flex_1().flex().items_center().justify_center().child(label(t("reading"), style::faint())).into_any_element()
            }
            None => div().flex_1().into_any_element(),
            Some(tr) if tr.items.is_empty() && !self.bubble_shown() => {
                div().flex_1().flex().items_center().justify_center().opacity(t_opacity).child(label(t("empty_transcript"), style::faint())).into_any_element()
            }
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
            .h(px(18.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(style::edge())
            .cursor_pointer()
            .hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit()))
            .active(|s| s.bg(style::faint()))
            .child(label("ESC", style::faint()))
            .child(label(t("close"), style::muted()))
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
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(keycap(s.harness, true).opacity(if morphing { 0.0 } else { 1.0 }))
                            .child(label(t("reader"), style::faint()).opacity(opacity)),
                    )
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
            .child(label(meta.join(" · "), style::muted()).opacity(opacity))
            .child(label(s.id.clone(), style::faint()).opacity(opacity))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .opacity(opacity)
                    .child(div().flex().flex_wrap().gap(px(6.0)).children(key_els))
                    .when(any_disabled, |d| d.child(div().h(px(12.0)).child(label(reason.unwrap_or_default(), style::faint())))),
            )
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
        let cols = crate::row_cols(ow);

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
