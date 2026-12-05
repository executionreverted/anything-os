//! Drawing the editor: the header, the stage (the picture with the crop, fade and title previews),
//! the inspector (speed, frame, fades, title, sound), the transport row, the export sheet, the ask
//! bar and the status line. The timeline panel is timeline.rs.
use super::*;
use crate::timeline::{trim_num, GUTTER, INNER, PANEL_H};
use gpui::{div, img, ExternalPaths, ObjectFit, Rgba, SharedString, StyledImage};
use os_ui::icons::{icon, tip_keys, Icon};
use os_ui::{chrome, dotmatrix, style};

pub const HEADER_H: f32 = 48.0;
pub const STATUS_H: f32 = 30.0;
pub const PAD: f32 = 12.0;
pub const INSPECTOR_W: f32 = 268.0;
pub const TRANSPORT_H: f32 = 40.0;
/// The picture's margin inside the stage.
const STAGE_INSET: f32 = 14.0;
const SHEET_W: f32 = 340.0;

pub fn label(text: impl Into<SharedString>, color: Rgba) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(color).child(text.into())
}

/// "0:06.00"-style duration for lines of text.
pub fn clock_text(t: f64) -> String {
    let t = if t > 0.0 { t } else { 0.0 };
    let m = (t / 60.0).floor() as u64;
    format!("{m}:{:05.2}", t - m as f64 * 60.0)
}

/// The timecode readout, "MM:SS.FF" (FF: the frame within the second).
pub fn timecode(t: f64, fps: f64) -> String {
    let t = t.max(0.0);
    let whole = t.floor();
    let frame = ((t - whole) * fps).floor() as u64;
    let m = (whole / 60.0).floor() as u64;
    format!("{m:02}:{:02}.{frame:02}", whole as u64 % 60)
}

/// An icon key (os-view's and os-monitor's header key).
fn key(id: &'static str, ic: Icon, tip_key: &'static str, keys: &'static str, enabled: bool, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(30.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(9.0))
        .when(on, |d| d.bg(style::key()))
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(style::key_hover())))
        .tooltip(tip_keys(t(tip_key), keys))
        .child(icon(
            ic,
            16.0,
            if !enabled {
                style::faint()
            } else if on {
                style::text()
            } else {
                style::muted()
            },
        ))
}

/// A destructive icon key: red only while hovered.
fn danger_key(id: &'static str, ic: Icon, tip_key: &'static str, keys: &'static str, enabled: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(30.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(9.0))
        .group(id)
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(style::key_hover())))
        .tooltip(tip_keys(t(tip_key), keys))
        .child(icon(ic, 16.0, if enabled { style::muted() } else { style::faint() }).when(enabled, |i| i.group_hover(id, |s| s.text_color(style::red()))))
    // red: DESTRUCTIVE, only while hovered
}

/// Settings' segmented strip, sized for the inspector: segments share the width.
fn segmented() -> gpui::Div {
    div().flex().gap(px(4.0)).p(px(4.0)).rounded(px(12.0)).bg(style::bg()).border_1().border_color(style::edge())
}

fn segment(id: impl Into<gpui::ElementId>, text: impl Into<SharedString>, on: bool, enabled: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .flex_1()
        .min_w_0()
        .h(px(24.0))
        .px(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .font_family(style::mono())
        .text_size(px(11.0))
        .when(on, |d| d.bg(style::text()).text_color(style::bg()))
        .when(!on && enabled, |d| d.cursor_pointer().text_color(style::muted()).hover(|s| s.bg(style::key()).text_color(style::text())))
        .when(!on && !enabled, |d| d.text_color(style::faint()))
        .child(text.into())
}

/// An inspector module: os-monitor's module (tile, panel radius, an icon and a label).
fn module(ic: Icon, title: &'static str, value: Option<String>) -> gpui::Div {
    module_with(ic, title, value.map(|v| label(v, style::text()).font_features(style::tabular()).into_any_element()))
}

/// A module whose header carries its controls on the right.
fn module_with(ic: Icon, title: &'static str, right: Option<gpui::AnyElement>) -> gpui::Div {
    div()
        .flex_none()
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .rounded(px(style::RADIUS_PANEL))
        .bg(style::tile())
        .child(div().flex().items_center().gap(px(6.0)).child(icon(ic, 14.0, style::muted())).child(label(t(title), style::muted())).child(div().flex_1()).children(right))
}

impl Cut {
    /// The stage's size this frame (laid out by hand, so the crop mask can match the picture).
    fn stage_size(window: &Window) -> (f32, f32) {
        let vp = window.viewport_size();
        let w = f32::from(vp.width) - PAD * 3.0 - INSPECTOR_W;
        let h = f32::from(vp.height) - HEADER_H - STATUS_H - PAD * 4.0 - TRANSPORT_H - PANEL_H;
        (w.max(80.0), h.max(60.0))
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has = !self.tl().clips.is_empty();
        let first = self.tl().clips.first().and_then(|c| self.sources.get(c.source));
        let name = first.map(|s| s.probe.name()).unwrap_or_default();
        let more = self.sources.len().saturating_sub(1);
        let info = first.and_then(|s| s.probe.video.as_ref().map(|v| (v.display(), v.fps()))).map(|((w, h), fps)| format!("{w}×{h} · {} fps", trim_num(fps)));
        div()
            .h(px(HEADER_H))
            .flex_none()
            .px(px(PAD + 4.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .border_b_1()
            .border_color(style::edge())
            .child(dotmatrix::dot_icon(dotmatrix::CUT, 2.0, style::text(), style::dot_off()))
            .child(div().ml(px(8.0)).font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(t("title")))
            .child(
                div()
                    .ml(px(10.0))
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(label(name, style::muted()).min_w_0().truncate())
                    // The other clips: an icon and a number.
                    .when(more > 0, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .h(px(22.0))
                                .px(px(8.0))
                                .rounded(px(style::RADIUS))
                                .bg(style::key())
                                .child(icon(Icon::Film, 12.0, style::muted()))
                                .child(label(format!("+{more}"), style::muted()).font_features(style::tabular())),
                        )
                    })
                    .children(info.map(|i| label(i, style::faint()).flex_none())),
            )
            .child(key("c-add", Icon::Plus, "add", "CTRL O", true, false).on_click(cx.listener(|this, _e, _w, cx| this.prompt_open(cx))))
            .child(div().w(px(6.0)))
            .child(key("c-undo", Icon::Undo, "undo", "CTRL Z", self.doc.can_undo(), false).on_click(cx.listener(|this, _e, w, cx| this.undo(w, cx))))
            .child(key("c-redo", Icon::Redo, "redo", "CTRL SHIFT Z", self.doc.can_redo(), false).on_click(cx.listener(|this, _e, w, cx| this.redo(w, cx))))
            .child(div().w(px(6.0)))
            .child(
                // The agent's key: its icon in the agent blue.
                div()
                    .id("c-ask")
                    .flex_none()
                    .size(px(30.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.0))
                    .when(has, |d| d.cursor_pointer().hover(|s| s.bg(style::key_hover())))
                    .tooltip(tip_keys(t("ask"), "A"))
                    .child(icon(Icon::Sparkles, 16.0, if has { style::agent() } else { style::faint() }))
                    .on_click(cx.listener(|this, _e, w, cx| this.begin_ask(w, cx))),
            )
            .child(key("c-export", Icon::Download, "export", "E", has, self.sheet).on_click(cx.listener(|this, _e, _w, cx| this.toggle_sheet(cx))))
            .child(div().flex_none().w(px(6.0)))
            .child(chrome::window_controls())
    }

    fn render_stage(&self, (sw, sh): (f32, f32), cx: &mut Context<Self>) -> impl IntoElement {
        let tl = self.tl();
        let body: gpui::AnyElement = match &self.shown {
            _ if tl.clips.is_empty() && self.loading > 0 => div().size_full().flex().items_center().justify_center().child(icon(Icon::Loader, 20.0, style::faint())).into_any_element(),
            _ if tl.clips.is_empty() => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(14.0))
                .child(dotmatrix::dot_icon(dotmatrix::CUT, 5.0, style::muted(), style::dot_off()))
                .child(div().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(t("empty")))
                .child(label(t("empty_hint"), style::faint()))
                .into_any_element(),
            None => div().size_full().flex().items_center().justify_center().child(icon(Icon::Loader, 20.0, style::faint())).into_any_element(),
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
                // The title where drawtext will put it, at its size and fade.
                let title = tl.fx.title.as_ref().filter(|ti| ph >= ti.start && ph <= ti.start + ti.duration).map(|ti| {
                    let alpha = (((ph - ti.start) / 0.4).min((ti.start + ti.duration - ph) / 0.4)).clamp(0.0, 1.0) as f32;
                    let size = (cw.min(ch) * 0.075).max(8.0);
                    let row = div()
                        .absolute()
                        .left(px(cx0))
                        .w(px(cw))
                        .flex()
                        .justify_center()
                        .font_family(style::sans())
                        .text_size(px(size))
                        .line_height(px(size * 1.2))
                        .text_color(gpui::white())
                        .opacity(alpha)
                        .child(ti.text.clone());
                    match ti.place {
                        Place::Top => row.top(px(cy0 + ch * 0.08)),
                        Place::Center => row.top(px(cy0 + (ch - size * 1.2) / 2.0)),
                        Place::Bottom => row.top(px(cy0 + ch * 0.88 - size * 1.2)),
                    }
                });
                div()
                    .size_full()
                    .relative()
                    .child(img(s.image.clone()).absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).object_fit(ObjectFit::Fill))
                    .when(black > 0.0, |d| d.child(div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).bg(gpui::black()).opacity(black.min(1.0))))
                    .when(cropped, |d| {
                        d.child(rect(x, y, w, cy0 - y))
                            .child(rect(x, cy0 + ch, w, y + h - cy0 - ch))
                            .child(rect(x, cy0, cx0 - x, ch))
                            .child(rect(cx0 + cw, cy0, x + w - cx0 - cw, ch))
                            .child(div().absolute().left(px(cx0)).top(px(cy0)).w(px(cw)).h(px(ch)).border_1().border_color(style::edge_lit()))
                    })
                    .children(title)
                    .into_any_element()
            }
        };
        div()
            .id("stage")
            .relative()
            .flex_none()
            .w(px(sw))
            .h(px(sh))
            .overflow_hidden()
            .rounded(px(style::RADIUS_PANEL))
            .bg(style::bg())
            .on_click(cx.listener(|this, _e, _w, cx| this.toggle_play(cx)))
            .on_drop(cx.listener(|this, ext: &ExternalPaths, _w, cx| this.add_paths(ext.paths().to_vec(), cx)))
            .child(body)
    }

    fn render_inspector(&self, sh: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let tl = self.tl();
        let has = !tl.clips.is_empty();
        let target = self.target_clip().and_then(|i| tl.clips.get(i));
        let speed_now = target.map(|c| c.speed);
        let speed = module(Icon::Gauge, "speed", speed_now.map(|s| format!("{}×", trim_num(s)))).child(segmented().children(model::SPEEDS.iter().enumerate().map(|(i, s)| {
            let s = *s;
            segment(("sp", i), trim_num(s), speed_now == Some(s), has).when(has, |d| d.on_click(cx.listener(move |this, _e, _w, cx| this.set_speed(s, cx))))
        })));
        let frame = module(Icon::Crop, "frame", (tl.fx.rotate != 0).then(|| format!("{}°", tl.fx.rotate))).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(segmented().flex_1().children(Aspect::ALL.iter().enumerate().map(|(i, a)| {
                    let a = *a;
                    let text = if a == Aspect::Source { t("source").to_string() } else { a.key().to_string() };
                    segment(("asp", i), text, tl.fx.aspect == a, has).when(has, |d| d.on_click(cx.listener(move |this, _e, _w, cx| this.set_aspect(a, cx))))
                })))
                .child(key("c-rot", Icon::RotateCw, "rotate", "", has, tl.fx.rotate != 0).when(has, |d| d.on_click(cx.listener(|this, _e, _w, cx| this.rotate(cx))))),
        );
        let fades = module(Icon::Blend, "fades", None).child(Self::fade_row(true, tl.fx.fade_in, has, cx)).child(Self::fade_row(false, tl.fx.fade_out, has, cx));
        let ti = tl.fx.title.clone();
        let title = module(Icon::Text, "title_text", ti.as_ref().map(|x| format!("{} – {}", clock_text(x.start), clock_text(x.start + x.duration))))
            .child(div().h(px(30.0)).px(px(10.0)).flex().items_center().rounded(px(style::RADIUS)).bg(style::key()).child(div().flex_1().min_w_0().child(self.title_input.clone())))
            .when_some(ti, |d, ti| {
                d.child(segmented().children(Place::ALL.iter().enumerate().map(|(i, p)| {
                    let p = *p;
                    segment(("tp", i), t(p.key()), ti.place == p, true).on_click(cx.listener(move |this, _e, _w, cx| this.set_title_place(p, cx)))
                })))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(segmented().flex_1().children([2.0, 3.0, 5.0].into_iter().enumerate().map(|(i, s)| {
                            segment(("td", i), format!("{} s", trim_num(s)), (ti.duration - s).abs() < 1e-6, true).on_click(cx.listener(move |this, _e, _w, cx| this.set_title_duration(s, cx)))
                        })))
                        .child(key("c-title-here", Icon::MarkIn, "title_start", "", true, false).on_click(cx.listener(|this, _e, _w, cx| this.title_here(cx))))
                        .child(danger_key("c-title-x", Icon::Close, "remove_title", "", true).on_click(cx.listener(|this, _e, w, cx| this.remove_title(w, cx)))),
                )
            });
        let sound_name = match &tl.fx.sound {
            Sound::Replace(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()),
            _ => None,
        };
        let s = &tl.fx.sound;
        let sound = module_with(
            Icon::Volume,
            "sound",
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .my(px(-7.0))
                    .child(key("c-keep", Icon::Volume, "keep", "", has, matches!(s, Sound::Keep)).when(has, |d| d.on_click(cx.listener(|this, _e, _w, cx| this.set_sound(Sound::Keep, cx)))))
                    .child(key("c-mute", Icon::VolumeOff, "mute", "", has, matches!(s, Sound::Mute)).when(has, |d| d.on_click(cx.listener(|this, _e, _w, cx| this.set_sound(Sound::Mute, cx)))))
                    .child(key("c-replace", Icon::Music, "replace", "", has, matches!(s, Sound::Replace(_))).when(has, |d| d.on_click(cx.listener(|this, _e, _w, cx| this.prompt_sound(cx)))))
                    .into_any_element(),
            ),
        )
        .children(sound_name.map(|n| div().flex().items_center().gap(px(6.0)).child(icon(Icon::Music, 12.0, style::faint())).child(label(n, style::muted()).min_w_0().truncate())));
        div().id("inspector").flex_none().w(px(INSPECTOR_W)).h(px(sh)).overflow_y_scroll().flex().flex_col().gap(px(PAD)).child(speed).child(frame).child(fades).child(title).child(sound)
    }

    fn fade_row(which_in: bool, now: f64, has: bool, cx: &mut Context<Self>) -> gpui::Div {
        const FADES: [f64; 4] = [0.0, 0.5, 1.0, 2.0];
        div().flex().items_center().gap(px(8.0)).child(label(t(if which_in { "fade_in" } else { "fade_out" }), style::faint()).w(px(30.0)).flex_none()).child(segmented().flex_1().children(
            FADES.iter().enumerate().map(|(i, f)| {
                let f = *f;
                let text = if f == 0.0 { "0".to_string() } else { format!("{} s", trim_num(f)) };
                segment(SharedString::from(format!("fd-{which_in}-{i}")), text, (now - f).abs() < 1e-6, has)
                    .when(has, |d| d.on_click(cx.listener(move |this, _e, _w, cx| this.set_fade(which_in, f, cx))))
            }),
        ))
    }

    fn render_transport(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has = !self.tl().clips.is_empty();
        let fps = self.current_source().map_or(30.0, |s| s.probe.fps());
        let code = timecode(self.playhead, fps);
        let playing = self.playing.is_some() || self.rewind.is_some();
        let rate = self.playing.as_ref().map(|p| p.rate).or(self.rewind.as_ref().map(|r| -r.rate)).filter(|r| *r != 1.0);
        div()
            .h(px(TRANSPORT_H))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            // The playhead's timecode: a live readout, so the dot matrix (on a tile, like os-monitor's).
            .child(
                div()
                    .flex_none()
                    .h(px(TRANSPORT_H))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .rounded(px(style::RADIUS_PANEL))
                    .bg(style::tile())
                    .child(dotmatrix::dot_text(&code, 2.0, if has { style::text() } else { style::faint() }, style::dot_off_tile()))
                    .child(label(clock_text(self.tl().duration()), style::faint()).font_features(style::tabular())),
            )
            .child(div().flex_1())
            .child(key("c-prev", Icon::ChevronLeft, "prev_frame", "←", has, false).on_click(cx.listener(|this, _e, _w, cx| this.step_frames(-1.0, cx))))
            .child(
                key("c-play", if playing { Icon::Pause } else { Icon::Play }, if playing { "pause" } else { "play" }, "SPACE", has, playing)
                    .on_click(cx.listener(|this, _e, _w, cx| this.toggle_play(cx))),
            )
            .child(key("c-next", Icon::ChevronRight, "next_frame", "→", has, false).on_click(cx.listener(|this, _e, _w, cx| this.step_frames(1.0, cx))))
            // The shuttle rate, when it is not 1×.
            .child(div().w(px(40.0)).flex_none().children(rate.map(|r| label(format!("{}×", trim_num(r)), style::text()).font_features(style::tabular()))))
            .child(div().flex_1())
            .child(key("c-in", Icon::MarkIn, "mark_in", "I", has, self.marks.0.is_some()).on_click(cx.listener(|this, _e, _w, cx| this.mark(false, cx))))
            .child(key("c-out", Icon::MarkOut, "mark_out", "O", has, self.marks.1.is_some()).on_click(cx.listener(|this, _e, _w, cx| this.mark(true, cx))))
            .child(key("c-split", Icon::Cut, "split", "S", has, false).on_click(cx.listener(|this, _e, _w, cx| this.split(cx))))
            .child(danger_key("c-delete", Icon::Trash, "delete", "DEL", has).on_click(cx.listener(|this, _e, _w, cx| this.delete(cx))))
            .child(div().w(px(10.0)))
            .child(key("c-snap", Icon::Magnet, "snap", "N", true, self.snapping).on_click(cx.listener(|this, _e, _w, cx| {
                this.snapping = !this.snapping;
                cx.notify();
            })))
            .child(key("c-zoom-out", Icon::ZoomOut, "zoom_out", "−", has && self.zoom > 1.0, false).on_click(cx.listener(|this, _e, _w, cx| this.set_zoom(this.zoom / 1.5, cx))))
            .child(key("c-zoom-in", Icon::ZoomIn, "zoom_in", "+", has, false).on_click(cx.listener(|this, _e, _w, cx| this.set_zoom(this.zoom * 1.5, cx))))
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let base = div().h(px(STATUS_H)).flex_none().px(px(PAD + 4.0)).flex().items_center().gap(px(12.0)).overflow_hidden().border_t_1().border_color(style::edge());
        if let Some(e) = &self.exporting {
            let p = e.progress.get().clamp(0.0, 1.0);
            let name = match e.preset {
                Preset::Share => "share",
                Preset::High => "high",
                Preset::Gif => "gif",
                Preset::Audio => "audio",
            };
            return base
                .child(icon(Icon::Download, 14.0, style::text()))
                .child(label(format!("{} · {}", t("exporting"), t(name)), style::text()))
                .when(e.copy, |d| d.child(label(t("lossless"), style::faint()).truncate()))
                .child(div().flex_1())
                .child(div().w(px(180.0)).h(px(6.0)).rounded_full().bg(style::dot_off()).child(div().h_full().w(gpui::relative(p)).rounded_full().bg(style::text())))
                .child(label(format!("{:.0}%", p * 100.0), style::muted()).w(px(36.0)).font_features(style::tabular()))
                .child(key("c-cancel", Icon::Stop, "cancel", "ESC", true, false).size(px(24.0)).on_click(cx.listener(|this, _e, _w, cx| this.cancel_export(cx))))
                .into_any_element();
        }
        let line = (!self.tl().clips.is_empty()).then(|| {
            let tl = self.tl();
            format!("{} · {}", tl.clips.len(), clock_text(tl.duration()))
        });
        let status = self.status.as_ref().map(|s| {
            let ink = if s.bad { style::red() } else { style::text() }; // red: NEEDS-YOU (an operation failed)
            let file = s.file.clone();
            div().flex_none().flex().items_center().gap(px(6.0)).child(icon(if s.bad { Icon::Info } else { Icon::Check }, 14.0, ink)).child(label(s.text.clone(), ink)).children(file.map(|f| {
                key("c-show", Icon::FolderOpen, "show_file", "", true, false).size(px(24.0)).on_click(cx.listener(move |_this, _e, _w, _cx| {
                    if let Some(dir) = f.parent() {
                        let _ = fsops::open_file(dir);
                    }
                }))
            }))
        });
        // What the agent proposed, in its own blue.
        let note = self
            .agent_note
            .as_ref()
            .map(|n| div().min_w_0().flex().items_center().gap(px(6.0)).child(icon(Icon::Sparkles, 14.0, style::agent())).child(label(n.clone(), style::agent_text()).truncate()));
        base.when(self.loading > 0, |d| d.child(icon(Icon::Loader, 14.0, style::faint())))
            .children(line.map(|l| div().flex_none().flex().items_center().gap(px(6.0)).child(icon(Icon::Film, 12.0, style::faint())).child(label(l, style::faint()).font_features(style::tabular()))))
            .children(note)
            .child(div().flex_1())
            .children(status)
            .into_any_element()
    }

    fn render_sheet(&self, p: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let g = style::g2(os_ui::look::look().tier, false);
        let row = |preset: Preset, ic: Icon, name: &'static str, hint: &'static str| {
            div()
                .id(SharedString::from(format!("ex-{}", preset.key())))
                .h(px(44.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .rounded(px(style::RADIUS))
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .child(icon(ic, 16.0, style::muted()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(div().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(t(name)))
                        .child(label(t(hint), style::faint())),
                )
                .on_click(cx.listener(move |this, _e, _w, cx| this.start_export(preset, cx)))
        };
        let copy = self.copy_ok(Preset::Share).is_ok();
        let dir = self.out_for(Preset::Share).and_then(|p| p.parent().map(|d| fsops::display_path(d)));
        let fact = |ic: Icon, text: String| div().flex().items_center().gap(px(8.0)).px(px(10.0)).child(icon(ic, 12.0, style::faint())).child(label(text, style::muted()).min_w_0().truncate());
        div()
            .id("sheet")
            .absolute()
            .top(px(HEADER_H + 6.0 + (1.0 - p) * -6.0))
            .right(px(PAD + 60.0))
            .w(px(SHEET_W))
            .opacity(p.clamp(0.0, 1.0))
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .rounded(px(style::RADIUS_PANEL))
            .bg(g.fill)
            .border_1()
            .border_color(g.edge_lit)
            .occlude()
            .child(row(Preset::Share, Icon::Share, "share", "share_hint"))
            .child(row(Preset::High, Icon::Video, "high", "high_hint"))
            .child(row(Preset::Gif, Icon::Image, "gif", "gif_hint"))
            .child(row(Preset::Audio, Icon::Music, "audio", "audio_hint"))
            .child(div().my(px(4.0)).h(px(1.0)).bg(style::edge()))
            .child(
                div()
                    .py(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .when(copy, |d| d.child(fact(Icon::Check, t("lossless").to_string())))
                    .child(fact(Icon::Cpu, format!("{} {}", t("encoder"), self.encoder.name())))
                    .children(dir.map(|d| fact(Icon::FolderOpen, format!("{} {d}", t("saves_to"))))),
            )
    }

    fn render_ask(&self) -> Option<impl IntoElement> {
        if !self.asking {
            return None;
        }
        let name = self.tl().clips.first().and_then(|c| self.sources.get(c.source)).map(|s| s.probe.name()).unwrap_or_default();
        let g = style::g2(os_ui::look::look().tier, true);
        Some(
            div().absolute().bottom(px(STATUS_H + PAD)).left(px(PAD + 40.0)).right(px(PAD + 40.0)).flex().justify_center().child(
                div()
                    .w_full()
                    .max_w(px(640.0))
                    .min_h(px(48.0))
                    .px(px(14.0))
                    .py(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .rounded(px(style::RADIUS))
                    .bg(g.fill)
                    .border_1()
                    .border_color(g.edge_lit)
                    .child(icon(Icon::Sparkles, 16.0, style::agent()))
                    .child(label(format!("{} {}", t("ask_about"), name), style::muted()).flex_none().max_w(px(200.0)).truncate())
                    .child(div().flex_1().min_w_0().child(self.ask.clone()))
                    .child(label("ENTER", style::faint())),
            ),
        )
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
        self.track_w = (vw - PAD * 2.0 - INNER * 2.0 - GUTTER).max(100.0);
        // Motion: playback, the clip springs, the crop mask, the sheet and the export bar.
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
        if let Some(e) = self.exporting.as_mut() {
            more |= e.progress.step(1.0 / 60.0, reduce);
        }
        if more {
            window.request_animation_frame();
        }
        if !self.title_input.focus_handle(cx).is_focused(window) {
            self.refresh_title_input(window, cx);
        }
        let stage = Self::stage_size(window);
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
            .child(self.render_header(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p(px(PAD))
                    .flex()
                    .flex_col()
                    .gap(px(PAD))
                    .child(div().flex_none().flex().gap(px(PAD)).child(self.render_stage(stage, cx)).child(self.render_inspector(stage.1, cx)))
                    .child(self.render_transport(cx))
                    .child(self.render_timeline(cx)),
            )
            .child(self.render_status(cx))
            .when(self.sheet_p.visible(), |d| d.child(self.render_sheet(sheet_p, cx)))
            .children(self.render_ask())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readouts() {
        assert_eq!(timecode(61.5, 30.0), "01:01.15");
        assert_eq!(timecode(0.0, 25.0), "00:00.00");
        assert_eq!(clock_text(6.0), "0:06.00");
        assert_eq!(clock_text(75.25), "1:15.25");
    }
}
