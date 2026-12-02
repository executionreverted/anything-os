//! Transcript reader: grows out of the selected row (or a live card) and morphs into a right-hand module.
//! Motion is a critically damped spring (~280 ms settle) on the geometry; content opacity has its own
//! spring that restarts on reselect, so new content morphs in place. Frames only while a spring moves.
use crate::i18n::t;
use crate::model::*;
use crate::{actions, claude, codex, hhmm, keycap, label, opencode, Hub, BAR_H, GAP, INNER, LIVE_EMPTY_H, LIVE_H, PAD, ROW_H};
use gpui::{div, prelude::*, px, AnyElement, ClipboardItem, Context, Div, MouseButton, ScrollHandle, SharedString, Window};
use os_ui::style;
use std::collections::HashSet;
use std::time::Instant;

/// Natural frequency for a critically damped spring that settles (2%) in ~280 ms: 5.8 / 0.28.
const OMEGA: f32 = 20.7;

#[derive(Clone, Copy)]
pub struct Spring {
    pub x: f32,
    v: f32,
    pub target: f32,
}

impl Spring {
    fn new(x: f32) -> Self {
        Self { x, v: 0.0, target: x }
    }

    /// Exact critically damped step; returns true while still moving.
    fn step(&mut self, dt: f32) -> bool {
        let d = self.x - self.target;
        if d.abs() < 0.0015 && self.v.abs() < 0.01 {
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

    fn snap(&mut self, x: f32) {
        self.x = x;
        self.v = 0.0;
        self.target = x;
    }

    /// Restart from `x` toward the current target (content morph).
    fn kick(&mut self, x: f32) {
        self.x = x;
        self.v = 0.0;
    }
}

pub struct Reader {
    pub open: bool,
    /// Geometry progress: 0 = the origin rect, 1 = the docked panel.
    p: Spring,
    /// Header content opacity.
    c: Spring,
    /// Transcript opacity (restarts when a transcript arrives).
    tx: Spring,
    origin: (f32, f32, f32, f32),
    last: Option<Instant>,
    pub session: Option<Session>,
    pub transcript: Option<Transcript>,
    gen: u64,
    expanded: HashSet<usize>,
    scroll: ScrollHandle,
    /// (resumable here, folder exists): checked once per session, not per frame.
    can: (bool, bool),
}

impl Reader {
    pub fn new() -> Self {
        Self {
            open: false,
            p: Spring::new(0.0),
            c: Spring::new(0.0),
            tx: Spring::new(0.0),
            origin: (0.0, 0.0, 0.0, 0.0),
            last: None,
            session: None,
            transcript: None,
            gen: 0,
            expanded: HashSet::new(),
            scroll: ScrollHandle::new(),
            can: (false, false),
        }
    }

    pub fn key(&self) -> Option<(Harness, String)> {
        self.session.as_ref().map(Session::key)
    }
}

/// Docked reader width for a window width.
pub fn reader_w(vw: f32) -> f32 {
    (vw * 0.56).clamp(380.0, 780.0).min((vw - PAD * 2.0 - 300.0).max(320.0))
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[derive(Clone, Copy)]
enum Key {
    Resume,
    CopyId,
    OpenFolder,
    Ask,
}

/// Text with paragraphs and ``` fences: fenced lines render mono.
fn paragraphs(text: &str, size: f32, color: gpui::Rgba) -> Div {
    let mut col = div().flex().flex_col().gap(px(3.0)).min_w_0();
    let mut code = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            code = !code;
            continue;
        }
        if line.trim().is_empty() {
            col = col.child(div().h(px(5.0)));
        } else if code {
            col = col.child(
                div()
                    .font_family(style::mono())
                    .text_size(px(size - 2.0))
                    .line_height(px(size + 3.0))
                    .text_color(style::muted())
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(line.replace('\t', "    ")),
            );
        } else {
            col = col.child(div().font_family(style::sans()).text_size(px(size)).line_height(px(size + 6.0)).text_color(color).child(line.to_string()));
        }
    }
    col
}

impl Hub {
    /// On-screen rect of a session row, in body coordinates (clamped into the list area).
    fn row_rect(&self, key: &(Harness, String), vw: f32, body_h: f32) -> (f32, f32, f32, f32) {
        let live_h = if self.snap.live.is_empty() { LIVE_EMPTY_H } else { LIVE_H };
        let scroll_y = f32::from(self.scroll.0.borrow().base_handle.offset().y);
        let r = self.row_of(key).unwrap_or(0) as f32;
        let top = PAD + live_h + GAP + 1.0 + BAR_H;
        let y = (top + r * ROW_H + scroll_y).clamp(top, (body_h - PAD - ROW_H).max(top));
        (PAD + 1.0 + INNER, y, vw - PAD * 2.0 - 2.0 - INNER * 2.0, ROW_H)
    }

    /// Opens the reader on the selected session (or re-targets it), growing out of `origin` or the row.
    pub fn show_reader(&mut self, origin: Option<(f32, f32, f32, f32)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.selected().cloned() else { return };
        let fresh = !self.reader.open && self.reader.p.x < 0.02;
        if fresh {
            let vp = window.viewport_size();
            let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
            self.reader.origin = origin.unwrap_or_else(|| self.row_rect(&s.key(), vw, vh - crate::HEADER_H));
            self.reader.c.snap(0.0);
            self.reader.tx.snap(0.0);
        }
        self.reader.open = true;
        self.reader.p.target = 1.0;
        self.reader.c.target = 1.0;
        self.reader.tx.target = 1.0;
        self.reader.last = None;
        if self.reader.key() != Some(s.key()) {
            if !fresh {
                // Content morphs in place: fade the new header in from zero.
                self.reader.c.kick(0.0);
                self.reader.tx.kick(0.0);
            }
            self.reader.transcript = None;
            self.reader.expanded.clear();
            self.reader.can = (actions::resume_command(&s).is_some(), !s.cwd.is_empty() && std::path::Path::new(&s.cwd).is_dir());
            self.reader.session = Some(s);
            self.load_transcript(cx);
        }
    }

    /// Retracts the reader into the selected row (Esc / click on the list background).
    pub fn hide_reader(&mut self, window: &mut Window) {
        if !self.reader.open {
            return;
        }
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        if let Some(k) = self.reader.key().filter(|k| self.row_of(k).is_some()) {
            self.reader.origin = self.row_rect(&k, vw, vh - crate::HEADER_H);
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
        let first = self.reader.transcript.is_none();
        self.bg(
            cx,
            move || match s.harness {
                Harness::Claude => claude::transcript(&s.source),
                Harness::Codex => codex::transcript(&s.source),
                Harness::OpenCode | Harness::Os => opencode::transcript(&s.source, &s.id),
            },
            move |this, tr| {
                if this.reader.gen != gen {
                    return;
                }
                // Follow the tail when the reader was at (or near) the bottom, or on first load.
                let off = this.reader.scroll.offset().y;
                let max = this.reader.scroll.max_offset().y;
                let at_bottom = f32::from(max) + f32::from(off) < 40.0;
                if first {
                    this.reader.tx.kick(0.0);
                    this.reader.last = None;
                }
                this.reader.transcript = Some(tr);
                if first || at_bottom {
                    this.reader.scroll.scroll_to_bottom();
                }
            },
        );
    }

    /// Snapshot arrived: refresh the open session's metadata and live-tail its transcript when it changed.
    pub fn reader_sync(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.reader.key() else { return };
        let Some(s) = self.session(&key).cloned() else { return };
        let changed = self.reader.session.as_ref().map_or(true, |old| old.updated_ms != s.updated_ms || old.messages != s.messages);
        self.reader.session = Some(s);
        if changed && self.reader.open && self.reader.transcript.is_some() {
            self.load_transcript(cx);
        }
    }

    /// Advances the springs. Returns the geometry progress.
    pub fn reader_frame(&mut self, window: &mut Window) -> f32 {
        let now = Instant::now();
        let r = &mut self.reader;
        let dt = r.last.map(|l| (now - l).as_secs_f32().clamp(0.0, 0.05)).unwrap_or(1.0 / 60.0);
        let a = r.p.step(dt);
        let b = r.c.step(dt);
        let c = r.tx.step(dt);
        if a || b || c {
            r.last = Some(now);
            window.request_animation_frame();
        } else {
            r.last = None;
            if !r.open {
                r.session = None;
                r.transcript = None;
            }
        }
        r.p.x.clamp(0.0, 1.0)
    }

    fn run_key(&mut self, k: Key, cx: &mut Context<Self>) {
        let Some(s) = self.reader.session.clone() else { return };
        match k {
            Key::Resume => {
                if actions::resume_command(&s).is_none() {
                    self.set_status(t("cant_resume"), true);
                    return;
                }
                self.bg(cx, move || actions::resume(&s).map_err(|e| e.to_string()), |this, r| match r {
                    Ok(()) => this.set_status(format!("{} · {}", t("opening"), t("resume")), false),
                    Err(e) => this.set_status(format!("{} · {e}", t("error")), true),
                });
            }
            Key::CopyId => {
                cx.write_to_clipboard(ClipboardItem::new_string(s.id.clone()));
                self.set_status(t("copied"), false);
            }
            Key::OpenFolder => {
                let dir = s.cwd.clone();
                self.bg(cx, move || actions::open_folder(&dir).map_err(|e| e.to_string()), |this, r| match r {
                    Ok(()) => this.set_status(format!("{} · {}", t("opening"), t("open_folder")), false),
                    Err(e) => this.set_status(format!("{} · {e}", t("error")), true),
                });
            }
            Key::Ask => {
                self.bg(cx, move || actions::ask_os_agent(&s).map_err(|e| e.to_string()), |this, r| match r {
                    Ok(()) => this.set_status(t("sent"), false),
                    Err(e) => this.set_status(format!("{} · {e}", t("error")), true),
                });
            }
        }
    }

    /// Alt+1..4 from the keyboard.
    pub fn reader_key(&mut self, i: usize, cx: &mut Context<Self>) {
        if !self.reader.open {
            return;
        }
        let k = [Key::Resume, Key::CopyId, Key::OpenFolder, Key::Ask][i.min(3)];
        self.run_key(k, cx);
    }

    fn item_el(&self, ix: usize, item: &Item, harness: Harness, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let stamp = |who: String, ts: Option<i64>| match ts {
            Some(ts) => format!("{who} · {}", hhmm(ts)),
            None => who,
        };
        match item {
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
                        .child(paragraphs(text, 13.0, style::text())),
                )
                .into_any_element(),
            Item::Assistant { text, ts } => div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(label(stamp(harness.cap().to_string(), *ts), style::faint()))
                .child(paragraphs(text, 13.0, gpui::rgba(0xdcdcdcff)))
                .into_any_element(),
            Item::Tool { name, arg, detail, error, .. } => {
                let open = self.reader.expanded.contains(&ix);
                let chip = div()
                    .id(SharedString::from(format!("tool-{ix}")))
                    .max_w(px(width))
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
                    .child(label("⌁", if *error { style::red() } else { style::faint() }).flex_none())
                    .child(label(name.to_uppercase(), if *error { style::red() } else { style::muted() }).flex_none().font_weight(gpui::FontWeight::BOLD))
                    .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(10.5)).text_color(style::muted()).child(arg.clone()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            if !this.reader.expanded.remove(&ix) {
                                this.reader.expanded.insert(ix);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    );
                let mut col = div().flex().flex_col().gap(px(4.0)).child(div().flex().child(chip));
                if open && !detail.trim().is_empty() {
                    col = col.child(
                        div()
                            .ml(px(10.0))
                            .pl(px(10.0))
                            .py(px(4.0))
                            .border_l_1()
                            .border_color(if *error { style::red() } else { style::edge_lit() })
                            .flex()
                            .flex_col()
                            .font_family(style::mono())
                            .text_size(px(10.5))
                            .line_height(px(14.0))
                            .text_color(style::muted())
                            .children(detail.lines().map(|l| div().whitespace_nowrap().overflow_hidden().child(if l.is_empty() { " ".to_string() } else { l.to_string() }))),
                    );
                }
                col.into_any_element()
            }
            Item::Note { text, error } => {
                let shown = match text.as_str() {
                    "compacted" => t("compacted").to_string(),
                    "api error" => t("api error").to_string(),
                    "error" => t("error").to_string(),
                    other => other.to_uppercase(),
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_1().h(px(1.0)).bg(style::edge()))
                    .child(label(shown, if *error { style::red() } else { style::faint() }))
                    .child(div().flex_1().h(px(1.0)).bg(style::edge()))
                    .into_any_element()
            }
        }
    }

    pub fn render_reader(&self, vw: f32, body_h: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.reader.p.x.clamp(0.0, 1.0);
        let s = self.reader.session.as_ref()?;
        if p < 0.003 && !self.reader.open {
            return None;
        }
        let rw = reader_w(vw);
        let (ox, oy, ow, oh) = self.reader.origin;
        let (fx, fy, fw, fh) = (vw - PAD - rw, PAD, rw, body_h - PAD * 2.0);
        let (x, y, w, h) = (lerp(ox, fx, p), lerp(oy, fy, p), lerp(ow, fw, p), lerp(oh, fh, p));
        let radius = lerp(8.0, style::RADIUS, p);
        // Content appears late in the open and leaves early in the close.
        let reveal = ((p - 0.45) / 0.55).clamp(0.0, 1.0);
        let opacity = (self.reader.c.x * reveal).clamp(0.0, 1.0);
        let t_opacity = (self.reader.tx.x * reveal).clamp(0.0, 1.0);
        let inner_w = rw - 2.0 - 32.0;

        // Meta: PROJECT · BRANCH · MODEL · N MSG · DATE
        let model = self.reader.transcript.as_ref().and_then(|t| t.model.clone()).or_else(|| s.model.clone());
        let mut meta: Vec<String> = vec![s.project().to_uppercase()];
        if let Some(b) = &s.branch {
            meta.push(b.to_uppercase());
        }
        if let Some(m) = model {
            meta.push(m.to_uppercase());
        }
        meta.push(format!("{}{} {}", if s.approx { "~" } else { "" }, s.messages, t("msgs")));
        let (_, mo, d, ..) = local(s.updated_ms);
        meta.push(format!("{d:02} {} {}", crate::i18n::month(mo), hhmm(s.updated_ms)));

        let (resumable, has_dir) = self.reader.can;
        let keys = [(Key::Resume, "resume", resumable), (Key::CopyId, "copy_id", true), (Key::OpenFolder, "open_folder", has_dir), (Key::Ask, "ask", true)];
        let key_els = keys.into_iter().enumerate().map(|(i, (k, text, enabled))| {
            div()
                .id(SharedString::from(format!("rkey-{i}")))
                .h(px(30.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .rounded(px(9.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .when(enabled, |d| {
                    d.cursor_pointer().hover(|s| s.bg(style::key_hover()).border_color(style::edge_lit())).active(|s| s.bg(style::faint())).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.run_key(k, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                })
                .child(label(format!("{:02}", i + 1), style::faint()))
                .child(div().font_family(style::mono()).text_size(px(10.5)).text_color(if enabled { style::text() } else { style::faint() }).child(t(text)))
        });
        let key_els: Vec<_> = key_els.collect();

        let body: AnyElement = match &self.reader.transcript {
            None => div().flex_1().flex().items_center().justify_center().child(label(t("reading"), style::faint())).into_any_element(),
            Some(tr) if tr.items.is_empty() => {
                div().flex_1().flex().items_center().justify_center().child(label(t("empty_transcript"), style::faint())).into_any_element()
            }
            Some(tr) => {
                let mut items: Vec<AnyElement> = Vec::with_capacity(tr.items.len() + 1);
                if tr.head_cut {
                    items.push(div().flex().justify_center().child(label(t("head_cut"), style::faint())).into_any_element());
                }
                for (ix, it) in tr.items.iter().enumerate() {
                    items.push(self.item_el(ix, it, s.harness, inner_w, cx));
                }
                div()
                    .id("transcript")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.reader.scroll)
                    .opacity(t_opacity)
                    .child(div().flex().flex_col().gap(px(14.0)).pt(px(4.0)).pb(px(16.0)).children(items))
                    .into_any_element()
            }
        };

        let title = crate::title_of(s);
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
                    .flex()
                    .items_center()
                    .justify_between()
                    .opacity(opacity)
                    .child(div().flex().items_center().gap(px(10.0)).child(keycap(s.harness, true)).child(label(t("reader"), style::faint())))
                    .child(label(t("esc"), style::faint())),
            )
            .child(
                div()
                    .opacity(opacity)
                    .font_family(style::sans())
                    .text_size(px(style::size::LEAD))
                    .line_height(px(22.0))
                    .max_h(px(44.0))
                    .overflow_hidden()
                    .text_color(style::text())
                    .child(title),
            )
            .child(label(meta.join(" · "), style::muted()).opacity(opacity))
            .child(label(s.id.clone(), style::faint()).opacity(opacity))
            .child(div().flex().flex_wrap().gap(px(6.0)).opacity(opacity).children(key_els))
            .child(div().h(px(1.0)).bg(style::edge()))
            .child(body);

        Some(
            div()
                .id("reader")
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .rounded(px(radius))
                .bg(style::tile())
                .border_1()
                .border_color(if p < 0.98 { style::edge_lit() } else { style::edge() })
                .overflow_hidden()
                // Clicks inside the reader must not reach the list behind it.
                .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
                .child(div().absolute().top_0().left(px(radius)).right(px(radius)).h(px(1.0)).bg(style::bevel()))
                .child(content)
                .into_any_element(),
        )
    }
}
