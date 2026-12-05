//! Running an export: picks the encoder (the GPU's when ffmpeg has one and the device is there,
//! else x264, and x264 again when the GPU run fails), runs ffmpeg with `-progress pipe:1`, reports
//! the fraction done and stops on cancel (the partial file is removed).
use crate::graph::{self, Encoder, Preset};
use crate::model::Timeline;
use crate::probe::Probe;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

/// One line of ffmpeg's `-progress` output, as far as os-cut cares.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// Output time reached, in seconds.
    Time(f64),
    /// Encoding speed relative to real time.
    Speed(f64),
    /// `progress=end`.
    End,
    Other,
}

/// Reads one `key=value` line. `out_time_us` (and the misnamed `out_time_ms`, also microseconds)
/// or `out_time=HH:MM:SS.micro`; `N/A` values are Other.
pub fn parse_line(line: &str) -> Line {
    let Some((k, v)) = line.trim().split_once('=') else {
        return Line::Other;
    };
    let v = v.trim();
    match k.trim() {
        "out_time_us" | "out_time_ms" => v.parse::<i64>().ok().filter(|us| *us >= 0).map_or(Line::Other, |us| Line::Time(us as f64 / 1e6)),
        "out_time" => clock(v).map_or(Line::Other, Line::Time),
        "speed" => v.trim_end_matches('x').trim().parse::<f64>().ok().filter(|s| s.is_finite()).map_or(Line::Other, Line::Speed),
        "progress" if v == "end" => Line::End,
        _ => Line::Other,
    }
}

/// "HH:MM:SS.ffffff" in seconds.
fn clock(v: &str) -> Option<f64> {
    let mut it = v.split(':');
    let (h, m, s) = (it.next()?.parse::<f64>().ok()?, it.next()?.parse::<f64>().ok()?, it.next()?.parse::<f64>().ok()?);
    (h >= 0.0 && m >= 0.0 && s >= 0.0).then_some(h * 3600.0 + m * 60.0 + s)
}

/// The fraction done, 0..=1.
pub fn fraction(at: f64, total: f64) -> f32 {
    if total <= 0.0 {
        0.0
    } else {
        (at / total).clamp(0.0, 1.0) as f32
    }
}

/// Which encoder this machine has: ffmpeg's encoder list and the device node must both be there.
pub fn detect_encoder() -> Encoder {
    let list = Command::new("ffmpeg").args(["-hide_banner", "-encoders"]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    let Ok(list) = list else { return Encoder::X264 };
    pick_encoder(&String::from_utf8_lossy(&list.stdout), Path::new("/dev/nvidia0").exists(), Path::new(graph::VAAPI_DEVICE).exists())
}

pub fn pick_encoder(encoders: &str, nvidia: bool, render_node: bool) -> Encoder {
    let has = |name: &str| encoders.lines().any(|l| l.split_whitespace().nth(1) == Some(name));
    if nvidia && has("h264_nvenc") {
        Encoder::Nvenc
    } else if render_node && has("h264_vaapi") {
        Encoder::Vaapi
    } else {
        Encoder::X264
    }
}

/// What the export thread tells the UI.
#[derive(Debug)]
pub enum Event {
    Progress(f32),
    /// The GPU encoder failed; trying again on the CPU.
    Fallback,
    Done(PathBuf),
    Failed(String),
    Cancelled,
}

/// A planned export.
pub struct Job {
    pub tl: Timeline,
    pub sources: Vec<Probe>,
    pub preset: Preset,
    pub encoder: Encoder,
    /// Lossless and instant: only cuts on keyframes.
    pub copy: bool,
    pub font: String,
    pub out: PathBuf,
}

/// Runs a job on the calling thread (start it on its own), sending events until a final one.
pub fn run(job: Job, cancel: Arc<AtomicBool>, tx: Sender<Event>) {
    let total = job.tl.duration();
    let mut list_file = None;
    let argv = if job.copy {
        let list = if job.tl.clips.len() > 1 {
            let dir = std::env::temp_dir();
            let p = dir.join(format!("os-cut-{}-{}.ffconcat", std::process::id(), now_ms()));
            if let Err(e) = std::fs::write(&p, graph::concat_list(&job.tl, &job.sources)) {
                let _ = tx.send(Event::Failed(e.to_string()));
                return;
            }
            list_file = Some(p.clone());
            Some(p)
        } else {
            None
        };
        graph::copy_argv(&job.tl, &job.sources, list.as_deref(), &job.out)
    } else {
        graph::encode_argv(&job.tl, &job.sources, job.preset, job.encoder, &job.font, &job.out)
    };
    let mut result = once(&argv, total, &cancel, &tx);
    let gpu = !job.copy && job.encoder != Encoder::X264 && matches!(job.preset, Preset::Share | Preset::High);
    if gpu && matches!(result, Outcome::Failed(_)) && !cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&job.out);
        let _ = tx.send(Event::Fallback);
        let argv = graph::encode_argv(&job.tl, &job.sources, job.preset, Encoder::X264, &job.font, &job.out);
        result = once(&argv, total, &cancel, &tx);
    }
    if let Some(p) = list_file {
        let _ = std::fs::remove_file(p);
    }
    let _ = tx.send(match result {
        Outcome::Done => Event::Done(job.out),
        Outcome::Cancelled => {
            let _ = std::fs::remove_file(&job.out);
            Event::Cancelled
        }
        Outcome::Failed(e) => {
            let _ = std::fs::remove_file(&job.out);
            Event::Failed(e)
        }
    });
}

enum Outcome {
    Done,
    Cancelled,
    Failed(String),
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

fn once(argv: &[String], total: f64, cancel: &Arc<AtomicBool>, tx: &Sender<Event>) -> Outcome {
    log::info!("[cut] ffmpeg {}", argv.join(" "));
    let child = Command::new("ffmpeg").args(argv).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(_) => return Outcome::Failed("ffmpeg is not installed".into()),
    };
    // stderr on its own thread, so a chatty ffmpeg never blocks on a full pipe.
    let mut err = child.stderr.take();
    let errs = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = err.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    // Cancel stops ffmpeg at once, even while it prints nothing (palettegen reads the whole cut
    // before it writes); the pid can't be reused before `wait` below reaps it.
    let pid = child.id() as i32;
    let finished = Arc::new(AtomicBool::new(false));
    {
        let (finished, cancel) = (finished.clone(), cancel.clone());
        std::thread::spawn(move || {
            while !finished.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    // SAFETY: plain kill(2) on our own child.
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
    }
    let out = child.stdout.take();
    let mut cancelled = false;
    if let Some(out) = out {
        for line in BufReader::new(out).lines() {
            if cancel.load(Ordering::Relaxed) {
                cancelled = true;
                let _ = child.kill();
                break;
            }
            let Ok(line) = line else { break };
            match parse_line(&line) {
                Line::Time(t) => {
                    let _ = tx.send(Event::Progress(fraction(t, total)));
                }
                Line::End => {
                    let _ = tx.send(Event::Progress(1.0));
                }
                _ => {}
            }
        }
    }
    let status = child.wait();
    finished.store(true, Ordering::Relaxed);
    let stderr = errs.join().unwrap_or_default();
    if cancelled || cancel.load(Ordering::Relaxed) {
        return Outcome::Cancelled;
    }
    match status {
        Ok(s) if s.success() => Outcome::Done,
        _ => {
            let last = stderr.trim().lines().last().unwrap_or("ffmpeg failed").to_string();
            log::warn!("[cut] export failed: {stderr}");
            Outcome::Failed(last)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines() {
        assert_eq!(parse_line("out_time_us=1500000"), Line::Time(1.5));
        assert_eq!(parse_line("out_time_ms=2000000"), Line::Time(2.0));
        assert_eq!(parse_line("out_time=00:01:02.500000"), Line::Time(62.5));
        assert_eq!(parse_line("out_time_us=N/A"), Line::Other);
        assert_eq!(parse_line("out_time_us=-9223372036854775807"), Line::Other);
        assert_eq!(parse_line("speed=2.13x"), Line::Speed(2.13));
        assert_eq!(parse_line("speed=N/A"), Line::Other);
        assert_eq!(parse_line("progress=end"), Line::End);
        assert_eq!(parse_line("progress=continue"), Line::Other);
        assert_eq!(parse_line("frame=42"), Line::Other);
        assert_eq!(parse_line("garbage"), Line::Other);
    }

    #[test]
    fn a_real_progress_block() {
        let block = "frame=90\nfps=0.00\nstream_0_0_q=-1.0\nbitrate=N/A\ntotal_size=N/A\nout_time_us=3000000\nout_time_ms=3000000\nout_time=00:00:03.000000\ndup_frames=0\ndrop_frames=0\nspeed=6.01x\nprogress=continue\n";
        let times: Vec<f64> = block.lines().filter_map(|l| if let Line::Time(t) = parse_line(l) { Some(t) } else { None }).collect();
        assert_eq!(times, vec![3.0, 3.0, 3.0]);
        assert_eq!(fraction(3.0, 6.0), 0.5);
        assert_eq!(fraction(9.0, 6.0), 1.0);
        assert_eq!(fraction(1.0, 0.0), 0.0);
    }

    #[test]
    fn encoder_choice() {
        let list = " V....D libx264              libx264 H.264\n V....D h264_nvenc           NVIDIA NVENC\n V....D h264_vaapi           H.264/AVC (VAAPI)\n";
        assert_eq!(pick_encoder(list, true, true), Encoder::Nvenc);
        assert_eq!(pick_encoder(list, false, true), Encoder::Vaapi);
        assert_eq!(pick_encoder(list, false, false), Encoder::X264);
        assert_eq!(pick_encoder(" V....D libx264 x\n", true, true), Encoder::X264);
    }
}
