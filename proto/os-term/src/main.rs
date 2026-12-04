//! os-term: the LLM-first OS terminal.
//! alacritty_terminal does the hard parts (PTY, VT parsing, grid, scrollback, selection); this file is the
//! GPUI front end in the OS style: window glass over the backdrop, one red accent (the cursor), a numbered mono header, no chrome.
//!
//! Rendering model: nothing animates. The view redraws only when the PTY reports new content (Wakeup),
//! on input, or when a one-shot timer (the bell) expires.
//!
//! Every row is drawn as absolutely positioned pieces: background rectangles per color run, text
//! segments placed at their exact column, and cursor overlays. Glyphs that may come from a fallback font
//! (CJK, emoji, symbols) get their own segment so a glyph with a non-cell advance can never shift the
//! columns that follow it.
use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{point_to_viewport, viewport_to_point, Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use gpui::{
    div, font, prelude::*, px, rgb, size, App, Bounds, ClipboardItem, Context, CursorStyle, FocusHandle, FontStyle,
    FontWeight, Hsla, KeyDownEvent, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Rgba, ScrollEvent, StrikethroughStyle, StyledText, TextRun, TitlebarOptions, UnderlineStyle,
    Window, WindowBounds, WindowOptions,
};
use os_ui::{chrome, style};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod bellwatch;

const DEFAULT_FONT_SIZE: f32 = 14.0;
const MIN_FONT_SIZE: f32 = 8.0;
const MAX_FONT_SIZE: f32 = 32.0;
const HEADER_H: f32 = 40.0;
const PAD: f32 = 14.0;
const BELL_MS: u64 = 400;
/// Forwards terminal events (wakeups, title, clipboard...) to the UI thread.
#[derive(Clone)]
struct Listener(Sender<Event>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let _ = self.0.send(event);
    }
}

/// Calm 16-color palettes: desaturated hues so output stays readable without turning the screen into a
/// rainbow. The dark one sits on graphite (and signal); the paper one is printed ink. Every colour reads
/// as text on its own background, and the pairs programs paint as bars (bright white or white on black:
/// tmux, htop) read on each other; on paper "white" is therefore a grey between ink and paper.
/// `palettes_are_legible` checks the contrast.
const PALETTE_DARK: [u32; 16] = [
    0x1a1a1a, 0xff4a3a, 0x9cc58b, 0xe6c36a, 0x8fa8c8, 0xc0a0d0, 0x8cc4c4, 0xc8c8c8, // normal
    0x75736c, 0xff6a5a, 0xb3dba2, 0xf2d68f, 0xa9c1e0, 0xd6bce3, 0xa8dcdc, 0xf2f2f2, // bright
];
const PALETTE_PAPER: [u32; 16] = [
    0x151513, 0xc21d15, 0x2a7430, 0x875800, 0x2a4fe0, 0x8a3fa0, 0x1c6c6c, 0x6b6963, // normal
    0x57554f, 0xc02a1a, 0x2b7631, 0x8f5f00, 0x3355e6, 0x8c40a8, 0x1d7373, 0x85837c, // bright
];

fn palette() -> &'static [u32; 16] {
    if style::is_light() { &PALETTE_PAPER } else { &PALETTE_DARK }
}

/// Default text and background: the theme's ink on the window body (the body shows through cells
/// with the default background).
fn term_fg() -> u32 {
    if style::is_light() { style::tokens().ink } else { 0xdcdcdc }
}

fn term_bg() -> u32 {
    style::tokens().panel
}

/// Selected cells.
fn sel_bg() -> u32 {
    if style::is_light() { 0xd6d3cb } else { 0x3a3a3a }
}

/// Unfocused (hollow) cursor outline.
fn cursor_idle() -> u32 {
    style::tokens().ink3
}

fn rgb_u32(c: Rgb) -> u32 {
    ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32
}

/// xterm 256-color table.
fn indexed(i: u8) -> u32 {
    match i {
        0..=15 => palette()[i as usize],
        16..=231 => {
            let i = i - 16;
            let step = |v: u8| if v == 0 { 0 } else { 55 + v as u32 * 40 };
            (step(i / 36) << 16) | (step((i / 6) % 6) << 8) | step(i % 6)
        }
        _ => {
            let v = 8 + (i as u32 - 232) * 10;
            (v << 16) | (v << 8) | v
        }
    }
}

fn resolve(color: Color, colors: &alacritty_terminal::term::color::Colors) -> u32 {
    match color {
        Color::Spec(c) => rgb_u32(c),
        Color::Indexed(i) => colors[i as usize].map(rgb_u32).unwrap_or_else(|| indexed(i)),
        Color::Named(n) => {
            if let Some(c) = colors[n] {
                return rgb_u32(c);
            }
            let idx = n as usize;
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => term_fg(),
                NamedColor::Background => term_bg(),
                NamedColor::Cursor => style_u32(style::accent()),
                NamedColor::DimForeground => style::tokens().ink2,
                _ if idx < 16 => palette()[idx],
                // Dim variants follow the named colors (DimBlack..DimWhite).
                _ => {
                    let base = palette()[(idx.saturating_sub(NamedColor::DimBlack as usize)) % 8];
                    dim(base)
                }
            }
        }
    }
}

fn style_u32(c: Rgba) -> u32 {
    (((c.r * 255.0) as u32) << 16) | (((c.g * 255.0) as u32) << 8) | (c.b * 255.0) as u32
}

/// Dim text: 40% of the way into the background (darker on graphite, lighter on paper).
fn dim(c: u32) -> u32 {
    let b = term_bg();
    let f = |s: u32| {
        let (x, y) = ((c >> s & 0xff) as f32, (b >> s & 0xff) as f32);
        (x + (y - x) * 0.4).round() as u32
    };
    (f(16) << 16) | (f(8) << 8) | f(0)
}

/// Rough perceived brightness 0..255.
fn luma(c: u32) -> u32 {
    ((c >> 16 & 0xff) * 3 + (c >> 8 & 0xff) * 6 + (c & 0xff)) / 10
}

fn hsla(c: u32) -> Hsla {
    Hsla::from(rgb(c))
}

/// Characters the mono font is known to draw at exactly one cell. Everything else is placed in its own
/// segment at its column, so fallback-font glyphs cannot push the rest of the row sideways.
fn cell_safe(c: char) -> bool {
    matches!(c as u32, 0x20..=0x7e | 0xa0..=0x24f | 0x2500..=0x259f)
}

// ---------------------------------------------------------------------------------------------
// Command line
// ---------------------------------------------------------------------------------------------

struct Args {
    working_directory: Option<PathBuf>,
    command: Option<(String, Vec<String>)>,
    title: Option<String>,
    class: String,
}

const USAGE: &str = "usage: os-term [--working-directory DIR] [--title TITLE] [--class APP_ID] [-e COMMAND [ARGS...]]";

fn parse_args() -> Args {
    let mut args = Args { working_directory: None, command: None, title: None, class: "os-terminal".into() };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        let value = |it: &mut dyn Iterator<Item = String>| inline.clone().or_else(|| it.next());
        match flag.as_str() {
            "--working-directory" | "-d" => args.working_directory = value(&mut it).map(PathBuf::from),
            "--title" | "-T" | "-t" => args.title = value(&mut it),
            "--class" | "--app-id" => {
                if let Some(c) = value(&mut it) {
                    args.class = c;
                }
            }
            "-e" | "--command" => {
                let rest: Vec<String> = it.by_ref().collect();
                if let Some((prog, rest)) = rest.split_first() {
                    // A single argument with spaces ("-e 'htop -d 10'") runs through sh, like most terminals.
                    args.command = if rest.is_empty() && prog.contains(char::is_whitespace) {
                        Some(("/bin/sh".into(), vec!["-c".into(), prog.clone()]))
                    } else {
                        Some((prog.clone(), rest.to_vec()))
                    };
                }
                break;
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => eprintln!("os-term: ignoring unknown argument {other:?}\n{USAGE}"),
        }
    }
    if let Some(dir) = &args.working_directory {
        if !dir.is_dir() {
            eprintln!("os-term: {} is not a directory, using $HOME", dir.display());
            args.working_directory = None;
        }
    }
    args
}

// ---------------------------------------------------------------------------------------------
// URLs
// ---------------------------------------------------------------------------------------------

#[derive(Clone, PartialEq)]
struct UrlHit {
    line: Line,
    start: usize,
    /// Last column (inclusive).
    end: usize,
    url: String,
}

fn url_char(c: char) -> bool {
    !c.is_whitespace()
        && !c.is_control()
        && c != '\0'
        && (c.is_ascii() || c.is_alphanumeric())
        && !matches!(c, '<' | '>' | '"' | '`' | '{' | '}' | '|' | '\\' | '^')
}

/// The http(s) URL under `point`, if any (single line).
fn url_at<T>(term: &Term<T>, point: GridPoint) -> Option<UrlHit> {
    let grid = term.grid();
    if point.line < Line(-(grid.history_size() as i32)) || point.line >= Line(grid.screen_lines() as i32) {
        return None;
    }
    let row = &grid[point.line];
    let mut cols = Vec::with_capacity(grid.columns());
    let mut chars = Vec::with_capacity(grid.columns());
    for c in 0..grid.columns() {
        let cell = &row[Column(c)];
        if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        cols.push(c);
        chars.push(cell.c);
    }
    let starts = |i: usize, p: &str| p.chars().enumerate().all(|(k, pc)| chars.get(i + k) == Some(&pc));
    let mut i = 0;
    while i < chars.len() {
        if !(starts(i, "https://") || starts(i, "http://")) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && url_char(chars[j]) {
            j += 1;
        }
        // Trailing punctuation and unbalanced closing brackets belong to the sentence, not the URL.
        loop {
            let s = &chars[i..j];
            let count = |c: char| s.iter().filter(|&&x| x == c).count();
            match s.last() {
                Some('.' | ',' | ';' | ':' | '!' | '?' | '\'') => j -= 1,
                Some(')') if count('(') < count(')') => j -= 1,
                Some(']') if count('[') < count(']') => j -= 1,
                _ => break,
            }
        }
        let url: String = chars[i..j].iter().collect();
        let (start, end) = (cols[i], cols[j - 1]);
        let end = if row[Column(end)].flags.contains(Flags::WIDE_CHAR) { end + 1 } else { end };
        if url.len() > "https://".len() && (start..=end).contains(&point.column.0) {
            return Some(UrlHit { line: point.line, start, end, url });
        }
        i = j.max(i + 1);
    }
    None
}

/// Opens a URL with xdg-open in its own session, so it outlives the terminal and never becomes our zombie.
fn open_url(url: &str) {
    use std::process::{Command, Stdio};
    let spawned = Command::new("setsid")
        .args(["-f", "xdg-open", url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match spawned {
        // `setsid -f` forks and returns at once; reap it off the UI thread.
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => log::warn!("could not run xdg-open: {e}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Mouse reporting
// ---------------------------------------------------------------------------------------------

/// xterm mouse report bytes. `button`: 0/1/2 buttons, +32 for motion, 64/65 wheel up/down.
/// SGR (1006) when the app asked for it, else the legacy X10 encoding (UTF-8 coordinates with 1005).
fn mouse_bytes(mode: TermMode, button: u8, pressed: bool, (row, col): (usize, usize), shift: bool, alt: bool, ctrl: bool) -> Option<Vec<u8>> {
    let mut b = button + 4 * shift as u8 + 8 * alt as u8 + 16 * ctrl as u8;
    let (x, y) = (col + 1, row + 1);
    if mode.contains(TermMode::SGR_MOUSE) {
        return Some(format!("\x1b[<{b};{x};{y}{}", if pressed { 'M' } else { 'm' }).into_bytes());
    }
    // Legacy encoding: a release does not say which button went up.
    if !pressed {
        b = (b & !3) | 3;
    }
    let mut out = b"\x1b[M".to_vec();
    out.push(32 + b);
    let utf8 = mode.contains(TermMode::UTF8_MOUSE);
    for v in [x, y] {
        let v = v + 32;
        if utf8 && v < 0x800 {
            let mut buf = [0u8; 4];
            out.extend_from_slice(char::from_u32(v as u32)?.encode_utf8(&mut buf).as_bytes());
        } else if v <= 255 {
            out.push(v as u8);
        } else {
            return None; // out of range for this encoding
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------------------------
// Frame building
// ---------------------------------------------------------------------------------------------

/// A text piece of a row, drawn starting at `col`.
struct Segment {
    col: usize,
    text: String,
    runs: Vec<TextRun>,
}

enum CursorMark {
    /// 2px bar at the left edge of the cell.
    Beam,
    /// 2px bar at the bottom of the cell.
    Underline,
    /// 1px outline of the cell in the given color.
    Hollow(u32),
}

#[derive(Default)]
struct RowPaint {
    /// (column, width in cells, color)
    rects: Vec<(usize, usize, u32)>,
    segments: Vec<Segment>,
    /// (column, width in cells, kind)
    cursor: Option<(usize, usize, CursorMark)>,
}

struct Frame {
    rows: Vec<RowPaint>,
    offset: usize,
    history: usize,
}

type RunKey = (u32, Flags);

struct RowBuilder {
    paint: RowPaint,
    /// Open segment, its last run key and the blanks seen since its last visible cell.
    open: Option<(Segment, RunKey, usize)>,
}

impl RowBuilder {
    fn rect(&mut self, col: usize, width: usize, color: u32) {
        if let Some(last) = self.paint.rects.last_mut() {
            if last.2 == color && last.0 + last.1 == col {
                last.1 += width;
                return;
            }
        }
        self.paint.rects.push((col, width, color));
    }

    fn close(&mut self) {
        if let Some((seg, _, _)) = self.open.take() {
            self.paint.segments.push(seg);
        }
    }

    /// Blank cell: only remembered, written lazily if more text follows on the row.
    fn blank(&mut self) {
        if let Some((_, _, gap)) = self.open.as_mut() {
            *gap += 1;
        }
    }

    fn text(&mut self, col: usize, s: &str, key: RunKey, own_segment: bool) {
        // Long gaps start a new segment instead of shaping a run of spaces.
        let reuse = match &self.open {
            Some((seg, _, gap)) => !own_segment && *gap <= 8 && seg.col + seg_cells(seg) + gap == col,
            None => false,
        };
        if !reuse {
            self.close();
            self.open = Some((Segment { col, text: String::new(), runs: Vec::new() }, key, 0));
        }
        let (seg, last_key, gap) = self.open.as_mut().unwrap();
        if *gap > 0 {
            // Pending blanks extend the previous run (their color does not matter), unless that run
            // draws lines (underline/strike), which must not reach into the blanks.
            seg.text.extend(std::iter::repeat(' ').take(*gap));
            if last_key.1.intersects(Flags::UNDERLINE | Flags::STRIKEOUT) {
                *last_key = (last_key.0, Flags::empty());
                seg.runs.push(run_for(*last_key, *gap));
            } else if let Some(r) = seg.runs.last_mut() {
                r.len += *gap;
            }
            *gap = 0;
        }
        if seg.runs.is_empty() || *last_key != key {
            seg.runs.push(run_for(key, 0));
            *last_key = key;
        }
        seg.text.push_str(s);
        seg.runs.last_mut().unwrap().len += s.len();
        if own_segment {
            self.close();
        }
    }
}

/// Cells covered by a segment that only holds cell-safe text (one char per cell).
fn seg_cells(seg: &Segment) -> usize {
    seg.text.chars().count()
}

fn run_for((fg, flags): RunKey, len: usize) -> TextRun {
    let mut f = font(style::mono());
    if flags.contains(Flags::BOLD) {
        f.weight = FontWeight::BOLD;
    }
    if flags.contains(Flags::ITALIC) {
        f.style = FontStyle::Italic;
    }
    TextRun {
        len,
        font: f,
        color: hsla(fg),
        background_color: None,
        underline: flags.contains(Flags::UNDERLINE).then(|| UnderlineStyle { thickness: px(1.0), color: Some(hsla(fg)), wavy: false }),
        strikethrough: flags.contains(Flags::STRIKEOUT).then(|| StrikethroughStyle { thickness: px(1.0), color: Some(hsla(fg)) }),
    }
}

// ---------------------------------------------------------------------------------------------
// The view
// ---------------------------------------------------------------------------------------------

struct TermView {
    term: Arc<FairMutex<Term<Listener>>>,
    pty: EventLoopSender,
    events: Receiver<Event>,
    focus: FocusHandle,
    font_size: f32,
    /// Cell size in pixels (measured from the font; None = re-measure).
    cell: Option<(f32, f32)>,
    grid: (u16, u16),
    /// Title set by the running program (OSC 0/2).
    title: String,
    /// --title: fixed window title.
    fixed_title: Option<String>,
    applied_title: String,
    /// Left button drag is extending the selection.
    selecting: bool,
    last_sel: Option<(GridPoint, Side)>,
    /// Button code currently held down and reported to the app (mouse mode).
    reported_button: Option<u8>,
    last_motion: Option<(usize, usize)>,
    /// Viewport cell under the pointer.
    hover: Option<(usize, usize)>,
    ctrl: bool,
    hover_url: Option<UrlHit>,
    bell_until: Option<Instant>,
    was_focused: Option<bool>,
    /// Fractional wheel lines carried between trackpad events.
    scroll_acc: f32,
    /// What the Doorbell's watcher sees of the output (bellwatch.rs).
    seen: Arc<bellwatch::Seen>,
}

impl TermView {
    fn new(args: &Args, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = channel();
        let listener = Listener(tx);
        let (cols, rows) = (100u16, 30u16);
        let term = Arc::new(FairMutex::new(Term::new(Config::default(), &TermSize::new(cols as usize, rows as usize), listener.clone())));
        let mut env = HashMap::new();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        env.insert("TERM_PROGRAM".to_string(), "os-term".to_string());
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let options = tty::Options {
            shell: args.command.clone().map(|(prog, a)| tty::Shell::new(prog, a)),
            working_directory: args.working_directory.clone().or(home),
            env,
            ..Default::default()
        };
        let ws = WindowSize { num_lines: rows, num_cols: cols, cell_width: 8, cell_height: 18 };
        let pty = match tty::new(&options, ws, 0) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("os-term: could not start the command: {e}");
                std::process::exit(1);
            }
        };
        // The Doorbell watches the output and the foreground program (bellwatch.rs).
        let seen = Arc::new(bellwatch::Seen::default());
        if let Ok(master) = pty.file().try_clone() {
            bellwatch::spawn(seen.clone(), master);
        }
        let pty = match bellwatch::Tee::new(pty, seen.clone()) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("os-term: could not start the command: {e}");
                std::process::exit(1);
            }
        };
        let event_loop = EventLoop::new(term.clone(), listener, pty, false, false).expect("could not start the pty loop");
        let sender = event_loop.channel();
        event_loop.spawn();

        // Drain terminal events on the UI thread (~120 Hz); redraw only when the grid changed.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(8)).await;
            let alive = this.update(cx, |view, cx| view.drain_events(cx));
            if alive.is_err() {
                break;
            }
        })
        .detach();

        Self {
            term,
            pty: sender,
            events: rx,
            focus: cx.focus_handle(),
            font_size: DEFAULT_FONT_SIZE,
            cell: None,
            grid: (cols, rows),
            title: String::new(),
            fixed_title: args.title.clone(),
            applied_title: String::new(),
            selecting: false,
            last_sel: None,
            reported_button: None,
            last_motion: None,
            hover: None,
            ctrl: false,
            hover_url: None,
            bell_until: None,
            was_focused: None,
            scroll_acc: 0.0,
            seen,
        }
    }

    fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let _ = self.pty.send(Msg::Input(bytes.into()));
    }

    fn drain_events(&mut self, cx: &mut Context<Self>) {
        let mut dirty = false;
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                Event::Wakeup => dirty = true,
                Event::Title(t) => {
                    self.title = t;
                    dirty = true;
                }
                Event::ResetTitle => {
                    self.title.clear();
                    dirty = true;
                }
                Event::Bell => {
                    self.bell_until = Some(Instant::now() + Duration::from_millis(BELL_MS));
                    dirty = true;
                    // One redraw when the flash ends; no frames in between.
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(BELL_MS + 10)).await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    })
                    .detach();
                }
                Event::PtyWrite(s) => self.write(s.into_bytes()),
                Event::ClipboardStore(_, text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Event::ClipboardLoad(_, format) => {
                    let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
                    self.write(format(&text).into_bytes());
                }
                Event::ColorRequest(index, format) => {
                    let c = if index < 256 { indexed(index as u8) } else if index == 256 { term_fg() } else { term_bg() };
                    let rgb = Rgb { r: (c >> 16) as u8, g: (c >> 8) as u8, b: c as u8 };
                    self.write(format(rgb).into_bytes());
                }
                Event::TextAreaSizeRequest(format) => {
                    let (cw, ch) = self.cell.unwrap_or((8.0, 18.0));
                    let ws = WindowSize { num_lines: self.grid.1, num_cols: self.grid.0, cell_width: cw as u16, cell_height: ch as u16 };
                    self.write(format(ws).into_bytes());
                }
                // The child is gone (the PTY loop already reaped it): close the window and exit.
                Event::Exit | Event::ChildExit(_) => {
                    cx.quit();
                    return;
                }
                _ => {}
            }
        }
        if dirty {
            cx.notify();
        }
    }

    /// Fits the grid to the window; tells the shell about the new size.
    fn fit(&mut self, window: &mut Window) {
        let fs = self.font_size;
        let (cw, ch) = *self.cell.get_or_insert_with(|| {
            let ts = window.text_system();
            let id = ts.resolve_font(&font(style::mono()));
            let w = ts.advance(id, px(fs), 'm').map(|s| f32::from(s.width)).unwrap_or(fs * 0.6);
            (w, (fs * 1.4).round())
        });
        let vp = window.viewport_size();
        let cols = ((f32::from(vp.width) - PAD * 2.0) / cw).floor().max(10.0) as u16;
        let rows = ((f32::from(vp.height) - HEADER_H - PAD * 2.0) / ch).floor().max(3.0) as u16;
        if (cols, rows) != self.grid {
            self.grid = (cols, rows);
            self.term.lock().resize(TermSize::new(cols as usize, rows as usize));
            let _ = self.pty.send(Msg::Resize(WindowSize { num_lines: rows, num_cols: cols, cell_width: cw as u16, cell_height: ch as u16 }));
        }
    }

    fn set_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        let size = size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        if size != self.font_size {
            self.font_size = size;
            self.cell = None; // fit() re-measures and resizes the PTY on the next render
            cx.notify();
        }
    }

    fn paste_text(&mut self, text: String) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let body = if bracketed { format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")) } else { text.replace("\r\n", "\r").replace('\n', "\r") };
        self.term.lock().scroll_display(Scroll::Bottom);
        self.seen.input();
        self.write(body.into_bytes());
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.paste_text(text);
        }
    }

    /// Middle click / Shift+Insert: the primary selection, falling back to the clipboard.
    fn paste_primary(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_primary().and_then(|c| c.text()).or_else(|| cx.read_from_clipboard().and_then(|c| c.text()));
        if let Some(text) = text {
            self.paste_text(text);
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.term.lock().selection_to_string().filter(|t| !t.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let key = ks.key.as_str();
        log::debug!("key {key:?} char {:?} ctrl={} shift={} alt={}", ks.key_char, m.control, m.shift, m.alt);
        // Terminal-level shortcuts.
        if m.control && m.shift {
            match key {
                "v" | "V" => {
                    self.paste(cx);
                    cx.stop_propagation();
                    return;
                }
                "c" | "C" => {
                    self.copy(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        if m.control && !m.alt {
            let zoom = match key {
                "=" | "+" | "add" => Some(self.font_size + 1.0),
                "-" | "_" | "subtract" => Some(self.font_size - 1.0),
                "0" if !m.shift => Some(DEFAULT_FONT_SIZE),
                _ => None,
            };
            if let Some(z) = zoom {
                self.set_font_size(z, cx);
                cx.stop_propagation();
                return;
            }
        }
        if m.shift && !m.control && key == "insert" {
            self.paste_primary(cx);
            cx.stop_propagation();
            return;
        }
        if m.shift && matches!(key, "pageup" | "pagedown") {
            self.term.lock().scroll_display(if key == "pageup" { Scroll::PageUp } else { Scroll::PageDown });
            cx.notify();
            return;
        }
        let app_cursor = self.term.lock().mode().contains(TermMode::APP_CURSOR);
        // xterm modifier parameter: 1 + shift + 2*alt + 4*ctrl
        let modp = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
        let csi = |final_: char| -> String {
            if modp > 1 {
                format!("\x1b[1;{modp}{final_}")
            } else if app_cursor {
                format!("\x1bO{final_}")
            } else {
                format!("\x1b[{final_}")
            }
        };
        let tilde = |n: u8| -> String { if modp > 1 { format!("\x1b[{n};{modp}~") } else { format!("\x1b[{n}~") } };
        let seq: Option<String> = match key {
            "enter" => Some(if m.alt { "\x1b\r".into() } else { "\r".into() }),
            "backspace" => Some(if m.alt { "\x1b\x7f".into() } else if m.control { "\x08".into() } else { "\x7f".into() }),
            "tab" => Some(if m.shift { "\x1b[Z".into() } else { "\t".into() }),
            "escape" => Some("\x1b".into()),
            "up" => Some(csi('A')),
            "down" => Some(csi('B')),
            "right" => Some(csi('C')),
            "left" => Some(csi('D')),
            "home" => Some(csi('H')),
            "end" => Some(csi('F')),
            "insert" => Some(tilde(2)),
            "delete" => Some(tilde(3)),
            "pageup" => Some(tilde(5)),
            "pagedown" => Some(tilde(6)),
            "f1" => Some("\x1bOP".into()),
            "f2" => Some("\x1bOQ".into()),
            "f3" => Some("\x1bOR".into()),
            "f4" => Some("\x1bOS".into()),
            "f5" => Some(tilde(15)),
            "f6" => Some(tilde(17)),
            "f7" => Some(tilde(18)),
            "f8" => Some(tilde(19)),
            "f9" => Some(tilde(20)),
            "f10" => Some(tilde(21)),
            "f11" => Some(tilde(23)),
            "f12" => Some(tilde(24)),
            "space" if m.control => Some("\0".into()),
            k if m.control && !m.shift && k.chars().count() == 1 => {
                let c = k.chars().next().unwrap().to_ascii_lowercase();
                match c {
                    'a'..='z' => Some(((c as u8 - b'a' + 1) as char).to_string()),
                    '[' => Some("\x1b".into()),
                    '\\' => Some("\x1c".into()),
                    ']' => Some("\x1d".into()),
                    _ => None,
                }
                .map(|s| if m.alt { format!("\x1b{s}") } else { s })
            }
            _ => ks.key_char.clone().filter(|_| !m.control && !m.platform).map(|t| if m.alt { format!("\x1b{t}") } else { t }),
        };
        if let Some(seq) = seq {
            self.term.lock().scroll_display(Scroll::Bottom);
            self.seen.input();
            self.write(seq.into_bytes());
            cx.stop_propagation();
        }
    }

    // ----- mouse ------------------------------------------------------------------------------

    /// Window position -> viewport cell (row, col) and the cell half it falls in.
    fn cell_at(&self, pos: gpui::Point<Pixels>) -> ((usize, usize), Side) {
        let (cw, ch) = self.cell.unwrap_or((8.0, 18.0));
        let (cols, rows) = (self.grid.0.max(1) as usize, self.grid.1.max(1) as usize);
        let x = f32::from(pos.x) - PAD;
        let y = f32::from(pos.y) - HEADER_H - PAD;
        let fx = (x / cw).max(0.0);
        let col = (fx.floor() as usize).min(cols - 1);
        let row = ((y / ch).max(0.0).floor() as usize).min(rows - 1);
        let side = if x < 0.0 {
            Side::Left
        } else if fx.floor() as usize >= cols || fx.fract() >= 0.5 {
            Side::Right
        } else {
            Side::Left
        };
        ((row, col), side)
    }

    fn grid_point(&self, (row, col): (usize, usize)) -> GridPoint {
        let offset = self.term.lock().grid().display_offset();
        viewport_to_point(offset, GridPoint::new(row, Column(col)))
    }

    /// True when the app wants mouse events and the user is not forcing selection with Shift.
    fn reporting(&self, mods: &Modifiers) -> Option<TermMode> {
        let mode = *self.term.lock().mode();
        (mode.intersects(TermMode::MOUSE_MODE) && !mods.shift).then_some(mode)
    }

    /// Sends one xterm mouse report. `button`: 0/1/2 buttons, +32 motion, 64/65 wheel.
    fn mouse_report(&self, mode: TermMode, button: u8, pressed: bool, cell: (usize, usize), mods: &Modifiers) {
        if let Some(bytes) = mouse_bytes(mode, button, pressed, cell, mods.shift, mods.alt, mods.control) {
            self.write(bytes);
        }
    }

    fn button_code(b: MouseButton) -> Option<u8> {
        match b {
            MouseButton::Left => Some(0),
            MouseButton::Middle => Some(1),
            MouseButton::Right => Some(2),
            _ => None,
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let (cell, side) = self.cell_at(ev.position);
        if let Some(mode) = self.reporting(&ev.modifiers) {
            if let Some(code) = Self::button_code(ev.button) {
                self.mouse_report(mode, code, true, cell, &ev.modifiers);
                self.reported_button = Some(code);
                self.last_motion = Some(cell);
            }
            return;
        }
        match ev.button {
            MouseButton::Left => {
                let point = self.grid_point(cell);
                if ev.modifiers.control {
                    let hit = url_at(&self.term.lock(), point);
                    if let Some(hit) = hit {
                        open_url(&hit.url);
                        return;
                    }
                }
                let ty = match ev.click_count {
                    0 | 1 => SelectionType::Simple,
                    2 => SelectionType::Semantic,
                    _ => SelectionType::Lines,
                };
                self.term.lock().selection = Some(Selection::new(ty, point, side));
                self.selecting = true;
                self.last_sel = Some((point, side));
                if ty != SelectionType::Simple {
                    // Words and lines are complete on click: hand them to the primary selection now.
                    self.publish_primary(cx);
                }
                cx.notify();
            }
            MouseButton::Middle => self.paste_primary(cx),
            _ => {}
        }
    }

    fn publish_primary(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.term.lock().selection_to_string().filter(|t| !t.is_empty()) {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
    }

    fn finish_selection(&mut self, cx: &mut Context<Self>) {
        self.selecting = false;
        self.last_sel = None;
        let empty = {
            let mut term = self.term.lock();
            let empty = term.selection.as_ref().map_or(true, |s| s.is_empty());
            if empty {
                term.selection = None;
            }
            empty
        };
        if !empty {
            self.publish_primary(cx);
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, ev: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(code) = self.reported_button {
            if Self::button_code(ev.button) == Some(code) {
                let mode = *self.term.lock().mode();
                let (cell, _) = self.cell_at(ev.position);
                if mode.intersects(TermMode::MOUSE_MODE) {
                    self.mouse_report(mode, code, false, cell, &ev.modifiers);
                }
                self.reported_button = None;
            }
            return;
        }
        if ev.button == MouseButton::Left && self.selecting {
            self.finish_selection(cx);
        }
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let (cell, side) = self.cell_at(ev.position);
        self.hover = Some(cell);
        self.ctrl = ev.modifiers.control;
        self.refresh_url_hover(cx);

        if self.selecting {
            if ev.pressed_button != Some(MouseButton::Left) {
                // The button went up outside the window.
                self.finish_selection(cx);
                return;
            }
            let point = self.grid_point(cell);
            if self.last_sel != Some((point, side)) {
                self.last_sel = Some((point, side));
                if let Some(sel) = self.term.lock().selection.as_mut() {
                    sel.update(point, side);
                }
                cx.notify();
            }
            return;
        }

        if let Some(mode) = self.reporting(&ev.modifiers) {
            if self.last_motion == Some(cell) {
                return;
            }
            let held = ev.pressed_button.and_then(Self::button_code);
            let code = match held {
                Some(b) if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => Some(32 + b),
                None if mode.contains(TermMode::MOUSE_MOTION) => Some(32 + 3),
                _ => None,
            };
            if let Some(code) = code {
                self.mouse_report(mode, code, true, cell, &ev.modifiers);
                self.last_motion = Some(cell);
            }
        }
    }

    fn on_modifiers(&mut self, ev: &ModifiersChangedEvent, cx: &mut Context<Self>) {
        self.ctrl = ev.modifiers.control;
        self.refresh_url_hover(cx);
    }

    /// Re-detects the URL under the pointer while Ctrl is held; redraws only when it changes.
    fn refresh_url_hover(&mut self, cx: &mut Context<Self>) {
        let hit = match (self.ctrl, self.hover) {
            (true, Some(cell)) => {
                let point = self.grid_point(cell);
                url_at(&self.term.lock(), point)
            }
            _ => None,
        };
        if hit != self.hover_url {
            self.hover_url = hit;
            cx.notify();
        }
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let ch = self.cell.map(|c| c.1).unwrap_or(18.0);
        self.scroll_acc += f32::from(ev.delta.pixel_delta(px(ch)).y) / ch;
        let lines = self.scroll_acc.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_acc -= lines as f32;
        if let Some(mode) = self.reporting(&ev.modifiers) {
            let (cell, _) = self.cell_at(ev.position);
            let code = if lines > 0 { 64 } else { 65 };
            for _ in 0..lines.unsigned_abs().min(10) {
                self.mouse_report(mode, code, true, cell, &ev.modifiers);
            }
            return;
        }
        let mut term = self.term.lock();
        let mode = *term.mode();
        if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
            // Full-screen apps (less, man) get arrow keys instead of scrollback.
            drop(term);
            let key = if lines > 0 { "\x1bOA" } else { "\x1bOB" };
            self.write(key.repeat(lines.unsigned_abs() as usize).into_bytes());
        } else {
            term.scroll_display(Scroll::Delta(lines));
            drop(term);
            self.refresh_url_hover(cx);
        }
        cx.notify();
    }

    // ----- frame ------------------------------------------------------------------------------

    fn frame(&self, focused: bool) -> Frame {
        let term = self.term.lock();
        let url = match (self.ctrl, self.hover) {
            (true, Some((row, col))) => {
                url_at(&term, viewport_to_point(term.grid().display_offset(), GridPoint::new(row, Column(col))))
            }
            _ => None,
        };
        let history = term.grid().history_size();
        let content = term.renderable_content();
        let offset = content.display_offset;
        let cursor_shape = content.cursor.shape;
        let cursor_point = content.cursor.point;
        let cursor_vp = point_to_viewport(offset, cursor_point).filter(|_| cursor_shape != CursorShape::Hidden);
        let selection = content.selection;
        let screen = term.screen_lines();
        let mut rows: Vec<RowBuilder> = (0..screen).map(|_| RowBuilder { paint: RowPaint::default(), open: None }).collect();

        for item in content.display_iter {
            let Ok(row) = usize::try_from(item.point.line.0 + offset as i32) else { continue };
            if row >= screen {
                continue;
            }
            let cell = item.cell;
            let col = item.point.column.0;
            // The right half of a wide char is drawn by the wide char itself.
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let width = if wide { 2 } else { 1 };

            let mut fg = resolve(cell.fg, content.colors);
            let mut bg = match cell.bg {
                Color::Named(NamedColor::Background) => None,
                other => Some(resolve(other, content.colors)),
            };
            if cell.flags.contains(Flags::INVERSE) {
                let b = bg.unwrap_or(term_bg());
                bg = Some(fg);
                fg = b;
            }
            if cell.flags.contains(Flags::DIM) {
                fg = dim(fg);
            }
            let hidden = cell.flags.contains(Flags::HIDDEN);
            if selection.is_some_and(|s| s.contains_cell(&item, cursor_point, cursor_shape)) {
                bg = Some(sel_bg());
                if luma(fg) < 0x70 {
                    fg = term_fg();
                }
            }
            let at_cursor = cursor_vp.is_some_and(|p| p.line == row && p.column.0 == col);
            if at_cursor {
                let mark = match (focused, cursor_shape) {
                    (true, CursorShape::Block) => {
                        // The active thing on screen: the action colour, its ink on it.
                        bg = Some(style_u32(style::accent()));
                        fg = style_u32(style::accent_ink());
                        None
                    }
                    (true, CursorShape::Beam) => Some(CursorMark::Beam),
                    (true, CursorShape::Underline) => Some(CursorMark::Underline),
                    (true, _) => Some(CursorMark::Hollow(style_u32(style::accent()))),
                    (false, _) => Some(CursorMark::Hollow(cursor_idle())),
                };
                if let Some(mark) = mark {
                    rows[row].paint.cursor = Some((col, width, mark));
                }
            }
            if let Some(bg) = bg {
                rows[row].rect(col, width, bg);
            }

            let mut flags = cell.flags & (Flags::BOLD | Flags::ITALIC | Flags::UNDERLINE | Flags::STRIKEOUT);
            if cell.flags.intersects(Flags::DOUBLE_UNDERLINE | Flags::UNDERCURL | Flags::DOTTED_UNDERLINE | Flags::DASHED_UNDERLINE) {
                flags |= Flags::UNDERLINE;
            }
            if url.as_ref().is_some_and(|u| u.line == item.point.line && (u.start..=u.end).contains(&col)) {
                flags |= Flags::UNDERLINE;
            }
            let c = if cell.c == '\0' || cell.c == '\t' { ' ' } else { cell.c };
            let b = &mut rows[row];
            if hidden || (c == ' ' && !flags.intersects(Flags::UNDERLINE | Flags::STRIKEOUT)) {
                b.blank();
                if hidden {
                    b.close();
                }
                continue;
            }
            let mut s = String::new();
            s.push(c);
            if let Some(zw) = cell.zerowidth() {
                s.extend(zw.iter());
            }
            let own = wide || !cell_safe(c) || s.len() != c.len_utf8();
            b.text(col, &s, (fg, flags), own);
        }

        let rows = rows
            .into_iter()
            .map(|mut b| {
                b.close();
                b.paint
            })
            .collect();
        Frame { rows, offset, history }
    }
}

impl Render for TermView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fit(window);
        let focused = self.focus.is_focused(window) && window.is_window_active();
        if self.was_focused != Some(focused) {
            if self.was_focused.is_some() && self.term.lock().mode().contains(TermMode::FOCUS_IN_OUT) {
                self.write(if focused { &b"\x1b[I"[..] } else { &b"\x1b[O"[..] });
            }
            self.was_focused = Some(focused);
        }
        let window_title = self.fixed_title.clone().unwrap_or_else(|| if self.title.is_empty() { "Terminal".into() } else { self.title.clone() });
        if window_title != self.applied_title {
            window.set_window_title(&window_title);
            self.applied_title = window_title;
        }

        let frame = self.frame(focused);
        let (cw, ch) = self.cell.unwrap_or((8.0, 18.0));
        let fs = self.font_size;
        let title = if !self.title.is_empty() {
            self.title.to_uppercase()
        } else {
            self.fixed_title.as_deref().unwrap_or("SHELL").to_uppercase()
        };
        let (cols, nrows) = self.grid;
        let bell = self.bell_until.is_some_and(|t| Instant::now() < t);
        let mouse_mode = self.term.lock().mode().intersects(TermMode::MOUSE_MODE);

        let mono = || div().font_family(style::mono()).text_size(px(style::size::LABEL));

        // Scrollback position: a thin track with a red thumb plus the line count, only when scrolled up.
        let scroll_ind = (frame.offset > 0).then(|| {
            const TRACK: f32 = 56.0;
            let total = (frame.history + nrows as usize).max(1) as f32;
            let thumb = (TRACK * nrows as f32 / total).clamp(3.0, TRACK);
            // Top of history = left end, live bottom = right end.
            let pos = 1.0 - frame.offset as f32 / frame.history.max(1) as f32;
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(mono().text_color(style::accent_text()).child(format!("↑{}", frame.offset)))
                .child(
                    div()
                        .relative()
                        .w(px(TRACK))
                        .h(px(2.0))
                        .bg(style::edge_lit())
                        .child(div().absolute().top_0().left(px((TRACK - thumb) * pos)).w(px(thumb)).h(px(2.0)).bg(style::accent())),
                )
                .child(mono().text_color(style::faint()).child(format!("{} LINES", frame.history)))
        });

        let header = div()
            .h(px(HEADER_H))
            .flex_none()
            .px(px(PAD + 2.0))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(style::edge())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .min_w_0()
                    .child(
                        div().w(px(10.0)).flex().justify_center().child(
                            div()
                                .size(px(if bell { 10.0 } else { 6.0 }))
                                .rounded_full()
                                .bg(if bell { style::red() } else if focused { style::accent() } else { style::faint() }), // red: NEEDS-YOU (the bell)
                        ),
                    )
                    .child(os_ui::icons::icon(os_ui::icons::Icon::Terminal, 14.0, if bell { style::red() } else { style::muted() }))
                    .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(title)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(14.0))
                    .children(scroll_ind)
                    .when(fs != DEFAULT_FONT_SIZE, |d| d.child(mono().text_color(style::faint()).child(format!("{}PX", fs as u32))))
                    .child(mono().text_color(style::muted()).child(format!("{cols}×{nrows}")))
                    .child(chrome::window_controls()),
            );

        let x = move |col: usize| px(col as f32 * cw);
        let grid = div()
            .flex_1()
            .min_h_0()
            .p(px(PAD))
            .overflow_hidden()
            .font_family(style::mono())
            .text_size(px(fs))
            .line_height(px(ch))
            .text_color(hsla(term_fg()))
            .cursor(if self.hover_url.is_some() {
                CursorStyle::PointingHand
            } else if mouse_mode {
                CursorStyle::Arrow
            } else {
                CursorStyle::IBeam
            })
            .children(frame.rows.into_iter().map(move |row| {
                let rects = row.rects.into_iter().map(move |(col, w, color)| {
                    div().absolute().top_0().left(x(col)).w(px(w as f32 * cw)).h(px(ch)).bg(hsla(color))
                });
                let texts = row.segments.into_iter().map(move |seg| {
                    div().absolute().top_0().left(x(seg.col)).h(px(ch)).whitespace_nowrap().child(StyledText::new(seg.text).with_runs(seg.runs))
                });
                let cursor = row.cursor.map(|(col, w, mark)| {
                    let base = div().absolute().left(x(col));
                    match mark {
                        CursorMark::Beam => base.top_0().w(px(2.0)).h(px(ch)).bg(style::accent()),
                        CursorMark::Underline => base.top(px(ch - 2.0)).w(px(w as f32 * cw)).h(px(2.0)).bg(style::accent()),
                        CursorMark::Hollow(c) => base.top_0().w(px(w as f32 * cw)).h(px(ch)).border_1().border_color(hsla(c)),
                    }
                });
                div().relative().h(px(ch)).w_full().children(rects).children(texts).children(cursor)
            }));

        div()
            .id("os-term")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome::window_fill())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _w, cx| this.on_key(ev, cx)))
            .on_modifiers_changed(cx.listener(|this, ev: &ModifiersChangedEvent, _w, cx| this.on_modifiers(ev, cx)))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _w, cx| this.on_scroll(ev, cx)))
            .on_any_mouse_down(cx.listener(|this, ev: &MouseDownEvent, w, cx| this.on_mouse_down(ev, w, cx)))
            .capture_any_mouse_up(cx.listener(|this, ev: &MouseUpEvent, _w, cx| this.on_mouse_up(ev, cx)))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| this.on_mouse_move(ev, cx)))
            .child(header)
            .child(grid)
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args = parse_args();
    gpui_platform::application().run(move |cx: &mut App| {
        // A theme change in Settings redraws every window at once (look.rs).
        os_ui::look::watch(cx);
        let bounds = Bounds::centered(None, size(px(1000.0), px(640.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some(args.title.clone().unwrap_or_else(|| "Terminal".into()).into()), ..Default::default() }),
            app_id: Some(args.class.clone()),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| TermView::new(&args, cx));
            window.focus(&view.read(cx).focus.clone(), cx);
            view
        })
        .expect("could not open the terminal window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::vte::ansi::Processor;

    /// WCAG 2 contrast ratio of two 0xRRGGBB colours.
    fn ratio(a: u32, b: u32) -> f64 {
        let lum = |c: u32| {
            let lin = |s: u32| {
                let v = ((c >> s) & 0xff) as f64 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * lin(16) + 0.7152 * lin(8) + 0.0722 * lin(0)
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn palettes_are_legible() {
        let check = |what: &str, fg: u32, bg: u32, min: f64| {
            let r = ratio(fg, bg);
            assert!(r >= min, "{what}: {fg:06x} on {bg:06x} is {r:.2}:1, needs {min}");
        };
        for (name, pal, bg) in [
            ("paper", &PALETTE_PAPER, style::PAPER.panel),
            ("graphite", &PALETTE_DARK, style::GRAPHITE.panel),
            ("signal", &PALETTE_DARK, style::SIGNAL.panel),
        ] {
            // The colours programs write text in: body text strength on the window.
            for i in (1..=6).chain(9..=14) {
                check(&format!("{name} colour {i}"), pal[i], bg, 4.5);
            }
            // Bright black (comments, shell suggestions) and the greys still read.
            check(&format!("{name} bright black"), pal[8], bg, 3.0);
            // Bars: bright white and white on black, black on white.
            check(&format!("{name} bright white on black"), pal[15], pal[0], 4.5);
            check(&format!("{name} white on black"), pal[7], pal[0], 3.0);
            assert!(pal[0] != pal[15], "{name}: black and bright white are one colour");
        }
        // On paper the ink is black, and white and bright white still read as text on the paper.
        check("paper black", PALETTE_PAPER[0], style::PAPER.panel, 4.5);
        check("paper white", PALETTE_PAPER[7], style::PAPER.panel, 3.0);
        check("paper bright white", PALETTE_PAPER[15], style::PAPER.panel, 3.0);
        // In the dark themes white is the text colour.
        check("graphite white", PALETTE_DARK[7], style::GRAPHITE.panel, 4.5);
        check("graphite bright white", PALETTE_DARK[15], style::GRAPHITE.panel, 4.5);
    }

    fn term_with(cols: usize, rows: usize, bytes: &[u8]) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize::new(cols, rows), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, bytes);
        term
    }

    #[test]
    fn sgr_mouse() {
        let m = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(mouse_bytes(m, 0, true, (4, 9), false, false, false).unwrap(), b"\x1b[<0;10;5M");
        assert_eq!(mouse_bytes(m, 0, false, (4, 9), false, false, false).unwrap(), b"\x1b[<0;10;5m");
        assert_eq!(mouse_bytes(m, 64, true, (0, 0), false, false, true).unwrap(), b"\x1b[<80;1;1M");
        assert_eq!(mouse_bytes(m, 32 + 2, true, (1, 1), false, true, false).unwrap(), b"\x1b[<42;2;2M");
    }

    #[test]
    fn legacy_mouse() {
        let m = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(mouse_bytes(m, 0, true, (0, 0), false, false, false).unwrap(), b"\x1b[M !!");
        // Release is button 3.
        assert_eq!(mouse_bytes(m, 2, false, (0, 0), false, false, false).unwrap(), b"\x1b[M#!!");
        // Columns past 223 cannot be encoded.
        assert!(mouse_bytes(m, 0, true, (0, 300), false, false, false).is_none());
        let u = m | TermMode::UTF8_MOUSE;
        assert_eq!(mouse_bytes(u, 0, true, (0, 300), false, false, false).unwrap(), "\x1b[M \u{14d}!".as_bytes());
    }

    #[test]
    fn urls() {
        let term = term_with(80, 4, b"see https://example.com/a?b=1 and (http://foo.bar/x).\r\n");
        let hit = url_at(&term, GridPoint::new(Line(0), Column(10))).expect("url under col 10");
        assert_eq!(hit.url, "https://example.com/a?b=1");
        assert_eq!((hit.start, hit.end), (4, 28));
        let hit = url_at(&term, GridPoint::new(Line(0), Column(40))).expect("second url");
        assert_eq!(hit.url, "http://foo.bar/x");
        assert!(url_at(&term, GridPoint::new(Line(0), Column(1))).is_none());
        assert!(url_at(&term, GridPoint::new(Line(1), Column(1))).is_none());
    }

    #[test]
    fn selection_kinds() {
        let mut term = term_with(40, 4, b"hello brave world\r\nsecond line\r\n");
        term.selection = Some(Selection::new(SelectionType::Semantic, GridPoint::new(Line(0), Column(8)), Side::Left));
        assert_eq!(term.selection_to_string().as_deref(), Some("brave"));
        term.selection = Some(Selection::new(SelectionType::Lines, GridPoint::new(Line(1), Column(2)), Side::Left));
        assert_eq!(term.selection_to_string().as_deref(), Some("second line\n"));
        let mut sel = Selection::new(SelectionType::Simple, GridPoint::new(Line(0), Column(0)), Side::Left);
        sel.update(GridPoint::new(Line(0), Column(4)), Side::Right);
        term.selection = Some(sel);
        assert_eq!(term.selection_to_string().as_deref(), Some("hello"));
    }

    #[test]
    fn wide_chars_keep_columns() {
        // Each CJK char takes two columns; the bar after them must sit at column 1 + 2*3 = 7.
        let term = term_with(20, 2, "|漢字か|x".as_bytes());
        let row = &term.grid()[Line(0)];
        assert!(row[Column(1)].flags.contains(Flags::WIDE_CHAR));
        assert!(row[Column(2)].flags.contains(Flags::WIDE_CHAR_SPACER));
        assert_eq!(row[Column(7)].c, '|');
        assert_eq!(row[Column(8)].c, 'x');
    }
}
