//! The timeline panel: its key strip (split, delete, snapping, the selection, zoom), the lane heads
//! and the lanes: a ruler with the playhead's time flag, the texts on the title lane, the main track
//! (each clip a name band over a filmstrip, with trim handles, its speed and the fade ramps) and the
//! sound (the waveform in dots, the dot-matrix language of the OS). Over them: the marked range, the
//! snap guide and the blade's line. What a press does follows the tool on the rail (tools.rs).
use super::*;
use crate::tools::lanes::{self, Lane, Lanes};
use crate::tools::{blade_ok, fade_at, fade_side, stretch_speed, trim_in_side};
use gpui::{canvas, div, fill, img, point, size, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Rgba, ScrollDelta, ScrollEvent, SharedString, StyledImage};
use os_ui::icons::{icon, Icon};
use os_ui::kit::{self, Key};
use os_ui::style;

/// The key strip over the lanes.
pub const BAR_H: f32 = 40.0;
/// Padding around the lanes.
pub const INNER: f32 = 10.0;
/// The lane heads' column.
pub const HEAD_W: f32 = 108.0;
/// The whole panel's height with `rows` title rows.
pub fn panel_h(rows: usize) -> f32 {
    BAR_H + INNER * 1.5 + Lanes::new(rows).h
}
/// How near a clip's edge a press trims it (select tool).
const EDGE_PX: f32 = 7.0;
/// Waveform dots: size, pitch, rows.
const DOT: f32 = 3.0;
const PITCH: f32 = 5.0;
const ROWS: i32 = 7;
/// Steps of a fade ramp.
const RAMP: usize = 14;

fn label(text: impl Into<SharedString>, color: Rgba) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text.into())
}

/// "m:ss" (with tenths when the step is under a second).
fn ruler_text(t: f64, fine: bool) -> String {
    let m = (t / 60.0).floor() as u64;
    let s = t - m as f64 * 60.0;
    if fine {
        format!("{m}:{s:04.1}")
    } else {
        format!("{m}:{:02}", s.round() as u64)
    }
}

/// The labelled tick step: the first that leaves at least 72 px between labels.
fn tick_step(pps: f32) -> f64 {
    const STEPS: [f64; 14] = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0];
    STEPS.into_iter().find(|s| *s as f32 * pps >= 72.0).unwrap_or(3600.0)
}

/// Lit rows of a waveform column, from the centre out.
fn lit_rows(level: u8) -> i32 {
    if level < 10 {
        -1
    } else {
        ((level as f32 / 255.0) * (ROWS as f32 / 2.0)).round().min((ROWS / 2) as f32) as i32
    }
}

/// The black over the picture at step `k` of a fade ramp of `n` steps (0 the dark end).
fn ramp_alpha(k: usize, n: usize) -> f32 {
    0.62 * (1.0 - (k as f32 + 0.5) / n.max(1) as f32)
}

impl Cut {
    pub fn x_of(&self, t: f64, pps: f32) -> f32 {
        (t - self.view_start) as f32 * pps
    }

    pub fn t_of(&self, x: f32, pps: f32) -> f64 {
        self.view_start + (x / pps.max(0.0001)) as f64
    }

    fn local(&self, p: gpui::Point<Pixels>) -> (f32, f32) {
        let b = self.timeline_bounds.get();
        (f32::from(p.x - b.origin.x), f32::from(p.y - b.origin.y))
    }

    /// Snaps a time to `targets` within reach (and notes where, for the guide line).
    fn snap_to(&mut self, t: f64, targets: &[f64]) -> f64 {
        if !self.snapping {
            self.snap_hit = None;
            return t;
        }
        let pps = self.pps(self.track_w) as f64;
        let s = model::snap(t, targets, SNAP_PX as f64 / pps);
        self.snap_hit = (s != t).then_some(s);
        s
    }

    fn snapped(&mut self, t: f64, with_playhead: bool) -> f64 {
        let targets = self.snap_targets(with_playhead);
        self.snap_to(t, &targets)
    }

    /// The lanes as the texts stack this frame.
    pub fn lanes(&self) -> Lanes {
        Lanes::new(model::text_rows(&self.tl().fx.texts).1)
    }

    /// The text clip on title row `row` under track x (the one drawn on top), with its edges in px.
    fn text_clip_at(&self, row: usize, x: f32, pps: f32) -> Option<(model::Overlay, f32, f32)> {
        let texts = &self.tl().fx.texts;
        let (rows, _) = model::text_rows(texts);
        let last = self.lanes().rows - 1;
        texts.iter().zip(rows).rev().filter(|(_, r)| (*r).min(last) == row).find_map(|(o, _)| {
            let (a, z) = (self.x_of(o.start, pps), self.x_of(o.end(), pps));
            (x >= a - 1.0 && x <= z + 1.0).then(|| (o.clone(), a, z))
        })
    }

    /// Drags a text's clip in time (its body) or trims its start or end, snapping.
    fn drag_text_time(&mut self, id: u64, edge: TextEdge, x0: f32, start0: f64, end0: f64, x: f32, pps: f32) {
        let dur = self.tl().duration();
        let targets = self.snap_targets_but(true, Some(id));
        let dt = ((x - x0) / pps) as f64;
        let len = end0 - start0;
        let (start, end) = match edge {
            TextEdge::Body => {
                let s = self.snap_to(start0 + dt, &targets);
                let s = if self.snap_hit.is_some() { s } else { self.snap_to(end0 + dt, &targets) - len };
                let s = s.clamp(0.0, (dur - len).max(0.0));
                (s, s + len)
            }
            TextEdge::Start => (self.snap_to(start0 + dt, &targets).clamp(0.0, end0 - model::TEXT_MIN_LEN), end0),
            TextEdge::End => (start0, self.snap_to(end0 + dt, &targets).clamp(start0 + model::TEXT_MIN_LEN, dur)),
        };
        self.doc.tl.time_text(id, start, end - start);
    }

    /// The clip under track x, with its index and edges in px.
    fn clip_at(&self, x: f32, pps: f32) -> Option<(usize, f32, f32)> {
        let starts = self.tl().starts();
        self.tl().clips.iter().zip(&starts).enumerate().find_map(|(i, (c, s))| {
            let (x0, x1) = (self.x_of(*s, pps), self.x_of(s + c.len(), pps));
            (x >= x0 - 1.0 && x <= x1 + 1.0).then_some((i, x0, x1))
        })
    }

    fn on_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let (x, y) = self.local(ev.position);
        if x < 0.0 || x > self.track_w {
            return;
        }
        self.stop(cx);
        let pps = self.pps(self.track_w);
        let t = self.t_of(x, pps);
        let dur = self.tl().duration();
        match self.lanes().at(y) {
            Lane::Title(row) => {
                // A text's clip: select it and show it; its edges trim it, its body moves it.
                if let Some((o, a, z)) = self.text_clip_at(row, x, pps) {
                    self.select_text(Some(o.id), cx);
                    self.seek_into(o.id, cx);
                    let edge = if x - a <= EDGE_PX && z - a > EDGE_PX * 3.0 {
                        TextEdge::Start
                    } else if z - x <= EDGE_PX {
                        TextEdge::End
                    } else {
                        TextEdge::Body
                    };
                    self.doc.begin();
                    self.drag = Some(Drag::TextTime { id: o.id, edge, x0: x, start0: o.start, end0: o.end() });
                    cx.notify();
                    return;
                }
                self.select_text(None, cx);
            }
            Lane::Video if self.tool == Tool::Fade && dur > 0.0 => {
                self.doc.begin();
                let fade_in = fade_side(t, dur);
                self.drag = Some(Drag::Fade { fade_in });
                self.drag_fade(fade_in, t);
                cx.notify();
                return;
            }
            Lane::Video => {
                if let Some((i, x0, x1)) = self.clip_at(x, pps) {
                    let c = self.tl().clips[i].clone();
                    self.selected = Some(c.id);
                    self.text_sel = None;
                    match self.tool {
                        Tool::Blade => {
                            let at = self.snapped(t, true);
                            let start = self.tl().starts()[i];
                            if blade_ok(at - start, c.len()) {
                                self.edit(|tl| tl.split(at), cx);
                                self.seek(at, false, cx);
                            } else {
                                self.set_status(t_("split_here"), false, cx);
                            }
                            self.snap_hit = None;
                            return;
                        }
                        Tool::Speed => {
                            self.doc.begin();
                            self.drag = Some(Drag::Stretch { idx: i, x0: x, len0: c.len() });
                        }
                        Tool::Trim => {
                            self.doc.begin();
                            let trim_in = trim_in_side(x, x0, x1);
                            self.drag = Some(Drag::Ripple { idx: i, trim_in, x0: x, orig: if trim_in { c.src_in } else { c.src_out }, marks: self.marks });
                        }
                        _ => {
                            self.drag = Some(if x - x0 <= EDGE_PX && x1 - x0 > EDGE_PX * 3.0 {
                                self.doc.begin();
                                Drag::TrimIn { idx: i, x0: x, orig: c.src_in }
                            } else if x1 - x <= EDGE_PX {
                                self.doc.begin();
                                Drag::TrimOut { idx: i, x0: x, orig: c.src_out }
                            } else {
                                Drag::Move { id: c.id, x0: x, x, moved: false }
                            });
                        }
                    }
                    cx.notify();
                    return;
                }
            }
            _ => {}
        }
        self.drag = Some(Drag::Scrub);
        let t = self.snapped(t, false);
        self.seek(t, true, cx);
    }

    /// The fade tool: sets the fade in (or out) to reach time `t`, keeping the other.
    fn drag_fade(&mut self, fade_in: bool, t: f64) {
        let dur = self.tl().duration();
        let edges = [0.0, dur];
        let mut targets = self.snap_targets(true);
        targets.retain(|x| !edges.contains(x));
        let t = self.snap_to(t, &targets);
        let f = fade_at(t, dur, fade_in);
        let (fi, fo) = (self.tl().fx.fade_in, self.tl().fx.fade_out);
        if fade_in {
            self.doc.tl.set_fades(f, fo);
        } else {
            self.doc.tl.set_fades(fi, f);
        }
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let (x, y) = self.local(ev.position);
        // The blade's line follows the pointer over the main track.
        if self.drag.is_none() {
            let hover = (self.tool == Tool::Blade && self.lanes().at(y) == Lane::Video && (0.0..=self.track_w).contains(&x)).then_some(x);
            if hover != self.hover_x {
                self.hover_x = hover;
                cx.notify();
            }
        }
        let Some(drag) = self.drag else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.on_up(cx);
            return;
        }
        let pps = self.pps(self.track_w);
        match drag {
            Drag::Scrub => {
                let t = self.snapped(self.t_of(x, pps), false);
                self.seek(t, true, cx);
            }
            Drag::TrimIn { idx, x0, orig } => {
                let Some(c) = self.tl().clips.get(idx).cloned() else {
                    return;
                };
                let start = self.tl().starts()[idx];
                let edge = self.snapped(start + ((x - x0) / pps) as f64, true);
                self.doc.tl.trim_in(idx, orig + (edge - start) * c.speed);
                self.sync_places(true);
                self.seek(start, true, cx);
            }
            Drag::TrimOut { idx, x0, orig } => {
                let Some(c) = self.tl().clips.get(idx).cloned() else {
                    return;
                };
                let start = self.tl().starts()[idx];
                let end0 = start + (orig - c.src_in) / c.speed;
                let edge = self.snapped(end0 + ((x - x0) / pps) as f64, true);
                let src_len = self.sources.get(c.source).map_or(c.src_out, |s| s.probe.duration);
                self.doc.tl.trim_out(idx, c.src_in + (edge - start) * c.speed, src_len);
                self.sync_places(true);
                let end = start + self.tl().clips[idx].len();
                self.seek(end - self.frame_secs(), true, cx);
            }
            Drag::Ripple { idx, trim_in, x0, orig, marks } => {
                // Always from the timeline as the drag found it, so dragging back restores it.
                let Some(base) = self.doc.gesture_base().cloned() else {
                    return;
                };
                let Some(c) = base.clips.get(idx).cloned() else {
                    return;
                };
                let start = base.starts()[idx];
                let edge0 = if trim_in { start } else { start + (orig - c.src_in) / c.speed };
                let edge = self.snapped(edge0 + ((x - x0) / pps) as f64, true);
                let src_len = self.sources.get(c.source).map_or(c.src_out, |s| s.probe.duration);
                let src = if trim_in { orig + (edge - start) * c.speed } else { c.src_in + (edge - start) * c.speed };
                if let Some(r) = base.ripple_trim(idx, trim_in, src, src_len) {
                    let total = r.tl.duration();
                    let shift = |m: Option<f64>| m.map(|m| crate::model::ripple_shift(m, r.at, r.delta, r.floor).min(total));
                    self.marks = (shift(marks.0), shift(marks.1));
                    self.doc.tl = r.tl;
                }
                self.sync_places(true);
                if trim_in {
                    self.seek(start, true, cx);
                } else {
                    let end = start + self.tl().clips[idx].len();
                    self.seek(end - self.frame_secs(), true, cx);
                }
            }
            Drag::Stretch { idx, x0, len0 } => {
                let Some(c) = self.tl().clips.get(idx).cloned() else {
                    return;
                };
                let start = self.tl().starts()[idx];
                let edge = self.snapped(start + len0 + ((x - x0) / pps) as f64, false);
                self.doc.tl.set_speed(idx, stretch_speed(c.src_out - c.src_in, edge - start));
                self.sync_places(true);
                cx.notify();
            }
            Drag::Fade { fade_in } => {
                let t = self.t_of(x, pps);
                self.drag_fade(fade_in, t);
                cx.notify();
            }
            Drag::TextTime { id, edge, x0, start0, end0 } => {
                self.drag_text_time(id, edge, x0, start0, end0, x, pps);
                cx.notify();
            }
            Drag::ViewMove { .. } | Drag::ViewScale { .. } => {}
            Drag::Move { id, x0, moved, .. } => {
                self.drag = Some(Drag::Move { id, x0, x, moved: moved || (x - x0).abs() > 4.0 });
                cx.notify();
            }
        }
    }

    pub fn on_up(&mut self, cx: &mut Context<Self>) {
        // A drag on the viewer ends there (texts.rs).
        if matches!(self.drag, Some(Drag::ViewMove { .. } | Drag::ViewScale { .. })) {
            return;
        }
        let Some(drag) = self.drag.take() else { return };
        self.snap_hit = None;
        match drag {
            Drag::ViewMove { .. } | Drag::ViewScale { .. } => {}
            Drag::Scrub => self.seek(self.playhead, false, cx),
            Drag::TrimIn { .. } | Drag::TrimOut { .. } | Drag::Ripple { .. } | Drag::Stretch { .. } | Drag::Fade { .. } | Drag::TextTime { .. } => {
                self.doc.end();
                self.sync_places(true);
                self.seek(self.playhead, false, cx);
            }
            Drag::Move { id, x0, x, moved } => {
                let Some(from) = self.tl().find(id) else {
                    return;
                };
                let pps = self.pps(self.track_w);
                if moved {
                    let to = self.drop_index(id, x, pps);
                    if self.edit(|tl| tl.move_clip(from, to), cx) {
                        if let Some(j) = self.tl().find(id) {
                            let s = self.tl().starts()[j];
                            self.seek(s, false, cx);
                        }
                    }
                } else {
                    let t = self.t_of(x0, pps);
                    self.seek(t, false, cx);
                }
            }
        }
        cx.notify();
    }

    /// Where a clip dragged to `x` lands: among the others, before the first whose middle is right
    /// of the pointer.
    fn drop_index(&self, id: u64, x: f32, pps: f32) -> usize {
        let t = self.t_of(x, pps);
        let starts = self.tl().starts();
        self.tl().clips.iter().zip(&starts).filter(|(c, _)| c.id != id).filter(|(c, s)| *s + c.len() / 2.0 < t).count()
    }

    fn on_wheel(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let (dx, dy) = match ev.delta {
            ScrollDelta::Lines(l) => (l.x * 40.0, l.y * 40.0),
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
        };
        let pps = self.pps(self.track_w);
        if ev.modifiers.control {
            let (x, _) = self.local(ev.position);
            let at = self.t_of(x, pps);
            self.zoom = (self.zoom * (1.0 + dy / 300.0).clamp(0.5, 2.0)).clamp(1.0, ZOOM_MAX);
            let pps = self.pps(self.track_w);
            self.view_start = at - (x / pps) as f64;
        } else {
            let d = if dx.abs() > dy.abs() { dx } else { dy };
            self.view_start -= (d / pps) as f64;
        }
        let span = (self.track_w / self.pps(self.track_w)) as f64;
        self.view_start = self.view_start.clamp(0.0, (self.tl().duration() - span).max(0.0));
        cx.notify();
    }

    /// Steps the clip springs; true while any still moves.
    pub fn step_places(&mut self) -> bool {
        let dt = self.layout_clock.tick();
        let reduce = os_ui::motion::mode().reduce;
        let mut moving = false;
        for p in self.places.values_mut() {
            moving |= p.start.step(dt, reduce);
            moving |= p.len.step(dt, reduce);
        }
        if !moving {
            self.layout_clock.rest();
        }
        moving
    }

    /// The strip over the lanes: split and delete, snapping, what is selected, zoom.
    fn render_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has = !self.tl().clips.is_empty();
        let sel = self.selected.and_then(|id| self.tl().find(id)).map(|i| {
            let c = &self.tl().clips[i];
            let name = self.sources.get(c.source).map(|s| s.probe.name()).unwrap_or_default();
            format!("{} {} / {} · {name} · {}", t("clip"), i + 1, self.tl().clips.len(), view::secs_text(c.len()))
        });
        let sel = sel.or_else(|| {
            let order = self.text_order();
            let i = self.text_sel.and_then(|id| order.iter().position(|o| o.id == id))?;
            Some(format!("{} {} / {} · {} · {}", t("text"), i + 1, order.len(), order[i].text, view::secs_text(order[i].duration)))
        });
        div()
            .h(px(BAR_H))
            .flex_none()
            .pl(px(INNER))
            .pr(px(INNER))
            .flex()
            .items_center()
            .gap(px(kit::m::KEY_GAP))
            .child(
                kit::cluster()
                    .child(Key::new("c-split", Icon::Cut, t("split")).keys("S").enabled(has).el().on_click(cx.listener(|this, _e, _w, cx| this.split(cx))))
                    .child(Key::new("c-delete", Icon::Trash, t("delete")).keys("DEL").enabled(has).danger().el().on_click(cx.listener(|this, _e, _w, cx| this.delete(cx)))),
            )
            .child(kit::divider())
            .child(Key::new("c-snap", Icon::Magnet, t("snap")).keys("N").on(self.snapping).el().on_click(cx.listener(|this, _e, _w, cx| this.toggle_snapping(cx))))
            .child(div().ml(px(kit::m::CLUSTER_GAP)).min_w_0().children(sel.map(|s| kit::quiet(s).truncate())))
            .child(kit::spacer())
            .child(kit::zoom(
                "c-zoom",
                format!("{}×", trim_num((self.zoom as f64 * 10.0).round() / 10.0)),
                has && self.zoom > 1.0,
                has && self.zoom < ZOOM_MAX,
                [t("zoom_out"), t("zoom_fit"), t("zoom_in")],
                cx.listener(|this, d: &i32, _w, cx| match d {
                    -1 => this.set_zoom(this.zoom / 1.5, cx),
                    1 => this.set_zoom(this.zoom * 1.5, cx),
                    _ => this.set_zoom(1.0, cx),
                }),
            ))
    }

    /// The lane heads: what each lane holds; the sound's head mutes it.
    fn render_heads(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has = !self.tl().clips.is_empty();
        let ln = self.lanes();
        let head = |ic: Icon, words: &'static str, top: f32, h: f32| {
            div()
                .absolute()
                .left_0()
                .top(px(top))
                .w(px(HEAD_W - 8.0))
                .h(px(h))
                .pl(px(6.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icon(ic, kit::m::ICON_SMALL, style::muted()))
                .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(style::size::SMALL)).text_color(style::muted()).child(t(words)))
        };
        let muted = matches!(self.tl().fx.sound, Sound::Mute);
        let sound_icon = match &self.tl().fx.sound {
            Sound::Keep => Icon::Volume,
            Sound::Mute => Icon::VolumeOff,
            Sound::Replace(_) => Icon::Music,
        };
        div()
            .relative()
            .flex_none()
            .w(px(HEAD_W))
            .h(px(ln.h))
            .child(head(Icon::Text, "lane_title", lanes::TITLE_Y, ln.title))
            .child(head(Icon::Film, "lane_video", ln.video_y, lanes::VIDEO))
            .child(
                head(sound_icon, "lane_sound", ln.audio_y, lanes::AUDIO).child(
                    Key::new("c-lane-mute", Icon::VolumeOff, t("mute"))
                        .small()
                        .on(muted)
                        .enabled(has)
                        .el()
                        .on_click(cx.listener(move |this, _e, _w, cx| this.set_sound(if muted { Sound::Keep } else { Sound::Mute }, cx))),
                ),
            )
    }

    pub fn render_timeline(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let tw = self.track_w;
        let ln = self.lanes();
        let pps = self.pps(tw);
        let tl = self.tl().clone();
        let starts = tl.starts();
        let dur = tl.duration();
        let seen = self.timeline_bounds.clone();
        let drag = self.drag;
        let view_start = self.view_start;
        let has = !tl.clips.is_empty();

        // The lanes' wells: the tracks stay visible when they are empty.
        let well = |top: f32, h: f32| div().absolute().left_0().top(px(top)).w(px(tw)).h(px(h)).rounded(px(style::RADIUS)).bg(style::bg());

        // The ruler: dots for the ticks, labels beside the larger ones.
        let step = tick_step(pps);
        let minor = if step * (pps as f64) >= 160.0 {
            step / 10.0
        } else if step * (pps as f64) >= 80.0 {
            step / 5.0
        } else {
            step / 2.0
        };
        let span = (tw / pps.max(0.0001)) as f64;
        let first = (view_start / minor).floor() as i64;
        let last = ((view_start + span) / minor).ceil() as i64;
        let mut ticks: Vec<(f32, bool)> = Vec::new();
        let mut labels = Vec::new();
        for k in first.max(0)..=last {
            let t = k as f64 * minor;
            if t > dur + 1e-6 {
                break;
            }
            let x = (t - view_start) as f32 * pps;
            let major = (t / step - (t / step).round()).abs() < 1e-6;
            ticks.push((x, major));
            if major && x >= 0.0 && x < tw - 28.0 {
                labels.push(label(ruler_text(t, step < 1.0), style::faint()).absolute().left(px(x + 4.0)).top(px(3.0)).font_features(style::tabular()));
            }
        }
        let (tick_on, tick_off) = (style::muted(), style::faint());
        let ruler = canvas(
            |_, _, _| {},
            move |b, (), window, _| {
                let y = b.origin.y + px(lanes::RULER - 5.0);
                for (x, major) in &ticks {
                    if *x < 0.0 || *x > tw {
                        continue;
                    }
                    let d = if *major { 3.0 } else { 2.0 };
                    let o = point(b.origin.x + px(x - d / 2.0), y - px(d / 2.0));
                    window.paint_quad(fill(Bounds::new(o, size(px(d), px(d))), if *major { tick_on } else { tick_off }).corner_radii(px(d / 2.0)));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .w(px(tw))
        .h(px(lanes::RULER));

        // The title lane: each text a key cap on its row (texts that overlap in time stack); the
        // selected one inverted like a selected clip's head, its edges trim it.
        let (rows, _) = model::text_rows(&tl.fx.texts);
        let title_blocks: Vec<gpui::AnyElement> = tl
            .fx
            .texts
            .iter()
            .zip(rows)
            .filter_map(|(o, row)| {
                let (a, z) = ((o.start - view_start) as f32 * pps, (o.end().min(dur) - view_start) as f32 * pps);
                if z < 0.0 || a > tw {
                    return None;
                }
                let sel = self.text_sel == Some(o.id);
                let (bg, ink) = if sel { (style::text(), style::bg()) } else { (style::key(), style::text()) };
                let w = (z - a).max(4.0);
                let edge = |left: bool| {
                    let d = div().absolute().top_0().bottom_0().w(px(EDGE_PX)).cursor(gpui::CursorStyle::ResizeLeftRight);
                    if left {
                        d.left_0()
                    } else {
                        d.right_0()
                    }
                };
                Some(
                    div()
                        .absolute()
                        .left(px(a))
                        .top(px(ln.row_y(row) + 2.0))
                        .w(px(w))
                        .h(px(lanes::TITLE_ROW - 4.0))
                        .px(px(6.0))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .overflow_hidden()
                        .rounded(px(style::RADIUS_KEY))
                        .bg(bg)
                        .when(!sel, |d| d.border_1().border_color(style::edge()))
                        .cursor_grab()
                        .child(icon(Icon::Text, 11.0, ink))
                        .child(label(o.text.clone(), ink).truncate())
                        .when(w > EDGE_PX * 3.0, |d| d.child(edge(true)).child(edge(false)))
                        .into_any_element(),
                )
            })
            .collect();

        // The main track.
        let mut clips: Vec<gpui::AnyElement> = Vec::new();
        let mut dragged = None;
        let all_handles = matches!(self.tool, Tool::Trim | Tool::Speed);
        for (i, c) in tl.clips.iter().enumerate() {
            let place = self.places.get(&c.id).copied();
            let (s, len) = place.map_or((starts[i], c.len()), |p| (p.start.get() as f64, p.len.get() as f64));
            let mut x = (s - view_start) as f32 * pps;
            let w = (len as f32 * pps - 2.0).max(2.0);
            let moving = matches!(drag, Some(Drag::Move { id, moved: true, .. }) if id == c.id);
            if let Some(Drag::Move { x: mx, x0, moved: true, id }) = drag {
                if id == c.id {
                    x += mx - x0;
                }
            }
            if x + w < 0.0 || x > tw {
                continue;
            }
            let sel = self.selected == Some(c.id);
            let src = self.sources.get(c.source);
            let strip_h = lanes::VIDEO - lanes::CLIP_HEAD;
            let mut slots = Vec::new();
            if let Some(src) = src {
                let (tw_, th_) = src.thumb_dims;
                let slot_w = (strip_h * tw_ as f32 / th_.max(1) as f32).max(16.0);
                let n = (w / slot_w).ceil() as usize;
                for j in 0..n {
                    let lx = j as f32 * slot_w;
                    if x + lx + slot_w < 0.0 || x + lx > tw {
                        continue;
                    }
                    let off = ((lx + slot_w / 2.0) / pps) as f64;
                    if let Some(th) = src.thumb_at(c.source_at(off)) {
                        slots.push(img(th).absolute().left(px(lx)).top(px(lanes::CLIP_HEAD)).w(px(slot_w)).h(px(strip_h)).object_fit(ObjectFit::Cover).into_any_element());
                    }
                }
            }
            let name = src.map(|s| s.probe.name()).unwrap_or_default();
            let (head_bg, head_ink, head_ink2) = if sel { (style::text(), style::bg(), style::bg()) } else { (style::key(), style::text(), style::muted()) };
            let gid = SharedString::from(format!("clip-{}", c.id));
            let trimming = matches!(drag, Some(Drag::TrimIn { idx, .. } | Drag::TrimOut { idx, .. } | Drag::Ripple { idx, .. } | Drag::Stretch { idx, .. }) if idx == i);
            let stretch = self.tool == Tool::Speed;
            // The trim handles: brackets at the edges, shown on the selected clip, under the trim and
            // speed tools, and on hover. The speed tool's right handle is the action colour.
            let handle = |left: bool| {
                let ink = if stretch && !left { style::accent() } else { style::text() };
                let d = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(6.0))
                    .bg(ink)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.0))
                    .child(div().size(px(2.0)).rounded_full().bg(style::bg()))
                    .child(div().size(px(2.0)).rounded_full().bg(style::bg()))
                    .child(div().size(px(2.0)).rounded_full().bg(style::bg()));
                let d = if left { d.left_0().rounded_l(px(style::RADIUS)) } else { d.right_0().rounded_r(px(style::RADIUS)) };
                let always = sel || all_handles || trimming;
                if stretch && left {
                    d.invisible()
                } else if always {
                    d
                } else {
                    d.invisible().group_hover(gid.clone(), |s| s.visible())
                }
            };
            let speed = (c.speed != 1.0).then(|| format!("{}×", trim_num(c.speed)));
            let el = div()
                .id(("clip", c.id as usize))
                .group(gid.clone())
                .absolute()
                .left(px(x))
                .top_0()
                .w(px(w))
                .h(px(lanes::VIDEO))
                .rounded(px(style::RADIUS))
                .overflow_hidden()
                .bg(style::key())
                .when(self.tool == Tool::Blade, |d| d.cursor(gpui::CursorStyle::IBeam))
                .when(self.tool != Tool::Blade, |d| d.cursor_grab())
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(px(lanes::CLIP_HEAD))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .bg(head_bg)
                        .child(label(name, head_ink).flex_1().min_w_0().truncate())
                        .children(speed.map(|s| label(s, head_ink).flex_none().font_features(style::tabular())))
                        .when(w > 120.0, |d| d.child(label(view::secs_text(c.len()), head_ink2).flex_none().font_features(style::tabular()))),
                )
                .children(slots)
                .when(sel, |d| d.border_1().border_color(style::text()))
                .child(handle(true))
                .child(handle(false))
                .when(moving, |d| d.opacity(0.85))
                .into_any_element();
            if moving {
                dragged = Some(el);
            } else {
                clips.push(el);
            }
        }
        // Where a dragged clip lands.
        let drop_x = match drag {
            Some(Drag::Move { id, x, moved: true, .. }) => {
                let to = self.drop_index(id, x, pps);
                let others: Vec<(f64, f64)> = tl.clips.iter().zip(&starts).filter(|(c, _)| c.id != id).map(|(c, s)| (*s, s + c.len())).collect();
                let t = if to == 0 { others.first().map_or(0.0, |o| o.0) } else { others.get(to - 1).map_or(dur, |o| o.1) };
                Some((t - view_start) as f32 * pps)
            }
            _ => None,
        };
        let video = div()
            .absolute()
            .left_0()
            .top(px(ln.video_y))
            .w(px(tw))
            .h(px(lanes::VIDEO))
            .children(clips)
            .children(dragged)
            .children(drop_x.map(|x| div().absolute().left(px(x - 1.0)).top(px(-3.0)).w(px(2.0)).h(px(lanes::VIDEO + 6.0)).rounded(px(1.0)).bg(style::accent())));

        // The audio track: one column of dots per pitch, lit from the centre by the peak level.
        let mut cols: Vec<(f32, i32, bool)> = Vec::new();
        let muted = matches!(tl.fx.sound, Sound::Mute);
        match &tl.fx.sound {
            Sound::Replace(p) => {
                let wave = self.sound_wave.as_ref().filter(|(wp, _)| wp == p).map(|(_, w)| w.clone()).unwrap_or_default();
                let end_x = ((dur - view_start) as f32 * pps).min(tw);
                let mut x = 0.0f32.max((-(view_start as f32) * pps).max(0.0)) + 4.0;
                while x < end_x - DOT {
                    let a = self.t_of(x, pps);
                    let z = self.t_of(x + PITCH, pps);
                    cols.push((x, lit_rows(peak(&wave, a, z)), false));
                    x += PITCH;
                }
            }
            _ => {
                for (i, c) in tl.clips.iter().enumerate() {
                    let (s, len) = self.places.get(&c.id).map_or((starts[i], c.len()), |p| (p.start.get() as f64, p.len.get() as f64));
                    let x0 = (s - view_start) as f32 * pps;
                    let w = len as f32 * pps - 2.0;
                    let wave = self.sources.get(c.source).and_then(|s| s.wave.as_deref()).unwrap_or(&[]);
                    let sel = self.selected == Some(c.id);
                    let mut k = 4.0f32;
                    while k + DOT <= w - 3.0 {
                        let x = x0 + k;
                        if x >= -PITCH && x <= tw {
                            let a = c.source_at((k / pps) as f64);
                            let z = c.source_at(((k + PITCH) / pps) as f64);
                            cols.push((x, if muted { -1 } else { lit_rows(peak(wave, a, z)) }, sel));
                        }
                        k += PITCH;
                    }
                }
            }
        }
        let (on, on_sel, off) = (style::muted(), style::text(), style::dot_off());
        let audio = canvas(
            |_, _, _| {},
            move |b, (), window, _| {
                let top = b.origin.y + px((lanes::AUDIO - (ROWS as f32 - 1.0) * PITCH - DOT) / 2.0);
                for (x, lit, sel) in &cols {
                    if *x < 0.0 || *x > tw - DOT {
                        continue;
                    }
                    for r in 0..ROWS {
                        let is_on = (r - ROWS / 2).abs() <= *lit;
                        let ink = if is_on {
                            if *sel {
                                on_sel
                            } else {
                                on
                            }
                        } else {
                            off
                        };
                        let o = point(b.origin.x + px(*x), top + px(r as f32 * PITCH));
                        window.paint_quad(fill(Bounds::new(o, size(px(DOT), px(DOT))), ink).corner_radii(px(DOT / 2.0)));
                    }
                }
            },
        )
        .absolute()
        .left_0()
        .top(px(ln.audio_y))
        .w(px(tw))
        .h(px(lanes::AUDIO));

        // Over everything: the fade ramps, the marked range, the snap guide, the blade's line and the
        // playhead.
        let full_h = ln.h;
        let marks = self.marks;
        let mark_x = |t: Option<f64>| t.map(|t| (t - view_start) as f32 * pps);
        let (mi, mo) = (mark_x(marks.0), mark_x(marks.1));
        let snap_x = self.snap_hit.map(|t| (t - view_start) as f32 * pps);
        let head_x = (self.playhead - view_start) as f32 * pps;
        let blade_x = if self.tool == Tool::Blade && self.drag.is_none() { self.hover_x } else { None };
        let fades = (tl.fx.fade_in, tl.fx.fade_out);
        let fade_x = (mark_x(Some(0.0)).unwrap_or(0.0), mark_x(Some(fades.0)).unwrap_or(0.0), mark_x(Some(dur - fades.1)).unwrap_or(0.0), mark_x(Some(dur)).unwrap_or(0.0));
        let (wash, ink, hot) = (style::ink_alpha(0.08), style::text(), style::accent());
        let shade = kit::picture::fade();
        let overlay = canvas(
            move |b, _, _| seen.set(b),
            move |b, (), window, _| {
                let at = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(b.origin.x + px(x), b.origin.y + px(y)), size(px(w), px(h)));
                let clip_x = |x: f32| x.clamp(0.0, tw);
                // Fade ramps: black stepping down over the picture (in) and up again (out).
                let (f0, f1, g0, g1) = fade_x;
                let vy = ln.video_y + lanes::CLIP_HEAD;
                let vh = lanes::VIDEO - lanes::CLIP_HEAD;
                if fades.0 > 0.0 {
                    let step = (f1 - f0) / RAMP as f32;
                    for k in 0..RAMP {
                        let (a, z) = (clip_x(f0 + step * k as f32), clip_x(f0 + step * (k + 1) as f32));
                        if z > a {
                            window.paint_quad(fill(at(a, vy, z - a, vh), shade.opacity(ramp_alpha(k, RAMP))));
                        }
                    }
                }
                if fades.1 > 0.0 {
                    let step = (g1 - g0) / RAMP as f32;
                    for k in 0..RAMP {
                        let (a, z) = (clip_x(g1 - step * (k + 1) as f32), clip_x(g1 - step * k as f32));
                        if z > a {
                            window.paint_quad(fill(at(a, vy, z - a, vh), shade.opacity(ramp_alpha(k, RAMP))));
                        }
                    }
                }
                if let (Some(a), Some(z)) = (mi, mo) {
                    let (a, z) = (a.min(z).max(0.0), a.max(z).min(tw));
                    if z > a {
                        window.paint_quad(fill(at(a, lanes::RULER, z - a, full_h - lanes::RULER), wash));
                    }
                }
                // The marks: a bracket on the ruler, opening toward the range.
                for (x, inward) in [(mi, 1.0f32), (mo, -1.0)] {
                    if let Some(x) = x.filter(|x| *x >= 0.0 && *x <= tw) {
                        window.paint_quad(fill(at(x - 1.0, 2.0, 2.0, lanes::RULER - 4.0), ink));
                        let foot = if inward > 0.0 { x - 1.0 } else { x - 5.0 };
                        window.paint_quad(fill(at(foot, 2.0, 6.0, 2.0), ink));
                        window.paint_quad(fill(at(foot, lanes::RULER - 4.0, 6.0, 2.0), ink));
                    }
                }
                if let Some(x) = blade_x.filter(|x| *x >= 0.0 && *x <= tw) {
                    window.paint_quad(fill(at(x - 0.5, ln.video_y - 2.0, 1.0, lanes::VIDEO + 4.0), ink));
                }
                if let Some(x) = snap_x.filter(|x| *x >= 0.0 && *x <= tw) {
                    window.paint_quad(fill(at(x - 0.5, lanes::RULER - 2.0, 1.0, full_h - lanes::RULER + 2.0), hot));
                    window.paint_quad(fill(at(x - 3.0, lanes::RULER - 6.0, 6.0, 6.0), hot).corner_radii(px(1.0)));
                }
                if has && (0.0..=tw).contains(&head_x) {
                    window.paint_quad(fill(at(head_x - 1.0, lanes::RULER - 4.0, 2.0, full_h - lanes::RULER + 4.0), hot));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .w(px(tw))
        .h(px(full_h));

        // The playhead's flag on the ruler: its time, in the action colour.
        let flag_w = 52.0;
        let flag = (has && (0.0..=tw).contains(&head_x)).then(|| {
            div()
                .absolute()
                .left(px((head_x - flag_w / 2.0).clamp(0.0, tw - flag_w)))
                .top(px(1.0))
                .w(px(flag_w))
                .h(px(lanes::RULER - 6.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(style::RADIUS_KEY))
                .bg(style::accent())
                .child(label(view::clock_text(self.playhead), style::accent_ink()).font_features(style::tabular()))
        });
        // What the pointer is about to do: the blade's scissors, the snap's magnet.
        let blade_mark = blade_x.filter(|x| *x >= 0.0 && *x <= tw).map(|x| div().absolute().left(px(x - 7.0)).top(px(lanes::TITLE_Y + 4.0)).child(icon(Icon::Cut, 14.0, style::text())));
        // The fade handles under the fade tool.
        let fade_handles = (self.tool == Tool::Fade && has).then(|| {
            let (_, f1, g0, _) = fade_x;
            let knob = |x: f32| div().absolute().left(px(x - 5.0)).top(px(ln.video_y + lanes::CLIP_HEAD - 5.0)).size(px(10.0)).rounded_full().bg(style::accent()).border_2().border_color(style::bg());
            div().absolute().inset_0().child(knob(f1.clamp(0.0, tw))).child(knob(g0.clamp(0.0, tw)))
        });

        let lanes_el = div()
            .relative()
            .flex_none()
            .w(px(tw))
            .h(px(full_h))
            .child(well(lanes::TITLE_Y, ln.title))
            .child(well(ln.video_y, lanes::VIDEO))
            .child(well(ln.audio_y, lanes::AUDIO))
            .child(ruler)
            .children(labels)
            .children(title_blocks)
            .child(video)
            .child(audio)
            .child(overlay)
            .children(fade_handles)
            .children(blade_mark)
            .children(flag);

        kit::pane()
            .id("timeline")
            .flex_none()
            .h(px(panel_h(ln.rows)))
            .flex()
            .flex_col()
            .child(self.render_bar(cx))
            .child(
                div()
                    .px(px(INNER))
                    .pb(px(INNER - 2.0))
                    .pt(px(INNER / 2.0))
                    .flex()
                    .child(self.render_heads(cx))
                    .child(
                        div().id("lanes")
                            .overflow_hidden()
                            .child(lanes_el)
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _w, cx| this.on_down(ev, cx)))
                            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| this.on_move(ev, cx)))
                            .on_mouse_up(MouseButton::Left, cx.listener(|this, _ev, _w, cx| this.on_up(cx)))
                            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _ev, _w, cx| this.on_up(cx)))
                            .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                                if !hovered && this.hover_x.take().is_some() {
                                    cx.notify();
                                }
                            }))
                            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _w, cx| this.on_wheel(ev, cx))),
                    ),
            )
    }
}

/// i18n lookup under another name (the timeline has a `t` for times).
fn t_(key: &'static str) -> &'static str {
    t(key)
}

/// The loudest bucket of `wave` between source times `a` and `b`.
fn peak(wave: &[u8], a: f64, b: f64) -> u8 {
    if wave.is_empty() {
        return 0;
    }
    let i = ((a * media::PEAKS_PER_SEC).floor().max(0.0) as usize).min(wave.len() - 1);
    let j = ((b * media::PEAKS_PER_SEC).ceil().max(0.0) as usize).clamp(i + 1, wave.len());
    wave[i..j].iter().copied().max().unwrap_or(0)
}

/// 0.5 → "0.5", 2.0 → "2", 1.25 → "1.25".
pub fn trim_num(x: f64) -> String {
    let s = format!("{x:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ruler_steps_and_text() {
        assert_eq!(tick_step(100.0), 1.0);
        assert_eq!(tick_step(800.0), 0.1);
        assert_eq!(tick_step(2.0), 60.0);
        assert_eq!(ruler_text(65.0, false), "1:05");
        assert_eq!(ruler_text(5.5, true), "0:05.5");
    }

    #[test]
    fn waveform_columns() {
        assert_eq!(lit_rows(0), -1);
        assert_eq!(lit_rows(255), 3);
        assert_eq!(peak(&[1, 9, 3, 200], 0.0, 0.04), 9);
        assert_eq!(peak(&[1, 9, 3, 200], 0.07, 9.0), 200);
        assert_eq!(peak(&[], 0.0, 1.0), 0);
        assert_eq!(trim_num(0.5), "0.5");
        assert_eq!(trim_num(2.0), "2");
        assert_eq!(trim_num(1.25), "1.25");
    }

    #[test]
    fn fade_ramps_darken_toward_the_ends() {
        let a: Vec<f32> = (0..RAMP).map(|k| ramp_alpha(k, RAMP)).collect();
        assert!(a.windows(2).all(|w| w[0] > w[1]));
        assert!(a[0] < 0.63 && a[RAMP - 1] > 0.0);
    }

    #[test]
    fn the_panel_holds_its_lanes() {
        assert_eq!(panel_h(1), BAR_H + INNER * 1.5 + Lanes::new(1).h);
        assert!(panel_h(lanes::TITLE_ROWS_MAX) < 290.0, "the timeline leaves the viewer most of a 900 px window, even with stacked texts");
    }
}
