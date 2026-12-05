//! os-genui: the generative UI renderer. It turns the agent's component specs (render_ui tiles,
//! later deck slides) into GPUI elements.
//!
//! A host (the shell, os-proof) owns the state the renderer reads (the body box, dot memory,
//! images) and receives what the user does (prompts, context menus). Layout estimation goes through
//! [`Measure`], so it runs without a window in tests.
pub mod action;
pub mod bind;
pub mod cells;
pub mod chart;
pub mod check;
pub mod expr;
pub mod glyph;
pub mod icon;
pub mod image;
pub mod interact;
pub mod layout;
pub mod notice;
pub mod ops;
pub mod palette;
pub mod pattern;
pub mod program;
pub mod render;
pub mod shape;
pub mod text;
pub mod time;
pub mod toss;
pub mod weather;

pub mod apps;
mod cards;
mod lists;
mod motion;
pub mod note;
mod numbers;
mod paint;
mod props;
mod prose;
mod viz;

pub use check::Lint;
pub use image::{ImageCache, ImageState, Look};
pub use interact::{Change, Field, Local};
pub use layout::{estimate, Est, FixedMeasure, Measure};
pub use notice::{notice, Notice};
pub use palette::{cell_state, material_for, plate_for, Material, Palette};
pub use render::{render_spec, Scope, Stage};
pub use text::{sentence, upper, Lang};

use gpui::{AnyElement, Context};
use serde_json::Value;

/// The components of the render_ui catalog (`Markdown` is an alias of `Text`).
pub const COMPONENTS: [&str; 51] = [
    "Stack", "Card", "Heading", "Text", "Badge", "Progress", "List", "KeyValue", "Table", "Divider", "Button", "Metric",
    "Markdown", "Grid", "Chart", "Gauge", "Display", "Image", "Quote", "Code", "Timeline", "Steps", "Callout", "Pattern",
    "Glyph", "Shape", "Sparkline", "Ring", "Heatmap", "Delta", "Countdown", "Agenda", "Calendar", "Rating", "Avatar",
    "NowPlaying", "LinkCard", "Checklist", "Toggle", "Slider", "Segmented", "Input", "Actions", "Skeleton", "Icon",
    "Form", "Records", "Timer", "Keypad", "Cells", "Stepper",
];

/// The components that write the tile's state (state.json) when the user changes them. Each needs a `key`.
pub const INTERACTIVE: [&str; 6] = ["Checklist", "Toggle", "Slider", "Stepper", "Segmented", "Input"];

/// Rendering tier: Lean is the CPU-rendered path (no GPU render node).
pub use os_ui::look::Tier;

/// Context-menu additions an element asks for when it is right-clicked.
pub enum MenuExtra {
    /// The element's own `props.menu` items (agent-defined, JSON).
    Spec(Value),
    /// A list item: the host offers its usual actions for a piece of text (ask about it, copy it).
    Item(String),
}

/// An element's own motion clock, kept by the host per element key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    /// Seconds since the element was first drawn live; it stands still while the clock holds.
    pub age: f32,
    /// The element may move: it is on screen, nothing covers the desktop and the pointer is not on
    /// it. A held clock asks for no frames.
    pub live: bool,
    /// Reduce motion: nothing slides, scrolls or types; a rotation still switches, at once.
    pub reduce: bool,
}

/// What a changed value does (a tile's `motion.update`): roll its digits and flash (the default),
/// flash only, or neither. Bars and rings ease to a new value only with `Roll`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Update {
    #[default]
    Roll,
    Flash,
    None,
}

impl Update {
    pub fn parse(s: &str) -> Self {
        match s {
            "flash" => Update::Flash,
            "none" => Update::None,
            _ => Update::Roll,
        }
    }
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
    /// How far a fresh change of that number has rolled in (0 = the old digits, 1 = the new ones),
    /// from the host's DATA spring. Hosts without motion show the new value at once.
    fn changed_roll(&self, _key: &str) -> f32 {
        1.0
    }
    /// A Button or chip with a `prompt` was pressed in `artifact`; `confirm` is the question to ask
    /// the user before the prompt goes to the agent (a destructive step).
    fn on_prompt(&mut self, artifact: String, prompt: String, confirm: Option<String>, cx: &mut Context<Self>);
    /// The dot glyph of a site (a Keypad key's `site`, an https:// address): seven rows, bit 6 the
    /// leftmost dot. None: the key shows its icon.
    fn site_glyph(&self, _url: &str) -> Option<[u8; 7]> {
        None
    }
    /// A chip with a local step (url, file, copy, refresh) was pressed in `artifact`.
    fn on_local(&mut self, _artifact: String, _step: Local, _cx: &mut Context<Self>) {}
    /// A Button with a `run` was pressed: run the checked argv off the UI thread, then refresh the
    /// artifact's data source. `key` names the button for [`GenuiHost::run_state`]. Hosts that cannot
    /// run anything (os-proof, the contact sheet) ignore it.
    fn on_run(&mut self, _artifact: String, _key: String, _run: action::Run, _cx: &mut Context<Self>) {}
    /// A key with operations (`do`, ops.rs) was pressed in `artifact`: apply them to the tile's state
    /// with the tile's data, save it, then carry out the bridges. `key` names the control for
    /// [`GenuiHost::run_state`] (a failed apply shows on it). Hosts without state ignore it.
    fn on_ops(&mut self, _artifact: String, _key: String, _ops: Vec<ops::Op>, _cx: &mut Context<Self>) {}
    /// A Timer that is running is being drawn: the host redraws once a second while one is.
    fn ticking(&self) {}
    /// The motion clock of element `key` in `artifact` (marquee, rotate, typewriter). None: the host
    /// has no element motion and the element draws its static fallback.
    fn clock(&self, _artifact: &str, _key: &str) -> Option<Clock> {
        None
    }
    /// An element with a live clock wants to be drawn again in `secs` (the host keeps the earliest).
    fn frame_in(&self, _secs: f32) {}
    /// The pointer entered or left element `key`: its clock holds while the pointer is on it.
    fn on_hover(&mut self, _key: String, _hovered: bool, _cx: &mut Context<Self>) {}
    /// The state of the button `key`'s last run.
    fn run_state(&self, _key: &str) -> RunState {
        RunState::Idle
    }
    /// A list item was clicked in the focus view.
    fn on_item(&mut self, text: String, cx: &mut Context<Self>);
    /// The artifact's state (state.json: what the user set with its interactive components, by `key`).
    fn state(&self, _artifact: &str) -> Option<&Value> {
        None
    }
    /// The user changed an interactive element: keep the value (save it when `commit`), and tell the
    /// agent when the change carries a sentence for it.
    fn on_change(&mut self, _change: Change, _cx: &mut Context<Self>) {}
    /// Is an uncommitted change (a drag in progress) pending for this element?
    fn draft(&self, _artifact: &str, _key: &str) -> bool {
        false
    }
    /// A link (LinkCard) was pressed: open it the way the host opens agent links.
    fn on_url(&mut self, _artifact: String, _url: String, _cx: &mut Context<Self>) {}
    /// An editable single-line field for an Input element. Hosts without a keyboard (os-proof, the
    /// contact sheet) return None and the field is drawn read-only.
    fn text_input(&self, _field: Field, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
    /// Is a note's editor open (a Markdown Input shows its source while the user edits it, the rendered
    /// text otherwise)? Hosts without a keyboard never edit.
    fn field_editing(&self, _artifact: &str, _key: &str) -> bool {
        false
    }
    /// The rendered note was clicked: open its editor and give it the keyboard.
    fn edit_field(&mut self, _artifact: String, _key: String, _cx: &mut Context<Self>) {}
    /// The scroll position of a scrolling element (a note's rendered text), kept by the host across
    /// frames; None draws it from the top, without scrolling.
    fn scroll_handle(&self, _key: &str) -> Option<gpui::ScrollHandle> {
        None
    }
    /// An element was right-clicked; the host merges these into its context menu.
    fn on_menu(&mut self, menu: MenuExtra);
    /// Resolves an Image `src` for an artifact, in a look (see [`ImageCache::get_look`]).
    fn image_path(&self, artifact: &str, src: &str, look: Look) -> ImageState;
    /// A runtime finding while rendering (unknown type, dots fallback, image failure...).
    fn lint(&self, lint: Lint);
    fn tier(&self) -> Tier;
}
