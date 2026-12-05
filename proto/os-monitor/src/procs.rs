//! The process list: /proc/<pid>/{stat,status,cmdline} under a root, CPU share from the tick
//! difference between two samples (100% = one core, as top shows it), sorting, the filter, and the
//! kill flow: a process is ended only after a confirm, with SIGTERM; one that is still there after a
//! moment can be forced (SIGKILL) after a second confirm. PID 1, the monitor itself and kernel
//! threads are never offered.
use crate::collect::Root;
use std::cmp::Ordering;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: i32,
    pub name: String,
    /// The command line, spaces between the arguments; empty for kernel threads.
    pub cmd: String,
    pub user: String,
    /// utime + stime, in clock ticks.
    pub ticks: u64,
    /// Resident memory, bytes.
    pub rss: u64,
    /// Share of one core since the last sample, percent.
    pub cpu: f32,
}

/// (name, utime + stime, rss pages) from a /proc/<pid>/stat line. The name sits in parentheses and
/// may hold spaces and parentheses itself, so the fields are counted from the last ')'.
pub fn parse_stat(text: &str) -> Option<(String, u64, u64)> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let name = text.get(open + 1..close)?.to_string();
    let f: Vec<&str> = text.get(close + 1..)?.split_whitespace().collect();
    // After the name: state(0) ppid(1) … utime(11) stime(12) … rss(21).
    let utime: u64 = f.get(11)?.parse().ok()?;
    let stime: u64 = f.get(12)?.parse().ok()?;
    let rss: u64 = f.get(21)?.parse().ok()?;
    Some((name, utime + stime, rss))
}

/// uid → user name from <root>/etc/passwd.
pub fn users(root: &Root) -> HashMap<u32, String> {
    root.read("etc/passwd")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            Some((f.get(2)?.parse().ok()?, f.first()?.to_string()))
        })
        .collect()
}

/// Every process under the root's /proc.
pub fn read_all(root: &Root, users: &HashMap<u32, String>, page: u64) -> Vec<Proc> {
    let Ok(rd) = std::fs::read_dir(root.path("proc")) else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let pid: i32 = e.file_name().to_str()?.parse().ok()?;
            let dir = e.path();
            let (name, ticks, rss_pages) = parse_stat(&std::fs::read_to_string(dir.join("stat")).ok()?)?;
            let uid = std::fs::read_to_string(dir.join("status")).ok().and_then(|s| s.lines().find_map(|l| l.strip_prefix("Uid:")?.split_whitespace().next()?.parse::<u32>().ok()));
            let cmd = std::fs::read(dir.join("cmdline")).map(|b| b.split(|c| *c == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect::<Vec<_>>().join(" ")).unwrap_or_default();
            let user = uid.map(|u| users.get(&u).cloned().unwrap_or_else(|| u.to_string())).unwrap_or_default();
            Some(Proc { pid, name, cmd, user, ticks, rss: rss_pages * page, cpu: 0.0 })
        })
        .collect()
}

/// Fills in `cpu` from the ticks each process used since the last call. `all_ticks` is the
/// machine's total jiffies (all cores) over the same span, `cores` how many there are.
#[derive(Default)]
pub struct Sampler {
    prev: HashMap<i32, u64>,
}

impl Sampler {
    pub fn update(&mut self, procs: &mut [Proc], all_ticks: u64, cores: usize) {
        let per_core = all_ticks as f32 / cores.max(1) as f32;
        for p in procs.iter_mut() {
            p.cpu = match self.prev.get(&p.pid) {
                Some(&before) if per_core > 0.0 => (p.ticks.saturating_sub(before) as f32 / per_core * 100.0).min(100.0 * cores as f32),
                _ => 0.0,
            };
        }
        self.prev = procs.iter().map(|p| (p.pid, p.ticks)).collect();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Cpu,
    Mem,
    Name,
    Pid,
}

impl SortKey {
    /// Numbers read best biggest first, names and ids in order.
    pub fn default_desc(self) -> bool {
        matches!(self, SortKey::Cpu | SortKey::Mem)
    }
}

pub fn sort(procs: &mut [Proc], key: SortKey, desc: bool) {
    procs.sort_by(|a, b| {
        let o = match key {
            SortKey::Cpu => a.cpu.partial_cmp(&b.cpu).unwrap_or(Ordering::Equal),
            SortKey::Mem => a.rss.cmp(&b.rss),
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Pid => a.pid.cmp(&b.pid),
        };
        let o = if desc { o.reverse() } else { o };
        o.then(a.pid.cmp(&b.pid))
    });
}

/// The processes whose name, command line, user or pid contain every word of `q` (any case).
pub fn filter<'a>(procs: &'a [Proc], q: &str) -> Vec<&'a Proc> {
    let words: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
    procs
        .iter()
        .filter(|p| {
            let hay = format!("{} {} {} {}", p.name, p.cmd, p.user, p.pid).to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// init, the monitor itself.
    Protected,
    /// A kernel thread.
    Kernel,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kill {
    Idle,
    /// Waiting for the confirm; `force` after a SIGTERM that did not end it.
    Asking { pid: i32, name: String, force: bool },
}

impl Kill {
    /// Asks before ending `p`.
    pub fn ask(&mut self, p: &Proc, own: i32) -> Result<(), Refusal> {
        if p.pid <= 1 || p.pid == own {
            return Err(Refusal::Protected);
        }
        if p.cmd.is_empty() {
            return Err(Refusal::Kernel);
        }
        *self = Kill::Asking { pid: p.pid, name: p.name.clone(), force: false };
        Ok(())
    }

    /// The confirm: the pid and the signal to send, and back to idle.
    pub fn confirm(&mut self) -> Option<(i32, i32)> {
        match std::mem::replace(self, Kill::Idle) {
            Kill::Asking { pid, force, .. } => Some((pid, if force { libc::SIGKILL } else { libc::SIGTERM })),
            Kill::Idle => None,
        }
    }

    /// The process outlived SIGTERM: offer the forced end.
    pub fn still_running(&mut self, pid: i32, name: String) {
        *self = Kill::Asking { pid, name, force: true };
    }

    pub fn cancel(&mut self) {
        *self = Kill::Idle;
    }
}

/// Sends `sig` to `pid`.
pub fn send(pid: i32, sig: i32) -> std::io::Result<()> {
    // SAFETY: kill(2) takes plain integers; a wrong pid is an error, not undefined behaviour.
    if unsafe { libc::kill(pid, sig) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Is `pid` still there (and not a zombie)?
pub fn alive(root: &Root, pid: i32) -> bool {
    root.read(&format!("proc/{pid}/stat")).is_some_and(|s| s.rfind(')').and_then(|i| s[i + 1..].split_whitespace().next().map(|st| st != "Z")).unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::fake::root;

    fn stat(pid: i32, name: &str, utime: u64, stime: u64, rss: u64) -> String {
        format!("{pid} ({name}) S 1 {pid} {pid} 0 -1 4194560 100 0 0 0 {utime} {stime} 0 0 20 0 1 0 100 1000000 {rss} 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0\n")
    }

    fn p(pid: i32, name: &str, cpu: f32, rss: u64) -> Proc {
        Proc { pid, name: name.into(), cmd: format!("/usr/bin/{name}"), user: "cnr".into(), ticks: 0, rss, cpu }
    }

    #[test]
    fn stat_names_may_hold_spaces_and_parentheses() {
        assert_eq!(parse_stat(&stat(42, "Web Content", 30, 12, 5000)), Some(("Web Content".into(), 42, 5000)));
        assert_eq!(parse_stat(&stat(7, "a) b (c", 1, 1, 1)).unwrap().0, "a) b (c");
        assert_eq!(parse_stat("garbage"), None);
    }

    #[test]
    fn processes_from_a_fake_proc() {
        let s1 = stat(1, "systemd", 10, 10, 3000);
        let s2 = stat(4242, "firefox", 500, 100, 250000);
        let s3 = stat(9, "kworker/0:1", 0, 5, 0);
        let r = root(
            "procs",
            &[
                ("etc/passwd", "root:x:0:0::/root:/bin/bash\ncnr:x:1000:1000::/home/cnr:/bin/bash\n"),
                ("proc/1/stat", &s1),
                ("proc/1/status", "Name:\tsystemd\nUid:\t0\t0\t0\t0\n"),
                ("proc/1/cmdline", "/sbin/init\0splash\0"),
                ("proc/4242/stat", &s2),
                ("proc/4242/status", "Name:\tfirefox\nUid:\t1000\t1000\t1000\t1000\n"),
                ("proc/4242/cmdline", "/usr/lib/firefox/firefox\0--new-window\0"),
                ("proc/9/stat", &s3),
                ("proc/9/status", "Name:\tkworker\nUid:\t0\t0\t0\t0\n"),
                ("proc/9/cmdline", ""),
                ("proc/self/stat", "ignored"),
                ("proc/stat", "cpu 1 1 1 1\n"),
            ],
        );
        let mut all = read_all(&r, &users(&r), 4096);
        sort(&mut all, SortKey::Pid, false);
        assert_eq!(all.iter().map(|p| p.pid).collect::<Vec<_>>(), [1, 9, 4242]);
        let ff = &all[2];
        assert_eq!((ff.name.as_str(), ff.cmd.as_str(), ff.user.as_str(), ff.ticks, ff.rss), ("firefox", "/usr/lib/firefox/firefox --new-window", "cnr", 600, 250000 * 4096));
        assert_eq!(all[0].user, "root");
        assert!(all[1].cmd.is_empty(), "kernel threads have no command line");
        assert!(alive(&r, 4242) && !alive(&r, 5));
    }

    #[test]
    fn cpu_share_is_per_core() {
        let mut s = Sampler::default();
        let mut v = vec![Proc { ticks: 100, ..p(5, "a", 0.0, 0) }, Proc { ticks: 0, ..p(6, "b", 0.0, 0) }];
        s.update(&mut v, 400, 4);
        assert_eq!(v[0].cpu, 0.0, "the first sample has nothing to compare with");
        v[0].ticks = 200; // 100 ticks of the 100 one core had: a full core
        v[1].ticks = 50;
        s.update(&mut v, 400, 4);
        assert_eq!((v[0].cpu, v[1].cpu), (100.0, 50.0));
    }

    #[test]
    fn sort_and_filter() {
        let mut v = vec![p(10, "bash", 0.5, 4 << 20), p(11, "Firefox", 80.0, 900 << 20), p(12, "code", 12.0, 1200 << 20), p(13, "alacritty", 12.0, 50 << 20)];
        sort(&mut v, SortKey::Cpu, true);
        assert_eq!(v.iter().map(|p| p.pid).collect::<Vec<_>>(), [11, 12, 13, 10], "ties by pid");
        sort(&mut v, SortKey::Mem, true);
        assert_eq!(v[0].name, "code");
        sort(&mut v, SortKey::Name, false);
        assert_eq!(v.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["alacritty", "bash", "code", "Firefox"]);
        assert_eq!(filter(&v, "fire").len(), 1);
        assert_eq!(filter(&v, "usr bin").len(), 4);
        assert_eq!(filter(&v, "12").iter().map(|p| p.pid).collect::<Vec<_>>(), [12]);
        assert_eq!(filter(&v, "").len(), 4);
        assert!(SortKey::Cpu.default_desc() && !SortKey::Name.default_desc());
    }

    #[test]
    fn killing_asks_first_and_forces_only_after_a_second_confirm() {
        let mut k = Kill::Idle;
        assert_eq!(k.confirm(), None, "nothing to confirm");
        assert_eq!(k.ask(&p(1, "systemd", 0.0, 0), 999), Err(Refusal::Protected));
        assert_eq!(k.ask(&p(999, "os-monitor", 0.0, 0), 999), Err(Refusal::Protected));
        let kthread = Proc { cmd: String::new(), ..p(9, "kworker", 0.0, 0) };
        assert_eq!(k.ask(&kthread, 999), Err(Refusal::Kernel));
        assert_eq!(k, Kill::Idle);
        k.ask(&p(4242, "firefox", 0.0, 0), 999).unwrap();
        k.cancel();
        assert_eq!(k.confirm(), None, "a cancelled ask sends nothing");
        k.ask(&p(4242, "firefox", 0.0, 0), 999).unwrap();
        assert_eq!(k.confirm(), Some((4242, libc::SIGTERM)));
        assert_eq!(k, Kill::Idle);
        k.still_running(4242, "firefox".into());
        assert_eq!(k.confirm(), Some((4242, libc::SIGKILL)));
    }
}
