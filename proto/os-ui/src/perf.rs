//! Performance mode: settings.json `"performance": "turbo" | "balanced"` (default balanced).
//!
//! Turbo is for old machines. What it turns off, and where:
//! - every GPUI surface (look.rs): the tier is Lean (no glass, no blur budget, keyframes instead of vsync
//!   frames) and reduce motion is on (springs and morphs snap, the agent key and the field's parallax
//!   stand still); `Look::turbo` lets a surface drop what Lean alone keeps;
//! - Hyprland (/etc/os/hypr/hyprland.lua reads the same key at every reload): animations, blur and
//!   shadows off, variable frame rate on; Settings and setup reload it after a change;
//! - os-backdrop: the light field draws only when something changes (its still pacing), no idle frames.
//!
//! The setting is only ever written by the user (Settings > Appearance, or the setup step that offers
//! it). `suggest` is the first-run guess the setup step starts on; nothing switches it later.

/// The settings.json key.
pub const KEY: &str = "performance";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Performance {
    #[default]
    Balanced,
    Turbo,
}

impl Performance {
    pub const ALL: [Performance; 2] = [Performance::Balanced, Performance::Turbo];

    pub fn parse(s: &str) -> Option<Performance> {
        match s.trim().to_ascii_lowercase().as_str() {
            "balanced" => Some(Performance::Balanced),
            "turbo" => Some(Performance::Turbo),
            _ => None,
        }
    }

    /// The settings.json value.
    pub fn key(self) -> &'static str {
        match self {
            Performance::Balanced => "balanced",
            Performance::Turbo => "turbo",
        }
    }

    /// The mode in a settings.json document (balanced when absent or unknown).
    pub fn from_settings(v: Option<&serde_json::Value>) -> Performance {
        v.and_then(|s| s.get(KEY)).and_then(|v| v.as_str()).and_then(Performance::parse).unwrap_or_default()
    }
}

/// What the first-run guess looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Machine {
    /// Logical CPUs (0: unknown).
    pub cores: usize,
    /// Total memory in MiB (0: unknown).
    pub ram_mib: u64,
    /// The light field renders in software (os-backdrop found llvmpipe/lavapipe or no GPU path).
    pub software_gl: bool,
    /// The look resolved to Lean (no GPU, or chosen).
    pub lean: bool,
}

/// At most this many logical CPUs is a slow machine.
pub const SLOW_CORES: usize = 2;
/// Less memory than this (4 GiB, minus what firmware and the GPU take) is a slow machine.
pub const SLOW_RAM_MIB: u64 = 3800;

/// Why the machine looks slow (empty: it does not); unknown readings count as fine.
pub fn slow_reasons(m: &Machine) -> Vec<&'static str> {
    let mut why = Vec::new();
    if m.cores > 0 && m.cores <= SLOW_CORES {
        why.push("cores");
    }
    if m.ram_mib > 0 && m.ram_mib < SLOW_RAM_MIB {
        why.push("ram");
    }
    if m.software_gl {
        why.push("software rendering");
    }
    if m.lean {
        why.push("lean");
    }
    why
}

/// The mode first-run setup starts on.
pub fn suggest(m: &Machine) -> Performance {
    if slow_reasons(m).is_empty() {
        Performance::Balanced
    } else {
        Performance::Turbo
    }
}

/// `MemTotal` from /proc/meminfo text, in MiB.
pub fn meminfo_mib(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib / 1024)
}

impl Machine {
    /// Reads this machine (cheap: one file and the cached look).
    pub fn read() -> Machine {
        let look = crate::look::look();
        Machine {
            cores: std::thread::available_parallelism().map_or(0, |n| n.get()),
            ram_mib: std::fs::read_to_string("/proc/meminfo").ok().as_deref().and_then(meminfo_mib).unwrap_or(0),
            software_gl: matches!(look.backdrop, crate::look::Backdrop::Cpu | crate::look::Backdrop::Still),
            // Turbo itself forces Lean: that is not a reading of the hardware.
            lean: look.tier == crate::look::Tier::Lean && !look.turbo,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FAST: Machine = Machine { cores: 8, ram_mib: 16_000, software_gl: false, lean: false };

    #[test]
    fn parse_and_settings() {
        for p in Performance::ALL {
            assert_eq!(Performance::parse(p.key()), Some(p));
        }
        assert_eq!(Performance::parse(" TURBO "), Some(Performance::Turbo));
        assert_eq!(Performance::parse("fast"), None);
        assert_eq!(Performance::from_settings(Some(&json!({"performance": "turbo"}))), Performance::Turbo);
        assert_eq!(Performance::from_settings(Some(&json!({"performance": 1}))), Performance::Balanced);
        assert_eq!(Performance::from_settings(None), Performance::Balanced);
    }

    #[test]
    fn a_fast_machine_stays_balanced() {
        assert_eq!(suggest(&FAST), Performance::Balanced);
        assert!(slow_reasons(&FAST).is_empty());
        // Unknown readings are not evidence.
        assert_eq!(suggest(&Machine::default()), Performance::Balanced);
        // Four cores and 4 GiB is the floor of fine.
        assert_eq!(suggest(&Machine { cores: 4, ram_mib: 3900, ..FAST }), Performance::Balanced);
    }

    #[test]
    fn any_slow_sign_suggests_turbo() {
        for (m, why) in [
            (Machine { cores: 2, ..FAST }, "cores"),
            (Machine { cores: 1, ..FAST }, "cores"),
            (Machine { ram_mib: 2048, ..FAST }, "ram"),
            (Machine { ram_mib: 3700, ..FAST }, "ram"),
            (Machine { software_gl: true, ..FAST }, "software rendering"),
            (Machine { lean: true, ..FAST }, "lean"),
        ] {
            assert_eq!(suggest(&m), Performance::Turbo, "{m:?}");
            assert_eq!(slow_reasons(&m), vec![why]);
        }
        let old = Machine { cores: 2, ram_mib: 2000, software_gl: true, lean: true };
        assert_eq!(slow_reasons(&old).len(), 4);
    }

    #[test]
    fn hyprland_turns_off_what_turbo_promises() {
        let lua = include_str!("../../../image/rootfs/etc/os/hypr/hyprland.lua");
        assert!(lua.contains(&format!("\"{KEY}\"%s*:%s*\"(%a+)\"")), "hyprland.lua reads the same key");
        assert!(lua.contains("return perf == \"turbo\""), "and the same value");
        let start = lua.find("if turbo() then").expect("the turbo block");
        let block = &lua[start..start + lua[start..].find("
end").expect("its end")];
        for want in ["animations = { enabled = false }", "blur = { enabled = false }", "shadow = { enabled = false }", "vfr = true"] {
            assert!(block.contains(want), "turbo block: {want}");
        }
        // It comes after every animation the system defines, and before the user's own file.
        let last_anim = lua.rfind("hl.animation(").unwrap();
        assert!(start > last_anim);
        assert!(start < lua.find("/.config/hypr/user.lua\")").unwrap());
    }

    #[test]
    fn meminfo() {
        let text = "MemTotal:        3915776 kB\nMemFree:          123456 kB\n";
        assert_eq!(meminfo_mib(text), Some(3824));
        assert_eq!(meminfo_mib("MemFree: 1 kB"), None);
        assert_eq!(meminfo_mib("MemTotal: lots kB"), None);
    }
}
