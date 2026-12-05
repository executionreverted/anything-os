//! The OS icon set: one thin line family across every surface (Lucide, ISC license, vendored in
//! `proto/os-ui/assets/icons` with its `LICENSE`). Owner rule: every short text an icon can
//! replace becomes an icon; the text stays as the i18n tooltip / accessible name and for the agent.
//!
//! ```ignore
//! use os_ui::icons::{icon, Icon};
//! div().child(icon(Icon::Folder, 16.0, style::muted()))
//! ```
//!
//! - `icon(Icon, size, color)` returns a GPUI `Svg` element of `size`×`size` logical px, tinted
//!   with `color` (any style token). It is an ordinary element: chain `.flex_none()`, `.mr(..)`.
//! - Sizes: 14 (dense rows, menus), 16 (toolbars, lists), 20 (headers, empty states). Larger sizes
//!   work for hero glyphs (a preview pane's file icon).
//! - The stroke stays ~1.5 logical px at every size: the SVG's stroke width is rewritten per size
//!   (Lucide draws 2 units on a 24 grid, which would be 1.17 px at 14 and 1.67 px at 20).
//! - Monochrome only: the SVG is a mask, so `color` is the only ink. Red follows the ledger
//!   (`docs/design.md` §0.1): a destructive icon is red only while hovered or armed.
//! - Icon-only controls carry their words as a tooltip: `.id(..).tooltip(tip(t("back")))` on the
//!   wrapping element (`tip` renders the OS tooltip chip). A shortcut goes beside the words, fainter:
//!   `tip_keys(t("back"), "ALT ←")`.
//! - Adding an icon: copy the Lucide SVG into `assets/icons/<name>.svg` unchanged and add one line
//!   to the `icons!` table below.
use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{div, prelude::*, px, svg, AnyView, App, Context, Hsla, Render, SharedString, Svg, Window};

use crate::style;

/// Stroke width in logical pixels at every icon size.
pub const STROKE: f32 = 1.5;

macro_rules! icons {
    ($($variant:ident => $file:literal,)*) => {
        /// An icon of the shared set. `name()` is the Lucide file name.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon { $($variant,)* }

        impl Icon {
            pub const ALL: &'static [Icon] = &[$(Icon::$variant,)*];

            /// The Lucide name, also the file name in `assets/icons`.
            pub fn name(self) -> &'static str {
                match self { $(Icon::$variant => $file,)* }
            }

            /// The Lucide SVG as shipped (24×24, stroke 2).
            pub fn source(self) -> &'static str {
                match self { $(Icon::$variant => include_str!(concat!("../assets/icons/", $file, ".svg")),)* }
            }
        }
    };
}

icons! {
    // Files and kinds
    Folder => "folder",
    FolderOpen => "folder-open",
    FolderPlus => "folder-plus",
    FolderTree => "folder-tree",
    FolderInput => "folder-input",
    File => "file",
    FileText => "file-text",
    FilePlus => "file-plus",
    FileCode => "file-code",
    FileArchive => "file-archive",
    FileImage => "file-image",
    FileVideo => "file-play",
    FileAudio => "file-music",
    FileSearch => "file-search",
    Files => "files",
    Image => "image",
    Film => "film",
    Video => "video",
    Music => "music",
    Archive => "archive",
    Code => "code",
    Package => "package",
    ScrollText => "scroll-text",
    // Places
    Home => "house",
    Download => "download",
    Desktop => "monitor",
    Trash => "trash",
    HardDrive => "hard-drive",
    Usb => "usb",
    Disc => "disc",
    Cloud => "cloud",
    Calendar => "calendar",
    // Views and navigation
    Search => "search",
    TextSearch => "text-search",
    Grid => "layout-grid",
    List => "list",
    Sort => "arrow-up-down",
    SortAsc => "arrow-up-narrow-wide",
    SortDesc => "arrow-down-wide-narrow",
    Eye => "eye",
    EyeOff => "eye-off",
    PanelLeft => "panel-left",
    PanelRight => "panel-right",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    ChevronUp => "chevron-up",
    ChevronDown => "chevron-down",
    ArrowLeft => "arrow-left",
    ArrowRight => "arrow-right",
    ArrowUp => "arrow-up",
    ArrowDown => "arrow-down",
    // Actions
    Copy => "copy",
    Cut => "scissors",
    Paste => "clipboard-paste",
    Rename => "pencil",
    Plus => "plus",
    Close => "x",
    Minus => "minus",
    Square => "square",
    Maximize => "maximize-2",
    Check => "check",
    More => "ellipsis",
    Refresh => "refresh-cw",
    Undo => "undo-2",
    Redo => "redo-2",
    Erase => "delete",
    SelectAll => "text-select",
    Restore => "rotate-ccw",
    Pin => "pin",
    PinOff => "pin-off",
    ExternalLink => "external-link",
    Share => "share-2",
    Link => "link",
    Paperclip => "paperclip",
    AppWindow => "app-window",
    Terminal => "terminal",
    Lock => "lock",
    Stop => "circle-stop",
    Loader => "loader-circle",
    // Media
    Play => "play",
    Pause => "pause",
    SkipBack => "skip-back",
    SkipForward => "skip-forward",
    Mic => "mic",
    MicOff => "mic-off",
    VolumeOff => "volume-x",
    VolumeLow => "volume-1",
    // Controls
    CheckSquare => "square-check",
    ToggleLeft => "toggle-left",
    ToggleRight => "toggle-right",
    Sliders => "sliders-horizontal",
    // Status
    Bell => "bell",
    BellOff => "bell-off",
    User => "user",
    Info => "info",
    Alert => "circle-alert",
    Star => "star",
    Clock => "clock",
    Wifi => "wifi",
    Volume => "volume-2",
    Battery => "battery",
    Settings => "settings",
    Keyboard => "keyboard",
    Bluetooth => "bluetooth",
    Languages => "languages",
    Palette => "palette",
    Power => "power",
    LogOut => "log-out",
    RotateCw => "rotate-cw",
    Moon => "moon",
    SunDim => "sun-dim",
    Shield => "shield",
    Database => "database",
    // The agent
    Sparkles => "sparkles",
    Wand => "wand-sparkles",
    Ask => "message-circle-question-mark",
    Bot => "bot",
    // Agent tiles: weather (WMO codes, os-genui weather.rs) and recipe details
    Sun => "sun",
    CloudSun => "cloud-sun",
    CloudFog => "cloud-fog",
    CloudDrizzle => "cloud-drizzle",
    CloudRain => "cloud-rain",
    CloudSnow => "cloud-snow",
    CloudLightning => "cloud-lightning",
    Thermometer => "thermometer",
    Cpu => "cpu",
    MemoryStick => "memory-stick",
    TrendingUp => "trending-up",
    Mail => "mail",
    // Intent workspaces.
    Briefcase => "briefcase",
    Crosshair => "crosshair",
    Gamepad => "gamepad-2",
    // The solid round dot (the dotOS mark, Home's logo): our own drawing in the Lucide frame, not Lucide's.
    Dot => "dot",
    // The image viewer (os-view): zoom, fit, the wallpaper key.
    ZoomIn => "zoom-in",
    ZoomOut => "zoom-out",
    Fit => "scan",
    Wallpaper => "wallpaper",
    // The system monitor (os-monitor): the app, network, load, swap.
    Activity => "activity",
    Network => "network",
    Gauge => "gauge",
    Swap => "arrow-left-right",
    // The storage manager (os-disk): the ring view.
    ChartPie => "chart-pie",
    // The screenshot tool (os-snap): capture modes, annotation tools, OCR, codes, save.
    Camera => "camera",
    Timer => "timer",
    Region => "square-dashed",
    ArrowTool => "arrow-up-right",
    Ellipse => "circle",
    Pen => "pen-line",
    Text => "type",
    Highlight => "highlighter",
    Pixelate => "grid-3x3",
    Crop => "crop",
    Steps => "list-ordered",
    Ocr => "scan-text",
    QrCode => "qr-code",
    Save => "save",
    // The video editor (os-cut): crop, snapping, the title, fades; the in and out marks are our own
    // drawings in the Lucide frame (a bracket and a tick), not Lucide's.
    Magnet => "magnet",
    Blend => "blend",
    MarkIn => "mark-in",
    MarkOut => "mark-out",
    // The editors' tool rails and transports (os-ui kit): select, ripple trim (our own drawing in the
    // Lucide frame: a bracket and the arrow it moves by), the J and L shuttle keys.
    Pointer => "mouse-pointer-2",
    Trim => "trim",
    Rewind => "rewind",
    FastForward => "fast-forward",
}

thread_local! {
    /// SVG bytes per (icon, size in tenths of a px), with the stroke rewritten for that size.
    static CACHE: RefCell<HashMap<(Icon, u32), &'static [u8]>> = RefCell::new(HashMap::new());
}

/// The icon's SVG with a stroke of `STROKE` logical px when drawn at `size` px.
pub fn svg_bytes(icon: Icon, size: f32) -> &'static [u8] {
    let key = (icon, (size * 10.0).round() as u32);
    CACHE.with(|cache| {
        *cache.borrow_mut().entry(key).or_insert_with(|| {
            let width = STROKE * 24.0 / size.max(1.0);
            let text = icon.source().replacen("stroke-width=\"2\"", &format!("stroke-width=\"{width:.3}\""), 1);
            // A handful of (icon, size) pairs per process: leaking keeps the bytes borrowable.
            Box::leak(text.into_bytes().into_boxed_slice())
        })
    })
}

/// The icon as a `size`×`size` element tinted with `color`.
pub fn icon(icon: Icon, size: f32, color: impl Into<Hsla>) -> Svg {
    svg().data(svg_bytes(icon, size)).flex_none().size(px(size)).text_color(color.into())
}

/// The tooltip chip behind an icon-only control: the control's words, mono, sentence case,
/// and its shortcut keys (if any) beside them in a fainter ink.
pub struct Tip {
    text: SharedString,
    keys: Option<SharedString>,
}

impl Render for Tip {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // A long tooltip (a full file name) wraps inside a small window instead of leaving it.
        let max_w = (f32::from(window.viewport_size().width) - 16.0).clamp(120.0, 420.0);
        div()
            .max_w(px(max_w))
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(8.0))
            .bg(style::key())
            .border_1()
            .border_color(style::edge_lit())
            .font_family(style::mono())
            .text_size(px(style::size::LABEL))
            .text_color(style::text())
            .child(div().min_w_0().child(self.text.clone()))
            .children(self.keys.clone().map(|k| div().flex_none().text_color(style::muted()).child(k)))
    }
}

/// A tooltip builder for `.tooltip(..)`: `div().id("back").tooltip(tip(t("back")))`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_window, cx| cx.new(|_| Tip { text: text.clone(), keys: None }).into()
}

/// `tip` with the control's shortcut keys: `tip_keys(t("search"), "CTRL F")`; empty keys show none.
pub fn tip_keys(text: impl Into<SharedString>, keys: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (text, keys) = (text.into(), Some(keys.into()).filter(|k| !k.is_empty()));
    move |_window, cx| cx.new(|_| Tip { text: text.clone(), keys: keys.clone() }).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_a_lucide_line_svg() {
        for &i in Icon::ALL {
            let s = i.source();
            assert!(s.contains("viewBox=\"0 0 24 24\""), "{}", i.name());
            assert!(s.contains("stroke-width=\"2\""), "{}", i.name());
            assert!(s.contains("fill=\"none\""), "{}", i.name());
        }
    }

    #[test]
    fn stroke_is_constant_in_pixels() {
        for size in [14.0, 16.0, 20.0, 48.0] {
            let text = std::str::from_utf8(svg_bytes(Icon::Folder, size)).unwrap();
            let w: f32 = text.split("stroke-width=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
            assert!((w * size / 24.0 - STROKE).abs() < 0.01, "{size}: {w}");
        }
    }

    #[test]
    fn names_are_unique() {
        let mut names: Vec<_> = Icon::ALL.iter().map(|i| i.name()).collect();
        names.sort();
        let n = names.len();
        names.dedup();
        assert_eq!(n, names.len());
    }
}
