//! os-ui: the shared look of the LLM-first OS. Every core app (shell, terminal, files, settings)
//! uses these colors, materials, springs, fonts and the dot-matrix glyphs so they read as one system.
pub mod chrome;
pub mod dither;
pub mod dotmatrix;
pub mod edit;
pub mod fit;
#[cfg(target_os = "linux")]
pub mod fswatch;
pub mod icons;
pub mod input;
pub mod look;
pub mod md;
pub mod mascot;
pub mod motion;
pub mod perf;
pub mod plates;
pub mod style;
pub mod textmenu;
pub mod turns;
