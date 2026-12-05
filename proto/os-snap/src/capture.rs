//! os-snap's own captures (`os-snap --capture region|window|screen [--delay N]`, the launcher's keys):
//! wait the delay, then grim. A region goes through the shell's picker when the shell runs (its own
//! overlay; the shell saves the shot and opens it here), else slurp picks it. A shot is saved to
//! ~/Pictures/Screenshots and copied, as the shell does, and then opens in the editor.
use crate::paths;
use crate::rec::{parse_monitors, Geo};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Region,
    Window,
    Screen,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "region" => Some(Mode::Region),
            "window" => Some(Mode::Window),
            "screen" | "output" | "full" => Some(Mode::Screen),
            _ => None,
        }
    }
}

/// What grim takes.
#[derive(Clone, PartialEq, Debug)]
pub enum Target {
    Output(String),
    Geo(Geo),
}

/// `grim [-o NAME | -g "X,Y WxH"] FILE`.
pub fn grim_argv(target: &Target, out: &Path) -> Vec<OsString> {
    let mut a: Vec<OsString> = match target {
        Target::Output(name) => vec!["-o".into(), name.into()],
        Target::Geo(g) => vec!["-g".into(), g.slurp().into()],
    };
    a.push(out.into());
    a
}

/// The active window's rect in `hyprctl activewindow -j` (None when no window is focused).
pub fn parse_active(json: &str) -> Option<Geo> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let at = v["at"].as_array()?;
    let size = v["size"].as_array()?;
    let g = Geo { x: at.first()?.as_i64()? as i32, y: at.get(1)?.as_i64()? as i32, w: size.first()?.as_u64()? as u32, h: size.get(1)?.as_u64()? as u32 };
    (g.w > 0 && g.h > 0).then_some(g)
}

/// The active window's class, for the file name (`hyprctl activewindow -j`).
pub fn parse_class(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    v["class"].as_str().filter(|c| !c.is_empty()).map(str::to_string)
}

fn hyprctl(what: &str) -> String {
    Command::new("hyprctl").args([what, "-j"]).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// slurp in the OS look (os-ctl's): the screen dimmed, a 1 px white edge. None when cancelled.
fn slurp() -> Option<Geo> {
    let out = Command::new("slurp").args(["-b", "#00000066", "-c", "#ffffffff", "-s", "#ffffff14", "-w", "1", "-d"]).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| Geo::parse(&String::from_utf8_lossy(&out.stdout))).flatten()
}

/// What happened.
pub enum Taken {
    /// A shot saved here; open it.
    Shot(PathBuf),
    /// The shell's picker took over (it opens the editor after the take).
    Handed,
    Cancelled,
}

/// Waits `delay`, then captures. Runs before any window of ours is up.
pub fn take(mode: Mode, delay: Duration) -> Result<Taken, String> {
    // The window that asked (the launcher) is gone before the screen is read.
    std::thread::sleep(delay.max(Duration::from_millis(250)));
    let target = match mode {
        Mode::Region if crate::ui::shell_up() => {
            let status = Command::new("os-ctl").args(["shot", "region"]).stdin(Stdio::null()).status().map_err(|e| e.to_string())?;
            return if status.success() { Ok(Taken::Handed) } else { Err("os-ctl shot failed".into()) };
        }
        Mode::Region => match slurp() {
            Some(g) => Target::Geo(g),
            None => return Ok(Taken::Cancelled),
        },
        Mode::Window => Target::Geo(parse_active(&hyprctl("activewindow")).ok_or("no window")?),
        Mode::Screen => {
            let mons = parse_monitors(&hyprctl("monitors"));
            let m = mons.iter().find(|m| m.focused).or(mons.first()).ok_or("no monitor")?;
            Target::Output(m.name.clone())
        }
    };
    let dir = paths::screenshots();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let now = chrono::Local::now().naive_local();
    let mut stem = paths::shot_stem(now);
    if mode == Mode::Window {
        if let Some(tag) = parse_class(&hyprctl("activewindow")).map(|c| tag_of(&c)).filter(|t| !t.is_empty()) {
            stem = format!("{stem}_{tag}");
        }
    }
    let out = paths::free_name(&dir, &stem, "png", |p| p.exists());
    let status = Command::new("grim").args(grim_argv(&target, &out)).stdin(Stdio::null()).stderr(Stdio::null()).status().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "grim is not installed".to_string(),
        _ => e.to_string(),
    })?;
    if !status.success() || !out.exists() {
        let _ = std::fs::remove_file(&out);
        return Err("grim failed".into());
    }
    if let Ok(bytes) = std::fs::read(&out) {
        let _ = crate::ui::copy(bytes, "image/png");
    }
    Ok(Taken::Shot(out))
}

/// A file-name tag for an app class (the shell's grab.rs): its last dotted part, lower case.
pub fn tag_of(class: &str) -> String {
    let last = class.rsplit('.').next().unwrap_or(class);
    let tag: String = last.chars().filter_map(|c| if c.is_ascii_alphanumeric() { Some(c.to_ascii_lowercase()) } else if c == '-' || c == '_' || c == ' ' { Some('-') } else { None }).take(24).collect();
    tag.trim_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grim_command_lines() {
        assert_eq!(grim_argv(&Target::Output("DP-1".into()), Path::new("/p/s.png")), vec![OsString::from("-o"), "DP-1".into(), "/p/s.png".into()]);
        let g = Geo { x: -10, y: 20, w: 300, h: 200 };
        assert_eq!(grim_argv(&Target::Geo(g), Path::new("/p/s.png")), vec![OsString::from("-g"), "-10,20 300x200".into(), "/p/s.png".into()]);
    }

    #[test]
    fn active_window_fixture() {
        let json = r#"{"address":"0x5","at":[12,64],"size":[1280,720],"class":"org.mozilla.firefox","title":"x"}"#;
        assert_eq!(parse_active(json), Some(Geo { x: 12, y: 64, w: 1280, h: 720 }));
        assert_eq!(parse_class(json).as_deref(), Some("org.mozilla.firefox"));
        assert_eq!(tag_of("org.mozilla.firefox"), "firefox");
        // No focused window: hyprctl prints an empty object.
        assert_eq!(parse_active("{}"), None);
        assert_eq!(parse_active("Invalid"), None);
    }

    #[test]
    fn modes() {
        assert_eq!(Mode::parse("output"), Some(Mode::Screen));
        assert_eq!(Mode::parse("full"), Some(Mode::Screen));
        assert_eq!(Mode::parse("x"), None);
    }
}
