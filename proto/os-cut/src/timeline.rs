//! The timeline panel: a ruler, the main track (each clip a filmstrip of its thumbnails), the audio
//! track (the waveform in dots, the dot-matrix language of the OS) and the playhead in the action
//! orange. Pointer work: scrub on the ruler or an empty track, drag a clip's edge to trim it (ripple),
//! drag a clip to move it, click to select; the wheel pans, Ctrl + wheel zooms at the pointer.
use super::*;
use gpui::{canvas, div, fill, img, point, size, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Rgba, ScrollDelta, ScrollEvent, SharedString, StyledImage};
use os_ui::icons::{icon, Icon};
use os_ui::style;

pub const RULER_H: f32 = 22.0;
pub const VIDEO_H: f32 = 64.0;
pub const AUDIO_H: f32 = 40.0;
pub const GAP: f32 = 6.0;
pub const GUTTER: f32 = 30.0;
pub const INNER: f32 = 12.0;
/// The whole panel's height.
pub const PANEL_H: f32 = INNER * 2.0 + RULER_H + GAP + VIDEO_H + GAP + AUDIO_H;
/// How near a clip's edge a press trims it.
const EDGE_PX: f32 = 7.0;
/// Waveform dots: size, pitch, rows.
const DOT: f32 = 3.0;
const PITCH: f32 = 5.0;
const ROWS: i32 = 7;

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

/// The labelled tick step: the first that leaves at least 64 px between labels.
fn tick_step(pps: f32) -> f64 {
    const STEPS: [f64; 14] = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0];
    STEPS.into_iter().find(|s| *s as f32 * pps >= 64.0).unwrap_or(3600.0)
}

/// Lit rows of a waveform column, from the centre out.
fn lit_rows(level: u8) -> i32 {
    if level < 10 {
        -1
    } else {
        ((level as f32 / 255.0) * (ROWS as f32 / 2.0)).round().min((ROWS / 2) as f32) as i32
    }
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

    /// Snaps a time to the targets within reach (and notes where, for the guide line).
    fn snapped(&mut self, t: f64, with_playhead: bool) -> f64 {
        if !self.snapping {
            self.snap_hit = None;
            return t;
        }
        let pps = self.pps(self.track_w) as f64;
        let s = model::snap(t, &self.snap_targets(with_playhead), SNAP_PX as f64 / pps);
        self.snap_hit = (s != t).then_some(s);
        s
    }

    fn on_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        let (x, y) = self.local(ev.position);
        if x < 0.0 {
            return;
        }
        self.stop(cx);
        let pps = self.pps(self.track_w);
        let t = self.t_of(x, pps);
        let video = (RULER_H + GAP..RULER_H + GAP + VIDEO_H).contains(&y);
        if video {
            let starts = self.tl().starts();
            let clips = self.tl().clips.clone();
            for (i, (c, s)) in clips.iter().zip(&starts).enumerate() {
                let (x0, x1) = (self.x_of(*s, pps), self.x_of(s + c.len(), pps));
                if x < x0 - 1.0 || x > x1 + 1.0 {
                    continue;
                }
                let id = c.id;
                self.selected = Some(id);
                self.drag = Some(if x - x0 <= EDGE_PX && x1 - x0 > EDGE_PX * 3.0 {
                    self.doc.begin();
                    Drag::TrimIn { idx: i, x0: x, orig: c.src_in }
                } else if x1 - x <= EDGE_PX {
                    self.doc.begin();
                    Drag::TrimOut { idx: i, x0: x, orig: c.src_out }
                } else {
                    Drag::Move { id, x0: x, x, moved: false }
                });
                cx.notify();
                return;
            }
        }
        self.drag = Some(Drag::Scrub);
        let t = self.snapped(t, false);
        self.seek(t, true, cx);
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.on_up(cx);
            return;
        }
        let (x, _) = self.local(ev.position);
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
            Drag::Move { id, x0, moved, .. } => {
                self.drag = Some(Drag::Move { id, x0, x, moved: moved || (x - x0).abs() > 4.0 });
                cx.notify();
            }
        }
    }

    pub fn on_up(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        self.snap_hit = None;
        match drag {
            Drag::Scrub => self.seek(self.playhead, false, cx),
            Drag::TrimIn { .. } | Drag::TrimOut { .. } => {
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

    pub fn render_timeline(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let tw = self.track_w;
        let pps = self.pps(tw);
        let tl = self.tl().clone();
        let starts = tl.starts();
        let dur = tl.duration();
        let seen = self.timeline_bounds.clone();
        let drag = self.drag;

        // The ruler: dots for the ticks, labels under the larger ones.
        let step = tick_step(pps);
        let minor = if step * (pps as f64) >= 160.0 {
            step / 10.0
        } else if step * (pps as f64) >= 80.0 {
            step / 5.0
        } else {
            step / 2.0
        };
        let span = (tw / pps.max(0.0001)) as f64;
        let first = (self.view_start / minor).floor() as i64;
        let last = ((self.view_start + span) / minor).ceil() as i64;
        let view_start = self.view_start;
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
            if major && x >= 0.0 && x < tw - 24.0 {
                labels.push(label(ruler_text(t, step < 1.0), style::faint()).absolute().left(px(x + 4.0)).top(px(4.0)));
            }
        }
        let (tick_on, tick_off) = (style::muted(), style::faint());
        let title_band = tl.fx.title.as_ref().map(|t| ((t.start - view_start) as f32 * pps, ((t.start + t.duration).min(dur) - view_start) as f32 * pps));
        let band_ink = style::muted();
        let ruler = canvas(
            |_, _, _| {},
            move |b, (), window, _| {
                let y = b.origin.y + px(RULER_H - 4.0);
                for (x, major) in &ticks {
                    if *x < 0.0 || *x > tw {
                        continue;
                    }
                    let d = if *major { 3.0 } else { 2.0 };
                    let o = point(b.origin.x + px(x - d / 2.0), y - px(d / 2.0));
                    window.paint_quad(fill(Bounds::new(o, size(px(d), px(d))), if *major { tick_on } else { tick_off }).corner_radii(px(d / 2.0)));
                }
                if let Some((a, z)) = title_band {
                    let (a, z) = (a.max(0.0), z.min(tw));
                    if z > a {
                        window.paint_quad(fill(Bounds::new(point(b.origin.x + px(a), b.origin.y + px(RULER_H - 1.5)), size(px(z - a), px(1.5))), band_ink));
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .w(px(tw))
        .h(px(RULER_H));

        // The main track.
        let mut clips: Vec<gpui::AnyElement> = Vec::new();
        let mut dragged = None;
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
            let mut slots = Vec::new();
            if let Some(src) = src {
                let (tw_, th_) = src.thumb_dims;
                let slot_w = (VIDEO_H * tw_ as f32 / th_.max(1) as f32).max(16.0);
                let n = (w / slot_w).ceil() as usize;
                for j in 0..n {
                    let lx = j as f32 * slot_w;
                    if x + lx + slot_w < 0.0 || x + lx > tw {
                        continue;
                    }
                    let off = ((lx + slot_w / 2.0) / pps) as f64;
                    if let Some(th) = src.thumb_at(c.source_at(off)) {
                        slots.push(img(th).absolute().left(px(lx)).top_0().w(px(slot_w)).h(px(VIDEO_H)).object_fit(ObjectFit::Cover).into_any_element());
                    }
                }
            }
            let gid = SharedString::from(format!("clip-{}", c.id));
            let edge = |left: bool| {
                let d = div().absolute().top(px(6.0)).bottom(px(6.0)).w(px(3.0)).rounded(px(2.0)).bg(style::text()).invisible().group_hover(gid.clone(), |s| s.visible());
                if left {
                    d.left(px(3.0))
                } else {
                    d.right(px(3.0))
                }
            };
            let trimming = matches!(drag, Some(Drag::TrimIn { idx, .. } | Drag::TrimOut { idx, .. }) if idx == i);
            let el = div()
                .id(("clip", c.id as usize))
                .group(gid.clone())
                .absolute()
                .left(px(x))
                .top_0()
                .w(px(w))
                .h(px(VIDEO_H))
                .rounded(px(style::RADIUS))
                .overflow_hidden()
                .bg(style::key())
                .cursor_grab()
                .children(slots)
                .when(sel, |d| d.border_2().border_color(style::text()))
                .when(c.speed != 1.0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(4.0))
                            .left(px(4.0))
                            .h(px(16.0))
                            .px(px(5.0))
                            .flex()
                            .items_center()
                            .rounded(px(style::RADIUS_KEY))
                            .bg(style::tile())
                            .child(label(format!("{}×", trim_num(c.speed)), style::text())),
                    )
                })
                .child(edge(true).when(trimming, |d| d.visible()))
                .child(edge(false).when(trimming, |d| d.visible()))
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
                // Between the other clips where they stand now.
                let others: Vec<(f64, f64)> = tl.clips.iter().zip(&starts).filter(|(c, _)| c.id != id).map(|(c, s)| (*s, s + c.len())).collect();
                let t = if to == 0 { others.first().map_or(0.0, |o| o.0) } else { others.get(to - 1).map_or(dur, |o| o.1) };
                Some((t - view_start) as f32 * pps)
            }
            _ => None,
        };
        let video = div()
            .absolute()
            .left_0()
            .top(px(RULER_H + GAP))
            .w(px(tw))
            .h(px(VIDEO_H))
            .children(clips)
            .children(dragged)
            .children(drop_x.map(|x| div().absolute().left(px(x - 1.0)).top(px(-3.0)).w(px(2.0)).h(px(VIDEO_H + 6.0)).rounded(px(1.0)).bg(style::text())));

        // The audio track: one column of dots per pitch, lit from the centre by the peak level.
        let mut cols: Vec<(f32, i32, bool)> = Vec::new();
        let muted = matches!(tl.fx.sound, Sound::Mute);
        match &tl.fx.sound {
            Sound::Replace(p) => {
                let wave = self.sound_wave.as_ref().filter(|(wp, _)| wp == p).map(|(_, w)| w.clone()).unwrap_or_default();
                let end_x = ((dur - view_start) as f32 * pps).min(tw);
                let mut x = 0.0f32.max((-(view_start as f32) * pps).max(0.0));
                while x < end_x {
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
                    let mut k = 0.0f32;
                    while k + DOT <= w {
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
        let (on, on_sel, off) = (style::muted(), style::text(), style::dot_off_tile());
        let audio = canvas(
            |_, _, _| {},
            move |b, (), window, _| {
                let top = b.origin.y + px((AUDIO_H - (ROWS as f32 - 1.0) * PITCH - DOT) / 2.0);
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
        .top(px(RULER_H + GAP + VIDEO_H + GAP))
        .w(px(tw))
        .h(px(AUDIO_H));

        // Over everything: the marked range, the snap guide and the playhead.
        let full_h = RULER_H + GAP + VIDEO_H + GAP + AUDIO_H;
        let marks = self.marks;
        let mark_x = |t: Option<f64>| t.map(|t| (t - view_start) as f32 * pps);
        let (mi, mo) = (mark_x(marks.0), mark_x(marks.1));
        let snap_x = self.snap_hit.map(|t| (t - view_start) as f32 * pps);
        let head_x = (self.playhead - view_start) as f32 * pps;
        let (wash, ink, hot) = (style::ink_alpha(0.07), style::text(), style::accent());
        let has = !tl.clips.is_empty();
        let overlay = canvas(
            move |b, _, _| seen.set(b),
            move |b, (), window, _| {
                let at = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(b.origin.x + px(x), b.origin.y + px(y)), size(px(w), px(h)));
                if let (Some(a), Some(z)) = (mi, mo) {
                    let (a, z) = (a.min(z).max(0.0), a.max(z).min(tw));
                    if z > a {
                        window.paint_quad(fill(at(a, 0.0, z - a, full_h), wash));
                    }
                }
                // The marks: a bracket on the ruler, opening toward the range.
                for (x, inward) in [(mi, 1.0f32), (mo, -1.0)] {
                    if let Some(x) = x.filter(|x| *x >= 0.0 && *x <= tw) {
                        window.paint_quad(fill(at(x - 1.0, 2.0, 2.0, RULER_H - 4.0), ink));
                        let foot = if inward > 0.0 { x } else { x - 6.0 };
                        window.paint_quad(fill(at(foot, 2.0, 6.0, 2.0), ink));
                        window.paint_quad(fill(at(foot, RULER_H - 4.0, 6.0, 2.0), ink));
                    }
                }
                if let Some(x) = snap_x.filter(|x| *x >= 0.0 && *x <= tw) {
                    window.paint_quad(fill(at(x - 0.5, 0.0, 1.0, full_h), ink));
                }
                if has && (0.0..=tw).contains(&head_x) {
                    window.paint_quad(fill(at(head_x - 1.0, 0.0, 2.0, full_h), hot));
                    window.paint_quad(fill(at(head_x - 5.0, 0.0, 10.0, 8.0), hot).corner_radii(px(2.0)));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .w(px(tw))
        .h(px(full_h));

        let gutter_icon = |ic: Icon, top: f32, h: f32| {
            div().absolute().left(px(INNER)).top(px(INNER + top)).w(px(GUTTER - 8.0)).h(px(h)).flex().items_center().justify_center().child(icon(ic, 14.0, style::faint()))
        };
        let sound_icon = match &tl.fx.sound {
            Sound::Keep => Icon::Volume,
            Sound::Mute => Icon::VolumeOff,
            Sound::Replace(_) => Icon::Music,
        };
        div()
            .id("timeline")
            .relative()
            .flex_none()
            .h(px(PANEL_H))
            .rounded(px(style::RADIUS_PANEL))
            .bg(style::tile())
            .overflow_hidden()
            .child(gutter_icon(Icon::Film, RULER_H + GAP, VIDEO_H))
            .child(gutter_icon(sound_icon, RULER_H + GAP + VIDEO_H + GAP, AUDIO_H))
            .child(div().absolute().left(px(INNER + GUTTER)).top(px(INNER)).w(px(tw)).h(px(full_h)).overflow_hidden().child(ruler).children(labels).child(video).child(audio).child(overlay))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _w, cx| this.on_down(ev, cx)))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _w, cx| this.on_move(ev, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _ev, _w, cx| this.on_up(cx)))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _w, cx| this.on_wheel(ev, cx)))
    }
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
        assert_eq!(tick_step(700.0), 0.1);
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
}
