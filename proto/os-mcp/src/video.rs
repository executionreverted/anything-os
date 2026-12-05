//! video_edit: the agent proposes a cut of a video as an os-cut edit list (the format is os-cut's
//! editlist.rs, included by path so both read it the same way); this checks every path and range,
//! writes the list to ~/.cache/os-cut/edits and opens it in os-cut, where the user reviews, changes
//! and exports it. Nothing is rendered or overwritten here. The user is asked first (opencode.json
//! `os_video_edit`): it starts a program with files the agent chose.
/// os-cut's probe: the video kinds it opens, the path check and ffprobe's durations.
#[path = "../../os-cut/src/probe.rs"]
#[allow(dead_code)]
mod cutprobe;
#[path = "../../os-cut/src/editlist.rs"]
#[allow(dead_code)]
mod editlist;

use crate::fsops::write_atomic;
use crate::paths::{expand_home, home_dir, now_secs};
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const TOOLS: &[Tool] = &[Tool {
    name: "video_edit",
    describe: || {
        "Opens a proposed cut of a video in the video editor (os-cut) for the user to review and export; renders \
         nothing itself. The user is asked first. `edits` is an os-cut edit list: {\"version\": 1, \"sources\": \
         [absolute paths; default [path]], \"clips\": [{\"source\": index, \"in\": s, \"out\": s, \"speed\": 0.5-2}] \
         (source seconds, in timeline order; default every source whole), \"aspect\": \"source\"|\"16:9\"|\"9:16\"|\"1:1\", \
         \"rotate\": 0|90|180|270, \"fade\": {\"in\": s, \"out\": s} (0-10), \"texts\": [up to 32 of {\"text\", \"start\", \
         \"duration\" (0.2-600), \"x\", \"y\" (0-1 of the frame), \"size\" (0.03-0.25 of the short side), \"color\": \
         \"white\"|\"black\"|\"yellow\"|\"red\"|\"blue\", \"weight\": \"regular\"|\"medium\"|\"bold\", \"align\": \
         \"left\"|\"center\"|\"right\", \"plate\": bool, \"fade\": {\"in\": s, \"out\": s} (0-3)}], \"audio\": \"keep\"|\"mute\"|{\"replace\": path}, \"note\": \
         one line for the user}. Unknown keys are refused; ranges are checked against each source's length."
            .into()
    },
    schema: || {
        object(
            json!({
                "path": { "type": "string", "description": "the video to edit (absolute or ~/...)" },
                "edits": { "type": "object", "description": "the os-cut edit list" }
            }),
            &["path", "edits"],
        )
    },
    run,
}];

/// A source path the agent named: home expanded, real, a video file (or, for the sound, any file).
fn real(p: &str, video: bool) -> Result<PathBuf, String> {
    let path = expand_home(p.trim());
    if !path.is_absolute() {
        return Err(format!("{p}: give an absolute path (or ~/...)"));
    }
    let real = cutprobe::checked(&path)?;
    if video && !cutprobe::has_ext(&real, cutprobe::VIDEO_EXTS) {
        return Err(format!("{}: not a video os-cut opens ({})", real.display(), cutprobe::VIDEO_EXTS.join(", ")));
    }
    Ok(real)
}

/// Checks the arguments and returns the edit list to open. `probe`: each source's length (none
/// when ffprobe is missing; then only the list's shape is checked).
fn prepare(args: &Value, probe: impl Fn(&Path) -> Option<f64>) -> Result<editlist::EditList, String> {
    let main = real(arg(args, "path"), true)?;
    let mut edits = match opt(args, "edits") {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).map_err(|e| format!("edits: not JSON ({e})"))?,
        Some(v) => v.clone(),
        None => return Err("edits: an os-cut edit list is required".into()),
    };
    let obj = edits.as_object_mut().ok_or("edits: must be an object")?;
    // Sources: home expanded and made real; the edited video must be among them.
    let given = match obj.get("sources") {
        None | Some(Value::Null) => vec![main.display().to_string()],
        Some(Value::Array(a)) => a.iter().map(|s| s.as_str().map(str::to_string).ok_or("sources: a list of paths")).collect::<Result<_, _>>()?,
        Some(_) => return Err("sources: a list of paths".into()),
    };
    let sources: Vec<PathBuf> = given.iter().map(|s| real(s, true)).collect::<Result<_, _>>()?;
    if !sources.contains(&main) {
        return Err(format!("sources: must include {}", main.display()));
    }
    obj.insert("sources".into(), json!(sources.iter().map(|p| p.display().to_string()).collect::<Vec<_>>()));
    if let Some(Value::Object(a)) = obj.get_mut("audio") {
        if let Some(Value::String(p)) = a.get("replace").cloned() {
            a.insert("replace".into(), json!(real(&p, false)?.display().to_string()));
        }
    }
    let durations: Option<Vec<f64>> = sources.iter().map(|p| probe(p)).collect();
    editlist::parse(&edits, durations.as_deref())
}

fn ffprobe_duration(p: &Path) -> Option<f64> {
    cutprobe::run(p).ok().map(|pr| pr.duration)
}

fn edits_dir() -> PathBuf {
    home_dir().join(".cache/os-cut/edits")
}

fn run(args: &Value) -> Outcome {
    let list = prepare(args, ffprobe_duration)?;
    let dir = edits_dir();
    // Keep the last few: an edit list is only the hand-off to os-cut.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut old: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
        old.sort();
        for p in old.iter().rev().skip(20) {
            let _ = std::fs::remove_file(p);
        }
    }
    let file = dir.join(format!("{}-{}.json", now_secs(), std::process::id()));
    write_atomic(&file, serde_json::to_string_pretty(&list.to_json()).unwrap_or_default().as_bytes())?;
    crate::ostools::cmd::spawn("os-cut", &["--edits", &file.display().to_string()])?;
    let len: f64 = list.clips.iter().map(|c| (c.src_out.unwrap_or(f64::NAN) - c.src_in) / c.speed).filter(|x| x.is_finite()).sum();
    ok(format!(
        "Opened the cut in os-cut for the user: {} clip{} from {} source{}{}. They review it there and export it themselves (Share, High quality, GIF or Audio only).",
        list.clips.len(),
        if list.clips.len() == 1 { "" } else { "s" },
        list.sources.len(),
        if list.sources.len() == 1 { "" } else { "s" },
        if len > 0.0 { format!(", about {len:.1} s") } else { String::new() }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn videos() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("os-mcp-video-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        for f in ["a.mp4", "b.mov", "song.mp3", "notes.txt"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        std::fs::canonicalize(dir).unwrap()
    }

    fn len6(_: &Path) -> Option<f64> {
        Some(6.0)
    }

    #[test]
    fn a_cut_of_one_video() {
        let d = videos();
        let a = d.join("a.mp4");
        let list = prepare(&json!({ "path": a.display().to_string(), "edits": { "clips": [{ "in": 1, "out": 4 }], "aspect": "9:16", "note": "Vertical." } }), len6).unwrap();
        assert_eq!(list.sources, vec![a.display().to_string()]);
        assert_eq!(list.clips[0].src_out, Some(4.0));
        assert_eq!(list.aspect, "9:16");
        // Arguments sent as a JSON string read the same.
        let s = serde_json::to_string(&json!({ "clips": [{ "in": 1, "out": 4 }] })).unwrap();
        assert!(prepare(&json!({ "path": a.display().to_string(), "edits": s }), len6).is_ok());
    }

    #[test]
    fn sources_and_sound_are_checked() {
        let d = videos();
        let (a, b) = (d.join("a.mp4").display().to_string(), d.join("b.mov").display().to_string());
        let song = d.join("song.mp3").display().to_string();
        let ok = prepare(&json!({ "path": a, "edits": { "sources": [b, a], "clips": [{ "source": 1, "in": 0, "out": 2 }, { "source": 0 }], "audio": { "replace": song } } }), len6).unwrap();
        assert_eq!(ok.sources.len(), 2);
        let err = |args: Value| prepare(&args, len6).unwrap_err();
        assert!(err(json!({ "path": "a.mp4", "edits": {} })).contains("absolute"));
        assert!(err(json!({ "path": d.join("notes.txt").display().to_string(), "edits": {} })).contains("not a video"));
        assert!(err(json!({ "path": d.join("gone.mp4").display().to_string(), "edits": {} })).contains("gone.mp4"));
        assert!(err(json!({ "path": a, "edits": { "sources": [b] } })).starts_with("sources: must include"));
        assert!(err(json!({ "path": a })).starts_with("edits"));
        assert!(err(json!({ "path": a, "edits": { "clips": [{ "in": 1, "out": 9 }] } })).contains("past the source's end"));
        assert!(err(json!({ "path": a, "edits": { "audio": { "replace": d.join("none.mp3").display().to_string() } } })).contains("none.mp3"));
        assert!(err(json!({ "path": a, "edits": { "title": { "text": "a\nb" } } })).starts_with("title.text"));
        // Without ffprobe the ranges can't be checked, the shape still is.
        assert!(prepare(&json!({ "path": a, "edits": { "clips": [{ "in": 1, "out": 9 }] } }), |_| None).is_ok());
    }
}
