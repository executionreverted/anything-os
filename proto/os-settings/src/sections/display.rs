//! Monitors: resolution, refresh rate and scale. A pick applies at once (hyprctl) and is saved for the
//! next start; for 15 seconds a KEEP / REVERT bar offers the way back, and without an answer the old
//! mode returns by itself (a mode the screen cannot show must not strand the user).
use super::{failed, loading, value_block, Body, Ctl};
use crate::{i18n, sys, ui, Load, Pick, Settings};
use gpui::{div, prelude::*, px, ClickEvent, Context, SharedString};
use os_ui::style;
use std::collections::HashMap;
use std::time::Duration;

const SCALES: [f64; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];
const REVERT_SECS: u32 = 15;

/// A change waiting for KEEP: the monitor, its mode before the change, seconds left.
#[derive(Clone, Debug, PartialEq)]
pub struct Revert {
    pub name: String,
    pub old: Pick,
    pub left: u32,
}

impl Settings {
    pub(crate) fn load_display(&mut self, cx: &mut Context<Self>) {
        self.bg(cx, sys::monitors, |this, r, _| {
            if let Ok(list) = &r {
                this.picks = list.iter().map(|m| (m.name.clone(), Pick { w: m.width, h: m.height, rate: m.refresh, scale: m.scale })).collect::<HashMap<_, _>>();
            }
            this.monitors = r.into();
        });
    }

    /// Applies `p` to monitor `name` now and starts (or restarts) the revert countdown.
    fn pick_display(&mut self, name: String, p: Pick, cx: &mut Context<Self>) {
        let Some(cur) = self.picks.get(&name).copied() else { return };
        if cur == p {
            return;
        }
        let old = match &self.revert {
            Some(r) if r.name == name => r.old,
            _ => cur,
        };
        self.picks.insert(name.clone(), p);
        self.apply_mode(name.clone(), p, cx);
        self.revert = Some(Revert { name, old, left: REVERT_SECS });
        self.revert_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let done = this
                .update(cx, |view, cx| {
                    let Some(r) = view.revert.as_mut() else { return true };
                    r.left = r.left.saturating_sub(1);
                    if r.left == 0 {
                        view.undo_display(cx);
                        return true;
                    }
                    cx.notify();
                    false
                })
                .unwrap_or(true);
            if done {
                break;
            }
        }));
    }

    fn apply_mode(&mut self, name: String, p: Pick, cx: &mut Context<Self>) {
        self.display_busy = true;
        self.display_msg = None;
        self.bg(cx, move || sys::apply_monitor(&name, p.w, p.h, p.rate, p.scale), move |this, r, cx| {
            this.display_busy = false;
            this.display_msg = r.err().map(Err);
            this.load_display(cx);
        });
    }

    fn undo_display(&mut self, cx: &mut Context<Self>) {
        self.revert_task = None;
        if let Some(r) = self.revert.take() {
            self.picks.insert(r.name.clone(), r.old);
            self.apply_mode(r.name, r.old, cx);
        }
        cx.notify();
    }

    fn keep_display(&mut self) {
        self.revert = None;
        self.revert_task = None;
    }

    pub(super) fn display_ctl(&self, id: &str) -> Ctl {
        if id.starts_with("night_") {
            return self.night_ctl(id);
        }
        let m = match &self.monitors {
            Load::Loading => return Ctl::Loading,
            Load::Failed(e) => return Ctl::Off(e.clone()),
            Load::Ready(l) => match l.first() {
                Some(m) => m,
                None => return Ctl::Off(i18n::t("no_monitors").to_string()),
            },
        };
        match id {
            "display_mode" => Ctl::Open(format!("{}×{} {:.0} Hz", m.width, m.height, m.refresh)),
            "display_scale" => Ctl::Open(format!("{}×", sys::fmt_scale(m.scale))),
            _ => Ctl::Hidden,
        }
    }

    pub(super) fn display(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        self.monitors_section(b, cx);
        self.night_section(b, cx);
    }

    fn monitors_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        let list = match &self.monitors {
            Load::Loading => return b.push(loading()),
            Load::Failed(e) => return b.push(failed(i18n::t("monitor"), e)),
            Load::Ready(l) => l.clone(),
        };
        if let Some(r) = self.revert.clone() {
            b.push(
                ui::module()
                    .child(ui::note(i18n::tf("keep_question", r.left)))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(ui::key("display-keep", i18n::t("keep"), true).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.keep_display();
                                cx.notify();
                            })))
                            .child(ui::key("display-revert", i18n::t("revert"), false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.undo_display(cx)))),
                    ),
            );
        }
        if list.is_empty() {
            b.push(ui::module().child(ui::status(i18n::t("no_monitors"))));
        }
        for (mi, m) in list.iter().enumerate() {
            let cur = Pick { w: m.width, h: m.height, rate: m.refresh, scale: m.scale };
            let pick = self.picks.get(&m.name).copied().unwrap_or(cur);
            let name = m.name.clone();

            // Resolutions (unique WxH), refresh rates of the picked resolution.
            let mut res: Vec<(u32, u32)> = Vec::new();
            for (w, h, _) in &m.modes {
                if !res.contains(&(*w, *h)) {
                    res.push((*w, *h));
                }
            }
            let rates: Vec<f64> = m.modes.iter().filter(|(w, h, _)| (*w, *h) == (pick.w, pick.h)).map(|(_, _, r)| *r).collect();
            let res_seg = ui::segmented().children(res.into_iter().map(|(w, h)| {
                let n = name.clone();
                let on = (w, h) == (pick.w, pick.h);
                let best_rate = m.modes.iter().filter(|(a, b, _)| (*a, *b) == (w, h)).map(|(_, _, r)| *r).fold(0.0, f64::max);
                ui::segment(SharedString::from(format!("res-{mi}-{w}x{h}")), format!("{w}×{h}"), on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.pick_display(n.clone(), Pick { w, h, rate: best_rate, ..pick }, cx);
                    cx.notify();
                }))
            }));
            let rate_seg = ui::segmented().children(rates.into_iter().map(|r| {
                let n = name.clone();
                let on = (r - pick.rate).abs() < 0.05;
                ui::segment(SharedString::from(format!("rate-{mi}-{r:.2}")), format!("{r:.0} Hz"), on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.pick_display(n.clone(), Pick { rate: r, ..pick }, cx);
                    cx.notify();
                }))
            }));
            let mut scales: Vec<f64> = SCALES.to_vec();
            if !scales.iter().any(|s| (s - m.scale).abs() < 0.01) {
                scales.push(m.scale);
                scales.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            }
            let scale_seg = ui::segmented().children(scales.into_iter().map(|s| {
                let n = name.clone();
                let on = (s - pick.scale).abs() < 0.01;
                ui::segment(SharedString::from(format!("scale-{mi}-{s}")), format!("{}×", sys::fmt_scale(s)), on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.pick_display(n.clone(), Pick { scale: s, ..pick }, cx);
                    cx.notify();
                }))
            }));
            let title = if m.description.is_empty() { m.name.clone() } else { m.description.clone() };
            b.push(
                ui::module()
                    .child(ui::head(&title).child(ui::label(m.name.clone()).text_color(style::faint())))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(28.0))
                            .child(value_block(i18n::t("resolution"), ui::dots(&format!("{}", m.width), 3.0), format!("{}×{}", m.width, m.height)))
                            .child(value_block(i18n::t("refresh_rate"), ui::dots(&format!("{:.0}", m.refresh), 3.0), "Hz".into()))
                            .child(value_block(i18n::t("scale"), ui::dots(&sys::fmt_scale(m.scale), 3.0), String::new())),
                    )
                    .child(super::row(i18n::t("resolution"), res_seg))
                    .child(super::row(i18n::t("refresh_rate"), rate_seg))
                    .child(super::row(i18n::t("scale"), scale_seg))
                    .when(self.display_busy, |d| d.child(ui::status(i18n::t("applying"))))
                    .when_some(ui::message(&self.display_msg), |d, msg| d.child(msg)),
            );
        }
    }
}
