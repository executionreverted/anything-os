//! Pictures: which image files the OS draws itself and how. Quick look (panel.rs) and the image
//! viewer (os-view, which includes this file by path) share it, so a format the one shows the other
//! opens. Decoding is the `image` crate's (png, jpeg, gif, webp, bmp, tiff, ico) plus resvg for svg in
//! os-view; avif, heif and jxl need native decoders (dav1d, libheif) and stay with imv and the
//! thumbnailers.
use std::path::Path;

/// Formats os-view opens, by extension (lower case).
pub const VIEWABLE: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "ico", "svg"];

/// Formats that may hold several frames (os-view animates them).
pub const ANIMATED: &[&str] = &["gif", "webp"];

/// Does os-view open a file with this extension?
pub fn viewable(ext: &str) -> bool {
    VIEWABLE.contains(&ext)
}

/// Still images GPUI draws from the file itself in quick look; the rest (GIF and WebP would animate,
/// TIFF and newer formats it may not decode) show the 512 px thumbnail, its first frame.
pub fn draws_direct(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "bmp" | "svg")
}

/// The pixel size from the file's header (no decode); None for svg and unreadable files.
pub fn dims(path: &Path, ext: &str) -> Option<(u32, u32)> {
    (ext != "svg").then(|| image::image_dimensions(path).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_format_list() {
        for e in ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "tiff"] {
            assert!(viewable(e), "{e}");
        }
        for e in ["avif", "heic", "jxl", "pdf", "mp4", ""] {
            assert!(!viewable(e), "{e}");
        }
        assert!(ANIMATED.iter().all(|e| viewable(e)));
        assert!(draws_direct("png") && !draws_direct("gif"));
    }
}
