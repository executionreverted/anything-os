//! Text components: Heading, Text (Markdown), Quote, Code, Callout and Badge.
use crate::layout::{heading_size, quote_size, text_size, CODE_LINES};
use crate::motion::marquee_speed;
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{div, prelude::*, px, AnyElement, Context, FontWeight};
use os_ui::style;
use serde_json::Value;

impl<H: GenuiHost> Ren<'_, H> {
    /// Text ink: the key-datum ink for an undemoted accent tone (style::datum), muted, or the regular ink.
    fn ink(&self, el: &Value) -> gpui::Rgba {
        if props::red_tone(el) && !props::demoted(el) {
            self.pal().datum(props::s(el, "tone"))
        } else if props::s(el, "tone") == "muted" {
            self.pal().muted
        } else {
            self.pal().fg
        }
    }

    fn clamp(&self, d: gpui::Div, lines: usize) -> gpui::Div {
        if self.sc.compact {
            d.line_clamp(lines)
        } else {
            d
        }
    }

    pub(crate) fn heading(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let size = heading_size(el);
        let text = props::text(el, "text");
        let (ink, plate) = self.pulse(el, path, &text, self.pal().fg);
        if let Some(speed) = marquee_speed(el).filter(|_| self.sc.compact) {
            let key = format!("{}~marquee", self.memory_key(el, path));
            return self.plate(div().min_w_0(), plate).child(self.marquee(text, size, ink, key, speed, self.host.body().0, cx)).into_any_element();
        }
        let d = div().min_w_0().font_family(style::sans()).text_size(px(size)).text_color(ink).child(self.typed(el, path, text));
        self.clamp(self.plate(d, plate), 2).into_any_element()
    }

    pub(crate) fn text(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let size = text_size(el);
        let text = props::text(el, "text");
        let (ink, plate) = self.pulse(el, path, &text, self.ink(el));
        if let Some(speed) = marquee_speed(el).filter(|_| self.sc.compact) {
            let key = format!("{}~marquee", self.memory_key(el, path));
            return self.plate(div().min_w_0(), plate).child(self.marquee(text, size, ink, key, speed, self.host.body().0, cx)).into_any_element();
        }
        let d = div().min_w_0().font_family(style::sans()).text_size(px(size)).text_color(ink).child(self.typed(el, path, text));
        self.clamp(self.plate(d, plate), 3).into_any_element()
    }

    /// A pull quote: large text, attribution as a mono label.
    pub(crate) fn quote(&self, el: &Value, path: &str) -> AnyElement {
        let body = div()
            .min_w_0()
            .font_family(style::sans())
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(quote_size(self.sc.compact)))
            .text_color(self.pal().fg)
            .child(self.typed(el, path, props::text(el, "text")));
        let mut d = div().flex().flex_col().gap(px(8.0)).child(self.clamp(body, 4));
        if !props::s(el, "by").is_empty() {
            d = d.child(self.label(&props::text(el, "by")));
        }
        d.into_any_element()
    }

    /// Monospace block on a key-coloured plate; whitespace is kept.
    pub(crate) fn code(&self, el: &Value) -> AnyElement {
        let text = props::text(el, "text");
        let shown = if self.sc.compact { text.lines().take(CODE_LINES).collect::<Vec<_>>().join("\n") } else { text };
        div()
            .min_w_0()
            .overflow_hidden()
            .px(px(10.0))
            .py(px(10.0))
            .rounded(px(10.0))
            .bg(self.pal().key)
            .font_family(style::mono())
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(self.pal().fg)
            .child(shown)
            .into_any_element()
    }

    /// A note set apart by a 2 px bar: ink normally, red for an undemoted accent tone.
    pub(crate) fn callout(&self, el: &Value) -> AnyElement {
        let red = props::red_tone(el) && !props::demoted(el);
        let bar = if red { self.pal().datum(props::s(el, "tone")) } else { self.pal().fg };
        let mut body = div().flex().flex_col().gap(px(6.0)).flex_1().min_w_0();
        if !props::s(el, "title").is_empty() {
            body = body.child(self.label(&props::text(el, "title")));
        }
        let text = div().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(self.pal().fg).child(props::text(el, "text"));
        div()
            .flex()
            .gap(px(12.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(self.pal().key)
            .child(div().w(px(2.0)).flex_none().self_stretch().rounded_full().bg(bar))
            .child(body.child(self.clamp(text, 3)))
            .into_any_element()
    }

    pub(crate) fn badge(&self, el: &Value, path: &str) -> AnyElement {
        let red = props::red_tone(el) && !props::demoted(el);
        let pal = self.pal();
        let text = self.sentence(&props::text(el, "text"));
        let datum = self.pal().datum(props::s(el, "tone"));
        let (ink, plate) = self.pulse(el, path, &text, if red { datum } else { pal.muted });
        div()
            .self_start()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(if red { datum } else { pal.faint })
            .font_family(style::mono())
            .text_size(px(10.0))
            .text_color(ink)
            .when(plate > 0.0, |d| d.bg(crate::paint::alpha(pal.key_hover, plate)))
            .children(self.prop_icon(el, 12.0, ink))
            .child(text)
            .into_any_element()
    }
}
