// Phase 0 GPUI test: does the window open, which GPU is used, how many fps?
use gpui::{
    div, prelude::*, px, rgb, size, App, Application, Bounds, Context, Window, WindowBounds,
    WindowOptions,
};
use std::time::Instant;

struct Shell {
    start: Instant,
    frames: u32,
    window_start: Instant,
    fps: f32,
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // Frame counter: log the fps every second.
        self.frames += 1;
        let elapsed = self.window_start.elapsed().as_secs_f32();
        if elapsed >= 1.0 {
            self.fps = self.frames as f32 / elapsed;
            log::info!("fps: {:.1}", self.fps);
            self.frames = 0;
            self.window_start = Instant::now();
        }
        // Redraw continuously: to measure animation smoothness.
        window.request_animation_frame();

        // "Breathing" status orb.
        let t = self.start.elapsed().as_secs_f32();
        let d = 56.0 + 10.0 * (t * 2.0).sin();

        div()
            .size_full()
            .bg(rgb(0x120a1c))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_6()
            .child(div().size(px(d)).rounded_full().bg(rgb(0xff6a00)))
            .child(
                div()
                    .text_xl()
                    .text_color(rgb(0xf5e6ff))
                    .child("LLM-first OS · GPUI test"),
            )
            .child(
                div()
                    .px_4()
                    .py_2()
                    .rounded_lg()
                    .bg(rgb(0x2a1840))
                    .text_color(rgb(0xb9a3d6))
                    .child(format!("{:.0} fps", self.fps)),
            )
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(720.0), px(480.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|_| Shell {
                    start: Instant::now(),
                    frames: 0,
                    window_start: Instant::now(),
                    fps: 0.0,
                })
            },
        )
        .unwrap();
        cx.activate(true);
    });
}
