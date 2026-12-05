//! Site glyphs: a Sites key shows the site's own icon in the dot grid, the way workspace logos are drawn
//! (bar/dotlogo.rs): the favicon is fetched once, quantised into the 7×7 glyph grid and cached on disk
//! (~/.cache/os-shell/favicons/<host>.txt, seven rows of 0 and 1, or `none`). A frame never touches the
//! network: a glyph is read from memory, else from the cache file, else the domain's initial in the
//! dot-matrix font is drawn while one fetch runs off the UI thread. The cache is refreshed after a week.
//!
//! The fetch asks only the site the user put on the tile: /apple-touch-icon.png, then /favicon.ico, then
//! the `<link rel="icon">` its home page names (PNG, ICO, JPEG, WebP or SVG), at most 256 KB each.
use crate::bar::ui::Rows;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

/// Dots per side.
const N: usize = 7;
/// Pixels per dot when quantising.
const SUB: usize = 8;
/// Share of a dot's square that must be drawn to light it (dotlogo.rs).
const LIT: f32 = 0.35;
/// How far a pixel's colour must be from the icon's background to count as drawn (0..441).
const INK: f32 = 90.0;
/// A cached glyph is fetched again after this long.
const REFRESH: Duration = Duration::from_secs(7 * 86_400);
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Default)]
struct Cache {
    glyphs: HashMap<String, Option<Rows>>,
    fetching: HashSet<String>,
}

fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// A glyph arrived since the last call: the desktop draws again.
static CHANGED: AtomicBool = AtomicBool::new(false);

pub(crate) fn take_changed() -> bool {
    CHANGED.swap(false, Ordering::AcqRel)
}

fn dir() -> PathBuf {
    crate::home_dir().join(".cache/os-shell/favicons")
}

/// The host of an https:// address, without `www.`; None for anything else.
pub(crate) fn host(url: &str) -> Option<String> {
    let rest = url.trim().strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#', ':']).next()?.to_ascii_lowercase();
    let ok = !host.is_empty() && host.contains('.') && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    ok.then(|| host.trim_start_matches("www.").to_string())
}

/// The domain's initial in the dot-matrix font, centred on the grid (the glyph before or without a favicon).
pub(crate) fn initial(host: &str) -> Rows {
    let c = host.chars().find(|c| c.is_ascii_alphanumeric()).unwrap_or('?').to_ascii_uppercase();
    let body = os_ui::dotmatrix::body_rows(c).or_else(|| os_ui::dotmatrix::body_rows('?')).unwrap_or([0; 7]);
    // The font is five dots wide (bit 4 leftmost): one dot in from each side.
    body.map(|r| r << 1)
}

/// The glyph a Sites key shows for `url`: the favicon's, or the initial while (or when) there is none.
pub(crate) fn glyph(url: &str) -> Option<Rows> {
    let host = host(url)?;
    let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(g) = c.glyphs.get(&host) {
        return Some(g.unwrap_or_else(|| initial(&host)));
    }
    let file = dir().join(format!("{host}.txt"));
    let read = std::fs::read_to_string(&file).ok();
    let fresh = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|m| SystemTime::now().duration_since(m).ok()).is_some_and(|age| age < REFRESH);
    let kept = read.as_deref().map(parse);
    if let Some(g) = kept {
        c.glyphs.insert(host.clone(), g);
    }
    if !fresh && c.fetching.insert(host.clone()) {
        let h = host.clone();
        std::thread::spawn(move || {
            let g = fetch(&h).and_then(|bytes| quantise_bytes(&bytes));
            let _ = std::fs::create_dir_all(dir());
            let _ = std::fs::write(dir().join(format!("{h}.txt")), show(g));
            let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
            c.glyphs.insert(h.clone(), g);
            c.fetching.remove(&h);
            CHANGED.store(true, Ordering::Release);
            crate::wake::poke();
        });
    }
    Some(kept.flatten().unwrap_or_else(|| initial(&host)))
}

/// A cache file: seven rows of 0 and 1, or `none`.
fn parse(text: &str) -> Option<Rows> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.len() != N || lines.iter().any(|l| l.len() != N || !l.chars().all(|c| c == '0' || c == '1')) {
        return None;
    }
    let mut rows = [0u8; N];
    for (r, l) in lines.iter().enumerate() {
        rows[r] = u8::from_str_radix(l, 2).unwrap_or(0);
    }
    Some(rows)
}

fn show(g: Option<Rows>) -> String {
    match g {
        Some(rows) => rows.iter().map(|r| format!("{r:07b}\n")).collect(),
        None => "none\n".into(),
    }
}

fn get(url: &str) -> Option<(String, Vec<u8>)> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(6)).redirects(3).build();
    let resp = agent.get(url).set("User-Agent", "os-shell").call().ok()?;
    let kind = resp.content_type().to_string();
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(resp.into_reader(), MAX_BYTES), &mut bytes).ok()?;
    Some((kind, bytes))
}

/// The icon's bytes: the touch icon, the favicon, or the one the home page links.
fn fetch(host: &str) -> Option<Vec<u8>> {
    let base = format!("https://{host}");
    for path in ["/apple-touch-icon.png", "/favicon.ico"] {
        if let Some((kind, b)) = get(&format!("{base}{path}")) {
            if !kind.starts_with("text/") && quantise_bytes(&b).is_some() {
                return Some(b);
            }
        }
    }
    let (_, page) = get(&format!("{base}/"))?;
    let href = icon_link(&String::from_utf8_lossy(&page))?;
    let url = if href.starts_with("https://") {
        href
    } else if let Some(rest) = href.strip_prefix("//") {
        format!("https://{rest}")
    } else if href.starts_with('/') {
        format!("{base}{href}")
    } else {
        format!("{base}/{href}")
    };
    get(&url).map(|(_, b)| b)
}

/// The href of the first `<link rel="…icon…">` of a page.
pub(crate) fn icon_link(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(i) = lower[at..].find("<link") {
        let start = at + i;
        let end = lower[start..].find('>').map_or(lower.len(), |e| start + e);
        let tag = &lower[start..end];
        let attr = |name: &str| -> Option<String> {
            let p = tag.find(&format!("{name}="))? + name.len() + 1;
            let quote = tag[p..].chars().next()?;
            let (from, stop) = if quote == '"' || quote == '\'' { (p + 1, tag[p + 1..].find(quote)? + p + 1) } else { (p, tag[p..].find(char::is_whitespace).map_or(tag.len(), |e| p + e)) };
            // The original case of the value (paths are case-sensitive).
            Some(html[start + from..start + stop].to_string())
        };
        if attr("rel").is_some_and(|r| r.to_ascii_lowercase().split_whitespace().any(|w| w == "icon" || w == "apple-touch-icon")) {
            if let Some(h) = attr("href").filter(|h| !h.is_empty() && !h.starts_with("data:")) {
                return Some(h);
            }
        }
        at = end;
    }
    None
}

/// Decodes an icon (PNG, ICO, JPEG, WebP, or SVG through the dot logos' rasteriser) into a glyph.
fn quantise_bytes(bytes: &[u8]) -> Option<Rows> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(256)]).to_ascii_lowercase();
    if head.contains("<svg") || head.starts_with("<?xml") {
        return crate::bar::dotlogo::rasterise(bytes);
    }
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    quantise(&img)
}

/// The dot grid of an icon: each dot lit when enough of its square is drawn, a pixel counting as drawn
/// when it is opaque and far enough from the icon's background (its border's colour; none when the
/// border is clear). A glyph with almost nothing or almost everything lit says nothing: None.
pub(crate) fn quantise(img: &image::RgbaImage) -> Option<Rows> {
    let side = (N * SUB) as u32;
    let small = image::imageops::resize(img, side, side, image::imageops::FilterType::Triangle);
    let px = |x: u32, y: u32| small.get_pixel(x, y).0;
    let border: Vec<[u8; 4]> = (0..side).flat_map(|i| [px(i, 0), px(i, side - 1), px(0, i), px(side - 1, i)]).collect();
    let opaque: Vec<&[u8; 4]> = border.iter().filter(|p| p[3] >= 128).collect();
    let bg = (opaque.len() * 2 > border.len()).then(|| {
        let n = opaque.len() as f32;
        [0, 1, 2].map(|c| opaque.iter().map(|p| p[c] as f32).sum::<f32>() / n)
    });
    let drawn = |p: [u8; 4]| {
        p[3] >= 128
            && bg.map_or(true, |b| {
                let d: f32 = (0..3).map(|c| (p[c] as f32 - b[c]).powi(2)).sum();
                d.sqrt() > INK
            })
    };
    let mut rows = [0u8; N];
    let mut lit = 0;
    for (r, row) in rows.iter_mut().enumerate() {
        for c in 0..N {
            let mut n = 0;
            for y in r * SUB..(r + 1) * SUB {
                for x in c * SUB..(c + 1) * SUB {
                    n += usize::from(drawn(px(x as u32, y as u32)));
                }
            }
            if n as f32 / (SUB * SUB) as f32 >= LIT {
                *row |= 1 << (N - 1 - c);
                lit += 1;
            }
        }
    }
    (4..=N * N - 4).contains(&lit).then_some(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_initials() {
        assert_eq!(host("https://www.Wikipedia.org/wiki/x").as_deref(), Some("wikipedia.org"));
        assert_eq!(host("http://a.example"), None);
        assert_eq!(host("https://localhost"), None);
        let g = initial("wikipedia.org");
        assert_eq!(g, os_ui::dotmatrix::body_rows('W').unwrap().map(|r| r << 1));
        assert!(g.iter().all(|r| r & 1 == 0 && r & 0x40 == 0), "centred: the outer columns stay dark");
    }

    #[test]
    fn a_letter_on_a_solid_square_lights_the_letter() {
        // A dark square with a light bar across the middle: the bar is drawn, the square is background.
        let mut img = image::RgbaImage::from_pixel(32, 32, image::Rgba([20, 40, 200, 255]));
        for y in 13..19 {
            for x in 4..28 {
                img.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        let g = quantise(&img).unwrap();
        assert_eq!(g[3], 0b0111110, "{}", show(Some(g)));
        assert_eq!((g[0], g[6]), (0, 0));
        // A clear icon: what is painted is drawn.
        let mut clear = image::RgbaImage::new(32, 32);
        for y in 4..28 {
            for x in 4..28 {
                clear.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        assert_eq!(quantise(&clear).unwrap()[3], 0b0111110);
        // A plain square says nothing.
        assert_eq!(quantise(&image::RgbaImage::from_pixel(16, 16, image::Rgba([1, 2, 3, 255]))), None);
    }

    #[test]
    fn the_cache_file_round_trips() {
        let g = [0b1111111, 0b1000001, 0, 0, 0, 0b1000001, 0b1111111];
        assert_eq!(parse(&show(Some(g))), Some(g));
        assert_eq!(parse(&show(None)), None);
        assert_eq!(parse("1\n0"), None);
    }

    #[test]
    fn the_home_page_names_its_icon() {
        let html = r#"<html><head><link rel="stylesheet" href="/a.css"><LINK REL="shortcut icon" href="/Static/Fav.PNG"></head>"#;
        assert_eq!(icon_link(html).as_deref(), Some("/Static/Fav.PNG"));
        assert_eq!(icon_link("<link rel=icon href=//cdn.example/i.ico>").as_deref(), Some("//cdn.example/i.ico"));
        assert_eq!(icon_link(r#"<link rel="icon" href="data:image/png;base64,xx">"#), None);
    }
}
