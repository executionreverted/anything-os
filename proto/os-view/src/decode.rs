//! Decoding off the UI thread into GPUI frames (BGRA, as gpui's own decoder makes them): still
//! formats through the `image` crate with the EXIF orientation applied, GIF and animated WebP frame
//! by frame, SVG rasterised with resvg. Very large pictures are scaled down to fit the GPU's texture
//! limit, and an animation that would take too much memory keeps its first frame.
use crate::{fsops, info};
use image::{AnimationDecoder, DynamicImage, Frame, ImageDecoder, RgbaImage};
use std::io::BufReader;
use std::path::Path;

/// The longest side drawn (a common GPU texture limit).
pub const MAX_SIDE: u32 = 8192;
/// The most an animation's frames may take in memory.
const MAX_ANIM_BYTES: usize = 768 << 20;
/// The longest side an SVG is rasterised at.
const SVG_SIDE: f32 = 2048.0;
/// The largest file read.
const MAX_FILE: u64 = 256 << 20;

pub struct Decoded {
    /// BGRA frames, already turned upright.
    pub frames: Vec<Frame>,
    /// The picture's own size (before any scaling down).
    pub dims: (u32, u32),
    pub format: String,
    pub shot: info::Shot,
}

fn to_bgra(mut img: RgbaImage) -> RgbaImage {
    for p in img.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    img
}

fn shrink(img: DynamicImage) -> DynamicImage {
    if img.width().max(img.height()) > MAX_SIDE {
        img.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle)
    } else {
        img
    }
}

fn frames_of<'a>(dec: impl AnimationDecoder<'a>) -> Result<Vec<Frame>, String> {
    let mut out = Vec::new();
    let mut bytes = 0usize;
    for f in dec.into_frames() {
        let f = f.map_err(|e| e.to_string())?;
        bytes += f.buffer().len();
        if bytes > MAX_ANIM_BYTES && !out.is_empty() {
            out.truncate(1);
            break;
        }
        let delay = f.delay();
        out.push(Frame::from_parts(to_bgra(f.into_buffer()), 0, 0, delay));
    }
    if out.is_empty() {
        return Err("no frames".into());
    }
    Ok(out)
}

fn svg(path: &Path) -> Result<Decoded, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).map_err(|e| e.to_string())?;
    let size = tree.size();
    let (w, h) = (size.width().max(1.0), size.height().max(1.0));
    let k = (SVG_SIDE / w.max(h)).max(1.0).min(MAX_SIDE as f32 / w.max(h));
    let (pw, ph) = ((w * k).round().max(1.0) as u32, (h * k).round().max(1.0) as u32);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(pw, ph).ok_or("svg: empty")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut pixmap.as_mut());
    // Premultiplied RGBA → straight BGRA.
    let mut buf = pixmap.take();
    for p in buf.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
        p.swap(0, 2);
    }
    let img = RgbaImage::from_raw(pw, ph, buf).ok_or("svg: buffer")?;
    Ok(Decoded { frames: vec![Frame::new(img)], dims: (w.round() as u32, h.round() as u32), format: "svg".into(), shot: info::Shot::default() })
}

/// Decodes the picture at `path`.
pub fn decode(path: &Path) -> Result<Decoded, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_FILE {
        return Err("file too large".into());
    }
    let ext = fsops::ext_of(&path.to_string_lossy());
    if ext == "svg" {
        return svg(path);
    }
    let file = || std::fs::File::open(path).map(BufReader::new).map_err(|e| e.to_string());
    let reader = image::ImageReader::new(file()?).with_guessed_format().map_err(|e| e.to_string())?;
    let format = reader.format().ok_or("unknown format")?;
    let name = format.extensions_str().first().copied().unwrap_or("image").to_string();
    match format {
        image::ImageFormat::Gif => {
            let dec = image::codecs::gif::GifDecoder::new(file()?).map_err(|e| e.to_string())?;
            let dims = dec.dimensions();
            Ok(Decoded { frames: frames_of(dec)?, dims, format: name, shot: info::Shot::default() })
        }
        image::ImageFormat::WebP => {
            let dec = image::codecs::webp::WebPDecoder::new(file()?).map_err(|e| e.to_string())?;
            let dims = dec.dimensions();
            if dec.has_animation() {
                Ok(Decoded { frames: frames_of(dec)?, dims, format: name, shot: info::Shot::default() })
            } else {
                let img = DynamicImage::from_decoder(dec).map_err(|e| e.to_string())?;
                Ok(Decoded { frames: vec![Frame::new(to_bgra(shrink(img).into_rgba8()))], dims, format: name, shot: info::Shot::default() })
            }
        }
        _ => {
            let mut dec = reader.into_decoder().map_err(|e| e.to_string())?;
            let shot = dec.exif_metadata().ok().flatten().map(info::shot).unwrap_or_default();
            let orientation = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
            let mut img = DynamicImage::from_decoder(dec).map_err(|e| e.to_string())?;
            img.apply_orientation(orientation);
            let dims = (img.width(), img.height());
            Ok(Decoded { frames: vec![Frame::new(to_bgra(shrink(img).into_rgba8()))], dims, format: name, shot })
        }
    }
}

/// The frames turned by `quarters` clockwise quarter turns (rotation keeps BGRA as it is).
pub fn turn(frames: &[Frame], quarters: i32) -> Vec<Frame> {
    frames
        .iter()
        .map(|f| {
            let b = f.buffer();
            let img = match quarters.rem_euclid(4) {
                1 => image::imageops::rotate90(b),
                2 => image::imageops::rotate180(b),
                3 => image::imageops::rotate270(b),
                _ => b.clone(),
            };
            Frame::from_parts(img, 0, 0, f.delay())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("os-view-decode-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn png_comes_out_bgra_and_turns() {
        let d = tmp("png");
        let p = d.join("red.png");
        let mut img = RgbaImage::new(3, 2);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        img.save(&p).unwrap();
        let dec = decode(&p).unwrap();
        assert_eq!((dec.dims, dec.format.as_str(), dec.frames.len()), ((3, 2), "png", 1));
        assert_eq!(dec.frames[0].buffer().get_pixel(0, 0).0, [0, 0, 255, 255], "red in BGRA");
        let t = turn(&dec.frames, 1);
        assert_eq!(t[0].buffer().dimensions(), (2, 3));
        assert_eq!(t[0].buffer().get_pixel(1, 0).0, [0, 0, 255, 255], "the top-left corner went top-right");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn gif_frames_animate() {
        let d = tmp("gif");
        let p = d.join("blink.gif");
        {
            let f = std::fs::File::create(&p).unwrap();
            let mut enc = image::codecs::gif::GifEncoder::new(f);
            for c in [0u8, 255] {
                let img = RgbaImage::from_pixel(4, 4, image::Rgba([c, c, c, 255]));
                enc.encode_frame(Frame::from_parts(img, 0, 0, image::Delay::from_numer_denom_ms(100, 1))).unwrap();
            }
        }
        let dec = decode(&p).unwrap();
        assert_eq!((dec.frames.len(), dec.format.as_str()), (2, "gif"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn svg_is_rasterised_large_and_sized_by_its_viewbox() {
        let d = tmp("svg");
        let p = d.join("dot.svg");
        std::fs::write(&p, r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32"><rect width="64" height="32" fill="#00f"/></svg>"##).unwrap();
        let dec = decode(&p).unwrap();
        assert_eq!(dec.dims, (64, 32));
        assert_eq!(dec.frames[0].buffer().dimensions(), (2048, 1024));
        assert_eq!(dec.frames[0].buffer().get_pixel(10, 10).0, [255, 0, 0, 255], "blue in BGRA");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn not_a_picture_is_an_error() {
        let d = tmp("bad");
        let p = d.join("x.png");
        std::fs::write(&p, b"hello").unwrap();
        assert!(decode(&p).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
