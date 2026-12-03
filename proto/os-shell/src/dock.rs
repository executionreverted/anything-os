//! Dock layer, stacked upwards from the dock: the dock itself (app keys + orb, morphing into the text
//! input), the window shelf (windows without a key and minimized ones, while the dock is hovered), the
//! message trail (the conversation's last lines, fading out upwards, with no box), the chip tray, then
//! the @/$ picker or the settings panel. The open input (os_ui's TextInput, 1-3 rows)
//! has no panel: it floats on a dark scrim with a soft light spilling from it down to the bottom of the
//! screen. The dock, open or closed, takes files dropped on it. Also the caption model.
use crate::fx::Fx;
use crate::i18n::Upper;
use crate::desktop::pixels;
use crate::mention::{display_path, Chip, Pick};
use crate::{apps, home_dir, i18n, orb, style, AgentState, Shell};
use gpui::{div, prelude::*, px, AnyElement, Context, ExternalPaths, MouseButton, MouseDownEvent};
use std::time::{Duration, Instant};

const ORB: f32 = 76.0;
const TRAY_H: f32 = 40.0;
/// One row of the text input; the open dock grows by this per extra row.
const INPUT_ROW: f32 = 22.0;
/// Caption ticker strip above the dock.
const STRIP_H: f32 = 36.0;
/// One line of the message trail.
const TRAIL_LINE: f32 = 24.0;
/// Lines the trail shows while the input is open (newest at the bottom).
const TRAIL_OPEN: usize = 5;
/// Opacity of trail lines from the newest upwards: they fade out towards the top.
const TRAIL_FADE: [f32; 5] = [0.95, 0.62, 0.38, 0.22, 0.1];
/// A line pushed out of the top of the trail shreds into this many horizontal strips that drift upwards.
const SHRED_SLICES: usize = 5;
const SHRED_SECS: f32 = 0.45;
/// Window shelf: a chip's height, and the strip the chips sit in (with the air down to the dock, so the
/// pointer moves from the dock onto a chip without leaving the hover area).
const SHELF_CHIP: f32 = 22.0;
const SHELF_H: f32 = SHELF_CHIP + 8.0;
/// Chips on the shelf before the rest collapse into "+N", and characters of a chip's title.
const SHELF_MAX: usize = 8;
const SHELF_LABEL: usize = 18;
/// Advance of a mono 10 px character (sizes the shelf's input region).
const MONO_10_CH: f32 = 6.2;

/// Key places on the closed dock: the keys split evenly around the orb, so an odd count gets one
/// invisible spacer key on the right and the orb always sits in the middle.
fn key_slots() -> usize {
    apps::APPS.len().div_ceil(2) * 2
}

/// One trail line. `key` identifies it across frames (the message index; non-message lines use
/// `NO_KEY` and never shred).
#[derive(Clone, PartialEq)]
pub(crate) struct TrailLine {
    pub key: usize,
    pub label: String,
    pub text: String,
    pub emphasis: bool,
}

const NO_KEY: usize = usize::MAX;

/// A line leaving the top of the trail, shredding upwards.
pub(crate) struct Shred {
    line: TrailLine,
    x: f32,
    y: f32,
    w: f32,
    alpha: f32,
    start: Instant,
}

pub(crate) struct Caption {
    pub label: String,
    pub text: String,
    pub alert: bool,
    /// None: indefinite (while the agent is writing); Some: visible until this instant.
    pub until: Option<Instant>,
    /// When the typewriter started revealing `text` (kept while streamed text only grows).
    pub since: Instant,
    /// A tool is running: the text is a verb followed by a stepped 3-dot progress.
    pub progress: bool,
}

impl Caption {
    /// Characters revealed so far: ~60 chars/s until `window` characters are visible, then reading
    /// speed (~18 chars/s) so a long line ticks past slowly enough to read.
    pub fn revealed(&self, window: usize) -> usize {
        let len = self.text.chars().count();
        if self.progress {
            return len;
        }
        let t = self.since.elapsed().as_secs_f32();
        let fast = (t * 60.0) as usize;
        let n = if fast <= window { fast } else { window + ((t - window as f32 / 60.0) * 18.0) as usize };
        n.min(len)
    }

    pub fn visible(&self) -> bool {
        self.until.map_or(true, |u| Instant::now() < u)
    }
}

impl Shell {
    pub(crate) fn show_caption(&mut self, label: &str, text: &str, alert: bool, secs: f32) {
        // Streaming: the text only grows, so the typewriter keeps going instead of starting over.
        let since = match &self.caption {
            Some(c) if !c.progress && c.label == label && !c.text.is_empty() && text.starts_with(c.text.as_str()) && c.visible() => c.since,
            _ => Instant::now(),
        };
        self.caption = Some(Caption {
            label: label.to_string(),
            text: text.to_string(),
            alert,
            until: if secs > 0.0 { Some(Instant::now() + Duration::from_secs_f32(secs)) } else { None },
            since,
            progress: false,
        });
    }

    /// A tool call is running: "<VERB> ···" with stepped dots, until the next caption.
    pub(crate) fn show_progress(&mut self, label: &str, verb: &str) {
        self.caption = Some(Caption {
            label: label.to_string(),
            text: verb.to_string(),
            alert: false,
            until: None,
            since: Instant::now(),
            progress: true,
        });
    }

    /// The dock opens into the text input, which takes the keyboard.
    pub(crate) fn open_input(&mut self) {
        if !self.desk.typing {
            self.desk.typing = true;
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

    pub(crate) fn refer(&mut self, id: &str) {
        if !self.refs.iter().any(|r| r == id) {
            self.refs.push(id.to_string());
        }
        self.open_input();
    }

    /// Caption ticker strip: a slim module attached above the dock, as wide as the dock. The label
    /// sits left; the text types out in steps (~60 chars/s, timer-driven on the dock surface) and, when
    /// longer than the strip, ticks on at reading speed showing its tail.
    fn render_caption(&mut self, x: f32, y: f32, w: f32) -> Option<AnyElement> {
        let c = self.caption.as_ref().filter(|c| c.visible())?;
        // A permission ask reads "ALLOW?" in ink (the orb carries the red); other alerts are red.
        let label_color = if c.alert && self.permission.is_none() {
            style::red() // red: NEEDS-YOU
        } else if c.alert {
            style::text()
        } else {
            style::muted()
        };
        let label_w = c.label.chars().count() as f32 * 6.2 + 14.0;
        let text_w = (w - 28.0 - label_w - if c.progress { 30.0 } else { 0.0 }).max(40.0);
        // Characters that surely fit (Inter 14px averages ~7.4 px).
        let window = (text_w / 7.4).max(4.0) as usize;
        let chars: Vec<char> = c.text.chars().collect();
        let n = c.revealed(window);
        let overflow = n > window;
        // Overflowing: show a generous tail, right-aligned, clipped on the left (the newest words stay visible).
        let start = if overflow { n.saturating_sub(window * 3 / 2) } else { 0 };
        let shown: String = chars[start..n].iter().collect();
        let text = if c.progress {
            div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(11.0)).text_color(style::text()).child(shown)
        } else {
            div().flex_none().whitespace_nowrap().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(shown)
        };
        // Tool progress: three dots light one by one (4 steps per second), then start over.
        let lit = (c.since.elapsed().as_secs_f32() * 4.0) as usize % 4;
        let progress = c.progress;
        let label = c.label.clone();
        self.desk.caption_window = window;
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(STRIP_H))
                .px(px(14.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .overflow_hidden()
                .rounded(px(12.0))
                .bg(style::tile())
                .border_1()
                .border_color(style::edge())
                .child(div().absolute().top_0().left(px(12.0)).right(px(12.0)).h(px(1.0)).bg(style::bevel()))
                .child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(label_color).child(label))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .overflow_hidden()
                        .when(overflow, |d| d.justify_end())
                        .child(text)
                        .when(progress, |d| {
                            d.child(div().flex_none().flex().gap(px(4.0)).children(
                                (0..3).map(|i| div().size(px(4.0)).rounded_full().bg(if i < lit { style::text() } else { style::faint() })),
                            ))
                        }),
                )
                .into_any_element(),
        )
    }

    /// Updates the dock's morphing width (closed: keys + orb; open: text input). Returns it.
    fn update_dock_width(&mut self, vw: f32, k: f32) -> f32 {
        let slots = key_slots() as f32;
        let closed_w = slots * apps::KEY + slots * 12.0 + ORB + 6.0 + 32.0;
        let full_w = (vw - 120.0).min(640.0).max(closed_w + 40.0);
        let target_w = if self.desk.typing { full_w } else { closed_w };
        if self.desk.dock_w < 1.0 {
            self.desk.dock_w = closed_w;
        }
        self.desk.dock_w += (target_w - self.desk.dock_w) * k;
        if (self.desk.dock_w - target_w).abs() < 0.5 {
            self.desk.dock_w = target_w;
        }
        self.desk.dock_anim = self.desk.dock_w != target_w;
        self.desk.dock_closed_w = closed_w;
        self.desk.dock_full_w = full_w;
        self.desk.dock_w
    }

    /// Dock layer, stacked upwards from the dock: window shelf, caption strip, chip tray, then the
    /// @mention picker or the settings panel. Records pointer-receiving areas in `desk.hit` (the layer-shell input
    /// region; transparent parts, and the caption strip, pass clicks through to windows below).
    pub(crate) fn render_dock_layer(&mut self, vw: f32, vh: f32, t: f32, k: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        self.desk.hit.clear();
        let dock_w = self.update_dock_width(vw, k);
        // The open dock grows upwards with the input's rows.
        let rows = if self.desk.typing { self.input.read(cx).rows() } else { 1 };
        let dock_h = ORB + 16.0 + (rows - 1) as f32 * INPUT_ROW;
        // Top edge of the stack so far.
        let mut top = vh - 24.0 - dock_h;
        // The window shelf grows out of the dock's top edge while the pointer is over either.
        if self.shelf_visible() {
            top -= SHELF_H;
            out.push(self.render_shelf(vw, top, cx));
        } else {
            self.desk.shelf_hover = false;
        }

        // Open input: a scrim from the trail down to the bottom edge, and light spilling from the input.
        let openness = self.input_openness();
        if openness > 0.0 {
            out.extend(self.render_input_glow(vw, vh, dock_h, rows, openness, cx.has_active_drag()));
        }
        // The trail: the conversation's last lines while typing; the caption (1-2 lines) while closed.
        let lines = self.trail_lines();
        let trail_x = (vw - self.desk.dock_full_w) / 2.0;
        if !lines.is_empty() {
            let h = lines.len() as f32 * TRAIL_LINE;
            // Keep clear air between the trail and the orb.
            top -= 26.0 + h;
            self.track_shreds(&lines, trail_x, top);
            out.push(self.render_trail(&lines, trail_x, top, self.desk.dock_full_w));
        } else {
            self.track_shreds(&[], trail_x, top);
        }
        self.desk.shreds.retain(|s| s.start.elapsed().as_secs_f32() < SHRED_SECS);
        out.extend(self.desk.shreds.iter().map(render_shred));
        if lines.is_empty() && self.caption.as_ref().map_or(false, |c| c.visible() && c.progress) {
            top -= 6.0 + STRIP_H;
            if let Some(strip) = self.render_caption((vw - dock_w) / 2.0, top, dock_w) {
                out.push(strip);
            }
        }
        // Chips (tiles, files, skills) live in a tray above, so the input keeps its full width.
        let chips = self.chips();
        if self.desk.typing && !chips.is_empty() {
            let w = (vw - 120.0).min(640.0);
            top -= 8.0 + TRAY_H;
            self.desk.hit.push(((vw - w) / 2.0, top, w, TRAY_H));
            out.push(self.render_chip_tray(chips, w, top, cx));
        }
        if self.settings_open {
            let w = (vw - 120.0).min(560.0);
            self.desk.hit.push(((vw - w) / 2.0, top - 8.0 - 600.0, w, 600.0));
            out.push(
                div()
                    .absolute()
                    .bottom(px(vh - top + 8.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(self.render_settings(vw, cx))
                    .into_any_element(),
            );
        } else {
            let picks = self.picks();
            if !picks.is_empty() {
                out.push(self.render_picker(picks, vw, vh, top, cx));
            }
        }
        out.push(self.render_dock(vw, vh, dock_h, t, cx));
        out
    }

    /// The window shelf shows above the closed dock while the pointer is over the dock or the shelf.
    pub(crate) fn shelf_visible(&self) -> bool {
        !self.desk.typing && (self.desk.dock_hover || self.desk.shelf_hover) && !self.running.shelf().is_empty()
    }

    /// The window shelf: a centered row of chips for windows without a dock key and minimized ones
    /// (dimmed). A chip focuses its window, or restores it; past `SHELF_MAX` the rest read "+N".
    fn render_shelf(&mut self, vw: f32, top: f32, cx: &mut Context<Self>) -> AnyElement {
        let windows = self.running.shelf();
        let n = windows.len();
        let chip = |text: String| {
            div()
                .flex_none()
                .h(px(SHELF_CHIP))
                .px(px(8.0))
                .flex()
                .items_center()
                .rounded(px(8.0))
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
            .upper();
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
        self.desk.hit.push((x, top, w, SHELF_H));
        div()
            .id("shelf")
            .absolute()
            .left(px(x))
            .top(px(top))
            .w(px(w))
            .h(px(SHELF_H))
            .flex()
            .justify_center()
            .gap(px(6.0))
            .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                this.desk.shelf_hover = *hovered;
                cx.notify();
            }))
            .children(chips)
            .into_any_element()
    }

    /// 0 = closed dock, 1 = fully open input (follows the dock's width morph).
    fn input_openness(&self) -> f32 {
        let (w, closed, full) = (self.desk.dock_w, self.desk.dock_closed_w, self.desk.dock_full_w);
        if full <= closed {
            return 0.0;
        }
        ((w - closed) / (full - closed)).clamp(0.0, 1.0)
    }

    /// Trail lines, oldest first: (label, text, emphasis). While typing: the last turns of the
    /// conversation plus a running tool; while closed: only the current caption (up to 2 lines).
    fn trail_lines(&self) -> Vec<TrailLine> {
        let one_line = |t: &str| t.replace("**", "").split_whitespace().collect::<Vec<_>>().join(" ");
        let caption = self.caption.as_ref().filter(|c| c.visible());
        if !self.desk.typing {
            // Closed: the caption alone, typed out, at most two lines (a progress verb stays on the strip).
            let Some(c) = caption.filter(|c| !c.progress) else { return Vec::new() };
            let shown: String = c.text.chars().take(c.revealed(self.desk.caption_window)).collect();
            let shown = one_line(&shown);
            let width = self.desk.caption_window.max(20);
            let chars: Vec<char> = shown.chars().collect();
            let mut out = Vec::new();
            if chars.len() > width {
                // Two lines: the tail of the text, split at a word boundary near the middle.
                let tail: String = chars[chars.len().saturating_sub(width * 2)..].iter().collect();
                // Split at the first space past the middle; without one, at the middle character (always a char
                // boundary: byte offsets would cut Turkish letters in half).
                let mid_char = tail.chars().count() / 2;
                let middle = tail.char_indices().nth(mid_char).map_or(tail.len(), |(i, _)| i);
                let cut = tail.char_indices().filter(|(_, ch)| *ch == ' ').map(|(i, _)| i).find(|i| *i >= middle).unwrap_or(middle);
                out.push(TrailLine { key: NO_KEY, label: c.label.clone(), text: tail[..cut].trim().to_string(), emphasis: c.alert });
                out.push(TrailLine { key: NO_KEY, label: String::new(), text: tail[cut..].trim().to_string(), emphasis: c.alert });
            } else {
                out.push(TrailLine { key: NO_KEY, label: c.label.clone(), text: shown, emphasis: c.alert });
            }
            if self.permission.is_some() {
                out.push(TrailLine { key: NO_KEY, label: String::new(), text: i18n::t("permission_keys").to_string(), emphasis: false });
            }
            return out;
        }
        let mut out: Vec<TrailLine> = self
            .messages
            .iter()
            .enumerate()
            // The OS's own prompts ("[OS]", "[OS event]", "[OS heartbeat]") are not part of the conversation.
            .filter(|(_, (role, text))| !matches!(role, crate::Role::System) && !text.trim().is_empty() && !text.trim_start().starts_with("[OS"))
            .rev()
            .take(TRAIL_OPEN)
            .map(|(key, (role, text))| {
                // The user's own turns carry only what they typed (references are appended after a blank line).
                let text = text.split("\n\n[").next().unwrap_or(text);
                let label = if matches!(role, crate::Role::User) { i18n::t("you") } else { i18n::t("agent") };
                TrailLine { key, label: label.to_string(), text: one_line(text), emphasis: !matches!(role, crate::Role::User) }
            })
            .collect();
        out.reverse();
        if let Some(c) = caption.filter(|c| c.progress) {
            out.push(TrailLine { key: NO_KEY, label: c.label.clone(), text: format!("{} ···", c.text), emphasis: false });
        }
        // A pending permission ask stays readable with the input open: the request, then its keys.
        if self.permission.is_some() {
            if let Some(c) = caption.filter(|c| c.alert) {
                out.push(TrailLine { key: NO_KEY, label: c.label.clone(), text: c.text.clone(), emphasis: true });
            }
            out.push(TrailLine { key: NO_KEY, label: String::new(), text: i18n::t("permission_keys").to_string(), emphasis: false });
        }
        let n = out.len();
        out.into_iter().skip(n.saturating_sub(TRAIL_OPEN)).collect()
    }

    /// Lines with no box: newest at the bottom at full ink, older ones fading out upwards.
    /// Click-through (not part of the input region).
    fn render_trail(&self, lines: &[TrailLine], x: f32, y: f32, w: f32) -> AnyElement {
        let n = lines.len();
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .flex()
            .flex_col()
            .children(lines.iter().enumerate().map(|(i, line)| trail_row(line).opacity(trail_alpha(n - 1 - i))))
            .into_any_element()
    }

    /// Notices the conversation line that scrolled out of the top of the open trail and starts its
    /// shred. Only message lines shred, and only while the input is open (the closed caption types out
    /// in place, so its text changing is not a line leaving).
    fn track_shreds(&mut self, lines: &[TrailLine], x: f32, top: f32) {
        if self.desk.typing && !lines.is_empty() {
            let newest_left = lines.iter().map(|l| l.key).filter(|k| *k != NO_KEY).min();
            let n = self.desk.trail_prev.len();
            for (i, prev) in self.desk.trail_prev.iter().enumerate() {
                let gone = prev.key != NO_KEY && newest_left.map_or(false, |k| prev.key < k) && !lines.iter().any(|l| l.key == prev.key);
                if gone {
                    self.desk.shreds.push(Shred {
                        line: prev.clone(),
                        x,
                        y: self.desk.trail_prev_top + i as f32 * TRAIL_LINE,
                        w: self.desk.dock_full_w,
                        alpha: trail_alpha(n - 1 - i),
                        start: Instant::now(),
                    });
                }
            }
        }
        self.desk.trail_prev = if self.desk.typing { lines.to_vec() } else { Vec::new() };
        self.desk.trail_prev_top = top;
    }

    /// The open input's atmosphere: a dark scrim rising from the bottom edge (keeps the trail readable over
    /// tiles and windows) and a soft cold light spilling from the input line down to the screen's edge.
    /// The line sits under the input's last row and brightens while files are dragged over the shell.
    fn render_input_glow(&self, vw: f32, vh: f32, dock_h: f32, rows: usize, openness: f32, dragging: bool) -> Vec<AnyElement> {
        let w = self.desk.dock_full_w;
        let x = (vw - w) / 2.0;
        let line_y = vh - 24.0 - dock_h / 2.0 + rows as f32 * INPUT_ROW / 2.0 + 5.0;
        // The line starts right of the orb (dock padding + the open orb's well + gap) so the light never touches it.
        let line_x = x + 16.0 + 44.0 + 6.0 + 18.0;
        let line_w = (x + w - 24.0 - line_x).max(0.0);
        let scrim_h = dock_h + 24.0 + 10.0 + TRAIL_OPEN as f32 * TRAIL_LINE + 60.0;
        let scrim = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(scrim_h))
            .opacity(openness)
            .bg(gpui::linear_gradient(
                180.0,
                gpui::linear_color_stop(gpui::rgba(0x00000000), 0.0),
                gpui::linear_color_stop(gpui::rgba(0x000000b8), 1.0),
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
                color: gpui::hsla(0.62, 0.55, 0.88, 0.26),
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
            .bg(gpui::rgba(if dragging { 0xf4f7ffff } else { 0xe4ecff8c }))
            .shadow(vec![
                // A tight bright spill right under the line, and a wide faint one reaching the screen's edge.
                gpui::BoxShadow {
                    color: gpui::hsla(0.62, 0.6, 0.92, 0.32),
                    offset: gpui::point(px(0.0), px(10.0)),
                    blur_radius: px(26.0),
                    spread_radius: px(2.0),
                    inset: false,
                },
                gpui::BoxShadow {
                    color: gpui::hsla(0.62, 0.5, 0.9, 0.14),
                    offset: gpui::point(px(0.0), px(44.0)),
                    blur_radius: px(90.0),
                    spread_radius: px(18.0),
                    inset: false,
                },
            ]);
        vec![scrim.into_any_element(), wash.into_any_element(), light.into_any_element()]
    }

    /// The @ / $ picker on top of the stack: tiles, files and folders, or skills. Up/Down move the
    /// selection, Tab/Enter pick, Esc hides it.
    fn render_picker(&mut self, picks: Vec<Pick>, vw: f32, vh: f32, top: f32, cx: &mut Context<Self>) -> AnyElement {
        let skills = matches!(self.picker.mention, Some(('$', _)));
        let sel = self.picker.sel.min(picks.len() - 1);
        let hint = match picks.get(sel) {
            _ if skills => i18n::t("skill_hint"),
            Some(Pick::Path(f)) if f.dir => i18n::t("mention_hint_dir"),
            _ => i18n::t("mention_hint"),
        };
        let w = if skills { 480.0 } else { 380.0 };
        let h = 44.0 + picks.len() as f32 * 36.0;
        self.desk.hit.push(((vw - w) / 2.0, top - 8.0 - h, w, h));
        let home = home_dir();
        let mono = |size: f32, color: gpui::Rgba, text: String| div().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        let rows: Vec<AnyElement> = picks
            .into_iter()
            .enumerate()
            .map(|(i, pick)| {
                let row = div()
                    .id(("pick", i))
                    .h(px(36.0))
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
                        .child(mono(12.0, style::text(), format!("@{}", title.upper())).min_w_0().truncate())
                        .child(mono(10.0, style::faint(), id).flex_none()),
                    Pick::Path(f) => {
                        let parent = f.path.parent().map(|p| display_path(p, &home)).unwrap_or_default();
                        row.child(mono(12.0, style::text(), f.label()).min_w_0().truncate()).child(mono(10.0, style::faint(), parent).flex_none())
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
            .absolute()
            .bottom(px(vh - top + 8.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .w(px(w))
                    .p(px(6.0))
                    .flex()
                    .flex_col()
                    .rounded(px(16.0))
                    .bg(style::tile())
                    .border_1()
                    .border_color(gpui::rgb(0x3a3a3a))
                    .child(div().h(px(30.0)).px(px(12.0)).flex().items_center().child(mono(10.0, style::muted(), hint.to_string())))
                    .children(rows),
            )
            .into_any_element()
    }

    /// A row of chips for what goes with the next message (tiles "@TITLE", files "name" or "folder/",
    /// skills "$name"); click removes one; overflow collapses into "+N".
    fn render_chip_tray(&self, chips: Vec<Chip>, w: f32, top: f32, cx: &mut Context<Self>) -> AnyElement {
        let max_chips = ((w - 120.0) / 150.0).floor().max(1.0) as usize;
        let n = chips.len();
        let armed = if self.desk.armed_ref { chips.last().cloned() } else { None };
        let shown: Vec<Chip> = chips.into_iter().take(if n > max_chips { max_chips - 1 } else { n }).collect();
        let hidden = n - shown.len();
        let chip = |label: String| {
            div()
                .flex_none()
                .max_w(px(150.0))
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(8.0))
                .bg(style::key())
                .border_1()
                .border_color(style::edge())
                .font_family(style::mono())
                .text_size(px(10.0))
                .text_color(style::text())
                .child(div().min_w_0().truncate().child(label))
        };
        let mut row = div()
            .w(px(w))
            .h(px(TRAY_H))
            .px(px(14.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(14.0))
            .bg(style::tile())
            .border_1()
            .border_color(style::edge())
            .child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(style::faint()).child(format!("{n:02}")));
        for (i, item) in shown.into_iter().enumerate() {
            let label = match &item {
                Chip::Tile(id) => format!("@{}", self.canvas.views.get(id).map(|v| v.title.clone()).unwrap_or_else(|| id.clone()).upper()),
                Chip::File(path) => self.files.iter().find(|f| &f.path == path).map(|f| f.label()).unwrap_or_default(),
                Chip::Skill(path) => self.skill_refs.iter().find(|s| &s.path == path).map(|s| format!("${}", s.name)).unwrap_or_default(),
            };
            let is_armed = armed.as_ref() == Some(&item);
            row = row.child(
                chip(label)
                    .when(is_armed, |c| c.border_color(style::red())) // red: DESTRUCTIVE
                    .id(("chip", i))
                    .cursor_pointer()
                    .hover(|s| s.border_color(style::edge_lit()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.remove_chip(&item);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            );
        }
        if hidden > 0 {
            row = row.child(chip(format!("+{hidden}")).text_color(style::muted()));
        }
        row = row.child(div().flex_1()).child(
            div()
                .id("chips-clear")
                .flex_none()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(style::key_hover()))
                .font_family(style::mono())
                .text_size(px(10.0))
                .text_color(style::faint())
                .child(i18n::t("clear"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.clear_chips();
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ),
        );
        div().absolute().top(px(top)).left_0().right_0().flex().justify_center().child(row).into_any_element()
    }

    fn render_dock(&mut self, vw: f32, vh: f32, dock_h: f32, t: f32, cx: &mut Context<Self>) -> AnyElement {
        let (w, closed_w, full_w) = (self.desk.dock_w, self.desk.dock_closed_w, self.desk.dock_full_w);
        // 0 = closed (apps + orb), 1 = fully open text input
        let openness = ((w - closed_w) / (full_w - closed_w)).clamp(0.0, 1.0);
        let listening = self.desk.listening_until.map_or(false, |u| Instant::now() < u);

        let tool = self.tool_until.map_or(false, |u| Instant::now() < u);
        let mode = if listening {
            orb::Mode::Listening
        } else {
            match self.state {
                AgentState::Thinking if tool => orb::Mode::Tool,
                AgentState::Thinking | AgentState::Connecting => orb::Mode::Thinking,
                AgentState::Permission => orb::Mode::Alert,
                AgentState::Offline => orb::Mode::Offline,
                AgentState::Idle => orb::Mode::Idle,
            }
        };
        let orb_size = ORB - (ORB - 44.0) * openness;
        let x = (vw - w) / 2.0;
        let y = vh - 24.0 - dock_h;
        self.desk.hit.push((x, y, w, dock_h));

        // The orb sits in a recessed well, like a grille set into the module.
        let orb_el = div()
            .flex_none()
            .size(px(orb_size + 6.0))
            .rounded_full()
            .bg(style::bg())
            .border_1()
            .border_color(style::edge())
            .flex()
            .items_center()
            .justify_center()
            .child(self.desk.orb.sphere(t, mode, orb_size))
            .id("orb")
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _e, _w, cx| {
                    if !this.desk.typing {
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
            // Hovering the dock reveals the key legends and the window shelf.
            .group("dock")
            .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                this.desk.dock_hover = *hovered;
                cx.notify();
            }))
            .absolute()
            .top(px(y))
            .left(px(x))
            .w(px(w))
            .h(px(dock_h))
            .flex()
            .items_center()
            .overflow_hidden()
            .rounded(px(22.0))
            // The closed dock is a solid strip; opening, its body fades away and the input floats free.
            .bg(gpui::Rgba { a: 1.0 - openness, ..style::tile() })
            .border_1()
            .border_color(gpui::Rgba { a: 1.0 - openness, ..style::edge() })
            .px(px(16.0))
            .child(div().absolute().top_0().left(px(22.0)).right(px(22.0)).h(px(1.0)).opacity(1.0 - openness).bg(style::bevel()));

        if openness < 0.05 {
            // Closed: a hardware strip, app keys split evenly around the orb (see `key_slots`: an odd count
            // gets an invisible spacer key at the right end, so the orb stays centered).
            let half = key_slots() / 2;
            let left: Vec<AnyElement> = apps::APPS[..half].iter().map(|a| self.render_app_key(a, cx)).collect();
            let mut right: Vec<AnyElement> = apps::APPS[half..].iter().map(|a| self.render_app_key(a, cx)).collect();
            if right.len() < half {
                right.push(div().flex_none().w(px(apps::KEY)).h(px(apps::KEY + apps::PLINTH)).into_any_element());
            }
            dock = dock.justify_center().gap(px(12.0)).children(left).child(orb_el).children(right);
        } else {
            dock = dock.gap(px(14.0)).child(orb_el);

        }
        // The input only when nearly fully open.
        self.desk.input_shown = self.desk.typing && openness > 0.92;
        if self.desk.input_shown {
            dock = dock.child(div().flex_1().min_w_0().mr(px(12.0)).child(self.input.clone()));
        }
        dock
            // Files dragged over the dock light its border; dropped, they become chips and the input opens.
            .drag_over::<ExternalPaths>(|s, _, _, _| s.border_color(style::text()))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _w, cx| {
                for path in paths.paths() {
                    this.attach(path.clone());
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

    /// The dock needs every frame while it morphs, listens, shreds a line, or the agent is busy or asking.
    pub(crate) fn dock_busy(&self) -> bool {
        let listening = self.desk.listening_until.map_or(false, |u| Instant::now() < u);
        self.desk.dock_anim
            || listening
            || !self.desk.shreds.is_empty()
            || matches!(self.state, AgentState::Thinking | AgentState::Connecting | AgentState::Permission)
    }
}

fn trail_alpha(age: usize) -> f32 {
    TRAIL_FADE[age.min(TRAIL_FADE.len() - 1)]
}

/// One trail line: a mono label column and the text, never wrapping.
fn trail_row(line: &TrailLine) -> gpui::Div {
    div()
        .h(px(TRAIL_LINE))
        .px(px(22.0))
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .flex_none()
                .min_w(px(64.0))
                .whitespace_nowrap()
                .font_family(style::mono())
                .text_size(px(style::size::LABEL))
                .text_color(style::muted())
                .child(line.label.upper()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(style::sans())
                .text_size(px(style::size::BODY))
                .text_color(if line.emphasis { style::text() } else { style::muted() })
                .child(line.text.clone()),
        )
}

/// A leaving line cut into horizontal strips: each strip is a clipped window onto the same row, drifting
/// up at its own speed with a little sideways jitter while it fades. Upper strips fly faster, so the line
/// tears from the top. Pure layout (clipping + offsets), no shader.
fn render_shred(s: &Shred) -> AnyElement {
    let p = (s.start.elapsed().as_secs_f32() / SHRED_SECS).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - p) * (1.0 - p);
    let slice_h = TRAIL_LINE / SHRED_SLICES as f32;
    let strips = (0..SHRED_SLICES).map(move |i| {
        // A stable pseudo-random jitter per line and strip.
        let seed = ((s.line.key as u64).wrapping_mul(2654435761).wrapping_add(i as u64 * 40503) % 1000) as f32 / 500.0 - 1.0;
        let lift = (SHRED_SLICES - i) as f32 * 7.0 + 10.0 + seed.abs() * 8.0;
        let dy = -ease * lift;
        let dx = seed * ease * 14.0;
        div()
            .absolute()
            .left(px(dx))
            .top(px(i as f32 * slice_h + dy))
            .w(px(s.w))
            .h(px(slice_h))
            .overflow_hidden()
            .opacity(s.alpha * (1.0 - p))
            .child(trail_row(&s.line).absolute().left_0().top(px(-(i as f32) * slice_h)).w(px(s.w)))
    });
    div().absolute().left(px(s.x)).top(px(s.y)).w(px(s.w)).h(px(TRAIL_LINE)).children(strips).into_any_element()
}
