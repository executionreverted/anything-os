//! Offscreen shots of the editor for review, no display and no ffmpeg needed (GPUI's headless app
//! on wgpu; the pictures and the sound are drawn here):
//!   OS_CUT_SHOT=/tmp/shots cargo test shot -- --ignored
//! Writes cut-main.png, cut-export.png, cut-exporting.png, cut-ask.png and cut-empty.png.
use super::*;
use crate::probe::tests::fixture;
use gpui::{size, AnyWindowHandle, AppContext, HeadlessAppContext, PlatformTextSystem};
use std::borrow::Cow;

fn text_system() -> Arc<dyn PlatformTextSystem> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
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

/// A picture for source `k` at moment `t` (0..1): a sky, a sun that travels and a hill, in BGRA.
fn picture(w: u32, h: u32, k: usize, t: f32) -> media::Frame {
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let hill = fy > 0.64 + 0.10 * (fx * 5.0 + k as f32 * 2.0 + t * 1.5).sin();
            let sun = ((fx - 0.2 - 0.6 * t) * w as f32).hypot((fy - 0.32) * h as f32) < h as f32 * 0.09;
            let (r, g, b) = if sun {
                (255.0, 196.0, 96.0)
            } else if hill {
                if k == 0 {
                    (46.0 + 40.0 * fx, 92.0, 70.0)
                } else {
                    (120.0, 80.0 + 30.0 * fx, 64.0)
                }
            } else if k == 0 {
                (120.0 + 90.0 * fy, 160.0 + 60.0 * fy, 228.0)
            } else {
                (236.0, 150.0 + 60.0 * fy, 120.0 + 50.0 * fy)
            };
            bgra.extend_from_slice(&[b as u8, g as u8, r as u8, 255]);
        }
    }
    media::Frame { w, h, bgra }
}

fn wave(secs: f64, seed: f64) -> Vec<u8> {
    (0..(secs * media::PEAKS_PER_SEC) as usize)
        .map(|i| {
            let x = i as f64 / media::PEAKS_PER_SEC;
            let env = 0.55 + 0.45 * (x * 0.9 + seed).sin();
            let v = env * (0.5 + 0.5 * (x * 7.3 + seed * 3.0).sin().abs()) * (0.7 + 0.3 * (x * 23.0).cos());
            (v.clamp(0.0, 1.0) * 255.0) as u8
        })
        .collect()
}

/// Two sources with their thumbnails and sound, as if ffmpeg had read them.
fn load(v: &mut Cut) {
    for (k, mut probe) in [fixture("a"), fixture("b")].into_iter().enumerate() {
        if k == 1 {
            // A second, landscape clip with sound: the fixture's portrait one turned.
            probe.video.as_mut().unwrap().rotation = 90;
            probe.audio = fixture("a").audio;
            probe.duration = 4.0;
        }
        let mut s = Source::new(probe);
        let (tw, th) = s.thumb_dims;
        let n = s.thumb_times.len();
        for (i, at) in s.thumb_times.clone().into_iter().enumerate() {
            s.thumbs[i] = Some(to_image(picture(tw, th, k, (at / s.probe.duration) as f32)));
        }
        let _ = n;
        s.wave = Some(wave(s.probe.duration, k as f64 * 1.7));
        s.keys = vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
        v.sources.push(s);
    }
}

fn frame_at(v: &mut Cut, t: f64) {
    v.playhead = t;
    let (s, src_t) = v.tl().source_at(t).unwrap();
    let dims = media::fit_dims(v.sources[s].probe.display(), v.tl().fx.rotate, PREVIEW_MAX);
    let dur = v.sources[s].probe.duration;
    let f = picture(dims.0, dims.1, s, (src_t / dur) as f32);
    v.shown = Some(Shown { image: to_image(f), dims, owned: true });
    v.sync_places(true);
    v.sync_crop(true);
}

fn edited(v: &mut Cut) {
    let mut tl = Timeline::new();
    tl.add(0, 0.0, 2.6, 1.0);
    tl.add(1, 0.4, 3.6, 1.0);
    tl.add(0, 3.0, 6.0, 1.5);
    tl.add_text(model::Overlay::new("Summer, the long way", 1.2, 3.0, 0.5, 0.85));
    v.doc = Doc::new(tl);
    v.doc.edit(|tl| {
        tl.fx.aspect = Aspect::Square;
        true
    });
    v.selected = Some(v.tl().clips[1].id);
    v.marks = (Some(4.1), Some(5.0));
}

fn shoot(cx: &mut HeadlessAppContext, out: &Path, name: &str, setup: impl Fn(&mut Cut, &mut Window, &mut Context<Cut>) + 'static) -> anyhow::Result<()> {
    let window = cx.open_window(size(px(1320.0), px(900.0)), |window, cx| {
        cx.new(|cx| {
            let mut v = Cut::new(Vec::new(), None, window, cx);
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

#[test]
#[ignore]
fn shot() {
    let Some(out) = std::env::var_os("OS_CUT_SHOT").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(()), gpui_platform::current_headless_renderer);
    fn main_at(tool: Tool) -> impl Fn(&mut Cut, &mut Window, &mut Context<Cut>) + 'static {
        move |v, w, cx| {
            load(v);
            edited(v);
            frame_at(v, 2.1);
            v.refresh_title_input(w, cx);
            v.snap_hit = None;
            v.tool = tool;
        }
    }
    shoot(&mut cx, &out, "cut-main", main_at(Tool::Select)).unwrap();
    shoot(&mut cx, &out, "cut-blade", |v, w, cx| {
        main_at(Tool::Blade)(v, w, cx);
        v.hover_x = Some(560.0);
        v.snap_hit = Some(2.6);
    })
    .unwrap();
    shoot(&mut cx, &out, "cut-crop", main_at(Tool::Crop)).unwrap();
    shoot(&mut cx, &out, "cut-title", |v, w, cx| {
        main_at(Tool::Title)(v, w, cx);
        frame_at(v, 2.4);
    })
    .unwrap();
    // Texts: two on the picture, one selected and snapped to the centre line (its guide drawn).
    shoot(&mut cx, &out, "cut-texts", |v, w, cx| {
        main_at(Tool::Select)(v, w, cx);
        let mut day = model::Overlay::new("Day one", 1.0, 3.0, 0.08, 0.14);
        (day.align, day.ink, day.weight, day.plate, day.size) = (model::Align::Left, model::Ink::Yellow, model::Weight::Bold, true, 0.05);
        v.doc.edit(|tl| {
            tl.add_text(day);
            true
        });
        let first = v.tl().fx.texts[0].id;
        v.doc.tl.move_text(first, 0.5, 0.62);
        v.text_sel = Some(first);
        v.selected = None;
        v.guides = (Some(0.5), None);
        frame_at(v, 2.4);
        v.refresh_title_input(w, cx);
    })
    .unwrap();
    // The title lane with three texts that overlap in time: three rows.
    shoot(&mut cx, &out, "cut-texts-lane", |v, w, cx| {
        main_at(Tool::Title)(v, w, cx);
        v.doc.edit(|tl| {
            tl.add_text(model::Overlay::new("Day one", 0.6, 2.5, 0.5, 0.15));
            tl.add_text(model::Overlay::new("The pier", 2.0, 3.6, 0.5, 0.5));
            tl.add_text(model::Overlay::new("Home", 6.2, 1.5, 0.5, 0.85));
            true
        });
        v.text_sel = Some(v.tl().fx.texts[2].id);
        v.selected = None;
        frame_at(v, 2.6);
        v.refresh_title_input(w, cx);
    })
    .unwrap();
    // The inspector with a text selected: a yellow bold one on a plate, aligned left.
    shoot(&mut cx, &out, "cut-texts-inspector", |v, w, cx| {
        main_at(Tool::Select)(v, w, cx);
        let id = v.tl().fx.texts[0].id;
        v.doc.edit(|tl| {
            tl.edit_text(id, |o| {
                (o.ink, o.weight, o.plate, o.align, o.x, o.y, o.size) = (model::Ink::Yellow, model::Weight::Bold, true, model::Align::Left, 0.06, 0.12, 0.06);
            })
        });
        v.text_sel = Some(id);
        v.selected = None;
        frame_at(v, 2.4);
        v.refresh_title_input(w, cx);
    })
    .unwrap();
    // A text being typed in place, right after the text tool's press.
    shoot(&mut cx, &out, "cut-texts-typing", |v, w, cx| {
        main_at(Tool::Title)(v, w, cx);
        frame_at(v, 2.4);
        v.add_text_at(0.5, 0.4, w, cx);
    })
    .unwrap();
    shoot(&mut cx, &out, "cut-fade", |v, w, cx| {
        main_at(Tool::Fade)(v, w, cx);
        v.doc.edit(|tl| tl.set_fades(1.0, 1.5));
        frame_at(v, 0.4);
    })
    .unwrap();
    shoot(&mut cx, &out, "cut-speed", |v, w, cx| {
        main_at(Tool::Speed)(v, w, cx);
        v.selected = Some(v.tl().clips[2].id);
    })
    .unwrap();
    shoot(&mut cx, &out, "cut-saved", |v, _w, _cx| {
        load(v);
        edited(v);
        frame_at(v, 3.4);
        v.saved = Some(PathBuf::from("/home/u/Videos/a-cut.mp4"));
        v.sheet = true;
        v.sheet_p.step(true, true);
    })
    .unwrap();
    shoot(&mut cx, &out, "cut-keys", |v, w, cx| {
        main_at(Tool::Select)(v, w, cx);
        v.keymap = true;
        v.keymap_p.step(true, true);
    })
    .unwrap();
    shoot(&mut cx, &out, "cut-export", |v, w, cx| {
        load(v);
        edited(v);
        frame_at(v, 0.8);
        v.refresh_title_input(w, cx);
        v.sheet = true;
        v.sheet_p.step(true, true);
    })
    .unwrap();
    shoot(&mut cx, &out, "cut-exporting", |v, _w, _cx| {
        load(v);
        let mut tl = Timeline::new();
        tl.add(0, 1.0, 6.0, 1.0);
        v.doc = Doc::new(tl);
        frame_at(v, 3.4);
        let mut progress = Spring::ratio(Motion::Data, 0.0);
        progress.snap(0.62);
        v.exporting = Some(Exporting { preset: Preset::Share, copy: true, progress, cancel: Arc::new(AtomicBool::new(false)), out: PathBuf::from("/home/u/Videos/a-cut.mp4"), fallback: false });
        v.zoom = 2.0;
        v.view_start = 1.2;
        v.sheet = true;
        v.sheet_p.step(true, true);
    })
    .unwrap();
    shoot(&mut cx, &out, "cut-ask", |v, w, cx| {
        load(v);
        edited(v);
        frame_at(v, 4.6);
        v.agent_note = Some("Tightened the intro and made it square for a post.".into());
        v.begin_ask(w, cx);
    })
    .unwrap();
    shoot(&mut cx, &out, "cut-empty", |v, _w, _cx| {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        v.recent = [("holiday.mp4", 3_600_000_000u64, 3600 * 5), ("talk-2026.mkv", 6_300_000_000, 86_400 * 2), ("screen-recording.webm", 1_400_000_000, 86_400 * 6)]
            .into_iter()
            .map(|(n, bytes, ago)| Recent { path: PathBuf::from(format!("/home/u/Videos/{n}")), bytes, modified: now - ago })
            .collect();
    })
    .unwrap();
    // The GPU driver's threads outlive the headless app; leave without their destructors (WSL).
    unsafe { libc::_exit(0) }
}
