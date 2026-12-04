//! Focus spans from Hyprland's event socket (`.socket2.sock`): which window had the focus, on which
//! workspace, from when to when. `activewindow>>CLASS,TITLE` names the focused window (an empty class:
//! none), `activewindowv2>>ADDR` its address, `windowtitlev2>>ADDR,TITLE` a title change (counted when it
//! is the focused window's), `workspacev2>>ID,NAME` the workspace. A span shorter than MIN_SPAN (a window
//! passed over, a title that flickered) is dropped; one longer than MAX_SPAN (the user left without an
//! idle signal) is cut there. While the user is away (idle, locked) no span runs.
use crate::Entry;

pub const MIN_SPAN: i64 = 3;
pub const MAX_SPAN: i64 = 4 * 3600;

/// One event that matters to the tracker.
#[derive(Clone, Debug, PartialEq)]
pub enum Hypr {
    Active { class: String, title: String },
    ActiveAddr(String),
    Title { addr: String, title: String },
    Workspace(i64),
}

pub fn parse(line: &str) -> Option<Hypr> {
    let (name, data) = line.split_once(">>")?;
    match name {
        "activewindow" => {
            let (class, title) = data.split_once(',').unwrap_or((data, ""));
            Some(Hypr::Active { class: class.to_string(), title: title.to_string() })
        }
        "activewindowv2" => Some(Hypr::ActiveAddr(addr(data))),
        "windowtitlev2" => {
            let (a, title) = data.split_once(',')?;
            Some(Hypr::Title { addr: addr(a), title: title.to_string() })
        }
        "workspacev2" => data.split(',').next()?.trim().parse().ok().map(Hypr::Workspace),
        _ => None,
    }
}

fn addr(s: &str) -> String {
    s.trim().trim_start_matches("0x").to_ascii_lowercase()
}

#[derive(Clone, Debug, PartialEq)]
struct Span {
    class: String,
    title: String,
    ws: i64,
    since: i64,
}

#[derive(Default)]
pub struct Tracker {
    class: String,
    title: String,
    addr: String,
    ws: i64,
    away: bool,
    cur: Option<Span>,
}

impl Tracker {
    /// Feeds one event at `now`; returns the span it closed, if one is worth keeping.
    pub fn event(&mut self, ev: Hypr, now: i64) -> Option<Entry> {
        match ev {
            Hypr::Active { class, title } => {
                self.class = class;
                self.title = title;
            }
            Hypr::ActiveAddr(a) => {
                self.addr = a;
                return None;
            }
            Hypr::Title { addr, title } => {
                if addr != self.addr || self.addr.is_empty() || title == self.title {
                    return None;
                }
                self.title = title;
            }
            Hypr::Workspace(id) => {
                self.ws = id;
                return None;
            }
        }
        self.switch(now)
    }

    /// The user went away (idle, locked) or came back.
    pub fn away(&mut self, away: bool, now: i64) -> Option<Entry> {
        self.away = away;
        self.switch(now)
    }

    /// The span that runs now, closed at `now` (for a final write); the tracker keeps running it.
    pub fn open_span(&self, now: i64) -> Option<Entry> {
        self.cur.as_ref().and_then(|s| close(s, now))
    }

    fn switch(&mut self, now: i64) -> Option<Entry> {
        let want = (!self.away && !self.class.is_empty()).then(|| (self.class.clone(), self.title.clone()));
        if let (Some(cur), Some((class, title))) = (&self.cur, &want) {
            if cur.class == *class && cur.title == *title {
                return None;
            }
        }
        let closed = self.cur.take().and_then(|s| close(&s, now));
        self.cur = want.map(|(class, title)| Span { class, title, ws: self.ws, since: now });
        closed
    }
}

fn close(s: &Span, now: i64) -> Option<Entry> {
    let dur = (now - s.since).min(MAX_SPAN);
    (dur >= MIN_SPAN).then(|| Entry::app(s.since, dur as u32, &s.class, &s.title, s.ws))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events() {
        assert_eq!(parse("activewindow>>firefox,Docs, notes — Firefox"), Some(Hypr::Active { class: "firefox".into(), title: "Docs, notes — Firefox".into() }));
        assert_eq!(parse("activewindow>>,"), Some(Hypr::Active { class: "".into(), title: "".into() }));
        assert_eq!(parse("activewindowv2>>55D0"), Some(Hypr::ActiveAddr("55d0".into())));
        assert_eq!(parse("windowtitlev2>>0x55d0,vim a.rs"), Some(Hypr::Title { addr: "55d0".into(), title: "vim a.rs".into() }));
        assert_eq!(parse("workspacev2>>3,fun"), Some(Hypr::Workspace(3)));
        assert_eq!(parse("openwindow>>55d0,1,foot,foot"), None);
        assert_eq!(parse("garbage"), None);
    }

    fn active(t: &mut Tracker, class: &str, title: &str, addr: &str, now: i64) -> Option<Entry> {
        t.event(Hypr::ActiveAddr(addr.into()), now);
        t.event(Hypr::Active { class: class.into(), title: title.into() }, now)
    }

    #[test]
    fn spans_follow_focus_titles_and_workspaces() {
        let mut t = Tracker::default();
        t.event(Hypr::Workspace(2), 0);
        assert_eq!(active(&mut t, "foot", "zsh", "a1", 100), None);
        let e = active(&mut t, "firefox", "Rust docs", "b2", 160).unwrap();
        assert_eq!((e.t, e.dur, e.app.as_str(), e.title.as_str(), e.ws), (100, 60, "foot", "zsh", 2));
        assert_eq!(t.event(Hypr::Title { addr: "a1".into(), title: "other".into() }, 170), None, "a background window's title");
        let e = t.event(Hypr::Title { addr: "b2".into(), title: "crates.io".into() }, 200).unwrap();
        assert_eq!((e.title.as_str(), e.dur), ("Rust docs", 40));
        assert_eq!(t.event(Hypr::Title { addr: "b2".into(), title: "crates.io".into() }, 210), None, "the same title again");
        let e = active(&mut t, "", "", "", 260).unwrap();
        assert_eq!((e.title.as_str(), e.dur), ("crates.io", 60), "an empty workspace ends the span");
        assert_eq!(active(&mut t, "foot", "x", "c3", 300), None);
    }

    #[test]
    fn short_and_long_spans() {
        let mut t = Tracker::default();
        active(&mut t, "foot", "a", "1", 0);
        assert_eq!(active(&mut t, "foot", "b", "1", 2), None, "a flicker under MIN_SPAN is dropped");
        let e = active(&mut t, "mpv", "film", "2", 2 + MAX_SPAN + 500).unwrap();
        assert_eq!((e.title.as_str(), e.dur as i64), ("b", MAX_SPAN));
        assert_eq!(t.open_span(2 + MAX_SPAN + 600).map(|e| e.dur), Some(100));
    }

    #[test]
    fn away_pauses_the_span() {
        let mut t = Tracker::default();
        active(&mut t, "foot", "zsh", "1", 0);
        assert_eq!(t.away(true, 50).map(|e| e.dur), Some(50));
        assert_eq!(active(&mut t, "firefox", "x", "2", 60), None, "nothing runs while away");
        assert_eq!(t.away(false, 1000), None);
        assert_eq!(active(&mut t, "foot", "zsh", "1", 1030).map(|e| (e.app, e.t, e.dur)), Some(("firefox".into(), 1000, 30)), "the window focused when the user came back");
    }
}
