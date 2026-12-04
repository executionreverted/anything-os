//! Physical-size rendering on Full (design §3.1): `wp_fractional_scale_v1` reports the output's
//! preferred scale and `wp_viewporter` maps the physical-size buffer onto the logical surface.
//! Lean never binds these; it renders at logical size and lets Hyprland upscale.

use crate::App;
use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::protocols::wp::{
        fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1},
        viewporter::client::{wp_viewport, wp_viewporter},
    },
};
use wayland_client::{globals::GlobalList, protocol::wl_surface, Connection, Proxy, QueueHandle};

/// The surface's viewport, kept alive with its fractional-scale object.
pub struct Scaler {
    viewport: wp_viewport::WpViewport,
    _fractional: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
}

impl Scaler {
    /// None when the compositor lacks either protocol (Full then falls back to integer scale).
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<App>, surface: &wl_surface::WlSurface) -> Option<Self> {
        let manager: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1 =
            globals.bind(qh, 1..=1, NoEvents).ok()?;
        let viewporter: wp_viewporter::WpViewporter = globals.bind(qh, 1..=1, NoEvents).ok()?;
        Some(Self {
            viewport: viewporter.get_viewport(surface, qh, NoEvents),
            _fractional: Some(manager.get_fractional_scale(surface, qh, PreferredScale)),
        })
    }

    /// The viewport alone (no preferred scale): the saver on Lean draws a smaller buffer and lets the
    /// compositor stretch it over the surface. None without wp_viewporter.
    pub fn viewport(globals: &GlobalList, qh: &QueueHandle<App>, surface: &wl_surface::WlSurface) -> Option<Self> {
        let viewporter: wp_viewporter::WpViewporter = globals.bind(qh, 1..=1, NoEvents).ok()?;
        Some(Self { viewport: viewporter.get_viewport(surface, qh, NoEvents), _fractional: None })
    }

    /// The logical size the physical buffer is shown at.
    pub fn set_destination(&self, w: u32, h: u32) {
        self.viewport.set_destination(w as i32, h as i32);
    }
}

/// User data for objects that send no events we use.
struct NoEvents;

impl<I: Proxy> Dispatch2<I, App> for NoEvents {
    fn event(&self, _: &mut App, _: &I, _: I::Event, _: &Connection, _: &QueueHandle<App>) {}
}

/// User data of the fractional-scale object: forwards the preferred scale (in 120ths).
struct PreferredScale;

impl Dispatch2<wp_fractional_scale_v1::WpFractionalScaleV1, App> for PreferredScale {
    fn event(
        &self,
        app: &mut App,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            app.set_scale(scale as f32 / 120.0);
        }
    }
}
