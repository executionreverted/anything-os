//! The built-in `media` data source: what an MPRIS player (Spotify, mpv, a browser...) is playing.
//! Source: {"media": true, "player": "spotify"} (`player` optional).
//!
//! Without `player` it reads every player in one `playerctl -a metadata --format` call and follows
//! the one that matters: a playing player first, else the paused one whose state changed last, else
//! a stopped one. A bare `playerctl metadata` would take playerctl's first player instead, so a
//! paused Spotify or an idle browser tab hid the YouTube video that was playing. Media keys that run
//! a bare `playerctl` (tile buttons) are sent to the same player: see [`active_player`].
//!
//! It yields:
//!   {"status": "playing|paused|stopped|none", "playing": bool, "title", "artist", "album",
//!    "art": "https://… | file://… | ''", "position": s, "length": s, "timed": bool, "progress": 0..100,
//!    "elapsed": "1:24", "total": "3:20", "time": "1:24 / 3:20" (empty without a length), "player": "firefox",
//!    "instance": "firefox.instance_1_23", "state": "PLAYING" (localized), "toggle": "Pause|Play" (localized
//!    label for a play-pause key)}
//! A browser's page title loses its " - YouTube" suffix; with no artist the channel (album artist) or
//! the site stands in. A live stream has no length: `timed` is false and time and progress are empty,
//! so a tile hides its position line and keeps the title.
//! With no player running, status is "none" and title is the localized "Nothing playing"; that is
//! the tile's empty state, not an error.
use crate::i18n;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(3);
/// Fields joined by the ASCII unit separator, which never appears in titles; one line per player.
const SEP: char = '\u{1f}';
const FORMAT: &str = "{{status}}\u{1f}{{xesam:title}}\u{1f}{{xesam:artist}}\u{1f}{{xesam:album}}\u{1f}{{mpris:artUrl}}\u{1f}{{position}}\u{1f}{{mpris:length}}\u{1f}{{playerName}}\u{1f}{{playerInstance}}\u{1f}{{xesam:albumArtist}}\u{1f}{{xesam:url}}";

/// Site names browsers append to a page title.
const SITE_SUFFIXES: &[&str] = &[" - YouTube Music", " - YouTube", " – YouTube", " | YouTube"];

fn player_ok(p: &str) -> bool {
    !p.is_empty() && p.len() <= 64 && !p.starts_with('-') && p.chars().all(|c| c.is_ascii_alphanumeric() || "._-,%".contains(c))
}

/// One player's line of FORMAT, split.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    status: String,
    fields: Vec<String>,
}

impl Line {
    fn parse(line: &str) -> Option<Line> {
        let fields: Vec<String> = line.split(SEP).map(|s| s.trim().to_string()).collect();
        let status = fields.first()?.to_lowercase();
        (!status.is_empty()).then_some(Line { status, fields })
    }

    fn get(&self, i: usize) -> &str {
        self.fields.get(i).map_or("", String::as_str)
    }

    fn instance(&self) -> &str {
        match self.get(8) {
            "" => self.get(7),
            i => i,
        }
    }

    /// Playing before paused before stopped; a paused or stopped player without a title after both.
    fn rank(&self) -> u8 {
        let titled = !self.get(1).is_empty();
        match self.status.as_str() {
            "playing" => 0,
            "paused" if titled => 1,
            "stopped" if titled => 2,
            _ => 3,
        }
    }
}

/// When each player's status last changed, as seen by the polls (the tile polls every second).
static SEEN: Mutex<Option<HashMap<String, (String, Instant)>>> = Mutex::new(None);

/// Notes each player's status and returns, per line, when its status last changed.
fn changes(lines: &[Line], now: Instant) -> Vec<Instant> {
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let map = seen.get_or_insert_with(HashMap::new);
    map.retain(|k, _| lines.iter().any(|l| l.instance() == k));
    lines
        .iter()
        .map(|l| {
            let entry = map.entry(l.instance().to_string()).or_insert_with(|| (l.status.clone(), now));
            if entry.0 != l.status {
                *entry = (l.status.clone(), now);
            }
            entry.1
        })
        .collect()
}

/// The player that matters: playing first, then the most recently changed paused one, then the
/// rest; ties keep playerctl's order.
fn pick(lines: &[Line], changed: &[Instant]) -> Option<usize> {
    (0..lines.len()).min_by_key(|&i| (lines[i].rank(), std::cmp::Reverse(changed[i]), i))
}

/// Every player's line (`player`: only that one). Ok(empty) when there is no player.
fn read(player: Option<&str>) -> Result<Vec<Line>, String> {
    let mut cmd = std::process::Command::new("playerctl");
    match player {
        Some(p) if !player_ok(p) => return Err(format!("bad player name {p:?}")),
        Some(p) => cmd.args(["-p", p]),
        None => cmd.arg("-a"),
    };
    cmd.args(["metadata", "--format", FORMAT]);
    match crate::actions::run_capture(cmd, TIMEOUT) {
        Ok((ok, out, err)) => {
            let lines: Vec<Line> = String::from_utf8_lossy(&out).lines().filter_map(Line::parse).collect();
            // With -a a player that cannot answer fails the run while the others printed their lines.
            if !lines.is_empty() || ok || err.contains("No player") {
                Ok(lines)
            } else {
                Err(err)
            }
        }
        Err(why) if why.contains("No such file") || why.contains("not found") => Err("playerctl is not installed".into()),
        Err(why) => Err(why),
    }
}

/// Runs playerctl (off the UI thread: data sources fetch on their own threads).
pub fn now_playing(player: Option<&str>) -> Result<Value, String> {
    let lines = read(player)?;
    let changed = changes(&lines, Instant::now());
    // A paused or stopped player with no track is no more than no player.
    Ok(pick(&lines, &changed).filter(|&i| lines[i].rank() < 3).map_or_else(nothing, |i| shape(&lines[i])))
}

/// The instance a bare `playerctl` command should go to: the one the media tile shows. None when
/// no player runs (playerctl then reports that itself).
pub fn active_player() -> Option<String> {
    let lines = read(None).ok()?;
    let changed = changes(&lines, Instant::now());
    pick(&lines, &changed).map(|i| lines[i].instance().to_string()).filter(|p| player_ok(p))
}

/// A tile key's `playerctl` argv aimed at `player` when it names none (no -p, -i or -a).
pub fn aim(argv: &[String], player: Option<String>) -> Vec<String> {
    let names_one = argv.iter().skip(1).any(|a| {
        matches!(a.as_str(), "-p" | "--player" | "-i" | "--ignore-player" | "-a" | "--all-players") || a.starts_with("--player=") || a.starts_with("--ignore-player=")
    });
    match player {
        Some(p) if argv.first().is_some_and(|a| a == "playerctl") && !names_one => {
            let mut out = vec![argv[0].clone(), "-p".to_string(), p];
            out.extend(argv[1..].iter().cloned());
            out
        }
        _ => argv.to_vec(),
    }
}

/// m:ss, or h:mm:ss past an hour.
fn clock(secs: u64) -> String {
    match secs {
        s if s >= 3600 => format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
        s => format!("{}:{:02}", s / 60, s % 60),
    }
}

fn label(status: &str) -> &'static str {
    match status {
        "playing" => i18n::t("media_playing"),
        "paused" => i18n::t("media_paused"),
        "stopped" => i18n::t("media_stopped"),
        _ => i18n::t("media_nothing"),
    }
}

/// A browser tab's title without the site's suffix (and YouTube's "(3) " unread count before it).
fn clean_title(title: &str) -> String {
    let t = title.trim();
    match SITE_SUFFIXES.iter().find_map(|s| t.strip_suffix(s)) {
        Some(rest) => {
            let rest = rest.trim();
            let unread = rest.strip_prefix('(').and_then(|r| r.split_once(") ")).filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            unread.map_or(rest, |(_, r)| r.trim()).to_string()
        }
        None => t.to_string(),
    }
}

/// The site of a web page (`xesam:url`), without "www.": what stands in for a missing artist.
fn site(url: &str) -> String {
    let Some(rest) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else { return String::new() };
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or("");
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

/// The empty state: no player.
fn nothing() -> Value {
    json!({
        "status": "none", "playing": false, "title": i18n::t("media_nothing"), "artist": "", "album": "", "art": "",
        "position": 0, "length": 0, "timed": false, "progress": 0, "elapsed": "", "total": "", "time": "", "player": "",
        "instance": "", "state": label("none"), "toggle": i18n::t("media_play"),
    })
}

/// One line of playerctl output in FORMAT (the tests feed it whole lines).
#[cfg(test)]
fn parse(line: &str) -> Value {
    Line::parse(line).map_or_else(nothing, |l| shape(&l))
}

fn shape(l: &Line) -> Value {
    let status = l.status.as_str();
    let micros = |i: usize| l.get(i).parse::<f64>().map_or(0, |v| (v / 1_000_000.0).max(0.0) as u64);
    let (position, length) = (micros(5), micros(6));
    let timed = length > 0;
    let progress = if timed { (position * 100 / length).min(100) } else { 0 };
    let playing = status == "playing";
    let title = match clean_title(l.get(1)) {
        t if t.is_empty() && status == "stopped" => i18n::t("media_nothing").to_string(),
        t => t,
    };
    let artist = [l.get(2).to_string(), l.get(9).to_string(), site(l.get(10))].into_iter().find(|a| !a.is_empty()).unwrap_or_default();
    json!({
        "status": status, "playing": playing, "title": title, "artist": artist, "album": l.get(3), "art": l.get(4),
        "position": position, "length": length, "timed": timed, "progress": progress,
        "elapsed": if timed { clock(position) } else { String::new() }, "total": if timed { clock(length) } else { String::new() },
        "time": if timed { format!("{} / {}", clock(position), clock(length)) } else { String::new() },
        "player": l.get(7), "instance": l.instance(), "state": label(status),
        "toggle": if playing { i18n::t("media_pause") } else { i18n::t("media_play") },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(f: &[&str]) -> String {
        f.join("\u{1f}")
    }

    fn lines(all: &[&[&str]]) -> Vec<Line> {
        all.iter().filter_map(|f| Line::parse(&line(f))).collect()
    }

    #[test]
    fn parses_a_playing_track() {
        let v = parse(&line(&["Playing", "Song", "Band", "Album", "https://i.scdn.co/image/ab", "84000000", "200000000", "spotify", "spotify"]));
        assert_eq!(v["status"], "playing");
        assert_eq!(v["playing"], true);
        assert_eq!(v["title"], "Song");
        assert_eq!(v["art"], "https://i.scdn.co/image/ab");
        assert_eq!(v["position"], 84);
        assert_eq!(v["length"], 200);
        assert_eq!(v["timed"], true);
        assert_eq!(v["progress"], 42);
        assert_eq!(v["elapsed"], "1:24");
        assert_eq!(v["total"], "3:20");
        assert_eq!(v["time"], "1:24 / 3:20");
        assert_eq!(v["player"], "spotify");
        assert_eq!(v["instance"], "spotify");
    }

    #[test]
    fn empty_and_odd_output() {
        assert_eq!(parse("")["status"], "none");
        assert_eq!(parse("")["timed"], false);
        let v = parse(&line(&["Paused", "", "", "", "", "", "", "mpv"]));
        assert_eq!(v["status"], "paused");
        assert_eq!(v["progress"], 0);
        assert_eq!(v["total"], "");
        assert_eq!(v["instance"], "mpv");
        assert_eq!(clock(3725), "1:02:05");
        assert!(!player_ok("-x") && player_ok("spotify") && player_ok("chromium.instance123") && player_ok("firefox.instance_1_80"));
    }

    #[test]
    fn a_youtube_tab_reads_as_a_track() {
        // Firefox without a media session: the page title, no artist, no length (a live stream).
        let v = parse(&line(&[
            "Playing", "(3) Deep Focus Music Mix - YouTube", "", "", "file:///tmp/firefox-mpris/1.png", "61000000", "", "firefox",
            "firefox.instance_1_80", "", "https://www.youtube.com/watch?v=abc",
        ]));
        assert_eq!(v["title"], "Deep Focus Music Mix");
        assert_eq!(v["artist"], "youtube.com");
        assert_eq!(v["timed"], false);
        assert_eq!(v["time"], "");
        assert_eq!(v["elapsed"], "");
        assert_eq!(v["progress"], 0);
        assert_eq!(v["instance"], "firefox.instance_1_80");
        // The channel, when the player gives it as the album artist.
        let v = parse(&line(&["Playing", "Lofi Beats - YouTube", "", "", "", "0", "0", "chromium", "chromium.instance9", "Lofi Girl", ""]));
        assert_eq!(v["title"], "Lofi Beats");
        assert_eq!(v["artist"], "Lofi Girl");
    }

    #[test]
    fn title_cleanup_keeps_ordinary_titles() {
        assert_eq!(clean_title("So What"), "So What");
        assert_eq!(clean_title("(Live) So What"), "(Live) So What");
        assert_eq!(clean_title("(12) Mix - YouTube Music"), "Mix");
        assert_eq!(clean_title("Talk – YouTube"), "Talk");
        assert_eq!(clean_title("YouTube"), "YouTube");
        assert_eq!(site("https://www.youtube.com/watch?v=1"), "youtube.com");
        assert_eq!(site("file:///home/a.mp3"), "");
    }

    #[test]
    fn the_playing_player_wins() {
        let t0 = Instant::now();
        let later = t0 + Duration::from_secs(5);
        // Spotify paused first in playerctl's order, the browser playing after it.
        let ls = lines(&[
            &["Paused", "Song", "Band", "", "", "0", "200000000", "spotify", "spotify"],
            &["Playing", "Video - YouTube", "", "", "", "0", "", "firefox", "firefox.instance_1_2"],
        ]);
        assert_eq!(pick(&ls, &[later, t0]), Some(1));
        // Two paused: the one that changed last; untitled and stopped players come after both.
        let ls = lines(&[
            &["Stopped", "", "", "", "", "", "", "chromium", "chromium.instance3"],
            &["Paused", "Old", "", "", "", "", "", "mpv", "mpv"],
            &["Paused", "New", "", "", "", "", "", "spotify", "spotify"],
        ]);
        assert_eq!(pick(&ls, &[later, t0, later]), Some(2));
        assert_eq!(pick(&ls, &[later, later, t0]), Some(1));
        // Ties keep playerctl's order; no player, no pick.
        assert_eq!(pick(&ls, &[t0, t0, t0]), Some(1));
        assert_eq!(pick(&[], &[]), None);
    }

    #[test]
    fn status_changes_are_remembered_per_player() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(3);
        let a = lines(&[&["Paused", "A", "", "", "", "", "", "x", "x.test1"], &["Paused", "B", "", "", "", "", "", "y", "y.test1"]]);
        assert_eq!(changes(&a, t0), vec![t0, t0]);
        // y was playing and is paused again: it changed last, so it is the one to show.
        let b = lines(&[&["Paused", "A", "", "", "", "", "", "x", "x.test1"], &["Playing", "B", "", "", "", "", "", "y", "y.test1"]]);
        assert_eq!(changes(&b, t1), vec![t0, t1]);
        let t2 = t1 + Duration::from_secs(3);
        assert_eq!(changes(&a, t2), vec![t0, t2]);
        assert_eq!(pick(&a, &changes(&a, t2)), Some(1));
    }

    #[test]
    fn bare_media_keys_follow_the_active_player() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let p = || Some("firefox.instance_1_2".to_string());
        assert_eq!(aim(&v(&["playerctl", "play-pause"]), p()), v(&["playerctl", "-p", "firefox.instance_1_2", "play-pause"]));
        assert_eq!(aim(&v(&["playerctl", "-p", "spotify", "next"]), p()), v(&["playerctl", "-p", "spotify", "next"]));
        assert_eq!(aim(&v(&["playerctl", "--player=mpv", "next"]), p()), v(&["playerctl", "--player=mpv", "next"]));
        assert_eq!(aim(&v(&["playerctl", "-a", "pause"]), p()), v(&["playerctl", "-a", "pause"]));
        assert_eq!(aim(&v(&["playerctl", "next"]), None), v(&["playerctl", "next"]));
        assert_eq!(aim(&v(&["wpctl", "set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]), p()), v(&["wpctl", "set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]));
    }
}
