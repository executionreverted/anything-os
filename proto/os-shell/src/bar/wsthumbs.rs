//! Window thumbnails for the workspace peek (bar/wstabs.rs): a small picture of each window, kept in
//! memory so the peek of a workspace that is not on screen shows what was there when it was last seen.
//!
//! Hyprland only draws the workspaces on screen, so a hidden workspace cannot be captured: its windows
//! keep the picture taken while they were visible. Pictures are taken with `grim -g` over a window's
//! rect, a downscaled PPM on its stdout (no file), boxed down to about the size the peek draws it at
//! (`thumb_px`, the peek's scale times the display's, 1/16 to 1/4 of the window) and kept as BGRA in
//! a byte-budgeted cache that drops the least recently used picture and those of closed windows.
//!
//! When: never on a timer. The bar's window watcher (Hyprland events) asks for a pass, debounced and at
//! most one per `MIN_GAP`; the pass takes the shown windows that have no picture, changed size, were
//! focused until now (left, so their last look is kept), or whose picture is older than `STALE`. The
//! pointer entering a workspace tab forces a pass (the current workspace, as it is the moment before
//! a switch, and a peeked one that is on screen elsewhere). No pass while a bar dropdown is shown (it
//! would be in the picture); a pass in flight stops at the next window when one opens. Lean takes no
//! pictures: the peek draws icon-and-title cards. Without grim the first failure turns captures off.
use crate::hyprws::{View, Win};
use crate::topbar::Bar;
use gpui::{Context, RenderImage};
use os_ui::look::{look, Tier};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A view change waits this long for the next before a pass (workspace slides, window open animations).
const DEBOUNCE: Duration = Duration::from_millis(700);
/// Passes are at least this far apart (a forced pass ignores it).
const MIN_GAP: Duration = Duration::from_secs(2);
/// A picture this young is not taken again, even forced.
const FRESH: Duration = Duration::from_secs(2);
/// A picture this old is taken again at the next pass.
const STALE: Duration = Duration::from_secs(45);
/// At most this many pictures per pass.
const PER_PASS: usize = 8;
/// Bytes of pictures kept (BGRA).
const BUDGET: usize = 8 << 20;
/// The thumbnail's scale relative to the window, at most and at least.
const K_MAX: f32 = 0.25;
const K_MIN: f32 = 1.0 / 16.0;

/// One picture and what it was taken of.
pub(crate) struct Entry<T> {
    pub image: T,
    bytes: usize,
    /// The window's logical size when it was taken.
    size: (f32, f32),
    at: Instant,
    used: u64,
}

/// Pictures by window address, within a byte budget; the least recently used goes first.
pub(crate) struct Cache<T> {
    map: HashMap<String, Entry<T>>,
    budget: usize,
    clock: u64,
}

impl<T> Cache<T> {
    pub fn new(budget: usize) -> Self {
        Self { map: HashMap::new(), budget, clock: 0 }
    }

    /// The picture of a window (marked used).
    pub fn get(&mut self, address: &str) -> Option<&T> {
        self.clock += 1;
        let clock = self.clock;
        self.map.get_mut(address).map(|e| {
            e.used = clock;
            &e.image
        })
    }

    fn entry(&self, address: &str) -> Option<&Entry<T>> {
        self.map.get(address)
    }

    pub fn bytes(&self) -> usize {
        self.map.values().map(|e| e.bytes).sum()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Keeps a picture; returns the pictures it replaced or pushed out (the caller frees them). The new
    /// one stays even when it alone is over the budget.
    pub fn insert(&mut self, address: String, image: T, bytes: usize, size: (f32, f32), at: Instant) -> Vec<T> {
        self.clock += 1;
        let mut out: Vec<T> = self.map.remove(&address).map(|e| e.image).into_iter().collect();
        let mut total = self.bytes() + bytes;
        while total > self.budget {
            let Some(oldest) = self.map.iter().min_by_key(|(_, e)| e.used).map(|(k, _)| k.clone()) else { break };
            let e = self.map.remove(&oldest).expect("entry");
            total -= e.bytes;
            out.push(e.image);
        }
        self.map.insert(address, Entry { image, bytes, size, at, used: self.clock });
        out
    }

    /// Drops the pictures of windows `alive` says are gone; returns them.
    pub fn retain(&mut self, alive: impl Fn(&str) -> bool) -> Vec<T> {
        let gone: Vec<String> = self.map.keys().filter(|k| !alive(k)).cloned().collect();
        gone.into_iter().filter_map(|k| self.map.remove(&k)).map(|e| e.image).collect()
    }
}

/// The thumbnail's size in pixels for a window of `size` (logical px) on a monitor `mon_w` wide: the
/// peek draws the monitor `plan_w` wide, on a display of scale `dpr`.
pub(crate) fn thumb_px(size: (f32, f32), mon_w: f32, plan_w: f32, dpr: f32) -> (u32, u32) {
    let k = (plan_w / mon_w.max(1.0) * dpr.max(1.0)).clamp(K_MIN, K_MAX);
    ((size.0 * k).round().max(1.0) as u32, (size.1 * k).round().max(1.0) as u32)
}

/// The windows a pass takes, in order: the one focused until now (it was in use), those without a
/// picture, those whose size changed, then those gone stale; a forced pass also takes every picture
/// older than `FRESH`.
pub(crate) fn due<'a, T>(cache: &Cache<T>, shown: &[&'a Win], was: Option<&str>, force: bool, now: Instant) -> Vec<&'a Win> {
    let rank = |w: &Win| -> Option<u8> {
        if w.rect.2 < 8.0 || w.rect.3 < 8.0 {
            return None;
        }
        let Some(e) = cache.entry(&w.address) else { return Some(1) };
        let age = now.saturating_duration_since(e.at);
        if age < FRESH {
            return None;
        }
        if was == Some(w.address.as_str()) {
            Some(0)
        } else if (e.size.0 - w.rect.2).abs() > 2.0 || (e.size.1 - w.rect.3).abs() > 2.0 {
            Some(2)
        } else if age >= STALE {
            Some(3)
        } else {
            force.then_some(4)
        }
    };
    let mut out: Vec<(u8, &Win)> = shown.iter().filter_map(|w| rank(w).map(|r| (r, *w))).collect();
    out.sort_by_key(|(r, _)| *r);
    out.into_iter().take(PER_PASS).map(|(_, w)| w).collect()
}

/// The windows on the workspaces a monitor shows.
fn shown(view: &View) -> Vec<&Win> {
    view.windows.iter().filter(|w| view.monitors.iter().any(|m| m.active_ws == w.ws)).collect()
}

/// A binary PPM (P6, 8 bit) as grim writes it: width, height and the RGB bytes.
pub(crate) fn parse_ppm(bytes: &[u8]) -> Option<(u32, u32, &[u8])> {
    let mut i = 0;
    let mut field = || -> Option<&[u8]> {
        loop {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if bytes.get(i) == Some(&b'#') {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            break;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        (i > start).then(|| &bytes[start..i])
    };
    if field()? != b"P6" {
        return None;
    }
    let num = |f: &[u8]| std::str::from_utf8(f).ok()?.parse::<u32>().ok();
    let w = num(field()?)?;
    let h = num(field()?)?;
    if num(field()?)? != 255 {
        return None;
    }
    // One whitespace byte, then the pixels.
    let data = bytes.get(i + 1..)?;
    let n = (w as usize).checked_mul(h as usize)?.checked_mul(3)?;
    (w > 0 && h > 0 && data.len() >= n).then(|| (w, h, &data[..n]))
}

/// RGB to the BGRA a `RenderImage` holds, boxed down to `to` when the picture is bigger.
pub(crate) fn to_bgra(w: u32, h: u32, rgb: &[u8], to: (u32, u32)) -> Option<image::RgbaImage> {
    let src = image::RgbImage::from_raw(w, h, rgb.to_vec())?;
    let src = if to.0 < w && to.1 < h { image::imageops::thumbnail(&src, to.0.max(1), to.1.max(1)) } else { src };
    let (w, h) = src.dimensions();
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for p in src.pixels() {
        out.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    image::RgbaImage::from_raw(w, h, out)
}

/// Why a picture was not taken.
#[derive(Debug, PartialEq)]
enum Fail {
    NoGrim,
    Other,
}

/// One window's picture, `to` pixels (about).
#[cfg(unix)]
fn take(w: &Win, to: (u32, u32)) -> Result<image::RgbaImage, Fail> {
    use std::process::{Command, Stdio};
    let (x, y, ww, hh) = w.rect;
    // grim scales to twice the target (at most 1:1); the box filter takes it the rest of the way.
    let s = (2.0 * to.0 as f32 / ww.max(1.0)).clamp(0.05, 1.0);
    let geo = format!("{},{} {}x{}", x.round() as i64, y.round() as i64, ww.round() as i64, hh.round() as i64);
    let out = Command::new("grim")
        .args(["-g", &geo, "-s", &format!("{s:.3}"), "-t", "ppm", "-"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { Fail::NoGrim } else { Fail::Other })?;
    if !out.status.success() {
        return Err(Fail::Other);
    }
    let (pw, ph, rgb) = parse_ppm(&out.stdout).ok_or(Fail::Other)?;
    to_bgra(pw, ph, rgb, to).ok_or(Fail::Other)
}

#[cfg(not(unix))]
fn take(_w: &Win, _to: (u32, u32)) -> Result<image::RgbaImage, Fail> {
    Err(Fail::NoGrim)
}

/// The peek's pictures and when to take them.
pub(crate) struct Thumbs {
    cache: Cache<Arc<RenderImage>>,
    /// Bumped on every request: a debounced pass runs only if none came since.
    gen: u64,
    busy: bool,
    last: Option<Instant>,
    /// The focused window at the last pass.
    focus: Option<String>,
    /// A bar dropdown is shown: a pass in flight stops.
    pub(crate) hold: Arc<AtomicBool>,
    /// grim is missing.
    off: bool,
    /// The bar's display scale.
    pub(crate) dpr: f32,
}

impl Thumbs {
    pub fn new() -> Self {
        Self { cache: Cache::new(BUDGET), gen: 0, busy: false, last: None, focus: None, hold: Arc::default(), off: false, dpr: 1.0 }
    }

    fn enabled(&self) -> bool {
        !self.off && look().tier != Tier::Lean
    }
}

impl Bar {
    /// The picture of a window, if one was taken.
    pub(crate) fn thumb(&mut self, address: &str) -> Option<Arc<RenderImage>> {
        self.ws_tabs.thumbs.cache.get(address).cloned()
    }

    /// Hyprland's view changed: a pass after it settles.
    pub(crate) fn thumbs_woken(&mut self, cx: &mut Context<Self>) {
        if self.ws_tabs.thumbs.enabled() {
            self.thumbs_after(DEBOUNCE, cx);
        }
    }

    fn thumbs_after(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let t = &mut self.ws_tabs.thumbs;
        t.gen += 1;
        let gen = t.gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |bar, cx| {
                if bar.ws_tabs.thumbs.gen == gen {
                    bar.thumbs_now(false, cx);
                }
            });
        })
        .detach();
    }

    /// Takes the pictures that are due now (`force`: also those older than `FRESH`, the pointer is on
    /// the tabs). Off the UI thread; one pass at a time.
    pub(crate) fn thumbs_now(&mut self, force: bool, cx: &mut Context<Self>) {
        let held = self.dropdown_shown();
        let t = &mut self.ws_tabs.thumbs;
        if !t.enabled() || held {
            return;
        }
        let now = Instant::now();
        if t.busy {
            // The pass in flight asks again when it ends.
            t.gen += 1;
            return;
        }
        if !force {
            if let Some(wait) = t.last.map(|l| MIN_GAP.saturating_sub(now.saturating_duration_since(l))).filter(|w| !w.is_zero()) {
                self.thumbs_after(wait, cx);
                return;
            }
        }
        let view = self.shell.read(cx).ws.active.view();
        let t = &mut self.ws_tabs.thumbs;
        // Closed windows' pictures go.
        let gone = t.cache.retain(|a| view.windows.iter().any(|w| w.address == a));
        free(gone, cx);
        let t = &mut self.ws_tabs.thumbs;
        let focus = view.windows.iter().min_by_key(|w| w.focus).filter(|w| w.focus == 0).map(|w| w.address.clone());
        let was = std::mem::replace(&mut t.focus, focus.clone()).filter(|w| Some(w) != focus.as_ref());
        let shown = shown(&view);
        let jobs: Vec<(Win, (u32, u32))> = due(&t.cache, &shown, was.as_deref(), force, now)
            .into_iter()
            .map(|w| {
                let mon_w = view.monitor_of(w.ws).map_or(1920.0, |m| m.rect.2);
                (w.clone(), thumb_px((w.rect.2, w.rect.3), mon_w, super::wstabs::PLAN_W, t.dpr))
            })
            .collect();
        t.last = Some(now);
        if jobs.is_empty() {
            return;
        }
        t.busy = true;
        let hold = t.hold.clone();
        let gen = t.gen;
        let work = cx.background_executor().spawn(async move {
            let mut shots = Vec::new();
            for (w, to) in jobs {
                if hold.load(Ordering::Acquire) {
                    break;
                }
                match take(&w, to) {
                    Ok(img) => shots.push(Ok((w.address, (w.rect.2, w.rect.3), img))),
                    Err(Fail::NoGrim) => {
                        shots.push(Err(Fail::NoGrim));
                        break;
                    }
                    Err(Fail::Other) => log::debug!("[peek] no picture of {}", w.address),
                }
            }
            shots
        });
        cx.spawn(async move |this, cx| {
            let shots = work.await;
            let _ = this.update(cx, |bar, cx| {
                let t = &mut bar.ws_tabs.thumbs;
                t.busy = false;
                let at = Instant::now();
                let mut old = Vec::new();
                for s in shots {
                    match s {
                        Ok((address, size, img)) => {
                            let bytes = img.as_raw().len();
                            let image = Arc::new(RenderImage::new([image::Frame::new(img)]));
                            old.extend(t.cache.insert(address, image, bytes, size, at));
                        }
                        Err(_) => {
                            log::info!("[peek] grim is missing: window pictures off");
                            t.off = true;
                        }
                    }
                }
                let again = t.gen != gen;
                free(old, cx);
                if again {
                    bar.thumbs_after(DEBOUNCE, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// Frees pictures from the windows' sprite atlases.
fn free(images: Vec<Arc<RenderImage>>, cx: &mut Context<Bar>) {
    for i in images {
        cx.drop_image(i, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hyprws::Monitor;

    fn win(address: &str, ws: i64, rect: (f32, f32, f32, f32)) -> Win {
        Win { address: address.into(), class: "foot".into(), title: String::new(), ws, monitor: 0, rect, floating: false, focus: 1 }
    }

    #[test]
    fn the_cache_keeps_its_budget_dropping_the_least_recently_used() {
        let t0 = Instant::now();
        let mut c: Cache<u32> = Cache::new(300);
        assert!(c.insert("a".into(), 1, 100, (10.0, 10.0), t0).is_empty());
        assert!(c.insert("b".into(), 2, 100, (10.0, 10.0), t0).is_empty());
        assert!(c.insert("c".into(), 3, 100, (10.0, 10.0), t0).is_empty());
        // "a" was looked at, so "b" is the oldest in use.
        assert_eq!(c.get("a"), Some(&1));
        assert_eq!(c.insert("d".into(), 4, 100, (10.0, 10.0), t0), vec![2]);
        assert_eq!((c.len(), c.bytes()), (3, 300));
        // Taken again: the old picture comes back to be freed, nothing else goes.
        assert_eq!(c.insert("a".into(), 5, 100, (10.0, 10.0), t0), vec![1]);
        assert_eq!(c.get("a"), Some(&5));
        // One picture over the whole budget pushes everything else out but stays.
        let mut out = c.insert("big".into(), 9, 1000, (10.0, 10.0), t0);
        out.sort();
        assert_eq!(out, vec![3, 4, 5]);
        assert_eq!(c.get("big"), Some(&9));
        // Closed windows' pictures go.
        assert_eq!(c.retain(|a| a != "big"), vec![9]);
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn thumbnails_are_about_the_size_the_peek_draws() {
        // A full-HD window on a full-HD monitor drawn 284 px wide: about 1/7 at scale 1.
        let (w, h) = thumb_px((1920.0, 1080.0), 1920.0, 284.0, 1.0);
        assert_eq!((w, h), (284, 160));
        // A HiDPI bar takes twice that, up to a quarter of the window.
        assert_eq!(thumb_px((1920.0, 1080.0), 1920.0, 284.0, 2.0), (480, 270));
        // A huge monitor still takes at least 1/16.
        assert_eq!(thumb_px((7680.0, 4320.0), 7680.0, 284.0, 1.0), (480, 270));
        assert_eq!(thumb_px((2.0, 2.0), 1920.0, 284.0, 1.0), (1, 1), "never zero");
    }

    #[test]
    fn a_pass_takes_what_is_missing_changed_left_or_stale() {
        let t0 = Instant::now();
        let later = t0 + Duration::from_secs(10);
        let (a, b, c, d) = (win("0xa", 1, (0.0, 56.0, 900.0, 900.0)), win("0xb", 1, (900.0, 56.0, 900.0, 900.0)), win("0xc", 1, (0.0, 0.0, 400.0, 300.0)), win("0xd", 1, (0.0, 0.0, 4.0, 300.0)));
        let mut cache: Cache<()> = Cache::new(usize::MAX);
        cache.insert("0xa".into(), (), 1, (900.0, 900.0), t0);
        cache.insert("0xb".into(), (), 1, (900.0, 900.0), t0);
        cache.insert("0xc".into(), (), 1, (300.0, 300.0), t0);
        let shown = [&a, &b, &c, &d];
        let addrs = |v: Vec<&Win>| v.into_iter().map(|w| w.address.clone()).collect::<Vec<_>>();
        // Nothing changed: nothing to take (no capture at idle); a sliver of a window is never taken.
        assert_eq!(addrs(due(&cache, &[&a, &b, &d], None, false, later)), Vec::<String>::new());
        // c changed size, b lost the focus: b first.
        assert_eq!(addrs(due(&cache, &shown, Some("0xb"), false, later)), ["0xb", "0xc"]);
        // Forced: everything older than FRESH.
        assert_eq!(addrs(due(&cache, &shown, None, true, later)), ["0xc", "0xa", "0xb"]);
        // Too young to take again, even forced.
        assert!(due(&cache, &shown[..2], Some("0xb"), true, t0 + Duration::from_millis(500)).is_empty());
        // Stale.
        assert_eq!(addrs(due(&cache, &[&a], None, false, t0 + STALE)), ["0xa"]);
        // Missing.
        let empty: Cache<()> = Cache::new(1);
        assert_eq!(addrs(due(&empty, &[&a], None, false, t0)), ["0xa"]);
    }

    #[test]
    fn only_shown_workspaces_are_taken() {
        let view = View {
            windows: vec![win("0x1", 1, (0.0, 0.0, 100.0, 100.0)), win("0x2", 2, (0.0, 0.0, 100.0, 100.0)), win("0x3", 3, (0.0, 0.0, 100.0, 100.0))],
            monitors: vec![
                Monitor { id: 0, rect: (0.0, 0.0, 1920.0, 1080.0), reserved: [0.0; 4], focused: true, active_ws: 1 },
                Monitor { id: 1, rect: (1920.0, 0.0, 1920.0, 1080.0), reserved: [0.0; 4], focused: false, active_ws: 3 },
            ],
            urgent: vec![],
        };
        let s: Vec<&str> = shown(&view).iter().map(|w| w.address.as_str()).collect();
        assert_eq!(s, ["0x1", "0x3"]);
    }

    #[test]
    fn ppm_parses_and_downscales_to_bgra() {
        let mut ppm = b"P6\n# grim\n4 2\n255\n".to_vec();
        for i in 0..8u8 {
            ppm.extend_from_slice(&[10 * i, 1, 200]);
        }
        let (w, h, rgb) = parse_ppm(&ppm).expect("ppm");
        assert_eq!((w, h, rgb.len()), (4, 2, 24));
        let full = to_bgra(w, h, rgb, (8, 8)).expect("bgra");
        assert_eq!(full.dimensions(), (4, 2), "never scaled up");
        assert_eq!(&full.as_raw()[..4], &[200, 1, 0, 255], "red and blue swapped, opaque");
        let half = to_bgra(w, h, rgb, (2, 1)).expect("bgra");
        assert_eq!(half.dimensions(), (2, 1));
        assert!(parse_ppm(b"P6\n4 2\n255\nshort").is_none(), "too few pixels");
        assert!(parse_ppm(b"P3\n1 1\n255\n0 0 0").is_none(), "only binary PPM");
        assert!(parse_ppm(b"P6\n1 1\n65535\n\0\0\0\0\0\0").is_none(), "only 8 bit");
    }
}
