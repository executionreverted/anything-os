//! Composite cards: Avatar, NowPlaying, LinkCard and Skeleton.
//!   {"type":"Avatar","props":{"name":"Ada Lovelace","sub":"reviewer","src":"https://…"}}
//!   {"type":"NowPlaying","props":{"title":"{{title}}","artist":"{{artist}}","art":"{{art}}",
//!    "progress":"{{progress}}","time":"{{time}}","playing":"{{playing}}","player":"spotify"}}
//!   {"type":"LinkCard","props":{"url":"https://…","title":"…","text":"…","image":"https://…"}}
//!   {"type":"Skeleton","props":{"kind":"text|metric|chart|list","lines":3}}
use crate::action;
use crate::image::is_blank;
use crate::interact::Act;
use crate::layout::VISUAL_MIN;
use crate::motion::marquee_speed;
use crate::props;
use crate::render::Ren;
use crate::text::{word, Word};
use crate::{GenuiHost, ImageState, Look};
use gpui::{div, img, prelude::*, px, relative, AnyElement, Context, MouseButton, ObjectFit, SharedString, StyledImage};
use os_ui::icons::{icon, Icon};
use os_ui::style;
use serde_json::Value;

/// An Avatar's disc.
pub(crate) const AVATAR: f32 = 36.0;
/// A NowPlaying card inside a tile, and in the focus view.
pub(crate) const NOW_PLAYING: f32 = 72.0;
pub(crate) const NOW_PLAYING_FULL: f32 = 132.0;
/// The box height from which a NowPlaying without its cover takes the whole box.
const TALL_MIN: f32 = 140.0;
/// Space between a NowPlaying's cover art and its text.
const ART_GAP: f32 = 14.0;
/// A LinkCard's thumbnail.
pub(crate) const LINK_THUMB: f32 = 56.0;
/// LinkCard lines: title, host and the optional description, with 4 px between them.
pub(crate) const LINK_TITLE: f32 = 20.0;
pub(crate) const LINK_HOST: f32 = 14.0;
pub(crate) const LINK_TEXT: f32 = 18.0;

/// Skeleton bars: a text line and its gap, a list row and its gap.
pub(crate) const SKEL_LINE: f32 = 10.0;
pub(crate) const SKEL_ROW: f32 = 20.0;
pub(crate) const SKEL_GAP: f32 = 10.0;

/// "Ada Lovelace" -> "AL"; one word gives its first letter.
pub(crate) fn initials(name: &str) -> String {
    name.split_whitespace().filter_map(|w| w.chars().find(|c| c.is_alphanumeric())).take(2).collect()
}

/// The host part of a URL, without "www.".
pub(crate) fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

/// A Skeleton's lines (1..=8, default 3).
pub(crate) fn skeleton_lines(el: &Value) -> usize {
    props::num(el, "lines").map_or(3, |n| n as usize).clamp(1, 8)
}

/// `playing` from a media source: true, "true" or the localized status word "Playing".
fn is_playing(el: &Value) -> bool {
    match props::get(el, "playing") {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(s.to_lowercase().as_str(), "true" | "playing"),
        _ => false,
    }
}

impl<H: GenuiHost> Ren<'_, H> {
    /// A picture in a fixed box (`d` square or `w` × `h`), or an empty frame while it loads or fails.
    fn picture(&self, src: &str, look: Look, w: f32, h: f32, radius: f32) -> AnyElement {
        let look = look.inked(self.pal().fg, self.pal().bg);
        let frame = || div().flex_none().w(px(w)).h(px(h)).rounded(px(radius)).bg(self.pal().key);
        if is_blank(src) || self.in_skeleton() {
            return frame().into_any_element();
        }
        match self.host.image_path(self.sc.artifact, src, look) {
            ImageState::Ready(path) => img(path)
                .flex_none()
                .w(px(w))
                .h(px(h))
                .rounded(px(radius))
                .object_fit(ObjectFit::Cover)
                .grayscale(look == Look::Gray)
                .into_any_element(),
            ImageState::Pending => frame().into_any_element(),
            ImageState::Failed(why) => {
                self.host.lint(crate::Lint::ImageFailed(format!("{src}: {why}")));
                frame().into_any_element()
            }
        }
    }

    /// Initials (or a picture) in a disc, a name and an optional second line.
    pub(crate) fn avatar(&self, el: &Value) -> AnyElement {
        let pal = *self.pal();
        let name = props::text(el, "name");
        let src = props::s(el, "src");
        let disc = if src.is_empty() {
            div()
                .flex_none()
                .size(px(AVATAR))
                .rounded_full()
                .border_1()
                .border_color(pal.faint)
                .bg(pal.key)
                .flex()
                .items_center()
                .justify_center()
                .font_family(style::mono())
                .text_size(px(12.0))
                .text_color(pal.fg)
                .child(crate::upper(&initials(&name), self.sc.lang))
                .into_any_element()
        } else {
            self.picture(src, Look::of(el), AVATAR, AVATAR, AVATAR / 2.0)
        };
        let mut text = div().flex().flex_col().gap(px(2.0)).min_w_0().child(
            div().truncate().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(pal.fg).child(name),
        );
        let sub = props::text(el, "sub");
        if !sub.is_empty() {
            text = text.child(div().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(pal.muted).child(sub));
        }
        div().h(px(AVATAR)).flex().items_center().gap(px(12.0)).child(disc).child(text).into_any_element()
    }

    /// Cover art, title, artist, a hairline position and previous / play-pause / next keys that run
    /// playerctl directly (for `player` when given). `idle` (no player) shows the empty state with the
    /// title as its line; `cover: false` leaves the art out (a tile that shows it large); without a
    /// `time` (a live stream) the position line is left out and the title stays. Without its cover in a
    /// tall tile box (a square tile whose player gives no art) the card takes the box: the title large
    /// at the top, the position and the keys at the foot.
    pub(crate) fn now_playing(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let cover = props::get(el, "cover").map_or(true, crate::expr::truthy);
        let bh = self.host.body().1;
        let tall = self.sc.compact && !cover && bh >= TALL_MIN;
        let h = if tall {
            bh
        } else if self.sc.compact {
            NOW_PLAYING
        } else {
            NOW_PLAYING_FULL
        };
        if props::get(el, "idle").is_some_and(crate::expr::truthy) {
            let bh = self.host.body().1;
            return crate::notice::notice(&pal, crate::Notice::Empty, &props::text(el, "title"), bh < 100.0).h(px(bh.clamp(h, 160.0))).into_any_element();
        }
        // Cover art is printed like every other picture (`tone: "color"` keeps its colours); with
        // none, a note glyph in the empty frame.
        let src = props::s(el, "art");
        let art = if is_blank(src) {
            div().flex_none().size(px(h)).rounded(px(10.0)).bg(pal.key).flex().items_center().justify_center().child(icon(Icon::Music, h * 0.3, pal.faint)).into_any_element()
        } else {
            self.picture(src, Look::of(el), h, h, 10.0)
        };
        let player = props::s(el, "player");
        let lang = self.sc.lang;
        // Icon first: each key is the icon alone, its word the tooltip.
        let mut key = |cmd: &str, label: Word, icon: &str| {
            let mut argv = vec!["playerctl".to_string()];
            if !player.is_empty() {
                argv.extend(["-p".to_string(), player.to_string()]);
            }
            argv.push(cmd.to_string());
            let act = action::check(&argv).map_or(Act::Refused, Act::Run);
            self.chip(format!("np-{path}-{cmd}"), word(label, lang), icon, act, cx).into_any_element()
        };
        let toggle = if is_playing(el) { (Word::Pause, "pause") } else { (Word::Play, "play") };
        let keys = div()
            .flex()
            .gap(px(6.0))
            .child(key("previous", Word::Previous, "skip-back"))
            .child(key("play-pause", toggle.0, toggle.1))
            .child(key("next", Word::Next, "skip-forward"));
        let progress = props::num(el, "progress").unwrap_or(0.0).clamp(0.0, 100.0) as f32 / 100.0;
        let bar = div().relative().h(px(2.0)).w_full().rounded_full().bg(pal.off).child(
            div().absolute().left_0().top_0().h_full().w(relative(progress)).rounded_full().bg(pal.fg),
        );
        let line = |text: String, size: f32, ink| {
            div().truncate().font_family(style::sans()).text_size(px(size)).line_height(px(size + 3.0)).text_color(ink).child(text)
        };
        // `marquee` scrolls a title too long for its line (inside a tile).
        let (title_size, artist_size) = if tall { (style::size::TITLE, style::size::BODY) } else { (15.0, 12.0) };
        let title = match marquee_speed(el).filter(|_| self.sc.compact) {
            Some(speed) => {
                let room = self.host.body().0 - if cover { h + ART_GAP } else { 0.0 };
                let key = format!("{}~marquee", self.memory_key(el, path));
                div().line_height(px(title_size + 3.0)).child(self.marquee(props::text(el, "title"), title_size, pal.fg, key, speed, room, cx))
            }
            None => line(props::text(el, "title"), title_size, pal.fg),
        };
        let time = props::text(el, "time");
        let timed = !time.is_empty();
        let info = div()
            .flex_1()
            .min_w_0()
            .h(px(h))
            .flex()
            .flex_col()
            .justify_between()
            .child(div().flex().flex_col().gap(px(if tall { 6.0 } else { 0.0 })).min_w_0().child(title).child(line(props::text(el, "artist"), artist_size, pal.muted)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .when(timed, |d| d.child(bar))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(div().flex_none().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.faint).child(time))
                            .child(keys),
                    ),
            );
        div().flex().gap(px(ART_GAP)).when(cover, |d| d.child(art)).child(info).into_any_element()
    }

    /// A link preview: thumbnail, title, host and a line of text. A press opens the link the way the
    /// OS opens agent links.
    pub(crate) fn link_card(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let pal = *self.pal();
        let url = props::text(el, "url");
        let host = match props::text(el, "host") {
            h if h.is_empty() => host_of(&url),
            h => h,
        };
        let title = match props::text(el, "title") {
            t if t.is_empty() => host.clone(),
            t => t,
        };
        let mut text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(div().h(px(LINK_TITLE)).truncate().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(pal.fg).child(title))
            .child(
                div()
                    .h(px(LINK_HOST))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(icon(Icon::Link, 11.0, pal.muted))
                    .child(div().min_w_0().truncate().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.muted).child(self.sentence(&host))),
            );
        let desc = props::text(el, "text");
        if !desc.is_empty() {
            text = text.child(div().h(px(LINK_TEXT)).truncate().font_family(style::sans()).text_size(px(13.0)).text_color(pal.muted).child(desc));
        }
        let image = props::s(el, "image");
        let mut card = div()
            .id(SharedString::from(format!("link-{path}")))
            .flex()
            .items_center()
            .gap(px(12.0))
            .rounded(px(10.0))
            .cursor_pointer()
            .hover(move |s| s.bg(pal.key));
        if !image.is_empty() {
            card = card.child(self.picture(image, Look::of(el), LINK_THUMB, LINK_THUMB, 8.0));
        }
        let artifact = self.sc.artifact.to_string();
        let opens = url.starts_with("https://") || url.starts_with("http://");
        card.child(text)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this: &mut H, _e, _w, cx| {
                    cx.stop_propagation();
                    if opens {
                        this.on_url(artifact.clone(), url.clone(), cx);
                    }
                }),
            )
            .into_any_element()
    }

    /// Quiet placeholder shapes for content still being written: text lines, a number, a chart or
    /// list rows. Static: no shimmer, no frames.
    pub(crate) fn skeleton(&self, el: &Value) -> AnyElement {
        let ink = self.pal().key;
        let bar = |w: gpui::DefiniteLength, h: f32| div().w(w).h(px(h)).rounded(px(4.0)).bg(ink);
        let n = skeleton_lines(el);
        let col = div().flex().flex_col();
        match props::s(el, "kind") {
            "metric" => col
                .gap(px(SKEL_GAP))
                .child(bar(px(60.0).into(), 8.0))
                .child(bar(relative(0.5), if self.sc.compact { 31.0 } else { 92.0 }))
                .into_any_element(),
            "chart" => bar(relative(1.0), self.visual_h(el, 200.0).max(VISUAL_MIN)).into_any_element(),
            "list" => col
                .gap(px(SKEL_GAP))
                .children((0..n).map(|i| {
                    div()
                        .h(px(SKEL_ROW))
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .child(div().size(px(8.0)).rounded_full().bg(ink))
                        .child(bar(relative(0.9 - 0.12 * (i % 3) as f32), SKEL_LINE))
                }))
                .into_any_element(),
            _ => col
                .gap(px(SKEL_GAP))
                .children((0..n).map(|i| bar(relative(if i + 1 == n && n > 1 { 0.6 } else { 1.0 - 0.06 * (i % 2) as f32 }), SKEL_LINE)))
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_and_hosts() {
        assert_eq!(initials("Ada Lovelace"), "AL");
        assert_eq!(initials("cher"), "c");
        assert_eq!(initials("  "), "");
        assert_eq!(host_of("https://www.example.com/a?b"), "example.com");
        assert_eq!(host_of("https://user@news.ycombinator.com#x"), "news.ycombinator.com");
        assert_eq!(host_of("example.org/x"), "example.org");
    }
}
