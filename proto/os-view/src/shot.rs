//! Offscreen shots of the viewer for review, no display needed (GPUI's headless app on wgpu):
//!   OS_VIEW_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes view-fit.png, view-zoom.png, view-ask.png and view-empty.png.
use super::*;
use gpui::{size, AnyWindowHandle, AppContext, HeadlessAppContext, PlatformTextSystem};
use std::borrow::Cow;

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
    let ts: Arc<dyn PlatformTextSystem> = Arc::new(gpui_wgpu::CosmicTextSystem::new(style::sans()));
    let _ = ts.add_fonts(files.iter().filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect());
    ts
}

/// A test picture: a sky gradient, a sun and a hill.
fn picture(path: &Path, w: u32, h: u32) {
    let img = image::RgbaImage::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        let hill = fy > 0.62 + 0.12 * (fx * 6.0).sin();
        let sun = ((fx - 0.72) * w as f32).hypot((fy - 0.3) * h as f32) < h as f32 * 0.09;
        if sun {
            image::Rgba([255, 200, 80, 255])
        } else if hill {
            image::Rgba([40 + (fx * 40.0) as u8, 90, 60, 255])
        } else {
            image::Rgba([(120.0 + 80.0 * fy) as u8, (160.0 + 60.0 * fy) as u8, 230, 255])
        }
    });
    img.save(path).unwrap();
}

fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, setup: impl Fn(&mut Viewer, &mut Window, &mut Context<Viewer>) + 'static) -> anyhow::Result<()> {
    let window = cx.open_window(size(px(1100.0), px(720.0)), |window, cx| {
        cx.new(|cx| {
            let mut v = Viewer::new(Vec::new(), 0, window, cx);
            setup(&mut v, window, cx);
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
    cx.run_until_parked();
    image.save(out.join(format!("{name}.png")))?;
    Ok(())
}

fn show(v: &mut Viewer, list: Vec<PathBuf>, at: usize) {
    let d = decode::decode(&list[at]).unwrap();
    v.shown = Some(Shown { image: Arc::new(RenderImage::new(d.frames)), dims: d.dims, format: d.format, bytes: std::fs::metadata(&list[at]).unwrap().len(), shot: d.shot });
    v.list = list;
    v.at = at;
}

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_VIEW_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let pics = out.join("pictures");
    std::fs::create_dir_all(&pics).unwrap();
    for (i, (w, h)) in [(2400, 1600), (1600, 1200), (900, 1400)].into_iter().enumerate() {
        picture(&pics.join(format!("IMG_{:04}.png", 2041 + i)), w, h);
    }
    let list = nav::pictures_in(&pics, false);
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    let l = list.clone();
    shoot(&mut cx, &out, "view-fit", move |v, _w, _cx| show(v, l.clone(), 1)).unwrap();
    let l = list.clone();
    shoot(&mut cx, &out, "view-zoom", move |v, _w, _cx| {
        show(v, l.clone(), 0);
        v.cam = Camera { fit: false, scale: 0.8, off: (-300.0, 60.0) };
    })
    .unwrap();
    let l = list.clone();
    shoot(&mut cx, &out, "view-ask", move |v, w, cx| {
        show(v, l.clone(), 2);
        v.begin_ask(w, cx);
        v.status = Some(Status { text: t_("wallpaper_set"), bad: false, token: 0 });
    })
    .unwrap();
    shoot(&mut cx, &out, "view-empty", |_v, _w, _cx| {}).unwrap();
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
