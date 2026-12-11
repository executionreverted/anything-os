//! Monitors through the compositor. `hyprctl monitors -j` lists them with their modes; a mode is applied
//! live with Lua (`hl.monitor` through `hyprctl eval`) and kept for the next start in
//! ~/.config/os/display.lua, one `hl.monitor` line per output, which hyprland.lua loads after its own
//! default ("preferred" for every output). Settings › Display and first-run setup apply modes here; the
//! shell's 60 Hz on battery (poweractions.rs) reads the same list and the same file.
//!
//! First-run setup also asks which mode to use (`recommend`, `choices`, `worth_asking`) and tries a
//! change for 15 seconds before it is kept (`Trial`): a mode the screen cannot show must never strand
//! the user, so without an answer the old one comes back.
use crate::cmd::{run, CmdErr};
use serde_json::Value;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A mode and a scale for one output.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pick {
    pub w: u32,
    pub h: u32,
    pub rate: f64,
    pub scale: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub description: String,
    pub width: u32,
    pub height: u32,
    pub refresh: f64,
    pub scale: f64,
    pub x: i64,
    pub y: i64,
    /// The panel's size in mm; 0 when the screen does not say (a virtual machine's display).
    pub mm: (u32, u32),
    pub focused: bool,
    /// (width, height, refresh) from availableModes, deduplicated, largest first.
    pub modes: Vec<(u32, u32, f64)>,
}

impl Monitor {
    /// The mode and scale in use.
    pub fn current(&self) -> Pick {
        Pick { w: self.width, h: self.height, rate: self.refresh, scale: self.scale }
    }
}

/// "1920x1080@60.00Hz" (a mode without a rate is 60 Hz).
pub fn parse_mode(s: &str) -> Option<(u32, u32, f64)> {
    let s = s.trim().trim_end_matches("Hz");
    let (res, rate) = s.split_once('@').unwrap_or((s, "60"));
    let (w, h) = res.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?, rate.parse().ok()?))
}

/// `hyprctl monitors -j`.
pub fn parse_monitors(json: &str) -> Result<Vec<Monitor>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("hyprctl: {e}"))?;
    let num = |m: &Value, k: &str| m[k].as_u64().unwrap_or(0) as u32;
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            let mut modes: Vec<(u32, u32, f64)> = m["availableModes"].as_array().into_iter().flatten().filter_map(|x| x.as_str().and_then(parse_mode)).collect();
            modes.sort_by(|a, b| (b.0 * b.1).cmp(&(a.0 * a.1)).then(b.0.cmp(&a.0)).then(b.2.total_cmp(&a.2)));
            modes.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1 && (a.2 - b.2).abs() < 0.05);
            Monitor {
                name: m["name"].as_str().unwrap_or("").to_string(),
                description: m["description"].as_str().unwrap_or("").to_string(),
                width: num(m, "width"),
                height: num(m, "height"),
                refresh: m["refreshRate"].as_f64().unwrap_or(0.0),
                scale: m["scale"].as_f64().unwrap_or(1.0),
                x: m["x"].as_i64().unwrap_or(0),
                y: m["y"].as_i64().unwrap_or(0),
                mm: (num(m, "physicalWidth"), num(m, "physicalHeight")),
                focused: m["focused"].as_bool().unwrap_or(false),
                modes,
            }
        })
        .collect())
}

/// The monitors the compositor drives now.
pub fn monitors() -> Result<Vec<Monitor>, CmdErr> {
    parse_monitors(&run("hyprctl", &["monitors", "-j"])?).map_err(CmdErr::Failed)
}

/// The monitor setup asks about: the focused one, else the first.
pub fn main_monitor(list: &[Monitor]) -> Option<&Monitor> {
    list.iter().find(|m| m.focused).or_else(|| list.first())
}

/// 1, 1.25, 1.5.
pub fn fmt_scale(s: f64) -> String {
    let t = format!("{s:.2}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn fmt_rate(r: f64) -> String {
    format!("{r:.2}")
}

/// The `hl.monitor` line for output `name` (`mode`: "WxH@R" or "preferred").
pub fn lua(name: &str, mode: &str, scale: f64) -> String {
    format!("hl.monitor({{ output = \"{name}\", mode = \"{mode}\", position = \"auto\", scale = {} }})", fmt_scale(scale))
}

pub fn pick_lua(name: &str, p: &Pick) -> String {
    lua(name, &format!("{}x{}@{}", p.w, p.h, fmt_rate(p.rate)), p.scale)
}

/// The user pinned a mode for output `name` (display.lua has its line).
pub fn pinned(display_lua: &str, name: &str) -> bool {
    let needle = format!("output = \"{name}\"");
    display_lua.lines().any(|l| l.contains("hl.monitor") && l.contains(&needle))
}

/// display.lua with output `name`'s line replaced by `line` (other outputs and lines kept).
pub fn with_line(display_lua: &str, name: &str, line: &str) -> String {
    let needle = format!("output = \"{name}\"");
    let mut lines: Vec<&str> = display_lua.lines().filter(|l| !(l.contains("hl.monitor") && l.contains(&needle))).collect();
    lines.push(line);
    lines.join("\n") + "\n"
}

pub fn display_lua_path() -> PathBuf {
    crate::home_dir().join(".config/os/display.lua")
}

/// An output name that can go into Lua as written (connector names: DP-1, eDP-1, Virtual-1, HDMI-A-1).
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// Runs Lua in the compositor (`hyprctl eval`); Hyprland answers "ok" or the error.
pub fn hypr_eval(lua: &str) -> Result<(), String> {
    match run("hyprctl", &["eval", lua]) {
        Ok(out) if out.trim() == "ok" || out.trim().is_empty() => Ok(()),
        Ok(out) => Err(out.trim().to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// Applies `p` to output `name` now; nothing is saved.
pub fn apply_live(name: &str, p: &Pick) -> Result<(), String> {
    if !plain_name(name) {
        return Err(format!("{name}: not an output name"));
    }
    hypr_eval(&pick_lua(name, p))
}

/// Keeps `p` for output `name` in display.lua (the next start uses it).
pub fn save(name: &str, p: &Pick) -> Result<(), String> {
    if !plain_name(name) {
        return Err(format!("{name}: not an output name"));
    }
    let path = display_lua_path();
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    write_atomic(&path, &with_line(&old, name, &pick_lua(name, p)))
}

/// Applies `p` now and saves it (Settings › Display: its revert applies and saves the old mode).
pub fn apply(name: &str, p: &Pick) -> Result<(), String> {
    apply_live(name, p)?;
    save(name, p)
}

fn write_atomic(path: &std::path::Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension("lua.tmp-os-hw");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

// ---- What setup offers

/// The scales setup offers on a HiDPI screen.
pub const SCALES: [f64; 4] = [1.0, 1.25, 1.5, 2.0];

/// Resolutions setup lists when the screen has them (besides the recommended and the current one).
pub const COMMON: [(u32, u32); 13] = [
    (3840, 2160),
    (2560, 1600),
    (2560, 1440),
    (1920, 1200),
    (1920, 1080),
    (1680, 1050),
    (1600, 900),
    (1440, 900),
    (1366, 768),
    (1280, 800),
    (1280, 720),
    (1024, 768),
    (800, 600),
];

/// The compositor takes a scale only when it divides the mode into whole logical pixels.
pub fn clean_scale(w: u32, h: u32, s: f64) -> bool {
    let whole = |v: u32| {
        let l = v as f64 / s;
        (l - l.round()).abs() < 1e-6
    };
    s > 0.0 && whole(w) && whole(h)
}

/// The offered scales `w`×`h` takes.
pub fn scales_for(w: u32, h: u32) -> Vec<f64> {
    SCALES.into_iter().filter(|s| clean_scale(w, h, *s)).collect()
}

/// The offered scale closest to `s` (at or below it first) that `w`×`h` takes; 1 always fits.
pub fn fit_scale(w: u32, h: u32, s: f64) -> f64 {
    let ok = scales_for(w, h);
    ok.iter().copied().filter(|v| *v <= s + 1e-9).last().or_else(|| ok.first().copied()).unwrap_or(1.0)
}

/// The distinct resolutions, largest first.
pub fn resolutions(m: &Monitor) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (w, h, _) in &m.modes {
        if !out.contains(&(*w, *h)) {
            out.push((*w, *h));
        }
    }
    if out.is_empty() && m.width > 0 {
        out.push((m.width, m.height));
    }
    out
}

/// The highest refresh at `w`×`h` (the current one when the list has none).
pub fn rate_for(m: &Monitor, w: u32, h: u32) -> f64 {
    let best = m.modes.iter().filter(|(a, b, _)| (*a, *b) == (w, h)).map(|(_, _, r)| *r).fold(0.0, f64::max);
    match best {
        r if r > 0.0 => r,
        _ if (w, h) == (m.width, m.height) && m.refresh > 0.0 => m.refresh,
        _ => 60.0,
    }
}

/// A virtual machine's display (no physical size): its modes are whatever the host allows, its
/// preferred one is often 1024×768.
pub fn is_virtual(m: &Monitor) -> bool {
    m.mm.0 == 0 || m.mm.1 == 0
}

/// The scale a `w`×`h` panel of `mm` wants: from its pixel density when known, else 1 (1.5 from 4K up).
pub fn scale_for(w: u32, h: u32, mm: (u32, u32)) -> f64 {
    let want = if mm.0 > 0 {
        let dpi = w as f64 / (mm.0 as f64 / 25.4);
        match dpi {
            d if d < 145.0 => 1.0,
            d if d < 170.0 => 1.25,
            d if d < 220.0 => 1.5,
            _ => 2.0,
        }
    } else if w >= 3200 {
        1.5
    } else {
        1.0
    };
    fit_scale(w, h, want)
}

/// The mode setup recommends: the largest one (a panel's native mode) at its highest refresh; in a
/// virtual machine 1920×1080 when offered, else the largest up to 1920×1200.
pub fn recommend(m: &Monitor) -> Pick {
    let res = resolutions(m);
    let (w, h) = if is_virtual(m) {
        res.iter().copied().find(|r| *r == (1920, 1080)).or_else(|| res.iter().copied().find(|(w, h)| *w <= 1920 && *h <= 1200)).or_else(|| res.first().copied())
    } else {
        res.first().copied()
    }
    .unwrap_or((m.width, m.height));
    Pick { w, h, rate: rate_for(m, w, h), scale: scale_for(w, h, m.mm) }
}

/// A screen where the scale is worth a choice: the recommended one is above 1, or one is set.
pub fn hidpi(m: &Monitor) -> bool {
    recommend(m).scale > 1.0 || (m.scale - 1.0).abs() > 0.01
}

/// Setup asks only when there is something to choose: more than one resolution, or a HiDPI screen.
pub fn worth_asking(m: Option<&Monitor>) -> bool {
    m.is_some_and(|m| resolutions(m).len() > 1 || hidpi(m))
}

/// One row of setup's list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choice {
    pub w: u32,
    pub h: u32,
    pub rate: f64,
    pub current: bool,
    pub recommended: bool,
}

/// At most `max` rows, largest first: the recommended and the current resolution always, then the
/// common ones the screen has. Too many: the largest above the recommended go first, then the smallest.
pub fn choices(m: &Monitor, max: usize) -> Vec<Choice> {
    let rec = recommend(m);
    let res = resolutions(m);
    let mut out: Vec<Choice> = res
        .iter()
        .copied()
        .filter(|r| *r == (rec.w, rec.h) || *r == (m.width, m.height) || COMMON.contains(r))
        .map(|(w, h)| {
            let (current, recommended) = ((w, h) == (m.width, m.height), (w, h) == (rec.w, rec.h));
            // The recommended row offers the recommended rate; the current one keeps its own.
            let rate = if recommended { rec.rate } else if current { m.refresh } else { rate_for(m, w, h) };
            Choice { w, h, rate, current, recommended }
        })
        .collect();
    while out.len() > max.max(2) {
        let rec_at = out.iter().position(|c| c.recommended).unwrap_or(0);
        let drop = out[..rec_at].iter().position(|c| !c.current).or_else(|| out.iter().rposition(|c| !c.current && !c.recommended));
        match drop {
            Some(i) => {
                out.remove(i);
            }
            None => break,
        }
    }
    out
}

// ---- Trying a change

/// How long a change waits for KEEP before the old mode comes back.
pub const TRIAL: Duration = Duration::from_secs(15);

/// A change on screen that is not kept yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Trial {
    pub name: String,
    pub old: Pick,
    pub new: Pick,
    pub until: Instant,
}

/// What happened while a change is on trial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Keep,
    Revert,
    /// Time passed (a timer fired, a frame was drawn).
    Tick,
}

/// What to do about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    /// Nothing yet (or no trial).
    Wait,
    /// Kept: save this.
    Keep(Pick),
    /// Reverted, by the user or by the clock: apply this again.
    Restore(Pick),
}

impl Trial {
    pub fn start(name: &str, old: Pick, new: Pick, now: Instant) -> Self {
        Self { name: name.to_string(), old, new, until: now + TRIAL }
    }

    /// Whole seconds left, rounded up (15 at the start, 0 once over).
    pub fn left(&self, now: Instant) -> u32 {
        let rest = self.until.saturating_duration_since(now);
        (rest.as_millis().div_ceil(1000)) as u32
    }

    /// When the seconds shown change next (or the trial ends).
    pub fn next_tick(&self, now: Instant) -> Instant {
        match self.left(now) {
            0 => now,
            n => self.until - Duration::from_secs(u64::from(n) - 1),
        }
    }
}

/// The trial's state machine: Keep and Revert end it at once; a Tick ends it (reverted) when its time
/// is over. The slot is empty afterwards.
pub fn answer(slot: &mut Option<Trial>, a: Answer, now: Instant) -> Outcome {
    let Some(t) = slot.as_ref() else { return Outcome::Wait };
    let out = match a {
        Answer::Keep => Outcome::Keep(t.new),
        Answer::Revert => Outcome::Restore(t.old),
        Answer::Tick if now >= t.until => Outcome::Restore(t.old),
        Answer::Tick => return Outcome::Wait,
    };
    *slot = None;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A laptop panel (with its size), a 4K monitor, and a virtual machine's display.
    const MONITORS: &str = r#"[
      {"name":"eDP-1","description":"BOE 0x0BCA","width":1920,"height":1080,"refreshRate":60.0,"scale":1.0,"x":0,"y":0,
       "physicalWidth":294,"physicalHeight":165,"focused":false,
       "availableModes":["1920x1080@60.00Hz","1920x1080@144.00Hz","1680x1050@60.00Hz","1280x1024@60.00Hz","1280x720@60.00Hz","1920x1080@60.00Hz"]},
      {"name":"DP-2","width":3840,"height":2160,"refreshRate":60.0,"scale":1.5,"physicalWidth":344,"physicalHeight":194,
       "availableModes":["3840x2160@60.00Hz"]},
      {"name":"Virtual-1","width":1024,"height":768,"refreshRate":60.0,"scale":1.0,"physicalWidth":0,"physicalHeight":0,"focused":true,
       "availableModes":["1024x768@60.00Hz","2560x1600@60.00Hz","1920x1080@60.00Hz","1280x800@60.00Hz","1152x864@60.00Hz","800x600@60.00Hz","1920x1200@60.00Hz","1600x900@60.00Hz","1440x900@60.00Hz","1366x768@60.00Hz"]}
    ]"#;

    fn mons() -> Vec<Monitor> {
        parse_monitors(MONITORS).unwrap()
    }

    #[test]
    fn modes_parse_sorted_and_unique() {
        assert_eq!(parse_mode("1920x1080@60.00Hz"), Some((1920, 1080, 60.0)));
        assert_eq!(parse_mode("1280x720"), Some((1280, 720, 60.0)));
        assert_eq!(parse_mode("bogus"), None);
        let m = mons();
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].modes, vec![(1920, 1080, 144.0), (1920, 1080, 60.0), (1680, 1050, 60.0), (1280, 1024, 60.0), (1280, 720, 60.0)], "largest first, duplicates gone");
        assert_eq!(m[0].mm, (294, 165));
        assert_eq!(main_monitor(&m).map(|m| m.name.as_str()), Some("Virtual-1"), "the focused one");
        assert_eq!(main_monitor(&m[..2]).map(|m| m.name.as_str()), Some("eDP-1"), "else the first");
        assert!(parse_monitors("not json").is_err());
        assert_eq!(fmt_scale(1.0), "1");
        assert_eq!(fmt_scale(1.25), "1.25");
        assert_eq!(fmt_scale(1.5), "1.5");
    }

    #[test]
    fn scales_divide_into_whole_pixels() {
        assert_eq!(scales_for(1920, 1080), vec![1.0, 1.25, 1.5, 2.0]);
        assert_eq!(scales_for(1366, 768), vec![1.0, 2.0], "1366 / 1.25 is not whole");
        assert_eq!(scales_for(2560, 1600), vec![1.0, 1.25, 2.0]);
        assert_eq!(fit_scale(2560, 1600, 1.5), 1.25);
        assert_eq!(fit_scale(1366, 768, 1.5), 1.0);
    }

    #[test]
    fn the_recommendation() {
        let m = mons();
        // A 13" 1080p laptop: its native mode at 144 Hz, a little larger.
        assert_eq!(recommend(&m[0]), Pick { w: 1920, h: 1080, rate: 144.0, scale: 1.25 });
        assert!(hidpi(&m[0]));
        // A 15" 4K panel: twice the size.
        assert_eq!(recommend(&m[1]), Pick { w: 3840, h: 2160, rate: 60.0, scale: 2.0 });
        // A virtual machine stuck at 1024x768: 1920x1080, not the largest it allows.
        let v = &m[2];
        assert!(is_virtual(v));
        assert_eq!(recommend(v), Pick { w: 1920, h: 1080, rate: 60.0, scale: 1.0 });
        assert!(!hidpi(v));
        // Without 1920x1080: the largest up to 1920x1200.
        let no_fhd = Monitor { modes: v.modes.iter().copied().filter(|m| (m.0, m.1) != (1920, 1080)).collect(), ..v.clone() };
        assert_eq!((recommend(&no_fhd).w, recommend(&no_fhd).h), (1920, 1200));
    }

    #[test]
    fn the_list_keeps_the_ones_that_matter() {
        let m = mons();
        let v = choices(&m[2], 5);
        let res: Vec<(u32, u32)> = v.iter().map(|c| (c.w, c.h)).collect();
        assert_eq!(res, vec![(1920, 1080), (1600, 900), (1440, 900), (1366, 768), (1024, 768)], "1152x864 is not common; the larger ones go first");
        assert!(v[0].recommended && !v[0].current);
        assert!(v[4].current && !v[4].recommended);
        let all = choices(&m[2], 20);
        assert_eq!(all.len(), 9, "every common mode plus the current one, never 1152x864");
        assert_eq!(all[0].w, 2560);
        let laptop = choices(&m[0], 5);
        assert_eq!(laptop.iter().map(|c| (c.w, c.h)).collect::<Vec<_>>(), vec![(1920, 1080), (1680, 1050), (1280, 720)]);
        assert!(laptop[0].current && laptop[0].recommended);
        assert_eq!(laptop[0].rate, 144.0, "the recommended row offers the recommended rate");
        assert_eq!((v[4].rate, v[0].rate), (60.0, 60.0));
    }

    #[test]
    fn when_setup_asks() {
        let m = mons();
        assert!(worth_asking(Some(&m[0])));
        assert!(worth_asking(Some(&m[1])), "one mode, but a HiDPI screen: the scale");
        assert!(worth_asking(Some(&m[2])));
        let single = Monitor { name: "Virtual-1".into(), description: String::new(), width: 1280, height: 800, refresh: 60.0, scale: 1.0, x: 0, y: 0, mm: (0, 0), focused: true, modes: vec![(1280, 800, 60.0)] };
        assert!(!worth_asking(Some(&single)), "one mode, no HiDPI: nothing to ask");
        assert!(!worth_asking(Some(&Monitor { modes: Vec::new(), ..single.clone() })));
        assert!(worth_asking(Some(&Monitor { scale: 1.25, ..single })), "a scale is set: it can go back");
        assert!(!worth_asking(None), "no compositor answer: skip");
    }

    #[test]
    fn display_lua_keeps_other_outputs() {
        let p = Pick { w: 1920, h: 1080, rate: 60.0, scale: 1.25 };
        assert_eq!(pick_lua("Virtual-1", &p), r#"hl.monitor({ output = "Virtual-1", mode = "1920x1080@60.00", position = "auto", scale = 1.25 })"#);
        let old = "-- mine\nhl.monitor({ output = \"Virtual-1\", mode = \"1024x768@60.00\", position = \"auto\", scale = 1 })\nhl.monitor({ output = \"DP-2\", mode = \"preferred\", position = \"auto\", scale = 1 })\n";
        let new = with_line(old, "Virtual-1", &pick_lua("Virtual-1", &p));
        assert_eq!(new.lines().count(), 3);
        assert!(new.contains("DP-2") && new.contains("-- mine") && new.contains("1920x1080@60.00") && !new.contains("1024x768"));
        assert!(pinned(&new, "Virtual-1") && !pinned(&new, "HDMI-A-1"));
        assert!(plain_name("HDMI-A-1") && !plain_name("x\", mode = \"y") && !plain_name(""));
    }

    #[test]
    fn a_trial_keeps_reverts_or_runs_out() {
        let t0 = Instant::now();
        let old = Pick { w: 1024, h: 768, rate: 60.0, scale: 1.0 };
        let new = Pick { w: 1920, h: 1080, rate: 60.0, scale: 1.0 };
        let mut slot = Some(Trial::start("Virtual-1", old, new, t0));
        let t = slot.clone().unwrap();
        assert_eq!(t.left(t0), 15);
        assert_eq!(t.left(t0 + Duration::from_millis(400)), 15);
        assert_eq!(t.left(t0 + Duration::from_millis(1000)), 14);
        assert_eq!(t.left(t0 + Duration::from_millis(14_500)), 1);
        assert_eq!(t.left(t0 + TRIAL), 0);
        assert_eq!(t.next_tick(t0), t0 + Duration::from_secs(1));
        assert_eq!(t.next_tick(t0 + Duration::from_millis(1500)), t0 + Duration::from_secs(2));
        // Time passes: nothing until the end, then the old mode comes back by itself.
        assert_eq!(answer(&mut slot, Answer::Tick, t0 + Duration::from_secs(14)), Outcome::Wait);
        assert!(slot.is_some());
        assert_eq!(answer(&mut slot, Answer::Tick, t0 + TRIAL), Outcome::Restore(old));
        assert!(slot.is_none());
        assert_eq!(answer(&mut slot, Answer::Keep, t0 + TRIAL), Outcome::Wait, "no trial: nothing to keep");
        // Enter keeps; Esc reverts.
        let mut slot = Some(Trial::start("Virtual-1", old, new, t0));
        assert_eq!(answer(&mut slot, Answer::Keep, t0 + Duration::from_secs(3)), Outcome::Keep(new));
        assert!(slot.is_none());
        let mut slot = Some(Trial::start("Virtual-1", old, new, t0));
        assert_eq!(answer(&mut slot, Answer::Revert, t0), Outcome::Restore(old));
        assert_eq!(answer(&mut slot, Answer::Tick, t0 + TRIAL), Outcome::Wait);
    }
}
