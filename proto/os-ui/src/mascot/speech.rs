//! The companion's speech bubble: the reply in mono text inside an outline of dots, over the dock.
//!
//! - Pace: whole words at 30 characters a second. Up to `SLACK` characters may wait unshown; past
//!   that the pace grows with the backlog (up to `MAX_CPS`), so the bubble never trails a fast stream
//!   by more than about two seconds.
//! - Size: `WIDTH` px, at most `LINES` lines; a fourth line scrolls the oldest away a whole line at a
//!   time.
//! - A long reply (more than `LIMIT` characters, or code, a list or a table) shows two lines and a
//!   key to the conversation panel, which owns long text: its newest two while it is read out, its
//!   first two once it all shows.
//! - It opens as its outline draws from the tail (`OPEN`), holds `hold` after the reply ends, then the
//!   outline un-draws back into the tail (`CLOSE`). Reduced motion: it appears and goes at once.
use std::time::Duration;

pub const CPS: f32 = 30.0;
pub const SLACK: usize = 60;
pub const MAX_CPS: f32 = 120.0;
pub const LINES: usize = 3;
pub const LIMIT: usize = 280;
/// Bubble width, inner padding, text size and line height (px), and the outline's dot pitch.
pub const WIDTH: f32 = 280.0;
pub const PAD: f32 = 14.0;
pub const TEXT: f32 = 13.0;
pub const LINE: f32 = 18.0;
pub const PITCH: f32 = 4.0;
/// A mono character's advance at `TEXT` (the OS's mono faces are 0.6 em).
pub const ADVANCE: f32 = TEXT * 0.6;
pub const OPEN: Duration = Duration::from_millis(330);
pub const CLOSE: Duration = Duration::from_millis(250);

/// Characters a line holds.
pub fn cols() -> usize {
    ((WIDTH - 2.0 * PAD) / ADVANCE).floor() as usize
}

/// The word-by-word reveal of a reply that may still be arriving.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reveal {
    shown: usize,
    budget: f32,
}

impl Reveal {
    /// Characters shown.
    pub fn shown(&self) -> usize {
        self.shown
    }

    /// The pace for a backlog of `n` characters.
    pub fn rate(n: usize) -> f32 {
        (CPS * (n as f32 / SLACK as f32).max(1.0)).min(MAX_CPS)
    }

    /// Advances `dt` seconds over `text` (all of the reply that arrived). A word shows once it is
    /// complete (followed by a space, or `ended`: nothing more will come). True when more shows.
    pub fn step(&mut self, text: &str, ended: bool, dt: f32) -> bool {
        let chars: Vec<char> = text.chars().collect();
        let n = chars.len();
        if self.shown >= n {
            self.budget = 0.0;
            return false;
        }
        self.budget += Self::rate(n - self.shown) * dt;
        let mut changed = false;
        while let Some(j) = self.next_word(&chars, ended) {
            let cost = (j - self.shown) as f32;
            if self.budget < cost {
                break;
            }
            self.budget -= cost;
            self.shown = j;
            changed = true;
        }
        changed
    }

    /// The end of the next whole word after what shows (None: it is not complete yet).
    fn next_word(&self, chars: &[char], ended: bool) -> Option<usize> {
        let n = chars.len();
        let mut i = self.shown;
        while i < n && chars[i].is_whitespace() {
            i += 1;
        }
        let mut j = i;
        while j < n && !chars[j].is_whitespace() {
            j += 1;
        }
        (j > self.shown && (j < n || ended)).then_some(j)
    }

    /// Seconds until the next word shows at the current pace (None: none can until more arrives), so
    /// a reveal draws one frame a word.
    pub fn next_in(&self, text: &str, ended: bool) -> Option<f32> {
        let chars: Vec<char> = text.chars().collect();
        let j = self.next_word(&chars, ended)?;
        let cost = (j - self.shown) as f32;
        Some(((cost - self.budget) / Self::rate(chars.len() - self.shown)).max(0.0))
    }

    /// Everything of a finished reply shows.
    pub fn done(&self, text: &str, ended: bool) -> bool {
        ended && self.shown >= text.trim_end().chars().count()
    }

    /// The text shown.
    pub fn text<'a>(&self, text: &'a str) -> &'a str {
        let end = text.char_indices().nth(self.shown).map_or(text.len(), |(i, _)| i);
        &text[..end]
    }
}

/// Too long or too structured for the bubble: it belongs in the conversation panel.
pub fn is_long(text: &str) -> bool {
    text.chars().count() > LIMIT
        || text.contains("```")
        || text.lines().any(|l| {
            let t = l.trim_start();
            t.starts_with("- ") || t.starts_with("* ") || t.starts_with('|') || t.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.len() <= 2 && n.chars().all(|c| c.is_ascii_digit()))
        })
}

/// Word-wraps `text` to `cols` characters (longer words break; line breaks are kept).
pub fn wrap(text: &str, cols: usize) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.lines() {
        let mut cur = String::new();
        for word in para.split_whitespace() {
            let mut word: Vec<char> = word.chars().collect();
            while word.len() > cols {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                out.push(word.drain(..cols).collect());
            }
            let word: String = word.into_iter().collect();
            let len = cur.chars().count();
            if len > 0 && len + 1 + word.chars().count() > cols {
                out.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(&word);
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    out
}

/// The lines the bubble shows: the last `LINES` (it scrolls by whole lines). A long reply leaves the
/// third line to a key to the panel: while it is still being read out (`revealing`) the bubble
/// follows its newest two lines, once all of it shows it holds its first two.
pub fn view(lines: &[String], long: bool, revealing: bool) -> Vec<String> {
    match (long, revealing) {
        (true, true) => lines[lines.len().saturating_sub(LINES - 1)..].to_vec(),
        (true, false) => lines.iter().take(LINES - 1).cloned().collect(),
        (false, _) => lines[lines.len().saturating_sub(LINES)..].to_vec(),
    }
}

/// How long a finished reply stays: 2.5 s and 60 ms a word, at most 8 s.
pub fn hold(text: &str) -> Duration {
    Duration::from_secs_f32((2.5 + 0.06 * text.split_whitespace().count() as f32).min(8.0))
}

/// The outline's dots for a bubble `cols` x `rows` dots (corners cut by one dot), in drawing order:
/// from the tail's join at the middle of the bottom edge, both ways round at once.
pub fn outline(cols: i32, rows: i32) -> Vec<(i32, i32)> {
    let mut ring = Vec::new();
    ring.extend((1..cols - 1).map(|x| (x, rows - 1)));
    ring.extend((1..rows - 1).rev().map(|y| (cols - 1, y)));
    ring.extend((1..cols - 1).rev().map(|x| (x, 0)));
    ring.extend((1..rows - 1).map(|y| (0, y)));
    let n = ring.len();
    // The ring starts at x = 1: the join under the tail (x = cols / 2 - 1) is index cols / 2 - 2.
    let start = (cols / 2 - 2).max(0) as usize;
    let mut out = vec![ring[start]];
    for k in 1..=n / 2 {
        out.push(ring[(start + k) % n]);
        if out.len() < n {
            out.push(ring[(start + n - k) % n]);
        }
    }
    out.truncate(n);
    out
}

/// The tail: dots from the middle of the bottom edge down to the companion (relative to the bubble's
/// grid; the last one is the agent's colour).
pub fn tail(cols: i32, rows: i32) -> [(i32, i32); 3] {
    let x = cols / 2 - 1;
    [(x, rows), (x, rows + 1), (x, rows + 2)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `chunks` (ms, text) and steps at 10 ms; returns when each word showed.
    fn run(chunks: &[(u64, &str)], end_at: u64) -> Vec<(u64, usize)> {
        let mut r = Reveal::default();
        let mut out = Vec::new();
        let mut text = String::new();
        let full: String = chunks.iter().map(|c| c.1).collect();
        for t in (0..20_000).step_by(10) {
            for (at, c) in chunks {
                if *at == t {
                    text.push_str(c);
                }
            }
            if r.step(&text, t >= end_at, 0.01) {
                out.push((t, r.shown()));
            }
            if r.done(&full, t >= end_at) {
                break;
            }
        }
        out
    }

    #[test]
    fn medium_pace_word_by_word() {
        // All there at once, under the slack: 30 chars/s, whole words.
        let text = "one two three four five six seven";
        let steps = run(&[(0, text)], 0);
        assert_eq!(steps.first().unwrap().1, 3);
        let (t, n) = *steps.last().unwrap();
        assert_eq!(n, text.chars().count());
        let secs = t as f32 / 1000.0;
        assert!((secs - text.chars().count() as f32 / CPS).abs() < 0.1, "{secs}");
        // Only whole words: every stop is before a space or at the end.
        for (_, n) in &steps {
            assert!(*n == text.len() || text.as_bytes()[*n] == b' ');
        }
    }

    #[test]
    fn a_fast_stream_is_caught_up() {
        // 600 characters at once: the pace rises with the backlog and never trails by more than ~2 s
        // per bubble's worth; it all shows well under 600/30 = 20 s.
        let text = "word ".repeat(120);
        let steps = run(&[(0, &text)], 0);
        let (t, _) = *steps.last().unwrap();
        assert!(t < 9_000, "{t}");
        assert_eq!(Reveal::rate(10), CPS);
        assert_eq!(Reveal::rate(120), 60.0);
        assert_eq!(Reveal::rate(10_000), MAX_CPS);
    }

    #[test]
    fn an_unfinished_word_waits_for_the_stream() {
        let mut r = Reveal::default();
        r.step("Merha", false, 5.0);
        assert_eq!(r.shown(), 0);
        r.step("Merhaba ", false, 5.0);
        assert_eq!(r.text("Merhaba dünya"), "Merhaba");
        r.step("Merhaba dünya", true, 5.0);
        assert!(r.done("Merhaba dünya", true));
        assert_eq!(r.text("Merhaba dünya"), "Merhaba dünya");
        let r = Reveal::default();
        assert_eq!(r.next_in("Merha", false), None);
        assert!((r.next_in("Merhaba dünya", false).unwrap() - 7.0 / CPS).abs() < 1e-4);
    }

    #[test]
    fn long_replies_go_to_the_panel() {
        assert!(!is_long("Masaüstündeki üç ekran görüntüsünü Resimler klasörüne taşıdım."));
        assert!(is_long(&"a ".repeat(141)));
        assert!(!is_long(&"a ".repeat(140)));
        assert!(is_long("Here:\n```\nls\n```"));
        assert!(is_long("Steps:\n- one\n- two"));
        assert!(is_long("Steps:\n1. one\n2. two"));
        assert!(!is_long("It is 3. Then 4."));
        let lines = wrap(&"kelime ".repeat(40), cols());
        assert_eq!(view(&lines, true, false), lines[..2].to_vec());
        assert_eq!(view(&lines, false, false), lines[lines.len() - 3..].to_vec());
        // While a long reply is still read out, the bubble follows its newest lines.
        assert_eq!(view(&lines, true, true), lines[lines.len() - 2..].to_vec());
        assert_eq!(view(&lines[..1], true, true), lines[..1].to_vec());
    }

    #[test]
    fn wraps_to_the_bubble() {
        assert_eq!(cols(), 32);
        let lines = wrap("Masaüstündeki üç ekran görüntüsünü Resimler klasörüne taşıdım.", 32);
        assert_eq!(lines, vec!["Masaüstündeki üç ekran", "görüntüsünü Resimler klasörüne", "taşıdım."]);
        assert!(lines.iter().all(|l| l.chars().count() <= 32));
        assert_eq!(wrap(&"x".repeat(70), 32).len(), 3);
    }

    #[test]
    fn outline_draws_from_the_tail_both_ways() {
        let o = outline(10, 5);
        assert_eq!(o.len(), 2 * 8 + 2 * 3);
        assert_eq!(o[0], (4, 4));
        assert_eq!((o[1], o[2]), ((5, 4), (3, 4)));
        let mut sorted = o.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), o.len());
        assert!(!o.contains(&(0, 0)) && !o.contains(&(9, 4)));
        assert!((hold("a b c").as_secs_f32() - 2.68).abs() < 1e-3);
        assert_eq!(hold(&"a ".repeat(500)), Duration::from_secs(8));
    }
}
