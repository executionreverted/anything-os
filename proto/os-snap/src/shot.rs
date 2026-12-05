//! Offscreen shots of os-snap for review, no display needed (GPUI's headless app on wgpu):
//!   OS_SNAP_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes snap-annotate.png, snap-panel.png, snap-crop.png, snap-ask.png, snap-launcher.png,
//! snap-pin.png, snap-control.png, and snap-export.png (the saved file itself).
use super::*;
use crate::editor::{Editor, Found, Tool};
use crate::model::{Ink, Item, Px, Shape};
use gpui::{size, AnyWindowHandle, AppContext, Context, HeadlessAppContext, PlatformTextSystem, Window};
use std::borrow::Cow;
use std::path::Path;

fn text_system() -> Arc<dyn PlatformTextSystem> {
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
    walk(&fsops::home().join(".local/share/fonts"), &mut files);
    let ts: Arc<dyn PlatformTextSystem> = Arc::new(gpui_wgpu::CosmicTextSystem::new(os_ui::style::sans()));
    let _ = ts.add_fonts(files.iter().filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect());
    ts
}

/// A made-up screenshot: a settings window with a sidebar, rows of text and a code block.
fn screenshot(w: u32, h: u32) -> Vec<u8> {
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}">
<rect width="{w}" height="{h}" fill="#2b2d31"/>
<rect x="80" y="60" width="{ww}" height="{wh}" rx="12" fill="#f4f2ec"/>
<rect x="80" y="60" width="220" height="{wh}" rx="12" fill="#e7e4dc"/>
<text x="110" y="120" font-family="sans-serif" font-size="22" font-weight="600" fill="#151513">Settings</text>
<text x="110" y="170" font-family="sans-serif" font-size="16" fill="#151513">Network</text>
<text x="110" y="205" font-family="sans-serif" font-size="16" fill="#151513">Bluetooth</text>
<text x="110" y="240" font-family="sans-serif" font-size="16" fill="#151513">Display</text>
<text x="340" y="120" font-family="sans-serif" font-size="22" font-weight="600" fill="#151513">Wi-Fi</text>
<text x="340" y="170" font-family="sans-serif" font-size="16" fill="#151513">Home network   Connected</text>
<text x="340" y="205" font-family="sans-serif" font-size="16" fill="#151513">Password   hunter2-correct-horse</text>
<text x="340" y="240" font-family="sans-serif" font-size="16" fill="#151513">Share with a QR code</text>
<rect x="340" y="270" width="150" height="150" fill="#ffffff" stroke="#151513" stroke-width="2"/>
<g fill="#151513"><rect x="352" y="282" width="36" height="36"/><rect x="442" y="282" width="36" height="36"/><rect x="352" y="372" width="36" height="36"/>
<rect x="400" y="300" width="12" height="12"/><rect x="418" y="330" width="12" height="12"/><rect x="400" y="360" width="12" height="12"/><rect x="430" y="384" width="12" height="12"/></g>
<rect x="540" y="290" width="{bw}" height="44" rx="10" fill="#ff6a2b"/>
<text x="560" y="318" font-family="sans-serif" font-size="16" font-weight="600" fill="#151513">Save changes</text>
</svg>"##,
        ww = w - 160,
        wh = h - 120,
        bw = 150
    );
    let mut opt = resvg::usvg::Options::default();
    opt.fontdb = crate::render::fonts();
    let tree = resvg::usvg::Tree::from_str(&svg, &opt).unwrap();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).unwrap();
    resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    pixmap.take()
}

const W: u32 = 1280;
const H: u32 = 720;

fn item(shape: Shape, ink: Ink) -> Item {
    Item { shape, ink, width: crate::model::stroke_for(W, H) }
}

fn annotate(e: &mut Editor) {
    e.hist.push(item(Shape::Rect { a: (330.0, 185.0), b: (640.0, 215.0) }, Ink::Alert));
    e.hist.push(item(Shape::Pixelate { a: (420.0, 188.0), b: (636.0, 212.0) }, Ink::Ink));
    e.hist.push(item(Shape::Arrow { from: (860.0, 420.0), to: (700.0, 318.0) }, Ink::Action));
    e.hist.push(item(Shape::Text { at: (800.0, 430.0), text: "Click here when done".into() }, Ink::Action));
    e.hist.push(item(Shape::Step { at: (318.0, 164.0), n: 1 }, Ink::Agent));
    e.hist.push(item(Shape::Step { at: (318.0, 234.0), n: 2 }, Ink::Agent));
    e.hist.push(item(Shape::Highlight { a: (336.0, 154.0), b: (580.0, 178.0) }, Ink::Action));
    e.hist.push(item(Shape::Ellipse { a: (330.0, 262.0), b: (500.0, 428.0) }, Ink::Agent));
    e.hist.push(item(Shape::Pen { points: vec![(120.0, 260.0), (150.0, 275.0), (190.0, 268.0), (230.0, 285.0), (260.0, 270.0)] }, Ink::Alert));
}

fn shoot<V: Render + 'static>(cx: &mut HeadlessAppContext, out: &Path, name: &str, w: f32, h: f32, build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static) -> anyhow::Result<()> {
    let window = cx.open_window(size(px(w), px(h)), move |window, cx| cx.new(|cx| build(window, cx)))?;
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
    cx.run_until_parked();
    image.save(out.join(format!("{name}.png")))?;
    Ok(())
}

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_SNAP_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    let shot = screenshot(W, H);
    let (ew, eh) = editor_size(W, H);
    let path = PathBuf::from("/home/u/Pictures/Screenshots/Screenshot_2026-12-05_10-12-40.png");

    let (s, p) = (shot.clone(), path.clone());
    shoot(&mut cx, &out, "snap-annotate", ew, eh, move |window, cx| {
        let mut e = Editor::new(Some(p), s, W, H, window, cx);
        annotate(&mut e);
        e.tool = Tool::Arrow;
        e
    })
    .unwrap();

    let (s, p) = (shot.clone(), path.clone());
    shoot(&mut cx, &out, "snap-panel", ew, eh, move |window, cx| {
        let mut e = Editor::new(Some(p), s, W, H, window, cx);
        annotate(&mut e);
        e.tool = Tool::Ocr;
        e.show_text("Wi-Fi\n\nHome network   Connected\nShare with a QR code\nSave changes", cx);
        e.codes = Some(Found::Done(vec![
            crate::qr::Code { kind: "QR-Code".into(), data: "https://dotos.example/join?net=home".into() },
            crate::qr::Code { kind: "EAN-13".into(), data: "5901234123457".into() },
        ]));
        e.confirm = Some("https://dotos.example/join?net=home".into());
        e
    })
    .unwrap();

    let (s, p) = (shot.clone(), path.clone());
    shoot(&mut cx, &out, "snap-crop", ew, eh, move |window, cx| {
        let mut e = Editor::new(Some(p), s, W, H, window, cx);
        annotate(&mut e);
        e.hist.change(|d| d.crop = Some(Px::new(300, 80, 640, 380)));
        e.tool = Tool::Crop;
        e.crop_draft = Some(Px::new(330, 100, 360, 200));
        e
    })
    .unwrap();

    let (s, p) = (shot.clone(), path.clone());
    shoot(&mut cx, &out, "snap-ask", ew, eh, move |window, cx| {
        let mut e = Editor::new(Some(p), s, W, H, window, cx);
        annotate(&mut e);
        e.begin_ask(window, cx);
        e
    })
    .unwrap();

    shoot(&mut cx, &out, "snap-launcher", launcher::W, launcher::H, |_w, cx| launcher::Launcher::new(cx)).unwrap();

    let s = shot.clone();
    let (pw, ph) = pin::size_for(W, H);
    shoot(&mut cx, &out, "snap-pin", pw, ph, move |_w, cx| {
        let mut bgra = s;
        for p in bgra.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        let img = image::RgbaImage::from_raw(W, H, bgra).unwrap();
        pin::Pin::new(Arc::new(RenderImage::new(vec![image::Frame::new(img)])), cx)
    })
    .unwrap();

    shoot(&mut cx, &out, "snap-control", control::W, control::H, |window, cx| control::Control::new(window, cx)).unwrap();

    // The saved file itself.
    let mut h = crate::model::History::new();
    h.push(item(Shape::Rect { a: (330.0, 185.0), b: (640.0, 215.0) }, Ink::Alert));
    h.push(item(Shape::Pixelate { a: (420.0, 188.0), b: (636.0, 212.0) }, Ink::Ink));
    h.push(item(Shape::Arrow { from: (860.0, 420.0), to: (700.0, 318.0) }, Ink::Action));
    h.push(item(Shape::Text { at: (800.0, 430.0), text: "Click here when done".into() }, Ink::Action));
    h.push(item(Shape::Step { at: (318.0, 164.0), n: 1 }, Ink::Agent));
    let pal = crate::render::Palette::current();
    let (ow, oh, px_) = crate::render::flatten(&shot, W, H, h.doc(), &pal).unwrap();
    std::fs::write(out.join("snap-export.png"), crate::render::png(ow, oh, px_).unwrap()).unwrap();
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
