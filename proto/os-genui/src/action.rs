//! Direct actions: a Button's `run` is an argv the shell executes on click, without the agent.
//!   {"type":"Button","props":{"label":"Next","run":["playerctl","-p","spotify","next"]}}
//!
//! Only a curated set of programs may run, each with its own argument rules, so a tile can control
//! media, volume, brightness, notifications and OS apps but can never run arbitrary code:
//!
//! | program       | allowed                                                                              |
//! |---------------|--------------------------------------------------------------------------------------|
//! | playerctl     | [-p NAME / --player=NAME / -i NAME / --ignore-player=NAME / -a / --all-players] then  |
//! |               | play, pause, play-pause, stop, next, previous; position|volume VALUE; shuffle On|Off|  |
//! |               | Toggle; loop None|Track|Playlist (never `open`)                                     |
//! | wpctl         | set-volume [-l LIMIT] ID VALUE, set-mute ID 0|1|toggle, set-default ID               |
//! | pactl         | set-sink-volume / set-source-volume NAME VALUE, set-sink-mute / set-source-mute NAME  |
//! |               | 0|1|toggle, set-default-sink / set-default-source NAME                               |
//! | brightnessctl | [-q] [-d NAME] set VALUE                                                             |
//! | notify-send   | [-u low|normal|critical] [-t MS] [-a NAME] SUMMARY [BODY]                             |
//! | xdg-open      | exactly one https:// URL, or a page of the OS's own offline guide ([`GUIDE`])        |
//! | os-ctl        | prompt, settings, new, heartbeat, connect                                            |
//! | hyprctl       | dispatch with exactly one of these Lua dispatches (Hyprland's Lua config):           |
//! |               | `hl.dsp.focus({ workspace = N })` (N 1..99) or                                     |
//! |               | `hl.dsp.focus({ window = "class:NAME" })` (NAME letters, digits, . _ -)            |
//! | os-term, os-settings, os-agents | no arguments (os-term also exactly `--class os-popup -e gh auth login`) |
//! | os-files      | no arguments, or one folder path (~/… or /…, no `..`)                               |
//!
//! Every argv: 1..=16 strings, each at most 256 characters, no control characters, no `{{` bindings
//! (a run is fixed when the tile is made). The program is a bare name looked up in PATH; nothing
//! goes through a shell. Apps (os-term, os-files, os-settings, os-agents, xdg-open) are started
//! detached; everything else is waited for, with [`TIMEOUT_MS`].
//!
//! This module has no GPUI dependency: os-mcp includes it (`#[path]`) to reject bad actions when
//! the agent renders a tile, and the shell checks again before running one.
use serde_json::Value;

/// How long the shell waits for a control command (playerctl, wpctl...) before killing it.
pub const TIMEOUT_MS: u64 = 5000;

const MAX_ARGS: usize = 16;
const MAX_ARG_LEN: usize = 256;

/// A checked action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub argv: Vec<String>,
    /// An app that keeps running (launch and forget) rather than a command to wait for.
    pub detach: bool,
}

/// The OS's offline guide (image/rootfs/usr/share/os/guide), the one local page xdg-open may open: the
/// system's own read-only files, never a path a tile chooses.
pub const GUIDE: &str = "file:///usr/share/os/guide/index.html";

/// A page of the guide: [`GUIDE`] itself or one of its other `.html` pages, with an optional `#anchor`.
fn guide_page(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("file:///usr/share/os/guide/") else { return false };
    let page = rest.split_once('#').map_or(rest, |(p, _)| p);
    page.ends_with(".html")
        && page.len() > ".html".len()
        && page.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        && !page.contains("..")
        && !url.chars().any(|c| c.is_whitespace() || c == '%')
}

/// The programs a `run` may name.
pub const PROGRAMS: [&str; 12] = [
    "playerctl", "wpctl", "pactl", "brightnessctl", "notify-send", "xdg-open", "os-ctl", "hyprctl", "os-term", "os-files",
    "os-settings", "os-agents",
];

/// Reads and checks a `run` prop: a JSON array of strings.
pub fn parse(v: &Value) -> Result<Run, String> {
    let Some(arr) = v.as_array() else {
        return Err("run must be an array of strings (argv), e.g. [\"playerctl\", \"next\"]; a shell string is not allowed".into());
    };
    let argv = arr
        .iter()
        .map(|x| x.as_str().map(str::to_string).ok_or_else(|| format!("run: every argv item must be a string, got {x}")))
        .collect::<Result<Vec<_>, _>>()?;
    check(&argv)
}

/// Checks an argv against the allowlist.
pub fn check(argv: &[String]) -> Result<Run, String> {
    let Some((program, args)) = argv.split_first() else { return Err("run is empty".into()) };
    if argv.len() > MAX_ARGS {
        return Err(format!("run: at most {MAX_ARGS} items"));
    }
    for a in argv {
        if a.contains("{{") {
            return Err("run: {{bindings}} are not allowed in run (the action is fixed when the tile is made)".into());
        }
        if a.chars().count() > MAX_ARG_LEN || a.chars().any(char::is_control) {
            return Err(format!("run: argument too long or with control characters: {a:?}"));
        }
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // The one os-term with arguments: GitHub's sign-in in a floating terminal (os-popup is floated and centred).
    let gh_sign_in = program == "os-term" && args == ["--class", "os-popup", "-e", "gh", "auth", "login"];
    let detach = matches!(program.as_str(), "os-term" | "os-files" | "os-settings" | "os-agents" | "xdg-open");
    let verdict = match program.as_str() {
        "playerctl" => playerctl(&args),
        "wpctl" => wpctl(&args),
        "pactl" => pactl(&args),
        "brightnessctl" => brightnessctl(&args),
        "notify-send" => notify_send(&args),
        "xdg-open" => match args.as_slice() {
            [url] if url.starts_with("https://") && !url.chars().any(char::is_whitespace) => Ok(()),
            [url] if guide_page(url) => Ok(()),
            _ => Err(format!("xdg-open takes exactly one https:// URL (or the OS guide, {GUIDE})")),
        },
        "os-ctl" => match args.as_slice() {
            [cmd] if ["prompt", "settings", "new", "heartbeat", "connect"].contains(cmd) => Ok(()),
            _ => Err("os-ctl takes one of: prompt, settings, new, heartbeat, connect".into()),
        },
        "hyprctl" => hyprctl(&args),
        "os-term" | "os-settings" | "os-agents" => {
            if args.is_empty() || gh_sign_in {
                Ok(())
            } else {
                Err(format!("{program} takes no arguments"))
            }
        }
        "os-files" => match args.as_slice() {
            [] => Ok(()),
            [p] if (p.starts_with("~/") || p.starts_with('/')) && !p.split('/').any(|c| c == "..") => Ok(()),
            _ => Err("os-files takes no arguments or one folder path (~/... or /..., no ..)".into()),
        },
        other => Err(format!(
            "run: \"{other}\" is not an allowed program. Allowed: {} (see the render_ui description for their arguments)",
            allowed_list()
        )),
    };
    verdict.map(|()| Run { argv: argv.to_vec(), detach })
}

/// The programs a `watch` source may read (their output is the tile's data).
pub const READERS: [&str; 10] = ["playerctl", "wpctl", "pactl", "brightnessctl", "date", "uptime", "df", "free", "uname", "gh"];

/// GitHub's API allows 5000 requests an hour; a gh source refreshes at most this often (seconds).
pub const GH_MIN_EVERY: u64 = 120;
/// How long a gh read may take (it talks to the network).
pub const GH_TIMEOUT_S: u64 = 15;
/// A gh --jq filter may be this long (other arguments: 256).
const GH_JQ_MAX: usize = 1200;

/// The argv runs the GitHub CLI.
pub fn is_gh(argv: &[String]) -> bool {
    argv.first().is_some_and(|p| p == "gh")
}

/// What a failed gh read means for the tile: "missing" (not installed), "auth" (not signed in), "rate"
/// (rate limited) or "net" (anything else). `msg` is gh's stderr or the spawn error.
pub fn gh_failure(msg: &str) -> &'static str {
    let m = msg.to_ascii_lowercase();
    if m.contains("rate limit") || m.contains("http 429") || m.contains("secondary") {
        "rate"
    } else if m.contains("gh auth login") || m.contains("not logged") || m.contains("http 401") || m.contains("bad credentials") || m.contains("authentication") {
        "auth"
    } else if m.contains("no such file") || m.contains("not found") && !m.contains("http 404") || m.contains("cannot find") || m.contains("os error 2") {
        "missing"
    } else {
        "net"
    }
}

/// What the tile reads when its gh source failed: {"gh_error": kind}, so the spec shows an honest state.
pub fn gh_error_data(msg: &str) -> Value {
    serde_json::json!({ "gh_error": gh_failure(msg) })
}

/// A GitHub owner or repository name.
fn gh_name(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s != "." && s != ".." && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// "owner/name": a repository a tile may read.
pub fn gh_repo(s: &str) -> bool {
    s.split_once('/').is_some_and(|(o, n)| gh_name(o, 39) && gh_name(n, 100))
}

/// A `gh api` path: only these GET endpoints (with an optional plain query string):
/// /repos/O/R, /repos/O/R/{pulls,issues,releases,commits,events,actions/runs}, /notifications, /user,
/// /user/repos, /users/U/events[/public], /search/issues.
fn gh_api_path(path: &str) -> bool {
    let (p, query) = path.split_once('?').map_or((path, ""), |(p, q)| (p, q));
    if !query.chars().all(|c| c.is_ascii_alphanumeric() || "_=&.,:%+-@/".contains(c)) || query.len() > 200 || query.contains("..") {
        return false;
    }
    let segs: Vec<&str> = p.trim_start_matches('/').split('/').collect();
    match segs.as_slice() {
        ["notifications"] | ["user"] | ["user", "repos"] | ["search", "issues"] => true,
        ["users", u, "events"] | ["users", u, "events", "public"] => gh_name(u, 39),
        ["repos", o, r] => gh_name(o, 39) && gh_name(r, 100),
        ["repos", o, r, "pulls" | "issues" | "releases" | "commits" | "events"] => gh_name(o, 39) && gh_name(r, 100),
        ["repos", o, r, "actions", "runs"] => gh_name(o, 39) && gh_name(r, 100),
        _ => false,
    }
}

/// A --jq filter: gojq runs it inside gh, so it may reshape the JSON but must not reach the environment
/// (`env`, `$ENV` would print GH_TOKEN) or write anywhere (`debug`, `stderr`, `input`).
fn gh_jq(expr: &str) -> bool {
    const REFUSED: [&str; 11] = ["env", "ENV", "$ENV", "input", "inputs", "input_filename", "debug", "stderr", "halt", "halt_error", "import"];
    !expr.is_empty()
        && !expr.contains("include")
        && !expr.contains("$__")
        && expr.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$')).all(|t| !REFUSED.contains(&t))
}

/// `gh` subcommands that only read. Flags take one value each: --json FIELDS, --jq EXPR, -R/--repo O/R,
/// --limit N, --state S, --author/--assignee/--label/--branch/--workflow/--status/--search V (list
/// commands). Never `auth`, `secret`, `ssh-key`, `config`, `alias`, `extension`, create/edit/merge/close...
fn gh_read(args: &[&str]) -> bool {
    let rest: &[&str] = match args {
        ["api", path, rest @ ..] => {
            return gh_api_path(path) && match rest {
                [] => true,
                ["--jq" | "-q", expr] => gh_jq(expr),
                _ => false,
            };
        }
        ["pr", "list" | "status", rest @ ..] | ["issue", "list", rest @ ..] | ["run", "list", rest @ ..] | ["release", "list", rest @ ..] | ["repo", "view", rest @ ..] => rest,
        _ => return false,
    };
    let mut i = 0;
    // `gh repo view [O/R]`: one optional positional.
    if args[0] == "repo" {
        if let Some(r) = rest.first().filter(|r| !r.starts_with('-')) {
            let Some((o, n)) = r.split_once('/') else { return false };
            if !gh_name(o, 39) || !gh_name(n, 100) {
                return false;
            }
            i = 1;
        }
    }
    while i < rest.len() {
        let Some(v) = rest.get(i + 1) else { return false };
        let ok = match rest[i] {
            "--json" => !v.is_empty() && v.split(',').all(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_alphanumeric())),
            "--jq" | "-q" => gh_jq(v),
            "-R" | "--repo" => gh_repo(v),
            "--limit" | "-L" => v.parse::<u32>().is_ok_and(|n| (1..=100).contains(&n)),
            "--state" | "-s" => ["open", "closed", "merged", "all"].contains(v),
            "--author" | "-A" | "--assignee" | "-a" | "--label" | "-l" | "--branch" | "-b" | "--workflow" | "-w" | "--status" | "--search" | "-S" => {
                !v.is_empty() && !v.starts_with('-')
            }
            _ => false,
        };
        if !ok {
            return false;
        }
        i += 2;
    }
    true
}

/// Checks a `watch` source's argv: a read-only command whose output the tile shows, refreshed on its
/// interval. The same argv rules as [`check`] (no shell, no bindings); each program only with the
/// arguments that read: playerctl [-p NAME] status|metadata [--format FMT]|position|volume, wpctl
/// get-volume ID|status, pactl get-sink-volume|get-sink-mute|get-source-volume|get-source-mute NAME or
/// get-default-sink|get-default-source, brightnessctl [-m] [-d NAME] get|info|max, date [-u] [+FMT],
/// uptime [-p], df [-h] [-P] [~/…|/…], free [-h|-m|-g], uname [-r|-n|-m|-a].
pub fn check_read(argv: &[String]) -> Result<Run, String> {
    let Some((program, args)) = argv.split_first() else { return Err("watch: an argv, e.g. [\"df\", \"-h\", \"/\"]".into()) };
    // A gh --jq filter may be longer than an ordinary argument.
    let max_len = if program == "gh" { GH_JQ_MAX } else { MAX_ARG_LEN };
    if argv.len() > MAX_ARGS || argv.iter().any(|a| a.contains("{{") || a.chars().count() > max_len || a.chars().any(char::is_control)) {
        return Err("watch: at most 16 plain arguments (no bindings, no control characters)".into());
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let path_ok = |p: &str| (p.starts_with("~/") || p.starts_with('/') || p == "~") && !p.split('/').any(|c| c == "..");
    let ok = match program.as_str() {
        "playerctl" => {
            let rest = match args.as_slice() {
                ["-p" | "--player", n, rest @ ..] if name_ok(n) => rest,
                rest => rest,
            };
            matches!(rest, ["status" | "position" | "volume"] | ["metadata"] | ["metadata", "--format", _] | ["metadata", "title" | "artist" | "album"])
        }
        "wpctl" => match args.as_slice() {
            ["status"] => true,
            ["get-volume", id] => value_ok(id),
            _ => false,
        },
        "pactl" => match args.as_slice() {
            ["get-sink-volume" | "get-sink-mute" | "get-source-volume" | "get-source-mute", name] => value_ok(name),
            ["get-default-sink" | "get-default-source"] => true,
            _ => false,
        },
        "brightnessctl" => {
            let mut rest = args.as_slice();
            if let ["-m", tail @ ..] = rest {
                rest = tail;
            }
            if let ["-d", dev, tail @ ..] = rest {
                if !name_ok(dev) {
                    return Err("watch: brightnessctl -d needs a device name".into());
                }
                rest = tail;
            }
            matches!(rest, ["get" | "info" | "max"])
        }
        "date" => args.iter().all(|a| *a == "-u" || a.starts_with('+')) && args.len() <= 2,
        "uptime" => matches!(args.as_slice(), [] | ["-p"]),
        "df" => args.iter().all(|a| ["-h", "-P"].contains(a) || path_ok(a)),
        "free" => matches!(args.as_slice(), [] | ["-h" | "-m" | "-g"]),
        "uname" => matches!(args.as_slice(), [] | ["-r" | "-n" | "-m" | "-a"]),
        "gh" => gh_read(&args),
        other => {
            return Err(format!("watch: \"{other}\" is not a program a tile may read (allowed: {}); a `command` source runs anything else", READERS.join(", ")))
        }
    };
    if ok {
        Ok(Run { argv: argv.to_vec(), detach: false })
    } else {
        Err(format!("watch: {program} {} only reads with its read arguments (see the brief)", args.join(" ")))
    }
}

/// A `command` source string that is a plain read-only argv: words without shell syntax (quotes,
/// pipes, `$`, globs, redirections …) that [`check_read`] allows. Such a command runs without the
/// user's approval (as that argv, no shell); every other command waits until the user allows it on
/// the tile (os-shell cmdgate.rs).
pub fn read_command(cmd: &str) -> Option<Vec<String>> {
    if cmd.chars().any(|c| !(c.is_ascii_alphanumeric() || c == ' ' || "-_./:%+,=@".contains(c))) {
        return None;
    }
    let argv: Vec<String> = cmd.split_whitespace().map(str::to_string).collect();
    check_read(&argv).ok().map(|r| r.argv)
}

fn allowed_list() -> String {
    PROGRAMS.join(", ")
}

/// A short value: a number, percentage, step ("5%+", "0.1-", "+10"), id or name.
fn value_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && !s.starts_with("--") && s.chars().all(|c| c.is_ascii_alphanumeric() || "@_.%+-:".contains(c))
}

/// A player or device name.
fn name_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-,%".contains(c))
}

fn playerctl(args: &[&str]) -> Result<(), String> {
    let mut i = 0;
    while let Some(a) = args.get(i) {
        match *a {
            "-a" | "--all-players" => i += 1,
            "-p" | "--player" | "-i" | "--ignore-player" => {
                if !args.get(i + 1).is_some_and(|n| name_ok(n)) {
                    return Err(format!("playerctl {a} needs a player name"));
                }
                i += 2;
            }
            _ if a.starts_with("--player=") || a.starts_with("--ignore-player=") => {
                if !a.split_once('=').is_some_and(|(_, n)| name_ok(n)) {
                    return Err(format!("playerctl {a}: bad player name"));
                }
                i += 1;
            }
            _ => break,
        }
    }
    let rest = &args[i.min(args.len())..];
    match rest {
        [cmd] if ["play", "pause", "play-pause", "stop", "next", "previous"].contains(cmd) => Ok(()),
        ["position" | "volume", v] if value_ok(v) => Ok(()),
        ["shuffle", v] if ["On", "Off", "Toggle"].contains(v) => Ok(()),
        ["loop", v] if ["None", "Track", "Playlist"].contains(v) => Ok(()),
        _ => Err(format!(
            "playerctl: {:?} is not allowed (play, pause, play-pause, stop, next, previous, position V, volume V, shuffle On|Off|Toggle, loop None|Track|Playlist; optional -p NAME first)",
            rest.join(" ")
        )),
    }
}

fn wpctl(args: &[&str]) -> Result<(), String> {
    match args {
        ["set-volume", "-l", limit, id, v] if value_ok(limit) && value_ok(id) && value_ok(v) => Ok(()),
        ["set-volume", id, v] if value_ok(id) && value_ok(v) => Ok(()),
        ["set-mute", id, m] if value_ok(id) && ["0", "1", "toggle"].contains(m) => Ok(()),
        ["set-default", id] if value_ok(id) => Ok(()),
        _ => Err("wpctl: only set-volume [-l LIMIT] ID VALUE, set-mute ID 0|1|toggle, set-default ID".into()),
    }
}

fn pactl(args: &[&str]) -> Result<(), String> {
    match args {
        ["set-sink-volume" | "set-source-volume", name, v] if value_ok(name) && value_ok(v) => Ok(()),
        ["set-sink-mute" | "set-source-mute", name, m] if value_ok(name) && ["0", "1", "toggle"].contains(m) => Ok(()),
        ["set-default-sink" | "set-default-source", name] if value_ok(name) => Ok(()),
        _ => Err("pactl: only set-sink-volume / set-source-volume NAME VALUE, set-sink-mute / set-source-mute NAME 0|1|toggle, set-default-sink / set-default-source NAME".into()),
    }
}

fn brightnessctl(args: &[&str]) -> Result<(), String> {
    let mut rest = args;
    if let ["-q", tail @ ..] = rest {
        rest = tail;
    }
    if let ["-d", dev, tail @ ..] = rest {
        if !name_ok(dev) {
            return Err("brightnessctl -d needs a device name".into());
        }
        rest = tail;
    }
    match rest {
        ["set", v] if value_ok(v) => Ok(()),
        _ => Err("brightnessctl: only [-q] [-d DEVICE] set VALUE".into()),
    }
}

fn notify_send(args: &[&str]) -> Result<(), String> {
    let mut i = 0;
    let mut texts = 0;
    while let Some(a) = args.get(i) {
        match *a {
            "-u" => {
                if !args.get(i + 1).is_some_and(|u| ["low", "normal", "critical"].contains(u)) {
                    return Err("notify-send -u takes low, normal or critical".into());
                }
                i += 2;
            }
            "-t" => {
                if !args.get(i + 1).is_some_and(|t| !t.is_empty() && t.len() <= 7 && t.chars().all(|c| c.is_ascii_digit())) {
                    return Err("notify-send -t takes milliseconds".into());
                }
                i += 2;
            }
            "-a" => {
                if !args.get(i + 1).is_some_and(|n| !n.starts_with('-')) {
                    return Err("notify-send -a takes an app name".into());
                }
                i += 2;
            }
            _ if a.starts_with('-') => return Err(format!("notify-send: option {a} is not allowed (only -u, -t, -a)")),
            _ => {
                texts += 1;
                i += 1;
            }
        }
    }
    match texts {
        1 | 2 => Ok(()),
        _ => Err("notify-send takes a summary and an optional body".into()),
    }
}

/// Hyprland's dispatches are Lua expressions; only two exact shapes are accepted. Each is parsed
/// and written back: the argument must equal its canonical form, so nothing else can ride along.
fn hyprctl(args: &[&str]) -> Result<(), String> {
    let refuse = || Err::<(), String>("hyprctl: only dispatch \"hl.dsp.focus({ workspace = N })\" (N 1..99) or \"hl.dsp.focus({ window = \\\"class:NAME\\\" })\"".into());
    let ["dispatch", expr] = args else { return refuse() };
    let inner = expr.strip_prefix("hl.dsp.focus({ ").and_then(|r| r.strip_suffix(" })")).unwrap_or("");
    let canonical = if let Some(n) = inner.strip_prefix("workspace = ") {
        n.parse::<u8>().ok().filter(|n| (1..=99).contains(n)).map(|n| format!("hl.dsp.focus({{ workspace = {n} }})"))
    } else if let Some(class) = inner.strip_prefix("window = \"class:").and_then(|r| r.strip_suffix('"')) {
        let ok = !class.is_empty() && class.len() <= 64 && class.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
        ok.then(|| format!("hl.dsp.focus({{ window = \"class:{class}\" }})"))
    } else {
        None
    };
    match canonical {
        Some(c) if c == *expr => Ok(()),
        _ => refuse(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_commands_only_read() {
        let argv = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for ok in [&["df", "-h", "/"][..], &["date", "+%H:%M"], &["playerctl", "-p", "spotify", "metadata", "--format", "{{title}}"], &["wpctl", "get-volume", "@DEFAULT_AUDIO_SINK@"], &["free", "-m"], &["brightnessctl", "-m", "info"], &["uptime", "-p"]] {
            let r = check_read(&argv(ok));
            // A --format with {{…}} is playerctl's own template, but bindings are refused: it must fail.
            if ok.iter().any(|a| a.contains("{{")) {
                assert!(r.is_err(), "{ok:?}");
            } else {
                assert!(r.is_ok_and(|r| !r.detach), "{ok:?}");
            }
        }
        for bad in [&["sh", "-c", "x"][..], &["playerctl", "next"], &["wpctl", "set-volume", "1", "5%"], &["df", "../etc"], &["date", "-s", "2020-01-01"], &[]] {
            assert!(check_read(&argv(bad)).is_err(), "{bad:?}");
        }
    }
    use serde_json::json;

    #[test]
    fn gh_reads_only_the_fixed_get_set() {
        let argv = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for ok in [
            &["gh", "api", "/repos/octo/hello"][..],
            &["gh", "api", "repos/octo/hello/pulls?state=open&per_page=10", "--jq", "[.[] | {t: .title}]"],
            &["gh", "api", "/repos/octo/hello/actions/runs?branch=main&per_page=5"],
            &["gh", "api", "/repos/octo/hello/commits?per_page=1"],
            &["gh", "api", "/repos/octo/hello/releases"],
            &["gh", "api", "/repos/octo/hello/events"],
            &["gh", "api", "/notifications?all=false"],
            &["gh", "api", "/user/repos?sort=pushed&per_page=8"],
            &["gh", "api", "/users/octo/events"],
            &["gh", "api", "/search/issues?q=is:pr+is:open+author:@me"],
            &["gh", "pr", "list", "--json", "title,number", "--limit", "5", "-R", "octo/hello"],
            &["gh", "pr", "status", "--json", "currentBranch"],
            &["gh", "pr", "list", "--search", "review-requested:@me", "--json", "title"],
            &["gh", "issue", "list", "--state", "open", "--json", "title", "--jq", ".[0]"],
            &["gh", "run", "list", "--branch", "main", "--json", "status,conclusion"],
            &["gh", "repo", "view", "octo/hello", "--json", "stargazerCount"],
            &["gh", "release", "list", "--json", "tagName", "--limit", "3"],
        ] {
            assert!(check_read(&argv(ok)).is_ok(), "{ok:?}");
        }
        for bad in [
            &["gh", "auth", "token"][..],
            &["gh", "auth", "login"],
            &["gh", "auth", "status", "--show-token"],
            &["gh", "secret", "list"],
            &["gh", "config", "get", "oauth_token"],
            &["gh", "ssh-key", "list"],
            &["gh", "pr", "create", "--title", "x"],
            &["gh", "pr", "merge", "1"],
            &["gh", "issue", "close", "1"],
            &["gh", "repo", "delete", "octo/hello"],
            &["gh", "api", "/repos/octo/hello", "-X", "DELETE"],
            &["gh", "api", "/repos/octo/hello/issues", "-f", "title=x"],
            &["gh", "api", "/repos/octo/hello/issues", "--method", "POST"],
            &["gh", "api", "/repos/octo/hello/issues", "--input", "x.json"],
            &["gh", "api", "/repos/octo/hello/issues", "-H", "Authorization: x"],
            &["gh", "api", "graphql"],
            &["gh", "api", "/user/keys"],
            &["gh", "api", "/user/emails"],
            &["gh", "api", "/repos/octo/hello/actions/secrets"],
            &["gh", "api", "/repos/octo/hello/hooks"],
            &["gh", "api", "/repos/../x"],
            &["gh", "api", "/repos/octo/hello/issues?x=$(id)"],
            &["gh", "api", "https://evil.example/repos/octo/hello"],
            &["gh", "api", "/repos/octo/hello", "--jq", "env"],
            &["gh", "api", "/repos/octo/hello", "--jq", "$ENV.GH_TOKEN"],
            &["gh", "api", "/repos/octo/hello", "--jq", "input"],
            &["gh", "api", "/repos/octo/hello", "--jq", "{{x}}"],
            &["gh", "pr", "list", "--web"],
            &["gh", "pr", "list", "--limit", "5000"],
            &["gh", "pr", "list", "--repo", "octo"],
            &["gh", "pr", "view", "1"],
            &["gh", "repo", "view", "--web"],
            &["gh", "repo", "clone", "octo/hello"],
            &["gh", "extension", "install", "x"],
            &["gh"],
        ] {
            assert!(check_read(&argv(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn gh_failures_are_told_apart() {
        assert_eq!(gh_failure("To get started with GitHub CLI, please run:  gh auth login"), "auth");
        assert_eq!(gh_failure("gh: HTTP 401: Bad credentials"), "auth");
        assert_eq!(gh_failure("gh: HTTP 403: API rate limit exceeded for user"), "rate");
        assert_eq!(gh_failure("No such file or directory (os error 2)"), "missing");
        assert_eq!(gh_failure("gh: HTTP 404: Not Found"), "net");
        assert_eq!(gh_failure("timed out after 15 s"), "net");
        assert!(is_gh(&["gh".to_string()]) && !is_gh(&["df".to_string()]));
    }

    #[test]
    fn the_sign_in_terminal_is_the_one_os_term_with_arguments() {
        assert!(parse(&json!(["os-term", "--class", "os-popup", "-e", "gh", "auth", "login"])).unwrap().detach);
        for bad in [json!(["os-term", "-e", "gh", "auth", "login"]), json!(["os-term", "--class", "os-popup", "-e", "gh", "auth", "token"]), json!(["os-term", "--class", "os-popup", "-e", "sh"])] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    fn ok(v: Value) -> bool {
        parse(&v).is_ok()
    }

    #[test]
    fn media_controls_pass() {
        assert!(ok(json!(["playerctl", "play-pause"])));
        assert!(ok(json!(["playerctl", "-p", "spotify", "next"])));
        assert!(ok(json!(["playerctl", "--player=spotify,%any", "previous"])));
        assert!(ok(json!(["playerctl", "position", "10+"])));
        assert!(ok(json!(["playerctl", "shuffle", "Toggle"])));
        assert!(ok(json!(["wpctl", "set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"])));
        assert!(ok(json!(["wpctl", "set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])));
        assert!(ok(json!(["pactl", "set-sink-volume", "@DEFAULT_SINK@", "-5%"])));
        assert!(ok(json!(["brightnessctl", "-q", "set", "10%-"])));
        assert!(ok(json!(["notify-send", "-u", "low", "Hello", "World"])));
        assert!(ok(json!(["hyprctl", "dispatch", "hl.dsp.focus({ workspace = 2 })"])));
        assert!(ok(json!(["hyprctl", "dispatch", "hl.dsp.focus({ window = \"class:firefox\" })"])));
        assert!(ok(json!(["os-ctl", "prompt"])));
        assert!(ok(json!(["os-files", "~/Music"])));
    }

    #[test]
    fn apps_detach_commands_wait() {
        assert!(parse(&json!(["os-term"])).unwrap().detach);
        assert!(parse(&json!(["xdg-open", "https://example.com"])).unwrap().detach);
        assert!(!parse(&json!(["playerctl", "next"])).unwrap().detach);
    }

    /// The one local page a tile may open is the OS's own guide (the Home starter's dot tile).
    #[test]
    fn xdg_open_opens_the_guide_and_no_other_file() {
        assert!(parse(&json!(["xdg-open", GUIDE])).unwrap().detach);
        assert!(parse(&json!(["xdg-open", "file:///usr/share/os/guide/index.html#keys"])).is_ok());
        for bad in [
            "file:///usr/share/os/guide/../../../etc/passwd",
            "file:///usr/share/os/guide/..%2f..%2fetc/passwd.html",
            "file:///usr/share/os/guide/guide.css",
            "file:///usr/share/os/guide/.html",
            "file:///usr/share/os/guide/a b.html",
            "file:///usr/share/os/guidebook/index.html",
            "file:///home/u/index.html",
        ] {
            assert!(parse(&json!(["xdg-open", bad])).is_err(), "{bad}");
        }
    }

    #[test]
    fn dangerous_actions_are_rejected() {
        for bad in [
            json!("playerctl next"),
            json!(["sh", "-c", "rm -rf ~"]),
            json!(["bash"]),
            json!(["/usr/bin/playerctl", "next"]),
            json!(["playerctl", "open", "file:///etc/passwd"]),
            json!(["playerctl", "-p", "--evil", "next"]),
            json!(["hyprctl", "dispatch", "exec", "kitty"]),
            json!(["hyprctl", "keyword", "bind", "x"]),
            json!(["hyprctl", "dispatch", "hl.dsp.exec_cmd(\"kitty\")"]),
            json!(["hyprctl", "dispatch", "hl.dsp.focus({ workspace = 2 }) hl.dsp.exec_cmd(\"x\")"]),
            json!(["hyprctl", "dispatch", "hl.dsp.focus({ workspace = 2 })..hl.exec_cmd(\"x\")--"]),
            json!(["hyprctl", "dispatch", "hl.dsp.focus({ window = \"class:a\")..x..(\"\" })"]),
            json!(["hyprctl", "dispatch", "hl.dsp.focus({ workspace = 0 })"]),
            json!(["xdg-open", "file:///etc/passwd"]),
            json!(["xdg-open", "http://example.com"]),
            json!(["os-term", "-e", "rm"]),
            json!(["os-files", "~/../../etc"]),
            json!(["os-ctl", "say", "hi"]),
            json!(["notify-send", "--action=x", "a"]),
            json!(["wpctl", "status"]),
            json!(["pactl", "load-module", "module-x"]),
            json!([]),
            json!(["playerctl", 3]),
        ] {
            assert!(parse(&bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn bindings_and_control_characters_are_rejected() {
        let e = parse(&json!(["playerctl", "-p", "{{player}}", "next"])).unwrap_err();
        assert!(e.contains("bindings"), "{e}");
        assert!(parse(&json!(["notify-send", "a\nb"])).is_err());
        assert!(parse(&json!(["notify-send", "x".repeat(300)])).is_err());
        let many: Vec<&str> = std::iter::once("notify-send").chain(std::iter::repeat("a").take(20)).collect();
        assert!(parse(&json!(many)).is_err());
    }

    #[test]
    fn unknown_program_names_the_allowlist() {
        let e = parse(&json!(["curl", "https://x"])).unwrap_err();
        assert!(e.contains("not an allowed program") && e.contains("playerctl"), "{e}");
    }

    #[test]
    fn read_commands_are_plain_allowed_reads() {
        assert_eq!(read_command("df -h /"), Some(vec!["df".to_string(), "-h".into(), "/".into()]));
        assert_eq!(read_command("uptime -p"), Some(vec!["uptime".to_string(), "-p".into()]));
        for c in ["df -h / ; rm -rf ~", "curl https://x", "uptime | sh", "date $(id)", "free `id`", "df '~'", "sh -c id", "", "os-health"] {
            assert_eq!(read_command(c), None, "{c}");
        }
    }
}
