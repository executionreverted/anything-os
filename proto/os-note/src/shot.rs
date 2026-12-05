//! Offscreen shots of the note view for review, no display needed (GPUI's headless app on wgpu):
//!   OS_NOTE_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes note.png (a note with every block kind and backlinks), note-back.png (after following a
//! link), note-empty.png, note-missing.png (a note not written yet) and note-error.png. The vault is
//! made up in a temp folder so the shot is the same on every machine.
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
    let ts: Arc<dyn PlatformTextSystem> = Arc::new(gpui_wgpu::CosmicTextSystem::new(style::sans()));
    let _ = ts.add_fonts(files.iter().filter_map(|p| std::fs::read(p).ok()).map(Cow::Owned).collect());
    ts
}

const PLAN: &str = "# Garden plan

The beds go in before the last frost. See [[Seeds]] for what is ordered and #garden for the rest.

## This week

- [x] Turn the compost
- [ ] Order the tomato seedlings
- [ ] Fix the gate latch
  - [ ] Buy two hinges

### Budget

| Item | Cost | Where |
| --- | --- | --- |
| Soil | 40 | Depot |
| Seeds | 18 | Online |

> Water in the morning, not at night.

```
mix = 3 soil + 1 compost
```

1. Rake
2. Sow

---

Notes from last year are in [[Garden 2025]].
";

fn vault() -> Vault {
    let dir = std::env::temp_dir().join("os-note-shot");
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("os-note-shot"));
    for (rel, text) in [
        ("Projects/Garden plan.md", PLAN),
        ("Seeds.md", "# Seeds\n\nTomato, basil and beans. Back to [[Garden plan]].\n"),
        ("Daily/2026-12-04.md", "# Thursday\n\nWorked on the [[Garden plan]].\n"),
        ("Empty.md", ""),
    ] {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    Vault::at(dir)
}

fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, arg: &str, setup: impl Fn(&mut Note, &mut Context<Note>) + 'static) -> anyhow::Result<()> {
    let v = vault();
    let open = resolve(&v, arg).map_err(anyhow::Error::msg)?;
    let window = cx.open_window(size(px(720.0), px(820.0)), move |_window, cx| {
        cx.new(|cx| {
            let (tx, _rx) = async_channel::unbounded();
            let mut n = Note {
                vault: v.clone(),
                open: open.clone(),
                text: String::new(),
                title: String::new(),
                blocks: Vec::new(),
                backlinks: Vec::new(),
                history: Vec::new(),
                error: None,
                focus: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                watch: tx,
            };
            n.load();
            setup(&mut n, cx);
            n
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
    let Some(out) = std::env::var_os("OS_NOTE_SHOT").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    shoot(&mut cx, &out, "note", "Garden plan", |_n, _cx| {}).unwrap();
    shoot(&mut cx, &out, "note-back", "Garden plan", |n, cx| n.go("Seeds", cx)).unwrap();
    shoot(&mut cx, &out, "note-empty", "Empty", |_n, _cx| {}).unwrap();
    shoot(&mut cx, &out, "note-missing", "Kitchen ideas", |_n, _cx| {}).unwrap();
    shoot(&mut cx, &out, "note-error", "Seeds", |n, _cx| n.error = Some("Could not write Seeds.md: read-only file system".into())).unwrap();
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join("os-note-shot"));
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
