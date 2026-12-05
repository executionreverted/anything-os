//! Tile apps: Form, Records, Timer and Keypad, the pieces that make a tile a small tool rather than a
//! view. They keep everything in the tile's state (state.json) through operations (ops.rs), so the
//! agent is not involved after it made the tile.
//!   {"type":"Form","props":{"key":"entry","to":"log"},"children":[
//!     {"type":"Segmented","props":{"key":"habit","options":["Run","Read"],"value":"Run"}},
//!     {"type":"Input","props":{"key":"note","placeholder":"How did it go"}}]}
//!   {"type":"Records","props":{"key":"log","fields":["habit","note","ts"],"load":"entry","delete":true}}
//!   {"type":"Timer","props":{"key":"pomo","seconds":1500,"label":"Focus","on_done":{"notify":"Break"}}}
//!   {"type":"Keypad","props":{"columns":4,"keys":[{"label":"7","do":{"set":{"expr":"=state.expr + '7'"}}}]}}
//!
//! A Form's fields keep their values in a draft under the form's key (`entry.note`); saving appends the
//! draft as a record {…fields, ts} to the list `to` (or puts it back where it was loaded from) and clears
//! it. Records lists such a list, newest first; pressing a row loads it into the form named by `load`.
//!
//! Data that other tiles or the agent share lives in a collection (os-collections) instead: a Form with
//! `"to": "@expenses"` saves its draft as a record there, and a Records with `"collection": "expenses"`
//! lists the records its tile's `collection` source yields (`"items": "{{records}}"`, already sorted);
//! its keys change and delete those records by id, and a pressed row loads one into the form to edit.
//!   {"type":"Records","props":{"collection":"expenses","items":"{{records}}","fields":["note","amount"],"load":"entry","delete":true}}
//! A Records with `items` and neither key nor collection lists the tile's source as it is (newest as the
//! source orders them); a row with `do` (a few harmless bridges, ops.rs ROW_VERBS) or a `file` or `url`
//! opens something when pressed, and one with `remove` has a × key:
//!   {"type":"Records","props":{"items":"{{rows}}","fields":["name","ts"]}}   rows: [{name, ts, do: {"scroll": "trip"}}]
//! A Timer keeps {start, acc} (unix seconds) under its key: no frames while it is stopped, one a second
//! while it runs (Lean draws whole minutes until the last one).
use crate::interact::{Act, CHIP_H, INPUT_H};
use crate::ops::{self, Arg, Op};
use crate::props;
use crate::render::Ren;
use crate::text::{relative, word, Word};
use crate::{GenuiHost, RunState, Tier};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, SharedString};
use os_ui::dotmatrix;
use os_ui::icons::{icon, Icon};
use os_ui::style;
use serde_json::{Map, Value};

/// A Records row, and the gap between rows.
pub(crate) const RECORD_ROW: f32 = 22.0;
pub(crate) const RECORD_GAP: f32 = 8.0;
/// Rows a Records list draws at most.
const RECORDS_MAX: usize = 50;
/// Below this body height a Timer draws its keys beside the time.
pub(crate) const TIMER_STACKED: f32 = 110.0;
/// The gap between Keypad keys and the smallest and largest key heights in a tile.
pub(crate) const KEY_GAP: f32 = 6.0;
pub(crate) const KEY_MIN: f32 = 26.0;
const KEY_MAX: f32 = 52.0;

/// The form being rendered: its draft's key and what saving it does.
#[derive(Clone)]
pub(crate) struct FormCx {
    pub key: String,
    pub submit: Vec<Op>,
}

/// Unix seconds now.
pub fn unix_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// The clock an apply reads now: unix seconds, and when the local day began.
pub fn clock_now() -> ops::Clock {
    let day = chrono::Local::now().date_naive().and_hms_opt(0, 0, 0).and_then(|t| t.and_local_timezone(chrono::Local).earliest());
    ops::Clock { now: unix_now(), today: day.map_or(0.0, |t| t.timestamp() as f64) }
}

/// The Timer elements of a spec (any depth).
pub fn timers(spec: &Value) -> Vec<&Value> {
    fn walk<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
        match v {
            Value::Object(o) => {
                if o.get("type").and_then(Value::as_str) == Some("Timer") {
                    out.push(v);
                }
                o.values().for_each(|x| walk(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(spec, &mut out);
    out
}

/// Where a Timer stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// Seconds run so far.
    pub elapsed: f64,
    /// A countdown's seconds left (None for a stopwatch).
    pub left: Option<f64>,
    pub running: bool,
}

/// A Timer element's reading from the tile state at `now` (unix seconds).
pub fn timer_reading(el: &Value, state: Option<&Value>, now: f64) -> Reading {
    let st = ops::key_path(props::s(el, "key")).ok().and_then(|p| state.and_then(|s| ops::get(s, &p)));
    let num = |k: &str| st.and_then(|s| s.get(k)).and_then(props::as_num);
    let start = num("start");
    let elapsed = num("acc").unwrap_or(0.0).max(0.0) + start.map_or(0.0, |s| (now - s).max(0.0));
    let seconds = props::num(el, "seconds").filter(|s| *s > 0.0 && props::s(el, "mode") != "stopwatch");
    Reading { elapsed, left: seconds.map(|s| (s - elapsed).max(0.0)), running: start.is_some() }
}

/// A running countdown that reached zero: the host stops it with these operations (the Timer's own
/// `on_done` follows them).
pub fn timer_finish(el: &Value) -> Option<Vec<Op>> {
    let path = ops::key_path(props::s(el, "key")).ok()?;
    let seconds = props::num(el, "seconds")?;
    let mut out = vec![Op::Set(vec![(sub(&path, "acc"), Arg::Lit(crate::expr::number(seconds).ok()?)), (sub(&path, "start"), Arg::Lit(Value::Null))])];
    if let Some(done) = props::get(el, "on_done") {
        out.extend(ops::parse(done).ok()?);
    }
    Some(out)
}

fn sub(path: &[String], k: &str) -> Vec<String> {
    let mut p = path.to_vec();
    p.push(k.to_string());
    p
}

/// `state["a"]["b"]` for a path, as an expression.
fn state_ref(path: &[String]) -> String {
    path.iter().fold("state".to_string(), |acc, k| format!("{acc}[{k:?}]"))
}

fn expr_arg(src: &str) -> Arg {
    Arg::Expr(crate::expr::parse(src).expect("the renderer's own expressions parse"))
}

/// "25:00", "1:02:03": a countdown rounds up, a stopwatch down.
fn clock(secs: f64, up: bool) -> String {
    let s = if up { secs.ceil() } else { secs.floor() }.max(0.0) as i64;
    let (h, m, s) = (s / 3600, s % 3600 / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// What a Timer shows: the value, its unit, and whether it changes every second.
fn timer_face(r: Reading, lean: bool) -> (String, Option<Word>, bool) {
    let (secs, up) = match r.left {
        Some(left) => (left, true),
        None => (r.elapsed, false),
    };
    // Lean draws whole minutes until the last one: one frame a minute.
    if lean && secs >= 60.0 {
        let mins = if up { (secs / 60.0).ceil() } else { (secs / 60.0).floor() };
        return (format!("{mins}"), Some(Word::Minutes), false);
    }
    (clock(secs, up), None, r.running)
}

/// A record's field as a row shows it: a unix time as how long ago, true as a tick.
fn shown(name: &str, v: &Value, now: f64, lang: crate::Lang) -> String {
    match v {
        Value::Number(n) if name == "ts" || n.as_f64().is_some_and(|t| t > 1e9 && name.ends_with("_at")) => {
            relative((now - n.as_f64().unwrap_or(now)) as i64, lang)
        }
        Value::Bool(true) => "✓".to_string(),
        Value::Bool(false) | Value::Null => String::new(),
        other => props::display(other),
    }
}

/// A Form whose only child is an unlabelled Input draws as one field with the save key inside it.
pub(crate) fn inline_field(el: &Value) -> Option<&Value> {
    match props::children(el) {
        [only] if props::ty(only) == "Input" && props::text(only, "label").is_empty() => Some(only),
        _ => None,
    }
}

impl<H: GenuiHost> Ren<'_, H> {
    /// The tile state at a key path ("log", "entry.note").
    pub(crate) fn state_at(&self, key: &str) -> Option<&Value> {
        let path = ops::key_path(key).ok()?;
        ops::get(self.host.state(self.sc.artifact)?, &path)
    }

    /// A key that applies operations when pressed (a Form's save, a Records row's tick, a Timer's start).
    fn op_key(&self, id: String, label: String, ink: bool, ops: Vec<Op>, cx: &mut Context<H>) -> gpui::Stateful<gpui::Div> {
        let pal = *self.pal();
        let failed = matches!(self.host.run_state(&id), RunState::Failed(_));
        let artifact = self.sc.artifact.to_string();
        div()
            .id(SharedString::from(id.clone()))
            .h(px(CHIP_H))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded_full()
            .border_1()
            .border_color(if ink { pal.fg } else { pal.faint })
            .bg(if ink { pal.fg } else { pal.bg })
            .cursor_pointer()
            .hover(move |s| s.opacity(0.85))
            .active(move |s| s.opacity(0.7))
            .when(failed, |d| d.child(div().size(px(5.0)).rounded_full().bg(style::red()))) // red: NEEDS-YOU
            .child(div().font_family(style::mono()).text_size(px(10.0)).text_color(if ink { pal.bg } else { pal.fg }).child(self.sentence(&label)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this: &mut H, _e, _w, cx| {
                    cx.stop_propagation();
                    this.on_ops(artifact.clone(), id.clone(), ops.clone(), cx);
                }),
            )
    }

    /// Fields that keep a draft, and a key that saves it as a record.
    pub(crate) fn form(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let key = props::text(el, "key");
        let mut defaults = Map::new();
        field_defaults(el, &mut defaults);
        let to = props::s(el, "to");
        let save = match (ops::key_path(&key), to.strip_prefix('@')) {
            (Ok(form), Some(name)) => ops::collection_name(name).map(|collection| Op::Save { form, collection, defaults }),
            (Ok(form), None) => ops::key_path(to).map(|to| Op::Submit { form, to, defaults }),
            (Err(e), _) => Err(e),
        };
        let Ok(save) = save else {
            self.host.lint(crate::Lint::Action(format!("Form {key}: needs key (a state key) and to (a state list or @collection)")));
            return div().into_any_element();
        };
        let mut submit = vec![save];
        if let Some(then) = props::get(el, "do") {
            match ops::parse(then) {
                Ok(more) => submit.extend(more),
                Err(why) => self.host.lint(crate::Lint::Action(why)),
            }
        }
        let editing = self.state_at(&format!("{key}._i")).is_some();
        let label = match props::text(el, "submit") {
            l if !l.is_empty() && !editing => l,
            _ => word(if editing { Word::Update } else { Word::Save }, self.sc.lang).to_string(),
        };
        let outer = self.form.replace(Some(FormCx { key, submit: submit.clone() }));
        if let Some(field) = inline_field(el) {
            // One field: the save key sits inside it, at the right edge, instead of on a row below.
            let save = self.op_key(format!("form-{path}"), label, true, submit, cx).h(px(INPUT_H - 8.0)).rounded(px(7.0)).flex_none();
            let out = self.input_with(field, &format!("{path}.0"), Some(save.into_any_element()), cx);
            self.form.replace(outer);
            return out;
        }
        let saved = self.host.body();
        let gap = props::gap(el);
        self.host.set_body((saved.0, (saved.1 - CHIP_H - gap).max(0.0)));
        let kids = self.children_of(el, path, gap, cx);
        self.host.set_body(saved);
        self.form.replace(outer);
        let save = self.op_key(format!("form-{path}"), label, true, submit, cx);
        div().flex().flex_col().gap(px(gap)).children(kids).child(div().flex().child(save)).into_any_element()
    }

    /// Saved records of a state list, newest first, or a collection's records in the order its source
    /// gave them: a press loads one into a form, × deletes it, the tick flips its `check` field.
    pub(crate) fn records(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let key = props::text(el, "key");
        let collection = props::text(el, "collection");
        if key.is_empty() && collection.is_empty() && props::get(el, "items").is_some() {
            return self.data_records(el, path, cx);
        }
        let src = if collection.is_empty() {
            let Ok(list_path) = ops::key_path(&key) else { return div().into_any_element() };
            let list = self.state_at(&key).and_then(Value::as_array).cloned().unwrap_or_default();
            RecordRows::State { order: (0..list.len()).rev().collect(), list, path: list_path }
        } else {
            let list: Vec<Value> = props::items(el, "items").iter().filter(|r| r.get("id").and_then(Value::as_str).is_some()).cloned().collect();
            RecordRows::Collection { order: (0..list.len()).collect(), list, name: collection }
        };
        let list = src.list().to_vec();
        if list.is_empty() {
            // Nothing saved yet: the designed empty state in the room the records would take.
            let empty = props::text(el, "empty");
            let bh = self.host.body().1.clamp(RECORD_ROW, 160.0);
            return crate::notice::notice(&pal, crate::Notice::Empty, &empty, bh < 2.0 * RECORD_ROW + 40.0).h(px(bh)).into_any_element();
        }
        let fields = props::strings(el, "fields");
        let check = props::text(el, "check");
        let load = ops::key_path(props::s(el, "load")).ok();
        let delete = props::flag(el, "delete");
        let limit = props::num(el, "limit").map_or(RECORDS_MAX, |n| (n as usize).clamp(1, RECORDS_MAX));
        let (now, lang) = (unix_now(), self.sc.lang);
        let artifact = self.sc.artifact.to_string();
        let order = src.order().to_vec();
        let rows = order.into_iter().take(limit).map(|i| {
            let rec = &list[i];
            let field = |name: &str| rec.get(name).map(|v| shown(name, v, now, lang)).unwrap_or_default();
            let (main, rest) = match fields.split_first() {
                Some((first, rest)) => (field(first), rest.iter().map(|f| field(f)).filter(|t| !t.is_empty()).collect::<Vec<_>>()),
                None => (shown("", rec, now, lang), Vec::new()),
            };
            let done = !check.is_empty() && rec.get(check.as_str()).is_some_and(crate::expr::truthy);
            let mut row = div().id(SharedString::from(format!("rec-{path}-{i}"))).h(px(RECORD_ROW)).flex().items_center().gap(px(10.0)).rounded(px(6.0));
            if !check.is_empty() {
                let flip = vec![src.flip(i, &check, done)];
                let tick = div().size(px(14.0)).flex_none().rounded(px(4.0)).border_1().flex().items_center().justify_center();
                let tick = if done { tick.bg(pal.fg).border_color(pal.fg).child(icon(Icon::Check, 11.0, pal.bg)) } else { tick.border_color(pal.faint) };
                let (artifact, id) = (artifact.clone(), format!("rec-{path}-{i}-check"));
                row = row.child(div().id(SharedString::from(id.clone())).cursor_pointer().child(tick).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this: &mut H, _e, _w, cx| {
                        cx.stop_propagation();
                        this.on_ops(artifact.clone(), id.clone(), flip.clone(), cx);
                    }),
                ));
            }
            let text = div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(if done { pal.muted } else { pal.fg }).child(main);
            row = row.child(if done { text.line_through() } else { text });
            for t in rest {
                row = row.child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(pal.muted).child(self.sentence(&t)));
            }
            if delete {
                let (artifact, id) = (artifact.clone(), format!("rec-{path}-{i}-del"));
                let remove = vec![src.remove(i)];
                row = row.child(
                    div()
                        .id(SharedString::from(id.clone()))
                        .flex_none()
                        .size(px(18.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(pal.key_hover))
                        .child(icon(Icon::Close, 11.0, pal.muted))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this: &mut H, _e, _w, cx| {
                                cx.stop_propagation();
                                this.on_ops(artifact.clone(), id.clone(), remove.clone(), cx);
                            }),
                        ),
                );
            }
            if let Some(form) = &load {
                let (artifact, id) = (artifact.clone(), format!("rec-{path}-{i}"));
                let fill = vec![src.load(form, i)];
                row = row.cursor_pointer().hover(move |s| s.bg(pal.key)).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this: &mut H, _e, _w, cx| {
                        cx.stop_propagation();
                        this.on_ops(artifact.clone(), id.clone(), fill.clone(), cx);
                    }),
                );
            }
            row.into_any_element()
        });
        div().flex().flex_col().gap(px(RECORD_GAP)).overflow_hidden().children(rows).into_any_element()
    }

    /// Records of the tile's source (`items`, no key or collection): read-only rows in the source's
    /// order. A row that names a step is a key: `do` (only [`ops::ROW_VERBS`], the data may come from
    /// anywhere) or a local `file`/`url`; a row with `remove` (the same verbs) gets the × key.
    fn data_records(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let list: Vec<Value> = props::items(el, "items").iter().filter(|r| r.is_object()).cloned().collect();
        if list.is_empty() {
            let empty = props::text(el, "empty");
            let bh = self.host.body().1.clamp(RECORD_ROW, 160.0);
            return crate::notice::notice(&pal, crate::Notice::Empty, &empty, bh < 2.0 * RECORD_ROW + 40.0).h(px(bh)).into_any_element();
        }
        let fields = props::strings(el, "fields");
        let limit = props::num(el, "limit").map_or(RECORDS_MAX, |n| (n as usize).clamp(1, RECORDS_MAX));
        let (now, lang) = (unix_now(), self.sc.lang);
        let artifact = self.sc.artifact.to_string();
        let rows = list.iter().take(limit).enumerate().map(|(i, rec)| {
            let field = |name: &str| rec.get(name).map(|v| shown(name, v, now, lang)).unwrap_or_default();
            let (main, rest) = match fields.split_first() {
                Some((first, rest)) => (field(first), rest.iter().map(|f| field(f)).filter(|t| !t.is_empty()).collect::<Vec<_>>()),
                None => (shown("", rec, now, lang), Vec::new()),
            };
            let id = format!("rec-{path}-{i}");
            let mut row = div().id(SharedString::from(id.clone())).h(px(RECORD_ROW)).flex().items_center().gap(px(10.0)).rounded(px(6.0));
            row = row.child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(pal.fg).child(main));
            for t in rest {
                row = row.child(div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(pal.muted).child(self.sentence(&t)));
            }
            if let Some(remove) = rec.get("remove").and_then(|r| ops::parse_row(r).ok()) {
                let (artifact, id) = (artifact.clone(), format!("{id}-del"));
                row = row.child(
                    div()
                        .id(SharedString::from(id.clone()))
                        .flex_none()
                        .size(px(18.0))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(pal.key_hover))
                        .child(icon(Icon::Close, 11.0, pal.muted))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this: &mut H, _e, _w, cx| {
                                cx.stop_propagation();
                                this.on_ops(artifact.clone(), id.clone(), remove.clone(), cx);
                            }),
                        ),
                );
            }
            let press = match rec.get("do") {
                Some(d) => ops::parse_row(d).ok().map(Press::Ops),
                None => crate::interact::Local::of(rec).filter(|l| matches!(l, crate::interact::Local::File(_) | crate::interact::Local::Url(_))).map(Press::Local),
            };
            if let Some(press) = press {
                let artifact = artifact.clone();
                row = row.cursor_pointer().hover(move |s| s.bg(pal.key)).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this: &mut H, _e, _w, cx| {
                        cx.stop_propagation();
                        match press.clone() {
                            Press::Ops(ops) => this.on_ops(artifact.clone(), id.clone(), ops, cx),
                            Press::Local(step) => this.on_local(artifact.clone(), step, cx),
                        }
                    }),
                );
            }
            row.into_any_element()
        });
        div().flex().flex_col().gap(px(RECORD_GAP)).overflow_hidden().children(rows).into_any_element()
    }

    /// A countdown (`seconds`) or a stopwatch with its own start/pause and reset keys.
    pub(crate) fn timer(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let Ok(key) = ops::key_path(props::s(el, "key")) else { return div().into_any_element() };
        let r = timer_reading(el, self.host.state(self.sc.artifact), unix_now());
        let lean = self.host.tier() == Tier::Lean;
        let (value, unit, every_second) = timer_face(r, lean);
        if every_second {
            self.host.ticking();
        }
        let done = r.left == Some(0.0) && r.elapsed > 0.0;
        let (bw, bh) = self.host.body();
        // A one-row tile puts the keys beside the time.
        let beside = self.sc.compact && bh < TIMER_STACKED;
        let unit_w = if unit.is_some() { 40.0 } else { 0.0 } + if beside { 150.0 } else { 0.0 };
        let hi = if beside { ((bh - 30.0) / (7.0 * 1.45)).clamp(2.5, 6.0) } else { ((bh - 40.0 - CHIP_H - 10.0) / (7.0 * 1.45)).clamp(3.0, 9.0) };
        let dot = self.fit_dot(value.chars().count(), bw - 4.0 - unit_w, 2.5, hi);
        let ink = self.value_ink(el, props::red_tone(el));
        let mut face = div().flex().items_end().gap(px(8.0)).child(dotmatrix::dot_text(&value, dot, ink, pal.off));
        if let Some(u) = unit {
            face = face.child(div().font_family(style::mono()).text_size(px(12.0)).text_color(pal.muted).child(word(u, self.sc.lang)));
        }
        let mut head = div().flex().items_center().justify_between().gap(px(8.0)).child(self.label(&props::text(el, "label")));
        if done {
            head = head.child(self.label(&props::text(el, "done")));
        }
        let state = state_ref(&key);
        let start = if done || r.left.is_some_and(|l| l <= 0.0) {
            Op::Set(vec![(sub(&key, "start"), expr_arg("now")), (sub(&key, "acc"), Arg::Lit(Value::from(0)))])
        } else {
            Op::Set(vec![(sub(&key, "start"), expr_arg("now"))])
        };
        let pause = Op::Set(vec![
            (sub(&key, "acc"), expr_arg(&format!("{state}.acc + now - {state}.start"))),
            (sub(&key, "start"), Arg::Lit(Value::Null)),
        ]);
        let lang = self.sc.lang;
        let mut keys = div().flex().items_center().gap(px(6.0));
        keys = keys.child(if r.running {
            self.op_key(format!("tmr-{path}-go"), word(Word::Pause, lang).to_string(), true, vec![pause], cx)
        } else {
            self.op_key(format!("tmr-{path}-go"), word(Word::Start, lang).to_string(), true, vec![start], cx)
        });
        if r.elapsed > 0.0 {
            keys = keys.child(self.op_key(format!("tmr-{path}-reset"), word(Word::Reset, lang).to_string(), false, vec![Op::Clear(key)], cx));
        }
        let reading = div().flex().flex_col().gap(px(8.0)).child(head).child(face);
        if beside {
            return div().flex().items_end().justify_between().gap(px(12.0)).child(reading).child(keys).into_any_element();
        }
        reading.child(keys).into_any_element()
    }

    /// A grid of keys that fills its box: each key is a prompt, a run, a local step or operations.
    pub(crate) fn keypad(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let keys = props::items(el, "keys");
        let cols = keypad_columns(el);
        let spans: Vec<usize> = keys.iter().map(|k| k.get("span").and_then(Value::as_u64).map_or(1, |s| (s as usize).clamp(1, cols))).collect();
        let rows = keypad_rows(&spans, cols);
        let (bw, bh) = self.host.body();
        let key_h = if self.sc.compact { ((bh - KEY_GAP * (rows as f32 - 1.0)) / rows as f32).clamp(KEY_MIN, KEY_MAX) } else { 44.0 };
        let unit = (bw - KEY_GAP * (cols as f32 - 1.0)) / cols as f32;
        let artifact = self.sc.artifact.to_string();
        let cells = keys.iter().zip(&spans).enumerate().map(|(i, (k, &span))| {
            let id = format!("kp-{path}-{i}");
            let act = Act::of(k);
            if let Act::Refused = act {
                self.host.lint(crate::Lint::Action(format!("Keypad key {i}: needs do, run, prompt or a local step")));
            }
            let failed = matches!(self.host.run_state(&id), RunState::Failed(_));
            let label = props::display(&k["label"]);
            // Icon first: a key with an icon shows it alone, its label is the tooltip.
            let size = if key_h < 32.0 { 14.0 } else { 18.0 };
            // A key for a site shows the site's own glyph in dots (the host fetches and caches it).
            let glyph = match k.get("site").and_then(Value::as_str).and_then(|u| self.host.site_glyph(u)) {
                Some(rows) => Some(dot_glyph(rows, size, pal.fg)),
                None => self.named_icon(k["icon"].as_str().unwrap_or(""), size, pal.fg),
            };
            let (artifact, key_id) = (artifact.clone(), id.clone());
            div()
                .id(SharedString::from(id))
                .flex_none()
                .w(px(unit * span as f32 + KEY_GAP * (span as f32 - 1.0)))
                .h(px(key_h))
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(9.0))
                .bg(pal.key)
                .border_1()
                .border_color(pal.edge)
                .cursor_pointer()
                .hover(move |s| s.bg(pal.key_hover).border_color(pal.faint))
                .active(move |s| s.bg(pal.faint))
                .when(failed, |d| d.child(div().absolute().top(px(6.0)).right(px(6.0)).size(px(5.0)).rounded_full().bg(style::red()))) // red: NEEDS-YOU
                .map(|d| match glyph {
                    Some(g) if label.is_empty() => d.child(g),
                    Some(g) => d.tooltip(os_ui::icons::tip(label.clone())).child(g),
                    None => d.child(div().font_family(style::mono()).text_size(px(if key_h < 32.0 { 12.0 } else { 14.0 })).text_color(pal.fg).child(label)),
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this: &mut H, _e, _w, cx| {
                        cx.stop_propagation();
                        match &act {
                            Act::Ops(ops) => this.on_ops(artifact.clone(), key_id.clone(), ops.clone(), cx),
                            Act::Run(run) => this.on_run(artifact.clone(), key_id.clone(), run.clone(), cx),
                            Act::Prompt { prompt, confirm } => this.on_prompt(artifact.clone(), prompt.clone(), confirm.clone(), cx),
                            Act::Local(step) => this.on_local(artifact.clone(), step.clone(), cx),
                            Act::Refused => {}
                        }
                    }),
                )
        });
        // Rows are laid out here (not by wrapping), so a key never moves to the next row.
        let mut rows: Vec<Vec<AnyElement>> = Vec::new();
        let mut used = cols;
        for (cell, &span) in cells.zip(&spans) {
            if used + span > cols {
                rows.push(Vec::new());
                used = 0;
            }
            used += span;
            if let Some(row) = rows.last_mut() {
                row.push(cell.into_any_element());
            }
        }
        div()
            .flex()
            .flex_col()
            .gap(px(KEY_GAP))
            .children(rows.into_iter().map(|r| div().flex().flex_row().gap(px(KEY_GAP)).children(r)))
            .into_any_element()
    }
}

/// Where a Records list's rows come from, and the operations its keys make for a row.
/// What pressing a row of a source's data does.
#[derive(Clone)]
enum Press {
    Ops(Vec<Op>),
    Local(crate::interact::Local),
}

enum RecordRows {
    /// A state list, shown newest first.
    State { list: Vec<Value>, order: Vec<usize>, path: ops::Path },
    /// A collection's records (flat, with `id`), in the source's order.
    Collection { list: Vec<Value>, order: Vec<usize>, name: String },
}

impl RecordRows {
    fn list(&self) -> &[Value] {
        match self {
            RecordRows::State { list, .. } | RecordRows::Collection { list, .. } => list,
        }
    }

    fn order(&self) -> &[usize] {
        match self {
            RecordRows::State { order, .. } | RecordRows::Collection { order, .. } => order,
        }
    }

    fn id(&self, i: usize) -> Arg {
        Arg::Lit(self.list()[i].get("id").cloned().unwrap_or(Value::Null))
    }

    /// The tick: flips the row's `check` field.
    fn flip(&self, i: usize, check: &str, done: bool) -> Op {
        match self {
            RecordRows::State { path, .. } => Op::Toggle(sub(&sub(path, &i.to_string()), check)),
            RecordRows::Collection { name, .. } => Op::Update { collection: name.clone(), id: self.id(i), value: vec![(check.to_string(), Arg::Lit(Value::Bool(!done)))] },
        }
    }

    fn remove(&self, i: usize) -> Op {
        match self {
            RecordRows::State { path, .. } => Op::Remove(path.clone(), Arg::Lit(Value::from(i))),
            RecordRows::Collection { name, .. } => Op::Delete { collection: name.clone(), id: self.id(i) },
        }
    }

    /// Fills a form's draft from the row (a collection record keeps its id as `_id`, so saving changes it).
    fn load(&self, form: &ops::Path, i: usize) -> Op {
        match self {
            RecordRows::State { path, .. } => Op::Load { form: form.clone(), from: path.clone(), at: Arg::Lit(Value::from(i)) },
            RecordRows::Collection { list, .. } => {
                let mut draft = list[i].as_object().cloned().unwrap_or_default();
                let id = draft.remove("id").unwrap_or(Value::Null);
                for k in ["created", "updated", "ts"] {
                    draft.remove(k);
                }
                draft.insert("_id".into(), id);
                Op::Set(vec![(form.clone(), Arg::Lit(Value::Object(draft)))])
            }
        }
    }
}

/// The height a Keypad's keys want in a column (34 px keys).
/// Seven rows of dots (bit 6 the leftmost) in a `size` px square: lit dots in `ink`, the others not drawn.
fn dot_glyph(rows: [u8; 7], size: f32, ink: gpui::Rgba) -> AnyElement {
    let cell = size / 7.0;
    div()
        .size(px(size))
        .flex()
        .flex_col()
        .children(rows.into_iter().map(move |r| {
            div().flex().children((0..7).map(move |c| {
                let lit = r & (1 << (6 - c)) != 0;
                div().size(px(cell)).flex().items_center().justify_center().when(lit, |d| d.child(div().size(px(cell * 0.78)).rounded_full().bg(ink)))
            }))
        }))
        .into_any_element()
}

pub(crate) fn keypad_want(el: &Value) -> f32 {
    keypad_height(el, 34.0)
}

/// The most height a Keypad draws in a tile (its keys at their tallest); more would be empty.
pub(crate) fn keypad_cap(el: &Value) -> f32 {
    keypad_height(el, KEY_MAX)
}

fn keypad_height(el: &Value, key_h: f32) -> f32 {
    let cols = keypad_columns(el);
    let spans: Vec<usize> = props::items(el, "keys").iter().map(|k| k.get("span").and_then(Value::as_u64).map_or(1, |s| (s as usize).clamp(1, cols))).collect();
    let rows = keypad_rows(&spans, cols) as f32;
    rows * key_h + (rows - 1.0) * KEY_GAP
}

/// A Keypad's columns (1..6, default 4).
pub(crate) fn keypad_columns(el: &Value) -> usize {
    props::num(el, "columns").map_or(4, |c| c as usize).clamp(1, 6)
}

/// Rows a Keypad takes with these key spans.
pub(crate) fn keypad_rows(spans: &[usize], cols: usize) -> usize {
    let mut rows = 0;
    let mut used = cols;
    for &s in spans {
        if used + s > cols {
            rows += 1;
            used = s;
        } else {
            used += s;
        }
    }
    rows.max(1)
}

/// What a form's fields show before the user touches them: a Toggle's value (or off), a Segmented's or
/// Slider's value. Saving starts from these, so an untouched field still lands in the record.
fn field_defaults(el: &Value, out: &mut Map<String, Value>) {
    for c in props::children(el) {
        let key = props::text(c, "key");
        match props::ty(c) {
            "Toggle" if !key.is_empty() => {
                out.insert(key, Value::Bool(props::flag(c, "value")));
            }
            "Segmented" | "Slider" | "Stepper" if !key.is_empty() => {
                let v = props::get(c, "value").cloned().or_else(|| (props::ty(c) != "Segmented").then(|| Value::from(props::num(c, "min").unwrap_or(0.0))));
                if let Some(v) = v.filter(|v| !v.is_null()) {
                    out.insert(key, v);
                }
            }
            _ => field_defaults(c, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn timers_read_their_state() {
        let el = json!({ "type": "Timer", "props": { "key": "pomo", "seconds": 1500, "on_done": { "notify": "Break" } } });
        let idle = timer_reading(&el, None, 1000.0);
        assert_eq!(idle, Reading { elapsed: 0.0, left: Some(1500.0), running: false });
        let st = json!({ "pomo": { "start": 1000, "acc": 60 } });
        let r = timer_reading(&el, Some(&st), 1100.0);
        assert_eq!(r, Reading { elapsed: 160.0, left: Some(1340.0), running: true });
        assert_eq!(timer_face(r, false), ("22:20".to_string(), None, true));
        assert_eq!(timer_face(r, true), ("23".to_string(), Some(Word::Minutes), false), "Lean draws minutes");
        let last = timer_reading(&el, Some(&st), 2410.0);
        assert_eq!(timer_face(last, true), ("0:30".to_string(), None, true), "and seconds in the last minute");
        let over = timer_reading(&el, Some(&st), 9999.0);
        assert_eq!(over.left, Some(0.0));
        let watch = json!({ "type": "Timer", "props": { "key": "w", "mode": "stopwatch", "seconds": 60 } });
        let r = timer_reading(&watch, Some(&json!({ "w": { "acc": 3725.4 } })), 0.0);
        assert_eq!((r.left, timer_face(r, false).0), (None, "1:02:05".to_string()));
    }

    #[test]
    fn a_finished_countdown_stops_and_runs_its_done_operations() {
        let el = json!({ "type": "Timer", "props": { "key": "pomo", "seconds": 1500, "on_done": [{ "append": "sessions", "value": "=now" }] } });
        let ops = timer_finish(&el).unwrap();
        let mut st = json!({ "pomo": { "start": 1000, "acc": 0 } });
        ops::apply(&mut st, &ops, &Value::Null, ops::Clock { now: 2500.0, today: 0.0 }).unwrap();
        assert_eq!(st, json!({ "pomo": { "acc": 1500 }, "sessions": [2500] }));
        assert_eq!(timer_reading(&el, Some(&st), 3000.0), Reading { elapsed: 1500.0, left: Some(0.0), running: false });
        assert!(timer_finish(&json!({ "type": "Timer", "props": { "key": "w", "mode": "stopwatch" } })).is_none());
    }

    #[test]
    fn pause_keeps_the_elapsed_time() {
        let path = vec!["my-t".to_string()];
        let state = state_ref(&path);
        let pause = Op::Set(vec![(sub(&path, "acc"), expr_arg(&format!("{state}.acc + now - {state}.start"))), (sub(&path, "start"), Arg::Lit(Value::Null))]);
        let mut st = json!({ "my-t": { "start": 100, "acc": 5 } });
        ops::apply(&mut st, &[pause], &Value::Null, ops::Clock { now: 130.0, today: 0.0 }).unwrap();
        assert_eq!(st, json!({ "my-t": { "acc": 35 } }));
    }

    #[test]
    fn form_defaults_and_keypad_rows() {
        let form = json!({ "type": "Form", "props": { "key": "e", "to": "log" }, "children": [
            { "type": "Segmented", "props": { "key": "habit", "options": ["Run", "Read"], "value": "Run" } },
            { "type": "Stack", "children": [{ "type": "Toggle", "props": { "key": "hard", "label": "Hard" } }] },
            { "type": "Slider", "props": { "key": "mins", "min": 5 } },
            { "type": "Input", "props": { "key": "note" } }] });
        let mut d = Map::new();
        field_defaults(&form, &mut d);
        assert_eq!(Value::Object(d), json!({ "habit": "Run", "hard": false, "mins": 5.0 }));
        assert_eq!(keypad_rows(&[1; 20], 4), 5);
        assert_eq!(keypad_rows(&[1, 1, 1, 1, 2, 1, 1], 4), 2);
        assert_eq!(keypad_rows(&[], 4), 1);
    }

    #[test]
    fn collection_rows_make_collection_writes() {
        let list = vec![json!({ "id": "k1", "note": "lunch", "paid": false, "created": 5, "updated": 5, "ts": 5 })];
        let rows = RecordRows::Collection { order: vec![0], list, name: "expenses".into() };
        assert_eq!(rows.remove(0), Op::Delete { collection: "expenses".into(), id: Arg::Lit(json!("k1")) });
        assert_eq!(rows.flip(0, "paid", false), Op::Update { collection: "expenses".into(), id: Arg::Lit(json!("k1")), value: vec![("paid".into(), Arg::Lit(json!(true)))] });
        let mut st = json!({});
        let load = rows.load(&vec!["entry".to_string()], 0);
        ops::apply(&mut st, &[load], &Value::Null, ops::Clock { now: 0.0, today: 0.0 }).unwrap();
        assert_eq!(st, json!({ "entry": { "_id": "k1", "note": "lunch", "paid": false } }));
        // Saving the loaded draft changes that record.
        let save = ops::parse(&json!({ "submit": "entry", "to": "@expenses" })).unwrap();
        let fx = ops::apply(&mut st, &save, &Value::Null, ops::Clock { now: 0.0, today: 0.0 }).unwrap();
        assert!(matches!(&fx[0], ops::Effect::Collection { id: Some(id), .. } if id == "k1"));
    }

    #[test]
    fn record_fields_read_well() {
        assert_eq!(shown("ts", &json!(1000), 1300.0, crate::Lang::En), "5 min ago");
        assert_eq!(shown("done", &json!(true), 0.0, crate::Lang::En), "✓");
        assert_eq!(shown("note", &json!("5 km"), 0.0, crate::Lang::En), "5 km");
    }
}
