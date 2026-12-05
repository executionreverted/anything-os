//! The Overview: one card per harness account (sign-in, plan, the plan's usage windows with their reset
//! times, today and the last 14 days), the OS agent's live context and cost, a 14-day usage chart with
//! a bar per day stacked by harness, and the most recent sessions.
use crate::i18n::t;
use crate::model::*;
use crate::usage::{self, Account, Limits, SignIn, WinKind, Window as Win};
use crate::{hhmm, keycap, label, module, title_of, Hub, View, GAP, INNER, PAD};
use gpui::{div, prelude::*, px, AnyElement, Context, Div, MouseButton, SharedString, Window};
use os_ui::icons::{icon, tip, Icon};
use os_ui::style;

const CARD_H: f32 = 236.0;
const CHART_H: f32 = 150.0;
const ORDER: [Harness; 4] = [Harness::Claude, Harness::Codex, Harness::OpenCode, Harness::Os];

/// The shade of a harness in the chart (inks, strongest first: color is not used for identity).
fn shade(h: Harness) -> gpui::Rgba {
    let (ink, paper) = (style::text(), style::tile());
    match h {
        Harness::Claude => ink,
        Harness::Codex => style::blend(ink, paper, 0.3),
        Harness::OpenCode => style::blend(ink, paper, 0.55),
        Harness::Os => style::blend(ink, paper, 0.75),
    }
}

/// "2h 10m", "3d 4h", "12m": time until `ms`.
pub fn left(ms: i64) -> String {
    let m = ((ms - now_ms()).max(0) + 59_999) / 60_000;
    let (d, h, mm) = (m / 1440, (m % 1440) / 60, m % 60);
    if d > 0 {
        format!("{d}{} {h}{}", t("unit_d"), t("unit_h"))
    } else if h > 0 {
        format!("{h}{} {mm}{}", t("unit_h"), t("unit_m"))
    } else {
        format!("{mm}{}", t("unit_m"))
    }
}

fn win_name(k: WinKind) -> String {
    match k {
        WinKind::FiveHour => t("win_5h").into(),
        WinKind::Week => t("win_week").into(),
        WinKind::WeekOpus => t("win_week_opus").into(),
        WinKind::WeekSonnet => t("win_week_sonnet").into(),
        WinKind::Other(min) if min % 1440 == 0 => format!("{} {}", min / 1440, t("unit_days")),
        WinKind::Other(min) if min % 60 == 0 => format!("{} {}", min / 60, t("unit_hours")),
        WinKind::Other(min) => format!("{min} {}", t("unit_m")),
    }
}

/// A plan window: its name and percent, a bar, and when it resets.
pub fn meter(w: &Win, width: f32) -> Div {
    let full = w.used >= 90.0;
    // red: KEY-DATUM (a plan window is nearly used up)
    let ink = if full { style::red() } else { style::text() };
    div()
        .w(px(width))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(div().flex().items_center().justify_between().child(label(win_name(w.kind), style::muted())).child(label(format!("{:.0}%", w.used), ink)))
        .child(div().h(px(4.0)).rounded_full().bg(style::key_hover()).child(div().h_full().w(px(width * (w.used / 100.0).clamp(0.0, 1.0))).rounded_full().bg(ink)))
        .child(label(w.resets_ms.map(|r| format!("{} {}", t("resets_in"), left(r))).unwrap_or_default(), style::faint()))
}

/// "12.4K  $0.40" or "12.4K".
fn amount(a: &Account, c: &usage::Cost) -> String {
    if a.has_cost {
        format!("{}  {}", usage::tokens(c.tokens.total()), usage::money(c.usd, "USD"))
    } else {
        usage::tokens(c.tokens.total())
    }
}

impl Hub {
    pub fn overview_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "tab" => self.cycle_side(false, window, cx),
            "enter" | "down" => self.go(View::Sessions, None, window, cx),
            "1" | "2" | "3" | "4" => {
                let i: usize = key.parse().unwrap_or(1);
                self.go(View::Sessions, Some(ORDER[i - 1]), window, cx);
            }
            _ => return false,
        }
        true
    }

    fn account_card(&self, a: &Account, w: f32, cx: &mut Context<Self>) -> AnyElement {
        let h = a.harness;
        let inner = w - 32.0;
        let mut body: Vec<AnyElement> = Vec::new();
        match &a.limits {
            Limits::Windows { list, .. } if !list.is_empty() => {
                for win in list.iter().take(2) {
                    body.push(meter(win, inner).into_any_element());
                }
            }
            Limits::Windows { .. } => body.push(label(t("limits_unknown"), style::faint()).into_any_element()),
            Limits::Unknown(why) => body.push(div().font_family(style::sans()).text_size(px(12.0)).line_height(px(17.0)).text_color(style::faint()).child(t(why)).into_any_element()),
            Limits::None => match &a.live {
                Some(l) if l.size > 0 => {
                    let used = (l.used as f32 / l.size as f32 * 100.0).clamp(0.0, 100.0);
                    let win = Win { kind: WinKind::Other(0), used, resets_ms: None };
                    body.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(div().flex().justify_between().child(label(t("context"), style::muted())).child(label(format!("{} / {}", usage::tokens(l.used), usage::tokens(l.size)), style::text())))
                            .child(div().h(px(4.0)).rounded_full().bg(style::key_hover()).child(div().h_full().w(px(inner * win.used / 100.0)).rounded_full().bg(if used >= 90.0 {
                                // red: KEY-DATUM (the context is nearly full)
                                style::red()
                            } else {
                                style::text()
                            })))
                            .child(label(
                                [l.cost.as_ref().map(|(c, cur)| format!("{} {}", t("session_cost"), usage::money(*c, cur))), l.turn.map(|(i, o)| format!("{} {}/{}", t("last_turn"), usage::tokens(i), usage::tokens(o)))]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join("   "),
                                style::faint(),
                            ))
                            .into_any_element(),
                    );
                }
                _ if h == Harness::Os => body.push(label(t("os_no_live"), style::faint()).into_any_element()),
                _ => body.push(label(t("no_plan_windows"), style::faint()).into_any_element()),
            },
        }
        let (state, signin_key) = if !a.installed {
            (t("not_installed"), false)
        } else {
            match a.signin {
                SignIn::Yes => (t("signed_in"), false),
                SignIn::ApiKey => (t("api_key"), false),
                SignIn::Expired => (t("signin_expired"), h != Harness::Os),
                SignIn::No if h == Harness::Os => (t("free_models"), false),
                SignIn::No if h == Harness::OpenCode => (t("free_models"), true),
                SignIn::No => (t("not_signed_in"), true),
            }
        };
        let key = signin_key.then(|| {
            crate::word_key(SharedString::from(format!("ov-signin-{}", h.slug())), if crate::signin::in_app(h) { Icon::Lock } else { Icon::Terminal }, t("sign_in"), true).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, w, cx| {
                    this.start_sign_in(h, w, cx);
                    cx.stop_propagation();
                }),
            )
        });
        // Tokens, and the cost under them where there is one, so a narrow card never runs out at the right.
        let figure = |k: &'static str, c: &usage::Cost| {
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(label(t(k), style::faint()))
                .child(div().font_family(style::mono()).text_size(px(13.0)).text_color(style::text()).child(usage::tokens(c.tokens.total())))
                .when(a.has_cost, |d| d.child(div().font_family(style::mono()).text_size(px(12.0)).text_color(style::muted()).child(usage::money(c.usd, "USD"))))
        };
        let today = a.today();
        let period = a.period();
        div()
            .id(SharedString::from(format!("acct-{}", h.slug())))
            .w(px(w))
            .min_h(px(CARD_H))
            .flex_none()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .rounded(px(style::RADIUS))
            .bg(style::card())
            .border_1()
            .border_color(style::edge())
            .cursor_pointer()
            .hover(|s| s.border_color(style::edge_lit()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, w, cx| {
                    this.go(View::Sessions, Some(h), w, cx);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().size(px(8.0)).rounded_full().bg(shade(h)))
                    .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).child(h.name()))
                    .children(a.plan.clone().map(|p| keycap_text(p))),
            )
            .child(div().h(px(30.0)).flex().items_center().gap(px(8.0)).child(label(state, if matches!(a.signin, SignIn::Yes | SignIn::ApiKey) && a.installed { style::text() } else { style::muted() })).child(div().flex_1()).children(key))
            .child(div().flex_1().flex().flex_col().gap(px(12.0)).children(body))
            .child(div().flex().gap(px(20.0)).child(figure("today", &today)).child(figure("days_14", &period)))
            .into_any_element()
    }

    fn chart(&self, w: f32) -> Div {
        let accounts: Vec<&Account> = ORDER.iter().filter_map(|h| self.account(*h)).collect();
        let n = accounts.first().map_or(0, |a| a.days.len());
        let totals: Vec<u64> = (0..n).map(|i| accounts.iter().map(|a| a.days.get(i).map_or(0, |d| d.1.tokens.total())).sum()).collect();
        let max = totals.iter().copied().max().unwrap_or(0).max(1);
        let usd: f64 = accounts.iter().filter(|a| a.has_cost).map(|a| a.period().usd).sum();
        let sum: u64 = totals.iter().sum();
        let today = local(now_ms()).5;
        let bar_w = ((w - 32.0 - (n.max(1) - 1) as f32 * 6.0) / n.max(1) as f32).clamp(6.0, 40.0);
        let bars = (0..n).map(|i| {
            let day = accounts.first().map_or(0, |a| a.days[i].0);
            let mut segs: Vec<AnyElement> = Vec::new();
            let mut lines: Vec<String> = Vec::new();
            for a in accounts.iter().rev() {
                let c = a.days.get(i).map(|d| d.1).unwrap_or_default();
                let v = c.tokens.total();
                if v > 0 {
                    segs.push(div().w_full().h(px((v as f32 / max as f32 * CHART_H).max(1.0))).bg(shade(a.harness)).into_any_element());
                }
            }
            for a in &accounts {
                let c = a.days.get(i).map(|d| d.1).unwrap_or_default();
                if c.tokens.total() > 0 {
                    lines.push(format!("{}  {}", a.harness.cap(), amount(a, &c)));
                }
            }
            let ms = now_ms() - (today - day) * 86_400_000;
            let (_, mo, d, ..) = local(ms);
            let head = format!("{d:02} {}", crate::i18n::month(mo));
            let tip_text = if lines.is_empty() { format!("{head}  {}", t("no_usage")) } else { format!("{head}\n{}", lines.join("\n")) };
            let is_today = day == today;
            div()
                .id(SharedString::from(format!("bar-{i}")))
                .w(px(bar_w))
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .tooltip(tip(tip_text))
                .child(div().h(px(CHART_H)).w_full().flex().flex_col().justify_end().rounded_t(px(3.0)).overflow_hidden().hover(|s| s.bg(style::key())).children(segs))
                .child(label(format!("{d}"), if is_today { style::text() } else { style::faint() }))
        });
        let legend = accounts.iter().map(|a| div().flex().items_center().gap(px(6.0)).child(div().size(px(8.0)).rounded(px(2.0)).bg(shade(a.harness))).child(label(a.harness.cap(), style::muted())));
        module()
            .flex_1()
            .min_w_0()
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(label(t("usage_14"), style::muted()))
                    .child(label(format!("{} {}", usage::tokens(sum), t("tokens")), style::text()))
                    .when(usd > 0.0, |d| d.child(label(usage::money(usd, "USD"), style::text())))
                    .child(div().flex_1())
                    .children(legend),
            )
            .child(if sum == 0 && self.loaded {
                div().h(px(CHART_H + 20.0)).flex().items_center().justify_center().child(label(t("no_usage"), style::faint()))
            } else {
                div().flex().items_end().gap(px(6.0)).children(bars)
            })
    }

    fn recent(&self, cx: &mut Context<Self>) -> Div {
        let rows = self.snap.sessions.iter().take(7).enumerate().map(|(i, s)| {
            let key = s.key();
            div()
                .id(SharedString::from(format!("recent-{i}")))
                .h(px(30.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .hover(|s| s.bg(style::key()))
                .child(div().w(px(62.0)).flex_none().flex().child(keycap(s.harness, false)))
                .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(12.5)).text_color(style::text()).child(title_of(s)))
                .child(label(hhmm(s.updated_ms), style::faint()).flex_none())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _e, w, cx| {
                        this.open_session(key.clone(), w, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
        });
        module()
            .w(px(320.0))
            .flex_none()
            .p(px(INNER))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(div().h(px(28.0)).px(px(8.0)).flex().items_center().gap(px(8.0)).child(icon(Icon::Clock, 13.0, style::muted())).child(label(t("recent"), style::muted())))
            .children(rows)
            .when(self.snap.sessions.is_empty(), |d| d.child(div().p(px(8.0)).child(label(if self.loaded { t("no_sessions_any") } else { t("scanning") }, style::faint()))))
    }

    pub fn render_overview(&self, cx: &mut Context<Self>) -> Div {
        let w = self.main_w - PAD * 2.0;
        // A card needs about 230 px for its meters: four, two or one a row.
        let per_row = if w >= 4.0 * 230.0 + 3.0 * GAP {
            4
        } else if w >= 2.0 * 230.0 + GAP {
            2
        } else {
            1
        };
        let card_w = (w - (per_row - 1) as f32 * GAP) / per_row as f32;
        let cards: Vec<AnyElement> = ORDER.iter().filter_map(|h| self.account(*h)).map(|a| self.account_card(a, card_w, cx)).collect();
        let cards: Vec<AnyElement> = if cards.is_empty() {
            vec![div().h(px(CARD_H)).flex().items_center().child(label(t("scanning"), style::faint())).into_any_element()]
        } else {
            cards
        };
        let wide = w >= 900.0;
        let chart_w = if wide { w - 320.0 - GAP } else { w };
        div().absolute().top_0().left_0().right_0().bottom_0().child(
            div()
                .id("overview")
                .size_full()
                .overflow_y_scroll()
                .p(px(PAD))
                .flex()
                .flex_col()
                .gap(px(GAP))
                .child(div().flex().flex_wrap().gap(px(GAP)).children(cards))
                .child(if wide {
                    div().flex().gap(px(GAP)).child(self.chart(chart_w)).child(self.recent(cx))
                } else {
                    div().flex().flex_col().gap(px(GAP)).child(self.chart(chart_w)).child(self.recent(cx).w_full())
                }),
        )
    }
}

/// A plan name in a small outlined key.
fn keycap_text(p: String) -> Div {
    div().flex_none().h(px(18.0)).px(px(6.0)).flex().items_center().rounded(px(5.0)).border_1().border_color(style::edge_lit()).font_family(style::mono()).text_size(px(9.0)).text_color(style::text()).child(p.to_uppercase())
}
