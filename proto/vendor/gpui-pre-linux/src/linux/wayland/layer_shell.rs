// PATCHED: `layer_size_request` and `layer_configured_size` are added; see the top of window.rs.
pub use gpui::layer_shell::*;

use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};

pub(crate) fn wayland_layer(layer: Layer) -> zwlr_layer_shell_v1::Layer {
    match layer {
        Layer::Background => zwlr_layer_shell_v1::Layer::Background,
        Layer::Bottom => zwlr_layer_shell_v1::Layer::Bottom,
        Layer::Top => zwlr_layer_shell_v1::Layer::Top,
        Layer::Overlay => zwlr_layer_shell_v1::Layer::Overlay,
    }
}

pub(crate) fn wayland_anchor(anchor: Anchor) -> zwlr_layer_surface_v1::Anchor {
    zwlr_layer_surface_v1::Anchor::from_bits_truncate(anchor.bits())
}

/// The size to request for a layer surface: 0 on an axis anchored to both of its edges, so the
/// compositor stretches the surface across the output and keeps it stretched when the output's
/// mode changes (it sends the new size in a configure). Other axes request the given size.
pub(crate) fn layer_size_request(anchor: Anchor, width: u32, height: u32) -> (u32, u32) {
    let stretched = |edges: Anchor| anchor.contains(edges);
    (
        if stretched(Anchor::LEFT | Anchor::RIGHT) { 0 } else { width },
        if stretched(Anchor::TOP | Anchor::BOTTOM) { 0 } else { height },
    )
}

/// The size a layer surface takes from a configure: a 0 axis means the client picks, so it keeps
/// its current size on that axis.
pub(crate) fn layer_configured_size(
    width: u32,
    height: u32,
    current: gpui::Size<gpui::Pixels>,
) -> gpui::Size<gpui::Pixels> {
    gpui::size(
        if width == 0 { current.width } else { gpui::px(width as f32) },
        if height == 0 { current.height } else { gpui::px(height as f32) },
    )
}

pub(crate) fn wayland_keyboard_interactivity(
    value: KeyboardInteractivity,
) -> zwlr_layer_surface_v1::KeyboardInteractivity {
    match value {
        KeyboardInteractivity::None => zwlr_layer_surface_v1::KeyboardInteractivity::None,
        KeyboardInteractivity::Exclusive => zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive,
        KeyboardInteractivity::OnDemand => zwlr_layer_surface_v1::KeyboardInteractivity::OnDemand,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{px, size};

    #[test]
    fn axes_anchored_to_both_edges_are_stretched() {
        let all = Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT;
        assert_eq!(layer_size_request(all, 1024, 768), (0, 0));
        let bar = Anchor::TOP | Anchor::LEFT | Anchor::RIGHT;
        assert_eq!(layer_size_request(bar, 1024, 40), (0, 40));
        let rail = Anchor::TOP | Anchor::BOTTOM | Anchor::RIGHT;
        assert_eq!(layer_size_request(rail, 56, 768), (56, 0));
        let corner = Anchor::TOP | Anchor::RIGHT;
        assert_eq!(layer_size_request(corner, 20, 20), (20, 20));
        assert_eq!(layer_size_request(Anchor::empty(), 300, 200), (300, 200));
    }

    #[test]
    fn a_zero_configure_axis_keeps_the_current_size() {
        let current = size(px(1024.0), px(40.0));
        assert_eq!(layer_configured_size(1920, 40, current), size(px(1920.0), px(40.0)));
        assert_eq!(layer_configured_size(1920, 0, current), size(px(1920.0), px(40.0)));
        assert_eq!(layer_configured_size(0, 0, current), current);
    }
}
