//! What a clip holds, from ffprobe's JSON (duration, the streams, fps, size, rotation), and where
//! its keyframes are. Every path handed to ffmpeg or ffprobe passes `checked` first and goes in as
//! `file:<absolute path>` (`ff_path`): never read as an option, a protocol or a pattern.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Video files os-cut opens, by extension (lower case). The "Open with" list in os-cut.desktop names
/// the same kinds by mime type.
pub const VIDEO_EXTS: &[&str] = &["mp4", "m4v", "mov", "mkv", "webm", "avi", "mpg", "mpeg", "ogv", "ts", "mts", "m2ts", "3gp", "wmv", "flv"];

pub fn has_ext(path: &Path, exts: &[&str]) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.contains(&e.to_ascii_lowercase().as_str()))
}

/// The path made absolute and real, if it names a readable regular file with a UTF-8 name and no
/// control characters (a newline would break the concat list; ffmpeg gets it as `file:` + path).
pub fn checked(path: &Path) -> Result<PathBuf, String> {
    let real = std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = std::fs::metadata(&real).map_err(|e| format!("{}: {e}", real.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", real.display()));
    }
    let text = real.to_str().ok_or_else(|| format!("{} has a name that is not UTF-8", real.display()))?;
    if text.chars().any(char::is_control) {
        return Err("the file name has control characters".into());
    }
    Ok(real)
}

/// The argument ffmpeg and ffprobe get for a checked path.
pub fn ff_path(path: &Path) -> String {
    format!("file:{}", path.display())
}

/// One opened clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub path: PathBuf,
    /// Seconds.
    pub duration: f64,
    pub video: Option<VideoStream>,
    pub audio: Option<AudioStream>,
    /// The container's names (ffprobe format_name, e.g. "mov,mp4,m4a,3gp,3g2,mj2").
    pub container: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoStream {
    pub codec: String,
    /// Coded size (before the rotation is applied).
    pub width: u32,
    pub height: u32,
    /// Frames per second as ffprobe's rational (r_frame_rate, else avg_frame_rate).
    pub fps_num: u32,
    pub fps_den: u32,
    /// Display rotation in degrees, 0, 90, 180 or 270 (ffmpeg turns the picture when decoding).
    pub rotation: u32,
    pub pix_fmt: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioStream {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
}

impl VideoStream {
    pub fn fps(&self) -> f64 {
        if self.fps_den == 0 || self.fps_num == 0 {
            30.0
        } else {
            self.fps_num as f64 / self.fps_den as f64
        }
    }

    /// The size as shown (ffmpeg's decoder applies the rotation).
    pub fn display(&self) -> (u32, u32) {
        if self.rotation % 180 == 90 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

impl Probe {
    pub fn fps(&self) -> f64 {
        self.video.as_ref().map_or(30.0, VideoStream::fps)
    }

    pub fn display(&self) -> (u32, u32) {
        self.video.as_ref().map_or((0, 0), VideoStream::display)
    }

    /// One frame, in seconds.
    pub fn frame(&self) -> f64 {
        1.0 / self.fps().max(1.0)
    }

    pub fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// A one-line summary for the agent and the info line.
    pub fn summary(&self) -> String {
        let mut parts = vec![format!("{:.2}s", self.duration)];
        if let Some(v) = &self.video {
            let (w, h) = v.display();
            parts.push(format!("{w}x{h} {} {:.3} fps", v.codec, v.fps()));
            if v.rotation != 0 {
                parts.push(format!("rotated {}°", v.rotation));
            }
        }
        match &self.audio {
            Some(a) => parts.push(format!("{} {} Hz {} ch", a.codec, a.sample_rate, a.channels)),
            None => parts.push("no audio".into()),
        }
        parts.join(", ")
    }
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn rational(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s.split_once('/')?;
    let (a, b) = (a.trim().parse::<u32>().ok()?, b.trim().parse::<u32>().ok()?);
    (a > 0 && b > 0).then_some((a, b))
}

/// Degrees from the display matrix side data (newer ffprobe) or the old `rotate` tag, as a
/// quarter turn in 0..360.
fn rotation_of(stream: &Value) -> u32 {
    let side = stream["side_data_list"].as_array().into_iter().flatten().find_map(|d| num(&d["rotation"]));
    let tag = num(&stream["tags"]["rotate"]);
    let deg = side.or(tag).unwrap_or(0.0);
    let q = ((deg / 90.0).round() as i64).rem_euclid(4) as u32;
    q * 90
}

/// Reads ffprobe's `-print_format json -show_format -show_streams` output.
pub fn parse(json: &str, path: &Path) -> Result<Probe, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("ffprobe: {e}"))?;
    let streams = v["streams"].as_array().cloned().unwrap_or_default();
    // Cover art is a video stream too (attached_pic); it is not the picture of a clip.
    let video = streams.iter().find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"].as_i64() != Some(1)).map(|s| {
        let (fps_num, fps_den) = s["r_frame_rate"].as_str().and_then(rational).or_else(|| s["avg_frame_rate"].as_str().and_then(rational)).unwrap_or((30, 1));
        VideoStream {
            codec: s["codec_name"].as_str().unwrap_or("").to_string(),
            width: s["width"].as_u64().unwrap_or(0) as u32,
            height: s["height"].as_u64().unwrap_or(0) as u32,
            fps_num,
            fps_den,
            rotation: rotation_of(s),
            pix_fmt: s["pix_fmt"].as_str().unwrap_or("").to_string(),
        }
    });
    let audio = streams.iter().find(|s| s["codec_type"] == "audio").map(|s| AudioStream {
        codec: s["codec_name"].as_str().unwrap_or("").to_string(),
        sample_rate: num(&s["sample_rate"]).unwrap_or(48000.0) as u32,
        channels: s["channels"].as_u64().unwrap_or(2) as u32,
    });
    let stream_dur = streams.iter().filter_map(|s| num(&s["duration"])).fold(0.0f64, f64::max);
    let duration = num(&v["format"]["duration"]).filter(|d| *d > 0.0).unwrap_or(stream_dur);
    if video.is_none() && audio.is_none() {
        return Err("no video or audio in this file".into());
    }
    if !(duration > 0.0) {
        return Err("this file has no duration".into());
    }
    Ok(Probe { path: path.to_path_buf(), duration, video, audio, container: v["format"]["format_name"].as_str().unwrap_or("").to_string(), bytes: num(&v["format"]["size"]).unwrap_or(0.0) as u64 })
}

/// Probes a file (off the UI thread: it waits for ffprobe).
pub fn run(path: &Path) -> Result<Probe, String> {
    let path = checked(path)?;
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams", "-i"])
        .arg(ff_path(&path))
        .stdin(Stdio::null())
        .output()
        .map_err(|_| "ffprobe is not installed".to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("ffprobe failed").to_string();
        return Err(err);
    }
    parse(&String::from_utf8_lossy(&out.stdout), &path)
}

/// Keyframe times from `-show_entries packet=pts_time,flags -of csv=p=0` (packets come in decode
/// order; the result is sorted).
pub fn parse_keyframes(text: &str) -> Vec<f64> {
    let mut keys: Vec<f64> = text
        .lines()
        .filter_map(|l| {
            let (t, flags) = l.trim().split_once(',')?;
            flags.starts_with('K').then(|| t.parse::<f64>().ok()).flatten()
        })
        .filter(|t| t.is_finite())
        .collect();
    keys.sort_by(f64::total_cmp);
    keys.dedup();
    keys
}

/// The keyframes of the first video stream (reads packets, decodes nothing).
pub fn keyframes(path: &Path) -> Vec<f64> {
    let Ok(path) = checked(path) else {
        return Vec::new();
    };
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "packet=pts_time,flags", "-of", "csv=p=0", "-i"])
        .arg(ff_path(&path))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match out {
        Ok(o) if o.status.success() => parse_keyframes(&String::from_utf8_lossy(&o.stdout)),
        _ => Vec::new(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn fixture(name: &str) -> Probe {
        let text = match name {
            "a" => include_str!("../fixtures/probe-a.json"),
            "b" => include_str!("../fixtures/probe-b.json"),
            _ => include_str!("../fixtures/probe-r.json"),
        };
        parse(text, Path::new(&format!("/home/u/Videos/{name}.mp4"))).unwrap()
    }

    #[test]
    fn reads_streams_fps_and_duration() {
        let a = fixture("a");
        assert_eq!(a.duration, 6.0);
        let v = a.video.as_ref().unwrap();
        assert_eq!((v.codec.as_str(), v.width, v.height, v.rotation), ("h264", 1280, 720, 0));
        assert_eq!((v.fps_num, v.fps_den), (30, 1));
        let au = a.audio.as_ref().unwrap();
        assert_eq!((au.codec.as_str(), au.sample_rate, au.channels), ("aac", 48000, 1));
        assert!(a.container.contains("mp4"));
    }

    #[test]
    fn a_silent_clip_has_no_audio() {
        let b = fixture("b");
        assert!(b.audio.is_none());
        assert_eq!(b.display(), (720, 1280));
        assert_eq!(b.fps(), 25.0);
    }

    #[test]
    fn rotation_swaps_the_shown_size() {
        let r = fixture("r");
        assert_eq!(r.video.as_ref().unwrap().rotation, 90);
        assert_eq!(r.display(), (720, 1280));
    }

    #[test]
    fn rotation_tags_and_negative_matrices() {
        let s = serde_json::json!({ "side_data_list": [{ "rotation": -90 }] });
        assert_eq!(rotation_of(&s), 270);
        let s = serde_json::json!({ "tags": { "rotate": "180" } });
        assert_eq!(rotation_of(&s), 180);
        assert_eq!(rotation_of(&serde_json::json!({})), 0);
    }

    #[test]
    fn junk_is_an_error() {
        assert!(parse("{}", Path::new("/x.mp4")).is_err());
        assert!(parse("not json", Path::new("/x.mp4")).is_err());
    }

    #[test]
    fn keyframes_sorted_from_decode_order() {
        let k = parse_keyframes(include_str!("../fixtures/keys-a.csv"));
        assert_eq!(k, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        assert_eq!(parse_keyframes("0.5,K_\n0.2,__\nN/A,K_\n0.1,K_\n"), vec![0.1, 0.5]);
    }

    #[test]
    fn checked_paths_are_real_files() {
        let dir = std::env::temp_dir().join("os-cut-probe-test");
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join("clip.mp4");
        std::fs::write(&f, b"x").unwrap();
        let c = checked(&dir.join(".").join("clip.mp4")).unwrap();
        assert!(c.is_absolute());
        assert_eq!(ff_path(&c), format!("file:{}", c.display()));
        assert!(checked(&dir).is_err());
        assert!(checked(&dir.join("missing.mp4")).is_err());
        assert!(has_ext(Path::new("/a/B.MKV"), VIDEO_EXTS));
        assert!(!has_ext(Path::new("/a/b.txt"), VIDEO_EXTS));
    }
}
