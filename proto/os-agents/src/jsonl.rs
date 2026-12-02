//! Read-only JSONL access with bounded memory: the whole file when it is small, otherwise only a head
//! and/or a tail window. Bad lines (partial writes, invalid JSON) are skipped, never fatal.
use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// Longest single line we parse; bigger lines (giant tool outputs or request blobs) are skipped.
const MAX_LINE: usize = 4 * 1024 * 1024;

/// Calls `f` for each parsed line of the byte range [start, end). When `start` > 0 the first
/// (partial) line is dropped. `f` returns false to stop early.
pub fn for_each(path: &Path, start: u64, end: u64, mut f: impl FnMut(Value) -> bool) -> std::io::Result<()> {
    let mut file = File::open(path)?;
    if start > 0 {
        file.seek(SeekFrom::Start(start))?;
    }
    let mut r = BufReader::with_capacity(64 * 1024, file.take(end.saturating_sub(start)));
    let mut buf = Vec::with_capacity(16 * 1024);
    let mut first = start > 0;
    loop {
        buf.clear();
        let n = read_line_capped(&mut r, &mut buf)?;
        if n == 0 {
            break;
        }
        if first {
            first = false;
            continue;
        }
        if buf.len() > MAX_LINE || buf.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&buf) {
            if !f(v) {
                break;
            }
        }
    }
    Ok(())
}

/// Reads one line into `buf` but stops storing after MAX_LINE + 1 bytes (the rest is consumed).
fn read_line_capped(r: &mut impl BufRead, buf: &mut Vec<u8>) -> std::io::Result<usize> {
    let mut total = 0;
    loop {
        let (done, used) = {
            let avail = r.fill_buf()?;
            if avail.is_empty() {
                return Ok(total);
            }
            match avail.iter().position(|&b| b == b'\n') {
                Some(i) => {
                    if buf.len() <= MAX_LINE {
                        buf.extend_from_slice(&avail[..i]);
                    }
                    (true, i + 1)
                }
                None => {
                    if buf.len() <= MAX_LINE {
                        buf.extend_from_slice(avail);
                    }
                    (false, avail.len())
                }
            }
        };
        r.consume(used);
        total += used;
        if done {
            return Ok(total);
        }
    }
}

/// Size of the file in bytes (0 when unreadable).
pub fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_bad_and_partial_lines() {
        let dir = std::env::temp_dir().join(format!("os-agents-jsonl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.jsonl");
        std::fs::write(&p, "{\"a\":1}\nnot json\n\n{\"a\":2}\n{\"a\":3").unwrap();
        let mut seen = Vec::new();
        for_each(&p, 0, u64::MAX, |v| {
            seen.push(v["a"].as_i64().unwrap());
            true
        })
        .unwrap();
        // The unterminated last line is a partial write and is skipped.
        assert_eq!(seen, vec![1, 2]);
        // Starting mid-file drops the partial first line.
        let mut seen = Vec::new();
        for_each(&p, 3, u64::MAX, |v| {
            seen.push(v["a"].as_i64().unwrap());
            true
        })
        .unwrap();
        assert_eq!(seen, vec![2]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
