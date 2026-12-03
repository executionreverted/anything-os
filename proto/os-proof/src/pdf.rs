//! Deck export: one JPEG (q88) page per slide on a 960x540 MediaBox, with an invisible text layer
//! (render mode 3) at the layout rects so the PDF is searchable. Helvetica with WinAnsi encoding;
//! the Turkish letters WinAnsi lacks take the cp1254 code points through /Differences.
use crate::page::Page;
use image::RgbaImage;
use std::io::Write;

pub const PAGE_W: f32 = 960.0;
pub const PAGE_H: f32 = 540.0;
const QUALITY: u8 = 88;

/// WinAnsi code for a character, with Ğ İ Ş ğ ı ş on the cp1254 positions. None if Helvetica
/// WinAnsi cannot show it.
fn win_ansi(c: char) -> Option<u8> {
    Some(match c {
        ' '..='~' => c as u8,
        'Ğ' => 0xD0,
        'İ' => 0xDD,
        'Ş' => 0xDE,
        'ğ' => 0xF0,
        'ı' => 0xFD,
        'ş' => 0xFE,
        // These Latin-1 letters gave their slots to the Turkish ones above.
        'Ð' | 'Ý' | 'Þ' | 'ð' | 'ý' | 'þ' => return None,
        '\u{A0}'..='\u{FF}' => c as u32 as u8,
        '€' => 0x80,
        '‚' => 0x82,
        'ƒ' => 0x83,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        'ˆ' => 0x88,
        '‰' => 0x89,
        'Š' => 0x8A,
        '‹' => 0x8B,
        'Œ' => 0x8C,
        'Ž' => 0x8E,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '˜' => 0x98,
        '™' => 0x99,
        'š' => 0x9A,
        '›' => 0x9B,
        'œ' => 0x9C,
        'ž' => 0x9E,
        'Ÿ' => 0x9F,
        '−' => b'-',
        '→' => b'>',
        _ => return None,
    })
}

/// A PDF literal string in WinAnsi bytes, escaped.
fn literal(text: &str) -> String {
    let mut out = String::from("(");
    for c in text.chars() {
        let b = win_ansi(c).unwrap_or(b'?');
        match b {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(b as char);
            }
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\{b:03o}")),
        }
    }
    out.push(')');
    out
}

/// A PDF text string for metadata (UTF-16BE with a BOM, as hex).
fn utf16(text: &str) -> String {
    let mut out = String::from("<FEFF");
    for u in text.encode_utf16() {
        out.push_str(&format!("{u:04X}"));
    }
    out.push('>');
    out
}

fn jpeg(img: &RgbaImage) -> anyhow::Result<Vec<u8>> {
    let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, QUALITY).encode_image(&rgb)?;
    Ok(bytes)
}

/// The invisible text layer for one page, in PDF coordinates (origin bottom-left).
fn text_layer(page: &Page) -> String {
    let k = PAGE_W / page.w;
    let mut ops = String::from("BT 3 Tr\n");
    for item in &page.items {
        let lines: Vec<(String, f32, f32)> = match &item.paint {
            crate::page::Paint::Text(f) => f.lines.iter().enumerate().map(|(i, l)| (l.clone(), f.size, item.rect.y + i as f32 * f.line_h + f.size)).collect(),
            crate::page::Paint::Dots { text, .. } => vec![(text.clone(), item.rect.h, item.rect.bottom())],
            _ => continue,
        };
        for (line, size, baseline) in lines {
            if line.trim().is_empty() {
                continue;
            }
            ops.push_str(&format!("/F1 {:.1} Tf 1 0 0 1 {:.1} {:.1} Tm {} Tj\n", size * k, item.rect.x * k, PAGE_H - baseline * k, literal(&line)));
        }
    }
    ops.push_str("ET\n");
    ops
}

struct Writer {
    buf: Vec<u8>,
    offsets: Vec<usize>,
}

impl Writer {
    fn object(&mut self, id: usize, body: &[u8]) {
        if self.offsets.len() < id {
            self.offsets.resize(id, 0);
        }
        self.offsets[id - 1] = self.buf.len();
        let _ = writeln!(self.buf, "{id} 0 obj");
        self.buf.extend_from_slice(body);
        self.buf.extend_from_slice(b"\nendobj\n");
    }

    fn stream(&mut self, id: usize, dict: &str, data: &[u8]) {
        let mut body = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream");
        self.object(id, &body);
    }
}

/// Writes the PDF: one page per (render, layout) pair.
pub fn write(path: &std::path::Path, title: &str, pages: &[(RgbaImage, Page)]) -> anyhow::Result<()> {
    let mut w = Writer { buf: b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec(), offsets: Vec::new() };
    // 1 catalog, 2 pages, 3 font, 4 info; then 3 objects per page: page, contents, image.
    let page_id = |i: usize| 5 + i * 3;
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", page_id(i))).collect();
    w.object(1, b"<< /Type /Catalog /Pages 2 0 R >>");
    w.object(2, format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).as_bytes());
    w.object(
        3,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Type /Encoding /BaseEncoding /WinAnsiEncoding \
/Differences [208 /Gbreve 221 /Idotaccent /Scedilla 240 /gbreve 253 /dotlessi /scedilla] >> >>",
    );
    w.object(4, format!("<< /Title {} /Producer (os-proof) >>", utf16(title)).as_bytes());
    for (i, (img, layout)) in pages.iter().enumerate() {
        let (pid, cid, iid) = (page_id(i), page_id(i) + 1, page_id(i) + 2);
        w.object(
            pid,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W} {PAGE_H}] /Resources << /XObject << /Im0 {iid} 0 R >> /Font << /F1 3 0 R >> >> /Contents {cid} 0 R >>"
            )
            .as_bytes(),
        );
        let contents = format!("q {PAGE_W} 0 0 {PAGE_H} 0 0 cm /Im0 Do Q\n{}", text_layer(layout));
        w.stream(cid, "", contents.as_bytes());
        let data = jpeg(img)?;
        w.stream(iid, &format!("/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode", img.width(), img.height()), &data);
    }
    let xref = w.buf.len();
    let _ = write!(w.buf, "xref\n0 {}\n0000000000 65535 f \n", w.offsets.len() + 1);
    for off in &w.offsets {
        let _ = writeln!(w.buf, "{off:010} 00000 n ");
    }
    let _ = write!(w.buf, "trailer\n<< /Size {} /Root 1 0 R /Info 4 0 R >>\nstartxref\n{xref}\n%%EOF\n", w.offsets.len() + 1);
    std::fs::write(path, &w.buf)?;
    Ok(())
}

/// Speaker notes next to the PDF: `<title>.notes.md`.
pub fn notes(deck: &serde_json::Value) -> String {
    let mut out = format!("# {}\n", deck["title"].as_str().unwrap_or(""));
    for (i, slide) in crate::deck::slides(deck).iter().enumerate() {
        let title = slide["title"].as_str().unwrap_or("");
        out.push_str(&format!("\n## {:02} · {title}\n", i + 1));
        if let Some(n) = slide["notes"].as_str() {
            out.push_str(&format!("\n{n}\n"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::Source;
    use crate::deck;
    use crate::picture::Pictures;
    use os_genui::FixedMeasure;
    use std::path::Path;

    #[test]
    fn turkish_letters_map_to_cp1254_slots() {
        assert_eq!(literal("ĞİŞğış"), "(\\320\\335\\336\\360\\375\\376)");
        assert_eq!(literal("Çöü"), "(\\307\\366\\374)");
        assert_eq!(literal("a(b)\\"), "(a\\(b\\)\\\\)");
        assert_eq!(literal("✓"), "(?)");
    }

    #[test]
    fn pdf_has_one_page_per_slide_and_a_valid_xref() {
        let deck = crate::fixtures::tr();
        let pictures = Pictures::new();
        let src = Source { artifact: "test", dir: Path::new("/nonexistent"), lang: deck::lang(&deck), pictures: &pictures };
        let pages: Vec<(RgbaImage, Page)> = deck::pages(&deck, &FixedMeasure::default(), &src).into_iter().map(|p| (RgbaImage::new(64, 36), p)).collect();
        let path = std::env::temp_dir().join(format!("os-proof-test-{}.pdf", std::process::id()));
        write(&path, "Haftalık özet", &pages).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let text = String::from_utf8_lossy(&bytes);
        assert_eq!(text.matches("/Type /Page ").count(), pages.len());
        assert!(text.contains("/MediaBox [0 0 960 540]"));
        assert!(text.contains("3 Tr"));
        // The Turkish title is in the text layer through the cp1254 slots (ı is octal 375).
        assert!(text.contains(r"(Haftal\375k \366zet)"), "{}", &text[..2000.min(text.len())]);
        // Every xref offset points at its object header (checked on bytes: the JPEGs are binary).
        let tail = String::from_utf8_lossy(&bytes[bytes.len() - 64..]).into_owned();
        let xref_at: usize = tail.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        let table = String::from_utf8(bytes[xref_at..].to_vec()).unwrap();
        let entries: Vec<&str> = table.lines().skip(3).take_while(|l| l.ends_with(" n ")).collect();
        assert_eq!(entries.len(), 4 + 3 * pages.len());
        for (n, line) in entries.iter().enumerate() {
            let off: usize = line[..10].parse().unwrap();
            assert!(bytes[off..].starts_with(format!("{} 0 obj", n + 1).as_bytes()), "object {}", n + 1);
        }
    }

    #[test]
    fn notes_list_every_slide() {
        let md = notes(&crate::fixtures::q4());
        assert!(md.starts_with("# Q4 plans"));
        assert_eq!(md.matches("\n## ").count(), 10);
        assert!(md.contains("Open with the one number."));
    }
}
