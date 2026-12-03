//! os-genui: the generative UI renderer. It turns the agent's component specs (render_ui tiles,
//! later deck slides) into GPUI elements.
//!
//! A host (the shell, os-proof) owns the state the renderer reads (the body box, dot memory,
//! images) and receives what the user does (prompts, context menus). Layout estimation goes through
//! [`Measure`], so it runs without a window in tests.
pub mod action;
pub mod bind;
pub mod chart;
pub mod check;
pub mod glyph;
pub mod image;
pub mod layout;
pub mod palette;
pub mod pattern;
pub mod render;
pub mod shape;
pub mod text;

mod lists;
mod numbers;
mod paint;
mod props;
mod prose;

pub use check::Lint;
pub use image::{ImageCache, ImageState, Look};
pub use layout::{estimate, Est, FixedMeasure, Measure};
pub use palette::{material_for, Material, Palette};
pub use render::{render_spec, Scope};
pub use text::{upper, Lang};

use gpui::Context;
use serde_json::Value;

/// The 26 components of the render_ui catalog (`Markdown` is an alias of `Text`).
pub const COMPONENTS: [&str; 26] = [
    "Stack", "Card", "Heading", "Text", "Badge", "Progress", "List", "KeyValue", "Table", "Divider", "Button", "Metric",
    "Markdown", "Grid", "Chart", "Gauge", "Display", "Image", "Quote", "Code", "Timeline", "Steps", "Callout", "Pattern",
    "Glyph", "Shape",
];

/// Rendering tier: Lean is the CPU-rendered path (no GPU render node).
pub use os_ui::look::Tier;

/// Context-menu additions an element asks for when it is right-clicked.
pub enum MenuExtra {
    /// The element's own `props.menu` items (agent-defined, JSON).
    Spec(Value),
    /// A list item: the host offers its usual actions for a piece of text (ask about it, copy it).
    Item(String),
}

/// Where a Button's direct action (`run`) stands, as its key shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum RunState {
    #[default]
    Idle,
    /// Running (the key stays down).
    Pending,
    /// Failed or refused; the key shows the NEEDS-YOU red for a few seconds.
    Failed(String),
}

/// What a renderer host provides. All methods are cheap: they run while a frame is built.
pub trait GenuiHost: Sized + 'static {
    /// The box (width, height in px) the element being rendered may fill.
    fn body(&self) -> (f32, f32);
    fn set_body(&self, body: (f32, f32));
    /// The previous value of a dot-matrix number while its change is still fresh, else None.
    fn changed_prev(&self, key: &str, value: &str) -> Option<String>;
    /// A Button with a `prompt` was pressed.
    fn on_prompt(&mut self, prompt: String, cx: &mut Context<Self>);
    /// A Button with a `run` was pressed: run the checked argv off the UI thread, then refresh the
    /// artifact's data source. `key` names the button for [`GenuiHost::run_state`]. Hosts that cannot
    /// run anything (os-proof, the contact sheet) ignore it.
    fn on_run(&mut self, _artifact: String, _key: String, _run: action::Run, _cx: &mut Context<Self>) {}
    /// The state of the button `key`'s last run.
    fn run_state(&self, _key: &str) -> RunState {
        RunState::Idle
    }
    /// A list item was clicked in the focus view.
    fn on_item(&mut self, text: String, cx: &mut Context<Self>);
    /// An element was right-clicked; the host merges these into its context menu.
    fn on_menu(&mut self, menu: MenuExtra);
    /// Resolves an Image `src` for an artifact, in a look (see [`ImageCache::get_look`]).
    fn image_path(&self, artifact: &str, src: &str, look: Look) -> ImageState;
    /// A runtime finding while rendering (unknown type, dots fallback, image failure...).
    fn lint(&self, lint: Lint);
    fn tier(&self) -> Tier;
}
