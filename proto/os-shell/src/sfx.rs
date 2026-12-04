//! UI sounds. Maps the fx bus (fx.rs) to os-sound cues; the engine's gate applies the quiet/full/off
//! policy and the rate limits (design §7). The os-sound thread starts on the first event and owns
//! the device, the gate and the settings (`ui_sounds`, `ui_sound_level`, `key_clicks` in
//! settings.json, re-read when the file changes): this side only sends, so rendering never waits.
use crate::fx::Fx;
use os_sound::{Context, Cue, Mode, Settings, Sound};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

static SOUND: OnceLock<Sound> = OnceLock::new();
/// Typed characters so far, to rotate the key voices.
static KEYS: AtomicUsize = AtomicUsize::new(0);

fn sound() -> &'static Sound {
    SOUND.get_or_init(Sound::start)
}

/// The cue for an event; `n` picks the voice of a typed character.
fn cue(fx: Fx, n: usize) -> Cue {
    match fx {
        Fx::Birth => Cue::Birth,
        Fx::Submit => Cue::Submit,
        Fx::Reply => Cue::Reply,
        Fx::Permission => Cue::Permission,
        Fx::Error => Cue::Error,
        Fx::Notify => Cue::Notify,
        Fx::Tool => Cue::Tool,
        Fx::TilePrint => Cue::TilePrint,
        Fx::DockOpen => Cue::DockOpen,
        Fx::DockClose => Cue::DockClose,
        Fx::MenuOpen => Cue::MenuOpen,
        Fx::MenuSelect => Cue::MenuSelect,
        Fx::DragLift => Cue::DragLift,
        Fx::DragSnap => Cue::DragSnap,
        Fx::DragDrop => Cue::DragDrop,
        Fx::AtticIn => Cue::AtticIn,
        Fx::Key => [Cue::KeyA, Cue::KeyB, Cue::KeyC][n % 3],
        Fx::KeySpace => Cue::KeySpace,
        Fx::KeyBack => Cue::KeyBack,
        Fx::Slide => Cue::Slide,
        // The end of a focus session: the notification chime (it is something for the user, and it
        // plays in quiet mode too).
        Fx::FocusEnd => Cue::Notify,
    }
}

/// `pan`: −1 (left) .. 1 (right), None for centre.
pub fn play(fx: Fx, pan: Option<f32>, ctx: Context) {
    let n = if fx == Fx::Key { KEYS.fetch_add(1, Ordering::Relaxed) } else { 0 };
    sound().play(cue(fx, n), pan, ctx);
}

/// `/sound preview`: a short turn as the current mode plays it, at the current level.
/// `/sound <cue>`: one cue past the gate (testing).
pub fn command(arg: &str) {
    if arg == "preview" {
        // The sequence waits between cues: its own thread, never the UI one.
        let spawned = std::thread::Builder::new().name("sfx-preview".into()).spawn(|| {
            for (gap, cue) in preview(Settings::load()) {
                std::thread::sleep(Duration::from_millis(gap));
                sound().preview(cue);
            }
        });
        if let Err(e) = spawned {
            log::warn!("sfx: preview: {e}");
        }
    } else if let Some(cue) = Cue::from_name(arg) {
        sound().preview(cue);
    } else {
        log::warn!("sfx: unknown cue {arg:?}");
    }
}

/// (ms after the previous cue, cue): typing (with key clicks), submit, the full mode's tool tick and
/// tile print, the reply.
fn preview(s: Settings) -> Vec<(u64, Cue)> {
    if s.mode == Mode::Off {
        return Vec::new();
    }
    let mut seq = Vec::new();
    if s.keys {
        seq.extend([Cue::KeyA, Cue::KeyB, Cue::KeySpace, Cue::KeyC, Cue::KeyA].map(|c| (120, c)));
    }
    seq.push((200, Cue::Submit));
    if s.mode == Mode::Full {
        seq.extend([(450, Cue::Tool), (400, Cue::TilePrint)]);
    }
    seq.push((800, Cue::Reply));
    seq
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_sound::gate::Gate;
    use std::time::Instant;

    /// A 10-tool turn as the shell emits it: the dock opens, typing, submit, the dock closes, ten tool
    /// calls that each print a tile, two permission asks, a menu, the reply 6 s later.
    fn ten_tool_turn() -> Vec<(u64, Fx)> {
        let mut ev = vec![(0, Fx::DockOpen)];
        ev.extend((0..8u64).map(|i| (100 + i * 90, if i == 4 { Fx::KeySpace } else { Fx::Key })));
        ev.extend([(1000, Fx::KeyBack), (1200, Fx::Submit), (1210, Fx::DockClose)]);
        for i in 0..10u64 {
            let t = 1500 + i * 450;
            ev.push((t, Fx::Tool));
            ev.push((t + 60, Fx::TilePrint));
            if i == 2 || i == 7 {
                ev.push((t + 120, Fx::Permission));
            }
        }
        ev.extend([(5000, Fx::MenuOpen), (5100, Fx::MenuSelect), (7200, Fx::Reply)]);
        ev
    }

    fn plays(settings: Settings) -> Vec<Cue> {
        let mut gate = Gate::new(settings, None);
        let t0 = Instant::now();
        ten_tool_turn()
            .into_iter()
            .enumerate()
            .map(|(n, (t, fx))| (t, cue(fx, n)))
            .filter(|(t, c)| gate.admit(*c, &Context::default(), t0 + Duration::from_millis(*t)))
            .map(|(_, c)| c)
            .collect()
    }

    #[test]
    fn quiet_turn_makes_at_most_three_sounds() {
        let played = plays(Settings { mode: Mode::Quiet, ..Settings::default() });
        assert!(played.len() <= 3, "{played:?}");
        assert_eq!(played, vec![Cue::Submit, Cue::Permission, Cue::Reply]);
    }

    #[test]
    fn off_makes_none_even_with_key_clicks() {
        assert!(plays(Settings { mode: Mode::Off, keys: true, ..Settings::default() }).is_empty());
    }

    #[test]
    fn key_clicks_only_when_enabled() {
        let is_key = |c: &Cue| matches!(c, Cue::KeyA | Cue::KeyB | Cue::KeyC | Cue::KeySpace | Cue::KeyBack);
        assert!(!plays(Settings::default()).iter().any(is_key));
        let with_keys = plays(Settings { keys: true, ..Settings::default() });
        assert!(with_keys.iter().filter(|c| is_key(c)).count() >= 4, "{with_keys:?}");
    }

    #[test]
    fn preview_follows_the_mode() {
        assert!(preview(Settings { mode: Mode::Off, ..Settings::default() }).is_empty());
        let quiet: Vec<Cue> = preview(Settings::default()).into_iter().map(|(_, c)| c).collect();
        assert_eq!(quiet, vec![Cue::Submit, Cue::Reply]);
        let full = preview(Settings { mode: Mode::Full, keys: true, ..Settings::default() });
        assert_eq!(full.len(), 9);
    }
}
