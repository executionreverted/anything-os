//! The component dispatcher: containers, common props, element menus and the Button key.
//! Leaf components live in prose.rs, numbers.rs, lists.rs and the visual modules.
use crate::check::{self, Lint};
use crate::props::{self, children, ty};
use crate::{layout, GenuiHost, Lang, MenuExtra, Palette, RunState};
use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, SharedString};
use os_ui::style;
use serde_json::Value;

/// Where a spec is rendered.
pub struct Scope<'a> {
    /// The artifact id (relative Image paths resolve in its folder).
    pub artifact: &'a str,
    /// Inside a tile (text clamps, values shrink) rather than the focus view or a slide.
    pub compact: bool,
    pub pal: Palette,
    pub lang: Lang,
}

/// Renders one spec (a tile body or a slide). The red budget is applied first: only the first red
/// source keeps its red. Root `motion.update: "none"` turns off the changed-dot flash.
pub fn render_spec<H: GenuiHost>(host: &H, spec: &Value, path: &str, scope: &Scope, cx: &mut Context<H>) -> AnyElement {
    let (spec, reds) = check::red_budget(spec.clone());
    if reds > 1 {
        host.lint(Lint::Accents(reds));
    }
    let flash = spec.pointer("/motion/update").and_then(Value::as_str) != Some("none");
    Ren { host, sc: scope, flash }.el(&spec, path, cx)
}

/// One render pass over a spec.
pub(crate) struct Ren<'a, H> {
    pub host: &'a H,
    pub sc: &'a Scope<'a>,
    pub flash: bool,
}

impl<H: GenuiHost> Ren<'_, H> {
    pub(crate) fn pal(&self) -> &Palette {
        &self.sc.pal
    }

    pub(crate) fn upper(&self, s: &str) -> String {
        crate::upper(s, self.sc.lang)
    }

    /// A mono uppercase label in the muted ink.
    pub(crate) fn label(&self, text: &str) -> gpui::Div {
        div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(self.pal().muted).child(self.upper(text))
    }

    /// Any element may carry `props.menu`: its items join the tile's context menu when right-clicked.
    pub(crate) fn el(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let inner = sized(el, self.component(el, path, cx));
        let Some(menu) = props::get(el, "menu").filter(|m| m.as_array().is_some_and(|a| !a.is_empty())).cloned() else {
            return inner;
        };
        div()
            .id(SharedString::from(format!("menu-{path}")))
            .min_w_0()
            .on_mouse_down(MouseButton::Right, cx.listener(move |this: &mut H, _e, _w, _cx| this.on_menu(MenuExtra::Spec(menu.clone()))))
            .child(inner)
            .into_any_element()
    }

    fn component(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        match ty(el) {
            "Stack" => self.stack(el, path, cx),
            "Card" => self.card(el, path, cx),
            "Grid" => self.grid(el, path, cx),
            "Button" => self.button(el, path, cx),
            "Heading" => self.heading(el),
            "Text" | "Markdown" => self.text(el),
            "Quote" => self.quote(el),
            "Code" => self.code(el),
            "Callout" => self.callout(el),
            "Badge" => self.badge(el),
            "Divider" => div().h(px(1.0)).w_full().bg(self.pal().rule).into_any_element(),
            "Metric" => self.metric(el, path),
            "Display" => self.display(el, path),
            "Gauge" => self.gauge(el),
            "Progress" => self.progress(el),
            "List" => self.list(el, path, cx),
            "KeyValue" => self.key_value(el),
            "Table" => self.table(el),
            "Timeline" => self.timeline(el),
            "Steps" => self.steps(el),
            "Chart" => self.chart(el),
            "Image" => self.image(el),
            "Pattern" => self.pattern(el),
            "Glyph" => self.glyph(el),
            "Shape" => self.shape(el),
            "Sparkline" => self.sparkline(el),
            "Ring" => self.ring(el),
            "Heatmap" => self.heatmap(el),
            "Delta" => self.delta(el, path),
            "Countdown" => self.countdown(el, path),
            "Agenda" => self.agenda(el),
            "Calendar" => self.calendar(el),
            "Rating" => self.rating(el),
            "Avatar" => self.avatar(el),
            "NowPlaying" => self.now_playing(el, path, cx),
            "LinkCard" => self.link_card(el, path, cx),
            "Checklist" => self.checklist(el, path, cx),
            "Toggle" => self.toggle(el, path, cx),
            "Slider" => self.slider(el, path, cx),
            "Segmented" => self.segmented(el, path, cx),
            "Input" => self.input(el, path, cx),
            "Actions" => self.actions(el, path, cx),
            "Skeleton" => self.skeleton(el),
            "Icon" => self.icon(el),
            other => {
                self.host.lint(Lint::UnknownType(other.to_string()));
                div()
                    .font_family(style::mono())
                    .text_size(px(11.0))
                    .text_color(style::red()) // red: NEEDS-YOU
                    .child(format!("? {other}"))
                    .into_any_element()
            }
        }
    }

    /// Renders the children, each with its own body box (`body_of` maps the parent's box).
    fn kids(&self, el: &Value, path: &str, body_of: impl Fn(usize, (f32, f32)) -> (f32, f32), cx: &mut Context<H>) -> Vec<AnyElement> {
        let saved = self.host.body();
        let out = children(el)
            .iter()
            .enumerate()
            .map(|(i, c)| {
                self.host.set_body(body_of(i, saved));
                self.el(c, &format!("{path}.{i}"), cx)
            })
            .collect();
        self.host.set_body(saved);
        out
    }

    /// Children of a Stack share its space: content that scales (dot numerals) sizes to its share.
    fn stack(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let gap = props::gap(el);
        let n = children(el).len().max(1) as f32;
        let horizontal = props::s(el, "direction") == "horizontal";
        let kids = self.kids(
            el,
            path,
            |_, (w, h)| if horizontal { ((w - gap * (n - 1.0)) / n, h) } else { (w, (h - gap * (n - 1.0)) / n) },
            cx,
        );
        let d = div().flex().gap(px(gap));
        if horizontal {
            // Equal shares, as the body boxes above (and layout::estimate) assume.
            d.flex_row().items_start().children(kids.into_iter().map(|k| div().flex_1().min_w_0().flex().flex_col().child(k))).into_any_element()
        } else {
            d.flex_col().children(kids).into_any_element()
        }
    }

    /// The OS draws the tile frame; a nested Card is just a labeled group.
    fn card(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let mut d = div().flex().flex_col().gap_2();
        if !props::s(el, "title").is_empty() {
            d = d.child(self.label(&props::text(el, "title")));
        }
        d.children(self.kids(el, path, |_, b| b, cx)).into_any_element()
    }

    /// A 12-column-style grid: `columns` (1..12), children take `span` columns.
    fn grid(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let gap = props::gap(el);
        let cols = layout::grid_columns(el);
        let spans: Vec<usize> = children(el).iter().map(|c| layout::grid_span(c, cols)).collect();
        let rows = spans.iter().sum::<usize>().div_ceil(cols).max(1) as f32;
        let (bw, _) = self.host.body();
        let unit = (bw - gap * (cols as f32 - 1.0)) / cols as f32;
        let width = |span: usize| unit * span as f32 + gap * (span as f32 - 1.0);
        let kids = self.kids(el, path, |i, (_, h)| (width(spans[i]), (h - gap * (rows - 1.0)) / rows), cx);
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap(px(gap))
            .children(kids.into_iter().zip(spans.iter()).map(|(k, &span)| div().flex_none().w(px(width(span))).min_w_0().child(k)))
            .into_any_element()
    }

    /// Teenage Engineering style key. Pressing it either sends its `prompt` to the agent or runs its
    /// `run` argv directly (see action.rs); a run key stays down while it runs and shows the
    /// NEEDS-YOU red on its dot when it failed.
    fn button(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let prompt = props::text(el, "prompt");
        let run = props::get(el, "run").map(crate::action::parse);
        let key = format!("btn-{path}");
        let state = if run.is_some() { self.host.run_state(&key) } else { RunState::Idle };
        let accent = props::red_tone(el) && !props::demoted(el);
        let pal = *self.pal();
        let dot = match &state {
            RunState::Failed(_) => style::red(), // red: NEEDS-YOU
            RunState::Pending => pal.fg,
            RunState::Idle if accent => style::red(), // red: KEY-DATUM
            RunState::Idle => pal.muted,
        };
        if let Some(Err(why)) = &run {
            self.host.lint(Lint::Action(why.clone()));
        }
        let artifact = self.sc.artifact.to_string();
        div()
            .id(SharedString::from(key.clone()))
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(7.0))
            .rounded(px(10.0))
            .bg(if state == RunState::Pending { pal.faint } else { pal.key })
            .border_1()
            .border_color(pal.edge)
            .cursor_pointer()
            .hover(move |st| st.bg(pal.key_hover).border_color(pal.faint))
            .active(move |st| st.bg(pal.faint))
            .child(div().size(px(6.0)).rounded_full().bg(dot))
            .children(self.prop_icon(el, 14.0, pal.fg))
            .child(div().font_family(style::mono()).text_size(px(11.0)).text_color(pal.fg).child(self.upper(&props::text(el, "label"))))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this: &mut H, _e, _w, cx| {
                    // The key handles its own press: the tile under it does not open.
                    cx.stop_propagation();
                    match &run {
                        Some(Ok(run)) => this.on_run(artifact.clone(), key.clone(), run.clone(), cx),
                        Some(Err(_)) => {}
                        None if !prompt.is_empty() => this.on_prompt(artifact.clone(), prompt.clone(), None, cx),
                        None => {}
                    }
                }),
            )
            .into_any_element()
    }

    /// The box a visual component fills: the body height inside a tile, `height` or `full` elsewhere.
    /// `layout::estimate` counts a fitted visual with its smallest box, `VISUAL_MIN`.
    pub(crate) fn visual_h(&self, el: &Value, full: f32) -> f32 {
        match props::num(el, "height") {
            Some(h) => h as f32,
            None if self.sc.compact => self.host.body().1.max(layout::VISUAL_MIN),
            None => full,
        }
    }

    /// Key for the changed-dot memory: the element's stable `key` when it has one, else its path.
    pub(crate) fn memory_key(&self, el: &Value, path: &str) -> String {
        match props::s(el, "key") {
            "" => path.to_string(),
            k => format!("{}#{k}", self.sc.artifact),
        }
    }
}

/// Common props: `grow` (flex grow factor) and `min` (minimum width in px).
fn sized(el: &Value, inner: AnyElement) -> AnyElement {
    let grow = props::num(el, "grow");
    let min = props::num(el, "min");
    if grow.is_none() && min.is_none() {
        return inner;
    }
    let mut d = div().min_w_0();
    if let Some(g) = grow {
        d = d.flex_grow(g as f32);
    }
    if let Some(m) = min {
        d = d.min_w(px(m as f32));
    }
    d.child(inner).into_any_element()
}
