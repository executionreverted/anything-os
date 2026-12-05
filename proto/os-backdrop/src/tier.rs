//! The adapter probe (design §2.2, D6): a non-CPU adapter means `gpu` (Full), llvmpipe or
//! lavapipe means `cpu` (Lean), and no usable wgpu path means `still`. The result is written to
//! `$XDG_RUNTIME_DIR/os/gfx-tier`, which `os_ui::look` treats as authoritative.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tier {
    Gpu,
    Cpu,
    Still,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Gpu => "gpu",
            Tier::Cpu => "cpu",
            Tier::Still => "still",
        }
    }

    /// Steady-state frame rate while uncovered and idle (§3.6).
    pub fn idle_fps(self, lean_idle_fps: f32) -> f32 {
        match self {
            Tier::Gpu => 30.0,
            Tier::Cpu => lean_idle_fps,
            Tier::Still => 0.0,
        }
    }
}

pub fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from)
}

/// Creates `$XDG_RUNTIME_DIR/os` (before `gfx-tier` and the socket are written).
pub fn os_dir(runtime: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(runtime.join("os"))
}

pub fn write(runtime: &Path, tier: Tier) {
    let path = runtime.join("os").join("gfx-tier");
    if let Err(e) = std::fs::write(&path, format!("{}\n", tier.as_str())) {
        log::warn!("tier: {}: {e}", path.display());
    }
}

/// Picks the adapter for `surface` by `rank`: the GPU os-session chose for the UI (`OS_UI_GPU`,
/// vendor:device in hex), else on a laptop the integrated GPU before a discrete one (a discrete GPU
/// drawing the backdrop never sleeps and every frame crosses PCIe), else any real GPU.
pub fn pick_adapter(instance: &wgpu::Instance, surface: &wgpu::Surface) -> Option<(wgpu::Adapter, Tier)> {
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN | wgpu::Backends::GL));
    for a in &adapters {
        let i = a.get_info();
        log::info!("adapter: {} ({:?}, {:?}, {:04x}:{:04x})", i.name, i.backend, i.device_type, i.vendor, i.device);
    }
    let want = std::env::var("OS_UI_GPU").ok().and_then(|v| parse_gpu(&v));
    let laptop = has_battery(std::path::Path::new("/sys/class/power_supply"));
    let adapter = adapters.into_iter().filter(|a| a.is_surface_supported(surface)).min_by_key(|a| rank(&a.get_info(), want, laptop))?;
    let tier = of(&adapter);
    Some((adapter, tier))
}

/// The tier an adapter gives: a CPU rasteriser is Lean.
pub fn of(adapter: &wgpu::Adapter) -> Tier {
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu { Tier::Cpu } else { Tier::Gpu }
}

/// `OS_UI_GPU`: "8086:46a6" → (0x8086, 0x46a6).
pub fn parse_gpu(v: &str) -> Option<(u32, u32)> {
    let (vendor, device) = v.trim().split_once(':')?;
    Some((u32::from_str_radix(vendor, 16).ok()?, u32::from_str_radix(device, 16).ok()?))
}

/// A system battery (not a mouse's or a headset's): the machine is a laptop.
pub fn has_battery(power_supply: &std::path::Path) -> bool {
    std::fs::read_dir(power_supply).into_iter().flatten().flatten().any(|e| {
        let p = e.path();
        std::fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim() == "Battery")
            && std::fs::read_to_string(p.join("scope")).map_or(true, |s| s.trim() != "Device")
    })
}

/// Adapter preference, lowest first: the UI's GPU (`want`); any real GPU (discrete, integrated, virtual;
/// on a laptop integrated first), then a CPU rasteriser; Vulkan before GL.
pub fn rank(info: &wgpu::AdapterInfo, want: Option<(u32, u32)>, laptop: bool) -> (u8, u8, u8) {
    rank_of(Kind { device_type: info.device_type, vulkan: info.backend == wgpu::Backend::Vulkan, vendor: info.vendor, device: info.device }, want, laptop)
}

/// What `rank` looks at in an adapter.
#[derive(Clone, Copy, Debug)]
pub struct Kind {
    pub device_type: wgpu::DeviceType,
    pub vulkan: bool,
    pub vendor: u32,
    pub device: u32,
}

fn rank_of(info: Kind, want: Option<(u32, u32)>, laptop: bool) -> (u8, u8, u8) {
    let chosen = want.is_some_and(|(v, d)| info.vendor == v && info.device == d && info.device_type != wgpu::DeviceType::Cpu);
    let kind = match info.device_type {
        wgpu::DeviceType::DiscreteGpu if laptop => 1,
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu if laptop => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    };
    (u8::from(!chosen), kind, u8::from(!info.vulkan))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(device_type: wgpu::DeviceType, vendor: u32, device: u32) -> Kind {
        Kind { device_type, vulkan: true, vendor, device }
    }

    #[test]
    fn the_ui_gpu_wins_and_a_laptop_prefers_its_integrated_gpu() {
        let igpu = info(wgpu::DeviceType::IntegratedGpu, 0x8086, 0x46a6);
        let dgpu = info(wgpu::DeviceType::DiscreteGpu, 0x1002, 0x73df);
        let cpu = info(wgpu::DeviceType::Cpu, 0x10005, 0);
        let best = |list: &[&Kind], want, laptop| list.iter().min_by_key(|i| rank_of(***i, want, laptop)).map(|i| i.device).unwrap();
        assert_eq!(best(&[&dgpu, &igpu, &cpu], None, true), 0x46a6, "a laptop: integrated");
        assert_eq!(best(&[&dgpu, &igpu, &cpu], None, false), 0x73df, "a desktop: discrete");
        assert_eq!(best(&[&dgpu, &igpu], Some((0x1002, 0x73df)), true), 0x73df, "os-session's choice wins");
        assert_eq!(best(&[&igpu, &cpu], Some((0x10de, 0x25a2)), true), 0x46a6, "a choice not offered is ignored");
        assert_eq!(parse_gpu("8086:46a6"), Some((0x8086, 0x46a6)));
        assert_eq!(parse_gpu("nonsense"), None);
    }

    #[test]
    fn a_mouse_battery_is_no_laptop() {
        let root = std::env::temp_dir().join(format!("os-backdrop-ps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("hidpp_battery_0")).unwrap();
        std::fs::write(root.join("hidpp_battery_0/type"), "Battery\n").unwrap();
        std::fs::write(root.join("hidpp_battery_0/scope"), "Device\n").unwrap();
        assert!(!has_battery(&root));
        std::fs::create_dir_all(root.join("BAT0")).unwrap();
        std::fs::write(root.join("BAT0/type"), "Battery\n").unwrap();
        assert!(has_battery(&root));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
