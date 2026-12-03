//! The OS's own (native) tiles: independent of the agent, always alive.
//!   os-clock  : large dot-matrix clock, date and a seconds strip
//!   os-system : CPU, memory and disk, refreshed every second
use crate::canvas::Palette;
use crate::{dotmatrix, i18n, style, Shell};
use gpui::{div, prelude::*, px, AnyElement};
use std::time::Instant;
use sysinfo::{Disks, System};

/// (id, i18n title key, size)
pub const NATIVE: &[(&str, &str, (u32, u32))] = &[("os-clock", "tile_clock", (2, 2)), ("os-system", "tile_system", (2, 1))];

pub struct SysStats {
    sys: System,
    disks: Disks,
    last: Instant,
    pub cpu: f32,
    pub mem_used_gb: f32,
    pub mem_pct: f32,
    pub disk_pct: f32,
}

impl SysStats {
    pub fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        Self { sys, disks: Disks::new_with_refreshed_list(), last: Instant::now(), cpu: 0.0, mem_used_gb: 0.0, mem_pct: 0.0, disk_pct: 0.0 }
    }

    pub fn tick(&mut self) {
        if self.last.elapsed().as_millis() < 1000 {
            return;
        }
        self.last = Instant::now();
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        self.disks.refresh(true);
        self.cpu = self.sys.global_cpu_usage();
        let total = self.sys.total_memory().max(1) as f32;
        let used = self.sys.used_memory() as f32;
        self.mem_used_gb = used / 1_073_741_824.0;
        self.mem_pct = used / total * 100.0;
        // Root (Linux) or the largest disk (Windows).
        let disk = self
            .disks
            .iter()
            .find(|d| d.mount_point() == std::path::Path::new("/"))
            .or_else(|| self.disks.iter().max_by_key(|d| d.total_space()));
        if let Some(d) = disk {
            let total = d.total_space().max(1) as f32;
            self.disk_pct = (total - d.available_space() as f32) / total * 100.0;
        }
    }
}

fn label(text: &str, pal: &Palette) -> gpui::Div {
    div().font_family(style::mono()).text_size(px(11.0)).text_color(pal.muted).child(text.to_string())
}

fn segments(pct: f32, n: usize, warn_at: f32, pal: &Palette) -> gpui::Div {
    let lit = ((pct / 100.0) * n as f32).round() as usize;
    let on = if pct >= warn_at { style::red() } else { pal.dot }; // red: KEY-DATUM
    let off = pal.off;
    div().flex().gap(px(3.0)).children((0..n).map(move |i| div().size(px(5.0)).rounded_full().bg(if i < lit { on } else { off })))
}

/// Native tiles whose content changes every second (the clock's seconds strip, the system stats).
const PER_SECOND: &[&str] = &["os-clock", "os-system"];

impl Shell {
    /// A tile that changes every second is on screen: only then does the desktop redraw every second.
    pub(crate) fn shows_seconds(&self) -> bool {
        let visible = self.visible_tiles();
        PER_SECOND.iter().any(|id| visible.contains(*id))
    }

    pub(crate) fn render_native(&self, id: &str, w: f32, pal: &Palette) -> AnyElement {
        let pal = *pal;
        match id {
            "os-clock" => {
                use chrono::{Datelike, Timelike};
                let now = chrono::Local::now();
                let days = i18n::weekdays_long();
                let months = i18n::months_long();
                let clock = format!("{:02}:{:02}", now.hour(), now.minute());
                let sec = now.second() as usize;
                // 5 characters are ~40.4 dots wide (5-dot glyph + 4 gaps, 1.6 dots between characters); slack for pixel snapping.
                let dot = (w / 43.5).clamp(3.0, 11.0);
                div()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .h_full()
                    .child(dotmatrix::dot_text(&clock, dot, pal.dot, pal.off))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .child(label(days[now.weekday().num_days_from_monday() as usize], &pal))
                                    .child(label(&format!("{:02} {} {}", now.day(), months[now.month0() as usize], now.year()), &pal)),
                            )
                            // Seconds strip: 60 dots, the current second at full ink.
                            .child(div().flex().justify_between().children((0..60).map(move |i| {
                                let color = if i == sec {
                                    pal.fg
                                } else if i < sec {
                                    pal.faint
                                } else {
                                    pal.off
                                };
                                div().size(px(3.0)).rounded_full().bg(color)
                            }))),
                    )
                    .into_any_element()
            }
            "os-system" => {
                let s = &self.sys;
                let col = |name: &str, value: String, pct: f32| {
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(label(name, &pal))
                        .child(if dotmatrix::supports(&value) {
                            dotmatrix::dot_text(&value, 3.6, if pct >= 85.0 { style::red() } else { pal.dot }, pal.off) // red: KEY-DATUM
                        } else {
                            div().text_color(pal.fg).child(value).into_any_element()
                        })
                        .child(segments(pct, 12, 85.0, &pal))
                };
                div()
                    .flex()
                    .gap(px(18.0))
                    .child(col(i18n::t("cpu"), format!("{:.0}%", s.cpu), s.cpu))
                    .child(col(i18n::t("memory"), format!("{:.1}", s.mem_used_gb), s.mem_pct))
                    .child(col(i18n::t("disk"), format!("{:.0}%", s.disk_pct), s.disk_pct))
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }
}
