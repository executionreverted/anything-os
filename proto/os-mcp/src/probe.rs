//! A live source's data right now, so render_ui can tell the agent whether the tile's {{bindings}}
//! resolve: the agent does not have to curl the URL or run the command itself first.
use serde_json::Value;
use std::process::{Command, Stdio};

/// Seconds one probe may take (curl --max-time, timeout for commands).
const LIMIT: &str = "4";
/// Words that name OS values, not source data.
const OS_ROOTS: &[&str] = &["clock", "state"];

/// Whether an MPRIS player is running now (`playerctl -l` names one). Unknown counts as running.
pub fn player_running() -> bool {
    match Command::new("playerctl").arg("-l").stdin(Stdio::null()).stderr(Stdio::null()).output() {
        Ok(o) => !String::from_utf8_lossy(&o.stdout).trim().is_empty(),
        Err(_) => true,
    }
}

/// The source's current data, as the shell will see it (non-JSON output becomes {"text": ..}).
/// None when the source is not probed: media, the window list, ${SECRET} values
/// only the shell fills in, or a command the user has not allowed (only a plain read-only argv runs
/// here; the shell runs any other command only after the user presses ALLOW on its tile).
pub fn fetch(src: &Value) -> Option<Result<Value, String>> {
    if src.to_string().contains("${") {
        return None;
    }
    if let Some(f) = src["file"].as_str() {
        return Some(read_file(f));
    }
    if let Some(w) = src.get("watch").filter(|w| !w.is_null()) {
        return Some(watch(w));
    }
    if src.get("collection").is_some_and(|c| !c.is_null()) {
        return Some(crate::collections::fetch(src));
    }
    if src.get("calendar").is_some_and(|c| !c.is_null()) {
        return Some(Ok(calendar(src, &crate::paths::home_dir(), chrono::Local::now().naive_local())));
    }
    let out = if let Some(url) = src["url"].as_str() {
        let mut c = Command::new("curl");
        c.args(["-sSLf", "--max-time", LIMIT, "-A", "llm-first-os"]);
        for (k, v) in src["headers"].as_object().into_iter().flatten() {
            c.arg("-H").arg(format!("{k}: {}", v.as_str().unwrap_or_default()));
        }
        c.arg(url).stdin(Stdio::null()).stderr(Stdio::null()).output()
    } else {
        let cmd = src["command"].as_str()?;
        match crate::spec::action::read_command(cmd) {
            Some(argv) => Command::new("timeout").arg(LIMIT).args(&argv).stdin(Stdio::null()).stderr(Stdio::null()).output(),
            None if crate::paths::approved_commands().iter().any(|a| a == cmd) => shell(cmd),
            None => return None,
        }
    };
    Some(answer(out))
}

/// Days a calendar source looks ahead by default, and the items it lists at most (the shell's
/// datasrc.rs reads the same).
pub const CALENDAR_DAYS: u64 = 14;
pub const CALENDAR_ITEMS: usize = 20;

/// A `{calendar: "upcoming", days}` source: the events and reminders ahead, as the shell reads them.
pub fn calendar(src: &Value, home: &std::path::Path, now: chrono::NaiveDateTime) -> Value {
    let days = src["days"].as_u64().unwrap_or(CALENDAR_DAYS).clamp(1, 60);
    os_calendar::sources::upcoming(home, now, days, CALENDAR_ITEMS)
}

/// Runs an allowed command string in sh, as the shell will.
fn shell(cmd: &str) -> std::io::Result<std::process::Output> {
    Command::new("timeout").args([LIMIT, "sh", "-c", cmd]).stdin(Stdio::null()).stderr(Stdio::null()).output()
}

/// A kit's own command as the shell will run it (tests check its output against the preview).
#[cfg(test)]
pub fn run_kit_command(cmd: &str) -> Result<Value, String> {
    answer(shell(cmd))
}

fn answer(out: std::io::Result<std::process::Output>) -> Result<Value, String> {
    match out {
        Err(e) => Err(format!("could not run: {e}")),
        Ok(o) if !o.status.success() => Err(match o.status.code() {
            Some(124) => format!("no answer within {LIMIT} s"),
            Some(22) => "the server answered with an HTTP error".into(),
            Some(c) => format!("exit code {c}"),
            None => "killed".into(),
        }),
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout).trim().to_string();
            Ok(serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({ "text": text })))
        }
    }
}

/// A `file` source as the shell reads it (os-genui ops::file_data).
fn read_file(f: &str) -> Result<Value, String> {
    let rel = crate::spec::ops::home_file(f)?;
    let path = crate::paths::home_dir().join(&rel);
    // A file not made yet reads as empty (the shell's rule: a notes tile works before its first line).
    let text = match std::fs::metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{f}: {e}")),
        Ok(meta) if !meta.is_file() || meta.len() > crate::spec::ops::FILE_MAX => {
            return Err(format!("{f} is not a text file under {} KB", crate::spec::ops::FILE_MAX / 1024))
        }
        Ok(_) => std::fs::read_to_string(&path).map_err(|e| format!("{f}: {e}"))?,
    };
    Ok(crate::spec::ops::file_data(&rel, &text))
}

/// A `watch` source as the shell reads it: a file (as `file`), a folder listing (ops::dir_data) or a
/// read-only command's output (action::check_read).
fn watch(w: &Value) -> Result<Value, String> {
    let home = crate::paths::home_dir();
    let at = |p: &str| match p.strip_prefix("~/") {
        Some(rest) => home.join(rest).to_string_lossy().into_owned(),
        None if p == "~" => home.to_string_lossy().into_owned(),
        None => p.to_string(),
    };
    if let Some(p) = w.as_str() {
        let rest = crate::spec::ops::home_file(p.trim_end_matches('/'))?;
        let full = home.join(&rest);
        if !full.is_dir() {
            return read_file(p);
        }
        let list = std::fs::read_dir(&full)
            .map_err(|e| format!("{p}: {e}"))?
            .flatten()
            .take(5000)
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                Some((e.file_name().to_string_lossy().into_owned(), meta.is_dir(), meta.len(), modified))
            })
            .collect();
        return Ok(crate::spec::ops::dir_data(list));
    }
    let argv: Vec<String> = w.as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_string)).collect();
    let run = crate::spec::action::check_read(&argv)?;
    let gh = crate::spec::action::is_gh(&run.argv);
    let limit = if gh { crate::spec::action::GH_TIMEOUT_S.to_string() } else { LIMIT.to_string() };
    let out = Command::new("timeout").arg(&limit).args(run.argv.iter().map(|a| at(a))).stdin(Stdio::null()).stderr(if gh { Stdio::piped() } else { Stdio::null() }).output();
    let out = match out {
        Ok(o) => o,
        Err(e) if gh => return Ok(crate::spec::action::gh_error_data(&e.to_string())),
        Err(e) => return Err(format!("could not run: {e}")),
    };
    if !out.status.success() {
        // timeout(1) exits 127 when gh itself is not installed.
        let why = if out.status.code() == Some(127) { "no such file".to_string() } else { String::from_utf8_lossy(&out.stderr).into_owned() };
        return if gh { Ok(crate::spec::action::gh_error_data(&why)) } else { Err(format!("{} failed", run.argv[0])) };
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({ "text": text })))
}

/// Looks up "a.b[0].c" in a JSON value (the renderer's rule, os-genui bind.rs).
pub fn get_path<'a>(data: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = data;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        let (name, indexes) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if !name.is_empty() {
            cur = cur.get(name)?;
        }
        for idx in indexes.split('[').filter(|s| !s.is_empty()) {
            cur = cur.get(idx.trim_end_matches(']').parse::<usize>().ok()?)?;
        }
    }
    Some(cur)
}

/// Every binding path in an element tree ("{{a.b|round}}" gives "a.b"), in order, once each.
fn paths(el: &Value, out: &mut Vec<String>) {
    match el {
        Value::String(s) => {
            let mut rest = s.as_str();
            while let Some(start) = rest.find("{{") {
                let Some(len) = rest[start + 2..].find("}}") else { break };
                let path = rest[start + 2..start + 2 + len].split('|').next().unwrap_or("").trim().to_string();
                // `{{= expr}}` computes; it is checked as an expression, not looked up.
                if !path.is_empty() && !path.starts_with('=') && !out.contains(&path) {
                    out.push(path);
                }
                rest = &rest[start + 2 + len + 2..];
            }
        }
        Value::Array(a) => a.iter().for_each(|x| paths(x, out)),
        Value::Object(m) => m.values().for_each(|x| paths(x, out)),
        _ => {}
    }
}

/// A short picture of the data: its top-level keys, or the type of what came back.
pub fn shape(data: &Value) -> String {
    match data {
        Value::Object(m) => {
            let keys: Vec<&str> = m.keys().map(String::as_str).take(12).collect();
            format!("keys {}{}", keys.join(", "), if m.len() > 12 { ", …" } else { "" })
        }
        Value::Array(a) => format!("an array of {}", a.len()),
        other => format!("a single value {}", other.to_string().chars().take(40).collect::<String>()),
    }
}

/// The lines render_ui adds for a source it probed (see [`fetch`]): SOURCE (what it returned) and
/// UNBOUND (paths it lacks).
pub fn lint(fetched: &Option<Result<Value, String>>, trees: &[&Value]) -> Vec<String> {
    let data = match fetched {
        None => return Vec::new(),
        Some(Ok(d)) => d,
        Some(Err(why)) => return vec![format!("SOURCE FAILED {why}; the tile shows no data until it answers")],
    };
    let mut wanted = Vec::new();
    trees.iter().for_each(|t| paths(t, &mut wanted));
    let missing: Vec<String> = wanted
        .into_iter()
        .filter(|p| !OS_ROOTS.iter().any(|r| p == r || p.starts_with(&format!("{r}."))))
        .filter(|p| get_path(data, p).is_none())
        .collect();
    let mut out = vec![format!("SOURCE OK: {}", shape(data))];
    out.extend(missing.iter().map(|p| format!("UNBOUND {{{{{p}}}}}: {}", nearest(data, p))));
    out
}

/// Where a missing path breaks off, and what is there instead.
fn nearest(data: &Value, path: &str) -> String {
    let mut parts: Vec<&str> = path.split('.').collect();
    while parts.pop().is_some() {
        let parent = parts.join(".");
        if let Some(v) = get_path(data, &parent) {
            let at = if parent.is_empty() { "the data".to_string() } else { parent };
            return format!("{at} has {}", shape(v));
        }
    }
    format!("the data has {}", shape(data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn command_source_bindings_are_checked() {
        let data = Some(Ok(json!({ "current": { "temp": 7 }, "list": [1, 2] })));
        let spec = json!({ "type": "Stack", "children": [
            { "type": "Metric", "props": { "value": "{{current.temp|round}}" } },
            { "type": "Text", "props": { "text": "{{current.wind}} at {{clock|time}} {{list[1]}}" } }
        ]});
        assert_eq!(lint(&data, &[&spec]), ["SOURCE OK: keys current, list", "UNBOUND {{current.wind}}: current has keys temp"]);
    }

    #[test]
    fn failing_and_secret_sources() {
        assert_eq!(lint(&Some(Err("exit code 3".into())), &[]), ["SOURCE FAILED exit code 3; the tile shows no data until it answers"]);
        // A command the user has not allowed never runs here.
        assert!(fetch(&json!({ "command": "exit 3" })).is_none());
        assert!(fetch(&json!({ "command": "echo '{}' > /tmp/os-probe-ran" })).is_none());
        assert!(fetch(&json!({ "url": "https://example.invalid", "headers": { "Authorization": "Bearer ${KEY}" } })).is_none());
        assert!(fetch(&json!({ "media": true })).is_none());
    }

    #[test]
    fn plain_text_output_is_text() {
        // A plain read-only argv runs (no shell).
        assert_eq!(lint(&fetch(&json!({ "command": "uname" })), &[&json!("{{text}}")]), ["SOURCE OK: keys text"]);
    }
}
