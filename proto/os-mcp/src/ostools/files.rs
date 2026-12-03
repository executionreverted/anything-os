//! Files: save (visible places in ~), save_anywhere (asks), import_image (into a tile's assets/).
//! A file that gets overwritten goes to the attic first.
use super::cmd::run;
use crate::fsops::write_atomic;
use crate::paths::{expand_home, is_plain_home_path, is_protected, normalize, runtime_dir};
use crate::registry::{arg, object, ok, Outcome, Tool};
use crate::{artifact, attic};
use image::GenericImageView;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const IMAGE_MAX_BYTES: u64 = 8 * 1024 * 1024;
const DITHER_MAX_W: u32 = 640;

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "save",
        describe: || {
            "Writes a text file to a visible place in the user's home folder (~/Documents, ~/Desktop, ...; not hidden \
             folders). An existing file goes to the attic first. For anywhere else use save_anywhere (it asks)."
                .into()
        },
        schema: || object(json!({ "path": { "type": "string" }, "content": { "type": "string" } }), &["path", "content"]),
        run: save,
    },
    Tool {
        name: "save_anywhere",
        describe: || {
            "Writes a text file to any path the user can write (the user is asked first). An existing file goes to \
             the attic first. OS and agent configuration stays off limits."
                .into()
        },
        schema: || object(json!({ "path": { "type": "string" }, "content": { "type": "string" } }), &["path", "content"]),
        run: save_anywhere,
    },
    Tool {
        name: "import_image",
        describe: || {
            "Copies an image into a tile's or deck's assets (~/artifacts/<id>/assets/) from a path in the home folder or \
             an https URL (at most 8 MB). Returns its size and a dithered preview, and the src to use in an Image element."
                .into()
        },
        schema: || {
            object(
                json!({
                    "id": { "type": "string", "description": "the tile or deck the image is for" },
                    "path": { "type": "string" },
                    "url": { "type": "string" }
                }),
                &["id"],
            )
        },
        run: import_image,
    },
];

fn target(args: &Value) -> Result<PathBuf, String> {
    let raw = arg(args, "path");
    let path = normalize(&expand_home(raw));
    if !path.is_absolute() {
        return Err("path must be absolute or start with ~/".into());
    }
    if is_protected(&path) {
        return Err(format!("{} is OS or agent configuration and cannot be written from here.", path.display()));
    }
    Ok(path)
}

fn write(path: &Path, content: &str) -> Outcome {
    let replaced = if path.is_file() {
        let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let entry = attic::store(path, &name, "overwritten by save", true)?;
        format!(" The previous version is in the attic as {entry}.")
    } else {
        String::new()
    };
    write_atomic(path, content.as_bytes())?;
    ok(format!("Saved {} ({} bytes).{replaced}", path.display(), content.len()))
}

fn save(args: &Value) -> Outcome {
    let path = target(args)?;
    if !is_plain_home_path(&path) {
        return Err(format!("save writes visible files in the home folder; use save_anywhere (it asks the user) for {}.", path.display()));
    }
    write(&path, args["content"].as_str().unwrap_or(""))
}

fn save_anywhere(args: &Value) -> Outcome {
    let path = target(args)?;
    write(&path, args["content"].as_str().unwrap_or(""))
}

/// A safe file name from the source's last path segment.
fn asset_name(source: &str, ext: &str) -> String {
    let last = source.rsplit('/').next().unwrap_or("").split(['?', '#']).next().unwrap_or("");
    let stem = Path::new(last).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let stem: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(40).collect();
    let stem = stem.trim_matches('-');
    format!("{}.{ext}", if stem.is_empty() { "image" } else { stem })
}

fn fetch(url: &str) -> Result<PathBuf, String> {
    if !url.starts_with("https://") {
        return Err("url must be https".into());
    }
    let tmp = runtime_dir().join("import-image.tmp");
    run("curl", &["-fsSL", "--max-time", "15", "--max-filesize", &IMAGE_MAX_BYTES.to_string(), "-o", &tmp.to_string_lossy(), url])
        .map_err(|e| format!("download failed: {e}"))?;
    Ok(tmp)
}

/// Grayscale Bayer 4x4 dither in two inks (black and the f2f2f2 rest ink), at most 640 px wide.
fn dither(img: &image::DynamicImage) -> image::GrayImage {
    const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let img = if img.width() > DITHER_MAX_W { img.resize(DITHER_MAX_W, u32::MAX, image::imageops::FilterType::Triangle) } else { img.clone() };
    let mut gray = img.to_luma8();
    for (x, y, p) in gray.enumerate_pixels_mut() {
        let threshold = (BAYER[(y % 4) as usize][(x % 4) as usize] as u16 * 16 + 8) as u8;
        p.0[0] = if p.0[0] > threshold { 0xf2 } else { 0x00 };
    }
    gray
}

fn import_image(args: &Value) -> Outcome {
    let id = arg(args, "id");
    artifact::writable_id(id)?;
    let (source, from) = match (arg(args, "path"), arg(args, "url")) {
        (p, "") if !p.is_empty() => {
            let path = normalize(&expand_home(p));
            if !path.is_file() || !is_plain_home_path(&path) {
                return Err(format!("{p} is not a file in the home folder"));
            }
            (path, p.to_string())
        }
        ("", u) if !u.is_empty() => (fetch(u)?, u.to_string()),
        _ => return Err("give exactly one of path or url".into()),
    };
    let size = std::fs::metadata(&source).map(|m| m.len()).unwrap_or(0);
    if size > IMAGE_MAX_BYTES {
        return Err(format!("the image is {} MB (max 8 MB)", size / (1024 * 1024)));
    }
    let reader = image::ImageReader::open(&source).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string())?;
    let format = reader.format().ok_or("not an image (png, jpeg, webp or gif)")?;
    let img = reader.decode().map_err(|e| format!("could not decode the image: {e}"))?;
    let ext = format.extensions_str().first().copied().unwrap_or("img");
    let name = asset_name(&from, ext);
    let assets = artifact::dir(id).join("assets");
    std::fs::create_dir_all(&assets).map_err(|e| e.to_string())?;
    std::fs::copy(&source, assets.join(&name)).map_err(|e| e.to_string())?;
    if from.starts_with("https://") {
        let _ = std::fs::remove_file(&source);
    }
    let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
    let preview = assets.join(format!("{stem}.dither.png"));
    dither(&img).save(&preview).map_err(|e| e.to_string())?;
    let (w, h) = img.dimensions();
    ok(format!(
        "Imported {w}x{h} as ~/artifacts/{id}/assets/{name}. Dithered preview: {}. Use \
         {{\"type\": \"Image\", \"props\": {{\"src\": \"~/artifacts/{id}/assets/{name}\", \"dither\": true}}}}.",
        preview.display()
    ))
}
