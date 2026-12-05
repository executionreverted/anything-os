//! The screen recorder's command line, for os-ctl rec (which keeps the recording's state, segments,
//! pause and the finished file): gpu-screen-recorder when it is installed, else wf-recorder. A
//! segment runs as `os-snap --rec-exec --engine E --geo "X,Y WxH" --audio off|mic|system --out F`,
//! which execs the recorder in its own place (its pid is the recorder's; no shell in between).
//!
//! The recording state os-ctl writes (`$XDG_RUNTIME_DIR/os/recording`, one line) is read here for the
//! recording control: "<pid> <unix start> <file>" while a segment records, "paused <seconds> <file>",
//! "stopping <seconds> <file>".
use std::ffi::OsString;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Engine {
    Gsr,
    Wf,
}

impl Engine {
    pub fn program(self) -> &'static str {
        match self {
            Engine::Gsr => "gpu-screen-recorder",
            Engine::Wf => "wf-recorder",
        }
    }

    pub fn parse(s: &str) -> Option<Engine> {
        match s {
            "gpu-screen-recorder" | "gsr" => Some(Engine::Gsr),
            "wf-recorder" | "wf" => Some(Engine::Wf),
            _ => None,
        }
    }
}

/// The engine: the one asked for (OS_SNAP_RECORDER) when it is installed, else gpu-screen-recorder,
/// else wf-recorder. None when neither is.
pub fn choose(asked: Option<&str>, installed: impl Fn(&str) -> bool) -> Option<Engine> {
    if let Some(e) = asked.and_then(Engine::parse).filter(|e| installed(e.program())) {
        return Some(e);
    }
    [Engine::Gsr, Engine::Wf].into_iter().find(|e| installed(e.program()))
}

/// A program on $PATH.
pub fn on_path(prog: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|d| {
            let p = d.join(prog);
            std::fs::metadata(&p).is_ok_and(|m| m.is_file() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0)
        })
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Audio {
    Off,
    Mic,
    System,
}

impl Audio {
    pub fn parse(s: &str) -> Option<Audio> {
        match s {
            "off" => Some(Audio::Off),
            "mic" => Some(Audio::Mic),
            "system" => Some(Audio::System),
            _ => None,
        }
    }
}

/// A region in layout pixels (what slurp and the shell's picker give).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Geo {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Geo {
    /// "X,Y WxH".
    pub fn parse(s: &str) -> Option<Geo> {
        let (pos, size) = s.trim().split_once(' ')?;
        let (x, y) = pos.split_once(',')?;
        let (w, h) = size.split_once('x')?;
        let g = Geo { x: x.parse().ok()?, y: y.parse().ok()?, w: w.parse().ok()?, h: h.parse().ok()? };
        (g.w > 0 && g.h > 0).then_some(g)
    }

    pub fn slurp(&self) -> String {
        format!("{},{} {}x{}", self.x, self.y, self.w, self.h)
    }
}

/// A monitor in layout pixels (hyprctl monitors -j).
#[derive(Clone, PartialEq, Debug)]
pub struct Monitor {
    pub name: String,
    pub geo: Geo,
    pub focused: bool,
}

/// The monitors in `hyprctl monitors -j`, their size in layout pixels (scaled, turned).
pub fn parse_monitors(json: &str) -> Vec<Monitor> {
    let Ok(serde_json::Value::Array(list)) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    list.iter()
        .filter_map(|m| {
            let scale = m["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0);
            let (pw, ph) = (m["width"].as_f64()?, m["height"].as_f64()?);
            // Transforms 1, 3, 5, 7 turn the monitor a quarter.
            let turned = m["transform"].as_i64().unwrap_or(0) % 2 == 1;
            let (w, h) = if turned { (ph, pw) } else { (pw, ph) };
            Some(Monitor {
                name: m["name"].as_str()?.to_string(),
                geo: Geo { x: m["x"].as_i64()? as i32, y: m["y"].as_i64()? as i32, w: (w / scale).round() as u32, h: (h / scale).round() as u32 },
                focused: m["focused"].as_bool().unwrap_or(false),
            })
        })
        .collect()
}

/// The arguments for `engine` to record `geo` into `out`. A region that is a whole monitor records
/// that monitor. `sink`: the default output (wf-recorder records its `.monitor` for system sound).
pub fn argv(engine: Engine, geo: Geo, audio: Audio, out: &Path, monitors: &[Monitor], sink: Option<&str>) -> Vec<OsString> {
    let whole = monitors.iter().find(|m| m.geo == geo).map(|m| m.name.clone());
    let mut a: Vec<OsString> = Vec::new();
    match engine {
        Engine::Gsr => {
            match whole {
                Some(name) => a.extend(["-w".into(), name.into()]),
                None => a.extend(["-w".into(), "region".into(), "-region".into(), format!("{}x{}+{}+{}", geo.w, geo.h, geo.x, geo.y).into()]),
            }
            a.extend(["-f", "60", "-c", "mkv", "-q", "very_high", "-cursor", "yes"].map(OsString::from));
            match audio {
                Audio::Off => {}
                Audio::Mic => a.extend(["-a".into(), "default_input".into()]),
                Audio::System => a.extend(["-a".into(), "default_output".into()]),
            }
            a.extend(["-o".into(), out.into()]);
        }
        Engine::Wf => {
            match whole {
                Some(name) => a.extend(["-o".into(), name.into()]),
                None => a.extend(["-g".into(), geo.slurp().into()]),
            }
            match (audio, sink) {
                (Audio::Off, _) => {}
                (Audio::Mic, _) => a.push("--audio".into()),
                (Audio::System, Some(s)) if !s.is_empty() => a.push(format!("--audio={s}.monitor").into()),
                // No default sink known: no sound rather than the microphone.
                (Audio::System, _) => {}
            }
            a.extend(["-f".into(), out.into()]);
        }
    }
    a
}

/// What the state line says.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    /// Recording since this unix second (shifted by the paused time).
    Running { since: u64 },
    Paused { secs: u64 },
    Stopping,
    None,
}

impl State {
    pub fn seconds(&self, now: u64) -> u64 {
        match *self {
            State::Running { since } => now.saturating_sub(since),
            State::Paused { secs } => secs,
            _ => 0,
        }
    }
}

/// The state line, with `alive` telling whether a recorder pid still runs.
pub fn parse_state(line: &str, alive: impl Fn(u32) -> bool) -> State {
    let mut it = line.split_whitespace();
    let (Some(first), Some(second)) = (it.next(), it.next().and_then(|s| s.parse::<u64>().ok())) else { return State::None };
    match first {
        "paused" => State::Paused { secs: second },
        "stopping" => State::Stopping,
        pid => match pid.parse::<u32>() {
            Ok(pid) if alive(pid) => State::Running { since: second },
            _ => State::None,
        },
    }
}

pub fn read_state() -> State {
    let Ok(text) = std::fs::read_to_string(crate::paths::runtime().join("recording")) else { return State::None };
    parse_state(&text, |pid| Path::new(&format!("/proc/{pid}")).exists())
}

/// "MM:SS" (hours roll into minutes).
pub fn mmss(s: u64) -> String {
    format!("{:02}:{:02}", (s / 60).min(999), s % 60)
}

/// `--rec-exec`: becomes the recorder. Returns only when it could not start.
pub fn exec(args: &[String]) -> i32 {
    use std::os::unix::process::CommandExt;
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).map(String::as_str);
    let engine = get("--engine").and_then(Engine::parse).or_else(|| choose(std::env::var("OS_SNAP_RECORDER").ok().as_deref(), on_path));
    let (Some(engine), Some(geo), Some(audio), Some(out)) = (engine, get("--geo").and_then(Geo::parse), get("--audio").and_then(Audio::parse), get("--out")) else {
        eprintln!("usage: os-snap --rec-exec [--engine gpu-screen-recorder|wf-recorder] --geo 'X,Y WxH' --audio off|mic|system --out FILE");
        return 2;
    };
    let monitors = std::process::Command::new("hyprctl").args(["monitors", "-j"]).output().ok().map(|o| parse_monitors(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default();
    let sink = if audio == Audio::System && engine == Engine::Wf {
        std::process::Command::new("pactl").arg("get-default-sink").output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    } else {
        None
    };
    let err = std::process::Command::new(engine.program()).args(argv(engine, geo, audio, Path::new(out), &monitors, sink.as_deref())).exec();
    eprintln!("os-snap: {}: {err}", engine.program());
    127
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITORS: &str = r#"[{"id":0,"name":"DP-1","width":2560,"height":1440,"x":0,"y":0,"scale":1.25,"transform":0,"focused":true},
        {"id":1,"name":"HDMI-A-1","width":1920,"height":1080,"x":2048,"y":0,"scale":1.0,"transform":1,"focused":false}]"#;

    fn strs(a: &[OsString]) -> Vec<String> {
        a.iter().map(|s| s.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn engine_selection() {
        let both = |p: &str| p == "gpu-screen-recorder" || p == "wf-recorder";
        let wf = |p: &str| p == "wf-recorder";
        assert_eq!(choose(None, both), Some(Engine::Gsr));
        assert_eq!(choose(None, wf), Some(Engine::Wf));
        assert_eq!(choose(None, |_| false), None);
        assert_eq!(choose(Some("wf-recorder"), both), Some(Engine::Wf));
        // Asked for one that is not installed: the next best.
        assert_eq!(choose(Some("gpu-screen-recorder"), wf), Some(Engine::Wf));
        assert_eq!(choose(Some("nonsense"), both), Some(Engine::Gsr));
    }

    #[test]
    fn monitors_in_layout_pixels() {
        let m = parse_monitors(MONITORS);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0], Monitor { name: "DP-1".into(), geo: Geo { x: 0, y: 0, w: 2048, h: 1152 }, focused: true });
        // Turned a quarter.
        assert_eq!(m[1].geo, Geo { x: 2048, y: 0, w: 1080, h: 1920 });
        assert!(parse_monitors("not json").is_empty());
    }

    #[test]
    fn geometry() {
        assert_eq!(Geo::parse("10,-20 300x200"), Some(Geo { x: 10, y: -20, w: 300, h: 200 }));
        assert_eq!(Geo::parse("10,20 0x200"), None);
        assert_eq!(Geo::parse("10 20 300x200"), None);
        assert_eq!(Geo::parse("10,20 300x200").unwrap().slurp(), "10,20 300x200");
    }

    #[test]
    fn gsr_argv() {
        let mons = parse_monitors(MONITORS);
        let region = Geo { x: 100, y: 50, w: 640, h: 480 };
        assert_eq!(
            strs(&argv(Engine::Gsr, region, Audio::Off, Path::new("/v/part-001.mkv"), &mons, None)),
            ["-w", "region", "-region", "640x480+100+50", "-f", "60", "-c", "mkv", "-q", "very_high", "-cursor", "yes", "-o", "/v/part-001.mkv"]
        );
        // A whole monitor records the monitor; the microphone.
        let a = strs(&argv(Engine::Gsr, mons[0].geo, Audio::Mic, Path::new("/v/p.mkv"), &mons, None));
        assert_eq!(&a[..2], ["-w", "DP-1"]);
        assert!(a.windows(2).any(|w| w == ["-a", "default_input"]));
        let a = strs(&argv(Engine::Gsr, region, Audio::System, Path::new("/v/p.mkv"), &mons, None));
        assert!(a.windows(2).any(|w| w == ["-a", "default_output"]));
    }

    #[test]
    fn wf_argv() {
        let mons = parse_monitors(MONITORS);
        let region = Geo { x: 100, y: 50, w: 640, h: 480 };
        assert_eq!(strs(&argv(Engine::Wf, region, Audio::Off, Path::new("/v/a b.mkv"), &mons, None)), ["-g", "100,50 640x480", "-f", "/v/a b.mkv"]);
        assert_eq!(strs(&argv(Engine::Wf, mons[1].geo, Audio::Mic, Path::new("/v/p.mkv"), &mons, None)), ["-o", "HDMI-A-1", "--audio", "-f", "/v/p.mkv"]);
        assert_eq!(
            strs(&argv(Engine::Wf, region, Audio::System, Path::new("/v/p.mkv"), &mons, Some("alsa_output.pci-0000_00_1f.3.analog-stereo"))),
            ["-g", "100,50 640x480", "--audio=alsa_output.pci-0000_00_1f.3.analog-stereo.monitor", "-f", "/v/p.mkv"]
        );
        // System sound without a known sink: silent, never the microphone.
        assert_eq!(strs(&argv(Engine::Wf, region, Audio::System, Path::new("/v/p.mkv"), &mons, None)), ["-g", "100,50 640x480", "-f", "/v/p.mkv"]);
    }

    #[test]
    fn state_lines() {
        assert_eq!(parse_state("4242 1700000000 /v/r.mp4\n", |_| true), State::Running { since: 1_700_000_000 });
        assert_eq!(parse_state("4242 1700000000 /v/r.mp4", |_| false), State::None);
        assert_eq!(parse_state("paused 42 /v/r.mp4", |_| false), State::Paused { secs: 42 });
        assert_eq!(parse_state("stopping 42 /v/r.mp4", |_| false), State::Stopping);
        assert_eq!(parse_state("", |_| true), State::None);
        assert_eq!(State::Running { since: 100 }.seconds(165), 65);
        assert_eq!(mmss(65), "01:05");
        assert_eq!(mmss(3725), "62:05");
    }
}
