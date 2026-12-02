//! Live agent detection: a cheap /proc scan (stat for every process, cmdline/cwd/fd only for candidates),
//! the parent chain to find the hosting terminal window, and Hyprland client lookup / focus.
//! Linux only. Reads nothing but /proc and the compositor's IPC socket.
use crate::model::Harness;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    pub comm: String,
    /// utime + stime in clock ticks.
    pub ticks: u64,
    /// Start time after boot, in clock ticks.
    pub start: u64,
}

/// Parses /proc/<pid>/stat content. The comm field is in parentheses and may contain spaces.
pub fn parse_stat(pid: i32, s: &str) -> Option<Proc> {
    let open = s.find('(')?;
    let close = s.rfind(')')?;
    let comm = s.get(open + 1..close)?.to_string();
    let rest: Vec<&str> = s.get(close + 1..)?.split_whitespace().collect();
    // rest[0] = state (field 3), rest[1] = ppid (4), rest[11] = utime (14), rest[12] = stime (15), rest[19] = starttime (22).
    let ppid = rest.get(1)?.parse().ok()?;
    let utime: u64 = rest.get(11)?.parse().ok()?;
    let stime: u64 = rest.get(12)?.parse().ok()?;
    let start = rest.get(19)?.parse().ok()?;
    Some(Proc { pid, ppid, comm, ticks: utime + stime, start })
}

pub fn all() -> HashMap<i32, Proc> {
    let mut out = HashMap::new();
    let Ok(rd) = std::fs::read_dir("/proc") else { return out };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
        if let Ok(s) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            if let Some(p) = parse_stat(pid, &s) {
                out.insert(pid, p);
            }
        }
    }
    out
}

pub fn cmdline(pid: i32) -> Vec<String> {
    let mut buf = Vec::new();
    if let Ok(mut f) = std::fs::File::open(format!("/proc/{pid}/cmdline")) {
        let _ = Read::by_ref(&mut f).take(64 * 1024).read_to_end(&mut buf);
    }
    buf.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect()
}

pub fn cwd(pid: i32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok().map(|p| p.to_string_lossy().into_owned())
}

/// Paths of open files whose name matches `pred` (used for Codex rollout files).
pub fn open_files(pid: i32, pred: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { return out };
    for e in rd.flatten() {
        if let Ok(target) = std::fs::read_link(e.path()) {
            if target.to_str().map_or(false, &pred) {
                out.push(target);
            }
        }
    }
    out
}

/// Harness of an agent process, from comm (and cmdline for script runtimes). None for everything else.
pub fn classify(p: &Proc) -> Option<Harness> {
    match p.comm.as_str() {
        "claude" => Some(Harness::Claude),
        "codex" => Some(Harness::Codex),
        "opencode" => Some(Harness::OpenCode),
        "node" | "bun" | "MainThread" | "deno" => classify_args(&cmdline(p.pid)),
        // The native Claude installer runs ~/.local/share/claude/versions/<ver> directly: comm is "2.1.3".
        c if c.starts_with(|ch: char| ch.is_ascii_digit()) && c.contains('.') => {
            let exe = std::fs::read_link(format!("/proc/{}/exe", p.pid)).ok()?;
            let exe = exe.to_string_lossy();
            (exe.contains("/claude/versions/") || exe.ends_with("/claude")).then_some(Harness::Claude)
        }
        _ => None,
    }
}

pub fn classify_args(args: &[String]) -> Option<Harness> {
    // Only the script argument decides (args[1..]); helper servers started by an agent are filtered later.
    for a in args.iter().skip(1).take(3) {
        let a = a.as_str();
        if a.contains("@anthropic-ai/claude-code") || a.ends_with("/claude") || a.ends_with("/claude.js") {
            return Some(Harness::Claude);
        }
        if a.contains("@openai/codex") || a.ends_with("/codex") || a.ends_with("/codex.js") {
            return Some(Harness::Codex);
        }
        if a.contains("opencode-ai") || a.ends_with("/opencode") {
            return Some(Harness::OpenCode);
        }
    }
    None
}

pub fn clk_tck() -> u64 {
    // SAFETY: sysconf has no side effects.
    let t = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if t > 0 { t as u64 } else { 100 }
}

/// Wall-clock Unix ms of the boot moment (now - uptime).
pub fn boot_ms() -> i64 {
    let up = std::fs::read_to_string("/proc/uptime").ok().and_then(|s| s.split_whitespace().next().and_then(|x| x.parse::<f64>().ok())).unwrap_or(0.0);
    crate::model::now_ms() - (up * 1000.0) as i64
}

/// Ancestors of `pid`, nearest first (stops at pid 1 or a loop).
pub fn ancestors(procs: &HashMap<i32, Proc>, pid: i32) -> Vec<i32> {
    let mut out = Vec::new();
    let mut cur = procs.get(&pid).map(|p| p.ppid);
    while let Some(pp) = cur {
        if pp <= 1 || out.contains(&pp) || out.len() > 64 {
            break;
        }
        out.push(pp);
        cur = procs.get(&pp).map(|p| p.ppid);
    }
    out
}

/// Clock ticks since boot (the unit of Proc::start).
pub fn uptime_ticks(tck: u64) -> u64 {
    let up = std::fs::read_to_string("/proc/uptime").ok().and_then(|s| s.split_whitespace().next().and_then(|x| x.parse::<f64>().ok())).unwrap_or(0.0);
    (up * tck as f64) as u64
}

/// CPU ticks of a process plus its descendants that started less than `max_age` ticks ago. Long-lived
/// helpers the agent left running (a dev server, a watcher) do not keep the agent WORKING forever;
/// a build or test run it started recently does count.
pub fn work_ticks(procs: &HashMap<i32, Proc>, children: &HashMap<i32, Vec<i32>>, pid: i32, now_ticks: u64, max_age: u64) -> u64 {
    let mut sum = procs.get(&pid).map_or(0, |p| p.ticks);
    let mut stack: Vec<i32> = children.get(&pid).cloned().unwrap_or_default();
    let mut n = 0;
    while let Some(p) = stack.pop() {
        n += 1;
        if n > 4096 {
            break;
        }
        if let Some(pr) = procs.get(&p) {
            if now_ticks.saturating_sub(pr.start) < max_age {
                sum += pr.ticks;
            }
        }
        if let Some(c) = children.get(&p) {
            stack.extend(c);
        }
    }
    sum
}

pub fn children_map(procs: &HashMap<i32, Proc>) -> HashMap<i32, Vec<i32>> {
    let mut m: HashMap<i32, Vec<i32>> = HashMap::new();
    for p in procs.values() {
        m.entry(p.ppid).or_default().push(p.pid);
    }
    m
}

// ---------- Hyprland ----------

fn hypr_socket() -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok().filter(|s| !s.is_empty())?;
    let rt = std::env::var("XDG_RUNTIME_DIR").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/run/user/1000".into());
    let p = PathBuf::from(rt).join("hypr").join(sig).join(".socket.sock");
    p.exists().then_some(p)
}

/// One request on the Hyprland control socket; returns the reply text.
fn hypr_request(req: &str) -> Option<String> {
    let mut s = std::os::unix::net::UnixStream::connect(hypr_socket()?).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(800))).ok()?;
    s.set_write_timeout(Some(Duration::from_millis(800))).ok()?;
    s.write_all(req.as_bytes()).ok()?;
    let mut out = String::new();
    s.take(8 * 1024 * 1024).read_to_string(&mut out).ok()?;
    Some(out)
}

/// pids of all Hyprland client windows (empty outside Hyprland).
pub fn client_pids() -> HashSet<i32> {
    let text = hypr_request("j/clients").or_else(|| {
        std::process::Command::new("hyprctl").args(["clients", "-j"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    });
    let Some(text) = text else { return HashSet::new() };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return HashSet::new() };
    v.as_array()
        .map(|a| a.iter().filter_map(|c| c.get("pid").and_then(|p| p.as_i64())).map(|p| p as i32).filter(|p| *p > 0).collect())
        .unwrap_or_default()
}

/// Focuses the window owned by `pid`. Hyprland prints a warning (not an error exit) for a missing window.
pub fn focus_window(pid: i32) -> bool {
    let lua = format!("hl.dsp.focus({{ window = 'pid:{pid}' }})");
    let out = std::process::Command::new("hyprctl").args(["dispatch", &lua]).output();
    match out {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout).to_lowercase() + &String::from_utf8_lossy(&o.stderr).to_lowercase();
            o.status.success() && !text.contains("not found") && !text.contains("error") && !text.contains("warning")
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_with_spaces_in_comm() {
        let s = "1234 (tmux: server) S 1 1234 1234 0 -1 4194560 100 0 0 0 7 3 0 0 20 0 1 0 5555 1000 10 18446744073709551615";
        let p = parse_stat(1234, s).unwrap();
        assert_eq!(p.comm, "tmux: server");
        assert_eq!(p.ppid, 1);
        assert_eq!(p.ticks, 10);
        assert_eq!(p.start, 5555);
    }

    #[test]
    fn work_ticks_ignore_old_helpers() {
        let mk = |pid, ppid, ticks, start| Proc { pid, ppid, comm: "x".into(), ticks, start };
        let mut ps = HashMap::new();
        ps.insert(10, mk(10, 1, 100, 0));
        ps.insert(11, mk(11, 10, 5000, 10)); // dev server started long ago
        ps.insert(12, mk(12, 10, 40, 9_900)); // build started 1 s ago
        let ch = children_map(&ps);
        assert_eq!(work_ticks(&ps, &ch, 10, 10_000, 60_000), 5140);
        assert_eq!(work_ticks(&ps, &ch, 10, 65_000, 60_000), 140);
    }

    #[test]
    fn classify_node_scripts() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(classify_args(&v(&["node", "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"])), Some(Harness::Claude));
        assert_eq!(classify_args(&v(&["node", "/home/u/.npm-global/bin/codex", "resume"])), Some(Harness::Codex));
        assert_eq!(classify_args(&v(&["node", "/srv/app/server.js"])), None);
    }
}
