//! Drawing the editor on the os-ui kit: the title strip, the tool rail, the viewer (the picture with
//! the crop, the fades and the texts, which are selected, dragged and edited in place there) and its
//! transport, the inspector (clip, frame, fades, text, sound), the status bar, the export sheet, the key
//! map, the ask bar and the empty state. The timeline panel is timeline.rs.
use super::*;
use crate::model::{Align, Ink, Overlay, Weight};
use crate::timeline::{panel_h, trim_num};
use crate::tools::{bytes_text, estimate_bytes};
use gpui::{canvas, div, img, ExternalPaths, ObjectFit, Rgba, SharedString, StyledImage};
use os_ui::icons::{icon, Icon};
use os_ui::kit::{self, m, Key, Seg};
use os_ui::{chrome, dotmatrix, style};

/// os-files' body padding: around the panes and between them.
pub const PAD: f32 = m::BODY_PAD;
pub const INSPECTOR_W: f32 = 300.0;
/// The tool rail: a column of loose keys, flat on the window like os-files' sidebar.
pub const RAIL_W: f32 = m::KEY;
pub const TRANSPORT_H: f32 = 56.0;
/// The picture's margin inside the viewer.
const STAGE_INSET: f32 = 16.0;
const SHEET_W: f32 = 560.0;
const KEYMAP_W: f32 = 640.0;
/// Meter ranges: speed 0.5..2 in 0.05, fades 0..FADE_MAX in 0.25, the title 0.5..10 s in 0.5.
const SPEED_STEPS: usize = 31;
const FADE_STEP: f64 = 0.25;
/// A text's size meter: shares of the short side in 0.005 steps; its fades in 0.1 s.
const TEXT_SIZE_STEP: f64 = 0.005;
const TEXT_FADE_STEP: f64 = 0.1;
/// A text's line on the viewer, as a share of its font size.
pub const TEXT_LINE: f32 = 1.2;

/// A text's weight as gpui draws it.
pub fn font_weight(w: Weight) -> gpui::FontWeight {
    match w {
        Weight::Regular => gpui::FontWeight::NORMAL,
        Weight::Medium => gpui::FontWeight::MEDIUM,
        Weight::Bold => gpui::FontWeight::BOLD,
    }
}

/// A text's ink as gpui draws it.
fn ink_rgb(i: Ink) -> Rgba {
    gpui::rgb(i.rgb())
}

pub fn label(text: impl Into<SharedString>, color: Rgba) -> gpui::Div {
    kit::label(text, color)
}

/// "0:06.00"-style duration for lines of text.
pub fn clock_text(t: f64) -> String {
    let t = if t > 0.0 { t } else { 0.0 };
    let m = (t / 60.0).floor() as u64;
    format!("{m}:{:05.2}", t - m as f64 * 60.0)
}

/// "2.60 s" (seconds with hundredths; minutes once it is a minute or more).
pub fn secs_text(t: f64) -> String {
    if t >= 60.0 {
        clock_text(t)
    } else {
        format!("{:.2} s", t.max(0.0))
    }
}

/// The timecode readout, "MM:SS.FF" (FF: the frame within the second).
pub fn timecode(t: f64, fps: f64) -> String {
    let t = t.max(0.0);
    let whole = t.floor();
    let frame = ((t - whole) * fps).floor() as u64;
    let m = (whole / 60.0).floor() as u64;
    format!("{m:02}:{:02}.{frame:02}", whole as u64 % 60)
}

/// The meter step for a value on a `step` grid from `lo`, and back.
pub fn to_step(v: f64, lo: f64, step: f64) -> usize {
    ((v - lo) / step).round().max(0.0) as usize
}
pub fn from_step(k: usize, lo: f64, step: f64) -> f64 {
    lo + k as f64 * step
}

/// "Mar 4"-free day text for a recent file: how long ago, in the largest whole unit.
pub fn ago_text(now: u64, then: u64) -> String {
    let d = now.saturating_sub(then);
    match d {
        0..=59 => "now".into(),
        60..=3599 => format!("{} min", d / 60),
        3600..=86_399 => format!("{} h", d / 3600),
        _ => format!("{} d", d / 86_400),
    }
}

impl Cut {
    /// The viewer's size this frame (laid out by hand, so the crop mask can match the picture).
    fn stage_size(&self, window: &Window) -> (f32, f32) {
        let vp = window.viewport_size();
        Self::stage_for(f32::from(vp.width), f32::from(vp.height), self.lanes().rows)
    }

    /// The viewer in a `vw`×`vh` window: the body's padding, the rail, the inspector and the gaps
    /// between them across; the strip, the timeline pane (with `rows` title rows), the transport and
    /// the paddings down.
    pub fn stage_for(vw: f32, vh: f32, rows: usize) -> (f32, f32) {
        let w = vw - PAD * 4.0 - RAIL_W - INSPECTOR_W;
        let h = vh - m::HEADER_H - m::STATUS_H - panel_h(rows) - TRANSPORT_H - PAD * 3.0;
        (w.max(80.0), h.max(60.0))
    }

    fn render_header(&self, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let has = !self.tl().clips.is_empty();
        let first = self.tl().clips.first().and_then(|c| self.sources.get(c.source));
        let more = self.sources.len().saturating_sub(1);
        let name = first.map(|s| if more > 0 { format!("{} +{more}", s.probe.name()) } else { s.probe.name() });
        let (dims, fps, _) = self.export_shape();
        let info = has.then(|| format!("{}×{} · {} fps · {}", dims.0, dims.1, trim_num((fps * 100.0).round() / 100.0), clock_text(self.tl().duration())));
        kit::title_strip(focused)
            .child(match name {
                Some(n) => kit::doc_name(Icon::Film, n),
                None => kit::app_name(t("title")),
            })
            .children(info.map(kit::quiet))
            .child(kit::spacer())
            .child(
                kit::cluster()
                    .child(Key::new("c-undo", Icon::Undo, t("undo")).keys("CTRL Z").enabled(self.doc.can_undo()).el().on_click(cx.listener(|this, _e, w, cx| this.undo(w, cx))))
                    .child(Key::new("c-redo", Icon::Redo, t("redo")).keys("CTRL SHIFT Z").enabled(self.doc.can_redo()).el().on_click(cx.listener(|this, _e, w, cx| this.redo(w, cx)))),
            )
            .child(kit::divider())
            .child(
                kit::cluster()
                    .child(Key::new("c-add", Icon::Plus, t("add")).keys("CTRL O").el().on_click(cx.listener(|this, _e, w, cx| this.prompt_open(w, cx))))
                    .child(Key::new("c-ask", Icon::Sparkles, t("ask")).keys("A").agent().enabled(has).el().on_click(cx.listener(|this, _e, w, cx| this.begin_ask(w, cx))))
                    .child(Key::new("c-keys", Icon::Keyboard, t("keys")).keys("?").on(self.keymap).el().on_click(cx.listener(|this, _e, _w, cx| this.toggle_keymap(cx)))),
            )
            .child(div().w(px(m::CLUSTER_GAP - m::KEY_GAP)))
            .child(if has {
                kit::text_key("c-export", Some(Icon::Download), t("export"), true).tooltip(os_ui::icons::tip_keys(t("export"), "E")).on_click(cx.listener(|this, _e, _w, cx| this.toggle_sheet(cx)))
            } else {
                kit::text_key("c-export", Some(Icon::Download), t("export"), false).text_color(style::faint()).cursor_default()
            })
            .child(kit::window_keys())
    }

    /// The tool rail: the seven tools in one well, standing up.
    fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has = !self.tl().clips.is_empty();
        let tool_icon = |tool: Tool| match tool {
            Tool::Select => Icon::Pointer,
            Tool::Blade => Icon::Cut,
            Tool::Trim => Icon::Trim,
            Tool::Crop => Icon::Crop,
            Tool::Title => Icon::Text,
            Tool::Speed => Icon::Gauge,
            Tool::Fade => Icon::Blend,
        };
        div().w(px(RAIL_W)).flex_none().flex().flex_col().gap(px(m::KEY_GAP)).children(Tool::ALL.into_iter().map(|tool| {
            Key::new(SharedString::from(format!("tool-{}", tool.key())), tool_icon(tool), t(tool.words()))
                .keys(tool.key())
                .enabled(has)
                .on(has && self.tool == tool)
                .el()
                .on_click(cx.listener(move |this, _e, w, cx| if tool == Tool::Title { this.text_tool(w, cx) } else { this.set_tool(tool, cx) }))
        }))
    }

    fn render_stage(&self, (sw, sh): (f32, f32), window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tl = self.tl();
        let body: gpui::AnyElement = match &self.shown {
            None => kit::loading(t("reading"), window).into_any_element(),
            Some(s) => {
                // The picture, fitted and centred.
                let (aw, ah) = (sw - STAGE_INSET * 2.0, sh - STAGE_INSET * 2.0);
                let (dw, dh) = (s.dims.0.max(1) as f32, s.dims.1.max(1) as f32);
                let k = (aw / dw).min(ah / dh);
                let (w, h) = (dw * k, dh * k);
                let (x, y) = ((sw - w) / 2.0, (sh - h) / 2.0);
                let crop = [self.crop[0].get(), self.crop[1].get(), self.crop[2].get(), self.crop[3].get()];
                let (cx0, cy0, cw, ch) = (x + crop[0] * w, y + crop[1] * h, crop[2] * w, crop[3] * h);
                let cropped = crop != [0.0, 0.0, 1.0, 1.0];
                let framing = self.tool == Tool::Crop;
                let veil = style::scrim();
                let rect = |l: f32, tp: f32, rw: f32, rh: f32| div().absolute().left(px(l)).top(px(tp)).w(px(rw.max(0.0))).h(px(rh.max(0.0))).bg(veil);
                // Fades: black over the picture as the export will have it.
                let dur = tl.duration();
                let ph = self.playhead;
                let mut black = 0.0f32;
                if tl.fx.fade_in > 0.0 && ph < tl.fx.fade_in {
                    black = black.max(1.0 - (ph / tl.fx.fade_in) as f32);
                }
                if tl.fx.fade_out > 0.0 && ph > dur - tl.fx.fade_out {
                    black = black.max(((ph - (dur - tl.fx.fade_out)) / tl.fx.fade_out) as f32);
                }
                // The frame tool: the crop's corners in the action colour and its thirds.
                let corners = framing.then(|| {
                    let hot = style::accent();
                    let (l, tp, r, b) = (cx0, cy0, cx0 + cw, cy0 + ch);
                    let arm = 18.0;
                    let bar = |x: f32, y: f32, w: f32, h: f32| div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).bg(hot);
                    let thirds = kit::picture::guide();
                    let line = |x: f32, y: f32, w: f32, h: f32| div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).bg(thirds);
                    div()
                        .absolute()
                        .inset_0()
                        .child(line(l + cw / 3.0, tp, 1.0, ch))
                        .child(line(l + cw * 2.0 / 3.0, tp, 1.0, ch))
                        .child(line(l, tp + ch / 3.0, cw, 1.0))
                        .child(line(l, tp + ch * 2.0 / 3.0, cw, 1.0))
                        .child(bar(l - 2.0, tp - 2.0, arm, 3.0))
                        .child(bar(l - 2.0, tp - 2.0, 3.0, arm))
                        .child(bar(r - arm + 2.0, tp - 2.0, arm, 3.0))
                        .child(bar(r - 1.0, tp - 2.0, 3.0, arm))
                        .child(bar(l - 2.0, b - 1.0, arm, 3.0))
                        .child(bar(l - 2.0, b - arm + 2.0, 3.0, arm))
                        .child(bar(r - arm + 2.0, b - 1.0, arm, 3.0))
                        .child(bar(r - 1.0, b - arm + 2.0, 3.0, arm))
                });
                // The picture inside the crop, as the texts and the pointer see it; while a text is
                // dragged here, the whole window's pointer steers it.
                let pic = self.picture.clone();
                let dragging = matches!(self.drag, Some(Drag::ViewMove { .. } | Drag::ViewScale { .. }));
                let weak = cx.entity().downgrade();
                let picture = canvas(
                    move |b, _, _| pic.set(b),
                    move |_, (), window, _| {
                        if !dragging {
                            return;
                        }
                        let w1 = weak.clone();
                        window.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, _w, cx| {
                            if phase == gpui::DispatchPhase::Bubble {
                                let held = e.pressed_button == Some(gpui::MouseButton::Left);
                                let _ = w1.update(cx, |v, cx| if held { v.on_view_drag(e.position, cx) } else { v.end_view_drag(cx) });
                            }
                        });
                        let w2 = weak.clone();
                        window.on_mouse_event(move |_e: &gpui::MouseUpEvent, phase, _w, cx| {
                            if phase == gpui::DispatchPhase::Bubble {
                                let _ = w2.update(cx, |v, cx| v.end_view_drag(cx));
                            }
                        });
                    },
                )
                .absolute()
                .left(px(cx0))
                .top(px(cy0))
                .w(px(cw))
                .h(px(ch));
                div()
                    .size_full()
                    .relative()
                    .child(img(s.image.clone()).absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).object_fit(ObjectFit::Fill))
                    .child(picture)
                    // The texts, then the cut's fades over them (the export's order).
                    .child(self.render_texts((cx0, cy0, cw, ch)))
                    .when(black > 0.0, |d| d.child(div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).bg(kit::picture::fade()).opacity(black.min(1.0))))
                    .when(cropped, |d| {
                        d.child(rect(x, y, w, cy0 - y))
                            .child(rect(x, cy0 + ch, w, y + h - cy0 - ch))
                            .child(rect(x, cy0, cx0 - x, ch))
                            .child(rect(cx0 + cw, cy0, x + w - cx0 - cw, ch))
                    })
                    .children(corners)
                    .into_any_element()
            }
        };
        kit::sunken()
            .id("stage")
            .flex_none()
            .w(px(sw))
            .h(px(sh))
            .overflow_hidden()
            .when(self.tool == Tool::Title, |d| d.cursor(gpui::CursorStyle::IBeam))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.border_color(style::accent()))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, w, cx| this.on_stage_down(ev, w, cx)))
            .on_drop(cx.listener(|this, ext: &ExternalPaths, _w, cx| this.add_paths(ext.paths().to_vec(), cx)))
            .child(body)
    }

    /// The texts on the picture (`l`, `tp`, `cw`×`ch` inside the viewer): each where the export puts
    /// it (`Overlay::place` on the picture's size), at its fade; the selected one framed with its
    /// corner handles; the one being edited holds the field; the snap guides while one is dragged.
    fn render_texts(&self, (l, tp, cw, ch): (f32, f32, f32, f32)) -> gpui::Div {
        let ph = self.playhead;
        let playing = self.playing.is_some() || self.rewind.is_some();
        let boxes = self.text_boxes.clone();
        // Last frame's boxes size the field; this frame's are measured as they paint.
        let last: HashMap<u64, Bounds<Pixels>> = std::mem::take(&mut *boxes.borrow_mut());
        let hot = style::accent();
        let mut layer = div().absolute().left(px(l)).top(px(tp)).w(px(cw)).h(px(ch)).overflow_hidden();
        for o in &self.tl().fx.texts {
            let editing = self.editing == Some(o.id);
            let sel = !playing && self.text_sel == Some(o.id);
            if !(o.shows_at(ph) || editing) {
                continue;
            }
            // Its true fade while it plays; whole while it is worked on.
            let alpha = if sel || editing || (self.tool == Tool::Title && !playing) { 1.0 } else { o.alpha_at(ph) as f32 };
            layer = layer.child(self.text_el(o, (cw, ch), alpha, sel, editing, &last));
        }
        let (gx, gy) = self.guides;
        layer
            .children(gx.map(|g| div().absolute().left(px(g as f32 * cw - 0.5)).top_0().w(px(1.0)).h(px(ch)).bg(hot)))
            .children(gy.map(|g| div().absolute().top(px(g as f32 * ch - 0.5)).left_0().h(px(1.0)).w(px(cw)).bg(hot)))
    }

    fn text_el(&self, o: &Overlay, (cw, ch): (f32, f32), alpha: f32, sel: bool, editing: bool, last: &HashMap<u64, Bounds<Pixels>>) -> gpui::Div {
        let p = o.place(cw as f64, ch as f64);
        let (font, pad) = (p.font as f32, p.pad as f32);
        let lh = font * TEXT_LINE;
        let id = o.id;
        let boxes = self.text_boxes.clone();
        let measure = canvas(
            move |b, _, _| {
                boxes.borrow_mut().insert(id, b);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0();
        let plate = o.plate.then(|| {
            let (c, a) = o.ink.plate();
            div().absolute().top(px(-pad)).bottom(px(-pad)).left(px(-pad)).right(px(-pad)).bg(gpui::rgba((c << 8) | (a * 255.0).round() as u32))
        });
        // The field sits on the words, a little wider so the caret has room to grow them.
        let field_w = last.get(&id).map_or(0.0, |b| f32::from(b.size.width)).max(font) + font;
        let field = editing.then(|| div().absolute().top_0().left_0().h(px(lh)).w(px(field_w)).child(self.inline.clone()));
        // The frame: a thin line in the action colour, the scale handles at its corners.
        let gap = self.frame_gap(o);
        let frame = (sel || editing).then(|| {
            let knob = || div().absolute().size(px(7.0)).bg(style::accent());
            div()
                .absolute()
                .top(px(-gap))
                .bottom(px(-gap))
                .left(px(-gap))
                .right(px(-gap))
                .border_1()
                .border_color(style::accent())
                .when(!editing, |d| {
                    d.child(knob().left(px(-4.0)).top(px(-4.0)))
                        .child(knob().right(px(-4.0)).top(px(-4.0)))
                        .child(knob().left(px(-4.0)).bottom(px(-4.0)))
                        .child(knob().right(px(-4.0)).bottom(px(-4.0)))
                })
        });
        let words = div()
            .relative()
            .flex_none()
            .whitespace_nowrap()
            .font_family(style::sans())
            .font_weight(font_weight(o.weight))
            .text_size(px(font))
            .line_height(px(lh))
            .text_color(ink_rgb(o.ink))
            .children(plate)
            .child(div().when(editing, |d| d.invisible()).child(o.text.clone()))
            .child(measure)
            .children(field)
            .children(frame);
        // A row as wide as the picture twice over, so the words can sit left of, on or right of the
        // anchor without measuring them first.
        let span = cw * 2.0 + font * 4.0;
        let row = match o.align {
            Align::Left => div().left(px(p.x as f32)).justify_start(),
            Align::Center => div().left(px(p.x as f32 - span / 2.0)).justify_center(),
            Align::Right => div().left(px(p.x as f32 - span)).justify_end(),
        };
        row.absolute().top(px(p.y as f32 - lh / 2.0)).w(px(span)).h(px(lh)).flex().items_start().opacity(alpha).child(words)
    }

    /// Under the viewer: the timecode, the transport keys, the marks.
    fn render_transport(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has = !self.tl().clips.is_empty();
        let fps = self.current_source().map_or(30.0, |s| s.probe.fps());
        let code = timecode(self.playhead, fps);
        let playing = self.playing.is_some();
        let rewinding = self.rewind.is_some();
        let rate = self.playing.as_ref().map(|p| p.rate).or(self.rewind.as_ref().map(|r| -r.rate)).filter(|r| *r != 1.0);
        let marks = match self.marks {
            (Some(a), Some(b)) => Some(format!("{} – {} · {}", clock_text(a.min(b)), clock_text(a.max(b)), secs_text((b - a).abs()))),
            (Some(a), None) => Some(format!("{} –", clock_text(a))),
            (None, Some(b)) => Some(format!("– {}", clock_text(b))),
            _ => None,
        };
        let k = |id: &'static str, ic: Icon, words: &'static str, keys: &'static str| Key::new(id, ic, t(words)).keys(keys).enabled(has);
        div()
            .h(px(TRANSPORT_H))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(m::CLUSTER_GAP))
            .child(kit::lcd(&code, m::LCD_DOT, has))
            .child(div().flex().flex_col().gap(px(2.0)).child(label(clock_text(self.tl().duration()), style::faint()).font_features(style::tabular())).children(rate.map(|r| label(format!("{}×", trim_num(r)), style::accent_text()).font_features(style::tabular()))))
            .child(kit::spacer())
            .child(
                kit::cluster()
                    .child(k("c-first", Icon::SkipBack, "first", "HOME").el().on_click(cx.listener(|this, _e, _w, cx| {
                        this.stop(cx);
                        this.seek(0.0, false, cx);
                    })))
                    .child(k("c-prev", Icon::ChevronLeft, "prev_frame", "←").el().on_click(cx.listener(|this, _e, _w, cx| this.step_frames(-1.0, cx))))
                    .child(k("c-rev", Icon::Rewind, "reverse", "J").on(rewinding).el().on_click(cx.listener(|this, _e, _w, cx| this.shuttle(-1, cx))))
                    .child(k("c-play", if playing || rewinding { Icon::Pause } else { Icon::Play }, if playing { "pause" } else { "play" }, "SPACE").on(playing).el().on_click(cx.listener(|this, _e, _w, cx| this.toggle_play(cx))))
                    .child(k("c-fwd", Icon::FastForward, "forward", "L").on(playing && rate.is_some()).el().on_click(cx.listener(|this, _e, _w, cx| this.shuttle(1, cx))))
                    .child(k("c-next", Icon::ChevronRight, "next_frame", "→").el().on_click(cx.listener(|this, _e, _w, cx| this.step_frames(1.0, cx))))
                    .child(k("c-last", Icon::SkipForward, "last", "END").el().on_click(cx.listener(|this, _e, _w, cx| {
                        this.stop(cx);
                        let d = this.tl().duration();
                        this.seek(d, false, cx);
                    }))),
            )
            .child(kit::spacer())
            .children(marks.map(|s| label(s, style::muted()).font_features(style::tabular())))
            .child(
                kit::cluster()
                    .child(k("c-in", Icon::MarkIn, "mark_in", "I").on(self.marks.0.is_some()).el().on_click(cx.listener(|this, _e, _w, cx| this.mark(false, cx))))
                    .child(k("c-out", Icon::MarkOut, "mark_out", "O").on(self.marks.1.is_some()).el().on_click(cx.listener(|this, _e, _w, cx| this.mark(true, cx))))
                    .child(
                        Key::new("c-clear", Icon::Close, t("clear_marks"))
                            .keys("X")
                            .enabled(self.marks != (None, None))
                            .el()
                            .on_click(cx.listener(|this, _e, _w, cx| this.clear_marks(cx))),
                    ),
            )
    }

    fn render_inspector(&self, h: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let tl = self.tl();
        let has = !tl.clips.is_empty();
        let tool = self.tool;
        let target_i = self.target_clip();
        let target = target_i.and_then(|i| tl.clips.get(i));

        // The clip: which one, its speed, its length and source range.
        let clip_value = target_i.map(|i| kit::head_value(format!("{} / {}", i + 1, tl.clips.len())));
        let speed_step = target.map_or(10, |c| to_step(c.speed, model::SPEED_MIN, 0.05));
        let clip = kit::panel_section(Icon::Film, t("clip"), clip_value, matches!(tool, Tool::Select | Tool::Blade | Tool::Trim | Tool::Speed))
            .child(kit::row(
                t("speed"),
                kit::meter(
                    "c-speed",
                    speed_step,
                    SPEED_STEPS,
                    target.map(|c| format!("{}×", trim_num(c.speed))).unwrap_or_else(|| "–".into()),
                    target.is_some(),
                    cx.listener(|this, k: &usize, _w, cx| this.set_speed(from_step(*k, model::SPEED_MIN, 0.05), cx)),
                ),
            ))
            .children(target.map(|c| {
                let src = self.sources.get(c.source).map(|s| s.probe.name()).unwrap_or_default();
                div()
                    .flex()
                    .flex_col()
                    .child(kit::row(t("length"), label(secs_text(c.len()), style::text()).font_features(style::tabular())))
                    .child(kit::row(t("range"), label(format!("{} – {} · {src}", clock_text(c.src_in), clock_text(c.src_out)), style::muted()).truncate().font_features(style::tabular())))
            }))
            .when(target.is_none(), |d| d.child(label(t("no_clip"), style::faint())));

        // The frame: aspect and turn.
        let frame = kit::panel_section(Icon::Crop, t("frame"), None, tool == Tool::Crop)
            .child(kit::row(
                t("aspect"),
                kit::choice(
                    "c-aspect",
                    // The source shape is an icon (its words in the tooltip): the word did not fit its segment.
                    Aspect::ALL.iter().map(|a| if *a == Aspect::Source { Seg::Icon(Icon::Film, t("source").into()) } else { Seg::Text(a.key().into()) }).collect(),
                    Aspect::ALL.iter().position(|a| *a == tl.fx.aspect),
                    has,
                    cx.listener(|this, i: &usize, _w, cx| this.set_aspect(Aspect::ALL[*i], cx)),
                ),
            ))
            .child(kit::row(
                t("turn"),
                kit::choice(
                    "c-turn",
                    [0, 90, 180, 270].iter().map(|d| Seg::Text(format!("{d}°").into())).collect(),
                    Some((tl.fx.rotate / 90) as usize),
                    has,
                    cx.listener(|this, i: &usize, _w, cx| {
                        let want = (*i as u32) * 90;
                        this.edit(
                            |tl| {
                                tl.fx.rotate = want;
                                true
                            },
                            cx,
                        );
                    }),
                ),
            ));

        // Fades: two meters to FADE_MAX.
        let fade_steps = (model::FADE_MAX / FADE_STEP) as usize + 1;
        let fade_row = |which_in: bool, now: f64| {
            kit::row(
                t(if which_in { "fade_in" } else { "fade_out" }),
                kit::meter(
                    if which_in { "c-fade-in" } else { "c-fade-out" },
                    to_step(now, 0.0, FADE_STEP),
                    fade_steps,
                    if now > 0.0 { format!("{} s", trim_num(now)) } else { "0".into() },
                    has,
                    cx.listener(move |this, k: &usize, _w, cx| this.set_fade(which_in, from_step(*k, 0.0, FADE_STEP), cx)),
                ),
            )
        };
        let fades = kit::panel_section(Icon::Blend, t("fades"), None, tool == Tool::Fade).child(fade_row(true, tl.fx.fade_in)).child(fade_row(false, tl.fx.fade_out));

        let title = self.render_text_section(has, cx);

        // The sound: keep, mute or replace; the replacement's name.
        let s = &tl.fx.sound;
        let picked = match s {
            Sound::Keep => 0,
            Sound::Mute => 1,
            Sound::Replace(_) => 2,
        };
        let sound_name = match s {
            Sound::Replace(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()),
            _ => None,
        };
        let sound = kit::panel_section(Icon::Volume, t("sound"), None, false)
            .child(kit::choice(
                "c-sound",
                vec![Seg::Text(t("keep_short").into()), Seg::Text(t("mute_short").into()), Seg::Text(t("replace_short").into())],
                Some(picked),
                has,
                cx.listener(|this, i: &usize, w, cx| match i {
                    0 => this.set_sound(Sound::Keep, cx),
                    1 => this.set_sound(Sound::Mute, cx),
                    _ => this.prompt_sound(w, cx),
                }),
            ))
            .children(sound_name.map(|n| div().flex().items_center().gap(px(8.0)).child(icon(Icon::Music, 12.0, style::faint())).child(label(n, style::muted()).min_w_0().truncate())));

        // A selected text brings its section to the top, where it is seen without scrolling.
        let panel = kit::side_panel("inspector", INSPECTOR_W).h(px(h));
        if self.text_sel.is_some() {
            panel.child(title).child(clip).child(frame).child(fades).child(sound)
        } else {
            panel.child(clip).child(frame).child(fades).child(title).child(sound)
        }
    }

    /// The inspector's text section: which text of how many (with previous and next) and a key to
    /// add one; the selected text's words, size, colour, weight, alignment, plate, fades, place and
    /// time; with none selected, how to add or pick one.
    fn render_text_section(&self, has: bool, cx: &mut Context<Self>) -> gpui::Div {
        let texts = &self.tl().fx.texts;
        let n = texts.len();
        let order = self.text_order();
        let sel = self.text_sel.and_then(|id| texts.iter().find(|o| o.id == id)).cloned();
        let at = sel.as_ref().and_then(|o| order.iter().position(|x| x.id == o.id));
        let head = div()
            .flex()
            .items_center()
            .gap(px(m::KEY_GAP))
            .when(n > 0, |d| {
                d.child(kit::head_value(match at {
                    Some(i) => format!("{} / {n}", i + 1),
                    None => n.to_string(),
                }))
                .child(Key::new("c-text-prev", Icon::ChevronLeft, t("text_prev")).small().el().on_click(cx.listener(|this, _e, _w, cx| this.step_text(-1, cx))))
                .child(Key::new("c-text-next", Icon::ChevronRight, t("text_next")).small().el().on_click(cx.listener(|this, _e, _w, cx| this.step_text(1, cx))))
            })
            .child(Key::new("c-text-add", Icon::Plus, t("add_text")).keys("T").small().enabled(has).el().on_click(cx.listener(|this, _e, w, cx| this.add_text(w, cx))))
            .when(sel.is_some(), |d| {
                d.child(Key::new("c-text-x", Icon::Trash, t("remove_text")).keys("DEL").small().danger().el().on_click(cx.listener(|this, _e, _w, cx| {
                    if let Some(id) = this.text_sel {
                        this.delete_text(id, cx);
                    }
                })))
            });
        let section = kit::panel_section(Icon::Text, t("title_text"), Some(head.into_any_element()), self.tool == Tool::Title || sel.is_some());
        let Some(o) = sel else {
            return section.when(has, |d| {
                d.child(label(t(if n > 0 { "text_pick_hint" } else { "text_hint" }), style::faint())).child(
                    div().flex().child(kit::text_key("c-text-add-big", Some(Icon::Plus), t("add_text"), false).on_click(cx.listener(|this, _e, w, cx| this.add_text(w, cx)))),
                )
            });
        };
        let size_steps = ((model::TEXT_SIZE_MAX - model::TEXT_SIZE_MIN) / TEXT_SIZE_STEP).round() as usize + 1;
        let fade_steps = (model::TEXT_FADE_MAX / TEXT_FADE_STEP).round() as usize + 1;
        let pct = |v: f64| format!("{}%", trim_num((v * 1000.0).round() / 10.0));
        let fade_row = |which_in: bool, now: f64| {
            kit::row(
                t(if which_in { "t_fade_in" } else { "t_fade_out" }),
                kit::meter(
                    if which_in { "c-text-fade-in" } else { "c-text-fade-out" },
                    to_step(now, 0.0, TEXT_FADE_STEP),
                    fade_steps,
                    if now > 0.0 { format!("{} s", trim_num((now * 10.0).round() / 10.0)) } else { "0".into() },
                    true,
                    cx.listener(move |this, k: &usize, _w, cx| {
                        let v = from_step(*k, 0.0, TEXT_FADE_STEP);
                        this.set_text_prop(move |o| if which_in { o.fade_in = v } else { o.fade_out = v }, cx);
                    }),
                ),
            )
        };
        let nudge_row = |is_x: bool, now: f64| {
            kit::row(
                t(if is_x { "pos_x" } else { "pos_y" }),
                kit::stepper(
                    if is_x { "c-text-x" } else { "c-text-y" },
                    format!("{:.0}%", now * 100.0),
                    now > 0.0,
                    now < 1.0,
                    cx.listener(move |this, d: &i32, _w, cx| {
                        let d = *d as f64 / 100.0;
                        this.set_text_prop(move |o| if is_x { o.x = ((o.x + d) * 100.0).round() / 100.0 } else { o.y = ((o.y + d) * 100.0).round() / 100.0 }, cx);
                    }),
                ),
            )
        };
        let inks: Vec<(Rgba, SharedString, SharedString)> = Ink::ALL.iter().map(|i| (ink_rgb(*i), SharedString::from(t(i.key())), SharedString::from(""))).collect();
        section
            .child(
                div()
                    .h(px(m::KEY))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .rounded(px(m::WELL_KEY_R))
                    .bg(style::key())
                    .border_1()
                    .border_color(style::edge())
                    .child(div().flex_1().min_w_0().child(self.title_input.clone())),
            )
            .child(kit::row(
                t("size"),
                kit::meter(
                    "c-text-size",
                    to_step(o.size, model::TEXT_SIZE_MIN, TEXT_SIZE_STEP),
                    size_steps,
                    pct(o.size),
                    true,
                    cx.listener(|this, k: &usize, _w, cx| {
                        let v = from_step(*k, model::TEXT_SIZE_MIN, TEXT_SIZE_STEP);
                        this.set_text_prop(move |o| o.size = v, cx);
                    }),
                ),
            ))
            .child(kit::row(
                t("color"),
                kit::swatches("c-text-ink", inks, Ink::ALL.iter().position(|i| *i == o.ink).unwrap_or(0), cx.listener(|this, i: &usize, _w, cx| {
                    let ink = Ink::ALL[*i];
                    this.set_text_prop(move |o| o.ink = ink, cx);
                })),
            ))
            .child(kit::row(
                t("weight"),
                kit::choice(
                    "c-text-weight",
                    Weight::ALL.iter().map(|w| Seg::Text(t(w.key()).into())).collect(),
                    Weight::ALL.iter().position(|w| *w == o.weight),
                    true,
                    cx.listener(|this, i: &usize, _w, cx| {
                        let w = Weight::ALL[*i];
                        this.set_text_prop(move |o| o.weight = w, cx);
                    }),
                ),
            ))
            .child(kit::row(
                t("align"),
                kit::choice(
                    "c-text-align",
                    Align::ALL.iter().map(|a| Seg::Text(t(a.key()).into())).collect(),
                    Align::ALL.iter().position(|a| *a == o.align),
                    true,
                    cx.listener(|this, i: &usize, _w, cx| {
                        let a = Align::ALL[*i];
                        this.set_text_prop(move |o| o.align = a, cx);
                    }),
                ),
            ))
            .child(kit::row(
                t("plate"),
                kit::switch("c-text-plate", o.plate).on_click(cx.listener(|this, _e, _w, cx| this.set_text_prop(|o| o.plate = !o.plate, cx))),
            ))
            .child(fade_row(true, o.fade_in))
            .child(fade_row(false, o.fade_out))
            .child(nudge_row(true, o.x))
            .child(nudge_row(false, o.y))
            .child(kit::row(
                t("shows"),
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .child(label(format!("{} – {}", clock_text(o.start), clock_text(o.end())), style::text()).flex_1().font_features(style::tabular()))
                    .child(Key::new("c-text-here", Icon::MarkIn, t("title_start")).small().el().on_click(cx.listener(|this, _e, _w, cx| this.text_here(cx)))),
            ))
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let base = kit::status_bar();
        let line = (!self.tl().clips.is_empty()).then(|| {
            let tl = self.tl();
            format!("{} {} · {}", tl.clips.len(), t("clips_n"), clock_text(tl.duration()))
        });
        let status = self.status.as_ref().map(|s| {
            let ink = if s.bad { style::red() } else { style::text() }; // red: NEEDS-YOU (an operation failed)
            let file = s.file.clone();
            div().min_w_0().flex().items_center().gap(px(6.0)).child(icon(if s.bad { Icon::Alert } else { Icon::Check }, 14.0, ink)).child(label(s.text.clone(), ink).truncate()).children(file.map(|f| {
                Key::new("c-show", Icon::FolderOpen, t("show_file")).small().el().on_click(cx.listener(move |_this, _e, _w, _cx| {
                    if let Some(dir) = f.parent() {
                        let _ = fsops::open_file(dir);
                    }
                }))
            }))
        });
        // What the agent proposed, in its own blue.
        let note = self.agent_note.as_ref().map(|n| div().min_w_0().flex().items_center().gap(px(6.0)).child(icon(Icon::Sparkles, 14.0, style::agent())).child(label(n.clone(), style::agent_text()).truncate()));
        let has = !self.tl().clips.is_empty();
        base.when(self.loading > 0, |d| d.child(icon(Icon::Loader, 14.0, style::faint())))
            .children(line.map(|l| div().flex_none().flex().items_center().gap(px(6.0)).child(icon(Icon::Film, 12.0, style::faint())).child(label(l, style::faint()).font_features(style::tabular()))))
            .children(note)
            .children(status)
            .child(kit::spacer())
            .when(has && self.status.is_none(), |d| d.child(label(t(self.tool.hint()), style::faint()).flex_none()))
            .child(kit::hint("SPACE", t("play")))
            .child(kit::hint("?", t("keys")))
    }

    /// The export sheet: pick a preset (1-4), see what it writes, export; then its progress and the
    /// saved file, without leaving the sheet.
    fn render_sheet(&self, p: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let (scrim, body) = kit::sheet("export-sheet", SHEET_W, p);
        let close = cx.listener(|this, _e: &gpui::ClickEvent, _w, cx| this.close_sheet(cx));
        let head = kit::sheet_head(t("export"), t("close"), close);
        let content: gpui::AnyElement = if let Some(e) = &self.exporting {
            let pct = (e.progress.get().clamp(0.0, 1.0) * 100.0).round() as u32;
            let name = e.out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let how = if e.copy { t("copying").to_string() } else { format!("{} {}", t("encoding_with"), self.encoder.name()) };
            div()
                .p(px(28.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(16.0))
                .child(kit::lcd(&format!("{pct}%"), 3.0, true))
                .child(kit::progress_dots(e.progress.get(), 40))
                .child(div().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(name))
                .child(label(how, style::muted()))
                .child(kit::text_key("c-cancel", Some(Icon::Stop), t("cancel"), false).on_click(cx.listener(|this, _e, _w, cx| this.cancel_export(cx))))
                .into_any_element()
        } else if let Some(path) = &self.saved {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let dir = path.parent().map(|d| fsops::display_path(d)).unwrap_or_default();
            let f = path.clone();
            div()
                .p(px(28.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.0))
                .child(div().size(px(44.0)).rounded_full().bg(style::accent()).flex().items_center().justify_center().child(icon(Icon::Check, 22.0, style::accent_ink())))
                .child(div().mt(px(4.0)).font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(format!("{} {name}", t("saved_as"))))
                .child(label(dir, style::muted()))
                .child(
                    div()
                        .mt(px(8.0))
                        .flex()
                        .gap(px(8.0))
                        .child(kit::text_key("c-show-saved", Some(Icon::FolderOpen), t("show"), false).on_click(cx.listener(move |_this, _e, _w, _cx| {
                            if let Some(dir) = f.parent() {
                                let _ = fsops::open_file(dir);
                            }
                        })))
                        .child(kit::text_key("c-done", Some(Icon::Check), t("done"), true).on_click(cx.listener(|this, _e, _w, cx| this.close_sheet(cx)))),
                )
                .into_any_element()
        } else {
            let (dims, fps, sound) = self.export_shape();
            let dur = self.tl().duration();
            let card = |preset: Preset, ic: Icon, name: &'static str, hint: &'static str, n: usize| {
                let on = self.sheet_preset == preset;
                let est = format!("≈ {}", bytes_text(estimate_bytes(preset, dur, dims, fps, sound)));
                // os-files' selected key: the picked card is a key cap with the lit seam; the others are seams only.
                let (ink, ink2) = (style::text(), style::muted());
                div()
                    .id(SharedString::from(format!("ex-{}", preset.key())))
                    .flex_1()
                    .min_w_0()
                    .h(px(92.0))
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .rounded(px(m::WELL_KEY_R))
                    .border_1()
                    .border_color(if on { style::edge_lit() } else { style::edge() })
                    .when(on, |d| d.bg(style::key()))
                    .cursor_pointer()
                    .when(!on, |d| d.hover(|s| s.bg(style::key_hover())))
                    .child(div().flex().items_center().gap(px(8.0)).child(icon(ic, 16.0, ink)).child(div().flex_1().font_family(style::sans()).text_size(px(14.0)).font_weight(gpui::FontWeight::MEDIUM).text_color(ink).child(t(name))).child(kit::keycap(n.to_string())))
                    .child(div().flex().items_end().justify_between().gap(px(8.0)).child(label(t(hint), ink2).min_w_0().truncate()).child(label(est, ink).flex_none().font_features(style::tabular())))
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _w, cx| {
                        this.sheet_preset = preset;
                        if ev.click_count() >= 2 {
                            this.start_export(preset, cx);
                        }
                        cx.notify();
                    }))
            };
            let preset = self.sheet_preset;
            let copy = self.copy_ok(preset).is_ok();
            let out = self.out_for(preset);
            let file = out.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let dir = out.as_ref().and_then(|p| p.parent()).map(|d| fsops::display_path(d)).unwrap_or_default();
            let probes: Vec<Probe> = self.sources.iter().map(|s| s.probe.clone()).collect();
            let refused = graph::refuse(self.tl(), &probes, preset);
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .p(px(m::SECTION_PAD + 4.0))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(div().flex().gap(px(8.0)).child(card(Preset::Share, Icon::Share, "share", "share_hint", 1)).child(card(Preset::High, Icon::Video, "high", "high_hint", 2)))
                        .child(div().flex().gap(px(8.0)).child(card(Preset::Gif, Icon::Image, "gif", "gif_hint", 3)).child(card(Preset::Audio, Icon::Music, "audio", "audio_hint", 4))),
                )
                .child(
                    div()
                        .px(px(m::SECTION_PAD + 4.0))
                        .pb(px(12.0))
                        .flex()
                        .flex_col()
                        .child(kit::row(t("file"), label(file, style::text()).truncate()))
                        .child(kit::row(t("folder"), label(dir, style::muted()).truncate()))
                        .child(kit::row(t("encoder"), label(if copy { t("lossless").to_string() } else { self.encoder.name().to_string() }, style::muted()).truncate())),
                )
                .child(
                    div()
                        .h(px(56.0))
                        .px(px(m::SECTION_PAD + 4.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .border_t_1()
                        .border_color(style::edge())
                        .child(kit::hint("1–4", t("pick_preset")))
                        .children(refused.map(|why| label(t(why), style::red()).truncate())) // red: NEEDS-YOU (this preset cannot export the cut)
                        .child(kit::spacer())
                        .child(kit::text_key("c-sheet-cancel", None, t("cancel"), false).on_click(cx.listener(|this, _e, _w, cx| this.close_sheet(cx))))
                        .child(kit::text_key("c-sheet-go", Some(Icon::Download), t("export"), true).tooltip(os_ui::icons::tip_keys(t("export"), "ENTER")).on_click(cx.listener(|this, _e, _w, cx| {
                            let p = this.sheet_preset;
                            this.start_export(p, cx);
                        }))),
                )
                .into_any_element()
        };
        scrim.on_click(cx.listener(|this, _e, _w, cx| this.close_sheet(cx))).child(body.child(head).child(content))
    }

    fn render_keymap(&self, p: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let (scrim, body) = kit::sheet("keymap-sheet", KEYMAP_W, p);
        let head = kit::sheet_head(t("keys"), t("close"), cx.listener(|this, _e: &gpui::ClickEvent, _w, cx| this.toggle_keymap(cx)));
        let tools: Vec<(&str, &str)> = Tool::ALL.iter().map(|tool| (tool.key(), t(tool.words()))).collect();
        let play: [(&str, &str); 5] = [("SPACE", t("k_play")), ("J K L", t("k_shuttle")), ("← →", t("k_frame")), ("HOME END", t("k_ends")), ("I O", t("k_marks"))];
        let edit: [(&str, &str); 7] = [("S", t("k_split")), ("DEL", t("k_delete")), ("ALT ← →", t("k_move")), ("X", t("k_clear")), ("CTRL Z", t("k_undo")), ("N", t("k_snap")), ("+ − 0", t("k_zoom"))];
        let app: [(&str, &str); 5] = [("E", t("k_export")), ("A", t("k_ask")), ("CTRL O", t("k_open")), ("F11", t("k_full")), ("?", t("keys"))];
        let text: [(&str, &str); 5] = [("T", t("k_text_add")), ("ENTER", t("k_text_edit")), ("← → ↑ ↓", t("k_text_nudge")), ("CTRL D", t("k_text_copy")), ("DEL", t("k_text_delete"))];
        let groups: [(&str, &[(&str, &str)]); 5] = [(t("g_play"), &play), (t("g_edit"), &edit), (t("g_text"), &text), (t("g_tools"), &tools), (t("g_app"), &app)];
        scrim.on_click(cx.listener(|this, _e, _w, cx| this.toggle_keymap(cx))).child(body.child(head).child(kit::keymap(&groups)))
    }

    fn render_ask(&self) -> Option<impl IntoElement> {
        if !self.asking {
            return None;
        }
        let name = self.tl().clips.first().and_then(|c| self.sources.get(c.source)).map(|s| s.probe.name()).unwrap_or_default();
        let g = style::g2(os_ui::look::look().tier, true);
        Some(
            div().absolute().bottom(px(m::STATUS_H + PAD)).left(px(PAD + 40.0)).right(px(PAD + 40.0)).flex().justify_center().child(
                div()
                    .w_full()
                    .max_w(px(640.0))
                    .min_h(px(48.0))
                    .px(px(14.0))
                    .py(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .rounded(px(style::RADIUS_PANEL))
                    .bg(g.fill)
                    .border_1()
                    .border_color(g.edge_lit)
                    .child(icon(Icon::Sparkles, 16.0, style::agent()))
                    .child(label(format!("{} {}", t("ask_about"), name), style::muted()).flex_none().max_w(px(200.0)).truncate())
                    .child(div().flex_1().min_w_0().child(self.ask.clone()))
                    .child(kit::keycap("ENTER")),
            ),
        )
    }

    /// No clips: the glyph, one line, the Open key and the newest videos in ~/Videos.
    fn render_empty(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.loading > 0 {
            return div().flex_1().min_h_0().child(kit::loading(t("reading"), window)).into_any_element();
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let open = kit::text_key("c-open", Some(Icon::FolderOpen), t("open_video"), true).tooltip(os_ui::icons::tip_keys(t("open_video"), "CTRL O")).on_click(cx.listener(|this, _e, w, cx| this.prompt_open(w, cx)));
        let recent = (!self.recent.is_empty()).then(|| {
            div()
                .w(px(440.0))
                .mt(px(28.0))
                .flex()
                .flex_col()
                .child(div().pb(px(6.0)).px(px(10.0)).font_family(style::sans()).text_size(px(style::size::SMALL)).text_color(style::muted()).child(t("recent")))
                .children(self.recent.iter().enumerate().map(|(i, r)| {
                    let path = r.path.clone();
                    let name = r.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    div()
                        .id(("recent", i))
                        .h(px(36.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .rounded(px(m::KEY_R))
                        .cursor_pointer()
                        .hover(|s| s.bg(style::key_hover()))
                        .child(icon(Icon::Film, 14.0, style::muted()))
                        .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(name))
                        .child(label(bytes_text(r.bytes), style::faint()).font_features(style::tabular()))
                        .child(label(ago_text(now, r.modified), style::faint()).w(px(44.0)).flex().justify_end().font_features(style::tabular()))
                        .on_click(cx.listener(move |this, _e, _w, cx| this.add_paths(vec![path.clone()], cx)))
                }))
        });
        kit::pane()
            .id("empty")
            .flex_1()
            .min_h_0()
            .m(px(PAD))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .drag_over::<ExternalPaths>(|s, _, _, _| s.border_color(style::accent()))
            .on_drop(cx.listener(|this, ext: &ExternalPaths, _w, cx| this.add_paths(ext.paths().to_vec(), cx)))
            .child(div().h(px(220.0)).flex_none().child(kit::empty(dotmatrix::CUT, t("empty"), t("empty_hint"), Some(open.into_any_element()))))
            .children(recent)
            .into_any_element()
    }
}

impl Render for Cut {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for old in self.stale.drain(..) {
            let _ = window.drop_image(old);
        }
        let title = self.tl().clips.first().and_then(|c| self.sources.get(c.source)).map(|s| s.probe.name()).unwrap_or_else(|| t("title").into());
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        let vw = f32::from(window.viewport_size().width);
        // The timeline pane spans the body inside its padding and its 1 px seams.
        self.track_w = (vw - PAD * 2.0 - 2.0 - crate::timeline::INNER * 2.0 - crate::timeline::HEAD_W).max(100.0);
        // Motion: playback, the clip springs, the crop mask, the sheets and the export bar.
        let mut more = false;
        if self.playing.is_some() || self.rewind.is_some() {
            more |= self.tick_play(cx);
        }
        more |= self.step_places();
        let reduce = os_ui::motion::mode().reduce;
        let dt = self.crop_clock.tick();
        let mut crop_moving = false;
        for s in self.crop.iter_mut() {
            crop_moving |= s.step(dt, reduce);
        }
        if !crop_moving {
            self.crop_clock.rest();
        }
        more |= crop_moving;
        let sheet_p = self.sheet_p.step(self.sheet, reduce);
        more |= self.sheet_p.moving();
        let keymap_p = self.keymap_p.step(self.keymap, reduce);
        more |= self.keymap_p.moving();
        if let Some(e) = self.exporting.as_mut() {
            more |= e.progress.step(1.0 / 60.0, reduce);
        }
        if more {
            window.request_animation_frame();
        }
        self.style_inline(cx);
        if !self.title_input.focus_handle(cx).is_focused(window) {
            self.refresh_title_input(window, cx);
        }
        let empty = self.tl().clips.is_empty() && self.sources.is_empty();
        let body = if empty {
            self.render_empty(window, cx).into_any_element()
        } else {
            let stage = self.stage_size(window);
            let upper_h = stage.1 + TRANSPORT_H;
            // os-files' body: padded, panes apart by the same padding.
            div()
                .flex_1()
                .min_h_0()
                .p(px(PAD))
                .flex()
                .flex_col()
                .gap(px(PAD))
                .child(
                    div()
                        .flex_none()
                        .h(px(upper_h))
                        .flex()
                        .gap(px(PAD))
                        .child(self.render_rail(cx))
                        .child(div().flex_none().w(px(stage.0)).flex().flex_col().child(self.render_stage(stage, window, cx)).child(self.render_transport(cx)))
                        .child(self.render_inspector(upper_h, cx)),
                )
                .child(self.render_timeline(cx))
                .into_any_element()
        };
        div()
            .id("os-cut")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(chrome::window_fill())
            .text_color(style::text())
            .on_key_down(cx.listener(|this, ev, window, cx| this.on_key(ev, window, cx)))
            .on_drop(cx.listener(|this, ext: &ExternalPaths, _w, cx| this.add_paths(ext.paths().to_vec(), cx)))
            .child(self.render_header(window.is_window_active(), cx))
            .child(body)
            .child(self.render_status(cx))
            .children(self.render_ask())
            .when(self.sheet_p.visible(), |d| d.child(self.render_sheet(sheet_p, cx)))
            .when(self.keymap_p.visible(), |d| d.child(self.render_keymap(keymap_p, cx)))
            .children(self.picker.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_weight_draws_with_its_own_face() {
        // The OS's sans as the image ships it (static faces): each weight picks the face of that
        // weight, so bold is drawn with the bold face, not a lighter one.
        use gpui::PlatformTextSystem;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../image/rootfs/usr/share/fonts/geist");
        let fonts: Vec<std::borrow::Cow<'static, [u8]>> = ["Regular", "Medium", "SemiBold", "Bold"]
            .iter()
            .map(|w| std::borrow::Cow::Owned(std::fs::read(dir.join(format!("Geist-{w}.ttf"))).unwrap()))
            .collect();
        let ts = gpui_wgpu::CosmicTextSystem::new("Geist");
        ts.add_fonts(fonts).unwrap();
        for (w, face) in [(Weight::Regular, 400.0), (Weight::Medium, 500.0), (Weight::Bold, 700.0)] {
            let id = ts.font_id(&gpui::Font { weight: font_weight(w), ..gpui::font("Geist") }).unwrap();
            assert_eq!(ts.font_weight_and_style(id).unwrap().0, gpui::FontWeight(face), "{w:?}");
        }
    }

    #[test]
    fn readouts() {
        assert_eq!(timecode(61.5, 30.0), "01:01.15");
        assert_eq!(timecode(0.0, 25.0), "00:00.00");
        assert_eq!(clock_text(6.0), "0:06.00");
        assert_eq!(clock_text(75.25), "1:15.25");
        assert_eq!(secs_text(2.6), "2.60 s");
        assert_eq!(secs_text(75.25), "1:15.25");
        assert_eq!(ago_text(1000, 1000), "now");
        assert_eq!(ago_text(1000 + 7200, 1000), "2 h");
        assert_eq!(ago_text(1000 + 3 * 86_400, 1000), "3 d");
    }

    #[test]
    fn inspector_meters_round_trip_their_values() {
        // Speed: 0.5..2 on a 0.05 grid, 31 steps.
        assert_eq!(to_step(0.5, model::SPEED_MIN, 0.05), 0);
        assert_eq!(to_step(2.0, model::SPEED_MIN, 0.05), SPEED_STEPS - 1);
        assert_eq!(to_step(1.0, model::SPEED_MIN, 0.05), 10);
        for k in 0..SPEED_STEPS {
            let v = from_step(k, model::SPEED_MIN, 0.05);
            assert_eq!(to_step(v, model::SPEED_MIN, 0.05), k);
        }
        // Fades: 0..FADE_MAX by 0.25.
        let n = (model::FADE_MAX / FADE_STEP) as usize + 1;
        assert_eq!(to_step(model::FADE_MAX, 0.0, FADE_STEP), n - 1);
        assert_eq!(from_step(6, 0.0, FADE_STEP), 1.5);
        // A text: its size 0.03..0.25 by 0.005, its fades 0..3 s by 0.1.
        assert_eq!(to_step(model::TEXT_SIZE, model::TEXT_SIZE_MIN, TEXT_SIZE_STEP), 9);
        assert_eq!(to_step(model::TEXT_SIZE_MAX, model::TEXT_SIZE_MIN, TEXT_SIZE_STEP), 44);
        assert_eq!(to_step(model::TEXT_FADE_MAX, 0.0, TEXT_FADE_STEP), 30);
    }

    #[test]
    fn the_viewer_keeps_room_at_the_shot_size() {
        // 1320×900: the viewer gets most of the width and a usable height.
        let (w, h) = Cut::stage_for(1320.0, 900.0, 1);
        assert!(w > 900.0 && h > 380.0, "{w}×{h}");
        // Across: padding, rail, gap, viewer, gap, inspector, padding.
        assert_eq!(PAD + RAIL_W + PAD + w + PAD + INSPECTOR_W + PAD, 1320.0);
    }
}
