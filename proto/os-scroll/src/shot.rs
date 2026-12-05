//! Offscreen shots of the scroll reader for review, no display needed (GPUI's headless app on wgpu):
//!   OS_SCROLL_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes scroll.png (a document with every block kind), scroll-marked.png (a new version with what
//! it brought marked), scroll-pinned.png (pinned, just copied) and scroll-short.png (a short one).
//! The store is made up in a temp folder so the shot is the same on every machine.
use super::*;
use gpui::{size, AnyWindowHandle, AppContext, HeadlessAppContext, PlatformTextSystem};
use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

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
    let ts: Arc<dyn PlatformTextSystem> = Arc::new(gpui_wgpu::CosmicTextSystem::new(os_ui::style::sans()));
    let _ = ts.add_fonts(files.iter().filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect());
    ts
}

const DOC: &str = "# Trip to Lisbon

Three days in early March, flights booked, the hotel still open.

## Plan

- [x] Flights, Tuesday 08:40
- [ ] Hotel near the river
- [ ] Tram 28 tickets

### Costs

| Item | Cost |
| --- | --- |
| Flights | 212 EUR |
| Hotel | 3 x 95 EUR |

> Pack light: the streets are steep.

```
check-in: 15:00
check-out: 11:00
```

1. Alfama
2. Belem
3. LX Factory
";

const MORE: &str = "\n## Food\n\nPasteis at the bakery by the monastery, early before the queue.\n";

fn store() -> (Store, String) {
    let root = std::env::temp_dir().join("os-scroll-shot");
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("os-scroll-shot"));
    let store = Store::new(root);
    let meta = store.create("Trip to Lisbon", DOC, "The trip plan", 1_764_900_000).unwrap();
    (store, meta.id)
}

fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, body: &'static str, setup: impl Fn(&mut Scroll, &mut Context<Scroll>) + 'static) -> anyhow::Result<()> {
    let (store, id) = store();
    let window = cx.open_window(size(px(720.0), px(820.0)), move |_window, cx| {
        cx.new(|cx| {
            let (meta, version, _) = store.read(&id, None).unwrap();
            let mut s = Scroll::new(Store::new(store.root()), id.clone(), meta, version, body.to_string(), cx);
            setup(&mut s, cx);
            s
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

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_SCROLL_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    shoot(&mut cx, &out, "scroll", DOC, |_s, _cx| {}).unwrap();
    shoot(&mut cx, &out, "scroll-marked", DOC, |s, cx| {
        s.store.update(&s.id, &format!("{DOC}{MORE}"), 1_764_903_600).unwrap();
        s.reload(cx);
        // Held at full strength for the shot.
        s.marked = Some(Instant::now());
    })
    .unwrap();
    shoot(&mut cx, &out, "scroll-pinned", DOC, |s, cx| {
        s.toggle_pin(cx);
        s.copied = Some(Instant::now());
    })
    .unwrap();
    shoot(&mut cx, &out, "scroll-short", "# Note\n\nCall the plumber on Monday.\n", |_s, _cx| {}).unwrap();
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("os-scroll-shot"));
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
