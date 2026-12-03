//! Image: a grayscale picture, Bayer-dithered by default.
//!   {"type":"Image","props":{"src":"assets/photo.jpg","dither":true,"fit":"cover|contain","caption":"…"}}
//! Sources: https URLs (at most 8 MB, 15 s timeout), or local files under ~/Pictures, ~/Documents or
//! the artifact's own `assets/` folder (relative paths resolve there). Processed images are cached
//! as PNG at ~/.cache/os/img/<sha256>.png; loading happens off the render thread.
use crate::check::Lint;
use crate::props;
use crate::render::Ren;
use crate::GenuiHost;
use gpui::{div, img, prelude::*, px, AnyElement, ObjectFit, StyledImage};
use image::{imageops, GrayImage, Luma};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const MAX_REMOTE_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_LOCAL_BYTES: u64 = 64 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);
/// Dithering works on a downscaled picture so the dots stay visible, then scales up without smoothing.
const DITHER_EDGE: u32 = 360;
const DITHER_UPSCALE: u32 = 3;
/// Undithered images are kept at most this long on their long edge.
const PLAIN_EDGE: u32 = 1600;
/// The two inks of a dithered image.
const INK_DARK: u8 = 0x14;
const INK_LIGHT: u8 = 0xf2;

#[derive(Clone, Debug, PartialEq)]
pub enum ImageState {
    Ready(PathBuf),
    Pending,
    Failed(String),
}

/// Where an image comes from, after the source policy.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    Remote(String),
    Local(PathBuf),
}

/// Applies the source policy: https only; local files only under the allowed roots.
pub fn resolve(src: &str, artifact_dir: &Path, home: &Path) -> Result<Origin, String> {
    let src = src.trim();
    if src.is_empty() {
        return Err("no src".into());
    }
    if src.starts_with("https://") {
        return Ok(Origin::Remote(src.to_string()));
    }
    if src.starts_with("http://") {
        return Err("http is not allowed, use https".into());
    }
    let local = src.strip_prefix("file://").unwrap_or(src);
    if local.contains("://") {
        return Err("unsupported scheme".into());
    }
    let path = match local.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if Path::new(local).is_absolute() => PathBuf::from(local),
        None => artifact_dir.join(local),
    };
    let real = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    let roots = [home.join("Pictures"), home.join("Documents"), artifact_dir.join("assets")];
    if roots.iter().filter_map(|r| r.canonicalize().ok()).any(|r| real.starts_with(r)) {
        Ok(Origin::Local(real))
    } else {
        Err(format!("{} is outside ~/Pictures, ~/Documents and the artifact's assets", path.display()))
    }
}

/// Ordered 4 × 4 Bayer dither to two inks.
pub fn dither(src: &GrayImage) -> GrayImage {
    const M: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    GrayImage::from_fn(src.width(), src.height(), |x, y| {
        let l = src.get_pixel(x, y).0[0] as f32 / 255.0;
        let t = (M[(y % 4) as usize][(x % 4) as usize] as f32 + 0.5) / 16.0;
        Luma([if l > t { INK_LIGHT } else { INK_DARK }])
    })
}

fn fit_edge(img: &GrayImage, edge: u32) -> GrayImage {
    let (w, h) = img.dimensions();
    if w.max(h) <= edge {
        return img.clone();
    }
    let k = edge as f32 / w.max(h) as f32;
    imageops::resize(img, ((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1), imageops::FilterType::Triangle)
}

/// Decodes and prepares an image: grayscale, and dithered when asked.
pub fn process(bytes: &[u8], dithered: bool) -> Result<GrayImage, String> {
    let gray = image::load_from_memory(bytes).map_err(|e| e.to_string())?.to_luma8();
    Ok(if dithered {
        let small = dither(&fit_edge(&gray, DITHER_EDGE));
        let (w, h) = small.dimensions();
        imageops::resize(&small, w * DITHER_UPSCALE, h * DITHER_UPSCALE, imageops::FilterType::Nearest)
    } else {
        fit_edge(&gray, PLAIN_EDGE)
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
    /// By request (artifact, src, dither): the state the renderer sees.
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
    inner: Arc<Mutex<Inner>>,
}

impl ImageCache {
    pub fn new(dir: PathBuf, home: PathBuf) -> Self {
        Self { dir, home, inner: Arc::default() }
    }

    /// The user's cache: ~/.cache/os/img.
    pub fn for_home(home: PathBuf) -> Self {
        Self::new(home.join(".cache/os/img"), home)
    }

    /// The state of an image; the first call for a source starts loading it in the background.
    pub fn get(&self, artifact: &str, artifact_dir: &Path, src: &str, dithered: bool) -> ImageState {
        let request = format!("{artifact}\n{src}\n{dithered}");
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(st) = inner.states.get(&request) {
            return st.clone();
        }
        let state = match resolve(src, artifact_dir, &self.home) {
            Err(why) => ImageState::Failed(why),
            Ok(origin) => {
                let file = self.dir.join(format!("{}.png", cache_key(&origin, dithered)));
                if file.exists() {
                    ImageState::Ready(file)
                } else {
                    inner.waiting.entry(request.clone()).or_default().push(artifact.to_string());
                    self.spawn(request.clone(), origin, dithered, file);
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

    fn spawn(&self, request: String, origin: Origin, dithered: bool, file: PathBuf) {
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            let result = load(&origin).and_then(|b| process(&b, dithered)).and_then(|img| {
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
        });
    }
}

/// Content address of a processed image: the source (plus size and mtime for local files) and mode.
fn cache_key(origin: &Origin, dithered: bool) -> String {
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
    h.update([u8::from(dithered)]);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl<H: GenuiHost> Ren<'_, H> {
    pub(crate) fn image(&self, el: &Value) -> AnyElement {
        let src = props::s(el, "src");
        let dithered = props::flag_or(el, "dither", true);
        let h = self.visual_h(el, 48.0, 260.0) - if self.sc.compact && !props::s(el, "caption").is_empty() { 22.0 } else { 0.0 };
        let pal = self.pal();
        let frame = || div().w_full().h(px(h)).rounded(px(10.0)).border_1().border_color(pal.rule);
        let picture = match self.host.image_path(self.sc.artifact, src, dithered) {
            ImageState::Ready(path) => img(path)
                .w_full()
                .h(px(h))
                .rounded(px(10.0))
                .object_fit(if props::s(el, "fit") == "contain" { ObjectFit::Contain } else { ObjectFit::Cover })
                .grayscale(true)
                .into_any_element(),
            ImageState::Pending => frame().into_any_element(),
            ImageState::Failed(why) => {
                self.host.lint(Lint::ImageFailed(format!("{src}: {why}")));
                frame().flex().items_center().justify_center().font_family(os_ui::style::mono()).text_size(px(14.0)).text_color(pal.faint).child("×").into_any_element()
            }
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

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("os-genui-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn source_policy() {
        let home = temp("policy");
        let art = home.join("artifacts/demo");
        std::fs::create_dir_all(art.join("assets")).unwrap();
        std::fs::create_dir_all(home.join("Pictures")).unwrap();
        std::fs::write(art.join("assets/a.png"), b"x").unwrap();
        std::fs::write(home.join("Pictures/p.png"), b"x").unwrap();
        std::fs::write(home.join("secret.png"), b"x").unwrap();
        assert!(matches!(resolve("assets/a.png", &art, &home), Ok(Origin::Local(_))));
        assert!(matches!(resolve("~/Pictures/p.png", &art, &home), Ok(Origin::Local(_))));
        assert!(resolve("~/secret.png", &art, &home).is_err());
        assert!(resolve("assets/../../../secret.png", &art, &home).is_err());
        assert!(resolve("http://example.com/a.png", &art, &home).is_err());
        assert_eq!(resolve("https://example.com/a.png", &art, &home), Ok(Origin::Remote("https://example.com/a.png".into())));
        assert!(resolve("ftp://x/y", &art, &home).is_err());
    }

    #[test]
    fn dither_keeps_mean_luminance() {
        let ramp = GrayImage::from_fn(64, 64, |x, _| Luma([(x * 4) as u8]));
        let d = dither(&ramp);
        assert!(d.pixels().all(|p| p.0[0] == INK_DARK || p.0[0] == INK_LIGHT));
        let lit = d.pixels().filter(|p| p.0[0] == INK_LIGHT).count() as f32 / (64.0 * 64.0);
        assert!((lit - 0.5).abs() < 0.05, "{lit}");
    }

    #[test]
    fn cache_processes_local_files() {
        let home = temp("cache");
        let art = home.join("artifacts/demo");
        std::fs::create_dir_all(art.join("assets")).unwrap();
        GrayImage::from_fn(80, 40, |x, _| Luma([(x * 3) as u8])).save(art.join("assets/ramp.png")).unwrap();
        let cache = ImageCache::new(home.join("cache"), home.clone());
        assert_eq!(cache.get("demo", &art, "assets/ramp.png", true), ImageState::Pending);
        for _ in 0..200 {
            if !cache.take_ready().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let ImageState::Ready(path) = cache.get("demo", &art, "assets/ramp.png", true) else { panic!("not ready") };
        let out = image::open(path).unwrap().to_luma8();
        assert_eq!(out.dimensions(), (80 * DITHER_UPSCALE, 40 * DITHER_UPSCALE));
        assert!(matches!(cache.get("demo", &art, "~/nope.png", false), ImageState::Failed(_)));
    }
}
