//! The shell's fonts, loaded explicitly so proofs measure and look like the desktop:
//! Inter (sans) and JetBrains Mono. Without them os-proof still runs on the system fonts and
//! says so in its report.
use gpui::PlatformTextSystem;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DIRS: &[&str] = &["/usr/share/fonts", "/usr/local/share/fonts"];

pub struct Loaded {
    pub text_system: Arc<dyn PlatformTextSystem>,
    /// Font files found per family (0 means the system fallback is used).
    pub sans: usize,
    pub mono: usize,
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if matches!(p.extension().and_then(|x| x.to_str()), Some("ttf" | "otf" | "ttc")) {
            out.push(p);
        }
    }
}

fn family_files(all: &[PathBuf], prefix: &str) -> Vec<PathBuf> {
    all.iter()
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.replace([' ', '_'], "").starts_with(prefix)))
        .cloned()
        .collect()
}

pub fn load() -> Loaded {
    let mut all = Vec::new();
    let mut dirs: Vec<PathBuf> = DIRS.iter().map(PathBuf::from).collect();
    dirs.push(crate::store::home().join(".local/share/fonts"));
    if let Some(extra) = std::env::var_os("OS_PROOF_FONTS") {
        dirs.insert(0, PathBuf::from(extra));
    }
    for d in &dirs {
        walk(d, &mut all);
    }
    let sans = family_files(&all, "Inter");
    let mono = family_files(&all, "JetBrainsMono");
    let text_system: Arc<dyn PlatformTextSystem> = if sans.is_empty() || mono.is_empty() {
        log::warn!("os-proof: Inter or JetBrains Mono not found, using system fonts");
        Arc::new(gpui_wgpu::CosmicTextSystem::new(os_ui::style::sans()))
    } else {
        Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts(os_ui::style::sans()))
    };
    let bytes: Vec<Cow<'static, [u8]>> = sans.iter().chain(&mono).filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect();
    if let Err(e) = text_system.add_fonts(bytes) {
        log::warn!("os-proof: loading fonts failed: {e}");
    }
    Loaded { text_system, sans: sans.len(), mono: mono.len() }
}
