//! Pictures and sound for the editor, all from ffmpeg subprocesses off the UI thread: single frames
//! (thumbnails with keyframe seeking, the exact frame under the playhead), the playback stream (raw
//! BGRA frames scaled to the preview), the waveform (peaks of a 2 kHz mono decode) and the preview
//! sound (ffmpeg playing to PulseAudio / PipeWire itself, started with the picture).
use crate::probe::{ff_path, Probe};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

/// Waveform buckets per second of source.
pub const PEAKS_PER_SEC: f64 = 50.0;
const WAVE_RATE: u32 = 2000;
/// Thumbnails per source at most.
const THUMBS_MAX: f64 = 48.0;

/// One decoded picture, BGRA (what gpui's RenderImage takes).
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}

fn even(x: f64) -> u32 {
    ((x / 2.0).round() as u32).max(1) * 2
}

/// The decode size of a source's picture turned by `rotate`, fitted inside `max` (never larger
/// than the picture itself), even.
pub fn fit_dims(display: (u32, u32), rotate: u32, max: (u32, u32)) -> (u32, u32) {
    let (w, h) = if rotate % 180 == 90 { (display.1, display.0) } else { display };
    if w == 0 || h == 0 {
        return (max.0.max(2), max.1.max(2));
    }
    let k = (max.0 as f64 / w as f64).min(max.1 as f64 / h as f64).min(1.0);
    (even(w as f64 * k), even(h as f64 * k))
}

fn rotate_vf(rotate: u32) -> &'static str {
    match rotate {
        90 => "transpose=1,",
        180 => "hflip,vflip,",
        270 => "transpose=2,",
        _ => "",
    }
}

fn quiet() -> Vec<String> {
    ["-hide_banner", "-nostdin", "-loglevel", "error"].map(String::from).to_vec()
}

/// One frame at source time `t`. `exact` decodes from the keyframe before `t` up to `t`; without
/// it ffmpeg shows the keyframe itself (instant, for scrubbing and thumbnails).
pub fn frame_argv(path: &Path, t: f64, dims: (u32, u32), rotate: u32, exact: bool) -> Vec<String> {
    let mut a = quiet();
    if !exact {
        a.push("-noaccurate_seek".into());
    }
    a.extend(["-ss".into(), format!("{:.3}", t.max(0.0)), "-i".into(), ff_path(path), "-an".into(), "-frames:v".into(), "1".into()]);
    a.extend(["-vf".into(), format!("{}scale={}:{}", rotate_vf(rotate), dims.0, dims.1)]);
    a.extend(["-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"].map(String::from));
    a
}

/// The picture of a clip from `t` for `len` source seconds, at a constant `fps`.
pub fn stream_argv(path: &Path, t: f64, len: f64, fps: (u32, u32), dims: (u32, u32), rotate: u32) -> Vec<String> {
    let mut a = quiet();
    a.extend(["-ss".into(), format!("{:.3}", t.max(0.0)), "-t".into(), format!("{:.3}", len.max(0.0)), "-i".into(), ff_path(path), "-an".into()]);
    a.extend(["-vf".into(), format!("{}fps={}/{},scale={}:{}", rotate_vf(rotate), fps.0, fps.1, dims.0, dims.1)]);
    a.extend(["-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"].map(String::from));
    a
}

/// The sound of a clip from `t` for `len` source seconds at `speed`, played by ffmpeg itself.
pub fn sound_argv(path: &Path, t: f64, len: f64, speed: f64) -> Vec<String> {
    let mut a = quiet();
    a.extend(["-ss".into(), format!("{:.3}", t.max(0.0)), "-t".into(), format!("{:.3}", len.max(0.0)), "-i".into(), ff_path(path), "-vn".into()]);
    if speed != 1.0 {
        a.extend(["-af".into(), format!("atempo={speed:.3}")]);
    }
    a.extend(["-f", "pulse", "-name", "os-cut", "os-cut"].map(String::from));
    a
}

/// The whole sound as 16-bit mono at 2 kHz, for the waveform.
pub fn wave_argv(path: &Path) -> Vec<String> {
    let mut a = quiet();
    a.extend(["-i".into(), ff_path(path), "-vn".into(), "-ac".into(), "1".into(), "-ar".into(), WAVE_RATE.to_string()]);
    a.extend(["-f", "s16le", "pipe:1"].map(String::from));
    a
}

/// Peak levels (0..=255) per bucket of `per` samples, square-root shaped so quiet passages still
/// show (the matrix has few rows).
pub fn peaks(samples: &[i16], per: usize) -> Vec<u8> {
    samples
        .chunks(per.max(1))
        .map(|c| {
            let peak = c.iter().map(|s| (*s as i32).unsigned_abs()).max().unwrap_or(0) as f64 / 32768.0;
            (peak.min(1.0).sqrt() * 255.0).round() as u8
        })
        .collect()
}

/// When the thumbnails of a source are taken (source seconds) and how far apart.
pub fn thumb_times(duration: f64) -> (Vec<f64>, f64) {
    let every = (duration / THUMBS_MAX).max(0.5);
    let n = (duration / every).ceil().max(1.0) as usize;
    ((0..n).map(|i| ((i as f64 + 0.5) * every).min((duration - 0.05).max(0.0))).collect(), every)
}

fn ffmpeg(argv: &[String]) -> std::io::Result<Child> {
    Command::new("ffmpeg").args(argv).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
}

/// Runs a single-frame decode.
pub fn read_frame(argv: &[String], dims: (u32, u32)) -> Option<Frame> {
    let mut child = ffmpeg(argv).ok()?;
    let mut buf = vec![0u8; dims.0 as usize * dims.1 as usize * 4];
    let ok = child.stdout.take().is_some_and(|mut o| o.read_exact(&mut buf).is_ok());
    let _ = child.kill();
    let _ = child.wait();
    ok.then_some(Frame { w: dims.0, h: dims.1, bgra: buf })
}

/// The waveform of a source (empty when it has no sound or ffmpeg fails).
pub fn waveform(path: &Path) -> Vec<u8> {
    let Ok(mut child) = ffmpeg(&wave_argv(path)) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_end(&mut bytes);
    }
    let _ = child.wait();
    let samples: Vec<i16> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    peaks(&samples, (WAVE_RATE as f64 / PEAKS_PER_SEC) as usize)
}

/// One stretch of playback: a clip from the playhead on.
#[derive(Clone, Debug)]
pub struct Segment {
    pub path: PathBuf,
    pub src_in: f64,
    pub src_len: f64,
    pub speed: f64,
    /// Where it starts on the timeline.
    pub start: f64,
    pub fps: (u32, u32),
    pub dims: (u32, u32),
}

impl Segment {
    pub fn of(p: &Probe, src_in: f64, src_len: f64, speed: f64, start: f64, dims: (u32, u32)) -> Segment {
        let fps = p.video.as_ref().map(|v| (v.fps_num.max(1), v.fps_den.max(1))).filter(|(n, d)| (*n as f64 / *d as f64) <= 120.0).unwrap_or((30, 1));
        Segment { path: p.path.clone(), src_in, src_len, speed, start, fps, dims }
    }
}

/// Decoded playback frames in timeline order: (timeline seconds, frame). Dropping it stops the
/// decoder (its next send fails, it kills ffmpeg).
pub struct Stream {
    pub rx: Receiver<(f64, Frame)>,
    stop: Arc<AtomicBool>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn play(segments: Vec<Segment>, rotate: u32) -> Stream {
    let (tx, rx) = sync_channel::<(f64, Frame)>(6);
    let stop = Arc::new(AtomicBool::new(false));
    let halt = stop.clone();
    std::thread::spawn(move || {
        for s in segments {
            if halt.load(Ordering::Relaxed) {
                return;
            }
            let Ok(mut child) = ffmpeg(&stream_argv(&s.path, s.src_in, s.src_len, s.fps, s.dims, rotate)) else {
                return;
            };
            let Some(mut out) = child.stdout.take() else {
                return;
            };
            let size = s.dims.0 as usize * s.dims.1 as usize * 4;
            let step = s.fps.1 as f64 / s.fps.0 as f64 / s.speed;
            let mut k = 0u64;
            loop {
                let mut buf = vec![0u8; size];
                if out.read_exact(&mut buf).is_err() {
                    break;
                }
                let t = s.start + k as f64 * step;
                k += 1;
                if halt.load(Ordering::Relaxed) || tx.send((t, Frame { w: s.dims.0, h: s.dims.1, bgra: buf })).is_err() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    });
    Stream { rx, stop }
}

/// The preview sound: one ffmpeg per segment, in turn. `failed` is set when ffmpeg can't play
/// (no PulseAudio output in this ffmpeg, no server): the picture plays on without it.
pub struct Sound {
    stop: Arc<AtomicBool>,
    pub failed: Arc<AtomicBool>,
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A stretch of sound: a source range at a speed, or silence for `len` timeline seconds.
#[derive(Clone, Debug)]
pub enum Audible {
    Play { path: PathBuf, src_in: f64, src_len: f64, speed: f64 },
    Silence(f64),
}

pub fn sound(parts: Vec<Audible>) -> Sound {
    let stop = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    let (halt, bad) = (stop.clone(), failed.clone());
    std::thread::spawn(move || {
        for part in parts {
            if halt.load(Ordering::Relaxed) {
                return;
            }
            match part {
                Audible::Silence(len) => {
                    let end = std::time::Instant::now() + Duration::from_secs_f64(len.max(0.0));
                    while std::time::Instant::now() < end {
                        if halt.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                Audible::Play { path, src_in, src_len, speed } => {
                    let child = Command::new("ffmpeg").args(sound_argv(&path, src_in, src_len, speed)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
                    let Ok(mut child) = child else {
                        bad.store(true, Ordering::Relaxed);
                        return;
                    };
                    loop {
                        if halt.load(Ordering::Relaxed) {
                            let _ = child.kill();
                            let _ = child.wait();
                            return;
                        }
                        match child.try_wait() {
                            Ok(Some(status)) => {
                                if !status.success() {
                                    bad.store(true, Ordering::Relaxed);
                                    return;
                                }
                                break;
                            }
                            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
                            Err(_) => return,
                        }
                    }
                }
            }
        }
    });
    Sound { stop, failed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_sizes_fit_and_stay_even() {
        assert_eq!(fit_dims((1920, 1080), 0, (960, 960)), (960, 540));
        assert_eq!(fit_dims((1920, 1080), 90, (960, 960)), (540, 960));
        assert_eq!(fit_dims((640, 360), 0, (1280, 1280)), (640, 360));
        assert_eq!(fit_dims((1281, 721), 0, (1281, 721)), (1282, 722));
    }

    #[test]
    fn frame_and_stream_argv() {
        let p = Path::new("/v/a.mp4");
        assert_eq!(
            frame_argv(p, 2.5, (640, 360), 0, false).join(" "),
            "-hide_banner -nostdin -loglevel error -noaccurate_seek -ss 2.500 -i file:/v/a.mp4 -an -frames:v 1 -vf scale=640:360 -f rawvideo -pix_fmt bgra pipe:1"
        );
        assert_eq!(
            frame_argv(p, -1.0, (360, 640), 90, true).join(" "),
            "-hide_banner -nostdin -loglevel error -ss 0.000 -i file:/v/a.mp4 -an -frames:v 1 -vf transpose=1,scale=360:640 -f rawvideo -pix_fmt bgra pipe:1"
        );
        assert_eq!(
            stream_argv(p, 1.0, 3.0, (30000, 1001), (640, 360), 180).join(" "),
            "-hide_banner -nostdin -loglevel error -ss 1.000 -t 3.000 -i file:/v/a.mp4 -an -vf hflip,vflip,fps=30000/1001,scale=640:360 -f rawvideo -pix_fmt bgra pipe:1"
        );
        assert_eq!(sound_argv(p, 1.0, 2.0, 1.5).join(" "), "-hide_banner -nostdin -loglevel error -ss 1.000 -t 2.000 -i file:/v/a.mp4 -vn -af atempo=1.500 -f pulse -name os-cut os-cut");
        assert_eq!(wave_argv(p).join(" "), "-hide_banner -nostdin -loglevel error -i file:/v/a.mp4 -vn -ac 1 -ar 2000 -f s16le pipe:1");
    }

    #[test]
    fn peaks_are_shaped_maxima() {
        let s = [0i16, 100, -32768, 5, 0, 0, 8192, -8192];
        assert_eq!(peaks(&s, 4), vec![255, 128]);
        assert_eq!(peaks(&[], 4), Vec::<u8>::new());
    }

    #[test]
    fn thumbnails_spread_over_the_source() {
        let (t, every) = thumb_times(6.0);
        assert_eq!(every, 0.5);
        assert_eq!(t.len(), 12);
        assert_eq!(t[0], 0.25);
        let (t, every) = thumb_times(600.0);
        assert_eq!(t.len(), 48);
        assert_eq!(every, 12.5);
        assert!(t.iter().all(|x| *x < 600.0));
    }
}
