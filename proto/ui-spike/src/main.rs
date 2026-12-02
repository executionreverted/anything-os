// gpui-component spike: text input, button, markdown.
use gpui::*;
use gpui_component::{
    button::Button,
    input::{Input, InputState},
    text::TextView,
    v_flex, Root,
};

struct Spike {
    input: Entity<InputState>,
}

impl Render for Spike {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_8()
            .gap_4()
            .child(TextView::markdown(
                "md",
                "# LLM-first OS\nThis is a **markdown** test.\n\n- item 1\n- item 2\n\n`code` and [link](https://example.com)",
            ))
            .child(Input::new(&self.input))
            .child(Button::new("ok").label("Send"))
    }
}

fn main() {
    let app = gpui_platform::application();
    app.run(|cx: &mut App| {
        gpui_component::init(cx);
        cx.open_window(WindowOptions::default(), |window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("What do you want?"));
            let view = cx.new(|_| Spike { input });
            cx.new(|cx| Root::new(view, window, cx))
        })
        .unwrap();
    });
}
