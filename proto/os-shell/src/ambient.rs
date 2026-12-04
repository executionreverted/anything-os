//! Ambient: the instrument face the desktop dims into when nobody is there (research F8, StandBy).
//!
//! hypridle's ambient listener (os-theme renders it from the theme key `idle_ambient`, before the
//! lock and the screen going off) runs `os-ctl away idle <secs>`; its resume, a key, a click or the
//! pointer moving over the face brings the desktop back (away.rs). The face is its own layer surface
//! (`os-ambient`, Overlay, exclusive keyboard: the key that wakes it goes nowhere else), opened only
//! while it is up, so it costs nothing at rest; without layer-shell it is the single window's top layer.
//!
//! The face, in the theme's desk and ink (paper or graphite): the time in big dot-matrix digits, the
//! date, then mono rows for the next calendar event or reminder within a day, the top Live Activity,
//! the weather (when the bar has a place) and the notifications that came in meanwhile (held, like
//! during do not disturb; red only when one needs the user). Cost: the shell's ticker redraws it when
//! the minute turns (and when something it shows changes); the whole face shifts by a pixel every
//! minute against burn-in; nothing animates at rest, and the light field is paused under it
//! (backdrop `lock`).
//!
//! Motion (the origin rule, §7: the orb is the machine's origin). The face grows out of the orb into
//! the screen (GLIDE) and its content is revealed from 40% of the travel; waking folds it back into
//! the orb (CLOSE), the content gone by a third of the way, and the surface goes. Lean and reduce
//! motion: it appears and goes at once.
use crate::desktop::pixels;
use crate::i18n::{self, Upper};
use crate::{dotmatrix, style, Shell};
use gpui::{div, prelude::*, px, AnyElement, AnyWindowHandle, App, Context, Entity, FocusHandle, KeyDownEvent, MouseDownEvent, MouseMoveEvent, Window};
use os_ui::icons::{icon, Icon};
use os_ui::motion::{self, conceal, reveal, Animated, Clock, Preset, RectSpring};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where the orb sits on the closed dock: centred, its well 82 px, its centre 70 px above the
/// screen's bottom edge (dock.rs: base 24 px, closed height 92 px).
const ORB_WELL: f32 = 82.0;
const ORB_FROM_BOTTOM: f32 = 70.0;
/// The pointer has to travel this far over the face to wake it (a surface appearing under a still
/// pointer is not input).
const WAKE_TRAVEL: f32 = 6.0;
/// Calendars are read again after this long while the face is up.
const EVENTS_FRESH: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Surface {
    #[default]
    Closed,
    Opening,
    Open(AnyWindowHandle),
    /// Drawn as the single dev window's top layer.
    Inline,
}

/// What the face's surface does after a frame.
enum Frame {
    /// Another frame at vsync (the face is moving).
    Now,
    /// At rest: the shell's ticker redraws it.
    Idle,
    /// Folded into the orb: remove the surface.
    Done,
}

/// Timed calendar events for today and tomorrow, (unix seconds, title), read off the UI thread.
type Events = Arc<Mutex<Option<(Instant, Vec<(i64, String)>)>>>;

#[derive(Default)]
pub(crate) struct Ambient {
    /// Wanted up (hypridle's idle) or gone (any input).
    pub want: bool,
    surface: Surface,
    rect: Option<RectSpring>,
    clock: Clock,
    /// It covers the whole screen and rests there.
    full: bool,
    events: Events,
}

impl Ambient {
    /// The face covers the screen (the light field behind it can stop).
    pub fn covers(&self) -> bool {
        self.want && self.full
    }

    /// The calendar's timed events read last (empty before the first read).
    pub fn events(&self) -> Vec<(i64, String)> {
        self.events.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(_, v)| v.clone()).unwrap_or_default()
    }

    /// Reads today's and tomorrow's events on a thread when the last read is stale.
    fn load_events(&self) {
        let fresh = self.events.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|(at, _)| at.elapsed() < EVENTS_FRESH);
        if fresh {
            return;
        }
        let slot = self.events.clone();
        std::thread::spawn(move || {
            use chrono::TimeZone;
            let today = chrono::Local::now().date_naive();
            let agenda = crate::bar::calendar::read(&crate::home_dir(), today, today + chrono::Days::new(1));
            let list = agenda
                .events
                .iter()
                .filter_map(|e| {
                    let at = chrono::Local.from_local_datetime(&e.day.and_time(e.time?)).single()?;
                    Some((at.timestamp(), e.title.clone()))
                })
                .collect();
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), list));
        });
    }
}

fn orb_rect(vw: f32, vh: f32) -> (f32, f32, f32, f32) {
    (vw / 2.0 - ORB_WELL / 2.0, vh - ORB_FROM_BOTTOM - ORB_WELL / 2.0, ORB_WELL, ORB_WELL)
}

/// The burn-in shift for a minute: a 3×3 walk of whole pixels around the centre.
pub(crate) fn shift(minute: i64) -> (f32, f32) {
    const WALK: [(f32, f32); 8] = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0)];
    WALK[minute.rem_euclid(WALK.len() as i64) as usize]
}

/// The clock's dot size for a screen height: the digits take about a fifth of it.
pub(crate) fn clock_dot(vh: f32) -> f32 {
    (vh * 0.02).clamp(8.0, 32.0).round()
}

fn open_surface(cx: &mut App, shell: Entity<Shell>) {
    #[cfg(target_os = "linux")]
    {
        use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        use gpui::{point, size, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};
        let screen = cx.primary_display().map(|d| d.bounds().size).unwrap_or(size(px(1920.0), px(1080.0)));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.0), px(0.0)), screen))),
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: "os-ambient".into(),
                layer: Layer::Overlay,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                exclusive_zone: Some(px(-1.0)),
                keyboard_interactivity: KeyboardInteractivity::Exclusive,
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let s = shell.clone();
        let opened = cx.open_window(options, move |_, cx| cx.new(|cx| AmbientView { shell: s, focus: cx.focus_handle(), first: None }));
        shell.update(cx, |shell, _| match opened {
            Ok(handle) => shell.ambient.surface = Surface::Open(handle.into()),
            Err(e) => {
                log::warn!("[ambient] no surface: {e}");
                shell.ambient.surface = Surface::Closed;
                shell.ambient.want = false;
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (cx, shell);
    }
}

pub(crate) struct AmbientView {
    shell: Entity<Shell>,
    focus: FocusHandle,
    /// Where the pointer was first seen over the face.
    first: Option<(f32, f32)>,
}

impl AmbientView {
    fn wake(&mut self, cx: &mut Context<Self>) {
        self.shell.update(cx, |shell, cx| {
            if shell.wake_ambient() {
                cx.notify();
            }
        });
        cx.notify();
    }
}

impl Render for AmbientView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        let vp = window.viewport_size();
        let (vw, vh) = (pixels(vp.width), pixels(vp.height));
        let (face, frame) = self.shell.update(cx, |shell, _| {
            let frame = shell.ambient_step(vw, vh);
            (shell.render_ambient(vw, vh), frame)
        });
        match frame {
            Frame::Now => window.request_animation_frame(),
            Frame::Idle => {}
            Frame::Done => window.remove_window(),
        }
        div()
            .id("os-ambient")
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, _e: &KeyDownEvent, _w, cx| this.wake(cx)))
            .on_any_mouse_down(cx.listener(|this, _e: &MouseDownEvent, _w, cx| this.wake(cx)))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                let p = (pixels(e.position.x), pixels(e.position.y));
                match this.first {
                    None => this.first = Some(p),
                    Some(f) if (p.0 - f.0).hypot(p.1 - f.1) >= WAKE_TRAVEL => this.wake(cx),
                    Some(_) => {}
                }
            }))
            .child(face)
    }
}

impl Shell {
    /// The shared ticker: opens the face's surface when it is wanted (the surface folds itself away).
    pub(crate) fn sync_ambient(&mut self, cx: &mut Context<Self>) {
        if !self.ambient.want || self.ambient.surface != Surface::Closed {
            return;
        }
        self.ambient.full = false;
        self.ambient.rect = None;
        self.ambient.load_events();
        if self.dock_window.is_none() {
            self.ambient.surface = Surface::Inline;
            return;
        }
        self.ambient.surface = Surface::Opening;
        let shell = cx.entity();
        cx.defer(move |cx| open_surface(cx, shell));
    }

    /// Input on the face: the desktop comes back. True when the face was up.
    pub(crate) fn wake_ambient(&mut self) -> bool {
        if !self.ambient.want {
            return false;
        }
        self.ambient.want = false;
        self.away_input();
        true
    }

    /// Without layer-shell the face is the single window's top layer (it steps in that window's frames).
    pub(crate) fn render_ambient_inline(&mut self, vw: f32, vh: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.ambient.surface != Surface::Inline || matches!(self.ambient_step(vw, vh), Frame::Done) {
            return None;
        }
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_any_mouse_down(cx.listener(|this, _e: &MouseDownEvent, _w, cx| {
                    if this.wake_ambient() {
                        cx.notify();
                    }
                }))
                .child(self.render_ambient(vw, vh))
                .into_any_element(),
        )
    }

    /// In the single window a key wakes the face (and goes nowhere else). True when it took the key.
    pub(crate) fn ambient_inline_key(&mut self) -> bool {
        self.ambient.surface == Surface::Inline && self.wake_ambient()
    }

    /// Steps the face's rect toward the screen (wanted) or the orb (waking).
    fn ambient_step(&mut self, vw: f32, vh: f32) -> Frame {
        let m = motion::mode();
        let a = &mut self.ambient;
        let screen = (0.0, 0.0, vw, vh);
        let orb = orb_rect(vw, vh);
        let (to, r, preset) = if a.want { (screen, 0.0, Preset::Glide) } else { (orb, ORB_WELL / 2.0, Preset::Close) };
        let rect = a.rect.get_or_insert_with(|| RectSpring::at(Preset::Glide, orb, ORB_WELL / 2.0));
        if rect.target_rect() != to {
            rect.to_rect(to, r, preset);
        }
        let dt = a.clock.tick();
        let mut moving = rect.step(dt, m.reduce);
        // Lean draws no transition at all: the face is there, or gone.
        if moving && m.lean {
            rect.settle();
            moving = false;
        }
        a.full = !moving && a.want;
        if moving {
            return Frame::Now;
        }
        a.clock.rest();
        if a.want {
            return Frame::Idle;
        }
        a.surface = Surface::Closed;
        a.rect = None;
        Frame::Done
    }

    /// How far the face has grown out of the orb (0 at the orb, 1 the screen).
    fn ambient_progress(&self, vw: f32) -> f32 {
        let w = self.ambient.rect.as_ref().map_or(0.0, |r| r.rect().2);
        ((w - ORB_WELL) / (vw - ORB_WELL).max(1.0)).clamp(0.0, 1.0)
    }

    fn render_ambient(&self, vw: f32, vh: f32) -> AnyElement {
        let Some(rect) = self.ambient.rect.as_ref() else { return div().into_any_element() };
        let (x, y, w, h) = rect.rect();
        let p = self.ambient_progress(vw);
        // Content is laid out at the screen's size and revealed, never scaled.
        let alpha = if self.ambient.want { reveal(p) } else { 1.0 - conceal(1.0 - p) };
        let now = chrono::Local::now();
        let (dx, dy) = shift(now.timestamp() / 60);
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .rounded(px(rect.radius()))
            .overflow_hidden()
            .bg(style::bg())
            .child(div().absolute().left(px(dx - x)).top(px(dy - y)).w(px(vw)).h(px(vh)).opacity(alpha).child(self.ambient_face(vh, now)))
            .into_any_element()
    }

    /// The face itself, laid out on the whole screen.
    fn ambient_face(&self, vh: f32, now: chrono::DateTime<chrono::Local>) -> AnyElement {
        let dot = clock_dot(vh);
        let mono = |size: f32, color: gpui::Rgba, text: String| div().flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(size)).text_color(color).child(text);
        let date = {
            use chrono::Datelike;
            let cal = crate::bar::calendar::month_name(now.month0() as usize);
            format!("{} · {} {cal}", crate::bar::calendar::weekday_name(now.weekday()).upper(), now.day())
        };
        let row = |label: &'static str, value: AnyElement| {
            div().h(px(30.0)).flex().items_center().gap(px(24.0)).child(mono(11.0, style::faint(), label.to_string()).w(px(120.0)).flex().justify_end()).child(value)
        };
        let mut rows: Vec<gpui::Div> = Vec::new();
        let ts = now.timestamp();
        let reminders: Vec<(i64, String)> = crate::reminders::upcoming().into_iter().map(|r| (r.at as i64, r.text)).collect();
        if let Some((at, title, reminder)) = crate::away::next_up(&self.ambient.events(), &reminders, ts) {
            let label = if reminder { face_s("reminder") } else { face_s("next") };
            rows.push(row(label, mono(15.0, style::text(), crate::away::next_line(at, &title, ts)).into_any_element()));
        }
        if let (Some(line), Some(a)) = (self.activity_line(), self.island.activities.top(os_genui::apps::unix_now())) {
            let glyph = a.glyph.unwrap_or(Icon::Clock);
            let chip = match a.plate {
                Some(plate) => div().size(px(20.0)).rounded(px(4.0)).bg(plate.fill()).flex().items_center().justify_center().child(icon(glyph, 12.0, plate.ink())),
                None => div().size(px(20.0)).flex().items_center().justify_center().child(icon(glyph, 14.0, style::text())),
            };
            rows.push(row(face_s("now"), div().flex().items_center().gap(px(10.0)).child(chip).child(mono(15.0, style::text(), line)).into_any_element()));
        }
        if let Some(w) = crate::bar::shared().and_then(|hub| hub.read().weather.clone()) {
            let place = if w.place.is_empty() { String::new() } else { format!("{} ", w.place.upper()) };
            rows.push(row(face_s("weather"), mono(15.0, style::text(), format!("{place}{:.0}° {}", w.temp, sky_word(w.code))).into_any_element()));
        }
        let since = self.away.presence_since().unwrap_or(u64::MAX);
        let waiting: Vec<_> = self.notices.list.iter().filter(|n| n.at >= since && !n.read).collect();
        if !waiting.is_empty() {
            let needs = waiting.iter().any(|n| n.urgency == crate::notifyd::Urgency::Critical);
            let mark = div().size(px(8.0)).rounded_full().bg(if needs { style::red() } else { style::text() });
            rows.push(row(face_s("waiting"), div().flex().items_center().gap(px(10.0)).child(mark).child(mono(15.0, style::text(), face_count(waiting.len()))).into_any_element()));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .pb(px(vh * 0.06))
            .child(dotmatrix::dot_text(&now.format("%H:%M").to_string(), dot, style::text(), style::dot_off()))
            .child(mono(15.0, style::muted(), date).mt(px(dot * 2.0)))
            .child(div().mt(px(dot * 3.0)).flex().flex_col().children(rows))
            .into_any_element()
    }
}

impl crate::away::Away {
    /// Since when the user is away (None while present).
    pub(crate) fn presence_since(&self) -> Option<u64> {
        self.presence.since()
    }
}

fn face_s(key: &str) -> &'static str {
    let (en, tr) = match key {
        "next" => ("NEXT", "SIRADA"),
        "reminder" => ("REMINDER", "HATIRLATICI"),
        "now" => ("NOW", "ŞİMDİ"),
        "weather" => ("WEATHER", "HAVA"),
        "waiting" => ("WAITING", "BEKLEYEN"),
        "one" => ("1 NOTIFICATION", "1 BİLDİRİM"),
        "many" => ("{} NOTIFICATIONS", "{} BİLDİRİM"),
        _ => ("?", "?"),
    };
    if i18n::lang() == i18n::Lang::Tr {
        tr
    } else {
        en
    }
}

fn face_count(n: usize) -> String {
    if n == 1 {
        face_s("one").to_string()
    } else {
        face_s("many").replacen("{}", &n.to_string(), 1)
    }
}

fn sky_word(code: u32) -> &'static str {
    use crate::bar::weather::Sky;
    crate::bar::ui::t(match crate::bar::weather::sky(code) {
        Sky::Clear => "sky_clear",
        Sky::Partly => "sky_partly",
        Sky::Cloudy => "sky_cloudy",
        Sky::Fog => "sky_fog",
        Sky::Rain => "sky_rain",
        Sky::Snow => "sky_snow",
        Sky::Storm => "sky_storm",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_burn_in_walk_moves_one_pixel_a_minute_and_comes_round() {
        for m in 0..16 {
            let (a, b) = (shift(m), shift(m + 1));
            assert!((a.0 - b.0).abs() + (a.1 - b.1).abs() <= 1.0, "{m}");
            assert!(a.0.abs() <= 1.0 && a.1.abs() <= 1.0);
        }
        assert_eq!(shift(0), shift(8));
        assert_eq!(shift(-1), shift(7));
    }

    #[test]
    fn the_clock_fills_about_a_fifth_of_the_height() {
        assert_eq!(clock_dot(1080.0), 22.0);
        assert_eq!(clock_dot(200.0), 8.0);
        let h = dotmatrix::height_for("12:34", clock_dot(1080.0));
        assert!(h > 1080.0 * 0.18 && h < 1080.0 * 0.25, "{h}");
        assert!(dotmatrix::width_for(5, clock_dot(1080.0)) < 1920.0 * 0.6);
    }

    #[test]
    fn the_orb_is_the_origin() {
        let (x, y, w, h) = orb_rect(1920.0, 1080.0);
        assert_eq!((x + w / 2.0, y + h / 2.0), (960.0, 1010.0));
    }

    #[test]
    fn every_string_is_translated() {
        for k in ["next", "reminder", "now", "weather", "waiting", "one", "many"] {
            assert_ne!(face_s(k), "?", "{k}");
        }
    }
}
