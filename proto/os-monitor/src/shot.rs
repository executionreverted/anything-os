//! Offscreen shots of the monitor for review, no display needed (GPUI's headless app on wgpu):
//!   OS_MONITOR_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes monitor.png (a busy laptop) and monitor-end.png (the end confirm). The readings are made
//! up so the shot is the same on every machine.
use super::*;
use gpui::{size, AnyWindowHandle, AppContext, HeadlessAppContext, PlatformTextSystem};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn text_system() -> Arc<dyn PlatformTextSystem> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                let n = n.replace([' ', '_'], "");
                (n.starts_with("Inter") || n.starts_with("JetBrainsMono") || n.starts_with("Geist")) && (n.ends_with(".ttf") || n.ends_with(".otf"))
            }) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(Path::new("/usr/share/fonts"), &mut files);
    let ts: Arc<dyn PlatformTextSystem> = Arc::new(gpui_wgpu::CosmicTextSystem::new(style::sans()));
    let _ = ts.add_fonts(files.iter().filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect());
    ts
}

fn stage(m: &mut Monitor) {
    let wave = |i: usize, k: f32| ((i as f32 * k).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
    m.cpu_name = "AMD Ryzen 7 7840U w/ Radeon 780M Graphics".into();
    m.cpu = vec![0.46, 0.92, 0.31, 0.58, 0.97, 0.22, 0.40, 0.66, 0.18, 0.51, 0.35, 0.74, 0.29, 0.44, 0.61, 0.12, 0.38];
    m.cpu_hist = (0..HISTORY).map(|i| 0.2 + 0.5 * wave(i, 0.23)).collect();
    m.mem = Mem { total: 32 << 30, available: 11 << 30, swap_total: 8 << 30, swap_free: 7 << 30 };
    m.disk = (48.0e6, 3.2e6);
    m.disk_hist = (0..HISTORY).map(|i| 4.0e6 + 50.0e6 * wave(i, 0.4) as f64).collect();
    m.net = (2.4e6, 180.0e3);
    m.net_hist = (0..HISTORY).map(|i| 1.0e5 + 3.0e6 * wave(i, 0.17) as f64).collect();
    m.temps = vec![
        Sensor { label: "k10temp Tctl".into(), celsius: 88.0 },
        Sensor { label: "amdgpu edge".into(), celsius: 61.0 },
        Sensor { label: "nvme Composite".into(), celsius: 44.9 },
        Sensor { label: "acpitz".into(), celsius: 52.0 },
    ];
    m.battery = Some(Battery { percent: 64, charging: false, watts: Some(18.4) });
    m.gpu = Some(Gpu { busy: Some(0.37), vram_used: Some(1_300 << 20), vram_total: Some(4 << 30) });
    m.load = Some(3.42);
    let p = |pid: i32, name: &str, user: &str, cpu: f32, mb: u64| Proc { pid, name: name.into(), cmd: format!("/usr/bin/{name}"), user: user.into(), ticks: 0, rss: mb << 20, cpu };
    m.procs = vec![
        p(4242, "firefox", "cnr", 96.4, 2210),
        p(5120, "Isolated Web Co", "cnr", 41.0, 860),
        p(3011, "os-shell", "cnr", 6.2, 310),
        p(2950, "Hyprland", "cnr", 4.8, 240),
        p(6610, "cargo", "cnr", 3.9, 120),
        p(6702, "rustc", "cnr", 2.2, 1480),
        p(3320, "os-term", "cnr", 1.1, 90),
        p(812, "pipewire", "cnr", 0.8, 28),
        p(640, "NetworkManager", "root", 0.3, 22),
        p(1, "systemd", "root", 0.0, 14),
    ];
    procs::sort(&mut m.procs, SortKey::Cpu, true);
    m.selected = Some(4242);
}

fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, setup: impl Fn(&mut Monitor) + 'static) -> anyhow::Result<()> {
    let window = cx.open_window(size(px(1180.0), px(800.0)), |window, cx| {
        cx.new(|cx| {
            let mut m = Monitor::new(collect::fake::root("shot", &[]), window, cx);
            setup(&mut m);
            m
        })
    })?;
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))?;
    cx.run_until_parked();
    let image = cx.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let image = window.render_to_image();
        window.remove_window();
        image
    })??;
    image.save(out.join(format!("{name}.png")))?;
    Ok(())
}

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_MONITOR_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    shoot(&mut cx, &out, "monitor", stage).unwrap();
    shoot(&mut cx, &out, "monitor-end", |m| {
        stage(m);
        m.kill = Kill::Asking { pid: 4242, name: "firefox".into(), force: false };
    })
    .unwrap();
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
