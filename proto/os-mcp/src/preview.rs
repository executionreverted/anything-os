//! preview: structured self-review of a tile, a deck or the whole desktop. This is the structural part
//! (element counts, lint, the 3 weakest items). Measured lint and images come from os-proof (package W22).
use crate::artifact::{self, all_views};
use crate::fsops::read_json;
use crate::registry::{arg, object, ok, Outcome, Tool};
use crate::spec::{self, Report, TileContext};
use serde_json::{json, Value};
use std::collections::HashMap;

pub const TOOLS: &[Tool] = &[Tool {
    name: "preview",
    describe: || {
        "Reviews what you built: target \"tile:<id>\", \"deck:<id>\" or \"desktop\". Returns, per tile or slide, its \
         element counts, hero, words and every LINT line, then the 3 weakest items with reasons. Fix every LINT line \
         and the weakest items, then preview again."
            .into()
    },
    schema: || object(json!({ "target": { "type": "string", "description": "tile:<id>, deck:<id> or desktop" } }), &["target"]),
    run: preview,
}];

/// Whether measured lint is available; appended to previews and deck builds.
pub fn proof_note() -> String {
    let found = std::env::var_os("PATH").map_or(false, |p| std::env::split_paths(&p).any(|d| d.join("os-proof").is_file()));
    if found {
        "PROOF: os-proof is installed; measured lint is not wired into preview yet.".into()
    } else {
        "PROOF: structural lint only (os-proof is not installed, so nothing was measured).".into()
    }
}

fn preview(args: &Value) -> Outcome {
    let target = arg(args, "target");
    let text = match target.split_once(':') {
        Some(("tile", id)) => tile(id.trim())?,
        Some(("deck", id)) => deck(id.trim())?,
        _ if target == "desktop" => desktop(),
        _ => return Err("target is tile:<id>, deck:<id> or desktop".into()),
    };
    ok(format!("{text}\n{}", proof_note()))
}

struct Item {
    name: String,
    line: String,
    lints: Vec<String>,
}

fn tile_item(id: &str, v: &Value) -> (Item, Report) {
    let r = Report::check(&v["spec"], "spec");
    let cx = TileContext {
        title: v["title"].as_str().unwrap_or(id),
        size: v["size"].as_str().unwrap_or("2x1"),
        material: v["material"].as_str(),
        source_every: v.get("source").map(|s| s["every"].as_u64().unwrap_or(600)),
        data_file: v.get("data_file").is_some(),
    };
    let mut lints: Vec<String> = r.errors.iter().map(|e| format!("ERROR {e}")).collect();
    lints.extend(spec::lint_tile(&r, &cx));
    let line = format!(
        "{id} ({}, {}): {} lines of {}, {} words, red {}, hero {}",
        cx.size,
        cx.material.unwrap_or("auto"),
        r.units,
        spec::density_budget(cx.size),
        r.words,
        r.accents,
        if r.hero { "yes" } else { "no" }
    );
    (Item { name: format!("tile {id}"), line, lints }, r)
}

fn render(items: &[Item], extra: &[String]) -> String {
    let mut out = String::new();
    for it in items {
        out.push_str(&format!("- {}\n", it.line));
        for l in &it.lints {
            out.push_str(&format!("  LINT: {l}\n"));
        }
    }
    for l in extra {
        out.push_str(&format!("LINT: {l}\n"));
    }
    let mut ranked: Vec<&Item> = items.iter().filter(|i| !i.lints.is_empty()).collect();
    ranked.sort_by(|a, b| b.lints.len().cmp(&a.lints.len()));
    if ranked.is_empty() {
        out.push_str("WEAKEST: none, every item is clean.");
    } else {
        out.push_str("WEAKEST:");
        for it in ranked.iter().take(3) {
            out.push_str(&format!("\n- {}: {}", it.name, it.lints.join("; ")));
        }
    }
    out
}

fn tile(id: &str) -> Result<String, String> {
    let v = artifact::read_view(id).filter(|v| v["kind"] != "deck").ok_or_else(|| format!("There is no tile named \"{id}\"."))?;
    Ok(render(&[tile_item(id, &v).0], &[]))
}

fn deck(id: &str) -> Result<String, String> {
    let deck = artifact::read_deck(id).ok_or_else(|| format!("There is no deck named \"{id}\"."))?;
    let slides = deck["slides"].as_array().map(Vec::as_slice).unwrap_or_default();
    let items: Vec<Item> = slides
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let r = Report::check(&s["spec"], &format!("slides[{i}].spec"));
            let mut lints: Vec<String> = r.errors.iter().map(|e| format!("ERROR {e}")).collect();
            lints.extend(r.lints.iter().filter(|l| !l.starts_with("LANG")).cloned());
            if r.accents > 1 {
                lints.push(format!("ACCENTS {} (max 1)", r.accents));
            }
            if deck.get("data_file").is_none() {
                lints.extend(r.unsourced.iter().map(|p| format!("UNSOURCED NUMBER {p}")));
            }
            let line = format!(
                "slide {} {} ({}, {}): {} words, red {}, hero {}",
                i + 1,
                s["id"].as_str().unwrap_or(""),
                s["layout"].as_str().unwrap_or("outline"),
                s["move"].as_str().unwrap_or(""),
                r.words,
                r.accents,
                if r.hero { "yes" } else { "no" }
            );
            Item { name: format!("slide {}", i + 1), line, lints }
        })
        .collect();
    let facts: Vec<crate::deck_lint::SlideFacts> = slides
        .iter()
        .map(|s| crate::deck_lint::SlideFacts {
            title: s["title"].as_str().unwrap_or(""),
            mv: s["move"].as_str().unwrap_or(""),
            layout: s["layout"].as_str(),
            spec: None,
            report: None,
        })
        .collect();
    let deck_lints = crate::deck_lint::lint(&facts, deck["signature"].as_str().unwrap_or(""), deck["lang"].as_str().unwrap_or("en"), true);
    let head = format!("deck {id}: {} slides, {}, light {}\n", slides.len(), deck["phase"].as_str().unwrap_or("outline"), deck["light"].as_str().unwrap_or("center"));
    Ok(head + &render(&items, &deck_lints))
}

/// The element type a tile is mostly made of.
fn main_type(spec: &Value) -> String {
    fn count(el: &Value, counts: &mut HashMap<String, usize>) {
        let ty = el["type"].as_str().unwrap_or("");
        if !matches!(ty, "Stack" | "Grid" | "Card" | "Divider" | "") {
            *counts.entry(ty.to_string()).or_default() += 1;
        }
        for c in el["children"].as_array().into_iter().flatten() {
            count(c, counts);
        }
    }
    let mut counts = HashMap::new();
    count(spec, &mut counts);
    counts.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|(t, _)| t).unwrap_or_default()
}

fn desktop() -> String {
    let views: Vec<(String, Value)> = all_views().into_iter().filter(|(_, v)| v["kind"] != "deck").collect();
    if views.is_empty() {
        return "The desktop has no agent tiles.".into();
    }
    let n = views.len();
    let analysed: Vec<(Item, Report)> = views.iter().map(|(id, v)| tile_item(id, v)).collect();
    let mut lints = Vec::new();
    let mut by_type: HashMap<String, usize> = HashMap::new();
    for (_, v) in &views {
        *by_type.entry(main_type(&v["spec"])).or_default() += 1;
    }
    let mut crowded: Vec<_> = by_type.into_iter().filter(|(t, c)| *c > 3 && !t.is_empty()).collect();
    crowded.sort();
    for (t, c) in crowded {
        lints.push(format!("SAME FORM {c} tiles are mostly {t} (max 3)"));
    }
    if !views.iter().any(|(_, v)| v["material"] == "ceramic" || v["salience"] == "notable") {
        lints.push("NO HERO tile: give the most important fact material ceramic or salience notable".into());
    }
    let ceramic = views.iter().filter(|(_, v)| v["material"] == "ceramic").count();
    if ceramic > (n / 6).max(1) {
        lints.push(format!("CERAMIC {ceramic} tiles (max {} for {n})", (n / 6).max(1)));
    }
    let red = analysed.iter().filter(|(_, r)| r.accents > 0).count();
    if red > (n / 3).max(1) {
        lints.push(format!("RED on {red} of {n} tiles (keep red for the few that need it)"));
    }
    lints.extend(dense_rows(&views, &analysed));
    let items: Vec<Item> = analysed.into_iter().map(|(i, _)| i).collect();
    format!("desktop: {n} tiles\n{}", render(&items, &lints))
}

/// Packs tiles into 6-column rows in desktop order and flags rows filled past 90% of their density budget.
fn dense_rows(views: &[(String, Value)], analysed: &[(Item, Report)]) -> Vec<String> {
    let order: Vec<String> = read_json(&artifact::layout_path())
        .and_then(|l| l["order"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()))
        .unwrap_or_default();
    let mut idx: Vec<usize> = (0..views.len()).collect();
    idx.sort_by_key(|i| order.iter().position(|o| *o == views[*i].0).unwrap_or(usize::MAX));
    let (mut row, mut cols, mut units, mut budget) = (1, 0u32, 0usize, 0usize);
    let mut out = Vec::new();
    for i in idx {
        let size = views[i].1["size"].as_str().unwrap_or("2x1");
        let w: u32 = size.split('x').next().and_then(|c| c.parse().ok()).unwrap_or(2);
        if cols + w > 6 {
            if units * 10 > budget * 9 {
                out.push(format!("ROW {row} dense: {units} lines for a budget of {budget}"));
            }
            (row, cols, units, budget) = (row + 1, 0, 0, 0);
        }
        cols += w;
        units += analysed[i].1.units;
        budget += spec::density_budget(size);
    }
    if units * 10 > budget * 9 {
        out.push(format!("ROW {row} dense: {units} lines for a budget of {budget}"));
    }
    out
}
