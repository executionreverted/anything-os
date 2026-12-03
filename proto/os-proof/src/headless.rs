//! Offscreen rendering: GPUI's HeadlessAppContext on the test platform, with the wgpu headless
//! renderer (any adapter, including lavapipe on a machine without a GPU) and the shell's fonts.
//! No display, compositor or seat is needed.
use crate::fonts;
use crate::measure::GpuiMeasure;
use crate::page::Page;
use crate::view::PageView;
use gpui::{px, size, AppContext, HeadlessAppContext};
use image::RgbaImage;
use std::sync::Arc;
use std::time::Instant;

pub struct Proofer {
    cx: HeadlessAppContext,
    pub measure: GpuiMeasure,
    pub sans_files: usize,
    pub mono_files: usize,
}

impl Proofer {
    pub fn new() -> Self {
        let loaded = fonts::load();
        let cx = HeadlessAppContext::with_platform(loaded.text_system.clone(), Arc::new(()), gpui_platform::current_headless_renderer);
        Self { cx, measure: GpuiMeasure::new(loaded.text_system), sans_files: loaded.sans, mono_files: loaded.mono }
    }

    /// Renders a page at 1 device pixel per logical pixel. Returns the image and the milliseconds
    /// spent on layout, paint and readback.
    pub fn render(&mut self, page: Page) -> anyhow::Result<(RgbaImage, f64)> {
        let started = Instant::now();
        let window = self.cx.open_window(size(px(page.w), px(page.h)), |_, cx| cx.new(|_| PageView { page }))?;
        let handle = window.into();
        self.cx.simulate_window_scale_factor_change(handle, 1.0);
        let image = self.cx.update_window(handle, |_, window, cx| {
            window.draw(cx).clear(cx);
            let image = window.render_to_image();
            window.remove_window();
            image
        })??;
        self.cx.run_until_parked();
        Ok((image, started.elapsed().as_secs_f64() * 1000.0))
    }
}
