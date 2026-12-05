//! Interactive components: Checklist, Toggle, Slider, Segmented and Input write the tile's state;
//! Actions is a row of next-step chips: each asks the agent (prompt, with an optional confirm question
//! for a destructive step), runs an allowed argv (run) or acts locally (url, file, copy, refresh).
//!
//! State: each interactive element has a `key`; what the user sets is kept by the host under that key
//! in the tile's state.json (bindable as `{{state.<key>}}`, visible to the agent in list_ui). The
//! element's own `value` (a Checklist item's `done`) is the default until the user changes it.
//! `on_change: "agent"` also tells the agent in one sentence ("Tile "x": the user set Units to "°F".").
//! Inside a Form a field keeps its value in the form's draft (`<form key>.<key>`, see apps.rs), and an
//! Input's Enter saves the form; outside one, an Input's `do` runs after Enter (ops.rs).
//!   {"type":"Checklist","props":{"key":"todo","items":["Milk",{"id":"b","text":"Bread","done":true}]}}
//!   {"type":"Toggle","props":{"key":"lights","label":"Lights","value":true}}
//!   {"type":"Slider","props":{"key":"vol","label":"Volume","min":0,"max":100,"step":5,"value":40,"unit":"%"}}
//!   {"type":"Segmented","props":{"key":"units","options":["°C","°F"],"value":"°C","on_change":"agent"}}
//!   {"type":"Input","props":{"key":"q","label":"Ask","placeholder":"a city","on_change":"agent"}}
//!   {"type":"Actions","props":{"items":[{"label":"Summarize","prompt":"Summarize this thread"},
//!     {"label":"Next","run":["playerctl","next"]},{"label":"Open","url":"https://example.org"}]}}
use crate::action::{self, Run};
use crate::ops::{self, Op};
use crate::check::Lint;
use crate::props;
use crate::render::Ren;
use crate::{GenuiHost, RunState};
use gpui::{canvas, div, prelude::*, px, AnyElement, Bounds, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, SharedString};
use os_ui::icons::{icon, Icon};
use os_ui::style;
use serde_json::{Map, Value};
use std::cell::Cell;
use std::rc::Rc;

/// What the user changed in an interactive element.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub artifact: String,
    /// The element's `key`: the state entry it writes.
    pub key: String,
    pub value: Value,
    /// `on_change: "agent"`: the sentence that tells the agent (only on a commit).
    pub tell: Option<String>,
    /// A final change (a press, a released drag, a submit) the host saves; a drag in progress is not.
    pub commit: bool,
}

/// An Input element, for the host's editable field.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub artifact: String,
    pub key: String,
    pub placeholder: String,
    /// What the field is called in the sentence to the agent (its label, or its key).
    pub subject: String,
    pub agent: bool,
    /// A Form's field: every edit goes to the draft as it is typed (saved with the form).
    pub live: bool,
    /// What Enter does after keeping the text: the form's save, or the Input's own `do`.
    pub ops: Vec<Op>,
    /// The text kept in the state now: what the field shows when it opens and what Escape puts back.
    pub value: String,
    /// A text area (`multiline`): Enter breaks the line, Ctrl+Enter or a click elsewhere saves.
    pub multiline: bool,
    /// What Escape does after putting the kept text back (the Input's `cancel`).
    pub cancel: Vec<Op>,
    /// The field is shown only in a state (`when`): when it appears, it takes the keyboard.
    pub autofocus: bool,
    /// A note (`autosave`): what is typed is kept a moment after the typing stops and when the field lets
    /// go of the keyboard; Escape only leaves the field (nothing is put back) and Enter breaks the line.
    pub autosave: bool,
    /// The rows of text the field shows at most (it scrolls past them); 0 for the usual (1, or 3 in a
    /// text area).
    pub rows: usize,
}

impl Field {
    /// The same element (its value and its rows aside): the host keeps its editor, refreshes the text and
    /// sets the rows (a note tile resized keeps its editor, caret and undo).
    pub fn same_element(&self, other: &Field) -> bool {
        let bare = |f: &Field| Field { value: String::new(), rows: 0, ..f.clone() };
        bare(self) == bare(other)
    }

    /// The change an autosave makes: the text as typed (a note keeps its spacing and line ends), kept
    /// quietly (no sentence to the agent: the heartbeat reads notes).
    pub fn keep(&self, text: String) -> Change {
        Change { artifact: self.artifact.clone(), key: self.key.clone(), value: Value::String(text), tell: None, commit: true }
    }

    /// Escape: the kept text goes back into the field (a `live` field's draft too), then `cancel` runs.
    pub fn restore(&self) -> Change {
        Change { artifact: self.artifact.clone(), key: self.key.clone(), value: Value::String(self.value.clone()), tell: None, commit: self.live }
    }

    /// The change a submitted text makes.
    pub fn submit(&self, text: String) -> Change {
        let tell = self.agent.then(|| format!("Tile \"{}\": the user entered \"{text}\" in {}.", self.artifact, self.subject));
        Change { artifact: self.artifact.clone(), key: self.key.clone(), value: Value::String(text), tell, commit: true }
    }
}

/// A Checklist's box: outlined, or filled with a check when done (a note's `- [x]` too).
pub(crate) fn tick(done: bool, pal: &crate::Palette) -> gpui::Div {
    let tick = div().size(px(14.0)).flex_none().rounded(px(4.0)).border_1().flex().items_center().justify_center();
    if done {
        tick.bg(pal.fg).border_color(pal.fg).child(icon(Icon::Check, 11.0, pal.bg))
    } else {
        tick.border_color(pal.faint)
    }
}

/// Height of a Checklist row and the gap between rows.
pub(crate) const CHECK_ROW: f32 = 20.0;
pub(crate) const CHECK_GAP: f32 = 8.0;
/// A Toggle row, a Slider track, a Segmented bar, an Input field and an Actions chip row.
pub(crate) const TOGGLE_H: f32 = 24.0;
pub(crate) const SLIDER_H: f32 = 16.0;
/// A Stepper's row: its two square keys and the number between them.
pub(crate) const STEPPER_H: f32 = 28.0;
pub(crate) const SEGMENTED_H: f32 = 28.0;
pub(crate) const INPUT_H: f32 = 34.0;
/// A multiline Input: three lines of 22 px and the field's padding (it fits a 2x1 tile's body, 74 px).
pub(crate) const INPUT_AREA_H: f32 = 3.0 * 22.0 + 8.0;
pub const CHIP_H: f32 = 26.0;
/// A label line above a Slider, Segmented or Input (with its gap).
pub(crate) const FIELD_LABEL: f32 = 22.0;
/// At most this many Actions chips are drawn.
pub const ACTIONS_MAX: usize = 3;
/// Space a chip takes besides its label: padding, border and the gap after it.
pub(crate) const CHIP_EXTRA: f32 = 26.0;
/// Chip label size, and its icon with the gap after it.
pub(crate) const CHIP_TEXT: f32 = 10.0;
pub(crate) const CHIP_ICON: f32 = 12.0;

/// "the user set Volume to 40" values: strings quoted, numbers and booleans as they are.
fn shown(v: &Value) -> String {
    match v {
        Value::String(s) => format!("\"{s}\""),
        other => other.to_string(),
    }
}

/// What the agent calls the element: its label, or its key.
fn subject(el: &Value) -> String {
    match props::text(el, "label") {
        l if l.is_empty() => props::text(el, "key"),
        l => l,
    }
}

fn tells_agent(el: &Value) -> bool {
    props::s(el, "on_change") == "agent"
}

/// A Checklist item's id (its `id`, else its text) and text.
pub(crate) fn check_item(it: &Value) -> (String, String, bool) {
    match it {
        Value::Object(o) => {
            let text = props::display(o.get("text").unwrap_or(&Value::Null));
            let id = o.get("id").map(props::display).filter(|s| !s.is_empty()).unwrap_or_else(|| text.clone());
            (id, text, o.get("done").and_then(Value::as_bool).unwrap_or(false))
        }
        other => {
            let t = props::display(other);
            (t.clone(), t, false)
        }
    }
}

/// Slider bounds and step: (min, max, step), never empty.
pub(crate) fn slider_range(el: &Value) -> (f64, f64, f64) {
    let min = props::num(el, "min").unwrap_or(0.0);
    let max = props::num(el, "max").unwrap_or(100.0).max(min + 1e-9);
    let step = props::num(el, "step").filter(|s| *s > 0.0).unwrap_or(1.0);
    (min, max, step)
}

/// The value at `frac` (0..1) of the track, snapped to the step; whole steps stay integers in JSON.
pub(crate) fn slider_value((min, max, step): (f64, f64, f64), frac: f32) -> Value {
    let raw = min + frac.clamp(0.0, 1.0) as f64 * (max - min);
    let v = (min + ((raw - min) / step).round() * step).clamp(min, max);
    if step.fract() == 0.0 && min.fract() == 0.0 {
        Value::from(v.round() as i64)
    } else {
        Value::from((v * 1e6).round() / 1e6)
    }
}

/// A Stepper's bounds and step: (min, max, step); without bounds 0 to 9999 by 1.
pub(crate) fn stepper_range(el: &Value) -> (f64, f64, f64) {
    let min = props::num(el, "min").unwrap_or(0.0);
    let max = props::num(el, "max").unwrap_or(9999.0).max(min);
    let step = props::num(el, "step").filter(|s| *s > 0.0).unwrap_or(1.0);
    (min, max, step)
}

/// A Stepper's number as JSON: whole steps stay integers.
pub(crate) fn stepper_value((min, _, step): (f64, f64, f64), v: f64) -> Value {
    if step.fract() == 0.0 && min.fract() == 0.0 && v.fract() == 0.0 {
        Value::from(v as i64)
    } else {
        Value::from((v * 1e6).round() / 1e6)
    }
}

/// The value one step from `v` (`dir` -1 or 1), kept within the bounds; None when `v` is already at
/// the bound that way (the key does nothing).
pub(crate) fn stepper_next(range: (f64, f64, f64), v: f64, dir: f64) -> Option<Value> {
    let (min, max, step) = range;
    let next = ((v + dir * step) * 1e6).round() / 1e6;
    let next = next.clamp(min, max);
    (next != v).then(|| stepper_value(range, next))
}

/// Segmented options as (value, label).
pub(crate) fn options(el: &Value) -> Vec<(Value, String)> {
    props::items(el, "options")
        .iter()
        .map(|o| match o {
            Value::Object(m) => {
                let v = m.get("value").cloned().unwrap_or(Value::Null);
                let label = m.get("label").map(props::display).unwrap_or_else(|| props::display(&v));
                (v, label)
            }
            other => (other.clone(), props::display(other)),
        })
        .collect()
}

/// A next step that stays on the machine: no agent turn, nothing destructive.
#[derive(Clone, Debug, PartialEq)]
pub enum Local {
    /// An http(s) address, opened the way the host opens agent links.
    Url(String),
    /// A file or folder (absolute or ~/), opened with its default app.
    File(String),
    Copy(String),
    /// Refetch the tile's source (a tile without one asks the agent).
    Refresh,
    /// Open the tile's edit sheet at this field (a kit param's name, `day:YYYY-MM-DD` for a calendar's
    /// day; empty: at the top). The user's own way to change the tile, no agent.
    Edit(String),
}

impl Local {
    /// The local step an item (an Actions chip or a menu item) names: `url`, `file`, `copy` or
    /// `refresh: true`.
    pub fn of(item: &Value) -> Option<Local> {
        let text = |k: &str| item.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
        if let Some(u) = text("url").filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
            Some(Local::Url(u))
        } else if let Some(f) = text("file").filter(|f| f.starts_with('/') || f.starts_with("~/")) {
            Some(Local::File(f))
        } else if let Some(c) = text("copy") {
            Some(Local::Copy(c))
        } else if let Some(f) = item.get("edit").and_then(Value::as_str) {
            Some(Local::Edit(f.trim().to_string()))
        } else {
            (item.get("refresh").and_then(Value::as_bool) == Some(true)).then_some(Local::Refresh)
        }
    }
}

/// What an Actions chip or a Keypad key does.
#[derive(Clone)]
pub(crate) enum Act {
    /// Asks the agent; `confirm` is the question the user answers first.
    Prompt { prompt: String, confirm: Option<String> },
    Run(Run),
    /// Operations on the tile's state (ops.rs).
    Ops(Vec<Op>),
    Local(Local),
    /// A `run` the allowlist refused, or no action at all: the chip does nothing.
    Refused,
}

impl Act {
    pub(crate) fn of(item: &Value) -> Act {
        if let Some(todo) = item.get("do").filter(|r| !r.is_null()) {
            return ops::parse(todo).map_or(Act::Refused, Act::Ops);
        }
        if let Some(run) = item.get("run").filter(|r| !r.is_null()) {
            return action::parse(run).map_or(Act::Refused, Act::Run);
        }
        if let Some(p) = item.get("prompt").and_then(Value::as_str).filter(|p| !p.trim().is_empty()) {
            let confirm = item.get("confirm").and_then(Value::as_str).map(str::trim).filter(|c| !c.is_empty()).map(String::from);
            return Act::Prompt { prompt: p.to_string(), confirm };
        }
        Local::of(item).map_or(Act::Refused, Act::Local)
    }
}

impl<H: GenuiHost> Ren<'_, H> {
    /// Where the element keeps its value: its `key`, inside a Form under the form's draft.
    fn field_key(&self, el: &Value) -> String {
        let key = props::text(el, "key");
        match self.form.borrow().as_ref() {
            Some(f) if !key.is_empty() => format!("{}.{key}", f.key),
            _ => key,
        }
    }

    /// The element's value in the tile's state.
    fn current(&self, el: &Value) -> Option<&Value> {
        let key = self.field_key(el);
        if key.is_empty() {
            return None;
        }
        self.state_at(&key)
    }

    fn change(&self, el: &Value, value: Value, tell: Option<String>, commit: bool) -> Change {
        Change { artifact: self.sc.artifact.to_string(), key: self.field_key(el), value, tell, commit }
    }

    /// A pill key that sends a prompt or runs an allowed action. A run chip stays down while it runs and
    /// shows the NEEDS-YOU red when it failed.
    pub(crate) fn chip(&self, id: String, label: &str, icon: &str, act: Act, cx: &mut Context<H>) -> gpui::Stateful<gpui::Div> {
        let pal = *self.pal();
        let state = if matches!(act, Act::Run(_) | Act::Ops(_)) { self.host.run_state(&id) } else { RunState::Idle };
        if let Act::Refused = act {
            self.host.lint(Lint::Action(format!("{label}: needs prompt, url, file, copy, refresh, do or an allowed run")));
        }
        let mut chip = div()
            .id(SharedString::from(id.clone()))
            .flex_none()
            .h(px(CHIP_H))
            .px(px(11.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded_full()
            .border_1()
            .border_color(pal.faint)
            .bg(if state == RunState::Pending { pal.key_hover } else { pal.bg })
            .cursor_pointer()
            .hover(move |s| s.bg(pal.key).border_color(pal.muted))
            .active(move |s| s.bg(pal.key_hover));
        if let RunState::Failed(_) = state {
            chip = chip.child(div().size(px(5.0)).rounded_full().bg(style::red())); // red: NEEDS-YOU
        }
        let artifact = self.sc.artifact.to_string();
        // Icon first: a chip with an icon is a round key with the icon alone; its label is the tooltip.
        let chip = match self.named_icon(icon, CHIP_ICON, pal.fg) {
            Some(g) if label.is_empty() => chip.w(px(CHIP_H)).px_0().justify_center().child(g),
            Some(g) => chip.w(px(CHIP_H)).px_0().justify_center().tooltip(os_ui::icons::tip(label.to_string())).child(g),
            None => chip.child(div().font_family(style::mono()).text_size(px(CHIP_TEXT)).text_color(pal.fg).child(self.sentence(label))),
        };
        chip.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this: &mut H, _e, _w, cx| {
                cx.stop_propagation();
                match &act {
                    Act::Prompt { prompt, confirm } => this.on_prompt(artifact.clone(), prompt.clone(), confirm.clone(), cx),
                    Act::Run(run) => this.on_run(artifact.clone(), id.clone(), run.clone(), cx),
                    Act::Ops(ops) => this.on_ops(artifact.clone(), id.clone(), ops.clone(), cx),
                    Act::Local(step) => this.on_local(artifact.clone(), step.clone(), cx),
                    Act::Refused => {}
                }
            }),
        )
    }

    /// Next steps: up to three chips, each a prompt for the agent, a direct action or a local step.
    pub(crate) fn actions(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let chips: Vec<AnyElement> = props::items(el, "items")
            .iter()
            .take(ACTIONS_MAX)
            .enumerate()
            .map(|(i, it)| {
                let icon = it.get("icon").and_then(Value::as_str).unwrap_or("");
                self.chip(format!("act-{path}-{i}"), &props::display(&it["label"]), icon, Act::of(it), cx).into_any_element()
            })
            .collect();
        div().flex().items_center().gap(px(6.0)).overflow_hidden().children(chips).into_any_element()
    }

    /// Rows that tick off. A press flips the item and keeps the whole list's state.
    pub(crate) fn checklist(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let saved = self.current(el).and_then(Value::as_object);
        let items: Vec<(String, String, bool)> = props::items(el, "items")
            .iter()
            .map(|it| {
                let (id, text, done) = check_item(it);
                let done = saved.and_then(|m| m.get(&id)).and_then(Value::as_bool).unwrap_or(done);
                (id, text, done)
            })
            .collect();
        let all: Rc<Map<String, Value>> = Rc::new(items.iter().map(|(id, _, d)| (id.clone(), Value::Bool(*d))).collect());
        let (agent, artifact, key, subject) = (tells_agent(el), self.sc.artifact.to_string(), self.field_key(el), subject(el));
        let compact = self.sc.compact;
        let rows = items.into_iter().enumerate().map(|(i, (id, text, done))| {
            let tick = tick(done, &pal);
            let mut label = div().flex_1().min_w_0().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(if done { pal.muted } else { pal.fg }).child(text.clone());
            if done {
                label = label.line_through();
            }
            if compact {
                label = label.truncate();
            }
            let all = all.clone();
            let (artifact, key, subject) = (artifact.clone(), key.clone(), subject.clone());
            div()
                .id(SharedString::from(format!("chk-{path}-{i}")))
                .min_h(px(CHECK_ROW))
                .flex()
                .items_center()
                .gap(px(10.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .hover(move |s| s.bg(pal.key))
                .child(tick)
                .child(label)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this: &mut H, _e, _w, cx| {
                        cx.stop_propagation();
                        let mut map = (*all).clone();
                        map.insert(id.clone(), Value::Bool(!done));
                        let verb = if done { "unchecked" } else { "checked" };
                        let tell = agent.then(|| format!("Tile \"{artifact}\": the user {verb} \"{text}\" in {subject}."));
                        this.on_change(Change { artifact: artifact.clone(), key: key.clone(), value: Value::Object(map), tell, commit: true }, cx);
                    }),
                )
        });
        div().flex().flex_col().gap(px(CHECK_GAP)).children(rows).into_any_element()
    }

    /// A label and an on/off switch; a press anywhere on the row flips it.
    pub(crate) fn toggle(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let on = self.current(el).and_then(Value::as_bool).unwrap_or_else(|| props::flag(el, "value"));
        let knob = div().size(px(12.0)).rounded_full().bg(if on { pal.bg } else { pal.muted });
        let track = div()
            .w(px(32.0))
            .h(px(18.0))
            .flex_none()
            .rounded_full()
            .border_1()
            .border_color(if on { pal.fg } else { pal.faint })
            .bg(if on { pal.fg } else { pal.key })
            .px(px(2.0))
            .flex()
            .items_center()
            .when(on, |t| t.justify_end())
            .child(knob);
        let tell = tells_agent(el).then(|| format!("Tile \"{}\": the user set {} to {}.", self.sc.artifact, subject(el), !on));
        let change = self.change(el, Value::Bool(!on), tell, true);
        div()
            .id(SharedString::from(format!("tgl-{path}")))
            .h(px(TOGGLE_H))
            .flex()
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(pal.fg).child(props::text(el, "label")))
            .child(track)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this: &mut H, _e, _w, cx| {
                    cx.stop_propagation();
                    this.on_change(change.clone(), cx);
                }),
            )
            .into_any_element()
    }

    /// A hairline track with a knob. Pressing sets the value, dragging moves it, releasing keeps it
    /// (and tells the agent, with on_change agent).
    pub(crate) fn slider(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let range = slider_range(el);
        let value = self.current(el).and_then(props::as_num).or_else(|| props::num(el, "value")).unwrap_or(range.0).clamp(range.0, range.1);
        let frac = ((value - range.0) / (range.1 - range.0)) as f32;
        let unit = props::text(el, "unit");
        let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::new(Cell::new(Bounds::default()));
        let seen = bounds.clone();
        let track = canvas(
            move |b, _, _| seen.set(b),
            move |b, (), window, _| {
                let (w, h) = (crate::paint::width(&b), crate::paint::height(&b));
                let r = 6.0;
                let x = r + frac * (w - 2.0 * r);
                crate::paint::rect(window, &b, r, h / 2.0 - 1.0, w - 2.0 * r, 2.0, 1.0, pal.off);
                crate::paint::rect(window, &b, r, h / 2.0 - 1.0, x - r, 2.0, 1.0, pal.fg);
                crate::paint::dot(window, &b, x, h / 2.0, 2.0 * r, pal.fg);
            },
        )
        .absolute()
        .size_full();
        let (artifact, key, agent, subject) = (self.sc.artifact.to_string(), self.field_key(el), tells_agent(el), subject(el));
        let at = move |b: Bounds<Pixels>, x: Pixels| {
            let w = (b.size.width / px(1.0) - 12.0).max(1.0);
            slider_value(range, ((x - b.origin.x) / px(1.0) - 6.0) / w)
        };
        let change = move |value: Value, commit: bool| {
            let tell = (agent && commit).then(|| format!("Tile \"{artifact}\": the user set {subject} to {value}."));
            Change { artifact: artifact.clone(), key: key.clone(), value, tell, commit }
        };
        let (down, moved, up, out) = (change.clone(), change.clone(), change.clone(), change);
        let (b1, b2, b3, b4) = (bounds.clone(), bounds.clone(), bounds.clone(), bounds);
        let (art, k) = (self.sc.artifact.to_string(), self.field_key(el));
        let (art2, k2, art3, k3) = (art.clone(), k.clone(), art.clone(), k.clone());
        let input = div()
            .id(SharedString::from(format!("sld-{path}")))
            .relative()
            .w_full()
            .h(px(SLIDER_H))
            .cursor_pointer()
            .child(track)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this: &mut H, e: &MouseDownEvent, _w, cx| {
                    cx.stop_propagation();
                    this.on_change(down(at(b1.get(), e.position.x), false), cx);
                }),
            )
            .on_mouse_move(cx.listener(move |this: &mut H, e: &MouseMoveEvent, _w, cx| {
                if e.pressed_button == Some(MouseButton::Left) && this.draft(&art, &k) {
                    this.on_change(moved(at(b2.get(), e.position.x), false), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this: &mut H, e: &MouseUpEvent, _w, cx| {
                    if this.draft(&art2, &k2) {
                        this.on_change(up(at(b3.get(), e.position.x), true), cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this: &mut H, e: &MouseUpEvent, _w, cx| {
                    if this.draft(&art3, &k3) {
                        this.on_change(out(at(b4.get(), e.position.x), true), cx);
                    }
                }),
            );
        let mut col = div().flex().flex_col().gap(px(6.0));
        let label = props::text(el, "label");
        if !label.is_empty() || !unit.is_empty() {
            let shown = props::display(&slider_value(range, frac));
            col = col.child(
                div()
                    .h(px(FIELD_LABEL - 6.0))
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(self.label(&label))
                    .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(pal.fg).child(format!("{shown}{unit}"))),
            );
        }
        col.child(input).into_any_element()
    }

    /// A number with a key on each side: − takes a step off, + adds one, never past `min` or `max`
    /// (the key at a bound goes quiet). Each press is kept at once (and tells the agent with on_change
    /// agent); inside a Form it is the draft's field, like a Slider.
    pub(crate) fn stepper(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let range = stepper_range(el);
        let value = self.current(el).and_then(props::as_num).or_else(|| props::num(el, "value")).unwrap_or(range.0).clamp(range.0, range.1);
        let unit = props::text(el, "unit");
        let (agent, subject) = (tells_agent(el), subject(el));
        let key = |dir: f64, icon_: Icon, tip: &'static str, cx: &mut Context<H>| {
            let next = stepper_next(range, value, dir);
            let live = next.as_ref().and_then(props::as_num).is_some_and(|n| n != value);
            let tell = (agent && live).then(|| format!("Tile \"{}\": the user set {subject} to {}.", self.sc.artifact, next.as_ref().map(props::display).unwrap_or_default()));
            let change = next.filter(|_| live).map(|v| self.change(el, v, tell, true));
            div()
                .id(SharedString::from(format!("stp-{path}-{tip}")))
                .flex_none()
                .size(px(STEPPER_H))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(9.0))
                .bg(pal.key)
                .border_1()
                .border_color(pal.edge)
                .tooltip(os_ui::icons::tip(tip.to_string()))
                .child(icon(icon_, 14.0, if live { pal.fg } else { pal.faint }))
                .when(live, |d| d.cursor_pointer().hover(move |s| s.bg(pal.key_hover).border_color(pal.faint)).active(move |s| s.bg(pal.faint)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this: &mut H, _e, _w, cx| {
                        cx.stop_propagation();
                        if let Some(c) = &change {
                            this.on_change(c.clone(), cx);
                        }
                    }),
                )
                .into_any_element()
        };
        let less = key(-1.0, Icon::Minus, "Less", cx);
        let more = key(1.0, Icon::Plus, "More", cx);
        let shown = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_baseline()
            .justify_center()
            .gap(px(4.0))
            .child(div().truncate().font_family(style::mono()).text_size(px(15.0)).text_color(pal.fg).child(props::display(&stepper_value(range, value))))
            .when(!unit.is_empty(), |d| d.child(div().font_family(style::mono()).text_size(px(CHIP_TEXT)).text_color(pal.muted).child(self.sentence(&unit))));
        let bar = div().h(px(STEPPER_H)).flex().items_center().gap(px(8.0)).child(less).child(shown).child(more);
        self.with_label(el, bar.into_any_element())
    }

    /// One choice of a few, as a segmented bar.
    pub(crate) fn segmented(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let chosen = self.current(el).or_else(|| props::get(el, "value")).cloned().unwrap_or(Value::Null);
        let agent = tells_agent(el);
        let subject = subject(el);
        let segs = options(el).into_iter().enumerate().map(|(i, (value, label))| {
            let on = value == chosen;
            let tell = agent.then(|| format!("Tile \"{}\": the user set {subject} to {}.", self.sc.artifact, shown(&value)));
            let change = self.change(el, value, tell, true);
            div()
                .id(SharedString::from(format!("seg-{path}-{i}")))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.0))
                .when(on, |s| s.bg(pal.fg))
                .when(!on, |s| s.cursor_pointer().hover(move |h| h.bg(pal.key_hover)))
                .child(div().truncate().font_family(style::mono()).text_size(px(CHIP_TEXT)).text_color(if on { pal.bg } else { pal.muted }).child(self.sentence(&label)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this: &mut H, _e, _w, cx| {
                        cx.stop_propagation();
                        if !on {
                            this.on_change(change.clone(), cx);
                        }
                    }),
                )
        });
        let bar = div().h(px(SEGMENTED_H)).p(px(2.0)).flex().gap(px(2.0)).rounded(px(9.0)).border_1().border_color(pal.edge).bg(pal.key).children(segs);
        self.with_label(el, bar.into_any_element())
    }

    /// A single-line field; Enter submits. Without a keyboard host it shows the last value read-only.
    pub(crate) fn input(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        self.input_with(el, path, None, cx)
    }

    /// The field, with an optional key inset at its right edge (a one-field Form's save).
    pub(crate) fn input_with(&self, el: &Value, path: &str, key: Option<AnyElement>, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let form = self.form.borrow().clone();
        let own = props::get(el, "do").map(ops::parse);
        if let Some(Err(why)) = &own {
            self.host.lint(Lint::Action(why.clone()));
        }
        let cancel = match props::get(el, "cancel").map(ops::parse) {
            Some(Ok(ops)) => ops,
            Some(Err(why)) => {
                self.host.lint(Lint::Action(why));
                Vec::new()
            }
            None => Vec::new(),
        };
        let multiline = props::get(el, "multiline").and_then(Value::as_bool) == Some(true);
        let field = Field {
            artifact: self.sc.artifact.to_string(),
            key: self.field_key(el),
            placeholder: props::text(el, "placeholder"),
            subject: subject(el),
            agent: tells_agent(el),
            // A Form's field, or `live`: the state follows each key typed (a search filtering as it goes).
            live: form.is_some() || props::flag(el, "live"),
            ops: match (form, own) {
                (Some(f), _) => f.submit,
                (None, Some(Ok(ops))) => ops,
                _ => Vec::new(),
            },
            value: self.current(el).map(props::display).unwrap_or_default(),
            multiline,
            cancel,
            autofocus: props::get(el, "when").is_some(),
            autosave: props::flag(el, "autosave"),
            rows: 0,
        };
        // A note: the field is the page (no frame), rendered Markdown until it is clicked.
        if props::flag(el, "page") || props::flag(el, "markdown") {
            return self.note(el, path, field, cx);
        }
        let placeholder = field.placeholder.clone();
        let body = match self.host.text_input(field, cx) {
            Some(editor) => editor,
            None => {
                let last = self.current(el).map(props::display).unwrap_or_default();
                let (text, ink, mono) = if last.is_empty() { (self.sentence(&placeholder), pal.faint, true) } else { (last, pal.fg, false) };
                div()
                    .truncate()
                    .font_family(if mono { style::mono() } else { style::sans() })
                    .text_size(px(if mono { 13.0 } else { style::size::BODY + 1.0 }))
                    .text_color(ink)
                    .child(text)
                    .into_any_element()
            }
        };
        let frame = div()
            .id(SharedString::from(format!("inp-{path}")))
            .h(px(if multiline { INPUT_AREA_H } else { INPUT_H }))
            .when(multiline, |d| d.py(px(4.0)).items_start())
            .pl(px(10.0))
            .pr(px(if key.is_some() { 3.0 } else { 10.0 }))
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(pal.edge)
            .bg(pal.key)
            .overflow_hidden()
            .child(div().flex_1().min_w_0().child(body))
            .children(key)
            // The field takes its own presses: the tile under it does not open.
            .on_mouse_down(MouseButton::Left, cx.listener(|_this: &mut H, _e, _w, cx| cx.stop_propagation()));
        self.with_label(el, frame.into_any_element())
    }

    /// A control with its mono label above it.
    fn with_label(&self, el: &Value, control: AnyElement) -> AnyElement {
        let label = props::text(el, "label");
        if label.is_empty() {
            return control;
        }
        div().flex().flex_col().gap(px(6.0)).child(self.label(&label).h(px(FIELD_LABEL - 6.0))).child(control).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn slider_snaps_to_the_step() {
        let r = slider_range(&json!({ "type": "Slider", "props": { "min": 0, "max": 100, "step": 5 } }));
        assert_eq!(slider_value(r, 0.42), json!(40));
        assert_eq!(slider_value(r, 0.43), json!(45));
        assert_eq!(slider_value(r, -1.0), json!(0));
        assert_eq!(slider_value(r, 2.0), json!(100));
        let fine = slider_range(&json!({ "type": "Slider", "props": { "min": 0, "max": 1, "step": 0.1 } }));
        assert_eq!(slider_value(fine, 0.33), json!(0.3));
    }

    #[test]
    fn a_stepper_steps_within_its_bounds() {
        let r = stepper_range(&json!({ "type": "Stepper", "props": { "min": 1, "max": 60, "step": 5 } }));
        assert_eq!(stepper_next(r, 10.0, 1.0), Some(json!(15)));
        assert_eq!(stepper_next(r, 10.0, -1.0), Some(json!(5)));
        // Near a bound the step lands on it; at the bound the key does nothing.
        assert_eq!(stepper_next(r, 58.0, 1.0), Some(json!(60)));
        assert_eq!(stepper_next(r, 60.0, 1.0), None);
        assert_eq!(stepper_next(r, 1.0, -1.0), None);
        // Fine steps stay exact; whole ones stay integers.
        let fine = stepper_range(&json!({ "type": "Stepper", "props": { "min": 0, "max": 1, "step": 0.1 } }));
        assert_eq!(stepper_next(fine, 0.2, 1.0), Some(json!(0.3)));
        let open = stepper_range(&json!({ "type": "Stepper", "props": {} }));
        assert_eq!((open, stepper_next(open, 0.0, -1.0)), ((0.0, 9999.0, 1.0), None));
    }

    #[test]
    fn checklist_items_have_ids() {
        assert_eq!(check_item(&json!("Milk")), ("Milk".into(), "Milk".into(), false));
        assert_eq!(check_item(&json!({ "id": "b", "text": "Bread", "done": true })), ("b".into(), "Bread".into(), true));
        assert_eq!(check_item(&json!({ "text": "Eggs" })).0, "Eggs");
    }

    #[test]
    fn options_and_submit() {
        let el = json!({ "type": "Segmented", "props": { "options": ["°C", { "value": "f", "label": "°F" }] } });
        assert_eq!(options(&el), vec![(json!("°C"), "°C".to_string()), (json!("f"), "°F".to_string())]);
        let f = Field {
            artifact: "trip".into(),
            key: "city".into(),
            placeholder: String::new(),
            subject: "City".into(),
            agent: true,
            live: false,
            ops: Vec::new(),
            value: "Oslo".into(),
            multiline: false,
            cancel: Vec::new(),
            autofocus: false,
            autosave: false,
            rows: 0,
        };
        let c = f.submit("Rome".into());
        assert_eq!(c.tell.as_deref(), Some("Tile \"trip\": the user entered \"Rome\" in City."));
        assert!(c.commit && c.value == json!("Rome"));
        assert_eq!(Field { agent: false, ..f.clone() }.submit("x".into()).tell, None);
        // Escape puts the kept text back; a form's field writes it to the draft at once.
        let back = f.restore();
        assert!(back.value == json!("Oslo") && back.tell.is_none() && !back.commit);
        assert!(Field { live: true, ..f.clone() }.restore().commit);
        // A new value is the same field (the editor stays), and so are other rows (a resized note); another key is not.
        assert!(f.same_element(&Field { value: "Rome".into(), ..f.clone() }));
        assert!(f.same_element(&Field { rows: 9, ..f.clone() }));
        // An autosave keeps the text as typed, quietly.
        let kept = Field { agent: true, ..f.clone() }.keep("  a\n- b\n".into());
        assert!(kept.commit && kept.tell.is_none() && kept.value == json!("  a\n- b\n"));
        assert!(!f.same_element(&Field { key: "town".into(), ..f.clone() }));
    }

    #[test]
    fn chip_actions_go_through_the_allowlist() {
        assert!(matches!(Act::of(&json!({ "label": "x", "prompt": "Summarize" })), Act::Prompt { confirm: None, .. }));
        assert!(matches!(Act::of(&json!({ "label": "x", "prompt": "Delete it", "confirm": "Delete?" })), Act::Prompt { confirm: Some(_), .. }));
        assert!(matches!(Act::of(&json!({ "label": "x", "run": ["playerctl", "next"] })), Act::Run(_)));
        assert!(matches!(Act::of(&json!({ "label": "x", "run": ["sh", "-c", "x"] })), Act::Refused));
        assert!(matches!(Act::of(&json!({ "label": "x" })), Act::Refused));
        assert!(matches!(Act::of(&json!({ "label": "+1", "do": { "set": { "n": "=state.n + 1" } } })), Act::Ops(o) if o.len() == 1));
        assert!(matches!(Act::of(&json!({ "label": "x", "do": { "write": "/etc/x.md", "line": "y" } })), Act::Refused));
    }

    #[test]
    fn local_steps() {
        assert_eq!(Local::of(&json!({ "url": "https://a.example/x" })), Some(Local::Url("https://a.example/x".into())));
        assert_eq!(Local::of(&json!({ "url": "javascript:alert(1)" })), None);
        assert_eq!(Local::of(&json!({ "file": "~/notes.md" })), Some(Local::File("~/notes.md".into())));
        assert_eq!(Local::of(&json!({ "file": "notes.md" })), None);
        assert_eq!(Local::of(&json!({ "copy": "42" })), Some(Local::Copy("42".into())));
        assert_eq!(Local::of(&json!({ "refresh": true })), Some(Local::Refresh));
        assert_eq!(Local::of(&json!({ "edit": "repo" })), Some(Local::Edit("repo".into())));
        assert!(matches!(Act::of(&json!({ "label": "x", "refresh": true })), Act::Local(Local::Refresh)));
    }
}
