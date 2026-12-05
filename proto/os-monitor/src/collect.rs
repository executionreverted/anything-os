//! The machine's readings, straight from /proc and /sys under a root (the real one is "/"; the tests
//! point it at a fake tree). Every reader returns what it found and nothing on a missing file, so a
//! VM without sensors, a desktop without a battery or a GPU without counters just shows less.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Root(pub PathBuf);

impl Root {
    pub fn system() -> Self {
        Root(PathBuf::from("/"))
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel.trim_start_matches('/'))
    }

    pub fn read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.path(rel)).ok()
    }
}

fn read_at(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn num_at(p: &Path) -> Option<f64> {
    read_at(p)?.parse().ok()
}

/// Jiffies a CPU spent busy and in all, from one /proc/stat line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTimes {
    pub busy: u64,
    pub total: u64,
}

/// The whole machine first, then each core.
pub fn cpu_times(root: &Root) -> Vec<CpuTimes> {
    let Some(text) = root.read("proc/stat") else { return Vec::new() };
    text.lines()
        .filter(|l| l.starts_with("cpu"))
        .map(|l| {
            // user nice system idle iowait irq softirq steal (guest time is already in user).
            let v: Vec<u64> = l.split_whitespace().skip(1).take(8).filter_map(|x| x.parse().ok()).collect();
            let total: u64 = v.iter().sum();
            let idle = v.get(3).copied().unwrap_or(0) + v.get(4).copied().unwrap_or(0);
            CpuTimes { busy: total - idle.min(total), total }
        })
        .collect()
}

/// The busy share between two samples, 0..1.
pub fn usage(a: CpuTimes, b: CpuTimes) -> f32 {
    let dt = b.total.saturating_sub(a.total);
    if dt == 0 {
        return 0.0;
    }
    (b.busy.saturating_sub(a.busy) as f32 / dt as f32).clamp(0.0, 1.0)
}

/// Bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mem {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl Mem {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
}

pub fn mem(root: &Root) -> Mem {
    let mut m = Mem::default();
    for line in root.read("proc/meminfo").unwrap_or_default().lines() {
        let mut it = line.split_whitespace();
        let (Some(key), Some(v)) = (it.next(), it.next().and_then(|v| v.parse::<u64>().ok())) else { continue };
        let v = v * 1024;
        match key {
            "MemTotal:" => m.total = v,
            "MemAvailable:" => m.available = v,
            "SwapTotal:" => m.swap_total = v,
            "SwapFree:" => m.swap_free = v,
            _ => {}
        }
    }
    m
}

/// Byte counters: read / written, or received / sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Io {
    pub a: u64,
    pub b: u64,
}

/// Bytes per second between two counters `secs` apart.
pub fn rate(prev: Io, cur: Io, secs: f64) -> (f64, f64) {
    if secs <= 0.0 {
        return (0.0, 0.0);
    }
    (cur.a.saturating_sub(prev.a) as f64 / secs, cur.b.saturating_sub(prev.b) as f64 / secs)
}

/// A whole disk, not a partition, a loop device or a RAM disk.
pub fn is_whole_disk(name: &str) -> bool {
    let tail_letters = |p: &str| name.strip_prefix(p).is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_lowercase()));
    let nvme = name.strip_prefix("nvme").and_then(|r| r.split_once('n')).is_some_and(|(c, n)| !c.is_empty() && c.chars().all(|x| x.is_ascii_digit()) && !n.is_empty() && n.chars().all(|x| x.is_ascii_digit()));
    let mmc = name.strip_prefix("mmcblk").is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit()));
    tail_letters("sd") || tail_letters("vd") || tail_letters("xvd") || tail_letters("hd") || nvme || mmc
}

/// Bytes read and written by every whole disk (/proc/diskstats counts 512-byte sectors).
pub fn disk_io(root: &Root) -> Io {
    let mut io = Io::default();
    for line in root.read("proc/diskstats").unwrap_or_default().lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 10 || !is_whole_disk(f[2]) {
            continue;
        }
        io.a += f[5].parse::<u64>().unwrap_or(0) * 512;
        io.b += f[9].parse::<u64>().unwrap_or(0) * 512;
    }
    io
}

/// Interfaces that carry the machine's own traffic (not loopback, bridges or container pairs).
pub fn is_real_iface(name: &str) -> bool {
    !(name == "lo" || ["veth", "docker", "br-", "virbr", "vnet"].iter().any(|p| name.starts_with(p)))
}

/// Bytes received and sent.
pub fn net_io(root: &Root) -> Io {
    let mut io = Io::default();
    for line in root.read("proc/net/dev").unwrap_or_default().lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else { continue };
        if !is_real_iface(name.trim()) {
            continue;
        }
        let f: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if f.len() >= 9 {
            io.a += f[0];
            io.b += f[8];
        }
    }
    io
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sensor {
    pub label: String,
    pub celsius: f32,
}

/// Every temperature hwmon reports, as "chip label" (k10temp Tctl, nvme Composite).
pub fn temps(root: &Root) -> Vec<Sensor> {
    let Ok(rd) = std::fs::read_dir(root.path("sys/class/hwmon")) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    dirs.sort();
    let mut out = Vec::new();
    for d in dirs {
        let chip = read_at(&d.join("name")).unwrap_or_else(|| "sensor".into());
        let Ok(files) = std::fs::read_dir(&d) else { continue };
        let mut inputs: Vec<String> = files.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("temp") && n.ends_with("_input")).collect();
        inputs.sort_by_key(|n| n.trim_start_matches("temp").trim_end_matches("_input").parse::<u32>().unwrap_or(0));
        for input in inputs {
            let Some(milli) = num_at(&d.join(&input)) else { continue };
            let c = (milli / 1000.0) as f32;
            if !(1.0..=150.0).contains(&c) {
                continue;
            }
            let label = read_at(&d.join(input.replace("_input", "_label"))).map(|l| format!("{chip} {l}")).unwrap_or_else(|| chip.clone());
            out.push(Sensor { label, celsius: c });
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    /// Draw (discharging) or charge rate.
    pub watts: Option<f32>,
}

pub fn battery(root: &Root) -> Option<Battery> {
    let rd = std::fs::read_dir(root.path("sys/class/power_supply")).ok()?;
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    dirs.sort();
    let d = dirs.into_iter().find(|d| read_at(&d.join("type")).as_deref() == Some("Battery"))?;
    let percent = num_at(&d.join("capacity"))?.clamp(0.0, 100.0) as u8;
    let status = read_at(&d.join("status")).unwrap_or_default();
    let watts = num_at(&d.join("power_now"))
        .map(|uw| uw / 1e6)
        .or_else(|| Some(num_at(&d.join("current_now"))? * num_at(&d.join("voltage_now"))? / 1e12))
        .map(|w| w as f32)
        .filter(|w| *w > 0.0);
    Some(Battery { percent, charging: status == "Charging" || status == "Full", watts })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    pub busy: Option<f32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
}

/// The first GPU that reports a load (amdgpu's gpu_busy_percent; Intel's i915 and NVIDIA's driver
/// export none, so they show no GPU module).
pub fn gpu(root: &Root) -> Option<Gpu> {
    let rd = std::fs::read_dir(root.path("sys/class/drm")).ok()?;
    let mut cards: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("card") && n[4..].chars().all(|c| c.is_ascii_digit())))
        .collect();
    cards.sort();
    cards.into_iter().find_map(|c| {
        let dev = c.join("device");
        let busy = num_at(&dev.join("gpu_busy_percent")).map(|b| (b / 100.0).clamp(0.0, 1.0) as f32);
        let g = Gpu { busy, vram_used: num_at(&dev.join("mem_info_vram_used")).map(|v| v as u64), vram_total: num_at(&dev.join("mem_info_vram_total")).map(|v| v as u64) };
        (g.busy.is_some() || g.vram_used.is_some()).then_some(g)
    })
}

/// "AMD Ryzen 7 7840U w/ Radeon 780M Graphics".
pub fn cpu_name(root: &Root) -> Option<String> {
    root.read("proc/cpuinfo")?.lines().find_map(|l| l.strip_prefix("model name").and_then(|r| r.split_once(':')).map(|(_, v)| v.trim().to_string()))
}

/// The 1-minute load average.
pub fn load(root: &Root) -> Option<f32> {
    root.read("proc/loadavg")?.split_whitespace().next()?.parse().ok()
}

#[cfg(test)]
pub mod fake {
    use super::Root;
    use std::path::PathBuf;

    /// A throwaway tree: `files` are (relative path, content).
    pub fn root(name: &str, files: &[(&str, &str)]) -> Root {
        let d = std::env::temp_dir().join(format!("os-monitor-{name}-{}", std::process::id()));
        if d.starts_with(std::env::temp_dir()) {
            let _ = std::fs::remove_dir_all(&d);
        }
        for (rel, text) in files {
            let p: PathBuf = d.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        std::fs::create_dir_all(&d).unwrap();
        Root(d)
    }
}

#[cfg(test)]
mod tests {
    use super::fake::root;
    use super::*;

    #[test]
    fn cpu_usage_from_two_samples() {
        let a = root("cpu-a", &[("proc/stat", "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0 0 0\ncpu1 50 0 50 400 0 0 0 0 0 0\nintr 1 2\n")]);
        let b = root("cpu-b", &[("proc/stat", "cpu  250 0 150 1000 0 0 0 0 0 0\ncpu0 150 0 100 450 0 0 0 0 0 0\ncpu1 100 0 50 550 0 0 0 0 0 0\n")]);
        let (ta, tb) = (cpu_times(&a), cpu_times(&b));
        assert_eq!(ta.len(), 3);
        assert_eq!(ta[0], CpuTimes { busy: 200, total: 1000 });
        assert!((usage(ta[0], tb[0]) - 0.5).abs() < 1e-6, "200 busy of 400");
        assert!((usage(ta[1], tb[1]) - 0.75).abs() < 1e-6);
        assert!((usage(ta[2], tb[2]) - 0.25).abs() < 1e-6);
        assert_eq!(usage(tb[0], tb[0]), 0.0);
    }

    #[test]
    fn memory_and_swap() {
        let r = root("mem", &[("proc/meminfo", "MemTotal:       16000000 kB\nMemFree:  1000 kB\nMemAvailable:   10000000 kB\nSwapTotal:       8000000 kB\nSwapFree:        7000000 kB\n")]);
        let m = mem(&r);
        assert_eq!(m.used(), 6_000_000 * 1024);
        assert_eq!(m.swap_used(), 1_000_000 * 1024);
    }

    #[test]
    fn disks_count_whole_devices_only() {
        for n in ["sda", "nvme0n1", "vda", "mmcblk0", "sdab"] {
            assert!(is_whole_disk(n), "{n}");
        }
        for n in ["sda1", "nvme0n1p2", "loop0", "ram0", "dm-0", "zram0", "mmcblk0p1", "sr0"] {
            assert!(!is_whole_disk(n), "{n}");
        }
        let r = root(
            "disk",
            &[("proc/diskstats", "   8       0 sda 100 0 2000 0 50 0 4000 0 0 0 0\n   8       1 sda1 100 0 2000 0 50 0 4000 0 0 0 0\n   7       0 loop0 1 0 999 0 0 0 999 0 0 0 0\n 259 0 nvme0n1 1 0 10 0 1 0 20 0 0 0 0\n")],
        );
        assert_eq!(disk_io(&r), Io { a: 2010 * 512, b: 4020 * 512 });
        assert_eq!(rate(Io { a: 0, b: 0 }, Io { a: 3000, b: 1500 }, 1.5), (2000.0, 1000.0));
    }

    #[test]
    fn network_skips_loopback_and_bridges() {
        let r = root(
            "net",
            &[(
                "proc/net/dev",
                "Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    lo: 5000 10 0 0 0 0 0 0 5000 10 0 0 0 0 0 0\n  wlan0: 1000 10 0 0 0 0 0 0 300 5 0 0 0 0 0 0\ndocker0: 777 1 0 0 0 0 0 0 777 1 0 0 0 0 0 0\n   eth0: 24 1 0 0 0 0 0 0 6 1 0 0 0 0 0 0\n",
            )],
        );
        assert_eq!(net_io(&r), Io { a: 1024, b: 306 });
    }

    #[test]
    fn sensors_battery_and_gpu_from_sysfs() {
        let r = root(
            "sys",
            &[
                ("sys/class/hwmon/hwmon0/name", "k10temp\n"),
                ("sys/class/hwmon/hwmon0/temp1_input", "61250\n"),
                ("sys/class/hwmon/hwmon0/temp1_label", "Tctl\n"),
                ("sys/class/hwmon/hwmon1/name", "nvme\n"),
                ("sys/class/hwmon/hwmon1/temp1_input", "38850\n"),
                ("sys/class/hwmon/hwmon1/temp2_input", "-273000\n"),
                ("sys/class/power_supply/AC/type", "Mains\n"),
                ("sys/class/power_supply/BAT0/type", "Battery\n"),
                ("sys/class/power_supply/BAT0/capacity", "83\n"),
                ("sys/class/power_supply/BAT0/status", "Discharging\n"),
                ("sys/class/power_supply/BAT0/power_now", "7450000\n"),
                ("sys/class/drm/card1/device/gpu_busy_percent", "12\n"),
                ("sys/class/drm/card1/device/mem_info_vram_used", "536870912\n"),
                ("sys/class/drm/card1/device/mem_info_vram_total", "2147483648\n"),
                ("sys/class/drm/card1-eDP-1/status", "connected\n"),
                ("proc/cpuinfo", "processor\t: 0\nmodel name\t: AMD Ryzen 7 7840U\n"),
                ("proc/loadavg", "1.25 0.80 0.50 2/900 1234\n"),
            ],
        );
        assert_eq!(temps(&r), vec![Sensor { label: "k10temp Tctl".into(), celsius: 61.25 }, Sensor { label: "nvme".into(), celsius: 38.85 }]);
        assert_eq!(battery(&r), Some(Battery { percent: 83, charging: false, watts: Some(7.45) }));
        let g = gpu(&r).unwrap();
        assert_eq!((g.busy, g.vram_used, g.vram_total), (Some(0.12), Some(512 << 20), Some(2 << 30)));
        assert_eq!(cpu_name(&r).as_deref(), Some("AMD Ryzen 7 7840U"));
        assert_eq!(load(&r), Some(1.25));
    }

    #[test]
    fn missing_files_mean_nothing_to_show() {
        let r = root("empty", &[]);
        assert!(cpu_times(&r).is_empty() && temps(&r).is_empty());
        assert_eq!((battery(&r), gpu(&r), mem(&r)), (None, None, Mem::default()));
    }
}
