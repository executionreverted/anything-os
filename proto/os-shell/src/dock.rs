//! Dock layer: the Island (island.rs) and what floats above it. The Island stacks, bottom to top,
//! the dock itself (app keys + orb, morphing into the text input), the Live Activity, the caption tab, the whisper, the
//! agent's choice chips, the capture toast, the chip tray and one top segment (permission, a dock menu, the launcher,
//! settings or the @/$ picker), drawn as one silhouette. Above it: the window shelf (windows without a
//! key and minimized ones, while the dock is hovered) and the agent's voice (voice.rs: the conversation
//! panel). The open input sits on a dark scrim with a soft light spilling from it down to the bottom of
//! the screen. The dock, open or closed, takes dropped files. Also the caption model.
use crate::fx::Fx;
use crate::i18n::Sentence;
use crate::desktop::pixels;
use crate::dockscale::{self, Dims};
use crate::island::{self, stage_wants, Panel, Placed, Slot, Target, Top};
use crate::mention::{display_path, Pick};
use crate::{apps, home_dir, i18n, orb, style, voice, AgentState, Shell};
use gpui::{canvas, div, prelude::*, px, relative, AnyElement, Context, ExternalPaths, MouseButton, MouseDownEvent};
use std::time::{Duration, Instant};

/// The orb's size while the input is open.
const ORB_OPEN: f32 = 44.0;
/// Height of the open dock with one row of text (the closed dock's: dockscale.rs `Dims`).
const OPEN_H: f32 = 68.0;
/// One row of the text input; the open dock grows by this per extra row.
const INPUT_ROW: f32 = 22.0;
/// Where the input starts in the open dock: padding, the open orb's well, a gap.
const INPUT_X: f32 = 16.0 + ORB_OPEN + 6.0 + 14.0;
/// The submitted text fades out of the input this fast before the dock closes (the swallow).
const SWALLOW_FADE: Duration = Duration::from_millis(80);
/// The orb's breath on submit (px/s).
const BREATH_KICK: f32 = 120.0;
/// Window shelf: a chip's height, and the strip the chips sit in (with the air down to the dock, so the
/// pointer moves from the dock onto a chip without leaving the hover area).
const SHELF_CHIP: f32 = 22.0;
const SHELF_H: f32 = SHELF_CHIP + 8.0;
/// Chips on the shelf before the rest collapse into "+N", and characters of a chip's title.
const SHELF_MAX: usize = 8;
const SHELF_LABEL: usize = 18;
/// Advance of a mono 10 px character (sizes the shelf's input region).
const MONO_10_CH: f32 = 6.2;
/// The picker's rows and its hint line.
const PICK_ROW: f32 = 36.0;
const PICK_HEAD: f32 = 30.0;
/// The settings panel's height until it has been measured once.
const SETTINGS_GUESS: f32 = 420.0;
/// The tallest the settings panel stands on a tall screen; a short one holds it to the room above the
/// dock (room.rs). A longer panel scrolls inside this.
const SETTINGS_MAX_H: f32 = 600.0;

/// Key places on the closed dock: the keys split evenly around the orb, so an odd count gets one
/// invisible spacer key on the right and the orb always sits in the middle.
pub(crate) fn key_slots() -> usize {
    apps::APPS.len().div_ceil(2) * 2
}

/// The column above the dock: the open input, the Plan Strip standing on it and the conversation panel
/// standing on both (and the @ picker) are one column of one width, so their edges line up on straight
/// seams. It is the open input's own width, widened to the strip's while a multi-step turn shows its
/// cells; the input never gets narrower than its own width. The closed dock (keys and orb) is the
/// Island's base, not part of the column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Column {
    /// The closed dock: keys and orb.
    pub closed: f32,
    /// The open input on its own.
    pub input: f32,
    /// The column: the open input, the strip, the conversation panel and the picker.
    pub w: f32,
}

/// The column on a screen `vw` wide with `slots` dock keys; `plan_cells`: the Plan Strip shows that many
/// step cells.
pub(crate) fn column(vw: f32, slots: usize, plan_cells: Option<usize>) -> Column {
    column_at(vw, slots, plan_cells, &Dims::new(os_ui::look::DOCK_SCALE_DEFAULT))
}

/// The column with the dock at `d`'s size: the closed dock follows the scale, and the open input stays
/// at least 40 px wider than it.
pub(crate) fn column_at(vw: f32, slots: usize, plan_cells: Option<usize>, d: &Dims) -> Column {
    let closed = d.closed_w(slots);
    let input = (vw - 120.0).min(640.0).max(closed + 40.0);
    let w = plan_cells.map_or(input, |n| crate::plan::strip_w(n, vw).max(input));
    Column { closed, input, w }
}

/// The open input's light line: where it starts and how wide it is. The line starts right of the orb so
/// the light never touches it, and ends the same distance before the dock's right edge, so the light
/// shares the screen's centre with the input (a one-sided margin pulled it towards the right).
fn glow_span(vw: f32, dock_w: f32) -> (f32, f32) {
    let x = (vw - dock_w) / 2.0;
    (x + INPUT_X, (dock_w - 2.0 * INPUT_X).max(0.0))
}

pub(crate) struct Caption {
    pub label: String,
    pub text: String,
    pub alert: bool,
    /// None: indefinite (while the agent is writing); Some: visible until this instant.
    pub until: Option<Instant>,
    /// A tool is running: the text is a verb, shown on the caption tab.
    pub progress: bool,
}

impl Caption {
    pub fn visible(&self) -> bool {
        self.until.map_or(true, |u| Instant::now() < u)
    }
}

impl Shell {
    pub(crate) fn show_caption(&mut self, label: &str, text: &str, alert: bool, secs: f32) {
        self.caption = Some(Caption {
            label: label.to_string(),
            text: text.to_string(),
            alert,
            until: if secs > 0.0 { Some(Instant::now() + Duration::from_secs_f32(secs)) } else { None },
            progress: false,
        });
    }

    /// A tool call is running: its verb shows on the caption tab until the next caption.
    pub(crate) fn show_progress(&mut self, label: &str, verb: &str) {
        self.caption = Some(Caption {
            label: label.to_string(),
            text: verb.to_string(),
            alert: false,
            until: None,
            progress: true,
        });
    }

    /// The dock opens into the text input, which takes the keyboard.
    pub(crate) fn open_input(&mut self) {
        if !self.desk.typing {
            self.desk.typing = true;
            self.island.launcher.open = false;
            self.island.keysheet.open = false;
            self.island.catalog.open = false;
            self.island.sessions.close();
            self.fx(Fx::DockOpen, None);
        }
        self.desk.focus_input = Some(true);
    }

    /// The text input closes back into the dock.
    pub(crate) fn close_input(&mut self) {
        if self.desk.typing {
            self.desk.typing = false;
            self.desk.focus_input = Some(false);
            self.fx(Fx::DockClose, None);
        }
    }

    /// The swallow: the sent text fades out of the input, then the dock closes and the orb breathes.
    pub(crate) fn swallow(&mut self, text: &str) {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.island.swallow = Some((line, Instant::now()));
    }

    pub(crate) fn refer(&mut self, id: &str) {
        self.canvas.keep.touch(id);
        if !self.refs.iter().any(|r| r == id) {
            self.refs.push(id.to_string());
        }
        self.open_input();
    }

    /// The dock's size this frame: the scale a handle drag shows, else the setting the screen has room for.
    pub(crate) fn dock_dims(&self) -> Dims {
        Dims::new(self.desk.dock_resize.pct(dockscale::shown()))
    }

    /// The dock's closed width (keys + orb) and its open width: the column's (`column`).
    fn dock_widths(&mut self, vw: f32) -> (f32, f32) {
        let cells = self.plan_up().then(|| self.island.plan.cells().len());
        let c = column_at(vw, key_slots(), cells, &self.dock_dims());
        self.desk.dock_closed_w = c.closed;
        self.desk.dock_input_w = c.input;
        self.desk.dock_full_w = c.w;
        (c.closed, c.w)
    }

    /// The tallest the settings panel stands: `SETTINGS_MAX_H`, held to the room above the dock.
    fn settings_max_h(&self) -> f32 {
        SETTINGS_MAX_H.min(self.stand_h(true))
    }

    /// 0 = closed dock, 1 = fully open input (follows the dock's width morph; a column widened for the
    /// strip stays at 1).
    fn input_openness(&self) -> f32 {
        let (w, closed, full) = (self.desk.dock_w, self.desk.dock_closed_w, self.desk.dock_input_w);
        if full <= closed {
            return 0.0;
        }
        ((w - closed) / (full - closed)).clamp(0.0, 1.0)
    }

    /// The top segment this frame: a pending permission first, then the window switcher, the
    /// keyboard shortcuts, a dock menu, the recent conversations, the launcher, settings, the @/$ picker
    /// and the away card.
    fn top_target(&mut self, vw: f32) -> Option<(Top, Target)> {
        // The Queue lists the open ask with everything else (queue.rs).
        if let Some(t) = self.queue_target(vw) {
            return Some((Top::Queue, t));
        }
        if let Some(t) = self.permission_target(vw) {
            return Some((Top::Permission, t));
        }
        if let Some(t) = self.model_error_target(vw) {
            return Some((Top::ModelError, t));
        }
        if let Some(t) = self.switcher_target(vw) {
            return Some((Top::Switcher, t));
        }
        if let Some(t) = self.tape_target(vw) {
            return Some((Top::Tape, t));
        }
        if let Some(t) = self.keysheet_target(vw) {
            return Some((Top::Keys, t));
        }
        if let Some(t) = self.catalog_target(vw) {
            return Some((Top::Catalog, t));
        }
        if let Some(t) = self.dock_menu_target() {
            return Some((Top::Menu, t));
        }
        if let Some(t) = self.sessions_target(vw) {
            return Some((Top::Sessions, t));
        }
        if let Some(t) = self.artifacts_target(vw) {
            return Some((Top::Artifacts, t));
        }
        if self.island.launcher.open {
            return Some((Top::Launcher, self.launcher_target(vw)));
        }
        if self.settings_open {
            let h = Some(self.island.settings_h.get()).filter(|h| *h > 0.0).unwrap_or(SETTINGS_GUESS).min(self.settings_max_h());
            return Some((Top::Settings, Target::new((vw - 120.0).min(560.0), h, style::RADIUS_BODY).detached()));
        }
        let picks = self.picks().len();
        if picks > 0 {
            // The column's width (the open input, the conversation panel standing on it): one silhouette.
            // A column target keeps that width; snapped to the panel scale it stood wider than the input.
            let w = self.desk.dock_full_w;
            return Some((Top::Picker, Target::new(w, 12.0 + PICK_HEAD + picks as f32 * PICK_ROW, style::RADIUS).column()));
        }
        // First-run setup waits under anything it opens (the tour's launcher, conversations).
        if let Some(t) = self.onboard_target(vw) {
            return Some((Top::Onboard, t));
        }
        // The away card waits under anything the user opens.
        if let Some(t) = self.away_target(vw).filter(|_| !self.desk.typing) {
            return Some((Top::Away, t));
        }
        None
    }

    /// Dock layer: the Island and what floats above it. Records pointer-receiving areas in `desk.hit`
    /// (the layer-shell input region; transparent parts pass clicks through, the voice panel takes them while it is up).
    pub(crate) fn render_dock_layer(&mut self, vw: f32, vh: f32, t: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        self.desk.hit.clear();
        // A leave of the pointer counts once its grace is over (`HoverGrace`).
        self.desk.dock_hover = self.desk.dock_pointer.get(Instant::now());
        // The panels' glass follows the theme's window opacity (Settings > Appearance) at the next frame.
        os_ui::look::refresh();
        let (center, base) = (vw / 2.0, vh - dockscale::DOCK_MARGIN);
        // The dock's size (dockscale.rs): the setting, held to what the screen has room for.
        let screen_h = if self.desk.view_h > 0.0 { self.desk.view_h } else { vh };
        dockscale::set_shown(dockscale::effective(os_ui::look::look().dock_scale, screen_h));
        // The room above the dock (room.rs): every segment stays inside it, and a short screen is compact.
        let (band, room) = (dockscale::zone_now(), self.panel_room());
        self.island.set_reach(crate::room::reach(room, band));
        crate::room::set_compact(crate::room::compact_for(room));
        let dims = self.dock_dims();
        let (closed_w, full_w) = self.dock_widths(vw);
        // The panels' size scale stands on the dock up to its default size; a bigger dock keeps the
        // default's steps (text does not grow with it, so the panels need no more room).
        let base_w = Dims::new(dims.pct.min(os_ui::look::DOCK_SCALE_DEFAULT)).closed_w(key_slots());
        self.island.set_scale(base_w, vw - 120.0);

        // What every segment wants this frame.
        let swallowing = self.island.swallow.as_ref().map(|(_, at)| at.elapsed() < SWALLOW_FADE);
        let open = self.desk.typing || swallowing == Some(true);
        let rows = if self.desk.typing { self.input.read(cx).rows() } else { 1 };
        let dock = if open {
            Target::new(full_w, OPEN_H + (rows.max(1) - 1) as f32 * INPUT_ROW, style::RADIUS_BODY)
        } else {
            Target::new(closed_w, dims.closed_h, dims.r)
        };
        self.island.want(Slot::Dock, Some(dock));
        self.island.keys.to(if open || self.input_openness() > 0.15 { 0.0 } else { 1.0 });
        let activity = self.activity_target(vw);
        let osd = self.osd_target(vw);
        self.track_turn();
        let tab = self.caption_tab_target();
        let whisper = self.whisper_target(vw);
        let choices = self.choices_target(vw);
        let toast = self.toast_target();
        let tray = self.tray_target(vw);
        let plan = self.want_plan(vw);
        let top = self.top_target(vw);
        // One panel above the dock at a time (island.rs `Stage`): the one just triggered, a hint never
        // over what the user has open; the others stand down and the shape morphs into the winner.
        let voice = self.voice_wanted();
        let segs = [(Slot::Activity, activity), (Slot::Osd, osd), (Slot::Caption, tab), (Slot::Whisper, whisper), (Slot::Choices, choices), (Slot::Toast, toast), (Slot::Tray, tray), (Slot::Plan, plan)];
        let winner = self.island.stage.pick(&stage_wants(voice, &segs, top.map(|(kind, _)| kind)));
        let shown = |slot: Slot| winner.and_then(Panel::slot) == Some(slot);
        // The panel that was up hands its shape to the new one (it morphs rather than closing while
        // another buds).
        if let Some(to) = winner.and_then(Panel::slot) {
            for (from, _) in segs.iter().chain(std::iter::once(&(Slot::Top, None))) {
                self.island.hand_over(*from, to, top.map(|(kind, _)| kind).filter(|_| to == Slot::Top));
            }
        }
        for (slot, t) in segs {
            self.island.want(slot, t.filter(|_| shown(slot)));
        }
        let top = top.filter(|_| shown(Slot::Top));
        let (toast, choices) = (toast.filter(|_| shown(Slot::Toast)), choices.filter(|_| shown(Slot::Choices)));
        // What the Island holds this frame, for its cues (cue.rs).
        let wanted = (toast.is_some(), choices.is_some(), top.as_ref().map(|(kind, _)| *kind));
        self.island.want_top(top);

        let placed = self.island.step(center, base);
        // The swallow: once the text has faded, the orb breathes and sends out its ring.
        match swallowing {
            Some(true) => self.island.wake(),
            Some(false) => {
                self.island.swallow = None;
                self.island.breath.kick(BREATH_KICK);
                self.desk.orb.pulse_ring();
                self.island.wake();
            }
            None => {}
        }
        let (dock_w, dock_h) = self.island.dock_size();
        self.desk.dock_w = dock_w;

        // Under the Island: the open input's scrim and light.
        let openness = self.input_openness();
        if openness > 0.0 {
            out.extend(self.render_input_glow(vw, vh, dock_h, rows, openness, cx.has_active_drag()));
        }
        let active = matches!(self.state, AgentState::Thinking) || self.desk.listening_until.map_or(false, |u| Instant::now() < u);

        // Above the Island: the window shelf, then the agent's voice (placed first: the segment it
        // stands on flattens its top corners as the panel merges onto it).
        let mut above = Vec::new();
        let mut top = placed.last().map_or(base, |p| p.y);
        let shelf = self.shelf_visible();
        let rise = self.desk.shelf.step(shelf, os_ui::look::look().reduce_motion).max(0.0);
        if self.desk.shelf.visible() && !self.running.shelf().is_empty() {
            top -= SHELF_H * rise;
            above.push(self.render_shelf(vw, top, rise, shelf, cx));
        }
        if !shelf {
            self.desk.shelf_hover = false;
        }
        let (voice, panel) = self.render_voice(vw, vh, top, cx);
        let mut placed = placed;
        if let (Some(panel), Some(under)) = (panel.as_ref(), placed.last_mut()) {
            if (under.y - (panel.y + panel.h)).abs() < 0.5 {
                under.top_r = voice::seam_r(self.island.voice.presence(), under.top_r);
            }
        }

        // The silhouette goes under the segments and the conversation panel standing on them.
        let body = out.len();
        for p in &placed {
            out.push(self.render_segment(p, t, cx));
        }
        self.desk.hit.extend(self.island.hits(&placed, center, base));
        let parts: Vec<Placed> = placed.iter().copied().chain(panel).collect();
        out.insert(body, island::silhouette(&parts, active));
        out.extend(above);
        out.extend(voice);
        // The companion's speech bubble stands on the same top edge (companion.rs).
        out.extend(self.render_bubble(vw, top, cx));
        out.extend(self.render_ws_layer(vw, vh, dock_h, cx));
        // The resize handles at the closed dock's top corners while Alt is held over it (dockscale.rs).
        if let Some(dock) = placed.iter().find(|p| p.slot == Slot::Dock) {
            out.extend(self.render_resize_handles(dock, openness < 0.05 && !self.desk.typing, cx));
        }
        self.cue_dock(&placed, wanted.0, wanted.1, wanted.2);
        out
    }

    /// One segment: its content laid out at the segment's target size inside its current rect,
    /// anchored to the bottom (it is revealed as the segment grows, rising the last few px into
    /// place). A top segment that switched kind also draws the old kind's content, fading out under
    /// the new one. The dock lays itself out live.
    fn render_segment(&mut self, p: &Placed, t: f32, cx: &mut Context<Self>) -> AnyElement {
        if p.slot == Slot::Dock {
            return self.render_dock(p, t, cx);
        }
        let content = self.segment_content(p.slot, self.island.top(), p.content_w, true, cx);
        let measured = matches!(self.island.top(), Some(Top::Settings)) && p.slot == Slot::Top;
        // The panel this one morphed out of (another kind, or another segment): its content fades out
        // under the new one.
        let prev = self.island.prev_in(p.slot).map(|(slot, kind, at, alpha)| {
            let content = self.segment_content(slot, kind, at.w, false, cx);
            layer(p.w, at.w, (kind != Some(Top::Settings)).then_some(at.h), alpha).child(content)
        });
        div()
            .id(("island-seg", p.slot as usize))
            .absolute()
            .left(px(p.x))
            .top(px(p.y))
            .w(px(p.w))
            .h(px(p.h))
            .overflow_hidden()
            .children(prev)
            .child(layer(p.w, p.content_w, (!measured).then_some(p.content_h), p.alpha).child(content))
            .into_any_element()
    }

    /// A segment's content laid out `w` wide (`kind`: what the top segment holds). `measure`: see
    /// `render_top`.
    fn segment_content(&mut self, slot: Slot, kind: Option<Top>, w: f32, measure: bool, cx: &mut Context<Self>) -> AnyElement {
        match slot {
            Slot::Activity => self.render_activity(cx),
            Slot::Osd => self.render_osd(w),
            Slot::Caption => self.render_caption_tab(cx),
            Slot::Whisper => self.render_whisper(cx),
            Slot::Choices => self.render_choices(cx),
            Slot::Toast => self.render_toast(cx),
            Slot::Tray => self.render_chip_tray(w, cx),
            Slot::Plan => self.render_plan(w, cx),
            Slot::Top => match kind {
                Some(kind) => self.render_top(kind, w, measure, cx),
                None => div().into_any_element(),
            },
            // The dock lays itself out live; the conversation panel draws its own content (voice.rs).
            Slot::Dock | Slot::Voice => div().into_any_element(),
        }
    }

    /// The top segment's content of one kind, `w` wide. `measure`: the settings panel reports its
    /// height (the Island follows it next frame); only the current kind does.
    fn render_top(&mut self, kind: Top, w: f32, measure: bool, cx: &mut Context<Self>) -> AnyElement {
        match kind {
            Top::Permission => self.render_permission(cx),
            Top::Menu => self.render_menu_rows(cx),
            Top::Launcher => self.render_launcher(cx),
            Top::Settings => {
                let measured = self.island.settings_h.clone();
                let panel = self.render_settings(w, cx);
                // The panel's own height is measured (the inner column); past `settings_max_h` it scrolls.
                let inner = div()
                    .relative()
                    .w(px(w))
                    .child(panel)
                    // A new height needs one more frame for the Island to follow it: the loop wakes on
                    // demand, so without the refresh the segment kept the old height and clipped the
                    // panel's top (the model filter was cut in half).
                    .when(measure, |d| {
                        d.child(
                            canvas(
                                move |b, window, _| {
                                    let h = f32::from(b.size.height);
                                    if (measured.get() - h).abs() > 0.5 {
                                        measured.set(h);
                                        window.refresh();
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                        )
                    });
                div()
                    .id("settings-scroll")
                    .w(px(w))
                    .max_h(px(self.settings_max_h()))
                    .overflow_y_scroll()
                    .child(inner)
                    .into_any_element()
            }
            Top::Picker => self.render_picker(cx),
            Top::Switcher => self.render_switcher(cx),
            Top::Keys => self.render_keysheet(w + 120.0),
            Top::Sessions => self.render_sessions(cx),
            Top::Away => self.render_away(cx),
            Top::Onboard => self.render_onboard(cx),
            Top::Catalog => self.render_catalog(cx),
            Top::Tape => self.render_tape(cx),
            Top::Queue => self.render_queue(w, cx),
            Top::Artifacts => self.render_artifacts(cx),
            Top::ModelError => self.render_model_error(cx),
        }
    }

    /// The window shelf shows above the closed dock while the pointer is over the dock or the shelf.
    pub(crate) fn shelf_visible(&self) -> bool {
        !self.desk.typing && (self.desk.dock_hover || self.desk.shelf_hover) && !self.running.shelf().is_empty()
    }

    /// The window shelf: a centered row of chips for windows without a dock key and minimized ones
    /// (dimmed). A chip focuses its window, or restores it; past `SHELF_MAX` the rest read "+N".
    /// `rise` is its presence: the row rises out of the Island's top edge (POP) and sinks back into it
    /// (CLOSE). The chips grow with it as whole keys (height and radius scale, the border always runs
    /// round the corners; nothing clips a chip mid-shape), fading in over the last part.
    /// It takes the pointer only while `shown`.
    fn render_shelf(&mut self, vw: f32, top: f32, rise: f32, shown: bool, cx: &mut Context<Self>) -> AnyElement {
        let windows = self.running.shelf();
        let n = windows.len();
        let chip_h = SHELF_CHIP * rise;
        let chip = |text: String| {
            div()
                .flex_none()
                .h(px(chip_h))
                .px(px(8.0))
                .flex()
                .items_center()
                .overflow_hidden()
                .rounded(px((chip_h / 2.0).min(8.0)))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .whitespace_nowrap()
                .font_family(style::mono())
                .text_size(px(10.0))
                .text_color(style::text())
                .child(text)
        };
        // Estimated chip widths (text + padding + border + gap), for the input region.
        let width = |text: &str| text.chars().count() as f32 * MONO_10_CH + 18.0 + 6.0;
        let mut row_w = 0.0;
        let mut chips = Vec::new();
        for (i, w) in windows.into_iter().take(SHELF_MAX).enumerate() {
            let name = if w.title.trim().is_empty() { w.class.trim() } else { w.title.trim() };
            let text = if name.chars().count() > SHELF_LABEL {
                format!("{}…", name.chars().take(SHELF_LABEL - 1).collect::<String>())
            } else {
                name.to_string()
            }
            .sentence();
            row_w += width(&text);
            let minimized = w.minimized();
            chips.push(
                chip(text)
                    .id(("shelf", i))
                    .cursor_pointer()
                    .when(minimized, |c| c.opacity(0.5))
                    .hover(|s| s.border_color(style::edge_lit()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_this, _e, _w, cx| {
                            w.raise();
                            cx.stop_propagation();
                        }),
                    )
                    .into_any_element(),
            );
        }
        if n > SHELF_MAX {
            let text = format!("+{}", n - SHELF_MAX);
            row_w += width(&text);
            chips.push(chip(text).text_color(style::muted()).into_any_element());
        }
        let w = row_w + 10.0;
        let x = (vw - w) / 2.0;
        if shown {
            self.desk.hit.push((x, top, w, SHELF_H));
        }
        div()
            .id("shelf")
            .absolute()
            .left(px(x))
            .top(px(top))
            .w(px(w))
            .h(px(SHELF_H * rise))
            .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                this.desk.shelf_hover = *hovered;
                cx.notify();
            }))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(w))
                    .h(px(SHELF_H * rise))
                    .flex()
                    .items_start()
                    .justify_center()
                    .gap(px(6.0))
                    .opacity(os_ui::motion::ramp(rise, 0.4, 1.0))
                    .children(chips),
            )
            .into_any_element()
    }

    /// The open input's atmosphere: a dark scrim rising from the bottom edge (keeps the voice readable over
    /// tiles and windows) and a soft cold light spilling from the input line down to the screen's edge.
    /// The line sits under the input's last row and brightens while files are dragged over the shell.
    fn render_input_glow(&self, vw: f32, vh: f32, dock_h: f32, rows: usize, openness: f32, dragging: bool) -> Vec<AnyElement> {
        let line_y = vh - dockscale::DOCK_MARGIN - dock_h / 2.0 + rows as f32 * INPUT_ROW / 2.0 + 5.0;
        let (line_x, line_w) = glow_span(vw, self.desk.dock_full_w);
        let scrim_h = dock_h + dockscale::DOCK_MARGIN + 10.0 + crate::voice::PANEL_H + 60.0;
        let scrim = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(scrim_h))
            .opacity(openness)
            .bg(gpui::linear_gradient(
                180.0,
                gpui::linear_color_stop(input_veil(0.0), 0.0),
                gpui::linear_color_stop(input_veil(1.0), 1.0),
            ));
        // Light: a hairline under the text whose glow falls towards the bottom of the screen.
        // A soft pool of cold light below the line: a blurred shadow cast downwards by an invisible bar, so
        // its edges fall off smoothly in every direction (no hard-edged box).
        let wash = div()
            .absolute()
            .left(px(line_x + line_w * 0.15))
            .top(px(line_y + 6.0))
            .w(px(line_w * 0.7))
            .h(px(8.0))
            .opacity(openness)
            .shadow(vec![gpui::BoxShadow {
                color: agent_light(0.26),
                offset: gpui::point(px(0.0), px(40.0)),
                blur_radius: px(80.0),
                spread_radius: px(30.0),
                inset: false,
            }]);
        let light = div()
            .absolute()
            .left(px(line_x))
            .top(px(line_y))
            .w(px(line_w))
            .h(px(1.0))
            .opacity(openness)
            .bg(if dragging { style::agent() } else { gpui::Rgba { a: 0.7, ..style::agent() } })
            .shadow(vec![
                // A tight bright spill right under the line, and a wide faint one reaching the screen's edge.
                gpui::BoxShadow {
                    color: agent_light(0.32),
                    offset: gpui::point(px(0.0), px(10.0)),
                    blur_radius: px(26.0),
                    spread_radius: px(2.0),
                    inset: false,
                },
                gpui::BoxShadow {
                    color: agent_light(0.14),
                    offset: gpui::point(px(0.0), px(44.0)),
                    blur_radius: px(90.0),
                    spread_radius: px(18.0),
                    inset: false,
                },
            ]);
        vec![scrim.into_any_element(), wash.into_any_element(), light.into_any_element()]
    }

    /// The @ / $ picker (the Island's top segment): tiles, files and folders, or skills. Up/Down move
    /// the selection, Tab/Enter pick, Esc hides it.
    fn render_picker(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let picks = self.picks();
        if picks.is_empty() {
            return div().into_any_element();
        }
        let skills = matches!(self.picker.mention, Some(('$', _)));
        let sel = self.picker.sel.min(picks.len() - 1);
        let hint = match picks.get(sel) {
            _ if skills => i18n::t("skill_hint"),
            Some(Pick::Path(f)) if f.dir => i18n::t("mention_hint_dir"),
            _ => i18n::t("mention_hint"),
        };
        let home = home_dir();
        let mono = |size: f32, color: gpui::Rgba, text: String| div().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        let rows: Vec<AnyElement> = picks
            .into_iter()
            .enumerate()
            .map(|(i, pick)| {
                let row = div()
                    .id(("pick", i))
                    .h(px(PICK_ROW))
                    .px(px(12.0))
                    .rounded(px(10.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .when(i == sel, |d| d.bg(style::key()))
                    .hover(|s| s.bg(style::key_hover()));
                let row = match pick {
                    Pick::Tile { id, title } => row
                        .child(mono(12.0, style::text(), format!("@{}", title.sentence())).min_w_0().truncate())
                        .child(mono(10.0, style::faint(), id).flex_none()),
                    Pick::Path(f) => {
                        let parent = f.path.parent().map(|p| display_path(p, &home)).unwrap_or_default();
                        // The parent folder gives way first: a long path never pushes the row past the panel.
                        row.child(mono(12.0, style::text(), f.label()).flex_none().max_w(relative(0.6)).truncate())
                            .child(mono(10.0, style::faint(), parent).min_w_0().truncate())
                    }
                    Pick::Skill(skill) => row
                        .child(mono(12.0, style::text(), format!("${}", skill.name)).flex_none().max_w(px(170.0)).truncate())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(style::sans())
                                .text_size(px(12.0))
                                .text_color(style::muted())
                                .child(skill.description.clone()),
                        )
                        .child(mono(10.0, style::faint(), skill.source.tag().to_string()).flex_none()),
                };
                row.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.pick(i, false, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .into_any_element()
            })
            .collect();
        div()
            .size_full()
            .p(px(6.0))
            .flex()
            .flex_col()
            .child(div().h(px(PICK_HEAD)).px(px(12.0)).flex().items_center().child(mono(10.0, style::muted(), hint.to_string())))
            .children(rows)
            .into_any_element()
    }

    /// The dock segment, laid out live: closed, app keys split evenly around the orb; opening, the keys
    /// fade (SNAP), the orb shrinks from 76 to 44 and slides to the left, and the input appears at 70%
    /// of the width travel. After a submit the sent text fades out where it was typed.
    fn render_dock(&mut self, p: &Placed, t: f32, cx: &mut Context<Self>) -> AnyElement {
        let (w, h) = (p.w, p.h);
        let openness = self.input_openness();
        // The dial listens while the voice does or dictation records.
        let listening = self.desk.listening_until.map_or(false, |u| Instant::now() < u) || self.dictation.recording();
        let tool = self.tool_until.map_or(false, |u| Instant::now() < u);
        let mode = if listening {
            orb::Mode::Listening
        } else {
            match self.shown_state() {
                AgentState::Thinking if tool => orb::Mode::Tool,
                AgentState::Thinking | AgentState::Connecting => orb::Mode::Thinking,
                AgentState::Permission => orb::Mode::Alert,
                AgentState::Offline => orb::Mode::Offline,
                AgentState::Idle => orb::Mode::Idle,
            }
        };
        self.desk.orb.track(mode);
        let (mode, orb_face) = self.orb_face(mode);
        let dims = self.dock_dims();
        let orb_size = (dims.orb - (dims.orb - ORB_OPEN) * openness + self.island.breath.get()).max(24.0);
        let well = orb_size + 6.0;
        let orb_x = (w - well) / 2.0 + (16.0 - (w - well) / 2.0) * openness;

        // The orb is a round key: the keys' face and edge, its lit top edge a hairline crescent (the
        // face over the bevel, 1 px lower), the agent's dial set into it (orb.rs) or the companion
        // character (companion.rs, Settings > Appearance); hovering reads it.
        let dial = match os_ui::mascot::prefs().companion.character() {
            Some(c) => self.companion_view(c, listening, tool, orb_size),
            None => self.desk.orb.dial(mode, orb_size, orb_face),
        };
        let reading = self.desk.orb.reading().words();
        // Outside agents waiting for the user (doorbell.rs): a small red count on the dial's shoulder;
        // a click on it opens the Queue.
        let waiting = self.bell_waiting();
        let bell_count = (waiting > 0).then(|| {
            div()
                .id("orb-bell")
                .absolute()
                .top(px(-2.0))
                .right(px(-2.0))
                .h(px(14.0))
                .min_w(px(14.0))
                .px(px(3.0))
                .rounded_full()
                .bg(style::red())
                .flex()
                .items_center()
                .justify_center()
                .font_family(style::mono())
                .text_size(px(9.0))
                .text_color(style::key())
                .child(waiting.min(99).to_string())
                .tooltip(os_ui::icons::tip(i18n::tf("bell_dial_tip", waiting)))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        if !this.island.queue.open {
                            this.toggle_queue();
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        });
        let face = |top: f32, color| div().absolute().top(px(top)).left_0().size(px(well - 2.0)).rounded_full().bg(color);
        let orb_el = div()
            .id("orb")
            .absolute()
            .left(px(orb_x))
            .top(px((h - well) / 2.0))
            .size(px(well))
            .rounded_full()
            .bg(style::key())
            .border_1()
            .border_color(style::edge())
            .flex()
            .items_center()
            .justify_center()
            .child(face(0.0, style::bevel()))
            .child(face(1.0, style::key()))
            .child(dial)
            .children(bell_count)
            .tooltip(os_ui::icons::tip(reading))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    // The dial's red wedge (the agent needs you): the click opens the Queue.
                    if matches!(this.state, AgentState::Permission) {
                        this.toggle_queue();
                        cx.notify();
                    } else if !this.desk.typing {
                        this.open_input();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                    this.orb_menu(pixels(e.position.x), pixels(e.position.y));
                    cx.stop_propagation();
                    cx.notify();
                }),
            );

        let mut dock = div()
            .id("dock")
            // Hovering the dock reveals the key legends, the rim keys and the window shelf. A leave holds
            // for a moment (`HoverGrace`): a flicker of the pointer's hover never unmounts the rim keys.
            .group("dock")
            .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                this.desk.dock_pointer.set(*hovered, Instant::now());
                this.desk.dock_hover = this.desk.dock_pointer.get(Instant::now());
                cx.notify();
            }))
            .absolute()
            .top(px(p.y))
            .left(px(p.x))
            .w(px(w))
            .h(px(h))
            .overflow_hidden()
            .rounded_t(px(p.top_r))
            .rounded_b(px(p.r));

        // The app keys stay on their closed places around the middle and fade as the dock opens (an odd
        // count leaves the last place on the right empty, so the orb stays centered).
        let keys_alpha = self.island.keys.get();
        if keys_alpha > 0.01 {
            let half = key_slots() / 2;
            let (mid, well_closed, key, gap) = (w / 2.0, dims.well(), dims.key, dims.gap);
            let key_y = (h - (key + dims.plinth)) / 2.0;
            for (i, app) in apps::APPS.iter().enumerate() {
                let x = if i < half {
                    mid - well_closed / 2.0 - gap - (half - i) as f32 * key - (half - 1 - i) as f32 * gap
                } else {
                    mid + well_closed / 2.0 + gap + (i - half) as f32 * (key + gap)
                };
                dock = dock.child(div().absolute().left(px(x)).top(px(key_y)).opacity(keys_alpha).child(self.render_app_key(app, &dims, cx)));
            }
        }
        dock = dock.child(orb_el);
        // The recent conversations' key, set into the orb's rim at the lower right: it shows while the
        // closed dock is hovered or the list is open, and toggles the list.
        let sessions_open = self.island.sessions.open;
        let rim = dims.rim_key;
        if openness < 0.05 && (self.desk.dock_hover || sessions_open) {
            let (cx0, cy0) = (orb_x + well / 2.0, h / 2.0);
            let at = well / 2.0 * 0.76;
            dock = dock.child(
                div()
                    .id("orb-sessions")
                    .absolute()
                    .left(px(cx0 + at - rim / 2.0))
                    .top(px(cy0 + at - rim / 2.0))
                    .size(px(rim))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(if sessions_open { style::key_hover() } else { style::key() })
                    .border_1()
                    .border_color(if sessions_open { style::edge_lit() } else { style::edge() })
                    .cursor_pointer()
                    .hover(|s| s.border_color(style::edge_lit()))
                    .tooltip(os_ui::icons::tip(i18n::t("m_sessions").to_string()))
                    .child(os_ui::icons::icon(if sessions_open { os_ui::icons::Icon::ChevronDown } else { os_ui::icons::Icon::ChevronUp }, (11.0 * dims.scale()).round(), style::text()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.toggle_sessions();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        // The microphone key mirrors it on the lower left: on the hovered closed dock, on the open
        // input, and always while it records or transcribes (dictation.rs).
        if self.mic_key_shown((openness < 0.05 && self.desk.dock_hover) || self.desk.typing) {
            let (cx0, cy0) = (orb_x + well / 2.0, h / 2.0);
            let at = well / 2.0 * 0.76;
            dock = dock.child(self.render_mic_key(cx0 - at - rim / 2.0, cy0 + at - rim / 2.0, rim, t, cx));
        }
        // The artifacts key on the upper right, under the conversations' key's conditions (artifacts.rs).
        if openness < 0.05 && (self.desk.dock_hover || self.artifacts.open) {
            let (left, top) = crate::artifacts::rim_key_at(orb_x + well / 2.0, h / 2.0, well, rim);
            dock = dock.child(self.render_artifacts_key(left, top, rim, cx));
        }
        // The input only once the width has travelled 70% (it takes the keyboard when drawn).
        self.desk.input_shown = self.desk.typing && openness >= 0.7;
        let text_box = || div().absolute().left(px(INPUT_X)).right(px(18.0)).top_0().bottom_0().flex().items_center();
        if self.desk.input_shown {
            dock = dock.child(text_box().opacity(((openness - 0.7) / 0.3).clamp(0.0, 1.0)).child(div().flex_1().min_w_0().child(self.input.clone())));
        }
        if let Some((text, at)) = self.island.swallow.as_ref() {
            let fade = 1.0 - at.elapsed().as_secs_f32() / SWALLOW_FADE.as_secs_f32();
            dock = dock.child(
                text_box()
                    .opacity(fade.clamp(0.0, 1.0))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(style::text()).child(text.clone())),
            );
        }
        dock
            // Files dragged over the dock light it; dropped, they become chips and the input opens. A
            // .tile file asks to be imported instead (portable.rs).
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(style::key_hover()))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _w, cx| {
                for path in paths.paths() {
                    if path.extension().is_some_and(|e| e == "tile") {
                        this.ask_import(&path.to_string_lossy());
                    } else {
                        this.attach(path.clone());
                    }
                }
                cx.notify();
            }))
            // Clicking anywhere on the open dock means "I want to type": the input takes the keyboard.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    if this.desk.typing {
                        this.desk.focus_input = Some(true);
                        cx.notify();
                    }
                }),
            )
            .into_any_element()
    }

    /// The dock needs every frame while it listens, the voice scrolls or leaves, or the agent is busy
    /// or asking (the Island reports its own motion).
    /// The next moment the dock changes by itself while nothing moves: a caption (and the voice panel
    /// reading it), the listening glow, a tool's strip, a whisper or the capture toast running out, a
    /// Live Activity's clock or end.
    pub(crate) fn dock_wake(&self) -> Option<Instant> {
        let now = Instant::now();
        let whisper = self.island.whisper.as_ref().map(|w| w.since + island::WHISPER_TTL);
        [self.caption.as_ref().and_then(|c| c.until), self.desk.listening_until, self.tool_until, whisper, self.toast_wake(), self.island.osd.until(), self.activity_wake(), self.desk.orb.next_frame(), self.companion_wake(), self.plan_wake(), self.desk.dock_pointer.wake(), self.desk.dock_resize.wake()]
            .into_iter()
            .flatten()
            .filter(|t| *t > now)
            .min()
    }

    pub(crate) fn dock_busy(&self) -> bool {
        let listening = self.desk.listening_until.map_or(false, |u| Instant::now() < u);
        listening
            // The microphone key's red square pulses while it records (still with reduced motion or turbo).
            || (self.dictation.recording() && !os_ui::look::look().reduce_motion && !os_ui::look::look().turbo)
            || self.island.voice.moving()
            || self.desk.shelf.moving()
            || self.ws.ui.moving()
            // The orb turns while the agent works; turbo holds it still (orb.rs), so no frames for it.
            // A tool's run (the caption tab's clock); the orb's dial keeps its own capped pace
            // (`dock_wake`).
            || (!os_ui::look::look().turbo && self.tool_until.map_or(false, |u| Instant::now() < u))
    }
}

/// How long a pointer leave of the dock waits before it counts.
const HOVER_GRACE: Duration = Duration::from_millis(180);

/// The dock's hover with a grace on leaving. The rim keys around the orb (conversations, microphone,
/// artifacts) and the key legends show only while the dock is hovered, so a hover that drops for a
/// frame unmounts and remounts them: a visible flicker. Hover drops for a frame when the compositor
/// re-sends the pointer's enter (the surface's input region was committed again, `region_changed`) or
/// when the pointer crosses between the dock's parts; a leave now counts only once it has lasted
/// `HOVER_GRACE`, and an enter inside it cancels it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HoverGrace {
    on: bool,
    left: Option<Instant>,
}

impl HoverGrace {
    pub(crate) fn set(&mut self, hovered: bool, now: Instant) {
        if hovered {
            self.on = true;
            self.left = None;
        } else if self.on && self.left.is_none() {
            self.left = Some(now);
        }
    }

    /// Hovered as the dock should show it at `now`.
    pub(crate) fn get(&mut self, now: Instant) -> bool {
        if self.left.is_some_and(|at| now.saturating_duration_since(at) >= HOVER_GRACE) {
            self.on = false;
            self.left = None;
        }
        self.on
    }

    /// When a pending leave counts (a frame then).
    pub(crate) fn wake(&self) -> Option<Instant> {
        self.left.map(|at| at + HOVER_GRACE)
    }
}

/// The input region in whole px (as the compositor gets it), and whether it differs from the one sent
/// last. Every send commits the surface, and Hyprland then re-checks the pointer's focus: sent each
/// frame, it made the dock's hover drop and come back while the pointer sat still on it.
pub(crate) fn region_changed(last: &Option<Vec<[i32; 4]>>, rects: &[(f32, f32, f32, f32)]) -> Option<Vec<[i32; 4]>> {
    let now: Vec<[i32; 4]> = rects.iter().map(|(x, y, w, h)| [*x as i32, *y as i32, *w as i32, *h as i32]).collect();
    (last.as_ref() != Some(&now)).then_some(now)
}

/// A segment's content layer: `w` wide (and `h` tall unless it measures itself), centered in a
/// segment `seg_w` wide and anchored to its bottom, at `alpha`; it rises the last `REVEAL_SHIFT` px
/// into place as it is revealed.
fn layer(seg_w: f32, w: f32, h: Option<f32>, alpha: f32) -> gpui::Div {
    div()
        .absolute()
        .bottom(px(-(1.0 - alpha) * os_ui::motion::REVEAL_SHIFT))
        .left(px((seg_w - w) / 2.0))
        .w(px(w))
        .when_some(h, |d, h| d.h(px(h)))
        .opacity(alpha)
}

/// The agent's light under the input line: cold ice on the dark themes, the agent blue (fainter) on paper.
fn agent_light(alpha: f32) -> gpui::Hsla {
    let mut c = gpui::Hsla::from(style::agent());
    c.a = if style::is_light() { alpha * 0.6 } else { alpha };
    c
}

/// The veil under the open input: a dark fade on the dark themes; on paper the desk itself, so the
/// caption reads on clean paper instead of a grey smudge.
fn input_veil(t: f32) -> gpui::Rgba {
    if style::is_light() {
        gpui::Rgba { a: 0.92 * t, ..style::bg() }
    } else {
        gpui::Rgba { a: 0.72 * t, ..gpui::rgb(0x000000) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hover_that_drops_for_a_frame_never_unmounts_the_rim_keys() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut h = HoverGrace::default();
        assert!(!h.get(t0));
        h.set(true, t0);
        assert!(h.get(ms(1)));
        // The compositor re-sends the pointer's enter: a leave and an enter one frame apart.
        h.set(false, ms(100));
        assert!(h.get(ms(116)), "still hovered inside the grace");
        assert_eq!(h.wake(), Some(ms(100) + HOVER_GRACE));
        h.set(true, ms(117));
        assert!(h.get(ms(400)) && h.wake().is_none(), "the enter cancelled the leave");
        // A real leave counts once the grace is over, and only then.
        h.set(false, ms(500));
        h.set(false, ms(600));
        assert!(h.get(ms(500) + HOVER_GRACE - Duration::from_millis(1)));
        assert!(!h.get(ms(500) + HOVER_GRACE));
        assert!(h.wake().is_none());
    }

    #[test]
    fn the_input_region_is_sent_only_when_it_changes() {
        let rects = [(10.4, 20.0, 300.0, 92.6), (0.0, 0.0, 40.0, 40.0)];
        let first = region_changed(&None, &rects).expect("the first region is sent");
        let last = Some(first);
        assert_eq!(region_changed(&last, &rects), None, "the same region is not sent again");
        // Sub-pixel motion that rounds to the same px is the same region.
        assert_eq!(region_changed(&last, &[(10.9, 20.2, 300.0, 92.1), (0.0, 0.0, 40.0, 40.0)]), None);
        assert!(region_changed(&last, &[(10.0, 20.0, 340.0, 92.0)]).is_some());
    }

    #[test]
    fn the_layers_above_the_dock_are_one_column() {
        let slots = key_slots();
        for vw in [1024.0, 1280.0, 1536.0, 1920.0, 2560.0] {
            let alone = column(vw, slots, None);
            // Nothing else open: the input, the conversation panel and the picker share the input's width.
            assert_eq!(alone.w, alone.input, "{vw}");
            assert!(alone.input > alone.closed, "{vw}");
            assert!(alone.w <= vw - 120.0 || alone.w == alone.closed + 40.0, "{vw}");
            for cells in [1, 3, 6, 20] {
                let c = column(vw, slots, Some(cells));
                // The strip, the input under it and the panel on it: one width, the strip's or wider.
                assert_eq!(c.w, crate::plan::strip_w(cells, vw).max(c.input), "{vw} {cells}");
                // The input never shrinks while another layer is open.
                assert!(c.w >= alone.w, "{vw} {cells}: {} < {}", c.w, alone.w);
                assert_eq!(c.input, alone.input);
                // Centred on one axis with 60 px to the screen's edges at least.
                assert!(c.w <= (vw - 120.0).max(c.input), "{vw} {cells}");
            }
        }
    }

    #[test]
    fn the_settings_panel_and_the_picker_stay_inside_the_room() {
        use crate::room;
        for h in [720.0, 768.0, 800.0, 900.0, 1080.0] {
            for pct in [75, 100, 150] {
                let pct = dockscale::effective(pct, h);
                let (band, d) = (dockscale::zone(pct), Dims::new(pct));
                let room = room::panel_room(h, band);
                // Settings: detached on the closed dock, held to the room (it scrolls past it).
                let settings = SETTINGS_MAX_H.min(room::stand(room, true));
                let top = h - dockscale::DOCK_MARGIN - d.closed_h - island::DETACH - settings;
                assert!(top >= crate::topbar::BAR_H + room::BAR_GAP, "{h} {pct}: settings' top at {top}");
                // The @ picker at its most rows on the open input with three lines typed.
                let picker = 12.0 + PICK_HEAD + crate::mention::MAX_PICKS as f32 * PICK_ROW;
                let input = OPEN_H + 2.0 * INPUT_ROW;
                assert!(input + picker <= room::reach(room, band), "{h} {pct}");
            }
        }
    }

    #[test]
    fn the_input_light_is_centred_on_the_screen() {
        for (vw, dock_w) in [(1920.0, 640.0), (1280.0, 640.0), (1024.0, 904.0 - 120.0), (1536.0, 640.0)] {
            let (x, w) = glow_span(vw, dock_w);
            assert!((x + w / 2.0 - vw / 2.0).abs() < 1e-3, "{vw}: light centre {}", x + w / 2.0);
        }
    }
}
