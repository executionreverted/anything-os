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

/// Picks the adapter for `surface` by `rank`.
pub fn pick_adapter(instance: &wgpu::Instance, surface: &wgpu::Surface) -> Option<(wgpu::Adapter, Tier)> {
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN | wgpu::Backends::GL));
    for a in &adapters {
        let i = a.get_info();
        log::info!("adapter: {} ({:?}, {:?})", i.name, i.backend, i.device_type);
    }
    let adapter = adapters.into_iter().filter(|a| a.is_surface_supported(surface)).min_by_key(rank)?;
    let tier = of(&adapter);
    Some((adapter, tier))
}

/// The tier an adapter gives: a CPU rasteriser is Lean.
pub fn of(adapter: &wgpu::Adapter) -> Tier {
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu { Tier::Cpu } else { Tier::Gpu }
}

/// Adapter preference, lowest first: any real GPU (discrete, integrated, virtual), then a CPU
/// rasteriser; Vulkan before GL.
pub fn rank(a: &wgpu::Adapter) -> (u8, u8) {
    let info = a.get_info();
    let kind = match info.device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    };
    (kind, u8::from(info.backend != wgpu::Backend::Vulkan))
}
