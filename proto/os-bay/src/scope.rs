//! A bay's processes: every `os-bay run` is a transient systemd user scope inside the bay's own slice
//! `os-bay-<name>.slice` (under `os.slice/os-bay.slice`), so stopping, freezing and counting the slice
//! covers every terminal, agent, dev server and test runner started in the bay. The slice name escapes
//! dashes (`\x2d`): a dash in a slice name means nesting, and bay `my` must never contain bay `my-app`.
use std::path::PathBuf;
use std::process::Command;

/// The weights and limits of a bay's processes: below the desktop for CPU and disk, a soft memory cap.
pub const CPU_WEIGHT: u32 = 50;
pub const IO_WEIGHT: u32 = 50;
pub const TASKS_MAX: u32 = 8192;
/// MemoryHigh as a share of RAM (reclaim pressure above it, never a kill).
pub const MEMORY_HIGH_PCT: u64 = 75;

pub fn escape(name: &str) -> String {
    name.replace('-', "\\x2d")
}

pub fn slice(name: &str) -> String {
    format!("os-bay-{}.slice", escape(name))
}

/// The scope unit of a run: `os-bay-<name>`, or with a suffix while another run of the bay is going.
pub fn scope_unit(name: &str, suffix: Option<u64>) -> String {
    match suffix {
        None => format!("os-bay-{}", escape(name)),
        Some(n) => format!("os-bay-{}-{n}", escape(name)),
    }
}

/// `systemd-run` arguments that start `inner` in a scope of the bay's slice.
pub fn run_args(name: &str, unit: &str, memory_high: Option<u64>, inner: &[String]) -> Vec<String> {
    let mut a: Vec<String> = ["--user", "--scope", "--quiet", "--collect"].map(String::from).to_vec();
    a.push(format!("--slice={}", slice(name)));
    a.push(format!("--unit={unit}"));
    a.push(format!("--description=os-bay {name}"));
    for p in [format!("CPUWeight={CPU_WEIGHT}"), format!("IOWeight={IO_WEIGHT}"), format!("TasksMax={TASKS_MAX}")] {
        a.extend(["-p".into(), p]);
    }
    if let Some(m) = memory_high {
        a.extend(["-p".into(), format!("MemoryHigh={m}")]);
    }
    a.push("--".into());
    a.extend(inner.iter().cloned());
    a
}

pub fn memory_high() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = text.lines().find(|l| l.starts_with("MemTotal:"))?.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024 / 100 * MEMORY_HIGH_PCT)
}

/// The user manager answers (`systemctl --user`).
pub fn have_user_manager() -> bool {
    Command::new("systemctl").args(["--user", "show", "-P", "Version"]).output().is_ok_and(|o| o.status.success())
}

fn systemctl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("systemctl").arg("--user").args(args).output().map_err(|e| format!("systemctl: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn unit_active(unit: &str) -> bool {
    systemctl(&["is-active", "--quiet", unit]).is_ok()
}

/// The slice's cgroup folder (the user manager's tree is fixed: user.slice/user-UID.slice/user@UID.service).
pub fn cgroup_dir(name: &str) -> PathBuf {
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/os.slice/os-bay.slice")).join(slice(name))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Live {
    /// Processes in the bay's slice.
    pub procs: usize,
    pub frozen: bool,
}

/// What runs in the bay now, read straight from cgroupfs (no process is started).
pub fn live(name: &str) -> Live {
    let dir = cgroup_dir(name);
    let events = std::fs::read_to_string(dir.join("cgroup.events")).unwrap_or_default();
    let frozen = events.lines().any(|l| l == "frozen 1");
    Live { procs: count_procs(&dir, 0), frozen }
}

fn count_procs(dir: &std::path::Path, depth: usize) -> usize {
    if depth > 8 {
        return 0;
    }
    let own = std::fs::read_to_string(dir.join("cgroup.procs")).map(|s| s.lines().filter(|l| !l.is_empty()).count()).unwrap_or(0);
    let kids: usize = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| count_procs(&e.path(), depth + 1)).sum();
    own + kids
}

/// Stops every process of the bay (SIGTERM through systemd, then SIGKILL after 5 s).
pub fn stop(name: &str) -> Result<(), String> {
    let s = slice(name);
    if live(name).frozen {
        let _ = systemctl(&["thaw", &s]);
    }
    let _ = systemctl(&["stop", &s]);
    for _ in 0..50 {
        if live(name).procs == 0 {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = systemctl(&["kill", "--signal=SIGKILL", &s]);
    std::thread::sleep(std::time::Duration::from_millis(300));
    if live(name).procs == 0 {
        Ok(())
    } else {
        Err(format!("processes of bay {name} are still running"))
    }
}

pub fn freeze(name: &str, on: bool) -> Result<(), String> {
    if live(name).procs == 0 {
        return Err(format!("nothing runs in bay {name}"));
    }
    systemctl(&[if on { "freeze" } else { "thaw" }, &slice(name)]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_escape_dashes() {
        assert_eq!(slice("fix"), "os-bay-fix.slice");
        assert_eq!(slice("my-app"), "os-bay-my\\x2dapp.slice");
        assert_eq!(scope_unit("my-app", None), "os-bay-my\\x2dapp");
        assert_eq!(scope_unit("a", Some(7)), "os-bay-a-7");
        // Bay `my` never contains bay `my-app`: the slice of one is not a prefix-parent of the other.
        // (systemd nests `a-b.slice` under `a.slice`; with the escape, `my-app` has only os-bay.slice above it.)
        assert!(!slice("my-app").contains("os-bay-my-"));
    }

    #[test]
    fn run_args_shape() {
        let a = run_args("x", "os-bay-x", Some(1000), &["claude".to_string(), "--resume".to_string()]);
        assert_eq!(&a[..4], &["--user", "--scope", "--quiet", "--collect"]);
        assert!(a.contains(&"--slice=os-bay-x.slice".to_string()));
        assert!(a.contains(&"--unit=os-bay-x".to_string()));
        assert!(a.contains(&"CPUWeight=50".to_string()));
        assert!(a.contains(&"MemoryHigh=1000".to_string()));
        let dd = a.iter().position(|s| s == "--").unwrap();
        assert_eq!(&a[dd + 1..], &["claude", "--resume"]);
        assert!(!run_args("x", "u", None, &[]).iter().any(|s| s.starts_with("MemoryHigh")));
    }

    #[test]
    fn cgroup_path_is_under_the_user_manager() {
        let p = cgroup_dir("my-app");
        let s = p.to_string_lossy();
        assert!(s.starts_with("/sys/fs/cgroup/user.slice/user-"));
        assert!(s.ends_with("/os.slice/os-bay.slice/os-bay-my\\x2dapp.slice"));
    }

    #[test]
    fn live_of_a_missing_slice_is_empty() {
        assert_eq!(live("no-such-bay-for-tests"), Live::default());
    }
}
