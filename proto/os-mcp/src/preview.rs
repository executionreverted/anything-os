//! preview: self-review of a tile, a deck or the whole desktop (§8.6). Structural lint (element counts,
//! the checks in spec.rs) always runs; measured lint comes from os-proof, run as a subprocess with a 5 s
//! limit, when it is installed. Then the 3 weakest items, ranked over both.
//! A PNG of the weakest page is attached only when the client takes images: whoever launches os-mcp sets
//! OS_MCP_IMAGES=1 when its agent advertises image support. There is no screenshot fallback.
use crate::artifact::{self, all_views};
use crate::fsops::read_json;
use crate::registry::{arg, object, Image, Outcome, Reply, Tool};
use crate::spec::{self, Report, TileContext};
use base64::Engine;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long os-proof may take (§8.3).
const PROOF_TIMEOUT: Duration = Duration::from_secs(5);
/// The largest image preview attaches (§8.6).
const IMAGE_MAX: (u32, u32) = (1280, 720);

pub const TOOLS: &[Tool] = &[Tool {
    name: "preview",
    describe: || {
        "Reviews a deck (target \"deck:<id>\"): per slide its counts, the measured layout and every LINT line, then \
         the 3 weakest slides. Tiles need no preview: render_ui and render_many already lint them. \"tile:<id>\" or \
         \"desktop\" answers once per turn, only with look:true (the user asked you to check the tiles), and lists \
         just the tiles with something to fix. Never take screenshots."
            .into()
    },
    schema: || {
        object(
            json!({
                "target": { "type": "string", "description": "deck:<id>, tile:<id> or desktop" },
                "look": { "type": "boolean", "description": "true only when the user asked you to check or show the tiles" }
            }),
            &["target"],
        )
    },
    run: preview,
}];

/// os-proof's JSON report, or the PROOF line that says why nothing was measured.
type Proof = Result<Value, String>;

/// Runs `os-proof <args>` with the 5 s limit. Never fails the calling tool: a missing, slow or broken
/// os-proof becomes a PROOF line and the review stays structural.
fn run_proof(args: &[&str]) -> Proof {
    let mut child = Command::new("os-proof")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "PROOF: structural lint only (os-proof is not installed, so nothing was measured).".to_string(),
            _ => format!("PROOF: structural lint only (os-proof could not start: {e})."),
        })?;
    // Read stdout on a thread so a large report cannot fill the pipe and stall the child.
    let mut stdout = child.stdout.take().ok_or("PROOF: structural lint only (os-proof has no output).")?;
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        let _ = stdout.read_to_string(&mut out);
        out
    });
    let deadline = Instant::now() + PROOF_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("PROOF: structural lint only (os-proof did not finish within {} s).", PROOF_TIMEOUT.as_secs()));
            }
        }
    }
    let out = reader.join().unwrap_or_default();
    let report: Value = serde_json::from_str(&out).map_err(|_| "PROOF: structural lint only (os-proof returned no report).".to_string())?;
    match report["error"].as_str() {
        Some(e) => Err(format!("PROOF: structural lint only (os-proof failed: {e}).")),
        None => Ok(report),
    }
}

/// Whether the client takes images in tool results (see the module header).
fn client_takes_images() -> bool {
    std::env::var("OS_MCP_IMAGES").is_ok_and(|v| v == "1")
}

/// What one review found, before it is written out.
struct Review {
    head: String,
    items: Vec<Item>,
    extra: Vec<String>,
    proof: Proof,
}

/// Tiles are linted when they are rendered, and previewing them only invited rework: a tile preview runs
/// when the user asked to see the tiles (look), once per turn.
fn tile_gate(args: &Value) -> Option<String> {
    let (rendered, previewed) = crate::turnlog::preview_state();
    if previewed {
        return Some("Already previewed this turn. The tiles stand as they are: finish with a one-line reply.".into());
    }
    if args.get("look").and_then(Value::as_bool) == Some(true) {
        crate::turnlog::previewed();
        return None;
    }
    Some(if rendered {
        "Already linted at render: that result's FIXED and LINT lines are the review and the tiles are placed. \
         preview is for decks; finish with a one-line reply."
            .into()
    } else {
        "Tiles need no preview: a render_ui or render_many result carries each tile's lint and the desktop map. \
         preview is for decks (look:true only when the user asked to check the tiles)."
            .into()
    })
}

fn preview(args: &Value) -> Outcome {
    let target = arg(args, "target");
    let tile_id = target.strip_prefix("tile:").map(str::trim);
    let review = if let Some(id) = target.strip_prefix("deck:") {
        deck(id.trim())?
    } else if tile_id.is_some() || target == "desktop" {
        if let Some(text) = tile_gate(args) {
            return Ok(Reply { text, image: None });
        }
        let mut r = match tile_id {
            Some(id) => tile(id)?,
            None => desktop(),
        };
        terse(&mut r);
        r
    } else {
        return Err("target is tile:<id>, deck:<id> or desktop".into());
    };
    let mut text = review.head.clone() + &render(&review.items, &review.extra);
    let image = match &review.proof {
        Ok(report) => {
            text.push_str("\nPROOF: measured by os-proof.");
            client_takes_images().then(|| weakest_png(report)).flatten().map(|(img, page)| {
                text.push_str(&format!(" The image shows {page}."));
                img
            })
        }
        Err(note) => {
            text.push('\n');
            text.push_str(note);
            None
        }
    };
    Ok(Reply { text, image })
}

struct Item {
    name: String,
    line: String,
    /// os-proof's layout facts for this item, when it was measured.
    measured: Option<String>,
    lints: Vec<String>,
}

/// The lint code: the first word of a lint line.
fn code(lint: &str) -> &str {
    lint.split_whitespace().next().unwrap_or("")
}

/// Adds os-proof's measurements to the items they belong to (`index` maps a report page to an item):
/// the layout facts, and every measured lint whose code the structural lint has not already reported.
fn merge(items: &mut [Item], proof: &Proof, index: impl Fn(&Value) -> Option<usize>) {
    let Ok(report) = proof else { return };
    for page in report["pages"].as_array().into_iter().flatten() {
        let Some(it) = index(page).and_then(|i| items.get_mut(i)) else { continue };
        let pct = |k: &str| (page[k].as_f64().unwrap_or(0.0) * 100.0).round();
        let rects: Vec<&str> = page["rects"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        it.measured = Some(format!(
            "measured: fill {}%, largest element {}%, {} words, hero {}; rects {}",
            pct("fill"),
            pct("largest_share"),
            page["words"].as_u64().unwrap_or(0),
            if page["hero"].as_bool() == Some(true) { "yes" } else { "no" },
            if rects.is_empty() { "none".to_string() } else { rects.join(" | ") }
        ));
        let known: Vec<String> = it.lints.iter().map(|l| code(l).to_string()).collect();
        // os-proof draws a live tile's {{bindings}} unfilled: what it finds about that raw text is not real.
        for l in page["lints"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|l| !l.contains("{{")) {
            if !known.iter().any(|k| k == code(l)) {
                it.lints.push(l.to_string());
            }
        }
    }
}

/// The weakest page's PNG, fitted into 1280x720, and which page it is.
fn weakest_png(report: &Value) -> Option<(Image, String)> {
    let pngs = report["png"].as_array()?;
    let weakest = &report["weakest"][0];
    let n = weakest["number"].as_u64().unwrap_or(1).max(1) as usize;
    let path = pngs.get(n - 1)?.as_str()?;
    let img = image::open(path).ok()?;
    let img = if img.width() > IMAGE_MAX.0 || img.height() > IMAGE_MAX.1 {
        img.resize(IMAGE_MAX.0, IMAGE_MAX.1, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    let page = format!("{} ({})", weakest["name"].as_str().unwrap_or(""), n);
    Some((Image { base64: base64::engine::general_purpose::STANDARD.encode(&png), mime: "image/png" }, page))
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
    (Item { name: format!("tile {id}"), line, measured: None, lints }, r)
}

/// A tile review keeps only what is worth acting on. os-proof draws a live tile without its data and does
/// not measure interactive elements, so their FILL, CHART and NO-HERO findings are not real; a tile smaller
/// than 3x2 needs no hero. Clean tiles and the measured layout are left out.
fn terse(r: &mut Review) {
    const INTERACTIVE: &[&str] = &["Checklist", "Input", "Toggle", "Slider", "Stepper", "Segmented", "Button", "Actions"];
    for it in &mut r.items {
        it.measured = None;
        let Some(v) = it.name.strip_prefix("tile ").and_then(artifact::read_view) else { continue };
        let live = v.get("source").is_some();
        let spec = v["spec"].to_string();
        let interactive = v.get("actions").is_some() || INTERACTIVE.iter().any(|t| spec.contains(&format!("\"type\":\"{t}\"")));
        let small = os_bento::parse_size(v["size"].as_str().unwrap_or("2x1")).map_or(true, |(w, h)| w * h < 6);
        it.lints.retain(|l| match code(l) {
            "FILL" => !live && !interactive,
            "CHART" | "NO-HERO" => !live && !small,
            _ => true,
        });
    }
    r.items.retain(|it| !it.lints.is_empty());
}

fn render(items: &[Item], extra: &[String]) -> String {
    let mut out = String::new();
    for it in items {
        out.push_str(&format!("- {}\n", it.line));
        if let Some(m) = &it.measured {
            out.push_str(&format!("  {m}\n"));
        }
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

fn tile(id: &str) -> Result<Review, String> {
    let v = artifact::read_view(id).filter(|v| v["kind"] != "deck").ok_or_else(|| format!("There is no tile named \"{id}\"."))?;
    let mut items = vec![tile_item(id, &v).0];
    let proof = run_proof(&["tile", id]);
    merge(&mut items, &proof, |_| Some(0));
    Ok(Review { head: String::new(), items, extra: Vec::new(), proof })
}

fn deck(id: &str) -> Result<Review, String> {
    let deck = artifact::read_deck(id).ok_or_else(|| format!("There is no deck named \"{id}\"."))?;
    let slides = deck["slides"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut items: Vec<Item> = slides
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
            Item { name: format!("slide {}", i + 1), line, measured: None, lints }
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
    let proof = if deck["phase"] == "built" {
        run_proof(&["deck", id])
    } else {
        Err("PROOF: the deck is still an outline; build it to measure its slides.".into())
    };
    merge(&mut items, &proof, |page| page["number"].as_u64().and_then(|n| (n as usize).checked_sub(1)));
    let head = format!("deck {id}: {} slides, {}, light {}\n", slides.len(), deck["phase"].as_str().unwrap_or("outline"), deck["light"].as_str().unwrap_or("center"));
    Ok(Review { head, items, extra: deck_lints, proof })
}

/// create_deck build: os-proof's measured lint for the new deck, one LINT line per finding, then the
/// PROOF line. ACCENTS is left out: the structural deck lint already reports it.
pub fn measure_deck(id: &str) -> String {
    match run_proof(&["deck", id]) {
        Ok(report) => {
            let mut out = String::new();
            for page in report["pages"].as_array().into_iter().flatten() {
                let n = page["number"].as_u64().unwrap_or(0);
                for l in page["lints"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|l| code(l) != "ACCENTS") {
                    out.push_str(&format!("LINT: slide {n}: {l}\n"));
                }
            }
            out + "PROOF: measured by os-proof; call preview for the layout of each slide."
        }
        Err(note) => note,
    }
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

fn desktop() -> Review {
    let views: Vec<(String, Value)> = all_views().into_iter().filter(|(_, v)| v["kind"] != "deck").collect();
    if views.is_empty() {
        return Review {
            head: "The desktop has no agent tiles.\n".into(),
            items: Vec::new(),
            extra: Vec::new(),
            proof: Err("PROOF: nothing to measure.".into()),
        };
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
    let ceramic = views.iter().filter(|(_, v)| v["material"] == "ceramic").count();
    if ceramic > (n / 6).max(1) {
        lints.push(format!("CERAMIC {ceramic} tiles (max {} for {n})", (n / 6).max(1)));
    }
    let red = analysed.iter().filter(|(_, r)| r.accents > 0).count();
    if red > (n / 3).max(1) {
        lints.push(format!("RED on {red} of {n} tiles (keep red for the few that need it)"));
    }
    lints.extend(dense_rows(&views, &analysed));
    let mut items: Vec<Item> = analysed.into_iter().map(|(i, _)| i).collect();
    let proof = run_proof(&["desktop"]);
    merge(&mut items, &proof, |page| page["name"].as_str().and_then(|id| views.iter().position(|(v, _)| v == id)));
    Review { head: format!("desktop: {n} tiles\n"), items, extra: lints, proof }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn item(lints: &[&str]) -> Item {
        Item { name: "slide 1".into(), line: "slide 1".into(), measured: None, lints: lints.iter().map(|l| l.to_string()).collect() }
    }

    #[test]
    fn measured_lint_merges_without_repeating_structural_codes() {
        let mut items = vec![item(&["ACCENTS 2 (max 1)"]), item(&[])];
        let report = json!({ "pages": [
            { "number": 1, "fill": 0.42, "largest_share": 0.5, "words": 7, "hero": true, "rects": ["display c1-12 y320-740"],
              "lints": ["ACCENTS 2 (max 1)", "TRUNCATED body \"long\""] },
            { "number": 2, "fill": 0.01, "largest_share": 1.0, "words": 1, "hero": false, "rects": [], "lints": ["FILL 1% (sparse: the page reads empty)"] },
            { "number": 9, "lints": ["FILL 0%"] }
        ]});
        merge(&mut items, &Ok(report), |p| p["number"].as_u64().and_then(|n| (n as usize).checked_sub(1)));
        assert_eq!(items[0].lints, ["ACCENTS 2 (max 1)", "TRUNCATED body \"long\""]);
        assert_eq!(items[0].measured.as_deref(), Some("measured: fill 42%, largest element 50%, 7 words, hero yes; rects display c1-12 y320-740"));
        assert_eq!(items[1].lints, ["FILL 1% (sparse: the page reads empty)"]);
        let text = render(&items, &[]);
        assert!(text.contains("WEAKEST:\n- slide 1: ACCENTS 2 (max 1); TRUNCATED"), "{text}");
    }

    #[test]
    fn measured_lint_about_unbound_templates_is_dropped() {
        let mut items = vec![item(&[])];
        let report = json!({ "pages": [{ "number": 1, "lints": ["TRUNCATED display \"{{temp|roun…\"", "FILL 3% (sparse)"] }] });
        merge(&mut items, &Ok(report), |_| Some(0));
        assert_eq!(items[0].lints, ["FILL 3% (sparse)"]);
    }

    #[test]
    fn no_proof_leaves_the_structural_review() {
        let mut items = vec![item(&[])];
        merge(&mut items, &Err("PROOF: none".into()), |_| Some(0));
        assert!(items[0].measured.is_none() && items[0].lints.is_empty());
    }
}
