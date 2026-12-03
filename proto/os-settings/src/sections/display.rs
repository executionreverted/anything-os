//! Monitors: resolution, refresh rate and scale (hyprctl), saved for the next start.
use super::{failed, loading, row, value_block};
use crate::{i18n, sys, ui, Load, Pick, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, SharedString};
use std::collections::HashMap;

const SCALES: [f64; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

impl Settings {
    pub(crate) fn load_display(&mut self, cx: &mut Context<Self>) {
        self.monitors = Load::Loading;
        self.bg(cx, sys::monitors, |this, r, _| {
            if let Ok(list) = &r {
                this.picks = list.iter().map(|m| (m.name.clone(), Pick { w: m.width, h: m.height, rate: m.refresh, scale: m.scale })).collect::<HashMap<_, _>>();
            }
            this.monitors = r.into();
        });
    }

    fn apply_display(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(p) = self.picks.get(&name).copied() else { return };
        self.display_busy = true;
        self.display_msg = None;
        let n = name.clone();
        self.bg(cx, move || sys::apply_monitor(&n, p.w, p.h, p.rate, p.scale), move |this, r, cx| {
            this.display_busy = false;
            this.display_msg = Some(r.map(|_| i18n::tf("display_applied", format!("{name} {}x{} @ {:.0} · {}", p.w, p.h, p.rate, sys::fmt_scale(p.scale)))));
            this.load_display(cx);
        });
    }

    pub(super) fn display(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let list = match &self.monitors {
            Load::Loading => return vec![loading()],
            Load::Failed(e) => return vec![failed(1, i18n::t("monitor"), e)],
            Load::Ready(l) => l.clone(),
        };
        let mut out = Vec::new();
        if list.is_empty() {
            out.push(ui::module().child(ui::module_head(1, i18n::t("monitor"))).child(ui::status(i18n::t("no_monitors"))).into_any_element());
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
                    if let Some(p) = this.picks.get_mut(&n) {
                        if (p.w, p.h) != (w, h) {
                            p.w = w;
                            p.h = h;
                            p.rate = best_rate;
                        }
                    }
                    this.display_msg = None;
                    cx.notify();
                }))
            }));
            let rate_seg = ui::segmented().children(rates.into_iter().map(|r| {
                let n = name.clone();
                let on = (r - pick.rate).abs() < 0.05;
                ui::segment(SharedString::from(format!("rate-{mi}-{r:.2}")), format!("{r:.2} HZ"), on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(p) = this.picks.get_mut(&n) {
                        p.rate = r;
                    }
                    cx.notify();
                }))
            }));
            let mut scales: Vec<f64> = SCALES.to_vec();
            if !scales.iter().any(|s| (s - m.scale).abs() < 0.01) {
                scales.push(m.scale);
                scales.sort_by(|a, b| a.partial_cmp(b).unwrap());
            }
            let scale_seg = ui::segmented().children(scales.into_iter().map(|s| {
                let n = name.clone();
                let on = (s - pick.scale).abs() < 0.01;
                ui::segment(SharedString::from(format!("scale-{mi}-{s}")), format!("{}×", sys::fmt_scale(s)), on).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(p) = this.picks.get_mut(&n) {
                        p.scale = s;
                    }
                    cx.notify();
                }))
            }));

            let changed = pick != cur;
            let busy = self.display_busy;
            let apply = if changed && !busy {
                let n = name.clone();
                ui::key(SharedString::from(format!("apply-{mi}")), i18n::t("apply"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.apply_display(n.clone(), cx);
                    cx.notify();
                }))
            } else {
                ui::key_off(SharedString::from(format!("apply-{mi}")), i18n::t("apply"))
            };
            let revert = changed.then(|| {
                let n = name.clone();
                ui::key(SharedString::from(format!("revert-{mi}")), i18n::t("cancel"), false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.picks.insert(n.clone(), cur);
                    cx.notify();
                }))
            });

            let title = if m.description.is_empty() { m.name.clone() } else { format!("{} · {}", m.name, m.description) };
            let module = ui::module()
                .child(ui::module_head(mi + 1, &format!("{} · {}", i18n::t("monitor"), title)).child(ui::key("display-refresh", i18n::t("refresh"), false).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.display_msg = None;
                        this.load_display(cx);
                        cx.notify();
                    }),
                )))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(24.0))
                        .child(value_block(i18n::t("current"), ui::dots(&format!("{}", m.width), 3.0), format!("{}×{}", m.width, m.height)))
                        .child(value_block(i18n::t("refresh_rate"), ui::dots(&format!("{:.0}", m.refresh), 3.0), "HZ".into()))
                        .child(value_block(i18n::t("scale"), ui::dots(&sys::fmt_scale(m.scale), 3.0), format!("{},{}", m.x, m.y))),
                )
                .child(row(i18n::t("resolution"), res_seg))
                .child(row(i18n::t("refresh_rate"), rate_seg))
                .child(row(i18n::t("scale"), scale_seg))
                .child(div().flex().items_center().gap(px(10.0)).child(apply).children(revert).when(busy, |d| d.child(ui::status(i18n::t("loading")))));
            out.push(module.into_any_element());
        }
        let mut foot = ui::module().child(ui::note(i18n::t("display_note")));
        if let Some(m) = ui::message(&self.display_msg) {
            foot = foot.child(m);
        }
        out.push(foot.into_any_element());
        out
    }
}
