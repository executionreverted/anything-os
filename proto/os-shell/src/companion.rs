//! The companion in the dock's orb well (os-ui mascot: Nib or Oru; `Orb` keeps the dial, orb.rs) and
//! its speech bubble.
//!
//! State, from the shell's own signals (`state`):
//!   offline > permission > error (a failed turn, 4 s) > sleeping (away, locked or under the saver) >
//!   listening (the input open, dictation) > working (a tool call runs) > speaking (the reply streams,
//!   or the bubble still reveals it) > thinking (a turn runs, or connecting) > done (once, when a reply
//!   has been read out) > idle.
//!
//! The bubble is the one place a reply of the user's own turn shows while it is on (Settings >
//! Appearance > Speech bubble, with Nib or Oru): the conversation panel then no longer pops up for the
//! reply or the user's turn (voice.rs `voice_shape`), it opens only when asked (the input, the pointer,
//! the bubble's key). A long reply (speech.rs `is_long`) shows two lines and a key that opens the
//! conversation: its newest two while it is read out, its first two once it all shows. The Plan Strip
//! then keeps the step's output and leaves the reply to the bubble (plan.rs `plan_reply`). Background
//! turns (the heartbeat, automations) never use the bubble.
//!
//! Cost: frames only while something moves (mascot.rs `Player::next_frame`, one frame a revealed word,
//! the bubble's outline drawing in or out); a held picture and a held bubble draw nothing.
use crate::{i18n, style, AgentState, Shell};
use gpui::{canvas, div, fill, point, prelude::*, px, size, AnyElement, Bounds, Context, MouseButton};
use os_ui::icons::{icon, tip, Icon};
use os_ui::look::look;
use os_ui::mascot::{self, speech, Character, Player, State};
use std::time::{Duration, Instant};

/// How long a failed turn shows on the companion.
const ERROR_FOR: Duration = Duration::from_secs(4);
/// A chunk keeps the companion speaking this long (the stream's gaps).
const SPEAKING_FOR: Duration = Duration::from_millis(600);
/// Room between the bubble's tail and the Island's top edge.
const GAP: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Agent {
    Connecting,
    #[default]
    Idle,
    Thinking,
    Permission,
    Offline,
}

impl From<AgentState> for Agent {
    fn from(s: AgentState) -> Self {
        match s {
            AgentState::Connecting => Agent::Connecting,
            AgentState::Idle => Agent::Idle,
            AgentState::Thinking => Agent::Thinking,
            AgentState::Permission => Agent::Permission,
            AgentState::Offline => Agent::Offline,
        }
    }
}

/// What the shell knows this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Signals {
    pub agent: Agent,
    pub listening: bool,
    pub tool: bool,
    /// The reply streams, or the bubble still reveals it.
    pub speaking: bool,
    pub away: bool,
    pub error: bool,
    pub done: bool,
}

pub(crate) fn state(s: &Signals) -> State {
    match s.agent {
        Agent::Offline => return State::Offline,
        Agent::Permission => return State::Permission,
        _ => {}
    }
    if s.error {
        State::Error
    } else if s.away {
        State::Sleeping
    } else if s.listening {
        State::Listening
    } else if s.agent == Agent::Thinking && s.tool {
        State::Working
    } else if s.speaking {
        State::Speaking
    } else if matches!(s.agent, Agent::Thinking | Agent::Connecting) {
        State::Thinking
    } else if s.done {
        State::Done
    } else {
        State::Idle
    }
}

/// The reply in the bubble.
pub(crate) struct Bubble {
    text: String,
    ended: bool,
    reveal: speech::Reveal,
    opened: Instant,
    last: Instant,
    hold_until: Option<Instant>,
    closing: Option<Instant>,
}

impl Bubble {
    fn new(now: Instant) -> Self {
        Bubble { text: String::new(), ended: false, reveal: speech::Reveal::default(), opened: now, last: now, hold_until: None, closing: None }
    }

    fn revealing(&self) -> bool {
        self.closing.is_none() && !self.reveal.done(&self.text, self.ended)
    }

    fn long(&self) -> bool {
        speech::is_long(&self.text)
    }
}

/// The companion's state between frames.
pub(crate) struct Companion {
    player: Option<Player>,
    done_until: Option<Instant>,
    error_until: Option<Instant>,
    last_chunk: Option<Instant>,
    bubble: Option<Bubble>,
}

impl Companion {
    pub(crate) fn new() -> Self {
        Companion { player: None, done_until: None, error_until: None, last_chunk: None, bubble: None }
    }

    fn done_len(c: Character) -> Duration {
        Duration::from_millis(mascot::sprite(c).anim(State::Done).total())
    }

    /// A turn of the user's starts: the last reply's bubble goes.
    pub(crate) fn turn_start(&mut self, now: Instant) {
        self.done_until = None;
        self.error_until = None;
        self.dismiss(now);
    }

    /// The reply so far (`own`: a turn of the user's, which the bubble shows when it is on).
    pub(crate) fn text(&mut self, text: &str, own: bool, now: Instant) {
        self.last_chunk = Some(now);
        if !own || !bubble_on() {
            return;
        }
        let b = match &mut self.bubble {
            Some(b) if b.closing.is_none() => b,
            _ => self.bubble.insert(Bubble::new(now)),
        };
        b.text = text.trim_start().to_string();
    }

    /// The turn ended with `reply`. Without a bubble the done beat plays now, else once it is read out.
    pub(crate) fn turn_end(&mut self, reply: &str, own: bool, now: Instant) {
        self.last_chunk = None;
        let character = mascot::prefs().companion.character();
        match self.bubble.as_mut().filter(|b| b.closing.is_none()) {
            Some(b) if own => {
                b.text = reply.trim().to_string();
                b.ended = true;
            }
            _ if own => self.done_until = character.map(|c| now + Self::done_len(c)),
            _ => {}
        }
    }

    pub(crate) fn error(&mut self, now: Instant) {
        self.error_until = Some(now + ERROR_FOR);
        self.done_until = None;
        self.dismiss(now);
    }

    /// The bubble goes (its outline un-draws).
    pub(crate) fn dismiss(&mut self, now: Instant) {
        if let Some(b) = &mut self.bubble {
            b.closing.get_or_insert(now);
        }
    }

    /// Steps the bubble to `now`: the reveal, the hold, the close.
    fn step_bubble(&mut self, now: Instant, character: Character) {
        let reduce = look().reduce_motion || look().turbo;
        let Some(b) = &mut self.bubble else { return };
        if let Some(at) = b.closing {
            if reduce || now.saturating_duration_since(at) >= speech::CLOSE {
                self.bubble = None;
            }
            return;
        }
        // Reduced motion: whole lines at once (every word that arrived).
        let dt = if reduce { 3600.0 } else { now.saturating_duration_since(b.last).as_secs_f32().min(0.5) };
        b.last = now;
        b.reveal.step(&b.text, b.ended, dt);
        if b.hold_until.is_none() && b.reveal.done(&b.text, b.ended) {
            b.hold_until = Some(now + speech::hold(&b.text));
            self.done_until = Some(now + Self::done_len(character));
        }
        if b.hold_until.is_some_and(|h| now >= h) {
            b.closing = Some(now);
        }
    }

    /// The companion speaks: the reply streams, or the bubble still reveals it (also the speaking cue,
    /// cue.rs).
    pub(crate) fn speaking(&self, now: Instant) -> bool {
        self.last_chunk.is_some_and(|c| now.saturating_duration_since(c) < SPEAKING_FOR) || self.bubble.as_ref().is_some_and(Bubble::revealing)
    }

    /// The state from the shell's signals (`base` carries the agent, listening, tool and away).
    fn signals(&self, base: Signals, now: Instant) -> Signals {
        Signals {
            speaking: self.speaking(now),
            error: self.error_until.is_some_and(|e| now < e),
            done: self.done_until.is_some_and(|d| now < d),
            ..base
        }
    }

    /// When the companion or its bubble changes next by itself.
    pub(crate) fn wake(&self, now: Instant) -> Option<Instant> {
        mascot::prefs().companion.character()?;
        let period = mascot::frame_period(look().tier);
        let soon = now + Duration::from_millis(1);
        let bubble = self.bubble.as_ref().and_then(|b| {
            if let Some(at) = b.closing {
                return Some((at + speech::CLOSE).min(now + period));
            }
            if now < b.opened + speech::OPEN {
                return Some(now + period);
            }
            b.reveal.next_in(&b.text, b.ended).map(|s| now + Duration::from_secs_f32(s).max(Duration::from_millis(1))).or(b.hold_until).or_else(|| b.reveal.done(&b.text, b.ended).then_some(soon))
        });
        [
            self.player.as_ref().and_then(|p| p.next_frame(now)),
            bubble,
            self.done_until,
            self.error_until,
            self.last_chunk.map(|c| c + SPEAKING_FOR),
        ]
        .into_iter()
        .flatten()
        .filter(|t| *t > now)
        .min()
        .map(|t| t.max(soon))
    }
}

/// The bubble is on: a character is the companion and the setting allows it.
pub(crate) fn bubble_on() -> bool {
    let p = mascot::prefs();
    p.bubble && p.companion.character().is_some()
}

impl Shell {
    /// The companion character drawn `side` px square in the orb well, in the state the shell is in.
    pub(crate) fn companion_view(&mut self, character: Character, listening: bool, tool: bool, side: f32) -> AnyElement {
        let now = Instant::now();
        self.companion.step_bubble(now, character);
        let away = self.away.presence.since().is_some() || self.away.saver_up();
        let base = Signals { agent: self.shown_state().into(), listening, tool, away, ..Signals::default() };
        let state = state(&self.companion.signals(base, now));
        let player = match &mut self.companion.player {
            Some(p) if p.character() == character => p,
            slot => slot.insert(Player::new(character, now)),
        };
        player.set(state, now);
        let colors = player.colors(now);
        let s = mascot::sprite(character);
        mascot::view(s.w, s.h, colors, side).into_any_element()
    }

    pub(crate) fn companion_wake(&self) -> Option<Instant> {
        self.companion.wake(Instant::now())
    }

    /// The conversation panel leaves the reply of the user's turn to the bubble.
    pub(crate) fn bubble_owns_reply(&self) -> bool {
        bubble_on() && self.current_kind == crate::PromptKind::User
    }

    /// The speech bubble over the companion, its tail on the Island's top edge `top`. Not drawn while
    /// the conversation panel, a top segment or the input takes that space (it keeps its time and goes).
    pub(crate) fn render_bubble(&mut self, vw: f32, top: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = Instant::now();
        mascot::prefs().companion.character()?;
        let b = self.companion.bubble.as_ref()?;
        if self.desk.typing || self.island.voice.up() || self.island.top().is_some() {
            return None;
        }
        let reduce = look().reduce_motion || look().turbo;
        // Drawn share of the outline (the tail first, then the outline both ways from it).
        let progress = match b.closing {
            Some(at) if !reduce => 1.0 - now.saturating_duration_since(at).as_secs_f32() / speech::CLOSE.as_secs_f32(),
            Some(_) => 0.0,
            None if reduce => 1.0,
            None => now.saturating_duration_since(b.opened).as_secs_f32() / speech::OPEN.as_secs_f32(),
        }
        .clamp(0.0, 1.0);
        let long = b.long();
        let shown = b.reveal.text(&b.text);
        // A long reply's two lines follow its newest words while it is read out (never its frozen start).
        let lines = speech::view(&speech::wrap(shown, speech::cols()), long, b.revealing());
        let open = progress >= 1.0 && b.closing.is_none();
        if b.text.trim().is_empty() && b.closing.is_none() {
            return None;
        }
        let rows_text = if long { speech::LINES } else { lines.len().max(1) };
        let p = speech::PITCH;
        let cols = (speech::WIDTH / p).round() as i32;
        let rows = ((2.0 * speech::PAD + rows_text as f32 * speech::LINE) / p).ceil() as i32 + 1;
        let (w, h) = (cols as f32 * p, rows as f32 * p);
        let x = (vw / 2.0 - w / 2.0).round();
        let y = (top - GAP - 3.0 * p - h).round();
        let live = b.revealing();
        // The speaking cue plays on the bubble while it is drawn (cue.rs).
        self.desk.cues.bubble = Some([x, y, w, h]);

        let outline = speech::outline(cols, rows);
        let tail = speech::tail(cols, rows);
        let tail_share = 0.25;
        let tail_n = ((progress / tail_share).min(1.0) * tail.len() as f32).ceil() as usize;
        let ring_n = (((progress - tail_share) / (1.0 - tail_share)).clamp(0.0, 1.0) * outline.len() as f32).ceil() as usize;
        let t = style::tokens();
        let (dot_c, agent, fill_c) = (mascot::mix(gpui::rgb(t.dot_off), gpui::rgb(t.ink), 0.62), gpui::rgb(t.agent), gpui::rgb(t.raised));
        let fill_a = ((progress - tail_share) / (1.0 - tail_share)).clamp(0.0, 1.0);
        let dots = canvas(
            |_, _, _| {},
            move |bounds: Bounds<gpui::Pixels>, _, window, _| {
                let s = window.scale_factor();
                let snap = |v: f32| (v * s).round() / s;
                let (ox, oy) = (snap(f32::from(bounds.origin.x)), snap(f32::from(bounds.origin.y)));
                let pitch = (p * s).round() / s;
                let dot = ((p * 0.68 * s).round() / s).max(1.0 / s);
                if fill_a > 0.0 {
                    let o = point(px(ox + pitch / 2.0), px(oy + pitch / 2.0));
                    window.paint_quad(fill(Bounds::new(o, size(px(w - pitch), px(h - pitch))), gpui::Rgba { a: fill_a, ..fill_c }));
                }
                let mut put = |cx_: i32, cy_: i32, c: gpui::Rgba| {
                    let o = point(px(ox + cx_ as f32 * pitch + (pitch - dot) / 2.0), px(oy + cy_ as f32 * pitch + (pitch - dot) / 2.0));
                    window.paint_quad(fill(Bounds::new(o, size(px(dot), px(dot))), c).corner_radii(px(dot / 2.0)));
                };
                for (i, (tx, ty)) in tail.iter().enumerate().take(tail_n) {
                    put(*tx, *ty, if i == tail.len() - 1 { agent } else { dot_c });
                }
                for (dx, dy) in outline.iter().take(ring_n) {
                    put(*dx, *dy, dot_c);
                }
                if live && open {
                    put(cols - 3, rows - 3, agent);
                }
            },
        )
        .absolute()
        .left_0()
        .top_0()
        .w(px(w))
        .h(px(h + 3.0 * p));

        let mut el = div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h + 3.0 * p)).child(dots);
        if open {
            let text_x = speech::PAD;
            let line = |i: usize, s: String| {
                div()
                    .absolute()
                    .left(px(text_x))
                    .top(px(speech::PAD + i as f32 * speech::LINE))
                    .h(px(speech::LINE))
                    .flex()
                    .items_center()
                    .font_family(style::mono())
                    .text_size(px(speech::TEXT))
                    .text_color(style::text())
                    .whitespace_nowrap()
                    .child(s)
            };
            el = el.children(lines.into_iter().enumerate().map(|(i, s)| line(i, s)));
            if long {
                let key = div()
                    .id("bubble-more")
                    .absolute()
                    .left(px(text_x))
                    .top(px(speech::PAD + 2.0 * speech::LINE))
                    .h(px(speech::LINE))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .child(icon(Icon::Maximize, 12.0, style::muted()))
                    .child(div().font_family(style::mono()).text_size(px(10.0)).text_color(style::muted()).child(i18n::t("bubble_more")))
                    .tooltip(tip(i18n::t("bubble_more_tip").to_string()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _e, _w, cx| {
                            this.companion.dismiss(Instant::now());
                            this.open_input();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    );
                el = el.child(key);
                // Only the key's bubble takes the pointer; a plain one lets clicks through.
                self.desk.hit.push((x, y, w, h));
            }
        }
        Some(el.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(agent: Agent) -> Signals {
        Signals { agent, ..Signals::default() }
    }

    #[test]
    fn states_map_from_the_shell() {
        assert_eq!(state(&s(Agent::Idle)), State::Idle);
        assert_eq!(state(&s(Agent::Connecting)), State::Thinking);
        assert_eq!(state(&s(Agent::Thinking)), State::Thinking);
        assert_eq!(state(&Signals { tool: true, ..s(Agent::Thinking) }), State::Working);
        assert_eq!(state(&Signals { speaking: true, ..s(Agent::Thinking) }), State::Speaking);
        // The bubble still reads out a finished reply.
        assert_eq!(state(&Signals { speaking: true, ..s(Agent::Idle) }), State::Speaking);
        assert_eq!(state(&s(Agent::Permission)), State::Permission);
        assert_eq!(state(&Signals { listening: true, ..s(Agent::Idle) }), State::Listening);
        assert_eq!(state(&Signals { away: true, ..s(Agent::Idle) }), State::Sleeping);
        assert_eq!(state(&Signals { error: true, ..s(Agent::Idle) }), State::Error);
        assert_eq!(state(&Signals { done: true, ..s(Agent::Idle) }), State::Done);
        // Priorities: offline and permission over everything; error over away; listening over a turn.
        assert_eq!(state(&Signals { error: true, away: true, listening: true, ..s(Agent::Offline) }), State::Offline);
        assert_eq!(state(&Signals { error: true, tool: true, ..s(Agent::Permission) }), State::Permission);
        assert_eq!(state(&Signals { error: true, away: true, ..s(Agent::Idle) }), State::Error);
        assert_eq!(state(&Signals { listening: true, tool: true, ..s(Agent::Thinking) }), State::Listening);
        assert_eq!(state(&Signals { done: true, ..s(Agent::Thinking) }), State::Thinking);
        // A tool call outside a turn (a late update) is not work.
        assert_eq!(state(&Signals { tool: true, ..s(Agent::Idle) }), State::Idle);
    }

    #[test]
    fn a_reply_is_read_out_then_held_then_closed() {
        let t0 = Instant::now();
        let mut c = Companion::new();
        c.bubble = Some(Bubble::new(t0));
        let b = c.bubble.as_mut().unwrap();
        b.text = "Masaüstündeki üç ekran görüntüsünü taşıdım.".into();
        b.ended = true;
        // Step at 30 fps until it holds.
        let mut t = t0;
        while c.bubble.as_ref().unwrap().hold_until.is_none() {
            t += Duration::from_millis(33);
            c.step_bubble(t, Character::Nib);
            assert!(t < t0 + Duration::from_secs(5));
        }
        // 43 characters at 30 a second, about 1.4 s.
        let read = t.duration_since(t0).as_secs_f32();
        assert!((1.2..1.8).contains(&read), "{read}");
        assert!(c.done_until.is_some(), "the done beat plays once it is read out");
        let hold = c.bubble.as_ref().unwrap().hold_until.unwrap();
        assert_eq!(c.wake(t).map(|w| w <= hold), Some(true));
        c.step_bubble(hold, Character::Nib);
        assert!(c.bubble.as_ref().unwrap().closing.is_some());
        c.step_bubble(hold + speech::CLOSE, Character::Nib);
        assert!(c.bubble.is_none());
    }
}
