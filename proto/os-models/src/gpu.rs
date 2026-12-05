//! The machine's accelerator and memory, read from /proc and /sys under a root (the real one is "/";
//! the tests point it at a fake tree), and which Ollama package fits it.
//!
//! - NVIDIA: the proprietary driver's /proc/driver/nvidia/gpus/*/information (model name), VRAM from
//!   `nvidia-smi` when it is there; without the driver, the PCI vendor 0x10de in sysfs.
//! - AMD: amdgpu's sysfs (card*/device/mem_info_vram_total, mem_info_vram_used); a card with little
//!   VRAM (under 2 GiB) is an integrated one sharing system memory.
//! - Intel: the PCI vendor 0x8086 on a display controller.
//! - None of these: CPU only.
//!
//! lspci reads the same sysfs PCI tree, so it is not run.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    pub vendor: Vendor,
    /// "NVIDIA GeForce RTX 4070", "AMD GPU", "Intel GPU".
    pub name: String,
    /// Dedicated memory, bytes (None: unknown).
    pub vram_total: Option<u64>,
    pub vram_used: Option<u64>,
    /// Shares system memory (an integrated GPU).
    pub integrated: bool,
    /// The vendor's compute driver is loaded (nvidia, amdgpu, i915/xe).
    pub driver: bool,
}

impl Gpu {
    pub fn cpu_only() -> Self {
        Gpu { vendor: Vendor::None, name: String::new(), vram_total: None, vram_used: None, integrated: false, driver: false }
    }

    /// Free dedicated memory, when known.
    pub fn vram_free(&self) -> Option<u64> {
        Some(self.vram_total?.saturating_sub(self.vram_used.unwrap_or(0)))
    }

    /// A dedicated GPU Ollama can offload layers to (integrated ones are counted as CPU in the fit).
    pub fn offloads(&self) -> bool {
        matches!(self.vendor, Vendor::Nvidia | Vendor::Amd) && !self.integrated && self.vram_total.is_some_and(|v| v > 0)
    }
}

/// The Arch package that runs Ollama on this machine, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Package {
    Cuda,
    Rocm,
    Vulkan,
    Cpu,
}

impl Package {
    pub const ALL: [Package; 4] = [Package::Cuda, Package::Rocm, Package::Vulkan, Package::Cpu];

    pub fn name(self) -> &'static str {
        match self {
            Package::Cuda => "ollama-cuda",
            Package::Rocm => "ollama-rocm",
            Package::Vulkan => "ollama-vulkan",
            Package::Cpu => "ollama",
        }
    }
}

/// What to install for `gpu`: CUDA for NVIDIA, ROCm for a dedicated AMD card, Vulkan for an
/// integrated AMD or an Intel GPU, plain (CPU) otherwise.
pub fn recommend(gpu: &Gpu) -> Package {
    match gpu.vendor {
        Vendor::Nvidia => Package::Cuda,
        Vendor::Amd if !gpu.integrated => Package::Rocm,
        Vendor::Amd | Vendor::Intel => Package::Vulkan,
        Vendor::None => Package::Cpu,
    }
}

/// Integrated: less than this much dedicated memory (an APU's carve-out).
const IGPU_VRAM: u64 = 2 << 30;

fn trim_num(s: &str) -> Option<u64> {
    s.trim().parse().ok()
}

/// Display controllers on the PCI bus: (vendor id, sysfs device dir).
fn pci_displays(root: &Root) -> Vec<(u32, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(root.path("sys/bus/pci/devices")) else { return Vec::new() };
    let mut out: Vec<(u32, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let d = e.path();
            let hex = |f: &str| std::fs::read_to_string(d.join(f)).ok().and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok());
            let class = hex("class")?;
            (class >> 16 == 0x03).then_some((hex("vendor")?, d))
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// The NVIDIA model name from the proprietary driver's procfs.
fn nvidia_proc_name(root: &Root) -> Option<String> {
    let rd = std::fs::read_dir(root.path("proc/driver/nvidia/gpus")).ok()?;
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    dirs.sort();
    dirs.iter().find_map(|d| {
        let text = std::fs::read_to_string(d.join("information")).ok()?;
        text.lines().find_map(|l| l.strip_prefix("Model:").map(|v| v.trim().to_string()))
    })
}

/// `nvidia-smi --query-gpu=name,memory.total,memory.used --format=csv,noheader,nounits`: the first
/// GPU's (name, total, used) in bytes (the tool reports MiB).
pub fn parse_nvidia_smi(out: &str) -> Option<(String, u64, u64)> {
    let line = out.lines().find(|l| !l.trim().is_empty())?;
    let f: Vec<&str> = line.split(',').map(str::trim).collect();
    let (name, total, used) = (f.first()?, f.get(1)?.parse::<u64>().ok()?, f.get(2)?.parse::<u64>().ok()?);
    Some((name.to_string(), total << 20, used << 20))
}

/// Reads `nvidia-smi` (argv, no shell); None when it is missing or fails.
pub fn nvidia_smi() -> Option<(String, u64, u64)> {
    let out = std::process::Command::new("nvidia-smi").args(["--query-gpu=name,memory.total,memory.used", "--format=csv,noheader,nounits"]).stdin(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| parse_nvidia_smi(&String::from_utf8_lossy(&out.stdout))).flatten()
}

/// amdgpu's VRAM counters on a card: (total, used).
fn amd_vram(dev: &Path) -> Option<(u64, Option<u64>)> {
    let total = trim_num(&std::fs::read_to_string(dev.join("mem_info_vram_total")).ok()?)?;
    Some((total, std::fs::read_to_string(dev.join("mem_info_vram_used")).ok().and_then(|s| trim_num(&s))))
}

fn driver_name(dev: &Path) -> Option<String> {
    std::fs::read_link(dev.join("driver")).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
}

/// The best accelerator on the machine: a dedicated NVIDIA or AMD card first, then an integrated
/// one, else CPU only. `smi` is nvidia-smi's reading (None in tests or without the tool).
pub fn detect(root: &Root, smi: Option<(String, u64, u64)>) -> Gpu {
    let displays = pci_displays(root);
    let mut found: Vec<Gpu> = Vec::new();
    // NVIDIA: the driver's procfs, else the PCI id.
    let nv_name = nvidia_proc_name(root);
    let nv_pci = displays.iter().any(|(v, _)| *v == 0x10de);
    if nv_name.is_some() || nv_pci || smi.is_some() {
        let (name, total, used) = match &smi {
            Some((n, t, u)) => (n.clone(), Some(*t), Some(*u)),
            None => (nv_name.clone().unwrap_or_else(|| "NVIDIA GPU".into()), None, None),
        };
        found.push(Gpu { vendor: Vendor::Nvidia, name, vram_total: total, vram_used: used, integrated: false, driver: nv_name.is_some() || smi.is_some() });
    }
    for (vendor, dev) in &displays {
        match vendor {
            0x1002 => {
                let vram = amd_vram(dev);
                let total = vram.map(|v| v.0);
                found.push(Gpu {
                    vendor: Vendor::Amd,
                    name: "AMD GPU".into(),
                    vram_total: total,
                    vram_used: vram.and_then(|v| v.1),
                    integrated: total.map_or(true, |t| t < IGPU_VRAM),
                    driver: vram.is_some() || driver_name(dev).as_deref() == Some("amdgpu"),
                });
            }
            0x8086 => found.push(Gpu {
                vendor: Vendor::Intel,
                name: "Intel GPU".into(),
                vram_total: None,
                vram_used: None,
                integrated: true,
                driver: matches!(driver_name(dev).as_deref(), Some("i915" | "xe")),
            }),
            _ => {}
        }
    }
    let rank = |g: &Gpu| match (g.vendor, g.integrated) {
        (Vendor::Nvidia, _) => 0,
        (Vendor::Amd, false) => 1,
        (Vendor::Amd, true) => 2,
        (Vendor::Intel, _) => 3,
        (Vendor::None, _) => 4,
    };
    found.sort_by_key(rank);
    found.into_iter().next().unwrap_or_else(Gpu::cpu_only)
}

/// System memory, bytes: (total, available).
pub fn ram(root: &Root) -> (u64, u64) {
    let (mut total, mut avail) = (0, 0);
    for line in root.read("proc/meminfo").unwrap_or_default().lines() {
        let mut it = line.split_whitespace();
        let (Some(k), Some(v)) = (it.next(), it.next().and_then(|v| v.parse::<u64>().ok())) else { continue };
        match k {
            "MemTotal:" => total = v * 1024,
            "MemAvailable:" => avail = v * 1024,
            _ => {}
        }
    }
    (total, avail)
}

/// First-run hook: whether the setup's optional-packages step should offer Ollama (a GPU it can use).
/// TODO(first-run): the onboarding's optional-packages step (not built yet) calls this and offers
/// `recommend(&gpu).name()`; nothing is installed without the user's yes in that step.
#[allow(dead_code)]
pub fn worth_offering(gpu: &Gpu) -> bool {
    gpu.offloads() || (gpu.vendor == Vendor::Amd && gpu.driver)
}

#[cfg(test)]
pub mod fake {
    use super::Root;

    /// A throwaway tree: `files` are (relative path, content).
    pub fn root(name: &str, files: &[(&str, &str)]) -> Root {
        let d = std::env::temp_dir().join(format!("os-models-{name}-{}", std::process::id()));
        if d.starts_with(std::env::temp_dir()) && d.file_name().is_some_and(|n| n.to_string_lossy().starts_with("os-models-")) {
            let _ = std::fs::remove_dir_all(&d);
        }
        for (rel, text) in files {
            let p = d.join(rel);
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

    const DISPLAY: &str = "0x030000\n";

    #[test]
    fn nvidia_from_the_driver_and_smi() {
        let r = root("nv", &[("proc/driver/nvidia/gpus/0000:01:00.0/information", "Model: \t\t NVIDIA GeForce RTX 4070\nIRQ:   140\n"), ("sys/bus/pci/devices/0000:01:00.0/class", DISPLAY), ("sys/bus/pci/devices/0000:01:00.0/vendor", "0x10de\n")]);
        let g = detect(&r, None);
        assert_eq!((g.vendor, g.name.as_str(), g.driver, g.vram_total), (Vendor::Nvidia, "NVIDIA GeForce RTX 4070", true, None));
        assert_eq!(recommend(&g), Package::Cuda);
        let smi = parse_nvidia_smi("NVIDIA GeForce RTX 4070, 12282, 913\n").unwrap();
        assert_eq!(smi, ("NVIDIA GeForce RTX 4070".to_string(), 12282 << 20, 913 << 20));
        let g = detect(&r, Some(smi));
        assert_eq!(g.vram_total, Some(12282 << 20));
        assert!(g.offloads());
        assert_eq!(g.vram_free(), Some((12282 - 913) << 20));
        assert_eq!(parse_nvidia_smi(""), None);
        assert_eq!(parse_nvidia_smi("x, [N/A], 1"), None);
    }

    #[test]
    fn nvidia_without_its_driver_is_still_named_by_pci() {
        let r = root("nv-pci", &[("sys/bus/pci/devices/0000:01:00.0/class", DISPLAY), ("sys/bus/pci/devices/0000:01:00.0/vendor", "0x10de\n")]);
        let g = detect(&r, None);
        assert_eq!((g.vendor, g.driver), (Vendor::Nvidia, false));
        assert_eq!(recommend(&g).name(), "ollama-cuda");
    }

    #[test]
    fn amd_dedicated_and_integrated() {
        let d = "sys/bus/pci/devices/0000:03:00.0";
        let r = root("amd", &[(&format!("{d}/class"), DISPLAY), (&format!("{d}/vendor"), "0x1002\n"), (&format!("{d}/mem_info_vram_total"), "17163091968\n"), (&format!("{d}/mem_info_vram_used"), "1073741824\n")]);
        let g = detect(&r, None);
        assert_eq!((g.vendor, g.integrated, g.vram_total, g.vram_used), (Vendor::Amd, false, Some(17163091968), Some(1 << 30)));
        assert_eq!(recommend(&g), Package::Rocm);
        let r = root("apu", &[(&format!("{d}/class"), DISPLAY), (&format!("{d}/vendor"), "0x1002\n"), (&format!("{d}/mem_info_vram_total"), "536870912\n")]);
        let g = detect(&r, None);
        assert!(g.integrated && !g.offloads());
        assert_eq!(recommend(&g), Package::Vulkan);
        assert!(worth_offering(&g));
    }

    #[test]
    fn a_dedicated_card_wins_over_the_integrated_one() {
        let r = root(
            "hybrid",
            &[
                ("sys/bus/pci/devices/0000:00:02.0/class", DISPLAY),
                ("sys/bus/pci/devices/0000:00:02.0/vendor", "0x8086\n"),
                ("sys/bus/pci/devices/0000:01:00.0/class", "0x030200\n"),
                ("sys/bus/pci/devices/0000:01:00.0/vendor", "0x10de\n"),
                // A network card is not a display controller.
                ("sys/bus/pci/devices/0000:02:00.0/class", "0x020000\n"),
                ("sys/bus/pci/devices/0000:02:00.0/vendor", "0x1002\n"),
            ],
        );
        assert_eq!(detect(&r, None).vendor, Vendor::Nvidia);
    }

    #[test]
    fn intel_and_cpu_only() {
        let r = root("intel", &[("sys/bus/pci/devices/0000:00:02.0/class", DISPLAY), ("sys/bus/pci/devices/0000:00:02.0/vendor", "0x8086\n")]);
        let g = detect(&r, None);
        assert_eq!((g.vendor, g.integrated), (Vendor::Intel, true));
        assert_eq!(recommend(&g), Package::Vulkan);
        assert!(!worth_offering(&g));
        let r = root("cpu", &[("proc/meminfo", "MemTotal:       32768000 kB\nMemFree:  1000 kB\nMemAvailable:   16384000 kB\n")]);
        let g = detect(&r, None);
        assert_eq!(g, Gpu::cpu_only());
        assert_eq!(recommend(&g), Package::Cpu);
        assert_eq!(ram(&r), (32768000 * 1024, 16384000 * 1024));
    }
}
