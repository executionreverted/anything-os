//! Drawing the tile edit sheet (tileedit.rs): os-ui's TextInput in genui's Input frame, genui's
//! segmented row, the focus view's 30 px keys, the Info view's mono captions. Functional colour only:
//! the alert red for a refused field and a remove key under the pointer.
use crate::canvas::Palette;
use crate::i18n::{self, Sentence};
use crate::tileedit::{image_ok, label_of, num_text, repo_ok, Effect, Form, Kind, Section, Stop};
use crate::{style, Shell};
use gpui::{div, prelude::*, px, AnyElement, AppContext, Context, Entity, MouseButton, SharedString};
use os_ui::icons::{icon, tip, Icon};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::reveal::{RevealExt, Side};
use os_ui::style::Plate;
use serde_json::json;

/// The sheet's width, its padding and the gap from the screen edge, the bar and the dock.
const SHEET_W: f32 = 460.0;
const PAD: f32 = 24.0;
const EDGE: f32 = 24.0;
const TOP: f32 = 56.0;
const BOTTOM: f32 = 150.0;
/// Field rows (the genui Input's and key's sizes), the gap in a field, between fields and sections.
const ROW_H: f32 = 34.0;
const KEY: f32 = 30.0;
const GAP: f32 = 6.0;
const FIELD_GAP: f32 = 14.0;
const SECTION_GAP: f32 = 22.0;
/// A link row's label column.
const LINK_LABEL_W: f32 = 120.0;
/// Options per segmented row.
const SEG_PER_ROW: usize = 4;
/// What the picker lists under a repo, picture or folder field.
const PICK_CHIPS: usize = 8;

/// A section's or a field's caption: 10 px mono caps (the Info view's labels).
fn caption(text: &str, pal: &Palette) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(10.0)).text_color(pal.muted).child(text.sentence())
}

/// A line under a field saying what is wrong, in the alert red.
fn problem(text: &str) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(10.0)).text_color(style::red()).child(text.sentence()) // red: NEEDS-YOU
}

/// The frame of a text field (genui's Input: 34 px, the key well, its edge; red when refused).
fn field_frame(id: String, bad: bool, pal: &Palette) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .h(px(ROW_H))
        .px(px(10.0))
        .flex()
        .items_center()
        .rounded(px(10.0))
        .border_1()
        .border_color(if bad { style::red() } else { pal.edge })
        .bg(pal.key)
        .overflow_hidden()
}

/// An icon key (the focus view's: 30 px, the key well and edge); `on`: it has the keyboard.
fn key_el(id: String, glyph: Icon, label: &str, on: bool, pal: &Palette) -> gpui::Stateful<gpui::Div> {
    let pal = *pal;
    div()
        .id(SharedString::from(id))
        .flex_none()
        .size(px(KEY))
        .rounded(px(10.0))
        .bg(pal.key)
        .border_1()
        .border_color(if on { pal.fg } else { pal.edge })
        .cursor_pointer()
        .hover(move |s| s.bg(pal.key_hover).border_color(pal.faint))
        .active(move |s| s.bg(pal.faint))
        .flex()
        .items_center()
        .justify_center()
        .tooltip(tip(label.to_string()))
        .child(icon(glyph, 16.0, if on { pal.fg } else { pal.muted }))
}

/// A key with its words (ADD, CHANGE, ASK THE AGENT): the genui Button's shape.
fn word_key(id: String, glyph: Icon, label: &str, on: bool, pal: &Palette) -> gpui::Stateful<gpui::Div> {
    let pal = *pal;
    div()
        .id(SharedString::from(id))
        .flex_none()
        .h(px(KEY))
        .px(px(12.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(px(10.0))
        .bg(pal.key)
        .border_1()
        .border_color(if on { pal.fg } else { pal.edge })
        .cursor_pointer()
        .hover(move |s| s.bg(pal.key_hover).border_color(pal.faint))
        .active(move |s| s.bg(pal.faint))
        .child(icon(glyph, 14.0, pal.fg))
        .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(pal.fg).child(label.sentence()))
}

/// What a segment says: sizes as 2×1, the empty option as DEFAULT.
fn option_label(key: &str, o: &str) -> String {
    match (key, o) {
        (_, "") => i18n::t("te_default").to_string(),
        ("size", o) => o.replace('x', "×"),
        (_, o) => o.to_string(),
    }
}

impl Shell {
    /// The TextInput of a text stop, made on first draw; its typing goes into the form.
    fn edit_input(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(s) = self.tile_edit.as_ref() else { return };
        if s.inputs.contains_key(key) {
            return;
        }
        let Some(f) = s.form.as_ref() else { return };
        let text = f.text(key);
        let url_source = f.source.as_ref().is_some_and(|x| x.kind == "url");
        let placeholder = match key {
            "day.time" => "09:00".to_string(),
            "day.text" => i18n::t("te_remind_ph").to_string(),
            "source.text" if url_source => "https://".into(),
            k if k.ends_with(".url") => "https://".into(),
            k if k.ends_with(".label") => i18n::t("te_label").to_string(),
            _ => String::new(),
        };
        let spec = key == "spec";
        let input: Entity<TextInput> = cx.new(|cx| {
            let mut i = TextInput::new(cx, placeholder);
            if spec {
                i.set_max_rows(14, cx);
                i.set_enter_newline(true, cx);
                i.set_text_style(style::mono(), 12.0, 18.0, cx);
            } else {
                i.set_single_line(cx);
                i.set_max_rows(1, cx);
            }
            i.replace_text(text, cx);
            i
        });
        let k = key.to_string();
        cx.subscribe(&input, move |this: &mut Shell, input, ev: &TextInputEvent, cx| {
            match ev {
                TextInputEvent::Changed => {
                    let text = input.read(cx).text().to_string();
                    let Some(s) = this.tile_edit.as_mut() else { return };
                    let Some(f) = s.form.as_mut() else { return };
                    // A click into a field moves the walk there too.
                    f.focus_on(&k);
                    if f.set_text(&k, &text) {
                        s.errors.retain(|e, _| e.is_empty());
                        s.preview();
                    }
                }
                TextInputEvent::Submit(_) => {
                    if k == "day.text" || k == "day.time" {
                        this.tile_edit_remind();
                    } else if let Some(s) = this.tile_edit.as_mut() {
                        if let Some(f) = s.form.as_mut() {
                            // A picker field takes the first of its picks its words match.
                            let typed = f.text(&k);
                            let unsettled = f.defs.iter().find(|d| d.key == k).is_some_and(|d| match d.check.as_str() {
                                "repo" => !repo_ok(&typed),
                                "image" => !image_ok(&typed),
                                "folder" => !s.picks.contains(&typed),
                                _ => false,
                            });
                            if unsettled {
                                if let Some(r) = s.picks.iter().find(|r| r.to_lowercase().contains(&typed.to_lowercase())).cloned() {
                                    f.set_text(&k, &r);
                                    s.refill = true;
                                    s.preview();
                                }
                            }
                            if let Some(f) = s.form.as_mut() {
                                f.confirm();
                            }
                        }
                        s.focus_moved();
                    }
                }
                TextInputEvent::Cancel => this.finish_tile_edit(),
                _ => {}
            }
            cx.notify();
        })
        .detach();
        if let Some(s) = self.tile_edit.as_mut() {
            s.inputs.insert(key.to_string(), input);
        }
    }

    /// Runs a change of the form from a mouse press, as a key would.
    fn tile_edit_do(&mut self, change: impl FnOnce(&mut Form) -> bool, cx: &mut Context<Self>) {
        let Some(f) = self.tile_edit.as_mut().and_then(|s| s.form.as_mut()) else { return };
        let changed = change(f);
        self.tile_edit_effect(Effect { taken: true, changed, moved: true, ..Effect::default() }, cx);
    }

    /// The sheet, or None when it is closed.
    pub(crate) fn render_tile_edit(&mut self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The sheet opens and closes on the shared reveal (os_ui::reveal) from the edge it stands on.
        if self.tile_edit.is_none() {
            return self.render_tile_edit_leaving();
        }
        self.desk.sheet.open();
        let id = self.tile_edit.as_ref()?.id.clone();
        let pal = Palette::tile();
        // The right edge, or the left one when the tile is under the sheet there.
        let right_x = vw - SHEET_W - EDGE;
        let covered = self.desk.rects.iter().find(|r| r.0 == id).is_some_and(|r| r.1 + r.3 > right_x);
        let x = if covered { EDGE } else { right_x };
        let h = (vh - TOP - BOTTOM).max(320.0);

        // Each text stop's input exists and shows the form's value after an undo or a step.
        let stops = self.tile_edit.as_ref()?.form.as_ref().map(Form::stops).unwrap_or_default();
        let texts: Vec<String> = stops.iter().filter_map(|st| if let Stop::Text(k) = st { Some(k.clone()) } else { None }).collect();
        for k in &texts {
            self.edit_input(k, cx);
        }
        let s = self.tile_edit.as_mut()?;
        s.inputs.retain(|k, _| texts.contains(k));
        let refill = std::mem::take(&mut s.refill);
        let want = s.want.take();
        let jobs: Vec<(Entity<TextInput>, String, Option<bool>)> =
            s.inputs.iter().map(|(k, i)| (i.clone(), s.form.as_ref().map(|f| f.text(k)).unwrap_or_default(), want.as_ref().map(|w| w == k))).collect();
        for (input, value, focus) in jobs {
            input.update(cx, |i, cx| {
                if refill && i.text() != value {
                    i.replace_text(value, cx);
                }
                if let Some(on) = focus {
                    i.request_focus(on, cx);
                }
            });
        }
        let s = self.tile_edit.as_ref()?;
        let title = s.form.as_ref().map_or_else(|| self.canvas.views.get(&id).map(|v| v.title.clone()).unwrap_or_default(), |f| f.title.clone());
        let saving = s.saving;
        let done_on = s.form.as_ref().is_some_and(|f| f.current() == Stop::Done);
        let load_error = s.load_error.clone();
        let loaded = s.form.is_some();

        let done = key_el("te-done".into(), Icon::Check, i18n::t("te_done"), done_on, &pal).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _e, _w, cx| {
                this.finish_tile_edit();
                cx.stop_propagation();
                cx.notify();
            }),
        );
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .gap(px(10.0))
                    .font_family(style::mono())
                    .text_size(px(12.0))
                    .child(div().flex_none().text_color(pal.muted).child(i18n::t("te_edit").sentence()))
                    .child(div().min_w_0().truncate().text_color(pal.fg).child(title.sentence())),
            )
            .child(if saving { key_el("te-saving".into(), Icon::Loader, i18n::t("te_saving"), false, &pal) } else { done });

        let body: AnyElement = match (loaded, load_error) {
            (_, Some(e)) => problem(&e).into_any_element(),
            (false, None) => caption(i18n::t("te_loading"), &pal).into_any_element(),
            (true, None) => self.render_tile_edit_form(&pal, cx),
        };
        let hint = div().flex_none().font_family(style::mono()).text_size(px(10.0)).text_color(pal.faint).child(i18n::t("te_keys").sentence());
        let ph = self.desk.sheet.step();
        self.desk.busy |= ph.moving;
        self.desk.sheet_at = (x, h, !covered);
        let panel = div()
            .id("tile-edit")
            .absolute()
            .left(px(x))
            .top(px(TOP))
            .w(px(SHEET_W))
            .h(px(h))
            .rounded(px(style::RADIUS_PANEL))
            .bg(pal.bg)
            .border_1()
            .border_color(pal.edge)
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .p(px(PAD))
            // Presses inside the sheet stay in it: the desktop under it does not see them.
            .on_mouse_down(MouseButton::Left, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
            .on_mouse_down(MouseButton::Right, cx.listener(|_this, _e, _w, cx| cx.stop_propagation()))
            .child(head)
            .child(div().flex_none().h(px(1.0)).w_full().bg(pal.rule))
            .child(div().id("tile-edit-scroll").flex_1().min_h_0().overflow_y_scroll().child(body))
            .child(hint)
            .revealed(&ph, if covered { Side::Left } else { Side::Right });
        Some(panel.into_any_element())
    }

    /// A sheet that was just closed: its empty glass leaves toward its edge and melts (the content
    /// went with the sheet's state). Nothing once it is gone.
    fn render_tile_edit_leaving(&mut self) -> Option<AnyElement> {
        self.desk.sheet.close();
        if !self.desk.sheet.visible() {
            return None;
        }
        let ph = self.desk.sheet.step();
        self.desk.busy |= ph.moving;
        if !ph.visible {
            return None;
        }
        let (x, h, right) = self.desk.sheet_at;
        let pal = Palette::tile();
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(TOP))
                .w(px(SHEET_W))
                .h(px(h))
                .rounded(px(style::RADIUS_PANEL))
                .bg(pal.bg)
                .border_1()
                .border_color(pal.edge)
                .revealed(&ph, if right { Side::Right } else { Side::Left })
                .into_any_element(),
        )
    }

    /// A text stop's field: the input in its frame; a press puts the walk there.
    fn te_text(&self, k: &str, bad: bool, pal: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let key = k.to_string();
        let input = self.tile_edit.as_ref().and_then(|s| s.inputs.get(k)).cloned();
        field_frame(format!("te-f-{k}"), bad, pal)
            .flex_1()
            .min_w_0()
            .child(match input {
                Some(i) => div().flex_1().min_w_0().child(i).into_any_element(),
                None => div().flex_1().into_any_element(),
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    if let Some(s) = this.tile_edit.as_mut() {
                        if let Some(f) = s.form.as_mut() {
                            f.focus_on(&key);
                        }
                        s.focus_moved();
                    }
                    cx.notify();
                }),
            )
    }

    /// A row's keys: up, down, remove.
    fn te_row_keys(&self, k: &str, pal: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (up, down, gone) = (k.to_string(), k.to_string(), k.to_string());
        vec![
            key_el(format!("te-up-{k}"), Icon::ArrowUp, i18n::t("te_up"), false, pal)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.tile_edit_do(|f| f.move_row(&up, -1), cx);
                        cx.notify();
                    }),
                )
                .into_any_element(),
            key_el(format!("te-down-{k}"), Icon::ArrowDown, i18n::t("te_down"), false, pal)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.tile_edit_do(|f| f.move_row(&down, 1), cx);
                        cx.notify();
                    }),
                )
                .into_any_element(),
            key_el(format!("te-rm-{k}"), Icon::Trash, i18n::t("te_remove"), false, pal)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, _w, cx| {
                        this.tile_edit_do(|f| f.remove_row(&gone), cx);
                        cx.notify();
                    }),
                )
                .into_any_element(),
        ]
    }

    /// A segmented row (genui's: 28 px, 2 px inset, the chosen one inked), in rows of four.
    fn te_segmented(&self, k: &str, pal: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let pal = *pal;
        let Some(f) = self.tile_edit.as_ref().and_then(|s| s.form.as_ref()) else { return div().into_any_element() };
        let (opts, chosen) = f.choice(k);
        let focused = f.current() == Stop::Choice(k.to_string());
        let rows: Vec<AnyElement> = opts
            .chunks(SEG_PER_ROW)
            .enumerate()
            .map(|(r, chunk)| {
                let segs: Vec<AnyElement> = chunk
                    .iter()
                    .enumerate()
                    .map(|(i, o)| {
                        let on = *o == chosen;
                        let (key, value) = (k.to_string(), o.clone());
                        div()
                            .id(SharedString::from(format!("te-seg-{k}-{r}-{i}")))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(7.0))
                            .when(on, |d| d.bg(pal.fg))
                            .when(!on, |d| d.cursor_pointer().hover(move |h| h.bg(pal.key_hover)))
                            .child(div().truncate().font_family(style::mono()).text_size(px(10.0)).text_color(if on { pal.bg } else { pal.muted }).child(option_label(k, o).sentence()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.tile_edit_pick(&key, &value);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .into_any_element()
                    })
                    .collect();
                div().h(px(28.0)).p(px(2.0)).flex().gap(px(2.0)).rounded(px(9.0)).border_1().border_color(if focused { pal.fg } else { pal.edge }).bg(pal.key).children(segs).into_any_element()
            })
            .collect();
        div().flex().flex_col().gap(px(GAP)).children(rows).into_any_element()
    }

    /// CONTENT, LOOK, SOURCE and ADVANCED, in that order.
    fn render_tile_edit_form(&self, pal: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let pal = *pal;
        let Some(s) = self.tile_edit.as_ref() else { return div().into_any_element() };
        let Some(f) = s.form.as_ref() else { return div().into_any_element() };
        let cur = f.current();
        let problems = f.problems();
        let errors = s.errors.clone();
        let err = move |k: &str| -> Option<String> { errors.get(k).cloned().or_else(|| problems.get(k).map(|m| i18n::t(m).to_string())) };
        let field = |label: &str, control: AnyElement, bad: Option<String>| -> AnyElement {
            div().flex().flex_col().gap(px(GAP)).child(caption(label, &pal)).child(control).children(bad.map(|b| problem(&b))).into_any_element()
        };

        let mut content: Vec<AnyElement> = Vec::new();
        // A calendar day: its reminders, then the one to add.
        if let Some((day, list)) = &f.day {
            let mut rows: Vec<AnyElement> = Vec::new();
            for (rid, at, text) in list {
                let gone = rid.clone();
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(GAP))
                        .child(div().w(px(48.0)).font_family(style::mono()).text_size(px(12.0)).text_color(pal.muted).child(at.clone()))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(13.0)).text_color(pal.fg).child(text.clone()))
                        .child(key_el(format!("te-unremind-{rid}"), Icon::Trash, i18n::t("te_remove"), cur == Stop::Unremind(rid.clone()), &pal).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _e, _w, cx| {
                                this.tile_edit_unremind(gone.clone());
                                cx.notify();
                            }),
                        ))
                        .into_any_element(),
                );
            }
            if list.is_empty() {
                rows.push(caption(i18n::t("te_no_reminders"), &pal).into_any_element());
            }
            let add = div()
                .flex()
                .gap(px(GAP))
                .child(self.te_text("day.time", false, &pal, cx).flex_none().w(px(76.0)))
                .child(self.te_text("day.text", err("day.text").is_some(), &pal, cx))
                .child(key_el("te-remind".into(), Icon::Plus, i18n::t("te_remind"), false, &pal).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.tile_edit_remind();
                        cx.notify();
                    }),
                ));
            rows.push(add.into_any_element());
            content.push(field(&i18n::tf("te_day", day.clone()), div().flex().flex_col().gap(px(GAP)).children(rows).into_any_element(), err("day.text")));
        }
        if f.writes_itself {
            content.push(caption(i18n::t("te_writes_itself"), &pal).into_any_element());
        }
        let mut source: Vec<AnyElement> = Vec::new();
        for (d, v) in f.defs.iter().zip(&f.vals) {
            let label = label_of(&d.name);
            let n = v.as_array().map_or(0, Vec::len);
            let el = match &d.kind {
                Kind::Text | Kind::Num => {
                    let mut ctl = div().flex().gap(px(GAP)).child(self.te_text(&d.key, err(&d.key).is_some(), &pal, cx));
                    if d.kind == Kind::Num {
                        for (glyph, by, words) in [(Icon::Minus, -1.0, i18n::t("te_less")), (Icon::Plus, 1.0, i18n::t("te_more"))] {
                            let k = d.key.clone();
                            ctl = ctl.child(key_el(format!("te-step-{}-{by}", d.key), glyph, words, false, &pal).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.tile_edit_do(
                                        |f| {
                                            let n = f.text(&k).trim().parse::<f64>().unwrap_or(0.0) + by;
                                            f.step();
                                            f.set_text(&k, &num_text(&json!(n)))
                                        },
                                        cx,
                                    );
                                    if let Some(s) = this.tile_edit.as_mut() {
                                        s.refill = true;
                                    }
                                    cx.notify();
                                }),
                            ));
                        }
                    }
                    let mut col = div().flex().flex_col().gap(px(GAP)).child(ctl);
                    // The picker: the user's repos (gh), picture files or picture folders the typed words
                    // match (a picture by its file name).
                    if ["repo", "image", "folder"].contains(&d.check.as_str()) && !s.picks.is_empty() {
                        let typed = f.text(&d.key).to_lowercase();
                        let mut chips: Vec<AnyElement> = Vec::new();
                        for r in s.picks.iter().filter(|r| typed.is_empty() || r.to_lowercase().contains(&typed)).take(PICK_CHIPS) {
                            let (k, value) = (d.key.clone(), r.clone());
                            let shown = if d.check == "image" { r.rsplit('/').next().unwrap_or(r).to_string() } else { r.clone() };
                            chips.push(
                                div()
                                    .id(SharedString::from(format!("te-pick-{r}")))
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .bg(pal.key)
                                    .cursor_pointer()
                                    .hover(move |st| st.bg(pal.key_hover))
                                    .font_family(style::mono())
                                    .text_size(px(10.0))
                                    .text_color(pal.fg)
                                    .child(shown)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _e, _w, cx| {
                                            this.tile_edit_do(|f| f.set_text(&k, &value), cx);
                                            if let Some(s) = this.tile_edit.as_mut() {
                                                s.refill = true;
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .into_any_element(),
                            );
                        }
                        col = col.child(div().flex().flex_wrap().gap(px(GAP)).children(chips));
                    }
                    col.into_any_element()
                }
                Kind::Choice(_) => self.te_segmented(&d.key, &pal, cx),
                Kind::List | Kind::Links | Kind::Records { .. } => {
                    let mut rows: Vec<AnyElement> = Vec::new();
                    for i in 0..n {
                        let rk = format!("{}.{i}", d.key);
                        let mut row = div().flex().items_center().gap(px(GAP));
                        if let Kind::Records { tick: Some(t), .. } = &d.kind {
                            let on = v[i][t.as_str()].as_bool().unwrap_or(false);
                            let k = rk.clone();
                            row = row.child(key_el(format!("te-tick-{rk}"), if on { Icon::CheckSquare } else { Icon::Square }, i18n::t("te_tick"), cur == Stop::Tick(rk.clone()), &pal).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _e, _w, cx| {
                                    this.tile_edit_do(|f| f.toggle_tick(&k), cx);
                                    cx.notify();
                                }),
                            ));
                        }
                        row = match d.kind {
                            Kind::Links => {
                                let (lk, uk) = (format!("{rk}.label"), format!("{rk}.url"));
                                row.child(self.te_text(&lk, err(&lk).is_some(), &pal, cx).flex_none().w(px(LINK_LABEL_W))).child(self.te_text(&uk, err(&uk).is_some(), &pal, cx))
                            }
                            _ => row.child(self.te_text(&rk, err(&rk).is_some(), &pal, cx)),
                        };
                        let bad = [rk.clone(), format!("{rk}.label"), format!("{rk}.url")].iter().find_map(|k| err(k));
                        rows.push(div().flex().flex_col().gap(px(4.0)).child(row.children(self.te_row_keys(&rk, &pal, cx))).children(bad.map(|b| problem(&b))).into_any_element());
                    }
                    let k = d.key.clone();
                    let add = word_key(format!("te-add-{}", d.key), Icon::Plus, i18n::t("te_add"), cur == Stop::Add(d.key.clone()), &pal).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.tile_edit_do(|f| f.add_row(&k), cx);
                            cx.notify();
                        }),
                    );
                    div().flex().flex_col().gap(px(GAP)).children(rows).child(div().flex().child(add)).into_any_element()
                }
            };
            let bad = if matches!(d.kind, Kind::Text | Kind::Num | Kind::Choice(_)) || n == 0 { err(&d.key) } else { None };
            let el = field(&label, el, bad);
            match d.section {
                Section::Source => source.push(el),
                _ => content.push(el),
            }
        }

        // LOOK: the title, the sizes it has a design for, the hue chip, pin.
        let mut look: Vec<AnyElement> = vec![field(i18n::t("te_title"), div().flex().child(self.te_text("title", err("title").is_some(), &pal, cx)).into_any_element(), err("title"))];
        if f.sizes.len() > 1 {
            look.push(field(i18n::t("te_size"), self.te_segmented("size", &pal, cx), None));
        }
        let hue_focused = cur == Stop::Choice("hue".into());
        let mut hues: Vec<AnyElement> = Vec::new();
        for p in std::iter::once(None).chain(Plate::ALL.iter().copied().map(Some)) {
            let on = f.plate.as_deref() == p.map(Plate::key);
            let value = p.map(|p| p.key().to_string()).unwrap_or_default();
            // The tile header's square hue chip, larger.
            let chip = div().size(px(12.0));
            let chip = match p {
                Some(p) => chip.bg(p.fill()),
                None => chip.border_1().border_color(pal.faint),
            };
            hues.push(
                div()
                    .id(SharedString::from(format!("te-hue-{value}")))
                    .size(px(KEY))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.0))
                    .bg(if on { pal.key_hover } else { pal.key })
                    .border_1()
                    .border_color(if on || hue_focused && on { pal.fg } else { pal.edge })
                    .cursor_pointer()
                    .hover(move |st| st.bg(pal.key_hover))
                    .tooltip(tip(option_label("hue", &value).sentence()))
                    .child(chip)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            this.tile_edit_pick("hue", &value);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            );
        }
        // The walk on the hue row: an ink tick before it.
        let hue_row = div().flex().items_center().gap(px(4.0)).when(hue_focused, |d| d.child(div().w(px(2.0)).h(px(KEY)).bg(pal.fg))).children(hues);
        look.push(field(i18n::t("te_hue"), hue_row.into_any_element(), err("plate")));
        let (glyph, words) = if f.pinned { (Icon::PinOff, i18n::t("m_unpin")) } else { (Icon::Pin, i18n::t("m_pin")) };
        look.push(
            div()
                .flex()
                .child(word_key("te-pin".into(), glyph, words, cur == Stop::Pin, &pal).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.tile_edit_effect(Effect { taken: true, pin: true, ..Effect::default() }, cx);
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        );

        // SOURCE: what it reads and how often; an agent's command is changed only after CHANGE.
        if let Some(src) = &f.source {
            let every = src.every.as_u64().map(|e| i18n::tf("te_every", e)).unwrap_or_default();
            let what = div().flex().flex_col().gap(px(4.0)).child(div().font_family(style::mono()).text_size(px(12.0)).text_color(pal.fg).child(src.text.clone())).child(caption(&every, &pal));
            let kind_label = match src.kind.as_str() {
                "url" => i18n::t("te_src_url"),
                "command" => i18n::t("te_src_command"),
                _ => i18n::t("te_source"),
            };
            source.insert(0, field(kind_label, what.into_any_element(), None));
            if !src.own && src.kind != "collection" {
                if f.source_open {
                    let guard = if src.kind == "command" { i18n::t("te_cmd_guard") } else { "" };
                    let ctl = div().flex().flex_col().gap(px(GAP)).child(div().flex().child(self.te_text("source.text", err("source").is_some(), &pal, cx))).child(caption(guard, &pal));
                    source.push(field(i18n::t("te_change"), ctl.into_any_element(), err("source")));
                } else {
                    source.push(
                        div()
                            .flex()
                            .child(word_key("te-change".into(), Icon::Rename, i18n::t("te_change"), cur == Stop::Change, &pal).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _e, _w, cx| {
                                    this.tile_edit_do(
                                        |f| {
                                            f.source_open = true;
                                            f.focus_on("source.text");
                                            false
                                        },
                                        cx,
                                    );
                                    cx.notify();
                                }),
                            ))
                            .into_any_element(),
                    );
                }
            }
        }

        // ADVANCED: an agent tile's spec as JSON; the agent is the second way, never the first.
        let mut advanced: Vec<AnyElement> = Vec::new();
        if f.spec.is_some() {
            let input = s.inputs.get("spec").cloned();
            let frame = div()
                .id("te-f-spec")
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(if err("spec").is_some() { style::red() } else { pal.edge })
                .bg(pal.key)
                .children(input)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        if let Some(s) = this.tile_edit.as_mut() {
                            if let Some(f) = s.form.as_mut() {
                                f.focus_on("spec");
                            }
                            s.focus_moved();
                        }
                        cx.notify();
                    }),
                );
            advanced.push(field(i18n::t("te_spec"), frame.into_any_element(), err("spec")));
        }
        advanced.push(
            div()
                .flex()
                .child(word_key("te-ask".into(), Icon::Ask, i18n::t("te_ask"), cur == Stop::Ask, &pal).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        this.tile_edit_effect(Effect { taken: true, ask: true, ..Effect::default() }, cx);
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        );

        let section = |name: &str, items: Vec<AnyElement>| -> Option<AnyElement> {
            (!items.is_empty()).then(|| div().flex().flex_col().gap(px(FIELD_GAP)).child(caption(name, &pal).text_color(pal.fg)).children(items).into_any_element())
        };
        let general = s.errors.get("").map(|e| problem(e).into_any_element());
        div()
            .flex()
            .flex_col()
            .gap(px(SECTION_GAP))
            .children(general)
            .children(section(i18n::t("te_content"), content))
            .children(section(i18n::t("te_look"), look))
            .children(section(i18n::t("te_source"), source))
            .children(section(i18n::t("te_advanced"), advanced))
            .into_any_element()
    }

    /// A segment or a hue pressed: the size goes to the layout at once (its own desktop undo); the
    /// rest is the sheet's.
    fn tile_edit_pick(&mut self, key: &str, value: &str) {
        let Some(s) = self.tile_edit.as_mut() else { return };
        let Some(f) = s.form.as_mut() else { return };
        f.focus_on(key);
        if !f.pick(key, value) {
            s.focus_moved();
            return;
        }
        if key == "size" {
            let id = s.id.clone();
            self.hist_mark(&id);
            self.canvas.user_sizes.insert(id, crate::canvas::parse_size(value));
            self.canvas.save_layout();
            self.hist_moved();
        } else {
            s.preview();
        }
        if let Some(s) = self.tile_edit.as_mut() {
            s.focus_moved();
        }
    }
}
