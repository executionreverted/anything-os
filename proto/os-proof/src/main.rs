//! os-proof: offscreen proofs of what the agent made, without a display.
//!
//!   os-proof spec --size 2x1 [--out p.png] < spec.json   a render_ui spec (or a whole view.json)
//!   os-proof tile <id> [--size 2x2] [--out p.png]        ~/artifacts/<id>/view.json
//!   os-proof slide <deck> <n> [--out p.png]              slide n (1-based)
//!   os-proof deck <deck> [--pdf [out.pdf]]               every slide, thumbs/NN.png, optional PDF
//!   os-proof desktop                                     every tile in desktop order
//!
//! <deck> is an artifact id (~/artifacts/<id>/deck.json) or a path to a deck .json file.
//! Each command prints one JSON report on stdout: the PNG paths, render times, the structured
//! review per slide or tile, the three weakest, and `text` — the block preview hands the agent.
mod compose;
mod critique;
mod deck;
mod fit;
mod flow;
mod fonts;
mod headless;
mod lint;
mod measure;
mod page;
mod pdf;
mod picture;
mod store;
mod view;

use compose::Source;
use critique::Review;
use headless::Proofer;
use page::Page;
use picture::Pictures;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

struct Args(Vec<String>);

impl Args {
    fn flag(&self, name: &str) -> bool {
        self.0.iter().any(|a| a == name)
    }
    /// The value after `--name`, if it is not another flag.
    fn opt(&self, name: &str) -> Option<&str> {
        let i = self.0.iter().position(|a| a == name)?;
        self.0.get(i + 1).map(String::as_str).filter(|v| !v.starts_with("--"))
    }
    /// Positional argument `n` (flags and their values skipped).
    fn pos(&self, n: usize) -> Option<&str> {
        let mut out = Vec::new();
        let mut skip = false;
        for a in &self.0 {
            if skip {
                skip = false;
            } else if a.starts_with("--") {
                skip = matches!(a.as_str(), "--size" | "--out" | "--pdf") && self.opt(a).is_some();
            } else {
                out.push(a.as_str());
            }
        }
        out.get(n).copied()
    }
}

fn save_png(img: &image::RgbaImage, path: &Path) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    img.save(path)?;
    Ok(())
}

fn report(p: &Proofer, kind: &str, target: &str, reviews: &[Review], extra: Value) -> Value {
    let mut out = json!({
        "target": target,
        "fonts": { "sans_files": p.sans_files, "mono_files": p.mono_files },
        "pages": reviews.iter().map(critique::to_json).collect::<Vec<_>>(),
        "weakest": critique::weakest_json(reviews),
        "text": critique::text(kind, reviews),
    });
    if let (Some(o), Value::Object(e)) = (out.as_object_mut(), extra) {
        o.extend(e);
    }
    out
}

/// Renders pages, writing each PNG to `path(i)`. Returns the images, PNG paths and render times.
fn render_all(p: &mut Proofer, pages: &[Page], path: impl Fn(usize) -> PathBuf) -> anyhow::Result<(Vec<image::RgbaImage>, Vec<String>, Vec<f64>)> {
    let (mut imgs, mut pngs, mut ms) = (Vec::new(), Vec::new(), Vec::new());
    for (i, page) in pages.iter().enumerate() {
        let (img, t) = p.render(page.clone())?;
        let out = path(i);
        save_png(&img, &out)?;
        pngs.push(out.display().to_string());
        ms.push((t * 10.0).round() / 10.0);
        imgs.push(img);
    }
    Ok((imgs, pngs, ms))
}

/// A view.json ({title, size, spec, tone}) or a bare spec element.
fn tile_page(p: &Proofer, src: &Source, view: &Value, size: Option<&str>) -> Page {
    let (title, spec) = if view["spec"].is_object() { (view["title"].as_str().unwrap_or(""), &view["spec"]) } else { ("", view) };
    let size = flow::parse_size(size.or(view["size"].as_str()).unwrap_or("2x1"));
    flow::tile_page(&p.measure, src, title, spec, size, view["tone"].as_str() == Some("inverse"))
}

fn cmd_spec(p: &mut Proofer, pictures: &Pictures, args: &Args) -> anyhow::Result<Value> {
    let mut input = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)?;
    let view: Value = serde_json::from_str(&input)?;
    let cwd = std::env::current_dir()?;
    let src = Source { artifact: "spec", dir: &cwd, lang: store::ui_lang(), pictures };
    let page = tile_page(p, &src, &view, args.opt("--size"));
    let out = args.opt("--out").map(PathBuf::from).unwrap_or_else(|| store::proof_dir().join("spec.png"));
    let reviews = vec![critique::review(&page, 1, "spec")];
    let (_, pngs, ms) = render_all(p, &[page], |_| out.clone())?;
    Ok(report(p, "TILE", "spec", &reviews, json!({ "png": pngs, "render_ms": ms })))
}

fn cmd_tile(p: &mut Proofer, pictures: &Pictures, args: &Args) -> anyhow::Result<Value> {
    let id = args.pos(1).ok_or_else(|| anyhow::anyhow!("usage: os-proof tile <id> [--size WxH]"))?;
    let dir = store::artifact(id);
    let view = store::read_json(&dir.join("view.json"))?;
    let size = args.opt("--size").map(str::to_string).or_else(|| store::user_size(id));
    let src = Source { artifact: id, dir: &dir, lang: store::ui_lang(), pictures };
    let page = tile_page(p, &src, &view, size.as_deref());
    let out = args.opt("--out").map(PathBuf::from).unwrap_or_else(|| store::proof_dir().join(format!("{id}.png")));
    let reviews = vec![critique::review(&page, 1, id)];
    let (_, pngs, ms) = render_all(p, &[page], |_| out.clone())?;
    Ok(report(p, "TILE", &format!("tile:{id}"), &reviews, json!({ "png": pngs, "render_ms": ms })))
}

/// A deck by artifact id or file path: the deck, its folder (assets/, thumbs/) and its name.
struct DeckFile {
    deck: Value,
    dir: PathBuf,
    name: String,
    /// Loaded from ~/artifacts/<id>/ (thumbs are written there) rather than from a loose file.
    artifact: bool,
}

fn load_deck(arg: &str) -> anyhow::Result<DeckFile> {
    let file = Path::new(arg);
    if arg.ends_with(".json") && file.is_file() {
        let name = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "deck".into());
        let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
        Ok(DeckFile { deck: store::read_json(file)?, dir, name, artifact: false })
    } else {
        let dir = store::artifact(arg);
        Ok(DeckFile { deck: store::read_json(&dir.join("deck.json"))?, dir, name: arg.to_string(), artifact: true })
    }
}

fn cmd_slide(p: &mut Proofer, pictures: &Pictures, args: &Args) -> anyhow::Result<Value> {
    let usage = || anyhow::anyhow!("usage: os-proof slide <deck> <n>");
    let d = load_deck(args.pos(1).ok_or_else(usage)?)?;
    let n: usize = args.pos(2).and_then(|n| n.parse().ok()).ok_or_else(usage)?;
    let count = deck::slides(&d.deck).len();
    anyhow::ensure!(n >= 1 && n <= count, "slide {n} out of range (1..{count})");
    let src = Source { artifact: &d.name, dir: &d.dir, lang: deck::lang(&d.deck), pictures };
    let page = deck::page(&d.deck, n - 1, &p.measure, &src);
    let reviews = vec![critique::review(&page, n, &deck::name(&deck::slides(&d.deck)[n - 1]))];
    let out = args.opt("--out").map(PathBuf::from).unwrap_or_else(|| store::proof_dir().join(format!("{}-{n:02}.png", d.name)));
    let (_, pngs, ms) = render_all(p, &[page], |_| out.clone())?;
    Ok(report(p, "SLIDE", &format!("slide:{}:{n}", d.name), &reviews, json!({ "png": pngs, "render_ms": ms })))
}

fn cmd_deck(p: &mut Proofer, pictures: &Pictures, args: &Args) -> anyhow::Result<Value> {
    let d = load_deck(args.pos(1).ok_or_else(|| anyhow::anyhow!("usage: os-proof deck <deck> [--pdf [out]]"))?)?;
    let src = Source { artifact: &d.name, dir: &d.dir, lang: deck::lang(&d.deck), pictures };
    let pages = deck::pages(&d.deck, &p.measure, &src);
    let reviews: Vec<Review> = deck::slides(&d.deck).iter().zip(&pages).enumerate().map(|(i, (s, pg))| critique::review(pg, i + 1, &deck::name(s))).collect();
    let thumbs = if d.artifact { d.dir.join("thumbs") } else { store::proof_dir().join(&d.name) };
    let (imgs, pngs, ms) = render_all(p, &pages, |i| thumbs.join(format!("{:02}.png", i + 1)))?;
    let mut extra = json!({ "png": pngs, "render_ms": ms });
    if args.flag("--pdf") {
        let title = d.deck["title"].as_str().unwrap_or(&d.name).to_string();
        let out = args.opt("--pdf").map(PathBuf::from).unwrap_or_else(|| store::home().join("Documents").join(format!("{}.pdf", d.name)));
        let notes = export(&d.deck, &title, &out, imgs.into_iter().zip(pages).collect())?;
        extra["pdf"] = json!(out.display().to_string());
        extra["notes"] = json!(notes.display().to_string());
    }
    Ok(report(p, "SLIDE", &format!("deck:{}", d.name), &reviews, extra))
}

/// Writes the PDF and `<title>.notes.md` next to it, moving existing files into the attic first.
/// Returns the notes path.
fn export(deck: &Value, title: &str, out: &Path, pages: Vec<(image::RgbaImage, Page)>) -> anyhow::Result<PathBuf> {
    let notes = out.with_file_name(format!("{}.notes.md", title.replace('/', "-")));
    for path in [out, notes.as_path()] {
        if path.exists() {
            store::to_attic(path, "replaced by a new deck export")?;
        }
    }
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    pdf::write(out, title, &pages)?;
    std::fs::write(&notes, pdf::notes(deck))?;
    Ok(notes)
}

/// Desktop-level lint over the tiles' specs and reviews.
fn desktop_lint(views: &[(String, Value)], pages: &[Page], reviews: &[Review]) -> Vec<String> {
    let mut out = Vec::new();
    let mut types: std::collections::BTreeMap<String, usize> = Default::default();
    for (_, v) in views {
        let spec = &v["spec"];
        let ty = match flow::ty(spec) {
            "Stack" | "Card" | "Grid" => flow::ty(&spec["children"][0]),
            other => other,
        };
        if !ty.is_empty() {
            *types.entry(ty.to_string()).or_default() += 1;
        }
    }
    for (t, n) in types {
        if n > 3 {
            out.push(format!("SAME TYPE {n} tiles lead with {t} (max 3)"));
        }
    }
    if !reviews.is_empty() && !reviews.iter().any(|r| r.hero) {
        out.push("NO HERO TILE nothing on the desktop reads first".into());
    }
    let ceramic = views.iter().filter(|(_, v)| v["material"].as_str() == Some("ceramic") || v["spec"]["material"].as_str() == Some("ceramic")).count();
    if ceramic > views.len().div_ceil(6) {
        out.push(format!("CERAMIC {ceramic} tiles (max 1 per 6)"));
    }
    let red: Vec<&str> = views.iter().zip(pages).filter(|(_, p)| p.red_items() > 0).map(|((id, _), _)| id.as_str()).collect();
    if red.len() > 2 {
        out.push(format!("RED SPREAD on {} tiles ({}): keep red for the one that needs you", red.len(), red.join(", ")));
    }
    out
}

fn cmd_desktop(p: &mut Proofer, pictures: &Pictures) -> anyhow::Result<Value> {
    let lang = store::ui_lang();
    let mut views = Vec::new();
    let mut pages = Vec::new();
    for id in store::desktop_order() {
        let dir = store::artifact(&id);
        let Ok(view) = store::read_json(&dir.join("view.json")) else { continue };
        if view["kind"].as_str() == Some("deck") || !view["spec"].is_object() {
            continue;
        }
        let src = Source { artifact: &id, dir: &dir, lang, pictures };
        pages.push(tile_page(p, &src, &view, store::user_size(&id).as_deref()));
        views.push((id, view));
    }
    let reviews: Vec<Review> = pages.iter().enumerate().map(|(i, pg)| critique::review(pg, i + 1, &views[i].0)).collect();
    let lints = desktop_lint(&views, &pages, &reviews);
    let (_, pngs, ms) = render_all(p, &pages, |i| store::proof_dir().join("desktop").join(format!("{}.png", views[i].0)))?;
    let mut out = report(p, "TILE", "desktop", &reviews, json!({ "png": pngs, "render_ms": ms, "desktop_lints": lints }));
    let mut text = out["text"].as_str().unwrap_or("").to_string();
    for l in &lints {
        text.push_str(&format!("DESKTOP LINT: {l}\n"));
    }
    out["text"] = json!(text);
    Ok(out)
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args = Args(std::env::args().skip(1).collect());
    let command = args.pos(0).unwrap_or("").to_string();
    if !matches!(command.as_str(), "spec" | "tile" | "slide" | "deck" | "desktop") {
        eprintln!("usage: os-proof spec|tile|slide|deck|desktop … (see the header of main.rs)");
        std::process::exit(2);
    }
    let mut p = Proofer::new();
    let pictures = Pictures::new();
    let result = match command.as_str() {
        "spec" => cmd_spec(&mut p, &pictures, &args),
        "tile" => cmd_tile(&mut p, &pictures, &args),
        "slide" => cmd_slide(&mut p, &pictures, &args),
        "deck" => cmd_deck(&mut p, &pictures, &args),
        _ => cmd_desktop(&mut p, &pictures),
    };
    let (line, code) = match result {
        Ok(report) => (serde_json::to_string_pretty(&report).unwrap_or_default(), 0),
        Err(e) => (json!({ "error": e.to_string() }).to_string(), 1),
    };
    let mut stdout = std::io::stdout();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
    // Leave without running exit handlers: a Vulkan driver's teardown can crash after the work is
    // done (dzn under WSL segfaults there), and the caller reads the exit status.
    extern "C" {
        fn _exit(code: i32) -> !;
    }
    // SAFETY: stdout is flushed and every file was written and closed above; _exit only ends the process.
    unsafe { _exit(code) }
}

#[cfg(test)]
mod fixtures {
    use serde_json::Value;

    pub fn q4() -> Value {
        serde_json::from_str(include_str!("../fixtures/q4.json")).unwrap()
    }
    pub fn weak() -> Value {
        serde_json::from_str(include_str!("../fixtures/weak.json")).unwrap()
    }
    pub fn tr() -> Value {
        serde_json::from_str(include_str!("../fixtures/ozet-tr.json")).unwrap()
    }
}
