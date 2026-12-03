//! The structured review `preview` returns: per slide or tile, the element rects on the 12-column
//! grid, fill, the largest element's share, word count, hero present and measured lint — then the
//! three weakest pages ranked with reasons.
use crate::lint;
use crate::page::{Page, Role};
use serde_json::{json, Value};

const GRID: usize = 12;
/// Words a slide or tile can carry before it reads as a document.
const WORDS: usize = 40;

pub struct Review {
    /// 1-based slide number or tile position.
    pub number: usize,
    pub name: String,
    pub rects: Vec<String>,
    pub fill: f32,
    pub largest_share: f32,
    pub words: usize,
    pub hero: bool,
    pub lints: Vec<String>,
    pub score: i32,
}

/// Penalty for one lint line; the weakest pages are the ones with the largest total.
fn penalty(line: &str) -> i32 {
    match line.split_whitespace().next().unwrap_or("") {
        "TRUNCATED" => 30,
        "IMAGE" | "UNKNOWN" => 25,
        "LAYOUT" => 20,
        "CONTRAST" | "NO-HERO" | "ACCENTS" => 15,
        "FILL" => 12,
        "WORDS" | "DOTS" | "BALANCE" => 10,
        "AUTO-SHRUNK" | "GLYPH" | "CHART" => 6,
        _ => 5,
    }
}

/// Column span of an x range on the page's 12-column grid ("c1-5").
fn columns(page: &Page, x: f32, w: f32) -> String {
    let c = page.content;
    let col = |px: f32| (((px - c.x) / c.w * GRID as f32).floor() as i32).clamp(0, GRID as i32 - 1) + 1;
    let (a, b) = (col(x), col(x + w - 0.5));
    if a == b { format!("c{a}") } else { format!("c{a}-{b}") }
}

pub fn review(page: &Page, number: usize, name: &str) -> Review {
    let rects = page
        .content_items()
        .map(|i| format!("{} {} y{}-{}", i.role.name(), columns(page, i.rect.x, i.rect.w), i.rect.y.round(), i.rect.bottom().round()))
        .collect();
    let total: f32 = page.content_items().map(|i| i.rect.area()).sum();
    let largest = page.content_items().map(|i| i.rect.area()).fold(0.0, f32::max);
    let words = page.content_items().map(|i| i.words()).sum();
    let hero_size = (page.h * 0.08).max(24.0);
    let hero = page.content_items().any(|i| i.role.is_visual() || i.text().is_some_and(|f| f.size >= hero_size && i.role != Role::Body));
    let mut lints = lint::lint(page);
    if !hero {
        lints.push("NO-HERO nothing reads first: add a Display, Chart, Pattern, Glyph, image or a big statement".into());
    }
    if words > WORDS {
        lints.push(format!("WORDS {words} (max {WORDS})"));
    }
    let score = 100 - lints.iter().map(|l| penalty(l)).sum::<i32>();
    Review {
        number,
        name: name.to_string(),
        rects,
        fill: lint::fill(page),
        largest_share: if total > 0.0 { largest / total } else { 0.0 },
        words,
        hero,
        lints,
        score,
    }
}

/// The three weakest, worst first. Ties go to the page whose largest element dominates least.
pub fn weakest(reviews: &[Review]) -> Vec<&Review> {
    let mut sorted: Vec<&Review> = reviews.iter().collect();
    sorted.sort_by(|a, b| a.score.cmp(&b.score).then(a.largest_share.total_cmp(&b.largest_share)).then(a.number.cmp(&b.number)));
    sorted.truncate(3);
    sorted
}

fn reasons(r: &Review) -> String {
    if r.lints.is_empty() {
        format!("no measured issues; weakest hierarchy (largest element {:.0}%)", r.largest_share * 100.0)
    } else {
        let mut by_weight: Vec<&String> = r.lints.iter().collect();
        by_weight.sort_by_key(|l| -penalty(l));
        by_weight.iter().take(3).map(|l| l.as_str()).collect::<Vec<_>>().join("; ")
    }
}

/// The text block `preview` hands the agent. `kind` is "SLIDE" or "TILE".
pub fn text(kind: &str, reviews: &[Review]) -> String {
    let mut out = String::new();
    for r in reviews {
        out.push_str(&format!("{kind} {:02} {} · score {}\n", r.number, r.name, r.score));
        out.push_str(&format!("  rects: {}\n", r.rects.join(" | ")));
        out.push_str(&format!(
            "  fill {:.0}% · largest {:.0}% · words {} · hero {}\n",
            r.fill * 100.0,
            r.largest_share * 100.0,
            r.words,
            if r.hero { "yes" } else { "no" }
        ));
        for l in &r.lints {
            out.push_str(&format!("  LINT: {l}\n"));
        }
    }
    let weak = weakest(reviews);
    if !weak.is_empty() {
        out.push_str("WEAKEST:\n");
        for (i, r) in weak.iter().enumerate() {
            out.push_str(&format!("  {}. {kind} {:02} {} — {}\n", i + 1, r.number, r.name, reasons(r)));
        }
    }
    out
}

pub fn to_json(r: &Review) -> Value {
    json!({
        "number": r.number, "name": r.name, "score": r.score, "rects": r.rects,
        "fill": (r.fill * 100.0).round() / 100.0, "largest_share": (r.largest_share * 100.0).round() / 100.0,
        "words": r.words, "hero": r.hero, "lints": r.lints,
    })
}

pub fn weakest_json(reviews: &[Review]) -> Value {
    Value::Array(weakest(reviews).iter().map(|r| json!({ "number": r.number, "name": r.name, "score": r.score, "reasons": reasons(r) })).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::Source;
    use crate::deck;
    use crate::picture::Pictures;
    use os_genui::FixedMeasure;
    use std::path::Path;

    fn reviews(d: &Value) -> Vec<Review> {
        let pictures = Pictures::new();
        let src = Source { artifact: "test", dir: Path::new("/nonexistent"), lang: deck::lang(d), pictures: &pictures };
        let pages = deck::pages(d, &FixedMeasure::default(), &src);
        pages.iter().enumerate().map(|(i, p)| review(p, i + 1, &deck::name(&deck::slides(d)[i]))).collect()
    }

    #[test]
    fn the_weak_deck_names_its_broken_slides() {
        let reviews = reviews(&crate::fixtures::weak());
        let weak: Vec<usize> = weakest(&reviews).iter().map(|r| r.number).collect();
        assert_eq!(weak.len(), 3);
        // Slide 2 is a wall of text, slide 3 a list with no items, slide 4 a missing image.
        for n in [2, 3, 4] {
            assert!(weak.contains(&n), "weakest {weak:?}\n{}", text("SLIDE", &reviews));
        }
        let report = text("SLIDE", &reviews);
        assert!(report.contains("WEAKEST:"));
        assert!(report.contains("TRUNCATED"));
        assert!(report.contains("IMAGE FAILED"));
    }

    #[test]
    fn a_good_deck_scores_clean_heroes() {
        let reviews = reviews(&crate::fixtures::q4());
        let number = &reviews[1];
        assert!(number.hero);
        assert!(number.lints.is_empty(), "{:?}", number.lints);
        assert!(number.rects.iter().any(|r| r.starts_with("display c1-")), "{:?}", number.rects);
        assert!(reviews.iter().all(|r| !r.lints.iter().any(|l| l.starts_with("TRUNCATED") || l.starts_with("LAYOUT"))), "{}", text("SLIDE", &reviews));
    }
}
