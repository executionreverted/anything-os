//! Image: a picture, Bayer-dithered (os_ui::dither, 8 × 8) to two tones by default, the surface's ink
//! and the surface itself (a plate's ink and the plate), or in full colour for photos and art.
//!   {"type":"Image","props":{"src":"assets/photo.jpg","tone":"mono|color","dither":true,"fit":"cover|contain","caption":"…"}}
//! `tone: "mono"` (default) draws grayscale, dithered unless `dither: false`; `tone: "color"` keeps the
//! colours (cover art, photos the user asked to see as they are). `src` may be a `{{binding}}`: when a
//! live source changes it, the new picture loads in the background and the old one stays cached.
//! `run` (an allowed argv, action.rs) makes the picture a key, `label` its tooltip:
//!   {"type":"Image","props":{"src":"/usr/share/os/images/dot.png","run":["xdg-open","file:///usr/share/os/guide/index.html"]}}
//!
//! Sources ([`resolve`]):
//! - https URLs (at most 8 MB, 15 s timeout);
//! - local files (a path, `~/…` or a `file://` URL, percent-decoded) under ~/Pictures, ~/Documents or
//!   the artifact's own `assets/` folder (relative paths resolve there), and the OS's own pictures
//!   ([`SYSTEM_IMAGES`]: the dot mark, read-only system files);
//! - media-player art (MPRIS `mpris:artUrl`): files under ~/.cache or /tmp, only when they are
//!   regular files owned by the user, at most 8 MB, with an image extension (or none, as Chromium
//!   writes them); the bytes must decode as an image.
//! An empty `src` (or one still waiting for its data, "…") draws a quiet empty frame.
//! Processed images are cached as PNG at ~/.cache/os/img/<sha256>.png; loading happens off the
//! render thread.
use crate::check::Lint;
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{div, img, prelude::*, px, AnyElement, Context, ObjectFit, StyledImage};
use image::{imageops, DynamicImage, GrayImage, RgbaImage};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const MAX_REMOTE_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_LOCAL_BYTES: u64 = 64 * 1024 * 1024;
/// Player art (under ~/.cache or /tmp) is small; anything bigger is not cover art.
pub const MAX_ART_BYTES: u64 = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);
/// Dithering works on a downscaled picture so the dots stay visible, then scales up without smoothing.
const DITHER_EDGE: u32 = 360;
const DITHER_UPSCALE: u32 = 3;
/// Undithered images are kept at most this long on their long edge.
const PLAIN_EDGE: u32 = 1600;
/// Extensions a player-art file may have (or none at all).
const ART_EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "png", "webp", "gif", "bmp"];
/// The directory outside the home folder where players write their art.
pub const ART_TMP: &str = "/tmp";
/// The OS's own pictures (image/rootfs/usr/share/os/images): any tile may show them.
pub const SYSTEM_IMAGES: &str = "/usr/share/os/images";

#[derive(Clone, Debug, PartialEq)]
pub enum ImageState {
    Ready(PathBuf),
    Pending,
    Failed(String),
}

/// The two tones of a dithered picture, RGBA.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tones {
    pub ink: [u8; 4],
    pub paper: [u8; 4],
    /// The ink is lighter than the surface (graphite): it prints the picture's light parts, so the
    /// picture reads the right way round.
    pub light_ink: bool,
}

impl Tones {
    /// Printed matter on its own: near-black ink on near-white paper (slides, proofs).
    pub const PRINT: Tones = Tones { ink: [0x14, 0x14, 0x14, 0xff], paper: [0xf2, 0xf2, 0xf2, 0xff], light_ink: false };

    /// `ink` on a transparent paper, so `surface` under the picture (the tile, its plate) is the
    /// second tone.
    pub fn on(ink: gpui::Rgba, surface: gpui::Rgba) -> Tones {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let lum = |p: gpui::Rgba| 0.2126 * p.r + 0.7152 * p.g + 0.0722 * p.b;
        Tones { ink: [c(ink.r), c(ink.g), c(ink.b), 0xff], paper: [0, 0, 0, 0], light_ink: lum(ink) > lum(surface) }
    }
}

/// How a picture is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Look {
    /// Two-tone Bayer dither (the default printed look).
    Dither(Tones),
    /// Plain grayscale.
    Gray,
    /// Full colour (`tone: "color"`).
    Color,
}

impl Look {
    /// The look an Image element asks for: `tone` first, then `dither` (default true).
    pub fn of(el: &Value) -> Look {
        if props::s(el, "tone") == "color" {
            Look::Color
        } else if props::flag_or(el, "dither", true) {
            Look::Dither(Tones::PRINT)
        } else {
            Look::Gray
        }
    }

    /// A dithered look printed in `ink` on `surface`; other looks stay.
    pub fn inked(self, ink: gpui::Rgba, surface: gpui::Rgba) -> Look {
        match self {
            Look::Dither(_) => Look::Dither(Tones::on(ink, surface)),
            other => other,
        }
    }

    fn tag(self) -> Vec<u8> {
        match self {
            Look::Gray => vec![0],
            Look::Dither(t) => [&[1u8][..], &t.ink, &t.paper, &[u8::from(t.light_ink)]].concat(),
            Look::Color => vec![2],
        }
    }
}

/// Where an image comes from, after the source policy.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    Remote(String),
    Local(PathBuf),
}

/// A `src` with nothing to show yet: empty, or a binding still waiting for its data.
pub fn is_blank(src: &str) -> bool {
    matches!(src.trim(), "" | "…")
}

/// Decodes `%XX` escapes of a file:// URL path (invalid escapes stay as written).
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The user's picture folder: XDG_PICTURES_DIR from ~/.config/user-dirs.dirs, else ~/Pictures.
pub fn pictures_dir(home: &Path) -> PathBuf {
    std::fs::read_to_string(home.join(".config/user-dirs.dirs"))
        .ok()
        .and_then(|text| {
            text.lines().find_map(|l| {
                let v = l.trim().strip_prefix("XDG_PICTURES_DIR=")?.trim_matches('"');
                Some(match v.strip_prefix("$HOME") {
                    Some(rest) => home.join(rest.trim_start_matches('/')),
                    None => PathBuf::from(v),
                })
            })
        })
        // Only a folder in the home folder (not the home folder itself) is a picture folder.
        .filter(|p| p.starts_with(home) && p != home)
        .unwrap_or_else(|| home.join("Pictures"))
}

/// Applies the source policy: https only; local files only under the allowed roots (the picture folder
/// is ~/Pictures and XDG_PICTURES_DIR). `tmp` is
/// [`ART_TMP`] outside tests.
pub fn resolve(src: &str, artifact_dir: &Path, home: &Path, tmp: &Path) -> Result<Origin, String> {
    resolve_with(src, artifact_dir, home, tmp, Path::new(SYSTEM_IMAGES))
}

/// [`resolve`] with the OS's picture folder at `system` (tests).
fn resolve_with(src: &str, artifact_dir: &Path, home: &Path, tmp: &Path, system: &Path) -> Result<Origin, String> {
    let src = src.trim();
    if is_blank(src) {
        return Err("no src".into());
    }
    if src.starts_with("https://") {
        return Ok(Origin::Remote(src.to_string()));
    }
    if src.starts_with("http://") {
        return Err("http is not allowed, use https".into());
    }
    let local = match src.strip_prefix("file://") {
        // file:///path (an empty host) or file://localhost/path.
        Some(rest) => percent_decode(rest.strip_prefix("localhost").unwrap_or(rest)),
        None => src.to_string(),
    };
    if local.contains("://") {
        return Err("unsupported scheme".into());
    }
    let path = match local.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if Path::new(&local).is_absolute() => PathBuf::from(&local),
        None => artifact_dir.join(&local),
    };
    let real = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    let under = |roots: &[PathBuf]| roots.iter().filter_map(|r| r.canonicalize().ok()).any(|r| real.starts_with(r));
    if under(&[home.join("Pictures"), pictures_dir(home), home.join("Documents"), artifact_dir.join("assets"), system.to_path_buf()]) {
        return Ok(Origin::Local(real));
    }
    if under(&[home.join(".cache"), tmp.to_path_buf()]) {
        return player_art(&real, home).map(|()| Origin::Local(real));
    }
    Err(format!("{} is outside ~/Pictures, ~/Documents, the artifact's assets, the OS's pictures and player art (~/.cache, /tmp)", path.display()))
}

/// The extra rules for media-player art under ~/.cache or /tmp. "Owned by the user" means owned by
/// whoever owns the home folder.
fn player_art(path: &Path, home: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    if meta.len() > MAX_ART_BYTES {
        return Err(format!("{} is larger than {} MB", path.display(), MAX_ART_BYTES / (1024 * 1024)));
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase());
    if ext.as_deref().is_some_and(|e| !ART_EXTENSIONS.contains(&e)) {
        return Err(format!("{} is not an image file", path.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let owner = std::fs::metadata(home).map(|m| m.uid()).map_err(|e| e.to_string())?;
        if meta.uid() != owner {
            return Err(format!("{} belongs to another user", path.display()));
        }
    }
    Ok(())
}

/// The picture in two tones (os_ui::dither: contrast-stretched, Bayer 8 × 8).
pub fn dither(src: &GrayImage, tones: Tones) -> RgbaImage {
    let (w, h) = src.dimensions();
    let mut lum = src.as_raw().clone();
    os_ui::dither::stretch(&mut lum);
    if tones.light_ink {
        lum.iter_mut().for_each(|l| *l = 255 - *l);
    }
    let px = os_ui::dither::two_tone(&lum, w as usize, h as usize, tones.ink, tones.paper);
    RgbaImage::from_raw(w, h, px).unwrap_or_else(|| RgbaImage::new(w, h))
}

/// Downscales so the long edge is at most `edge`.
fn fit_edge(img: DynamicImage, edge: u32) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    if w.max(h) <= edge {
        return img;
    }
    let k = edge as f32 / w.max(h) as f32;
    img.resize_exact(((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1), imageops::FilterType::Triangle)
}

/// A picture with transparency is a mark (a logo, the OS's dot), drawn the way the shell draws a
/// workspace's logo: its opaque dark parts are the ink, its transparent parts leave the surface. Returns
/// the luminance to print (dark = ink: the darkness scaled by the opacity), None for an opaque picture.
fn mark(img: &DynamicImage) -> Option<GrayImage> {
    if !img.color().has_alpha() {
        return None;
    }
    let rgba = img.to_rgba8();
    if rgba.pixels().all(|p| p[3] == 255) {
        return None;
    }
    Some(GrayImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let lum = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32).round();
        let ink = (255.0 - lum) * a as f32 / 255.0;
        image::Luma([(255.0 - ink).round() as u8])
    }))
}

/// Decodes and prepares an image for its look.
pub fn process(bytes: &[u8], look: Look) -> Result<DynamicImage, String> {
    let decoded = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    Ok(match look {
        Look::Dither(tones) => {
            let fitted = fit_edge(decoded, DITHER_EDGE);
            let small = match mark(&fitted) {
                // A mark prints in the ink on any surface: never the light-ink reversal a photo gets.
                Some(luma) => dither(&luma, Tones { light_ink: false, ..tones }),
                None => dither(&fitted.to_luma8(), tones),
            };
            let (w, h) = small.dimensions();
            DynamicImage::ImageRgba8(imageops::resize(&small, w * DITHER_UPSCALE, h * DITHER_UPSCALE, imageops::FilterType::Nearest))
        }
        Look::Gray => DynamicImage::ImageLuma8(fit_edge(decoded, PLAIN_EDGE).to_luma8()),
        Look::Color => DynamicImage::ImageRgba8(fit_edge(decoded, PLAIN_EDGE).to_rgba8()),
    })
}

fn read_limited(mut r: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    r.by_ref().take(limit + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("larger than {} MB", limit / (1024 * 1024)));
    }
    Ok(bytes)
}

fn load(origin: &Origin) -> Result<Vec<u8>, String> {
    match origin {
        Origin::Remote(url) => {
            let agent = ureq::AgentBuilder::new().timeout(TIMEOUT).build();
            let resp = agent.get(url).set("User-Agent", "llm-first-os").call().map_err(|e| e.to_string())?;
            read_limited(resp.into_reader(), MAX_REMOTE_BYTES)
        }
        Origin::Local(path) => read_limited(std::fs::File::open(path).map_err(|e| e.to_string())?, MAX_LOCAL_BYTES),
    }
}

#[derive(Default)]
struct Inner {
    /// By request (artifact, src, look): the state the renderer sees.
    states: HashMap<String, ImageState>,
    /// Artifacts waiting for each request.
    waiting: HashMap<String, Vec<String>>,
    /// Artifacts whose image finished since the last `take_ready`.
    ready: Vec<String>,
}

/// Loads, processes and caches images for the renderer. Cheap to query every frame.
#[derive(Clone)]
pub struct ImageCache {
    dir: PathBuf,
    home: PathBuf,
    tmp: PathBuf,
    inner: Arc<Mutex<Inner>>,
    /// Called on the loading thread when an image finished (the host's redraw wakes then, not on a timer).
    ready_wake: Option<fn()>,
}

impl ImageCache {
    pub fn new(dir: PathBuf, home: PathBuf) -> Self {
        Self { dir, home, tmp: PathBuf::from(ART_TMP), inner: Arc::default(), ready_wake: None }
    }

    /// `wake` runs on the loading thread each time an image finished loading (or failed).
    pub fn on_ready(mut self, wake: fn()) -> Self {
        self.ready_wake = Some(wake);
        self
    }

    /// The user's cache: ~/.cache/os/img.
    pub fn for_home(home: PathBuf) -> Self {
        Self::new(home.join(".cache/os/img"), home)
    }

    /// A grayscale image, printed (dithered, dark ink on light paper) or plain (os-proof's slide pictures).
    pub fn get(&self, artifact: &str, artifact_dir: &Path, src: &str, dithered: bool) -> ImageState {
        self.get_look(artifact, artifact_dir, src, if dithered { Look::Dither(Tones::PRINT) } else { Look::Gray })
    }

    /// The state of an image; the first call for a source starts loading it in the background.
    /// A new `src` (a bound source moved on to the next track) is a new request; earlier ones stay
    /// cached in memory and on disk.
    pub fn get_look(&self, artifact: &str, artifact_dir: &Path, src: &str, look: Look) -> ImageState {
        let request = format!("{artifact}\n{src}\n{:?}", look.tag());
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(st) = inner.states.get(&request) {
            return st.clone();
        }
        let state = match resolve(src, artifact_dir, &self.home, &self.tmp) {
            Err(why) => ImageState::Failed(why),
            Ok(origin) => {
                let file = self.dir.join(format!("{}.png", cache_key(&origin, look)));
                if file.exists() {
                    ImageState::Ready(file)
                } else {
                    inner.waiting.entry(request.clone()).or_default().push(artifact.to_string());
                    self.spawn(request.clone(), origin, look, file);
                    ImageState::Pending
                }
            }
        };
        inner.states.insert(request, state.clone());
        state
    }

    /// Artifacts whose images finished loading (or failed) since the last call: they need a redraw.
    pub fn take_ready(&self) -> Vec<String> {
        std::mem::take(&mut self.inner.lock().unwrap_or_else(|e| e.into_inner()).ready)
    }

    fn spawn(&self, request: String, origin: Origin, look: Look, file: PathBuf) {
        let (inner, wake) = (self.inner.clone(), self.ready_wake);
        std::thread::spawn(move || {
            let result = load(&origin).and_then(|b| process(&b, look)).and_then(|img| {
                let dir = file.parent().ok_or("no cache dir")?;
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                let tmp = file.with_extension("tmp.png");
                img.save(&tmp).map_err(|e| e.to_string())?;
                std::fs::rename(&tmp, &file).map_err(|e| e.to_string())
            });
            let state = match result {
                Ok(()) => ImageState::Ready(file),
                Err(why) => {
                    log::warn!("[image] {origin:?}: {why}");
                    ImageState::Failed(why)
                }
            };
            let mut inner = inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.states.insert(request.clone(), state);
            let done = inner.waiting.remove(&request).unwrap_or_default();
            inner.ready.extend(done);
            drop(inner);
            if let Some(wake) = wake {
                wake();
            }
        });
    }
}

/// Content address of a processed image: the source (plus size and mtime for local files) and look.
fn cache_key(origin: &Origin, look: Look) -> String {
    let mut h = Sha256::new();
    match origin {
        Origin::Remote(url) => h.update(url.as_bytes()),
        Origin::Local(path) => {
            h.update(path.to_string_lossy().as_bytes());
            if let Ok(meta) = std::fs::metadata(path) {
                h.update(meta.len().to_le_bytes());
                if let Ok(t) = meta.modified().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).map_err(std::io::Error::other)) {
                    h.update(t.as_nanos().to_le_bytes());
                }
            }
        }
    }
    h.update(look.tag());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl<H: GenuiHost> Ren<'_, H> {
    pub(crate) fn image(&self, el: &Value, path: &str, cx: &mut Context<H>) -> AnyElement {
        let src = props::s(el, "src");
        // Printed in the surface's ink; the tile (or its plate) is the second tone.
        let look = Look::of(el).inked(self.pal().fg, self.pal().bg);
        let h = self.visual_h(el, 260.0) - if self.sc.compact && !props::s(el, "caption").is_empty() { 22.0 } else { 0.0 };
        let pal = self.pal();
        // A filled frame, not an outline: a border inside the tile's own would nest.
        let frame = || div().w_full().h(px(h)).rounded(px(10.0)).bg(pal.key);
        // `empty`: what a tile with no picture says (a folder with none, a picture not picked yet).
        let empty = props::text(el, "empty");
        // `edit`: the empty and the failed state carry one icon key that opens the tile's edit sheet at
        // that field, beside or under their line (a tile that asks the user for its picture).
        let field = props::s(el, "edit").trim().to_string();
        let mut pick = |d: gpui::Div| {
            if field.is_empty() {
                return d;
            }
            let act = crate::interact::Act::Local(crate::interact::Local::Edit(field.clone()));
            d.child(self.chip(format!("pick-{path}"), crate::text::word(crate::text::Word::Choose, self.sc.lang), "image", act, cx))
        };
        let picture = if is_blank(src) && !empty.is_empty() && !self.in_skeleton() {
            pick(crate::notice::notice(pal, crate::Notice::Empty, &empty, h < 120.0)).h(px(h)).into_any_element()
        } else if is_blank(src) || self.in_skeleton() {
            frame().into_any_element()
        } else {
            match self.host.image_path(self.sc.artifact, src, look) {
                // The picture fills its frame, placed absolutely: as a flex item gpui gives it the
                // picture's own aspect ratio, so a square one grew taller than the frame and showed only
                // its top band (the dot's middle never came into view).
                ImageState::Ready(path) => div()
                    .relative()
                    .w_full()
                    .h(px(h))
                    .child(
                        img(path)
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .rounded(px(10.0))
                            .object_fit(if props::s(el, "fit") == "contain" { ObjectFit::Contain } else { ObjectFit::Cover })
                            .grayscale(look == Look::Gray),
                    )
                    .into_any_element(),
                ImageState::Pending => frame().into_any_element(),
                ImageState::Failed(why) => {
                    self.host.lint(Lint::ImageFailed(format!("{src}: {why}")));
                    // The error state: the picture's file name, so the user knows which one.
                    let name = src.rsplit('/').next().unwrap_or(src);
                    let line = format!("{}: {name}", crate::text::word(crate::text::Word::CantOpen, self.sc.lang));
                    pick(crate::notice::notice(pal, crate::Notice::Error, &line, h < 120.0)).h(px(h)).into_any_element()
                }
            }
        };
        // `run`: the picture is a key that runs an allowed command (action.rs) when clicked, its `label` the
        // tooltip (the Home starter's dot mark opens the guide).
        let run = props::get(el, "run").map(crate::action::parse);
        if let Some(Err(why)) = &run {
            self.host.lint(Lint::Action(why.clone()));
        }
        let picture = match run {
            Some(Ok(run)) => {
                let key = format!("img-{path}");
                let artifact = self.sc.artifact.to_string();
                let label = props::text(el, "label");
                div()
                    .id(gpui::SharedString::from(key.clone()))
                    .cursor_pointer()
                    .when(!label.is_empty(), |d| d.tooltip(os_ui::icons::tip(label.clone())))
                    .child(picture)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this: &mut H, _e, _w, cx| {
                            // The picture handles its own press: the tile under it does not open.
                            cx.stop_propagation();
                            this.on_run(artifact.clone(), key.clone(), run.clone(), cx);
                        }),
                    )
                    .into_any_element()
            }
            _ => picture,
        };
        let caption = props::text(el, "caption");
        if caption.is_empty() {
            return picture;
        }
        div().flex().flex_col().gap(px(8.0)).child(picture).child(self.label(&caption)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Luma, Rgb, RgbImage};
    use serde_json::json;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-genui-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn wait_ready(cache: &ImageCache) {
        for _ in 0..300 {
            if !cache.take_ready().is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A mark on a transparent ground (the dot) prints its shape in the ink and leaves the rest to the
    /// surface, on paper and on graphite alike; an opaque picture keeps the photo rules.
    #[test]
    fn a_transparent_mark_prints_in_the_ink() {
        let mut dot = RgbaImage::new(32, 32);
        for (x, y, p) in dot.enumerate_pixels_mut() {
            *p = if (8..24).contains(&x) && (8..24).contains(&y) { image::Rgba([0x15, 0x15, 0x13, 255]) } else { image::Rgba([0x15, 0x15, 0x13, 0]) };
        }
        let mut bytes = Vec::new();
        DynamicImage::ImageRgba8(dot).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        let light = [0xec, 0xea, 0xe4, 0xff];
        for tones in [Tones::PRINT, Tones { ink: light, paper: [0, 0, 0, 0], light_ink: true }] {
            let out = process(&bytes, Look::Dither(tones)).unwrap().to_rgba8();
            let (w, h) = out.dimensions();
            assert_eq!(out.get_pixel(w / 2, h / 2).0, tones.ink, "the dot is ink");
            assert_eq!(out.get_pixel(1, 1).0, tones.paper, "the ground is the surface");
        }
        assert!(mark(&DynamicImage::ImageRgb8(RgbImage::new(4, 4))).is_none(), "an opaque picture is no mark");
        // The OS's own dot (the guide tile's picture): a round of ink in the middle, the corners bare.
        let shipped = include_bytes!("../../../image/rootfs/usr/share/os/images/dot.png");
        let out = process(shipped, Look::Dither(Tones::PRINT)).unwrap().to_rgba8();
        let (w, h) = out.dimensions();
        assert_eq!(out.get_pixel(w / 2, h / 2).0, Tones::PRINT.ink);
        assert_eq!(out.get_pixel(2, 2).0, Tones::PRINT.paper);
    }

    #[test]
    fn source_policy() {
        let home = temp("policy");
        let tmp = home.join("tmp-root");
        let art = home.join("artifacts/demo");
        std::fs::create_dir_all(art.join("assets")).unwrap();
        std::fs::create_dir_all(home.join("Pictures")).unwrap();
        std::fs::write(art.join("assets/a.png"), b"x").unwrap();
        std::fs::write(home.join("Pictures/p.png"), b"x").unwrap();
        std::fs::write(home.join("secret.png"), b"x").unwrap();
        assert!(matches!(resolve("assets/a.png", &art, &home, &tmp), Ok(Origin::Local(_))));
        assert!(matches!(resolve("~/Pictures/p.png", &art, &home, &tmp), Ok(Origin::Local(_))));
        assert!(resolve("~/secret.png", &art, &home, &tmp).is_err());
        assert!(resolve("assets/../../../secret.png", &art, &home, &tmp).is_err());
        assert!(resolve("http://example.com/a.png", &art, &home, &tmp).is_err());
        assert_eq!(resolve("https://example.com/a.png", &art, &home, &tmp), Ok(Origin::Remote("https://example.com/a.png".into())));
        assert!(resolve("ftp://x/y", &art, &home, &tmp).is_err());
        assert!(resolve("", &art, &home, &tmp).is_err());
        assert!(resolve("…", &art, &home, &tmp).is_err());
        // The OS's own pictures (the dot mark), and nothing beside them.
        let system = home.join("usr-share-os-images");
        std::fs::create_dir_all(&system).unwrap();
        std::fs::write(system.join("dot.png"), b"x").unwrap();
        let dot = format!("file://{}", system.join("dot.png").display());
        assert!(matches!(resolve_with(&dot, &art, &home, &tmp, &system), Ok(Origin::Local(_))));
        assert!(resolve_with(&format!("{}/../secret.png", system.display()), &art, &home, &tmp, &system).is_err());
        assert!(resolve(&dot, &art, &home, &tmp).is_err(), "only the real folder counts");
    }

    /// The picture folder XDG_PICTURES_DIR names is a picture folder too; one outside the home folder
    /// (or the home folder itself) is not.
    #[test]
    fn the_xdg_picture_folder_is_allowed() {
        let home = temp("xdg");
        let (tmp, art) = (home.join("tmp-root"), home.join("artifacts/demo"));
        std::fs::create_dir_all(home.join(".config")).unwrap();
        std::fs::create_dir_all(home.join("Bilder")).unwrap();
        std::fs::write(home.join("Bilder/p.jpg"), b"x").unwrap();
        assert_eq!(pictures_dir(&home), home.join("Pictures"));
        assert!(resolve("~/Bilder/p.jpg", &art, &home, &tmp).is_err());
        std::fs::write(home.join(".config/user-dirs.dirs"), "XDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_PICTURES_DIR=\"$HOME/Bilder\"\n").unwrap();
        assert_eq!(pictures_dir(&home), home.join("Bilder"));
        assert!(matches!(resolve("~/Bilder/p.jpg", &art, &home, &tmp), Ok(Origin::Local(_))));
        for odd in ["XDG_PICTURES_DIR=\"$HOME\"", "XDG_PICTURES_DIR=\"/etc\""] {
            std::fs::write(home.join(".config/user-dirs.dirs"), odd).unwrap();
            assert_eq!(pictures_dir(&home), home.join("Pictures"), "{odd}");
        }
    }

    #[test]
    fn player_art_rules() {
        let home = temp("art");
        let tmp = PathBuf::from(ART_TMP);
        let art = home.join("artifacts/demo");
        let cache = home.join(".cache/spotify/Storage");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("cover.jpg"), b"x").unwrap();
        std::fs::write(cache.join("ab67616d0000b273"), b"x").unwrap();
        std::fs::write(cache.join("prefs.txt"), b"x").unwrap();
        std::fs::write(cache.join("big.png"), vec![0u8; (MAX_ART_BYTES + 1) as usize]).unwrap();
        let url = format!("file://{}", cache.join("cover.jpg").display());
        assert!(matches!(resolve(&url, &art, &home, &tmp), Ok(Origin::Local(_))), "{url}");
        assert!(resolve(&format!("file://{}", cache.join("ab67616d0000b273").display()), &art, &home, &tmp).is_ok());
        assert!(resolve(&format!("file://{}", cache.join("prefs.txt").display()), &art, &home, &tmp).is_err());
        assert!(resolve(&format!("file://{}", cache.join("big.png").display()), &art, &home, &tmp).is_err());
        assert!(resolve(&format!("file://{}", cache.display()), &art, &home, &tmp).is_err());
        // Percent-encoded names (players escape spaces).
        std::fs::write(cache.join("my cover.png"), b"x").unwrap();
        assert!(resolve(&format!("file://{}/my%20cover.png", cache.display()), &art, &home, &tmp).is_ok());
        #[cfg(unix)]
        {
            let file = tmp.join(format!("os-genui-art-{}.jpg", std::process::id()));
            std::fs::write(&file, b"x").unwrap();
            assert!(resolve(&format!("file://{}", file.display()), &art, &home, &tmp).is_ok());
            let _ = std::fs::remove_file(file);
            assert!(resolve("file:///etc/passwd", &art, &home, &tmp).is_err());
        }
    }

    #[test]
    fn look_follows_tone_then_dither() {
        assert_eq!(Look::of(&json!({ "props": { "src": "x" } })), Look::Dither(Tones::PRINT));
        assert_eq!(Look::of(&json!({ "props": { "dither": false } })), Look::Gray);
        assert_eq!(Look::of(&json!({ "props": { "tone": "color", "dither": true } })), Look::Color);
        assert_eq!(Look::of(&json!({ "props": { "tone": "mono" } })), Look::Dither(Tones::PRINT));
        let (ink, paper) = (gpui::rgba(0x112233ff), gpui::rgba(0xf0f0e8ff));
        assert_eq!(Look::Dither(Tones::PRINT).inked(ink, paper), Look::Dither(Tones { ink: [0x11, 0x22, 0x33, 0xff], paper: [0, 0, 0, 0], light_ink: false }));
        assert_eq!(Look::Color.inked(ink, paper), Look::Color);
        assert_ne!(Look::Dither(Tones::on(ink, paper)).tag(), Look::Dither(Tones::PRINT).tag(), "each ink is its own cache entry");
        // Light ink on a dark surface prints the light parts.
        assert!(Tones::on(paper, ink).light_ink);
    }

    #[test]
    fn dither_keeps_mean_luminance() {
        let ramp = GrayImage::from_fn(64, 64, |x, _| Luma([(x * 4) as u8]));
        let d = dither(&ramp, Tones::PRINT);
        assert!(d.pixels().all(|p| p.0 == Tones::PRINT.ink || p.0 == Tones::PRINT.paper));
        let lit = d.pixels().filter(|p| p.0 == Tones::PRINT.paper).count() as f32 / (64.0 * 64.0);
        assert!((lit - 0.5).abs() < 0.05, "{lit}");
        // On a surface: ink and transparent paper only.
        let on = dither(&ramp, Tones::on(gpui::rgba(0x2050a0ff), gpui::rgba(0xffffffff)));
        assert!(on.pixels().all(|p| p.0 == [0x20, 0x50, 0xa0, 0xff] || p.0[3] == 0));
        // Light ink on graphite: the light end of the ramp is the inked one.
        let neg = dither(&ramp, Tones::on(gpui::rgba(0xf0f0f0ff), gpui::rgba(0x202020ff)));
        let inked = |img: &RgbaImage, x: u32| (0..64).filter(|&y| img.get_pixel(x, y).0[3] != 0).count();
        assert!(inked(&neg, 63) > inked(&neg, 0));
        assert!(inked(&on, 0) > inked(&on, 63));
    }

    #[test]
    fn cache_processes_local_files() {
        let home = temp("cache");
        let art = home.join("artifacts/demo");
        std::fs::create_dir_all(art.join("assets")).unwrap();
        GrayImage::from_fn(80, 40, |x, _| Luma([(x * 3) as u8])).save(art.join("assets/ramp.png")).unwrap();
        let cache = ImageCache::new(home.join("cache"), home.clone());
        assert_eq!(cache.get("demo", &art, "assets/ramp.png", true), ImageState::Pending);
        wait_ready(&cache);
        let ImageState::Ready(path) = cache.get("demo", &art, "assets/ramp.png", true) else { panic!("not ready") };
        let out = image::open(path).unwrap().to_rgba8();
        assert_eq!(out.dimensions(), (80 * DITHER_UPSCALE, 40 * DITHER_UPSCALE));
        assert!(matches!(cache.get("demo", &art, "~/nope.png", false), ImageState::Failed(_)));
    }

    #[test]
    fn color_keeps_colour_and_a_new_src_loads_anew() {
        let home = temp("color");
        let art = home.join("artifacts/demo");
        std::fs::create_dir_all(art.join("assets")).unwrap();
        RgbImage::from_pixel(32, 32, Rgb([200, 30, 40])).save(art.join("assets/red.png")).unwrap();
        RgbImage::from_pixel(32, 32, Rgb([20, 30, 200])).save(art.join("assets/blue.png")).unwrap();
        let cache = ImageCache::new(home.join("cache"), home.clone());
        assert_eq!(cache.get_look("demo", &art, "assets/red.png", Look::Color), ImageState::Pending);
        wait_ready(&cache);
        let ImageState::Ready(red) = cache.get_look("demo", &art, "assets/red.png", Look::Color) else { panic!("not ready") };
        let px = image::open(&red).unwrap().to_rgba8().get_pixel(5, 5).0;
        assert_eq!(&px[..3], &[200, 30, 40]);
        // The bound src moved on: a new load, while the first stays cached.
        assert_eq!(cache.get_look("demo", &art, "assets/blue.png", Look::Color), ImageState::Pending);
        wait_ready(&cache);
        assert!(matches!(cache.get_look("demo", &art, "assets/blue.png", Look::Color), ImageState::Ready(_)));
        assert_eq!(cache.get_look("demo", &art, "assets/red.png", Look::Color), ImageState::Ready(red));
        // The mono look of the same file is a different cache entry.
        assert_eq!(cache.get_look("demo", &art, "assets/red.png", Look::Gray), ImageState::Pending);
    }
}
