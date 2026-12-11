//! The component dispatcher: containers, common props, element menus and the Button key.
//! Leaf components live in prose.rs, numbers.rs, lists.rs and the visual modules.
use crate::check::{self, Lint};
use crate::props::{self, children, ty};
use crate::{layout, GenuiHost, Lang, MenuExtra, Palette, RunState, Update};
use gpui::{div, prelude::*, px, relative, AnyElement, Context, MouseButton, SharedString};
use os_ui::style;
use serde_json::Value;
use std::cell::{Cell, RefCell};

/// How far a tile the agent is writing has come (live generation).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Stage {
    /// Written: the content as it is.
    #[default]
    Done,
    /// Being written: every element is a placeholder where its content will be (the content lays the
    /// placeholders out but is not drawn).
    Skeleton,
    /// Written and arriving, 0 → 1: the elements resolve in reading order, each crossfading from its
    /// placeholder; numbers roll in from blank, charts draw left to right.
    Resolve(f32),
}

/// The first element starts resolving at 0, the last one at this share of the tile's progress; each
/// takes the rest of it.
const RESOLVE_SPREAD: f32 = 0.4;

/// Element `i` of `n`'s own progress when the tile's resolve is at `p`.
pub(crate) fn resolve_at(p: f32, i: usize, n: usize) -> f32 {
    let start = if n > 1 { RESOLVE_SPREAD * i as f32 / (n - 1) as f32 } else { 0.0 };
    ((p - start) / (1.0 - RESOLVE_SPREAD)).clamp(0.0, 1.0)
}

/// Containers lay their children out; every other element is a leaf and resolves on its own.
fn container(el: &Value) -> bool {
    matches!(ty(el), "Stack" | "Card" | "Grid" | "Form")
}

/// The leaves of a spec, in reading order.
fn leaves(el: &Value) -> usize {
    if container(el) { children(el).iter().map(leaves).sum() } else { 1 }
}

/// What stands in for a leaf before it resolves.
#[derive(Clone, Copy, PartialEq)]
enum Placeholder {
    /// One block over the element's box (numbers, headings, visuals).
    Block,
    /// Bars of text lines (prose, lists, tables).
    Lines,
    /// A block that recedes to the right while the content draws behind it (charts).
    Sweep,
}

impl Placeholder {
    fn of(el: &Value) -> Self {
        match ty(el) {
            "Chart" | "Sparkline" | "Heatmap" | "Progress" => Placeholder::Sweep,
            "Text" | "Markdown" | "Quote" | "Code" | "Callout" | "List" | "KeyValue" | "Table" | "Timeline" | "Steps" | "Agenda"
            | "Checklist" => Placeholder::Lines,
            _ => Placeholder::Block,
        }
    }
}

/// Height and gap of a placeholder text bar.
const LINE_BAR: f32 = 8.0;
const LINE_GAP: f32 = 9.0;
/// Bars drawn for a Lines placeholder (the box clips the rest).
const LINE_BARS: usize = 12;

/// Where a spec is rendered.
pub struct Scope<'a> {
    /// The artifact id (relative Image paths resolve in its folder).
    pub artifact: &'a str,
    /// Inside a tile (text clamps, values shrink) rather than the focus view or a slide.
    pub compact: bool,
    pub pal: Palette,
    pub lang: Lang,
    pub stage: Stage,
    /// What changed values do (the tile's `motion.update`).
    pub update: Update,
}

/// Renders one spec (a tile body or a slide). The red budget is applied first: only the first red
/// source keeps its red.
pub fn render_spec<H: GenuiHost>(host: &H, spec: &Value, path: &str, scope: &Scope, cx: &mut Context<H>) -> AnyElement {
    let (spec, reds) = check::red_budget(spec.clone());
    if reds > 1 {
        host.lint(Lint::Accents(reds));
    }
    let leaves = if scope.stage == Stage::Done { 0 } else { leaves(&spec) };
    Ren { host, sc: scope, leaves, leaf: Cell::new(0), resolved: Cell::new(1.0), form: RefCell::new(None) }.el(&spec, path, cx)
}

/// One render pass over a spec.
pub(crate) struct Ren<'a, H> {
    pub host: &'a H,
    pub sc: &'a Scope<'a>,
    /// Live generation: the spec's leaves, the next leaf's index, and how far the leaf being
    /// rendered has resolved (1 outside live generation).
    leaves: usize,
    leaf: Cell<usize>,
    resolved: Cell<f32>,
    /// The Form whose fields are being rendered: they keep their values in its draft.
    pub(crate) form: RefCell<Option<crate::apps::FormCx>>,
}

impl<H: GenuiHost> Ren<'_, H> {
    pub(crate) fn pal(&self) -> &Palette {
        &self.sc.pal
    }

    pub(crate) fn sentence(&self, s: &str) -> String {
        crate::sentence(s, self.sc.lang)
    }

    /// A mono sentence-case label in the muted ink.
    pub(crate) fn label(&self, text: &str) -> gpui::Div {
        div().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(self.pal().muted).child(self.sentence(text))
    }

    /// Any element may carry `props.menu`: its items join the tile's context menu when right-clicked.
    pub(crate) fn el(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let staged = self.sc.stage != Stage::Done && !container(el);
        let q = if staged { self.next_leaf() } else { 1.0 };
        self.resolved.set(q);
        let inner = sized(el, self.component(el, path, cx));
        self.resolved.set(1.0);
        let inner = if q < 1.0 { self.unresolved(el, inner, q) } else { inner };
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
            "Heading" => self.heading(el, path, cx),
            "Text" | "Markdown" if props::flag(el, "markdown") => self.markdown_text(el, path, cx),
            "Text" | "Markdown" => self.text(el, path, cx),
            "Quote" => self.quote(el, path),
            "Code" => self.code(el),
            "Callout" => self.callout(el),
            "Badge" => self.badge(el, path),
            "Divider" => div().h(px(1.0)).w_full().bg(self.pal().rule).into_any_element(),
            "Metric" => self.metric(el, path),
            "Display" => self.display(el, path),
            "Gauge" => self.gauge(el),
            "Progress" => self.progress(el, path),
            "List" => self.list(el, path, cx),
            "KeyValue" => self.key_value(el, cx),
            "Table" => self.table(el),
            "Timeline" => self.timeline(el),
            "Steps" => self.steps(el),
            "Chart" => self.chart(el),
            "Image" => self.image(el, path, cx),
            "Pattern" => self.pattern(el),
            "Cells" => self.cells(el, path, cx),
            "Glyph" => self.glyph(el),
            "Shape" => self.shape(el),
            "Sparkline" => self.sparkline(el),
            "Ring" => self.ring(el, path),
            "Heatmap" => self.heatmap(el),
            "Delta" => self.delta(el, path),
            "Countdown" => self.countdown(el, path),
            "Agenda" => self.agenda(el),
            "Calendar" => self.calendar(el, cx),
            "Rating" => self.rating(el),
            "Avatar" => self.avatar(el),
            "NowPlaying" => self.now_playing(el, path, cx),
            "LinkCard" => self.link_card(el, path, cx),
            "Checklist" => self.checklist(el, path, cx),
            "Toggle" => self.toggle(el, path, cx),
            "Slider" => self.slider(el, path, cx),
            "Stepper" => self.stepper(el, path, cx),
            "Segmented" => self.segmented(el, path, cx),
            "Input" => self.input(el, path, cx),
            "Actions" => self.actions(el, path, cx),
            "Skeleton" => self.skeleton(el),
            "Icon" => self.icon(el),
            "Form" => self.form(el, path, cx),
            "Records" => self.records(el, path, cx),
            "Timer" => self.timer(el, path, cx),
            "Keypad" => self.keypad(el, path, cx),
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

    /// Live generation: how far the next leaf has resolved (0 in the skeleton).
    fn next_leaf(&self) -> f32 {
        let i = self.leaf.replace(self.leaf.get() + 1);
        match self.sc.stage {
            Stage::Done => 1.0,
            Stage::Skeleton => 0.0,
            Stage::Resolve(p) => resolve_at(p, i, self.leaves),
        }
    }

    /// How far the leaf being rendered has resolved (below 1 only during live generation).
    pub(crate) fn resolving(&self) -> Option<f32> {
        let q = self.resolved.get();
        (q < 1.0).then_some(q)
    }

    /// The skeleton: content is not drawn (images are not even loaded).
    pub(crate) fn in_skeleton(&self) -> bool {
        self.sc.stage == Stage::Skeleton
    }

    /// A leaf that has resolved `q` (0..1): its content over (or, for charts, behind) its placeholder.
    fn unresolved(&self, el: &Value, inner: AnyElement, q: f32) -> AnyElement {
        let pal = *self.pal();
        let fill = || div().absolute().top_0().left_0().size_full();
        let shape = Placeholder::of(el);
        let cover = match shape {
            Placeholder::Block => fill().rounded(px(4.0)).bg(pal.key).opacity(1.0 - q),
            Placeholder::Lines => fill().overflow_hidden().flex().flex_col().gap(px(LINE_GAP)).opacity(1.0 - q).children((0..LINE_BARS).map(|i| {
                div().flex_none().h(px(LINE_BAR)).w(relative(if i % 3 == 2 { 0.6 } else { 1.0 })).rounded(px(3.0)).bg(pal.key)
            })),
            // The pen: paper with the placeholder on it covers what is not drawn yet; its left edge
            // is a hairline of ink.
            Placeholder::Sweep => div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(relative(1.0 - q))
                .bg(pal.bg)
                .child(fill().rounded(px(4.0)).bg(pal.key))
                .when(q > 0.0, |d| d.child(div().absolute().top_0().bottom_0().left_0().w(px(1.0)).bg(pal.fg))),
        };
        let shown = if shape == Placeholder::Sweep { if q > 0.0 { 1.0 } else { 0.0 } } else { q };
        div().relative().min_w_0().child(div().opacity(shown).child(inner)).child(cover).into_any_element()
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

    /// Children in a column, sharing the body's height (a Form's fields).
    pub(crate) fn children_of(&self, el: &Value, path: &str, gap: f32, cx: &mut Context<H>) -> Vec<AnyElement> {
        let n = children(el).len().max(1) as f32;
        self.kids(el, path, |_, (w, h)| (w, (h - gap * (n - 1.0)) / n), cx)
    }

    /// Children of a Stack share its space: content that scales (dot numerals) sizes to its share.
    fn stack(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let gap = props::gap(el);
        let n = children(el).len().max(1) as f32;
        let horizontal = props::s(el, "direction") == "horizontal";
        // A column: keys, fixed content and growing content (dot numerals, visuals) get their heights
        // from layout::column_heights, so a hero number takes the room the rest leaves.
        let (bw, bh) = self.host.body();
        let heights = if horizontal {
            Vec::new()
        } else {
            layout::column_heights(children(el), bw, bh - gap * (n - 1.0), self.sc.compact, &layout::FixedMeasure::default())
        };
        let kids = self.kids(el, path, |i, (w, h)| if horizontal { ((w - gap * (n - 1.0)) / n, h) } else { (w, heights[i]) }, cx);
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
        // Whole px: a row whose spans add up to the columns must not wrap when layout rounds its cells up.
        let width = |span: usize| (unit * span as f32 + gap * (span as f32 - 1.0)).floor();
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

    /// Teenage Engineering style key. Pressing it sends its `prompt` to the agent, runs its `run` argv
    /// directly (see action.rs) or applies its operations (`do`, ops.rs); a run key stays down while it
    /// runs, and a key whose run or operations failed shows the NEEDS-YOU red on its dot.
    fn button(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let prompt = props::text(el, "prompt");
        let run = props::get(el, "run").map(crate::action::parse);
        // `edit`: the key opens the tile's edit sheet at that field (a tile asking for its target).
        let edit = props::get(el, "edit").and_then(Value::as_str).map(|f| crate::interact::Local::Edit(f.trim().to_string()));
        let todo = props::get(el, "do").map(crate::ops::parse);
        let key = format!("btn-{path}");
        let state = if run.is_some() || todo.is_some() { self.host.run_state(&key) } else { RunState::Idle };
        let accent = props::red_tone(el) && !props::demoted(el);
        let pal = *self.pal();
        let dot = match &state {
            RunState::Failed(_) => style::red(), // red: NEEDS-YOU
            RunState::Pending => pal.fg,
            RunState::Idle if accent => self.pal().datum(props::s(el, "tone")),
            RunState::Idle => pal.muted,
        };
        if let (Some(Err(why)), _) | (_, Some(Err(why))) = (&run, &todo) {
            self.host.lint(Lint::Action(why.clone()));
        }
        let artifact = self.sc.artifact.to_string();
        // Icon first: a key with an icon shows the icon alone, its label is the tooltip.
        let label = props::text(el, "label");
        let glyph = self.prop_icon(el, 14.0, pal.fg);
        let icon_only = glyph.is_some() && !label.is_empty();
        // `align` (start, center, end): the key keeps its own width at that place on its row (a lone key
        // under a visual, a tick before a name); without it the key fills its cell.
        let align = props::s(el, "align");
        let key_el = div()
            .id(SharedString::from(key.clone()))
            .flex()
            .items_center()
            .gap(px(8.0))
            .when(icon_only, |d| d.justify_center().tooltip(os_ui::icons::tip(label.clone())))
            .px(px(12.0))
            .py(px(7.0))
            .rounded(px(10.0))
            .bg(if state == RunState::Pending { pal.faint } else { pal.key })
            .border_1()
            .border_color(pal.edge)
            .cursor_pointer()
            .hover(move |st| st.bg(pal.key_hover).border_color(pal.faint))
            .active(move |st| st.bg(pal.faint))
            // An icon key at rest is the icon alone: its dot lights only while it runs, fails or is the accent.
            .when(!(icon_only && state == RunState::Idle && !accent), |d| d.child(div().size(px(6.0)).rounded_full().bg(dot)))
            .children(glyph)
            .when(!icon_only, |d| d.child(div().font_family(style::mono()).text_size(px(11.0)).text_color(pal.fg).child(self.sentence(&label))))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this: &mut H, _e, _w, cx| {
                    // The key handles its own press: the tile under it does not open.
                    cx.stop_propagation();
                    match (&run, &todo) {
                        (Some(Ok(run)), _) => this.on_run(artifact.clone(), key.clone(), run.clone(), cx),
                        (None, Some(Ok(ops))) => this.on_ops(artifact.clone(), key.clone(), ops.clone(), cx),
                        (None, None) if !prompt.is_empty() => this.on_prompt(artifact.clone(), prompt.clone(), None, cx),
                        (None, None) if edit.is_some() => this.on_local(artifact.clone(), edit.clone().unwrap_or(crate::interact::Local::Refresh), cx),
                        _ => {}
                    }
                }),
            )
            .into_any_element();
        match align {
            "center" => div().w_full().flex().justify_center().child(key_el).into_any_element(),
            "start" => div().w_full().flex().justify_start().child(key_el).into_any_element(),
            "end" => div().w_full().flex().justify_end().child(key_el).into_any_element(),
            _ => key_el,
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn leaves_resolve_in_reading_order() {
        for n in [1, 2, 7] {
            for i in 0..n {
                assert_eq!(resolve_at(0.0, i, n), 0.0);
                assert_eq!(resolve_at(1.0, i, n), 1.0);
            }
        }
        assert!(resolve_at(0.3, 0, 5) > resolve_at(0.3, 4, 5));
        assert_eq!(resolve_at(0.3, 4, 5), 0.0, "the last leaf waits for its turn");
        let spec = json!({ "type": "Stack", "children": [
            { "type": "Heading", "props": { "text": "a" } },
            { "type": "Grid", "children": [{ "type": "Metric" }, { "type": "Chart" }] },
            { "type": "Card", "children": [] }
        ]});
        assert_eq!(leaves(&spec), 3);
    }
}
