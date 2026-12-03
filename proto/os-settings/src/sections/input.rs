//! Keyboard and mouse: layouts (the first one is the default; the switch key cycles them), key
//! repeat, pointer speed and scrolling, and touchpad options when a touchpad is present. Every change
//! is applied live and saved to ~/.config/os/input.lua.
use super::picker::PickKind;
use super::{list_row, opts, Body, Ctl, Val};
use crate::keyboard::{self, Input, SWITCHES};
use crate::{i18n, ui, Load, Settings};
use gpui::{prelude::*, px, ClickEvent, Context, SharedString};
use os_ui::style;

impl Settings {
    pub(crate) fn load_input(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, keyboard::load, |this, r, _| this.input = r.into());
    }

    pub(super) fn input_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        match &self.input {
            Load::Ready(i) => {
                let i = i.clone();
                self.layouts_module(b, &i, cx);
            }
            Load::Failed(e) => b.push(super::failed(i18n::t("l_kb_layouts"), e)),
            Load::Loading => b.push(super::loading()),
        }
        if self.picker.as_ref().is_some_and(|p| p.kind == PickKind::Layout) {
            if let Some(p) = self.picker_module(cx) {
                b.push(p);
            }
        }
        self.rows(b, Some(i18n::t("grp_keyboard")), &["kb_switch", "repeat_rate", "repeat_delay"], cx);
        self.rows(b, Some(i18n::t("grp_pointer")), &["sensitivity", "natural_scroll"], cx);
        self.rows(b, Some(i18n::t("grp_touchpad")), &["tp_natural_scroll", "tap_to_click", "dwt"], cx);
    }

    fn layouts_module(&mut self, b: &mut Body, i: &Input, cx: &mut Context<Self>) {
        let names = &self.layouts;
        let name_of = |code: &str| names.iter().find(|(c, _)| c == code).map(|(_, n)| n.clone()).unwrap_or_default();
        let count = i.layouts.len();
        let mut m = ui::module().child(
            ui::head(i18n::t("l_kb_layouts")).child(ui::key("layout-add", i18n::t("add_layout"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.open_picker(PickKind::Layout, cx);
                cx.notify();
            }))),
        );
        for (n, code) in i.layouts.iter().enumerate() {
            let (c1, c2) = (code.clone(), code.clone());
            m = m.child(
                list_row()
                    .child(ui::dot(n == 0))
                    .child(ui::mono(code.to_uppercase()).w(px(48.0)))
                    .child(ui::mono(name_of(code)).flex_1().min_w_0().truncate().text_color(style::muted()))
                    .child(if n == 0 {
                        ui::key_off(SharedString::from(format!("layout-first-{code}")), i18n::t("default"))
                    } else {
                        ui::key(SharedString::from(format!("layout-first-{code}")), i18n::t("make_default"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.edit_layouts(cx, |l| {
                                l.retain(|x| *x != c1);
                                l.insert(0, c1.clone());
                            });
                            cx.notify();
                        }))
                    })
                    .when(count > 1, |d| {
                        d.child(ui::key(SharedString::from(format!("layout-rm-{code}")), i18n::t("remove"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.edit_layouts(cx, |l| l.retain(|x| *x != c2));
                            cx.notify();
                        })))
                    }),
            );
        }
        b.push(m.when_some(self.row_msg.as_ref().filter(|(r, _)| *r == "kb_layouts").and_then(|(_, msg)| ui::message(&Some(msg.clone()))), |d, msg| d.child(msg)));
        if names.is_empty() {
            self.bg(cx, keyboard::layout_names, |this, l, _| this.layouts = l);
        }
    }

    pub(crate) fn add_layout(&mut self, code: String, cx: &mut Context<Self>) {
        self.edit_layouts(cx, move |l| {
            if !l.contains(&code) {
                l.push(code.clone());
            }
        });
    }

    fn edit_layouts(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Vec<String>)) {
        let Load::Ready(i) = &mut self.input else { return };
        edit(&mut i.layouts);
        // Two or more layouts are useless without a switch key: give them the common one.
        if i.layouts.len() > 1 && i.switch().is_empty() {
            i.options = i.with_switch("grp:alt_shift_toggle");
        }
        let snapshot = i.clone();
        self.row_work("kb_layouts", None, cx, move || keyboard::apply(&snapshot), |_, _| {});
    }

    pub(super) fn input_ctl(&self, id: &str) -> Ctl {
        let i = match &self.input {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(i) => i,
        };
        let touch = |v: bool| if i.touchpad { Ctl::Toggle(v) } else { Ctl::Hidden };
        match id {
            "kb_layouts" => Ctl::Open(i.layouts.iter().map(|l| l.to_uppercase()).collect::<Vec<_>>().join(", ")),
            "kb_switch" => Ctl::Choice(
                opts(&[
                    (SWITCHES[0], "switch_none"),
                    (SWITCHES[1], "switch_alt_shift"),
                    (SWITCHES[2], "switch_super_space"),
                    (SWITCHES[3], "switch_ctrl_shift"),
                    (SWITCHES[4], "switch_caps"),
                ]),
                i.switch().to_string(),
            ),
            "repeat_rate" => Ctl::Level { v: i.repeat_rate as f64, min: 10.0, max: 60.0, step: 5.0, text: i18n::tf("per_sec", i.repeat_rate) },
            "repeat_delay" => Ctl::Level { v: i.repeat_delay as f64, min: 150.0, max: 1000.0, step: 50.0, text: format!("{} MS", i.repeat_delay) },
            "sensitivity" => Ctl::Level { v: i.sensitivity, min: -1.0, max: 1.0, step: 0.1, text: format!("{:+.1}", i.sensitivity) },
            "natural_scroll" => Ctl::Toggle(i.natural_scroll),
            "tp_natural_scroll" => touch(i.tp_natural_scroll),
            "tap_to_click" => touch(i.tap_to_click),
            "dwt" => touch(i.dwt),
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn input_set(&mut self, id: &'static str, v: Val, cx: &mut Context<Self>) {
        let Load::Ready(i) = &mut self.input else { return };
        match (id, v) {
            ("kb_switch", Val::Pick(g)) => i.options = i.with_switch(&g),
            ("repeat_rate", Val::Num(n)) => i.repeat_rate = n.round() as i64,
            ("repeat_delay", Val::Num(n)) => i.repeat_delay = n.round() as i64,
            ("sensitivity", Val::Num(n)) => i.sensitivity = (n * 10.0).round() / 10.0,
            ("natural_scroll", Val::Bool(b)) => i.natural_scroll = b,
            ("tp_natural_scroll", Val::Bool(b)) => i.tp_natural_scroll = b,
            ("tap_to_click", Val::Bool(b)) => i.tap_to_click = b,
            ("dwt", Val::Bool(b)) => i.dwt = b,
            _ => return,
        }
        self.debounce("input", 250, cx, move |this, cx| {
            let Load::Ready(i) = &this.input else { return };
            let snapshot = i.clone();
            this.row_work(id, None, cx, move || keyboard::apply(&snapshot), |_, _| {});
        });
    }
}
