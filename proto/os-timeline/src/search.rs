//! Timeline search: a query in plain words ("the pdf I had open tuesday afternoon", "dün akşam
//! bildirimler") becomes a time range, a kind, a file extension and search terms (`Query::parse`); the
//! entries in the range are ranked with BM25 over their title, app and file name, a little weight for
//! time spent, and repeats of one thing on one day are folded into one hit. A query with no terms lists
//! the range in order (what happened then). `Index` keeps the day files in memory and re-reads one only
//! when it changed.
use crate::{day_of, day_start, days, read_day, Entry, Kind};
use chrono::{DateTime, Datelike, Duration, Local, NaiveTime, TimeZone, Timelike};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What a query asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub from: i64,
    pub to: i64,
    pub terms: Vec<String>,
    pub kind: Option<Kind>,
    /// A file extension the user named ("pdf").
    pub ext: Option<String>,
    /// The query named a time (the range is not just "the whole history").
    pub timed: bool,
}

const EXTS: &[&str] = &[
    "pdf", "doc", "docx", "odt", "txt", "md", "rtf", "xls", "xlsx", "ods", "csv", "ppt", "pptx", "odp", "png", "jpg", "jpeg", "gif", "webp", "svg", "mp3", "flac",
    "wav", "mp4", "mkv", "webm", "mov", "zip", "tar", "gz", "iso", "rs", "py", "js", "ts", "html", "json", "toml", "yaml", "epub",
];

/// Words that carry no meaning here (folded; English and Turkish).
const STOP: &[&str] = &[
    "the", "a", "an", "and", "or", "of", "to", "in", "on", "at", "for", "with", "is", "are", "was", "were", "be", "it", "this", "that", "my", "me", "i", "you",
    "we", "from", "by", "as", "do", "does", "did", "doing", "had", "have", "has", "open", "opened", "opening", "what", "when", "where", "which", "who", "how",
    "about", "around", "during", "while", "looked", "look", "looking", "saw", "see", "seen", "working", "worked", "used", "using", "show", "find", "some",
    "any", "all", "there", "then", "time", "one", "thing", "ve", "veya", "bir", "bu", "su", "da", "de", "ile", "icin", "ne", "ben", "acik", "actigim",
    "baktigim", "yaptigim", "yapiyordum", "sirasinda", "iken", "zaman", "hangi", "neydi", "o", "goster", "bul",
];

const WEEKDAYS: &[(&[&str], chrono::Weekday)] = &[
    (&["monday", "mon", "pazartesi", "pzt"], chrono::Weekday::Mon),
    (&["tuesday", "tue", "tues", "sali"], chrono::Weekday::Tue),
    (&["wednesday", "wed", "carsamba", "crs"], chrono::Weekday::Wed),
    (&["thursday", "thu", "thurs", "persembe", "prs"], chrono::Weekday::Thu),
    (&["friday", "fri", "cuma"], chrono::Weekday::Fri),
    (&["saturday", "sat", "cumartesi", "cmt"], chrono::Weekday::Sat),
    (&["sunday", "sun", "pazar"], chrono::Weekday::Sun),
];

/// Parts of a day: words and hours [start, end).
const PARTS: &[(&[&str], u32, u32)] = &[
    (&["morning", "sabah", "sabahi"], 5, 12),
    (&["noon", "lunch", "ogle", "oglen", "ogleyin"], 11, 14),
    (&["afternoon", "ogleden"], 12, 18),
    (&["evening", "aksam", "aksami", "tonight"], 17, 23),
    (&["night", "gece"], 20, 24),
];

fn kind_word(w: &str) -> Option<Kind> {
    Some(match w {
        "file" | "files" | "document" | "documents" | "dosya" | "dosyalar" | "belge" | "belgeler" => Kind::File,
        "app" | "apps" | "window" | "windows" | "uygulama" | "pencere" => Kind::App,
        "agent" | "ajan" | "assistant" => Kind::Agent,
        "notification" | "notifications" | "notice" | "notices" | "bildirim" | "bildirimler" => Kind::Notice,
        _ => return None,
    })
}

/// Lowercase with Turkish letters and accents folded to ASCII.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            'ı' | 'î' | 'ï' | 'í' | 'ì' => Some('i'),
            'ş' => Some('s'),
            'ğ' => Some('g'),
            'ü' | 'û' | 'ú' | 'ù' => Some('u'),
            'ö' | 'ô' | 'ó' | 'ò' => Some('o'),
            'ç' => Some('c'),
            'â' | 'á' | 'à' | 'ä' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' => Some('e'),
            '\u{307}' => None,
            c => Some(c),
        })
        .collect()
}

/// The words of a text, folded, split on anything that is not a letter or digit.
pub fn words(s: &str) -> Vec<String> {
    fold(s).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

fn local(t: i64) -> DateTime<Local> {
    Local.timestamp_opt(t, 0).single().unwrap_or_else(Local::now)
}

fn midnight(d: chrono::NaiveDate) -> i64 {
    Local.from_local_datetime(&d.and_time(NaiveTime::MIN)).earliest().map(|t| t.timestamp()).unwrap_or(0)
}

impl Query {
    /// Parses a query at `now`; `days` is how far back the history goes when no time is named.
    pub fn parse(text: &str, now: i64, days: u32) -> Self {
        let today = local(now).date_naive();
        let w = words(text);
        let mut terms = Vec::new();
        let (mut day, mut part, mut clock, mut range, mut kind, mut ext) = (None::<chrono::NaiveDate>, None::<(u32, u32)>, None::<u32>, None::<(i64, i64)>, None, None);
        let mut last = false;
        let mut i = 0;
        while i < w.len() {
            let s = w[i].as_str();
            let next = w.get(i + 1).map(String::as_str);
            i += 1;
            match (s, next) {
                ("today" | "bugun", _) => day = Some(today),
                ("yesterday" | "dun", _) => day = Some(today - Duration::days(1)),
                ("last" | "gecen" | "previous", Some("week" | "hafta")) | ("this" | "bu", Some("week" | "hafta")) => {
                    let monday = today - Duration::days(today.weekday().num_days_from_monday() as i64);
                    range = Some(if s == "this" || s == "bu" {
                        (midnight(monday), now + 60)
                    } else {
                        (midnight(monday - Duration::days(7)), midnight(monday))
                    });
                    i += 1;
                }
                ("last" | "gecen" | "previous", _) => last = true,
                (n, Some("days" | "day" | "gun")) if n.parse::<i64>().is_ok() && matches!(w.get(i + 1).map(String::as_str), Some("ago" | "once")) => {
                    day = Some(today - Duration::days(n.parse::<i64>().unwrap_or(0).clamp(0, 400)));
                    i += 2;
                }
                _ if WEEKDAYS.iter().any(|(names, _)| names.contains(&s)) => {
                    let wd = WEEKDAYS.iter().find(|(names, _)| names.contains(&s)).map(|(_, d)| *d).unwrap_or(chrono::Weekday::Mon);
                    let mut back = (7 + today.weekday().num_days_from_monday() as i64 - wd.num_days_from_monday() as i64) % 7;
                    if last && back == 0 {
                        back = 7;
                    }
                    day = Some(today - Duration::days(back));
                }
                ("ogleden", Some("sonra")) => {
                    part = Some((12, 18));
                    i += 1;
                }
                _ if PARTS.iter().any(|(names, _, _)| names.contains(&s)) => {
                    part = PARTS.iter().find(|(names, _, _)| names.contains(&s)).map(|(_, a, b)| (*a, *b));
                }
                _ if clock_of(s, next).is_some() => {
                    let (h, used_next) = clock_of(s, next).unwrap_or((0, false));
                    clock = Some(h);
                    if used_next {
                        i += 1;
                    }
                }
                _ if EXTS.contains(&s) => {
                    ext = Some(s.to_string());
                    kind = kind.or(Some(Kind::File));
                }
                _ if kind_word(s).is_some() => kind = kind_word(s),
                _ if STOP.contains(&s) || s.len() < 2 => {}
                _ => terms.push(s.to_string()),
            }
        }
        let timed = day.is_some() || part.is_some() || clock.is_some() || range.is_some();
        let (from, to) = if let Some(r) = range {
            r
        } else {
            let d = day.unwrap_or(today);
            let base = midnight(d);
            match (clock, part) {
                (Some(h), _) => (base + h as i64 * 3600 - 3600, base + h as i64 * 3600 + 3600),
                (None, Some((a, b))) => (base + a as i64 * 3600, base + b as i64 * 3600),
                (None, None) if day.is_some() => (base, midnight(d + Duration::days(1))),
                (None, None) => (now - days as i64 * 86_400, now + 60),
            }
        };
        Self { from, to, terms, kind, ext, timed }
    }
}

/// "15:00", "3pm", "3 pm", "at 15" → the hour. The bool: the next word was used ("pm").
fn clock_of(s: &str, next: Option<&str>) -> Option<(u32, bool)> {
    let pm = |h: u32, p: &str| match p {
        "pm" if h < 12 => Some(h + 12),
        "am" if h == 12 => Some(0),
        "am" | "pm" => Some(h),
        _ => None,
    };
    if let Some(h) = s.strip_suffix("pm").or_else(|| s.strip_suffix("am")).and_then(|n| n.parse::<u32>().ok()).filter(|h| (1..=12).contains(h)) {
        return pm(h, &s[s.len() - 2..]).map(|h| (h, false));
    }
    let h = s.parse::<u32>().ok()?;
    match next {
        Some(p @ ("am" | "pm")) if (1..=12).contains(&h) => pm(h, p).map(|h| (h, true)),
        // "15 00" is how "15:00" splits into words.
        Some(m) if h < 24 && m.len() == 2 && m.parse::<u32>().is_ok_and(|m| m < 60) => Some((h, true)),
        _ => None,
    }
}

/// One thing found: the first entry of a group (same kind, app, title and file on one day), how many
/// entries the group has, the time spent in it and when its last one ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub entry: Entry,
    pub count: u32,
    pub total: u32,
    pub last: i64,
    pub score: f32,
}

fn doc_words(e: &Entry) -> Vec<String> {
    let mut w = words(&e.title);
    w.extend(words(&e.app));
    if !e.path.is_empty() {
        let p = Path::new(&e.path);
        w.extend(p.parent().and_then(|d| d.file_name()).map(|n| words(&n.to_string_lossy())).unwrap_or_default());
    }
    w
}

fn has_ext(e: &Entry, ext: &str) -> bool {
    let dotted = format!(".{ext}");
    fold(&e.path).ends_with(&dotted) || fold(&e.title).contains(&dotted)
}

/// Ranks `entries` for the query; at most `limit` hits. With terms: best first, only the hits that cover
/// the terms as well as the best one does (a whole word counts twice, a word prefix once: "ayse repo"
/// keeps the "ayse/notes-sync" page and drops titles that only start a word with "repo"), and down to a
/// third of the best score. Without terms: the
/// longest and most repeated things in the range, in time order when the query named a time (what
/// happened then), newest first when it did not ("pdf": the latest ones).
pub fn search(entries: &[Entry], q: &Query, limit: usize) -> Vec<Hit> {
    let cands: Vec<(&Entry, Vec<String>)> = entries
        .iter()
        .filter(|e| e.end() >= q.from && e.t <= q.to)
        .filter(|e| q.kind.map_or(true, |k| e.kind == k || (k == Kind::File && q.ext.is_some() && e.kind == Kind::App)))
        .filter(|e| q.ext.as_deref().map_or(true, |x| has_ext(e, x)))
        .map(|e| (e, doc_words(e)))
        .collect();
    let n = cands.len().max(1) as f32;
    let avg = cands.iter().map(|(_, w)| w.len()).sum::<usize>() as f32 / n;
    let matches = |term: &str, word: &str| -> f32 {
        if word == term {
            1.0
        } else if term.len() >= 3 && word.starts_with(term) {
            0.6
        } else {
            0.0
        }
    };
    let df: Vec<f32> = q.terms.iter().map(|t| cands.iter().filter(|(_, w)| w.iter().any(|x| matches(t, x) > 0.0)).count() as f32).collect();
    let mut groups: HashMap<(Kind, String, String, String, String), (Hit, usize)> = HashMap::new();
    for (e, w) in &cands {
        let mut score = 0.0;
        let mut covered = 0;
        if !q.terms.is_empty() {
            let len = w.len().max(1) as f32;
            for (t, df) in q.terms.iter().zip(&df) {
                let tf: f32 = w.iter().map(|x| matches(t, x)).sum();
                if tf > 0.0 {
                    covered += if w.iter().any(|x| x == t) { 2 } else { 1 };
                    let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
                    score += idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * len / avg.max(1.0)));
                }
            }
            if score <= 0.0 {
                continue;
            }
            // Time spent counts a little: the PDF read for an hour over one glanced at.
            score *= 1.0 + 0.12 * (1.0 + e.dur as f32 / 60.0).ln();
        }
        let key = (e.kind, e.app.clone(), e.title.clone(), e.path.clone(), day_of(e.t));
        let (h, cov) = groups.entry(key).or_insert_with(|| (Hit { entry: (*e).clone(), count: 0, total: 0, last: e.end(), score: 0.0 }, 0));
        *cov = (*cov).max(covered);
        if e.t < h.entry.t {
            h.entry = (*e).clone();
        }
        h.count += 1;
        h.total += e.dur;
        h.last = h.last.max(e.end());
        h.score = h.score.max(score);
    }
    let best = groups.values().map(|(_, c)| *c).max().unwrap_or(0);
    let mut hits: Vec<Hit> = groups.into_values().filter(|(_, c)| *c == best).map(|(h, _)| h).collect();
    if q.terms.is_empty() {
        // Weight: time spent, a repeat counts as half a minute.
        hits.sort_by(|a, b| (b.total + b.count * 30).cmp(&(a.total + a.count * 30)).then(b.entry.t.cmp(&a.entry.t)));
        hits.truncate(limit);
        if q.timed {
            hits.sort_by_key(|h| h.entry.t);
        } else {
            hits.sort_by_key(|h| std::cmp::Reverse(h.entry.t));
        }
    } else {
        for h in &mut hits {
            h.score *= 1.0 + 0.1 * (h.count as f32).ln();
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.last.cmp(&a.last)));
        let floor = hits.first().map_or(0.0, |h| h.score / 3.0);
        hits.retain(|h| h.score >= floor);
        hits.truncate(limit);
    }
    hits
}

/// Seconds of activity in each hour of the day that starts at `start` (an app span counts its time, any
/// other entry one minute).
pub fn density(entries: &[Entry], start: i64) -> [u32; 24] {
    let mut out = [0u32; 24];
    for e in entries {
        let (a, b) = if e.dur > 0 { (e.t, e.end()) } else { (e.t, e.t + 60) };
        for (h, slot) in out.iter_mut().enumerate() {
            let (hs, he) = (start + h as i64 * 3600, start + (h as i64 + 1) * 3600);
            let overlap = (b.min(he) - a.max(hs)).max(0);
            *slot = (*slot + overlap as u32).min(3600);
        }
    }
    out
}

/// A hit as one line for the agent: day, time, duration, kind, what and where.
pub fn line(h: &Hit, now: i64) -> String {
    let e = &h.entry;
    let start = local(e.t);
    let day = if day_of(e.t) == day_of(now) {
        "today".to_string()
    } else if day_of(e.t) == day_of(now - 86_400) {
        "yesterday".to_string()
    } else {
        start.format("%a %-d %b").to_string()
    };
    let mut time = start.format("%H:%M").to_string();
    if h.last > e.t + 60 {
        time.push_str(&format!("–{}", local(h.last).format("%H:%M")));
    }
    let mut s = format!("{day} {time}");
    if h.total >= 60 {
        s.push_str(&format!(" · {} min", h.total / 60));
    }
    if h.count > 1 {
        s.push_str(&format!(" · {}×", h.count));
    }
    match e.kind {
        Kind::App => s.push_str(&format!(" · app {} · \"{}\"", e.app, e.title)),
        Kind::File => {
            s.push_str(&format!(" · file {} {}", if e.act.is_empty() { "touched" } else { &e.act }, e.path));
            if !e.app.is_empty() {
                s.push_str(&format!(" (in {})", e.app));
            }
        }
        Kind::Agent => s.push_str(&format!(" · agent: {}", e.title)),
        Kind::Notice => s.push_str(&format!(" · notification from {}: \"{}\"", e.app, e.title)),
    }
    if e.ws > 0 {
        s.push_str(&format!(" · workspace {}", e.ws));
    }
    s
}

/// The local hour of a moment (for the day strip's highlight).
pub fn hour_of(t: i64) -> u32 {
    local(t).hour()
}

/// The day files in memory: a file is read again only when its modification time changed.
pub struct Index {
    dir: PathBuf,
    days: BTreeMap<String, (Option<SystemTime>, Vec<Entry>)>,
}

impl Index {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, days: BTreeMap::new() }
    }

    /// Reads new and changed day files, forgets removed ones.
    pub fn refresh(&mut self) {
        let on_disk = days(&self.dir);
        self.days.retain(|d, _| on_disk.contains(d));
        for d in on_disk {
            let stamp = std::fs::metadata(self.dir.join(format!("{d}.jsonl"))).and_then(|m| m.modified()).ok();
            if self.days.get(&d).map_or(true, |(s, _)| *s != stamp) {
                let entries = read_day(&self.dir, &d);
                self.days.insert(d, (stamp, entries));
            }
        }
    }

    /// The entries that overlap [from, to], in time order.
    pub fn between(&self, from: i64, to: i64) -> Vec<Entry> {
        let mut out: Vec<Entry> = self
            .days
            .iter()
            .filter(|(d, _)| day_start(d).is_some_and(|s| s <= to && s + 26 * 3600 >= from))
            .flat_map(|(_, (_, v))| v.iter())
            .filter(|e| e.end() >= from && e.t <= to)
            .cloned()
            .collect();
        out.sort_by_key(|e| e.t);
        out
    }

    /// One day's entries.
    pub fn day(&self, day: &str) -> &[Entry] {
        self.days.get(day).map(|(_, v)| v.as_slice()).unwrap_or(&[])
    }

    /// The days held, oldest first.
    pub fn days(&self) -> Vec<String> {
        self.days.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{at, scratch};

    /// Friday 4 December 2026, 16:00.
    fn now() -> i64 {
        at(2026, 12, 4, 16, 0)
    }

    #[test]
    fn time_words() {
        let q = Query::parse("the PDF I had open Tuesday afternoon", now(), 30);
        assert_eq!((q.from, q.to), (at(2026, 12, 1, 12, 0), at(2026, 12, 1, 18, 0)));
        assert_eq!((q.kind, q.ext.as_deref(), q.terms.len()), (Some(Kind::File), Some("pdf"), 0));
        assert!(q.timed);
        let q = Query::parse("dün akşam bildirimler", now(), 30);
        assert_eq!((q.from, q.kind), (at(2026, 12, 3, 17, 0), Some(Kind::Notice)));
        let q = Query::parse("friday", now(), 30);
        assert_eq!(q.from, at(2026, 12, 4, 0, 0), "today's weekday is today");
        let q = Query::parse("last friday", now(), 30);
        assert_eq!(q.from, at(2026, 11, 27, 0, 0));
        let q = Query::parse("salı öğleden sonra", now(), 30);
        assert_eq!(q.from, at(2026, 12, 1, 12, 0));
        let q = Query::parse("last week repo", now(), 30);
        assert_eq!((q.from, q.to), (at(2026, 11, 23, 0, 0), at(2026, 11, 30, 0, 0)));
        assert_eq!(q.terms, ["repo"]);
        let q = Query::parse("3 days ago", now(), 30);
        assert_eq!(q.from, at(2026, 12, 1, 0, 0));
        let q = Query::parse("yesterday 3pm", now(), 30);
        assert_eq!(q.from, at(2026, 12, 3, 14, 0));
        let q = Query::parse("today at 9:30", now(), 30);
        assert_eq!(q.from, at(2026, 12, 4, 8, 0));
        let q = Query::parse("ayşe repository", now(), 30);
        assert_eq!((q.terms.clone(), q.timed), (vec!["ayse".to_string(), "repository".to_string()], false));
        assert_eq!(q.from, now() - 30 * 86_400);
    }

    fn sample() -> Vec<Entry> {
        let tue = |h, m| at(2026, 12, 1, h, m);
        vec![
            Entry::app(tue(9, 0), 1800, "foot", "vim main.rs", 1),
            Entry::file(tue(14, 5), "/home/u/Documents/Q4 report.pdf", "opened", "Document Viewer"),
            Entry::app(tue(14, 5), 2100, "org.gnome.Evince", "Q4 report.pdf", 1),
            Entry::app(tue(15, 0), 60, "firefox", "ayse/notes-sync: GitHub — Mozilla Firefox", 2),
            Entry::app(tue(15, 30), 900, "firefox", "ayse/notes-sync: GitHub — Mozilla Firefox", 2),
            Entry::app(tue(16, 0), 30, "firefox", "Report a bug — Mozilla Firefox", 2),
            Entry::notice(tue(19, 0), "Mail", "Dinner?"),
            Entry::agent(tue(19, 5), "Made the reading list tile"),
        ]
    }

    #[test]
    fn the_pdf_tuesday_afternoon() {
        let q = Query::parse("the PDF I had open Tuesday afternoon", now(), 30);
        let hits = search(&sample(), &q, 5);
        assert!(!hits.is_empty());
        assert!(hits.iter().all(|h| h.entry.title.contains(".pdf")), "{hits:?}");
        assert!(hits.iter().any(|h| h.entry.kind == Kind::File));
    }

    #[test]
    fn ranking_prefers_more_terms_time_spent_and_folds_repeats() {
        let q = Query::parse("ayşe notes repo", now(), 30);
        let hits = search(&sample(), &q, 5);
        assert_eq!(hits[0].entry.title, "ayse/notes-sync: GitHub — Mozilla Firefox");
        assert_eq!((hits[0].count, hits[0].total), (2, 960), "two visits on one day are one hit");
        let q = Query::parse("report", now(), 30);
        let hits = search(&sample(), &q, 5);
        assert_eq!(hits.len(), 3);
        assert_ne!(hits[0].entry.title, "Report a bug — Mozilla Firefox", "a half-minute glance ranks under the read PDF");
        let q = Query::parse("rep", now(), 30);
        assert!(!search(&sample(), &q, 5).is_empty(), "word prefixes match");
        let q = Query::parse("ayse repo", now(), 30);
        let hits = search(&sample(), &q, 5);
        assert_eq!(hits.len(), 1, "a whole word beats a prefix grazing other titles: {hits:?}");
        let q = Query::parse("ayse report", now(), 30);
        assert!(search(&sample(), &q, 9).len() > 1, "both words whole: both kinds of hit stay");
        let q = Query::parse("nothing-like-this", now(), 30);
        assert!(search(&sample(), &q, 5).is_empty());
    }

    #[test]
    fn untimed_terms_and_kind_filters() {
        let q = Query::parse("notifications", now(), 30);
        let hits = search(&sample(), &q, 9);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entry.app, "Mail");
        let q = Query::parse("pdf", now(), 30);
        let hits = search(&sample(), &q, 9);
        assert!(hits.len() == 2 && hits[0].entry.t >= hits[1].entry.t, "untimed: newest first");
        let q = Query::parse("tuesday", now(), 30);
        let hits = search(&sample(), &q, 3);
        assert_eq!(hits.len(), 3);
        assert!(hits.windows(2).all(|w| w[0].entry.t <= w[1].entry.t), "without terms: in time order");
        assert_eq!(hits[0].entry.title, "vim main.rs", "the longest things of the day");
    }

    #[test]
    fn hour_density() {
        let start = at(2026, 12, 1, 0, 0);
        let d = density(&sample(), start);
        assert_eq!(d[9], 1800);
        assert_eq!(d[14], 2160, "the span and the file's minute");
        assert_eq!(d[15], 960);
        assert_eq!(d[19], 120);
        assert_eq!(d[3], 0);
    }

    #[test]
    fn lines_for_the_agent() {
        let h = Hit { entry: sample()[2].clone(), count: 1, total: 2100, last: at(2026, 12, 1, 14, 40), score: 1.0 };
        assert_eq!(line(&h, now()), "Tue 1 Dec 14:05–14:40 · 35 min · app org.gnome.Evince · \"Q4 report.pdf\" · workspace 1");
        let h = Hit { entry: Entry::file(now() - 600, "/home/u/a.md", "saved", ""), count: 1, total: 0, last: now() - 600, score: 1.0 };
        assert_eq!(line(&h, now()), "today 15:50 · file saved /home/u/a.md");
    }

    #[test]
    fn index_reads_changed_days_only() {
        let d = scratch("index");
        let lines: Vec<String> = sample().iter().map(|e| e.to_json().to_string()).collect();
        std::fs::write(d.join("2026-12-01.jsonl"), lines.join("
")).unwrap();
        let mut idx = Index::new(d.clone());
        idx.refresh();
        assert_eq!(idx.days(), ["2026-12-01"]);
        assert_eq!(idx.between(at(2026, 12, 1, 14, 0), at(2026, 12, 1, 15, 10)).len(), 3);
        assert_eq!(idx.day("2026-12-01").len(), 8);
        crate::delete_day(&d, &d.join("p.json"), "2026-12-01").unwrap();
        idx.refresh();
        assert!(idx.days().is_empty());
    }
}
