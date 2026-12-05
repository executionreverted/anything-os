//! The info line: size, format, file size and, for camera pictures, the EXIF basics (camera, aperture,
//! shutter, ISO, focal length, when it was taken). Read once per picture with the decode.
use exif::{In, Reader, Tag, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shot {
    pub camera: Option<String>,
    pub aperture: Option<String>,
    pub shutter: Option<String>,
    pub iso: Option<String>,
    pub focal: Option<String>,
    pub taken: Option<String>,
}

fn rational(v: &Value) -> Option<(u32, u32)> {
    match v {
        Value::Rational(r) if !r.is_empty() && r[0].denom != 0 => Some((r[0].num, r[0].denom)),
        _ => None,
    }
}

fn number(v: f64) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

/// "1/120 s" under a second, "2 s" or "0.5 s" otherwise.
pub fn shutter((num, den): (u32, u32)) -> String {
    let t = num as f64 / den as f64;
    if t < 1.0 && t > 0.0 {
        format!("1/{} s", (1.0 / t).round() as u64)
    } else {
        format!("{} s", number(t))
    }
}

/// "2024:06:01 14:22:33" → "2024-06-01 14:22".
pub fn taken(raw: &str) -> Option<String> {
    let raw = raw.trim().trim_matches('"');
    let (d, t) = raw.split_once(' ')?;
    let d = d.replace(':', "-");
    (d.len() == 10 && t.len() >= 5).then(|| format!("{d} {}", &t[..5]))
}

/// The camera fields of a raw EXIF block (the TIFF structure a decoder hands over).
pub fn shot(raw: Vec<u8>) -> Shot {
    let Ok(ex) = Reader::new().read_raw(raw) else { return Shot::default() };
    let text = |tag: Tag| {
        ex.get_field(tag, In::PRIMARY).map(|f| f.display_value().to_string().trim().trim_matches('"').trim().to_string()).filter(|s| !s.is_empty())
    };
    let ratio = |tag: Tag| ex.get_field(tag, In::PRIMARY).and_then(|f| rational(&f.value));
    let camera = match (text(Tag::Make), text(Tag::Model)) {
        (Some(make), Some(model)) if model.to_lowercase().starts_with(&make.to_lowercase()) => Some(model),
        (Some(make), Some(model)) => Some(format!("{make} {model}")),
        (a, b) => a.or(b),
    };
    Shot {
        camera,
        aperture: ratio(Tag::FNumber).map(|(n, d)| format!("f/{}", number(n as f64 / d as f64))),
        shutter: ratio(Tag::ExposureTime).map(shutter),
        iso: text(Tag::PhotographicSensitivity).map(|i| format!("ISO {i}")),
        focal: ratio(Tag::FocalLength).map(|(n, d)| format!("{} mm", number(n as f64 / d as f64))),
        taken: text(Tag::DateTimeOriginal).or_else(|| text(Tag::DateTime)).and_then(|t| taken(&t)),
    }
}

/// The whole line, " · " between the parts that are there.
pub fn line(dims: (u32, u32), format: &str, bytes: &str, shot: &Shot) -> String {
    let mut parts = vec![format!("{} × {}", dims.0, dims.1), format.to_uppercase(), bytes.to_string()];
    parts.extend([&shot.camera, &shot.aperture, &shot.shutter, &shot.iso, &shot.focal, &shot.taken].into_iter().flatten().cloned());
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_fields_print_for_people() {
        assert_eq!(shutter((1, 120)), "1/120 s");
        assert_eq!(shutter((10, 1250)), "1/125 s");
        assert_eq!(shutter((2, 1)), "2 s");
        assert_eq!(shutter((5, 10)), "1/2 s");
        assert_eq!(taken("2024:06:01 14:22:33").as_deref(), Some("2024-06-01 14:22"));
        assert_eq!(taken("garbage"), None);
    }

    #[test]
    fn the_line_skips_what_is_missing() {
        let s = Shot { camera: Some("iPhone 13".into()), aperture: Some("f/1.6".into()), iso: Some("ISO 50".into()), ..Default::default() };
        assert_eq!(line((4032, 3024), "jpeg", "2.4 MB", &s), "4032 × 3024 · JPEG · 2.4 MB · iPhone 13 · f/1.6 · ISO 50");
        assert_eq!(line((16, 16), "png", "1 KB", &Shot::default()), "16 × 16 · PNG · 1 KB");
    }

    #[test]
    fn no_exif_is_no_fields() {
        assert_eq!(shot(vec![1, 2, 3]), Shot::default());
    }
}
