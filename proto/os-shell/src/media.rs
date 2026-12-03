//! The built-in `media` data source: what an MPRIS player (Spotify, mpv, a browser...) is playing,
//! read with one `playerctl metadata --format` call. Source: {"media": true, "player": "spotify"}
//! (`player` optional: without it playerctl picks the first player).
//!
//! It yields:
//!   {"status": "playing|paused|stopped|none", "playing": bool, "title", "artist", "album",
//!    "art": "https://… | file://… | ''", "position": s, "length": s, "progress": 0..100,
//!    "elapsed": "1:24", "total": "3:20", "time": "1:24 / 3:20" (empty without a length), "player": "spotify",
//!    "state": "PLAYING" (localized), "toggle": "Pause|Play" (localized label for a play-pause key)}
//! With no player running, status is "none" and title is the localized "Nothing playing"; that is
//! the tile's empty state, not an error.
use crate::i18n;
use serde_json::{json, Value};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(3);
/// Fields joined by the ASCII unit separator, which never appears in titles.
const SEP: char = '\u{1f}';
const FORMAT: &str =
    "{{status}}\u{1f}{{xesam:title}}\u{1f}{{xesam:artist}}\u{1f}{{xesam:album}}\u{1f}{{mpris:artUrl}}\u{1f}{{position}}\u{1f}{{mpris:length}}\u{1f}{{playerName}}";

fn player_ok(p: &str) -> bool {
    !p.is_empty() && p.len() <= 64 && !p.starts_with('-') && p.chars().all(|c| c.is_ascii_alphanumeric() || "._-,%".contains(c))
}

/// Runs playerctl (off the UI thread: data sources fetch on their own threads).
pub fn now_playing(player: Option<&str>) -> Result<Value, String> {
    let mut cmd = std::process::Command::new("playerctl");
    if let Some(p) = player {
        if !player_ok(p) {
            return Err(format!("bad player name {p:?}"));
        }
        cmd.args(["-p", p]);
    }
    cmd.args(["metadata", "--format", FORMAT]);
    match crate::actions::run_with_timeout(cmd, TIMEOUT) {
        Ok(out) => Ok(parse(String::from_utf8_lossy(&out).trim_end_matches('\n'))),
        Err(why) if why.contains("No player") || why.contains("No players") => Ok(nothing()),
        Err(why) if why.contains("No such file") || why.contains("not found") => Err("playerctl is not installed".into()),
        Err(why) => Err(why),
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

/// The empty state: no player.
fn nothing() -> Value {
    json!({
        "status": "none", "playing": false, "title": i18n::t("media_nothing"), "artist": "", "album": "", "art": "",
        "position": 0, "length": 0, "progress": 0, "elapsed": "", "total": "", "time": "", "player": "",
        "state": label("none"), "toggle": i18n::t("media_play"),
    })
}

/// One line of playerctl output in FORMAT.
fn parse(line: &str) -> Value {
    let f: Vec<&str> = line.split(SEP).collect();
    let get = |i: usize| f.get(i).map_or("", |s| s.trim());
    let status = get(0).to_lowercase();
    if status.is_empty() {
        return nothing();
    }
    let micros = |i: usize| get(i).parse::<f64>().map_or(0, |v| (v / 1_000_000.0).max(0.0) as u64);
    let (position, length) = (micros(5), micros(6));
    let progress = if length > 0 { (position * 100 / length).min(100) } else { 0 };
    let playing = status == "playing";
    let title = match get(1) {
        "" if status == "stopped" => i18n::t("media_nothing"),
        t => t,
    };
    json!({
        "status": status, "playing": playing, "title": title, "artist": get(2), "album": get(3), "art": get(4),
        "position": position, "length": length, "progress": progress,
        "elapsed": clock(position), "total": if length > 0 { clock(length) } else { String::new() },
        "time": if length > 0 { format!("{} / {}", clock(position), clock(length)) } else { String::new() },
        "player": get(7), "state": label(&status),
        "toggle": if playing { i18n::t("media_pause") } else { i18n::t("media_play") },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_playing_track() {
        let line = ["Playing", "Song", "Band", "Album", "https://i.scdn.co/image/ab", "84000000", "200000000", "spotify"].join("\u{1f}");
        let v = parse(&line);
        assert_eq!(v["status"], "playing");
        assert_eq!(v["playing"], true);
        assert_eq!(v["title"], "Song");
        assert_eq!(v["art"], "https://i.scdn.co/image/ab");
        assert_eq!(v["position"], 84);
        assert_eq!(v["length"], 200);
        assert_eq!(v["progress"], 42);
        assert_eq!(v["elapsed"], "1:24");
        assert_eq!(v["total"], "3:20");
        assert_eq!(v["time"], "1:24 / 3:20");
        assert_eq!(v["player"], "spotify");
    }

    #[test]
    fn empty_and_odd_output() {
        assert_eq!(parse("")["status"], "none");
        let v = parse(&["Paused", "", "", "", "", "", "", "mpv"].join("\u{1f}"));
        assert_eq!(v["status"], "paused");
        assert_eq!(v["progress"], 0);
        assert_eq!(v["total"], "");
        assert_eq!(clock(3725), "1:02:05");
        assert!(!player_ok("-x") && player_ok("spotify") && player_ok("chromium.instance123"));
    }
}
