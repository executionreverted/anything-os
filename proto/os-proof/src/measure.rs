//! Text measurement for layout: os-genui's `Measure`, answered with the real fonts through the GPUI
//! text system. Unit tests use `os_genui::FixedMeasure`.
use gpui::{font, px, FontRun, FontWeight, PlatformTextSystem};
use os_genui::{FixedMeasure, Measure};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// Line height relative to the font size; the view sets it explicitly on every line.
pub const LINE: f32 = 1.2;

/// Shapes with the platform text system (cosmic-text with Inter and the mono font loaded).
pub struct GpuiMeasure {
    text_system: Arc<dyn PlatformTextSystem>,
    fonts: RefCell<HashMap<(u16, bool), gpui::FontId>>,
}

impl GpuiMeasure {
    pub fn new(text_system: Arc<dyn PlatformTextSystem>) -> Self {
        Self { text_system, fonts: RefCell::new(HashMap::new()) }
    }

    fn font_id(&self, weight: u16, mono: bool) -> Option<gpui::FontId> {
        if let Some(id) = self.fonts.borrow().get(&(weight, mono)) {
            return Some(*id);
        }
        let mut f = font(if mono { os_ui::style::mono() } else { os_ui::style::sans() });
        f.weight = FontWeight(weight as f32);
        let id = self.text_system.font_id(&f).ok()?;
        self.fonts.borrow_mut().insert((weight, mono), id);
        Some(id)
    }
}

impl Measure for GpuiMeasure {
    fn advance(&self, text: &str, size: f32, weight: u16, mono: bool) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        match self.font_id(weight, mono) {
            Some(font_id) => f32::from(self.text_system.layout_line(text, px(size), &[FontRun { len: text.len(), font_id }]).width),
            None => FixedMeasure::default().advance(text, size, weight, mono),
        }
    }

    fn line_height(&self, size: f32) -> f32 {
        size * LINE
    }
}
