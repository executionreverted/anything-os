//! The emoji and symbol table for the launcher's emoji mode (Super+.): names and keywords in English
//! and Turkish from Unicode CLDR (data/emoji.tsv, built by data/emoji-gen.py; Unicode License V3 in
//! data/emoji-LICENSE). Search matches both languages whatever the UI language is.
use crate::i18n;
use std::sync::OnceLock;

pub(crate) struct Emoji {
    pub ch: &'static str,
    en: &'static str,
    tr: &'static str,
    /// Both names, lowercased, one per line.
    names: String,
    /// Every keyword of both languages, lowercased.
    words: Vec<String>,
}

impl Emoji {
    /// The name in the UI language.
    pub fn name(&self) -> &'static str {
        match i18n::lang() {
            i18n::Lang::En => self.en,
            i18n::Lang::Tr => self.tr,
        }
    }
}

fn parse(text: &'static str) -> Vec<Emoji> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.split('\t');
            let (ch, en, en_words, tr, tr_words) = (f.next()?, f.next()?, f.next()?, f.next()?, f.next()?);
            let words = en_words.split('|').chain(tr_words.split('|')).filter(|w| !w.is_empty()).map(i18n::lower).collect();
            Some(Emoji { ch, en, tr, names: i18n::lower(&format!("{en}\n{tr}")), words })
        })
        .collect()
}

pub(crate) fn table() -> &'static [Emoji] {
    static TABLE: OnceLock<Vec<Emoji>> = OnceLock::new();
    TABLE.get_or_init(|| parse(include_str!("../data/emoji.tsv")))
}

/// How well one lowercased query word matches an entry. None: no match.
fn word_score(w: &str, e: &Emoji) -> Option<i32> {
    let names = e.names.lines();
    let mut best = None::<i32>;
    let mut take = |s: i32| best = Some(best.map_or(s, |b| b.max(s)));
    for n in names {
        // Shorter names win among equal hits ("up arrow" before "heart with arrow").
        let extra = n.chars().count().saturating_sub(w.chars().count()).min(150) as i32;
        if n.starts_with(w) {
            take(1000 - extra);
        } else if n.split(|c: char| !c.is_alphanumeric()).any(|p| p.starts_with(w)) {
            take(800 - extra);
        } else if n.contains(w) {
            take(500);
        }
    }
    for k in &e.words {
        if k == w {
            take(750);
        } else if k.starts_with(w) {
            take(650);
        } else if k.contains(w) {
            take(300);
        }
    }
    best
}

/// Entries for a lowercased query, best first (table order breaks ties); an empty query lists recent
/// characters first, then the whole table. Every word of the query must match.
pub(crate) fn search(q: &str, recent: &[String]) -> Vec<usize> {
    let all = table();
    let words: Vec<&str> = q.split_whitespace().collect();
    if words.is_empty() {
        let mut out: Vec<usize> = recent.iter().filter_map(|r| all.iter().position(|e| e.ch == r)).collect();
        out.extend((0..all.len()).filter(|i| !recent.iter().any(|r| r == all[*i].ch)));
        return out;
    }
    let mut scored: Vec<(i32, usize)> = all
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let mut sum = 0;
            for w in &words {
                sum += word_score(w, e)?;
            }
            let whole = e.names.lines().any(|n| n.starts_with(q));
            let bonus = if whole { 400 } else { 0 } + if recent.iter().any(|r| r == e.ch) { 50 } else { 0 };
            Some((sum + bonus, i))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(q: &str) -> &'static str {
        table()[search(q, &[])[0]].ch
    }

    #[test]
    fn the_table_loads_and_searches_both_languages() {
        let all = table();
        assert!(all.len() > 2000);
        assert!(all.iter().all(|e| !e.ch.is_empty() && !e.en.is_empty() && !e.tr.is_empty()));
        assert_eq!(first("red heart"), "❤️");
        assert_eq!(first("kırmızı kalp"), "❤️");
        assert_eq!(first("thumbs up"), "👍");
        assert!(search("heart red", &[]).iter().any(|i| all[*i].ch == "❤️"));
        assert!(search("zzzzqq", &[]).is_empty());
        // Symbols are there too.
        assert!(search("right arrow", &[]).iter().any(|i| all[*i].ch == "→"));
    }

    #[test]
    fn recent_characters_lead_an_empty_query() {
        let out = search("", &["👍".into()]);
        assert_eq!(table()[out[0]].ch, "👍");
        assert_eq!(out.len(), table().len());
    }
}
