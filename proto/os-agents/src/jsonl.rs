//! Read-only JSONL access with bounded memory: the whole file when it is small, otherwise only a head
//! and/or a tail window, or only the bytes appended since the last pass (incremental summaries).
//! Bad lines (partial writes, invalid JSON) are skipped, never fatal; oversized lines are reported.
use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// Longest single line the list scanner parses; bigger lines (pasted images, giant tool outputs) are skipped.
pub const MAX_LINE: usize = 4 * 1024 * 1024;
/// The reader allows bigger lines so a user turn with a pasted image still shows its text.
pub const READER_MAX_LINE: usize = 16 * 1024 * 1024;

/// What one pass saw.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pass {
    /// Offset just past the last newline-terminated line consumed (where an incremental pass resumes).
    pub end: u64,
    /// Lines skipped because they were longer than the cap.
    pub big: usize,
}

/// Options of one pass.
#[derive(Clone, Copy)]
pub struct Opts {
    /// Longest line parsed.
    pub max_line: usize,
    /// Drop the first line (it is partial because `start` points into the middle of a line).
    pub skip_first: bool,
    /// Parse the last line even when it has no '\n' (a complete record written without one).
    /// Incremental passes leave it for the next pass instead, since it may still be half written.
    pub unterminated: bool,
}

/// Calls `f` for each parsed line of the byte range [start, end). When `start` > 0 the first
/// (partial) line is dropped. `f` returns false to stop early. Oversized lines are skipped.
#[cfg_attr(not(test), allow(dead_code))]
pub fn for_each(path: &Path, start: u64, end: u64, f: impl FnMut(Value) -> bool) -> std::io::Result<()> {
    scan(path, start, end, Opts { max_line: MAX_LINE, skip_first: start > 0, unterminated: true }, f, |_| {}).map(|_| ())
}

/// The general pass: `on_big(offset)` is called for each line over `opts.max_line`.
pub fn scan(path: &Path, start: u64, end: u64, opts: Opts, mut f: impl FnMut(Value) -> bool, mut on_big: impl FnMut(u64)) -> std::io::Result<Pass> {
    let mut file = File::open(path)?;
    if start > 0 {
        file.seek(SeekFrom::Start(start))?;
    }
    let mut r = BufReader::with_capacity(64 * 1024, file.take(end.saturating_sub(start)));
    let mut buf = Vec::with_capacity(16 * 1024);
    let mut first = opts.skip_first;
    let mut pos = start;
    let mut pass = Pass { end: start, big: 0 };
    loop {
        buf.clear();
        let (n, terminated) = read_line_capped(&mut r, &mut buf, opts.max_line)?;
        if n == 0 {
            break;
        }
        let line_at = pos;
        pos += n as u64;
        if !terminated && !opts.unterminated {
            break;
        }
        if terminated {
            pass.end = pos;
        }
        if first {
            first = false;
            continue;
        }
        if buf.len() > opts.max_line {
            pass.big += 1;
            on_big(line_at);
            continue;
        }
        if buf.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&buf) {
            if !f(v) {
                break;
            }
        }
    }
    Ok(pass)
}

/// Reads one line into `buf` but stops storing after `max + 1` bytes (the rest is consumed).
/// Returns (bytes consumed, ended with '\n').
fn read_line_capped(r: &mut impl BufRead, buf: &mut Vec<u8>, max: usize) -> std::io::Result<(usize, bool)> {
    let mut total = 0;
    loop {
        let (done, used) = {
            let avail = r.fill_buf()?;
            if avail.is_empty() {
                return Ok((total, false));
            }
            match avail.iter().position(|&b| b == b'\n') {
                Some(i) => {
                    if buf.len() <= max {
                        let take = i.min(max + 1 - buf.len());
                        buf.extend_from_slice(&avail[..take]);
                    }
                    (true, i + 1)
                }
                None => {
                    if buf.len() <= max {
                        let take = avail.len().min(max + 1 - buf.len());
                        buf.extend_from_slice(&avail[..take]);
                    }
                    (false, avail.len())
                }
            }
        };
        r.consume(used);
        total += used;
        if done {
            return Ok((total, true));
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

    fn tmp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("os-agents-jsonl-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("a.jsonl")
    }

    #[test]
    fn skips_bad_lines() {
        let p = tmp("bad");
        std::fs::write(&p, "{\"a\":1}\nnot json\n\n{\"a\":2}\n{\"a\":3}").unwrap();
        let mut seen = Vec::new();
        for_each(&p, 0, u64::MAX, |v| {
            seen.push(v["a"].as_i64().unwrap());
            true
        })
        .unwrap();
        // A complete last line without '\n' is still parsed by a full pass.
        assert_eq!(seen, vec![1, 2, 3]);
        // Starting mid-file drops the partial first line.
        let mut seen = Vec::new();
        for_each(&p, 3, u64::MAX, |v| {
            seen.push(v["a"].as_i64().unwrap());
            true
        })
        .unwrap();
        assert_eq!(seen, vec![2, 3]);
        // An incremental pass stops before the unterminated tail and says where to resume.
        let mut seen = Vec::new();
        let pass = scan(&p, 0, u64::MAX, Opts { max_line: MAX_LINE, skip_first: false, unterminated: false }, |v| {
            seen.push(v["a"].as_i64().unwrap());
            true
        }, |_| {})
        .unwrap();
        assert_eq!(seen, vec![1, 2]);
        assert_eq!(pass.end, "{\"a\":1}\nnot json\n\n{\"a\":2}\n".len() as u64);
        // An unterminated line that is not valid JSON (a half-written record) is skipped by a full pass too.
        std::fs::write(&p, "{\"a\":1}\n{\"a\":").unwrap();
        let mut seen = Vec::new();
        for_each(&p, 0, u64::MAX, |v| {
            seen.push(v["a"].as_i64().unwrap());
            true
        })
        .unwrap();
        assert_eq!(seen, vec![1]);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn oversized_and_invalid_utf8_lines_are_skipped_and_reported() {
        let p = tmp("big");
        let mut data = b"{\"a\":1}\n".to_vec();
        data.extend_from_slice(b"{\"a\":\"");
        data.extend(std::iter::repeat(b'x').take(MAX_LINE + 10));
        data.extend_from_slice(b"\"}\n");
        data.extend_from_slice(b"{\"a\":\"\xff\xfe\"}\n");
        data.extend_from_slice(b"{\"a\":2}\n");
        std::fs::write(&p, &data).unwrap();
        let mut seen = Vec::new();
        let mut bigs = Vec::new();
        let pass = scan(&p, 0, u64::MAX, Opts { max_line: MAX_LINE, skip_first: false, unterminated: true }, |v| {
            seen.push(v["a"].as_i64().unwrap_or(-1));
            true
        }, |at| bigs.push(at))
        .unwrap();
        assert_eq!(seen, vec![1, 2]);
        assert_eq!(pass.big, 1);
        assert_eq!(bigs, vec![8]);
        assert_eq!(pass.end, data.len() as u64);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
}
