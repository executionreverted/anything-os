//! The texts over the picture, as the editor handles them: adding one (the T key, the inspector's
//! key, a press on the viewer with the text tool), selecting, editing in place, dragging with snap
//! guides, scaling by a corner, nudging, copying and deleting. Every change is one undo step; adding
//! a text and typing its words is one step too (a gesture from the add until the typing ends).
use super::*;
use crate::model::{clean_text, snap_box, Overlay};
use crate::tools::{new_text_spot, new_text_time, nudge_step};
use gpui::{point, MouseDownEvent, Point};

/// How near a corner of the selected text's frame a press grabs it to scale (px).
const HANDLE_REACH: f32 = 8.0;
/// The frame around a text without a plate sits this far out (px).
pub const FRAME_GAP: f32 = 4.0;

impl Cut {
    /// The text tool, and a new text at the playhead (T, the rail's key).
    pub fn text_tool(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_tool(Tool::Title, cx);
        self.add_text(window, cx);
    }

    /// A new text in the lower third (above texts already there), at the playhead.
    pub fn add_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ph = self.playhead;
        let taken: Vec<(f64, f64)> = self.tl().fx.texts.iter().filter(|o| o.shows_at(ph)).map(|o| (o.x, o.y)).collect();
        let (x, y) = new_text_spot(&taken);
        self.add_text_at(x, y, window, cx);
    }

    /// A new text with its anchor at (x, y) of the picture, at the playhead, straight into editing
    /// with its words selected to type over.
    pub fn add_text_at(&mut self, x: f64, y: f64, window: &mut Window, cx: &mut Context<Self>) {
        if self.tl().clips.is_empty() {
            return;
        }
        self.commit_inline(window, cx);
        self.stop(cx);
        let dur = self.tl().duration();
        let clip_end = self.tl().locate(self.playhead).map_or(dur, |(i, _)| self.tl().starts()[i] + self.tl().clips[i].len());
        let (start, len) = new_text_time(self.playhead, dur, clip_end);
        // One gesture from here to the end of the typing: one undo step.
        self.doc.begin();
        let id = self.doc.tl.add_text(Overlay::new(t("text_default"), start, len, x, y));
        self.fresh = Some(id);
        self.select_text(Some(id), cx);
        self.seek_into(id, cx);
        self.open_inline(id, window, cx);
    }

    /// Edits a text in place on the viewer.
    pub fn begin_inline(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing == Some(id) {
            return;
        }
        self.commit_inline(window, cx);
        if self.tl().text(id).is_none() {
            return;
        }
        self.stop(cx);
        self.select_text(Some(id), cx);
        self.seek_into(id, cx);
        self.doc.begin();
        self.open_inline(id, window, cx);
    }

    fn open_inline(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.tl().text(id).map(|o| o.text.clone()).unwrap_or_default();
        self.editing = Some(id);
        let n = text.len();
        self.inline.update(cx, |i, cx| {
            i.set_text(text, window, cx);
            i.select_range(0..n, window, cx);
        });
        window.focus(&self.inline.focus_handle(cx), cx);
        cx.notify();
    }

    /// Ends editing in place (Enter, Esc, a press elsewhere): a text left without words goes.
    pub fn commit_inline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing.take() else {
            return;
        };
        self.fresh = None;
        if self.tl().text(id).is_some_and(|o| o.text.trim().is_empty()) {
            self.doc.tl.remove_text(id);
        }
        self.doc.end();
        self.forget_gone_texts();
        if self.inline.focus_handle(cx).is_focused(window) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// The inspector's field lets go: its typing is one step; a text left without words goes.
    pub fn end_field(&mut self, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            return;
        }
        if let Some(id) = self.text_sel {
            if self.tl().text(id).is_some_and(|o| o.text.trim().is_empty()) {
                self.doc.tl.remove_text(id);
            }
        }
        self.doc.end();
        self.forget_gone_texts();
        cx.notify();
    }

    /// Typing: the words follow the field (inside the typing's gesture).
    pub fn type_words(&mut self, id: u64, text: String, cx: &mut Context<Self>) {
        let words = clean_text(&text);
        if self.tl().text(id).is_none_or(|o| o.text == words) {
            return;
        }
        if !self.doc.in_gesture() {
            self.doc.begin();
        }
        self.doc.tl.edit_text(id, |o| o.text = words);
        cx.notify();
    }

    /// Selects a text (and no clip), or none.
    pub fn select_text(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        self.text_sel = id;
        if id.is_some() {
            self.selected = None;
        }
        cx.notify();
    }

    /// Moves the playhead into a text's time when it is not there already (past its fade in).
    pub fn seek_into(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(o) = self.tl().text(id).cloned() else {
            return;
        };
        if !o.shows_at(self.playhead) {
            self.seek(o.start + o.fade_in.min(o.duration / 2.0), false, cx);
        }
    }

    /// The previous (−1) or next (+1) text by start time, selected and shown.
    /// The texts in the order they show (by start, then by when they were added): the order the
    /// inspector counts them in and previous/next walks.
    pub fn text_order(&self) -> Vec<&Overlay> {
        let mut order: Vec<&Overlay> = self.tl().fx.texts.iter().collect();
        order.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.id.cmp(&b.id)));
        order
    }

    pub fn step_text(&mut self, d: i32, cx: &mut Context<Self>) {
        let order = self.text_order();
        if order.is_empty() {
            return;
        }
        let at = self.text_sel.and_then(|id| order.iter().position(|o| o.id == id));
        let next = match at {
            Some(i) => (i as i32 + d).rem_euclid(order.len() as i32) as usize,
            None if d < 0 => order.len() - 1,
            None => 0,
        };
        let id = order[next].id;
        self.select_text(Some(id), cx);
        self.seek_into(id, cx);
    }

    pub fn delete_text(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.editing == Some(id) {
            self.editing = None;
            self.fresh = None;
        }
        self.edit(|tl| tl.remove_text(id), cx);
        self.text_sel = None;
        cx.notify();
    }

    pub fn duplicate_text(&mut self, id: u64, cx: &mut Context<Self>) {
        let mut copy = None;
        self.edit(
            |tl| {
                copy = tl.duplicate_text(id);
                copy.is_some()
            },
            cx,
        );
        if copy.is_some() {
            self.select_text(copy, cx);
        }
    }

    /// An arrow key: a pixel of the picture on the viewer, ten with Shift.
    pub fn nudge_text(&mut self, id: u64, key: &str, shift: bool, cx: &mut Context<Self>) {
        let r = self.picture.get();
        let (sx, sy) = (nudge_step(shift, f32::from(r.size.width)), nudge_step(shift, f32::from(r.size.height)));
        let (dx, dy) = match key {
            "left" => (-sx, 0.0),
            "right" => (sx, 0.0),
            "up" => (0.0, -sy),
            _ => (0.0, sy),
        };
        self.edit(
            |tl| {
                let Some(o) = tl.text(id) else { return false };
                let (x, y) = (o.x + dx, o.y + dy);
                tl.move_text(id, x, y)
            },
            cx,
        );
    }

    /// Changes the selected text (one undo step).
    pub fn set_text_prop(&mut self, f: impl FnOnce(&mut Overlay), cx: &mut Context<Self>) {
        if let Some(id) = self.text_sel {
            self.edit(|tl| tl.edit_text(id, f), cx);
        }
    }

    /// The selected text starts at the playhead, keeping its length.
    pub fn text_here(&mut self, cx: &mut Context<Self>) {
        let at = self.playhead;
        self.set_text_prop(|o| o.start = at, cx);
    }

    // ------------------------------------------------------------------ on the viewer

    /// A point on the viewer as shares of the picture, kept on it.
    fn share_at(&self, p: Point<Pixels>) -> (f64, f64) {
        let r = self.picture.get();
        let w = f32::from(r.size.width).max(1.0);
        let h = f32::from(r.size.height).max(1.0);
        (((f32::from(p.x - r.origin.x)) / w).clamp(0.0, 1.0) as f64, ((f32::from(p.y - r.origin.y)) / h).clamp(0.0, 1.0) as f64)
    }

    /// How far the frame around a text sits from its words on the viewer: its plate's padding, else
    /// a small gap.
    pub fn frame_gap(&self, o: &Overlay) -> f32 {
        let r = self.picture.get();
        if o.plate {
            o.place(f32::from(r.size.width) as f64, f32::from(r.size.height) as f64).pad as f32
        } else {
            FRAME_GAP
        }
    }

    /// A text's frame on the viewer (its words and the gap around them), as last painted.
    pub fn text_frame(&self, id: u64) -> Option<Bounds<Pixels>> {
        let o = self.tl().text(id)?;
        let b = *self.text_boxes.borrow().get(&id)?;
        let g = px(self.frame_gap(o));
        Some(Bounds::new(point(b.origin.x - g, b.origin.y - g), gpui::size(b.size.width + g * 2.0, b.size.height + g * 2.0)))
    }

    /// The text under a point on the viewer, the one drawn on top first.
    fn text_hit(&self, p: Point<Pixels>) -> Option<u64> {
        self.tl().fx.texts.iter().rev().map(|o| o.id).find(|id| self.text_frame(*id).is_some_and(|b| b.contains(&p)))
    }

    /// A press on the viewer, by tool: the text tool adds a text there (or edits the one pressed);
    /// otherwise a text is selected and dragged (twice: edited), a corner of the selected one scales
    /// it, and a press on the picture plays or pauses (or first lets go of the selected text).
    pub fn on_stage_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.tl().clips.is_empty() {
            return;
        }
        let p = ev.position;
        if let Some(id) = self.editing {
            // The field's own press (the caret, a selection).
            if self.text_frame(id).is_some_and(|b| b.contains(&p)) {
                return;
            }
            // A new text not typed into yet goes where the text tool is pressed instead.
            if self.tool == Tool::Title && self.fresh == Some(id) {
                let (x, y) = self.share_at(p);
                self.doc.tl.move_text(id, x, y);
                window.focus(&self.inline.focus_handle(cx), cx);
                cx.notify();
                return;
            }
            self.commit_inline(window, cx);
        }
        // A corner of the selected text's frame: scale it about its middle.
        if let Some((id, b)) = self.text_sel.and_then(|id| self.text_frame(id).map(|b| (id, b))) {
            let corners = [(b.left(), b.top()), (b.right(), b.top()), (b.left(), b.bottom()), (b.right(), b.bottom())];
            if corners.iter().any(|(x, y)| f32::from(p.x - *x).abs() <= HANDLE_REACH && f32::from(p.y - *y).abs() <= HANDLE_REACH) {
                let c = b.center();
                let centre = (f32::from(c.x), f32::from(c.y));
                let d0 = (f32::from(p.x) - centre.0).hypot(f32::from(p.y) - centre.1).max(1.0);
                let size0 = self.tl().text(id).map_or(model::TEXT_SIZE, |o| o.size);
                self.stop(cx);
                self.doc.begin();
                self.drag = Some(Drag::ViewScale { id, centre, d0, size0 });
                cx.notify();
                return;
            }
        }
        let hit = self.text_hit(p);
        match (self.tool, hit) {
            (Tool::Title, Some(id)) => self.begin_inline(id, window, cx),
            (Tool::Title, None) => {
                let (x, y) = self.share_at(p);
                self.add_text_at(x, y, window, cx);
            }
            (_, Some(id)) => {
                self.stop(cx);
                self.select_text(Some(id), cx);
                if ev.click_count >= 2 {
                    self.begin_inline(id, window, cx);
                    return;
                }
                let r = self.picture.get();
                let (w, h) = (f32::from(r.size.width).max(1.0) as f64, f32::from(r.size.height).max(1.0) as f64);
                let Some(b) = self.text_boxes.borrow().get(&id).copied() else {
                    return;
                };
                let box0 = [f32::from(b.origin.x - r.origin.x) as f64 / w, f32::from(b.origin.y - r.origin.y) as f64 / h, f32::from(b.size.width) as f64 / w, f32::from(b.size.height) as f64 / h];
                let pos0 = self.tl().text(id).map_or((0.5, 0.5), |o| (o.x, o.y));
                self.doc.begin();
                self.drag = Some(Drag::ViewMove { id, p0: (f32::from(p.x), f32::from(p.y)), pos0, box0, moved: false });
            }
            (_, None) if self.text_sel.is_some() => self.select_text(None, cx),
            (_, None) => self.toggle_play(cx),
        }
    }

    /// The pointer moves while a text is dragged or scaled on the viewer.
    pub fn on_view_drag(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        match self.drag {
            Some(Drag::ViewMove { id, p0, pos0, box0, moved }) => {
                let (dxp, dyp) = (f32::from(p.x) - p0.0, f32::from(p.y) - p0.1);
                if !moved && dxp.abs() < 3.0 && dyp.abs() < 3.0 {
                    return;
                }
                let r = self.picture.get();
                let (w, h) = (f32::from(r.size.width).max(1.0) as f64, f32::from(r.size.height).max(1.0) as f64);
                let (mut dx, mut dy) = (dxp as f64 / w, dyp as f64 / h);
                self.guides = (None, None);
                if self.snapping {
                    let s = snap_box([box0[0] + dx, box0[1] + dy, box0[2], box0[3]], (SNAP_PX as f64 / w, SNAP_PX as f64 / h));
                    dx += s.dx;
                    dy += s.dy;
                    self.guides = (s.gx, s.gy);
                }
                self.doc.tl.move_text(id, pos0.0 + dx, pos0.1 + dy);
                self.drag = Some(Drag::ViewMove { id, p0, pos0, box0, moved: true });
                cx.notify();
            }
            Some(Drag::ViewScale { id, centre, d0, size0 }) => {
                let d = (f32::from(p.x) - centre.0).hypot(f32::from(p.y) - centre.1);
                self.doc.tl.scale_text(id, size0 * (d / d0) as f64);
                cx.notify();
            }
            _ => {}
        }
    }

    /// The press ends: a drag on the viewer is one undo step.
    pub fn end_view_drag(&mut self, cx: &mut Context<Self>) {
        if matches!(self.drag, Some(Drag::ViewMove { .. } | Drag::ViewScale { .. })) {
            self.drag = None;
            self.guides = (None, None);
            self.doc.end();
            cx.notify();
        }
    }

    /// The fields' text follows the selected text when they are not being typed in.
    pub fn refresh_title_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text_sel.and_then(|id| self.tl().text(id)).map(|o| o.text.clone()).unwrap_or_default();
        if self.title_input.read(cx).text() != text {
            self.title_input.update(cx, |i, cx| i.set_text(text, window, cx));
        }
    }

    /// The field on the viewer takes the edited text's look (its size on the picture, ink, weight).
    pub fn style_inline(&mut self, cx: &mut Context<Self>) {
        let Some(o) = self.editing.and_then(|id| self.tl().text(id)).cloned() else {
            return;
        };
        let r = self.picture.get();
        let font = o.place(f32::from(r.size.width) as f64, f32::from(r.size.height) as f64).font as f32;
        let font = font.max(6.0);
        let ink = gpui::rgb(o.ink.rgb());
        let weight = view::font_weight(o.weight);
        self.inline.update(cx, |i, cx| i.set_look(os_ui::style::sans(), font, font * view::TEXT_LINE, Some(ink), weight, cx));
    }
}
