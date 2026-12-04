//! The media module: in the strip only while an MPRIS player has a track playing or paused. One
//! `playerctl --follow` stream feeds it (event-driven: with no player there is no output and nothing
//! is drawn). The strip shows a dot equalizer, which steps at a low rate while playing (still on Lean
//! and with reduce motion), and the title, which runs as a marquee while hovered. The dropdown: the
//! cover art dithered into the dot grid (4×4 Bayer, mono), title and artist, the progress as a dot
//! line that eases on a seek or a new track, previous / play-pause / next, and the volume (the
//! player's own when it reports one, else the system's).
//!
//! Art comes from `mpris:artUrl`: a local file (file://) or http(s), downloaded once into
//! `~/.cache/os/art` (the newest 64 are kept). It is decoded and dithered on its own thread.
use super::panels::{Rows, HEAD, KEYS, LABEL_H, ROW, SEP};
use super::ui::{dim, glyph, label, line, rule, value, Rows as Glyph};
use super::{sound, Hub};
use crate::i18n::{lang, Lang, Upper};
use crate::style;
use crate::topbar::{short, Bar, Module};
use gpui::{canvas, div, fill, point, prelude::*, px, size, AnyElement, Bounds, Context, MouseButton};
use os_ui::motion::{Animated, Clock, Preset, Spring};
use std::cell::Cell;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const PANEL_W: f32 = 340.0;
/// Fields joined by the ASCII unit separator, which never appears in titles.
const FORMAT: &str = "{{status}}\u{1f}{{xesam:title}}\u{1f}{{xesam:artist}}\u{1f}{{xesam:album}}\u{1f}{{mpris:artUrl}}\u{1f}{{position}}\u{1f}{{mpris:length}}\u{1f}{{playerName}}\u{1f}{{volume}}";
const ARGS: &[&str] = &["--follow", "metadata", "--format", FORMAT];
/// Title characters in the strip.
const TITLE_CHARS: usize = 22;
/// The equalizer's step and the marquee's (one character) while hovered.
const EQ_MS: u64 = 125;
const MARQUEE_MS: u64 = 240;
/// A space that text layout keeps at a line's ends.
const NBSP: char = '\u{a0}';
/// The art's dot grid (ART × ART) and its pitch.
pub const ART: usize = 32;
const ART_DOT: f32 = 2.0;
const ART_STEP: f32 = 3.0;
const ART_PX: f32 = ART_DOT + (ART as f32 - 1.0) * ART_STEP;
const ART_MAX_BYTES: u64 = 8 * 1024 * 1024;
const ART_KEEP: usize = 64;
const VOLUME_DOTS: usize = 20;

fn s(key: &str) -> &'static str {
    let (en, tr) = match key {
        "playing" => ("NOW PLAYING", "ŞİMDİ ÇALIYOR"),
        "paused" => ("PAUSED", "DURAKLATILDI"),
        "volume" => ("VOLUME", "SES"),
        _ => ("?", "?"),
    };
    if lang() == Lang::Tr {
        tr
    } else {
        en
    }
}

// ----- the source ---------------------------------------------------------------------------------

/// A cover dithered to ART × ART dots; row r's bit (31 - c) is column c.
#[derive(Debug, PartialEq)]
pub struct Art {
    pub rows: [u32; ART],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: String,
    /// Seconds into the track when the line came, and when it came.
    pub position: f32,
    pub at: Instant,
    pub length: f32,
    pub player: String,
    /// 0..1, when the player reports a volume.
    pub volume: Option<f32>,
    pub art: Option<Arc<Art>>,
}

impl Media {
    /// Seconds into the track now (it runs on while playing).
    pub fn position_now(&self) -> f32 {
        let p = if self.playing { self.position + self.at.elapsed().as_secs_f32() } else { self.position };
        if self.length > 0.0 {
            p.min(self.length)
        } else {
            p
        }
    }

    pub fn progress(&self) -> f32 {
        if self.length > 0.0 {
            (self.position_now() / self.length).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// One line of FORMAT. None when nothing is playing or paused with a title (stopped, no player).
pub fn parse(line: &str, at: Instant) -> Option<Media> {
    let f: Vec<&str> = line.split('\u{1f}').map(str::trim).collect();
    let get = |i: usize| f.get(i).copied().unwrap_or("");
    let playing = match get(0).to_ascii_lowercase().as_str() {
        "playing" => true,
        "paused" => false,
        _ => return None,
    };
    let title = get(1);
    if title.is_empty() {
        return None;
    }
    let secs = |i: usize| get(i).parse::<f64>().map_or(0.0, |v| (v / 1_000_000.0).max(0.0) as f32);
    Some(Media {
        playing,
        title: title.to_string(),
        artist: get(2).to_string(),
        album: get(3).to_string(),
        art_url: get(4).to_string(),
        position: secs(5),
        at,
        length: secs(6),
        player: get(7).to_string(),
        volume: get(8).parse::<f32>().ok().map(|v| v.clamp(0.0, 1.0)),
        art: None,
    })
}

/// Follows the player (restarted by `follow` if playerctl exits).
pub fn start(hub: Hub) {
    let mut last_url = String::new();
    super::follow("playerctl", ARGS, move |line| {
        let next = parse(line, Instant::now());
        let url = next.as_ref().map_or(String::new(), |m| m.art_url.clone());
        hub.update(|s| {
            // The art stays while the URL does.
            let art = s.media.as_ref().filter(|m| m.art_url == url).and_then(|m| m.art.clone());
            s.media = next.map(|m| Media { art, ..m });
            true
        });
        if url != last_url {
            last_url = url.clone();
            if !url.is_empty() {
                fetch_art(hub.clone(), url);
            }
        }
        true
    });
}

fn fetch_art(hub: Hub, url: String) {
    std::thread::spawn(move || {
        let Ok(art) = art_bytes(&url).and_then(|b| dither(&b)) else { return };
        let art = Arc::new(art);
        hub.update(|s| match s.media.as_mut() {
            Some(m) if m.art_url == url => {
                m.art = Some(art);
                true
            }
            _ => false,
        });
    });
}

/// Decodes `%XX` escapes of a file:// URL path.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (b[i], b.get(i + 1).and_then(|c| hex(*c)), b.get(i + 2).and_then(|c| hex(*c))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn art_dir() -> PathBuf {
    crate::home_dir().join(".cache/os/art")
}

/// The cache file of a remote cover.
fn art_cache(dir: &Path, url: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    dir.join(format!("{:016x}", h.finish()))
}

fn art_bytes(url: &str) -> Result<Vec<u8>, String> {
    if url.starts_with("https://") || url.starts_with("http://") {
        let dir = art_dir();
        let path = art_cache(&dir, url);
        if let Ok(b) = std::fs::read(&path) {
            return Ok(b);
        }
        let resp = ureq::get(url).timeout(Duration::from_secs(10)).call().map_err(|e| e.to_string())?;
        let mut b = Vec::new();
        resp.into_reader().take(ART_MAX_BYTES + 1).read_to_end(&mut b).map_err(|e| e.to_string())?;
        if b.len() as u64 > ART_MAX_BYTES {
            return Err("too large".into());
        }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("part");
        std::fs::write(&tmp, &b).and_then(|()| std::fs::rename(&tmp, &path)).map_err(|e| e.to_string())?;
        prune(&dir);
        return Ok(b);
    }
    let rest = url.strip_prefix("file://").ok_or("not a file or http URL")?;
    let path = PathBuf::from(percent_decode(rest.strip_prefix("localhost").unwrap_or(rest)));
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > ART_MAX_BYTES {
        return Err("not a cover file".into());
    }
    std::fs::read(&path).map_err(|e| e.to_string())
}

/// Keeps the newest ART_KEEP covers.
fn prune(dir: &Path) {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in files.into_iter().skip(ART_KEEP) {
        let _ = std::fs::remove_file(p);
    }
}

/// The centre square of the cover, contrast-stretched, as ART × ART dots (ordered dither).
fn dither(bytes: &[u8]) -> Result<Art, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let side = img.width().min(img.height()).max(1);
    let square = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side);
    let small = square.resize_exact(ART as u32, ART as u32, image::imageops::FilterType::Triangle).to_luma8();
    let (lo, hi) = small.pixels().fold((255u8, 0u8), |(lo, hi), p| (lo.min(p.0[0]), hi.max(p.0[0])));
    let span = (hi.saturating_sub(lo)).max(1) as f32;
    let stretched = image::GrayImage::from_fn(ART as u32, ART as u32, |x, y| image::Luma([((small.get_pixel(x, y).0[0] - lo) as f32 / span * 255.0) as u8]));
    let dots = os_genui::image::dither(&stretched);
    let mut rows = [0u32; ART];
    for (y, row) in rows.iter_mut().enumerate() {
        for x in 0..ART {
            if dots.get_pixel(x as u32, y as u32).0[0] > 128 {
                *row |= 1 << (31 - x);
            }
        }
    }
    Ok(Art { rows })
}

/// Runs a playerctl command for the player, without waiting.
fn ctl(player: &str, args: &[&str]) {
    let mut cmd = Command::new("playerctl");
    if !player.is_empty() {
        cmd.arg(format!("--player={player}"));
    }
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    std::thread::spawn(move || {
        let _ = cmd.status();
    });
}

// ----- glyphs -------------------------------------------------------------------------------------

const PLAY: Glyph = [0b0100000, 0b0110000, 0b0111000, 0b0111100, 0b0111000, 0b0110000, 0b0100000];
const PAUSE: Glyph = [0b0110110; 7];
const NEXT: Glyph = [0b0100010, 0b0110010, 0b0111010, 0b0111110, 0b0111010, 0b0110010, 0b0100010];
const PREV: Glyph = [0b0100010, 0b0100110, 0b0101110, 0b0111110, 0b0101110, 0b0100110, 0b0100010];

/// Four level bars (columns 0, 2, 4, 6): lit up to their level, the rest of the column dim. Paused:
/// flat; playing: a level per bar that steps with `frame`.
fn equalizer(playing: bool, frame: u64) -> (Glyph, Glyph) {
    const STILL: [usize; 4] = [3, 6, 4, 5];
    let mut lit = [0u8; 7];
    let mut shape = [0u8; 7];
    for i in 0..4 {
        let level = match (playing, frame) {
            (false, _) => 1,
            (true, 0) => STILL[i],
            // A cheap, fixed pseudo-random walk: each bar has its own period.
            (true, f) => 1 + ((f.wrapping_mul(2654435761).wrapping_add(i as u64 * 40503) >> 7) % 7) as usize,
        };
        let bit = 1u8 << (6 - 2 * i);
        for (row, (l, s)) in lit.iter_mut().zip(shape.iter_mut()).enumerate() {
            *s |= bit;
            if row >= 7 - level {
                *l |= bit;
            }
        }
    }
    (lit, shape)
}

/// `n` characters of the title running past, one character per step, with a gap before it repeats.
/// Spaces are no-break spaces: text layout trims plain ones at the ends, which made the module narrower
/// as the gap came round, until the pointer fell off it and the marquee stopped.
fn marquee(title: &str, n: usize, offset: usize) -> String {
    let chars: Vec<char> = title.chars().chain("   ".chars()).map(|c| if c == ' ' { NBSP } else { c }).collect();
    (0..n).map(|i| chars[(offset + i) % chars.len()]).collect()
}

fn clock(secs: f32) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

// ----- the bar ------------------------------------------------------------------------------------

/// The module's own state in the bar.
pub(crate) struct MediaView {
    /// The pointer is over the module since then (the marquee runs).
    hover: Option<Instant>,
    epoch: Instant,
    /// The next wake-up already scheduled.
    wake_at: Cell<Option<Instant>>,
    progress: Spring,
    clock: Clock,
    /// The track the progress belongs to.
    track: String,
    /// The progress still eases (the bar asks for frames while it does).
    pub(crate) moving: bool,
}

impl MediaView {
    pub(crate) fn new() -> Self {
        Self { hover: None, epoch: Instant::now(), wake_at: Cell::new(None), progress: Spring::ratio(Preset::Data, 0.0), clock: Clock::new(), track: String::new(), moving: false }
    }
}

impl Bar {
    /// Redraws the bar in `ms` (one pending wake-up at a time, the earliest wins).
    fn media_wake(&self, ms: u64, cx: &mut Context<Self>) {
        let at = Instant::now() + Duration::from_millis(ms);
        if self.media.wake_at.get().is_some_and(|w| w <= at) {
            return;
        }
        self.media.wake_at.set(Some(at));
        cx.spawn(async move |bar, cx| {
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            let _ = bar.update(cx, |bar, cx| {
                if bar.media.wake_at.get().is_some_and(|w| w <= Instant::now()) {
                    bar.media.wake_at.set(None);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The equalizer and the title in the strip.
    pub(crate) fn media_module(&self, m: &Media, cx: &mut Context<Self>) -> AnyElement {
        let mode = os_ui::motion::mode();
        let animate = m.playing && !mode.lean && !mode.reduce;
        let frame = if animate { 1 + self.media.epoch.elapsed().as_millis() as u64 / EQ_MS } else { 0 };
        let (lit, shape) = equalizer(m.playing, frame);
        let runs = !mode.reduce && m.title.chars().count() > TITLE_CHARS;
        let text = match self.media.hover.filter(|_| runs) {
            Some(since) => marquee(&m.title, TITLE_CHARS, since.elapsed().as_millis() as usize / MARQUEE_MS as usize),
            None => short(&m.title, TITLE_CHARS),
        };
        if animate {
            self.media_wake(EQ_MS, cx);
        }
        if runs && self.media.hover.is_some() {
            self.media_wake(MARQUEE_MS, cx);
        }
        let module = self.module(Module::Media, glyph(lit, shape, style::text(), dim()).into_any_element(), Some((text, style::muted())), cx);
        div()
            .id("bar-media")
            .on_hover(cx.listener(|bar, hovered: &bool, _, cx| {
                bar.media.hover = hovered.then(Instant::now);
                cx.notify();
            }))
            .child(module)
            .into_any_element()
    }

    pub(super) fn media_panel(&mut self, m: &Media, snd: Option<&sound::Sound>, cx: &mut Context<Self>) -> Rows {
        let mut r = Rows::new();
        let state = if m.playing { s("playing") } else { s("paused") };
        r.add(HEAD, line(label(state, style::muted()), label(short(&m.player.upper(), 20), style::faint())));

        let info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(div().truncate().font_family(style::sans()).text_size(px(14.0)).text_color(style::text()).child(m.title.clone()))
            .when(!m.artist.is_empty(), |d| d.child(div().truncate().font_family(style::sans()).text_size(px(12.0)).text_color(style::muted()).child(m.artist.clone())))
            .when(!m.album.is_empty(), |d| d.child(div().truncate().font_family(style::sans()).text_size(px(11.0)).text_color(style::faint()).child(m.album.clone())));
        r.add(ART_PX + 12.0, div().size_full().px(px(10.0)).flex().items_center().gap(px(14.0)).child(art(m.art.clone())).child(info));

        // The progress eases to where the track is: from the start on a new track, across on a seek.
        let mode = os_ui::motion::mode();
        let target = m.progress();
        let track = format!("{}\u{1f}{}", m.player, m.title);
        if track != self.media.track {
            self.media.track = track;
            self.media.progress.snap(0.0);
        }
        self.media.progress.to(target);
        let dt = self.media.clock.tick();
        self.media.moving = self.media.progress.step(dt, mode.reduce || mode.lean);
        if !self.media.moving {
            self.media.clock.rest();
        }
        r.add(20.0, div().size_full().px(px(10.0)).child(progress(self.media.progress.get()).size_full()));
        let total = if m.length > 0.0 { clock(m.length) } else { String::new() };
        r.add(LABEL_H - 6.0, line(label(clock(m.position_now()), style::muted()), label(total, style::faint())));
        if m.playing && m.length > 0.0 {
            // One redraw when the second turns.
            let into = (m.position_now().fract() * 1000.0) as u64;
            self.media_wake(1000 - into.min(990), cx);
        }

        let player = m.player.clone();
        let pad = |id: &'static str, g: Glyph, primary: bool, args: &'static [&'static str]| {
            let player = player.clone();
            div()
                .id(id)
                .w(px(52.0))
                .h(px(32.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(style::RADIUS_KEY_SMALL + 3.0))
                .bg(if primary { style::text() } else { style::key() })
                .border_1()
                .border_color(style::edge())
                .cursor_pointer()
                .when(!primary, |d| d.hover(|s| s.bg(style::key_hover())))
                .child(glyph(g, g, if primary { style::bg() } else { style::text() }, dim()))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    ctl(&player, args);
                })
        };
        r.add(
            KEYS,
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .child(pad("media-prev", PREV, false, &["previous"]))
                .child(pad("media-toggle", if m.playing { PAUSE } else { PLAY }, true, &["play-pause"]))
                .child(pad("media-next", NEXT, false, &["next"])),
        );

        // The player's volume, else the system's.
        let level = m.volume.or_else(|| snd.map(|s| s.volume.min(100) as f32 / 100.0));
        if let Some(level) = level {
            r.add(SEP, rule());
            let lit = (level * VOLUME_DOTS as f32).round() as usize;
            let own = m.volume.is_some();
            let dots = (0..VOLUME_DOTS).map(|i| {
                let player = m.player.clone();
                let ink = if i + 1 == lit { style::text() } else if i < lit { style::segment_past() } else { style::segment_future() };
                div()
                    .id(("media-vol", i))
                    .w(px(9.0))
                    .h(px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(div().size(px(5.0)).rounded_full().bg(ink))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |bar, _, _, cx| {
                            cx.stop_propagation();
                            let v = (i + 1) as f32 / VOLUME_DOTS as f32;
                            if own {
                                ctl(&player, &["volume", &format!("{v:.2}")]);
                            } else {
                                sound::set_volume(&bar.hub, (v * 100.0).round() as u32);
                            }
                            cx.notify();
                        }),
                    )
            });
            let right = div().flex().items_center().child(div().flex().children(dots)).child(div().w(px(40.0)).flex().justify_end().child(value(format!("{}%", (level * 100.0).round()), style::text())));
            r.add(ROW, line(label(s("volume"), style::muted()), right));
        }
        r
    }
}

/// The cover as dots (all unlit while it loads or when there is none).
fn art(art: Option<Arc<Art>>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b: Bounds<gpui::Pixels>, _, window, _| {
            let s = window.scale_factor();
            let snap = |v: gpui::Pixels| px((f32::from(v) * s).round() / s);
            let (x0, y0) = (snap(b.origin.x), snap(b.origin.y));
            for y in 0..ART {
                let row = art.as_ref().map_or(0, |a| a.rows[y]);
                for x in 0..ART {
                    let color = if row & (1 << (31 - x)) != 0 { style::text() } else { style::dot_off_glass() };
                    let o = point(x0 + px(x as f32 * ART_STEP), y0 + px(y as f32 * ART_STEP));
                    window.paint_quad(fill(Bounds::new(o, size(px(ART_DOT), px(ART_DOT))), color).corner_radii(px(ART_DOT / 2.0)));
                }
            }
        },
    )
    .flex_none()
    .size(px(ART_PX))
}

/// The progress as a line of dots: played ones half ink, the playhead full ink, the rest unlit.
fn progress(frac: f32) -> gpui::Canvas<()> {
    canvas(
        |_, _, _| {},
        move |b: Bounds<gpui::Pixels>, _, window, _| {
            const DOT: f32 = 3.0;
            const STEP: f32 = 6.0;
            let n = ((f32::from(b.size.width) - DOT) / STEP).floor().max(1.0) as usize + 1;
            let head = (frac.clamp(0.0, 1.0) * (n - 1) as f32).round() as usize;
            let y = f32::from(b.origin.y) + (f32::from(b.size.height) - DOT) / 2.0;
            for i in 0..n {
                let color = if i == head {
                    style::text()
                } else if i < head {
                    style::segment_past()
                } else {
                    style::segment_future()
                };
                let x = f32::from(b.origin.x) + i as f32 * STEP;
                window.paint_quad(fill(Bounds::new(point(px(x), px(y)), size(px(DOT), px(DOT))), color).corner_radii(px(DOT / 2.0)));
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_from_playerctl() {
        let at = Instant::now();
        let line = ["Playing", "Blue Monday", "New Order", "Power", "file:///tmp/a%20b.jpg", "84000000", "200000000", "spotify", "0.650000"].join("\u{1f}");
        let m = parse(&line, at).unwrap();
        assert!(m.playing);
        assert_eq!((m.title.as_str(), m.artist.as_str(), m.player.as_str()), ("Blue Monday", "New Order", "spotify"));
        assert_eq!((m.position, m.length, m.volume), (84.0, 200.0, Some(0.65)));
        assert!(parse(&["Stopped", "x"].join("\u{1f}"), at).is_none(), "stopped hides the module");
        assert!(parse(&["Paused", ""].join("\u{1f}"), at).is_none(), "no title, nothing to show");
        assert!(parse("", at).is_none(), "the player went away");
        let paused = parse(&["Paused", "t", "", "", "", "30000000", "60000000", "mpv", ""].join("\u{1f}"), at).unwrap();
        assert_eq!((paused.progress(), paused.volume), (0.5, None));
        assert_eq!(percent_decode("/tmp/a%20b.jpg"), "/tmp/a b.jpg");
    }

    #[test]
    fn glyph_helpers() {
        let (lit, shape) = equalizer(false, 0);
        assert_eq!(shape, [0b1010101; 7]);
        assert_eq!(lit[6], 0b1010101);
        assert_eq!(lit[5], 0, "paused is flat");
        for f in 1..50 {
            let (lit, shape) = equalizer(true, f);
            assert!(lit.iter().zip(shape).all(|(l, s)| l & !s == 0));
            assert_eq!(lit[6], 0b1010101, "every bar has at least one dot");
        }
        assert_eq!(marquee("abcdef", 4, 0), "abcd");
        assert_eq!(marquee("abcdef", 4, 4), "ef\u{a0}\u{a0}");
        assert_eq!(marquee("abcdef", 4, 9), "abcd", "it wraps after the gap");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(clock(84.4), "1:24");
    }

    #[test]
    fn covers_dither_to_dots() {
        // Left half black, right half white: the dots follow it.
        let img = image::GrayImage::from_fn(64, 48, |x, _| image::Luma([if x < 32 { 0 } else { 255 }]));
        let mut png = Vec::new();
        image::DynamicImage::ImageLuma8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let art = dither(&png).unwrap();
        assert_eq!(art.rows[10] >> 24, 0, "the dark side is unlit");
        assert_eq!(art.rows[10] & 0xff, 0xff, "the light side is lit");
        assert!(dither(b"not an image").is_err());
        let dir = Path::new("/x");
        assert_eq!(art_cache(dir, "https://a/1.jpg"), art_cache(dir, "https://a/1.jpg"));
        assert_ne!(art_cache(dir, "https://a/1.jpg"), art_cache(dir, "https://a/2.jpg"));
    }
}
