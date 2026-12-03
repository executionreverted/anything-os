//! Images on slides and tiles, through os-genui's image cache: the same source policy (https, or
//! local files under ~/Pictures, ~/Documents and the artifact's assets), the same grayscale and
//! Bayer dither, and the same ~/.cache/os/img files the shell uses. os-proof waits for a load
//! instead of drawing a placeholder, up to `WAIT`.
use crate::page::Paint;
use os_genui::{ImageCache, ImageState};
use std::path::Path;
use std::time::{Duration, Instant};

/// How long a proof waits for an image that is not cached yet (the preview budget is 5 s).
const WAIT: Duration = Duration::from_secs(3);

pub struct Pictures {
    cache: ImageCache,
}

impl Pictures {
    pub fn new() -> Self {
        Self { cache: ImageCache::for_home(crate::store::home()) }
    }

    /// The image cover-fitted to `w` x `h` px, or why it failed.
    pub fn load(&self, artifact: &str, dir: &Path, src: &str, dithered: bool, w: u32, h: u32) -> Result<Paint, String> {
        let started = Instant::now();
        let path = loop {
            match self.cache.get(artifact, dir, src, dithered) {
                ImageState::Ready(path) => break path,
                ImageState::Failed(why) => return Err(why),
                ImageState::Pending if started.elapsed() > WAIT => return Err(format!("not loaded within {} s", WAIT.as_secs())),
                ImageState::Pending => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let img = image::open(&path).map_err(|e| e.to_string())?;
        // Dithered pixels stay crisp; photos are smoothed.
        let filter = if dithered { image::imageops::FilterType::Nearest } else { image::imageops::FilterType::Triangle };
        let fitted = img.resize_to_fill(w.max(1), h.max(1), filter).to_luma8();
        Ok(Paint::Image { w: fitted.width(), h: fitted.height(), luma: fitted.into_raw() })
    }
}
