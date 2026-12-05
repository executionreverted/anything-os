//! Offscreen shots of the terminal for review, no display needed (GPUI's headless app on wgpu):
//!   OS_TERM_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes term.png (a session with colour output), term-scrolled.png (scrolled back, the bell
//! ringing, a bigger font) and term-empty.png (a fresh prompt). The child is a sleep; the output is
//! fed to the grid directly so the shot is the same on every machine.
use super::*;
use alacritty_terminal::vte::ansi::Processor;
use gpui::{AnyWindowHandle, AppContext, HeadlessAppContext, PlatformTextSystem};
use std::path::Path;

fn text_system() -> Arc<dyn gpui::PlatformTextSystem> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                let n = n.replace([' ', '_'], "");
                (n.starts_with("Inter") || n.starts_with("JetBrainsMono") || n.starts_with("Geist")) && (n.ends_with(".ttf") || n.ends_with(".otf"))
            }) {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(Path::new("/usr/share/fonts"), &mut files);
    let ts: Arc<dyn PlatformTextSystem> = Arc::new(gpui_wgpu::CosmicTextSystem::new(style::sans()));
    let _ = ts.add_fonts(files.iter().filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect());
    ts
}

const PROMPT: &str = "\x1b[1;32mcnr@arch\x1b[0m:\x1b[1;34m~/code/os\x1b[0m$ ";

fn session() -> String {
    let mut s = String::new();
    s += PROMPT;
    s += "git status --short\r\n \x1b[31mM\x1b[0m proto/os-term/src/main.rs\r\n\x1b[32mA \x1b[0m proto/os-term/src/shot.rs\r\n\x1b[31m??\x1b[0m notes.txt\r\n";
    s += PROMPT;
    s += "ls -la\r\ntotal 48\r\n";
    for (k, name) in ["\x1b[1;34m.\x1b[0m", "\x1b[1;34m..\x1b[0m", "\x1b[1;34m.git\x1b[0m", "Cargo.toml", "README", "\x1b[1;32mbuild.sh\x1b[0m", "\x1b[1;34mproto\x1b[0m"].iter().enumerate() {
        s += &format!("drwxr-xr-x  {} cnr cnr  4096 Dec  6 09:{:02} {name}\r\n", 2 + k, 10 + k);
    }
    s += PROMPT;
    s += "cargo test --quiet\r\nrunning 42 tests\r\n..........................................\r\n\x1b[32mtest result: ok.\x1b[0m 42 passed; 0 failed; 0 ignored\r\n";
    s += PROMPT;
    s += "echo https://example.org/docs\r\nhttps://example.org/docs\r\n";
    s += PROMPT;
    s
}

fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, w: f32, h: f32, setup: impl Fn(&mut TermView) + 'static) -> anyhow::Result<()> {
    let args = Args { working_directory: Some(std::env::temp_dir()), command: Some(("sleep".into(), vec!["60".into()])), title: None, class: "os-term".into() };
    let window = cx.open_window(gpui::size(px(w), px(h)), move |window, cx| {
        cx.new(|cx| {
            let mut v = TermView::new(&args, cx);
            v.fit(window);
            setup(&mut v);
            v
        })
    })?;
    let handle: AnyWindowHandle = window.into();
    cx.simulate_window_scale_factor_change(handle, 1.0);
    cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx))?;
    cx.run_until_parked();
    let image = cx.update_window(handle, |_, window, cx| {
        window.draw(cx).clear(cx);
        let image = window.render_to_image();
        window.remove_window();
        image
    })??;
    image.save(out.join(format!("{name}.png")))?;
    Ok(())
}

fn feed(v: &TermView, bytes: &str) {
    let mut parser: Processor = Processor::new();
    parser.advance(&mut *v.term.lock(), bytes.as_bytes());
}

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_TERM_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    shoot(&mut cx, &out, "term", 1000.0, 640.0, |v| {
        v.title = "cnr@arch: ~/code/os".into();
        feed(v, &session());
    })
    .unwrap();
    shoot(&mut cx, &out, "term-scrolled", 1000.0, 640.0, |v| {
        v.title = "cnr@arch: ~/code/os".into();
        for _ in 0..4 {
            feed(v, &session());
        }
        v.term.lock().scroll_display(Scroll::Delta(12));
        v.bell_until = Some(Instant::now() + Duration::from_secs(30));
        v.font_size = 16.0;
        v.cell = None;
    })
    .unwrap();
    shoot(&mut cx, &out, "term-empty", 720.0, 420.0, |v| feed(v, PROMPT)).unwrap();
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
