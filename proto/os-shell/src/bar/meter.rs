//! The system meter (opt-in, Settings › Appearance › Top bar): processor and memory use as a live
//! dot-matrix readout in the bar, and a dropdown with both, the processor's temperature, the three
//! busiest processes and Open monitor (os-monitor).
//!
//! The readings are os-monitor's own (collect.rs, procs.rs, built in here). One thread reads /proc
//! every 2 s, and only while the key is shown; it sleeps (parked, no timer) while the meter is off.
//! The process list and the sensors are read only while the dropdown is open.
use super::panels::{nothing, settings_row, Rows as PanelRows, HEAD, LABEL_H, ROW, SEP};
use super::ui::{dim, glyph, label, line, rule, segments, t, value, Rows};
use super::Hub;
use crate::topbar::{short, Bar, Module};
use crate::{collect, procs, style};
use gpui::{div, prelude::*, px, AnyElement, Context};
use os_ui::dotmatrix;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

/// A chip with its pins.
///
/// . . # . # . .
/// . # # # # # .
/// # # . . . # #
/// . # . # . # .
/// # # . . . # #
/// . # # # # # .
/// . . # . # . .
pub const CHIP: Rows = [0b0010100, 0b0111110, 0b1100011, 0b0101010, 0b1100011, 0b0111110, 0b0010100];

/// How often the meter reads, at the least.
const EVERY: Duration = Duration::from_secs(2);
/// Processes listed in the dropdown.
const TOP: usize = 3;
/// The readout's dot (the bar glyphs' 2 px dot on a 3 px pitch).
const DOT: f32 = 2.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meter {
    /// 0..1, the whole machine.
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    /// The processor's temperature, °C (read while the dropdown is open).
    pub temp: Option<f32>,
    /// The busiest processes: name and share of one core, percent (while the dropdown is open).
    pub top: Vec<(String, f32)>,
}

impl Meter {
    pub fn cpu_pct(&self) -> u32 {
        (self.cpu * 100.0).round().clamp(0.0, 100.0) as u32
    }

    pub fn mem_pct(&self) -> u32 {
        if self.mem_total == 0 {
            0
        } else {
            ((self.mem_used as f64 / self.mem_total as f64) * 100.0).round().clamp(0.0, 100.0) as u32
        }
    }
}

static SHOWN: AtomicBool = AtomicBool::new(false);
static OPEN: AtomicBool = AtomicBool::new(false);
static THREAD: OnceLock<std::thread::Thread> = OnceLock::new();

/// The bar says whether the key is shown and its dropdown open; the thread wakes when either turns on.
pub fn set_visible(shown: bool, open: bool) {
    let was_shown = SHOWN.swap(shown, Ordering::Relaxed);
    let was_open = OPEN.swap(shown && open, Ordering::Relaxed);
    if (shown && !was_shown) || (open && !was_open) {
        if let Some(th) = THREAD.get() {
            th.unpark();
        }
    }
}

/// The processor's sensor: a CPU driver's first reading, else the hottest one.
pub fn cpu_temp(sensors: &[collect::Sensor]) -> Option<f32> {
    const CPU: [&str; 5] = ["k10temp", "coretemp", "zenpower", "cpu_thermal", "cpu"];
    sensors
        .iter()
        .find(|s| CPU.iter().any(|c| s.label.starts_with(c)))
        .map(|s| s.celsius)
        .or_else(|| sensors.iter().map(|s| s.celsius).fold(None, |m: Option<f32>, c| Some(m.map_or(c, |m| m.max(c)))))
}

/// The busiest user processes (kernel threads have no command line).
pub fn top(mut list: Vec<procs::Proc>, n: usize) -> Vec<(String, f32)> {
    list.retain(|p| !p.cmd.is_empty());
    procs::sort(&mut list, procs::SortKey::Cpu, true);
    list.into_iter().take(n).map(|p| (p.name, p.cpu)).collect()
}

pub fn start(hub: Hub) {
    let th = std::thread::Builder::new().name("bar-meter".into()).spawn(move || {
        let root = collect::Root::system();
        // SAFETY: sysconf with a valid name has no preconditions.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;
        let users = std::collections::HashMap::new();
        let mut prev: Option<collect::CpuTimes> = None;
        let mut sampler = procs::Sampler::default();
        let mut was_open = false;
        loop {
            if !SHOWN.load(Ordering::Relaxed) {
                prev = None;
                sampler = procs::Sampler::default();
                hub.update(|s| s.meter.take().is_some());
                std::thread::park();
                continue;
            }
            let times = collect::cpu_times(&root);
            let Some(now) = times.first().copied() else {
                std::thread::park_timeout(EVERY);
                continue;
            };
            let open = OPEN.load(Ordering::Relaxed);
            let mut m = Meter { cpu: prev.map_or(0.0, |p| collect::usage(p, now)), ..Default::default() };
            let mem = collect::mem(&root);
            (m.mem_used, m.mem_total) = (mem.used(), mem.total);
            if open {
                m.temp = cpu_temp(&collect::temps(&root));
                let mut list = procs::read_all(&root, &users, page);
                sampler.update(&mut list, prev.map_or(0, |p| now.total.saturating_sub(p.total)), times.len().saturating_sub(1).max(1));
                // The first read after opening has nothing to compare with yet.
                if was_open {
                    m.top = top(list, TOP);
                }
            }
            let first = prev.is_none() || (open && !was_open);
            prev = Some(now);
            was_open = open;
            hub.update(|s| std::mem::replace(&mut s.meter, Some(m.clone())) != Some(m));
            // A fresh start reads again soon, so the first figures are real ones.
            std::thread::park_timeout(if first { Duration::from_millis(500) } else { EVERY });
        }
    });
    if let Ok(h) = th {
        let _ = THREAD.set(h.thread().clone());
    }
}

/// "5.2 GB" (one decimal under 100).
fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1e9;
    if g < 100.0 {
        format!("{g:.1} GB")
    } else {
        format!("{g:.0} GB")
    }
}

impl Bar {
    /// The bar key: the chip, then processor and memory use in dot-matrix numerals.
    pub(crate) fn meter_module(&self, m: Option<&Meter>, cx: &mut Context<Self>) -> AnyElement {
        let none = gpui::transparent_black().into();
        let num = |n: Option<u32>| dotmatrix::dot_text(&n.map_or("--".to_string(), |n| n.to_string()), DOT, style::text(), none);
        let tip = m.map_or_else(|| t("meter").to_string(), |m| t("meter_tip").replacen("{}", &m.cpu_pct().to_string(), 1).replacen("{}", &m.mem_pct().to_string(), 1));
        let readout = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .child(num(m.map(Meter::cpu_pct)))
            .child(div().w(px(1.0)).h(px(10.0)).bg(style::edge()))
            .child(num(m.map(Meter::mem_pct)));
        self.module_key(Module::Meter, glyph(CHIP, CHIP, style::text(), dim()).into_any_element(), None, cx)
            .child(readout)
            .tooltip(os_ui::icons::tip(tip))
            .into_any_element()
    }

    pub(super) fn meter_panel(&mut self, m: Option<&Meter>, cx: &mut Context<Self>) -> PanelRows {
        let mut r = PanelRows::new();
        r.add(HEAD, line(label(t("meter"), style::muted()), nothing()));
        let m = m.cloned().unwrap_or_default();
        let bar_row = |pct: u32| div().size_full().px(px(10.0)).flex().items_center().child(segments(20, ((pct as f32 / 5.0).ceil() as usize).min(20), style::text()));
        r.add(ROW, line(value(t("meter_cpu"), style::muted()), value(format!("{}%", m.cpu_pct()), style::text())));
        r.add(20.0, bar_row(m.cpu_pct()));
        r.add(ROW, line(value(t("meter_mem"), style::muted()), value(format!("{} / {}", gb(m.mem_used), gb(m.mem_total)), style::text())));
        r.add(20.0, bar_row(m.mem_pct()));
        if let Some(c) = m.temp {
            r.add(ROW, line(value(t("meter_temp"), style::muted()), value(format!("{c:.0}°"), style::text())));
        }
        r.add(SEP, rule());
        r.add(LABEL_H, line(label(t("meter_top"), style::muted()), nothing()));
        if m.top.is_empty() {
            r.add(ROW, line(value(t("meter_reading"), style::faint()), nothing()));
        }
        for (name, cpu) in &m.top {
            r.add(ROW, line(value(short(name, 30), style::text()), value(format!("{cpu:.0}%"), style::muted())));
        }
        r.add(SEP, rule());
        r.add(ROW, settings_row("meter-open", t("meter_open"), "os-monitor", cx));
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(name: &str, cmd: &str, cpu: f32) -> procs::Proc {
        procs::Proc { pid: cpu as i32 + 2, name: name.into(), cmd: cmd.into(), user: String::new(), ticks: 0, rss: 0, cpu }
    }

    #[test]
    fn percentages() {
        let m = Meter { cpu: 0.234, mem_used: 4_000, mem_total: 16_000, ..Default::default() };
        assert_eq!((m.cpu_pct(), m.mem_pct()), (23, 25));
        assert_eq!(Meter::default().mem_pct(), 0, "no total reads as nothing used");
        assert_eq!(Meter { cpu: 1.7, ..Default::default() }.cpu_pct(), 100);
    }

    #[test]
    fn top_leaves_out_kernel_threads() {
        let list = vec![proc("kworker", "", 90.0), proc("firefox", "/usr/bin/firefox", 40.0), proc("cargo", "cargo build", 70.0), proc("sh", "sh", 1.0), proc("zsh", "zsh", 0.0)];
        assert_eq!(top(list, 3), vec![("cargo".to_string(), 70.0), ("firefox".to_string(), 40.0), ("sh".to_string(), 1.0)]);
    }

    #[test]
    fn processor_sensor_first() {
        let s = |label: &str, celsius: f32| collect::Sensor { label: label.into(), celsius };
        assert_eq!(cpu_temp(&[s("nvme Composite", 61.0), s("k10temp Tctl", 48.0)]), Some(48.0));
        assert_eq!(cpu_temp(&[s("nvme Composite", 61.0), s("acpitz", 40.0)]), Some(61.0));
        assert_eq!(cpu_temp(&[]), None);
    }

    #[test]
    fn sizes() {
        assert_eq!(gb(5_234_000_000), "5.2 GB");
        assert_eq!(gb(128_000_000_000), "128 GB");
    }

    #[test]
    fn chip_fits_seven_bits() {
        assert!(CHIP.iter().all(|r| r & 0x80 == 0));
    }
}
