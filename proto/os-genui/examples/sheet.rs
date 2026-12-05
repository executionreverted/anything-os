//! Renders every component fixture offscreen, framed the way a desktop tile shows it, and checks it.
//!
//!   cargo run --example sheet [-- OUT_DIR [NAME_FILTER]]
//!
//! Each `fixtures/components/<name>.json` holds `{"size": "2x1", "spec": {...}}`, optionally with
//! `"data"` (bound into the spec like a live source's JSON), `"state"` (the tile's state.json, as the
//! user left its interactive components) and `"lang": "tr"`. The sheet writes
//! `<OUT_DIR>/<name>.png` (one tile on the shell's grid: cell 208 × 168 px, gap 14) plus
//! `<OUT_DIR>/sheet.png` with all of them, and prints one line per fixture: size, render time, red
//! pixels, the layout estimate and the lints the renderer reported.
//!
//! Checks: a fixture without a red source (no R2 prop, no unknown type) has no red pixel, and one
//! with a red source shows some. A failed check makes the run exit 1 (2 when it cannot run).
//! No display is needed: GPUI's headless app renders with wgpu (lavapipe works). `GENUI_TIER=lean`
//! renders the Lean tier; `GENUI_STAGE=skeleton` or `GENUI_STAGE=0.4` renders live generation (the
//! skeleton, or the content resolving at that progress). `GENUI_CLOCK=2.5` draws element motion
//! (marquee, rotate, typewriter) as it stands 2.5 s into its clock; without it elements are still.
use gpui::{div, prelude::*, px, size, AnyWindowHandle, AppContext, Context, HeadlessAppContext, PlatformTextSystem, Window};
use image::RgbaImage;
use os_genui::{check, Clock, FixedMeasure, GenuiHost, ImageCache, ImageState, Lang, Lint, Look, MenuExtra, Palette, Scope, Stage, Tier, COMPONENTS};
use os_ui::style;
use serde_json::Value;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The shell's grid (desktop.rs): column width on a 1920 px output, row height and gap.
const COL_W: f32 = 208.0;
const ROW_H: f32 = 168.0;
const GAP: f32 = 14.0;
/// Space around the tile in each PNG.
const MARGIN: f32 = 16.0;
/// The shell's tile chrome (os-shell tile.rs): header strip, body paddings, the gap and the footer line.
const HEADER_H: f32 = 34.0;
const PAD_X: f32 = 20.0;
const PAD_TOP: f32 = 14.0;
const PAD_BOTTOM: f32 = 17.0;
const BODY_GAP: f32 = 12.0;
const FOOTER_H: f32 = 14.0;

/// One fixture rendered as a tile. It is also the renderer's host.
struct Tile {
    name: String,
    title: String,
    spec: Value,
    state: Value,
    tile: (f32, f32),
    pal: Palette,
    lang: Lang,
    tier: Tier,
    body: Cell<(f32, f32)>,
    lints: Rc<RefCell<Vec<String>>>,
    images: ImageCache,
    artifacts: PathBuf,
}

impl Tile {
    /// The body box inside the tile frame (the same arithmetic as the shell's tile.rs `body_box`).
    fn body_box(&self) -> (f32, f32) {
        let (w, h) = self.tile;
        (w - 2.0 * (PAD_X + 1.0), h - 2.0 - HEADER_H - 1.0 - PAD_TOP - BODY_GAP - FOOTER_H - PAD_BOTTOM)
    }
}

impl GenuiHost for Tile {
    fn body(&self) -> (f32, f32) {
        self.body.get()
    }

    fn set_body(&self, body: (f32, f32)) {
        self.body.set(body);
    }

    fn changed_prev(&self, _key: &str, _value: &str) -> Option<String> {
        None
    }

    fn clock(&self, _artifact: &str, _key: &str) -> Option<Clock> {
        std::env::var("GENUI_CLOCK").ok()?.parse().ok().map(|age| Clock { age, live: false, reduce: false })
    }

    fn on_prompt(&mut self, _artifact: String, _prompt: String, _confirm: Option<String>, _cx: &mut Context<Self>) {}

    fn on_item(&mut self, _text: String, _cx: &mut Context<Self>) {}

    fn on_menu(&mut self, _menu: MenuExtra) {}

    fn state(&self, _artifact: &str) -> Option<&Value> {
        Some(&self.state)
    }

    fn image_path(&self, artifact: &str, src: &str, look: Look) -> ImageState {
        self.images.get_look(artifact, &self.artifacts.join(artifact), src, look)
    }

    fn lint(&self, lint: Lint) {
        let line = lint.to_string();
        let mut lints = self.lints.borrow_mut();
        if !lints.contains(&line) {
            lints.push(line);
        }
    }

    fn tier(&self) -> Tier {
        self.tier
    }
}

impl Render for Tile {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let (w, h) = self.tile;
        let (bw, bh) = self.body_box();
        self.body.set((bw, bh));
        let scope = Scope { artifact: &self.name, compact: true, pal, lang: self.lang, stage: stage(), update: os_genui::Update::Roll };
        let body = os_genui::render_spec(&*self, &self.spec, &self.name, &scope, cx);
        // The shell's tile chrome (tile.rs): a header strip with the name and the hue chip, a seam, the
        // padded body and the footer's reserved line.
        let header = div()
            .flex_none()
            .h(px(HEADER_H))
            .px(px(PAD_X))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_family(style::mono())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(11.0))
                    .text_color(pal.fg)
                    .child(os_genui::sentence(&self.title, self.lang)),
            )
            .child(div().flex_none().size(px(8.0)).border_1().border_color(pal.faint));
        div().size_full().bg(style::bg()).p(px(MARGIN)).child(
            div()
                .w(px(w))
                .h(px(h))
                .flex()
                .flex_col()
                .rounded(px(style::RADIUS))
                .bg(pal.bg)
                .border_1()
                .border_color(pal.edge)
                .overflow_hidden()
                .child(header)
                .child(div().flex_none().h(px(1.0)).bg(pal.rule))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap(px(BODY_GAP))
                        .pt(px(PAD_TOP))
                        .px(px(PAD_X))
                        .pb(px(PAD_BOTTOM))
                        .child(div().w(px(bw)).h(px(bh)).overflow_hidden().child(body))
                        .child(div().flex_none().h(px(FOOTER_H))),
                ),
        )
    }
}

/// Geist, or Inter and JetBrains Mono, when they are installed (as in the image), else the system fonts.
fn text_system() -> (Arc<dyn PlatformTextSystem>, bool) {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                let n = n.replace([' ', '_'], "");
                (n.starts_with("Inter") || n.starts_with("JetBrainsMono") || n.starts_with("Geist")) && (n.ends_with(".ttf") || n.ends_with(".otf"))
            }) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(Path::new("/usr/share/fonts"), &mut files);
    if let Some(home) = std::env::var_os("HOME") {
        walk(&Path::new(&home).join(".local/share/fonts"), &mut files);
    }
    let ts: Arc<dyn PlatformTextSystem> = Arc::new(gpui_wgpu::CosmicTextSystem::new(style::sans()));
    let bytes: Vec<Cow<'static, [u8]>> = files.iter().filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect();
    let found = !bytes.is_empty();
    if let Err(e) = ts.add_fonts(bytes) {
        eprintln!("sheet: loading fonts failed: {e}");
    }
    (ts, found)
}

/// The live-generation stage asked for with GENUI_STAGE (Done without it).
fn stage() -> Stage {
    match std::env::var("GENUI_STAGE").as_deref() {
        Ok("skeleton") => Stage::Skeleton,
        Ok(p) => p.parse().map_or(Stage::Done, Stage::Resolve),
        Err(_) => Stage::Done,
    }
}

fn parse_size(s: &str) -> (u32, u32) {
    let mut it = s.split('x').filter_map(|n| n.trim().parse::<u32>().ok());
    match (it.next(), it.next()) {
        (Some(w), Some(h)) => (w.clamp(1, 6), h.clamp(1, 3)),
        _ => (2, 1),
    }
}

fn tile_px((w, h): (u32, u32)) -> (f32, f32) {
    (w as f32 * COL_W + (w as f32 - 1.0) * GAP, h as f32 * ROW_H + (h as f32 - 1.0) * GAP)
}

/// Does the spec ask for red anywhere: an R2 source, or an unknown type (the NEEDS-YOU marker)?
fn expects_red(el: &Value) -> bool {
    let ty = el.get("type").and_then(Value::as_str).unwrap_or("");
    check::wants_red(el) || !COMPONENTS.contains(&ty) || el.get("children").and_then(Value::as_array).is_some_and(|c| c.iter().any(expects_red))
}

/// Pixels that read as the accent red: clearly more red than green or blue. Grayscale ink never does.
fn red_pixels(img: &RgbaImage) -> usize {
    img.pixels().filter(|p| p.0[0] as i32 - (p.0[1].max(p.0[2]) as i32) > 48).count()
}

fn image_srcs(el: &Value, pal: &Palette, out: &mut Vec<(String, Look)>) {
    let src = |k: &str| el["props"][k].as_str().unwrap_or("").to_string();
    let look = Look::of(el).inked(pal.fg, pal.bg);
    match el.get("type").and_then(Value::as_str) {
        Some("Image") | Some("Avatar") => out.push((src("src"), look)),
        Some("LinkCard") => out.push((src("image"), look)),
        Some("NowPlaying") => out.push((src("art"), look)),
        _ => {}
    }
    for c in el.get("children").and_then(Value::as_array).into_iter().flatten() {
        image_srcs(c, pal, out);
    }
}

/// A test picture for the Image fixture: a diagonal ramp with a bright disc.
fn write_test_image(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let img = image::GrayImage::from_fn(480, 240, |x, y| {
        let ramp = (x + y) as f32 / 720.0;
        let (dx, dy) = (x as f32 - 330.0, y as f32 - 110.0);
        let disc = if dx * dx + dy * dy < 70.0 * 70.0 { 0.35 } else { 0.0 };
        image::Luma([((ramp * 0.75 + disc).min(1.0) * 255.0) as u8])
    });
    img.save(dir.join("ramp.png")).map_err(std::io::Error::other)
}

/// Starts every image the spec shows and waits (up to 5 s) until each is ready or failed.
fn warm_images(cache: &ImageCache, artifacts: &Path, name: &str, spec: &Value, pal: &Palette) {
    let mut srcs = Vec::new();
    image_srcs(spec, pal, &mut srcs);
    let deadline = Instant::now() + Duration::from_secs(5);
    for (src, look) in srcs {
        while cache.get_look(name, &artifacts.join(name), &src, look) == ImageState::Pending && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn render(cx: &mut HeadlessAppContext, tile: Tile) -> anyhow::Result<RgbaImage> {
    let (w, h) = tile.tile;
    let window = cx.open_window(size(px(w + 2.0 * MARGIN), px(h + 2.0 * MARGIN)), |_, cx| cx.new(|_| tile))?;
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    // The first frame starts image decoding; the second one shows the pictures.
    cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))?;
    cx.run_until_parked();
    let image = cx.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let image = window.render_to_image();
        window.remove_window();
        image
    })??;
    cx.run_until_parked();
    Ok(image)
}

/// All tiles on one page, three per row (GENUI_SHEET_COLS for more), for review.
fn contact_sheet(shots: &[RgbaImage]) -> RgbaImage {
    let cols = std::env::var("GENUI_SHEET_COLS").ok().and_then(|c| c.parse().ok()).unwrap_or(3usize).max(1);
    let cell_w = shots.iter().map(RgbaImage::width).max().unwrap_or(1);
    let rows: Vec<&[RgbaImage]> = shots.chunks(cols).collect();
    let heights: Vec<u32> = rows.iter().map(|r| r.iter().map(RgbaImage::height).max().unwrap_or(0)).collect();
    let mut sheet = RgbaImage::from_pixel(cell_w * cols as u32, heights.iter().sum::<u32>().max(1), image::Rgba([0, 0, 0, 255]));
    let mut y = 0;
    for (row, h) in rows.iter().zip(&heights) {
        for (i, shot) in row.iter().enumerate() {
            image::imageops::overlay(&mut sheet, shot, (i as u32 * cell_w) as i64, y as i64);
        }
        y += h;
    }
    sheet
}

fn main() {
    env_logger::init();
    let (ts, own_fonts) = text_system();
    let mut cx = HeadlessAppContext::with_platform(ts, Arc::new(()), gpui_platform::current_headless_renderer);
    println!("fonts: {}", if own_fonts { "Inter + JetBrains Mono" } else { "system fallback" });
    let code = match run(&mut cx) {
        Ok(failed) if failed.is_empty() => 0,
        Ok(failed) => {
            eprintln!("red check failed: {}", failed.join(", "));
            1
        }
        Err(e) => {
            eprintln!("sheet: {e:#}");
            2
        }
    };
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    // The GPU driver's threads outlive the headless app, and the library destructors that a normal
    // exit runs crash under them (SIGSEGV on WSL's D3D12 driver), which would hide the result.
    // Everything is written, so leave without them.
    // SAFETY: `_exit` ends the process at once; nothing runs after it.
    unsafe { libc::_exit(code) }
}

/// Renders and checks the fixtures; returns the ones that failed the red check.
fn run(cx: &mut HeadlessAppContext) -> anyhow::Result<Vec<String>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args.first().map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("os-genui-sheet"));
    let filter = args.get(1).cloned().unwrap_or_default();
    let tier = if std::env::var("GENUI_TIER").as_deref() == Ok("lean") { Tier::Lean } else { Tier::Full };
    // GENUI_FIXTURES: another folder of fixtures (the catalog's previews, written by a script).
    let fixtures = std::env::var("GENUI_FIXTURES").map(PathBuf::from).unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/components"));
    let artifacts = out.join("artifacts");
    std::fs::create_dir_all(&out)?;

    let mut paths: Vec<PathBuf> = std::fs::read_dir(&fixtures)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter(|p| p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.contains(&filter)))
        .collect();
    paths.sort();

    let images = ImageCache::new(out.join("img-cache"), out.clone());

    let mut shots = Vec::new();
    let mut failed = Vec::new();
    for path in &paths {
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        let lang = if fixture["lang"].as_str() == Some("tr") { Lang::Tr } else { Lang::En };
        let state = fixture.get("state").cloned().unwrap_or(Value::Null);
        let spec = os_genui::bind::bind(&fixture["spec"], fixture.get("data"), Some(&state), lang);
        let pal = Palette::cell(os_genui::cell_state(&spec));
        write_test_image(&artifacts.join(&name).join("assets"))?;
        warm_images(&images, &artifacts, &name, &spec, &pal);

        let grid = parse_size(fixture["size"].as_str().unwrap_or("2x1"));
        let lints = Rc::new(RefCell::new(Vec::new()));
        let tile = Tile {
            name: name.clone(),
            title: fixture["title"].as_str().unwrap_or(&name).to_string(),
            spec: spec.clone(),
            state,
            tile: tile_px(grid),
            pal,
            lang,
            tier,
            body: Cell::new((0.0, 0.0)),
            lints: lints.clone(),
            images: images.clone(),
            artifacts: artifacts.clone(),
        };
        let (bw, bh) = tile.body_box();
        let est = os_genui::estimate(&spec, bw, true, &FixedMeasure::default());
        let started = Instant::now();
        let shot = render(cx, tile)?;
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        shot.save(out.join(format!("{name}.png")))?;

        let red = red_pixels(&shot);
        let want_red = expects_red(&spec);
        let ok = want_red == (red > 0);
        if !ok {
            failed.push(name.clone());
        }
        let lints = lints.borrow();
        println!(
            "{} {name:<22} {}x{} {ms:>6.1} ms  red {red:>5}{}  est {:.0}/{:.0} px{}{}",
            if ok { "ok  " } else { "FAIL" },
            grid.0,
            grid.1,
            if want_red { " (expected)" } else { "" },
            est.h,
            bh,
            if est.clipped(bh) { " clipped" } else { "" },
            if lints.is_empty() { String::new() } else { format!("  lint: {}", lints.join(" · ")) },
        );
        shots.push(shot);
    }
    contact_sheet(&shots).save(out.join("sheet.png"))?;
    println!("{} fixtures -> {}", shots.len(), out.display());
    Ok(failed)
}
