//! os-fx: the dev harness for the effects (not shipped in the image).
//!
//! `os-fx preview PRESET BEFORE.png [AFTER.png] OUTDIR [--frames N] [--fps F] [--gpu]`
//!     renders a preset frame by frame into OUTDIR/pNNN.png (the CPU reference, or wgpu with --gpu).
//! `os-fx match CLIPDIR OUTDIR [--gpu]`
//!     the reference clip's match: CLIPDIR holds the clip's frames f001.png .. f175.png; the effect is
//!     run on each card from f001 (before) to f175 (after) and every frame is written to
//!     OUTDIR/oNNN.png, with per-frame scores against the clip (stdout).
//! `os-fx bench W H N`
//!     time per frame of the clip preset on the CPU (all cores, and one) and on the adapter.

use os_fx::gpu;
use os_fx::prism::{render_rows, Image, Preset, Prism};
use std::time::Instant;

fn load(path: &str) -> Result<Image, String> {
    let img = image::open(path).map_err(|e| format!("{path}: {e}"))?.to_rgba8();
    let (w, h) = img.dimensions();
    Ok(Image::new(w, h, img.pixels().map(|p| p.0).collect()))
}

fn save(img: &Image, path: &str) -> Result<(), String> {
    let data: Vec<u8> = img.px.iter().flatten().copied().collect();
    image::save_buffer(path, &data, img.w, img.h, image::ExtendedColorType::Rgba8).map_err(|e| format!("{path}: {e}"))
}

fn crop(img: &Image, x0: u32, y0: u32, x1: u32, y1: u32) -> Image {
    let px = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| img.px[(y * img.w + x) as usize]).collect();
    Image::new(x1 - x0, y1 - y0, px)
}

/// The CPU reference on every core.
fn render_par(p: &Prism, a: &Image, b: &Image, t: f32, threads: usize) -> Image {
    let mut out = Image::filled(a.w, a.h, [0, 0, 0, 255]);
    let rows = a.h.div_ceil(threads as u32);
    std::thread::scope(|s| {
        for (i, chunk) in out.px.chunks_mut((rows * a.w) as usize).enumerate() {
            let y0 = i as u32 * rows;
            let y1 = (y0 + rows).min(a.h);
            s.spawn(move || render_rows(p, a, b, t, y0, y1, chunk));
        }
    });
    out
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

struct Gpu {
    off: gpu::Offscreen,
}

impl Gpu {
    fn frame(&self, p: &Prism, a: &Image, b: &Image, t: f32) -> Image {
        let va = gpu::upload(&self.off.device, &self.off.queue, a);
        let vb = gpu::upload(&self.off.device, &self.off.queue, b);
        let inputs = self.off.fx.inputs(&self.off.device, &va, &vb);
        self.off.frame(&inputs, p, t, true).expect("gpu frame")
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("preview") => preview(&args[1..]),
        Some("match") => clip_match(&args[1..]),
        Some("bench") => bench(&args[1..]),
        _ => Err("usage: os-fx preview PRESET BEFORE.png [AFTER.png] OUTDIR [--frames N] [--fps F] [--gpu] | match CLIPDIR OUTDIR [--gpu] | bench W H N".into()),
    };
    if let Err(e) = r {
        eprintln!("os-fx: {e}");
        std::process::exit(1);
    }
}

fn preview(args: &[String]) -> Result<(), String> {
    let use_gpu = args.iter().any(|a| a == "--gpu");
    let mut pos = Vec::new();
    let (mut frames, mut fps) = (0u32, 30.0f32);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--gpu" => {}
            "--frames" => frames = it.next().and_then(|v| v.parse().ok()).ok_or("bad --frames")?,
            "--fps" => fps = it.next().and_then(|v| v.parse().ok()).ok_or("bad --fps")?,
            _ => pos.push(a.clone()),
        }
    }
    let preset = Preset::parse(pos.first().ok_or("preset?")?).ok_or("unknown preset (clip focus speaking error arrival)")?;
    let a = load(pos.get(1).ok_or("BEFORE.png?")?)?;
    let (b, out) = match pos.len() {
        3 => (a.clone(), pos[2].clone()),
        4 => (load(&pos[2])?, pos[3].clone()),
        _ => return Err("preview PRESET BEFORE.png [AFTER.png] OUTDIR".into()),
    };
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let mut p = Prism::preset(preset);
    if preset != Preset::Clip {
        p.scale = 1.0;
    }
    let n = if frames > 0 { frames } else { ((if p.period > 0.0 { p.period * 2.0 } else { p.length }) * fps).ceil() as u32 };
    let g = if use_gpu { gpu::device().map(|(d, q, name)| {
        eprintln!("adapter: {name}");
        Gpu { off: gpu::Offscreen::new(d, q, a.w, a.h) }
    }) } else { None };
    for i in 0..n {
        let t = i as f32 / fps;
        let img = match &g {
            Some(g) => g.frame(&p, &a, &b, t),
            None => render_par(&p, &a, &b, t, cores()),
        };
        save(&img, &format!("{out}/p{i:03}.png"))?;
    }
    println!("{n} frames of {} into {out}", preset.key());
    Ok(())
}

/// The clip's three cards: box (x0, y0, x1, y1), origin (px), first frame, palette.
fn cards() -> [((u32, u32, u32, u32), (f32, f32), u32, [u32; 5]); 3] {
    [
        ((158, 154, 838, 926), (498.0, 935.0), 3, [0xFFB02E, 0xFF3B4E, 0xE23CB4, 0x8A4CF0, 0x4C5BEA]),
        ((873, 154, 1758, 746), (1315.0, 750.0), 10, [0xFFE04A, 0xFFA020, 0xFF5A1E, 0xE0282C, 0x8E1830]),
        ((873, 782, 1758, 926), (1715.0, 853.0), 26, [0x5CF0C0, 0x2EC8E6, 0x3C78F0, 0x7A4CF0, 0xC044D8]),
    ]
}

/// Mean absolute error (0..255) over a box, plain and after a 16 px box blur (two cells: the dot
/// pattern's phase no longer counts, only what the cells add up to).
fn scores(ours: &Image, clip: &Image, b: (u32, u32, u32, u32)) -> (f32, f32) {
    let (x0, y0, x1, y1) = b;
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let lum = |img: &Image| -> Vec<[f32; 3]> { (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| { let p = img.px[(y * img.w + x) as usize]; [p[0] as f32, p[1] as f32, p[2] as f32] }).collect() };
    let (a, c) = (lum(ours), lum(clip));
    let px = a.iter().zip(&c).map(|(p, q)| (0..3).map(|k| (p[k] - q[k]).abs()).sum::<f32>() / 3.0).sum::<f32>() / a.len() as f32;
    let blur = |v: &[[f32; 3]]| -> Vec<[f32; 3]> {
        let r = 8i64;
        let mut tmp = vec![[0f32; 3]; v.len()];
        for y in 0..h {
            for x in 0..w {
                let mut s = [0f32; 3];
                let mut n = 0.0;
                for dx in -r..r {
                    let xx = x as i64 + dx;
                    if xx >= 0 && (xx as usize) < w {
                        for k in 0..3 { s[k] += v[y * w + xx as usize][k]; }
                        n += 1.0;
                    }
                }
                tmp[y * w + x] = s.map(|c| c / n);
            }
        }
        let mut out = vec![[0f32; 3]; v.len()];
        for y in 0..h {
            for x in 0..w {
                let mut s = [0f32; 3];
                let mut n = 0.0;
                for dy in -r..r {
                    let yy = y as i64 + dy;
                    if yy >= 0 && (yy as usize) < h {
                        for k in 0..3 { s[k] += tmp[yy as usize * w + x][k]; }
                        n += 1.0;
                    }
                }
                out[y * w + x] = s.map(|c| c / n);
            }
        }
        out
    };
    let (ba, bc) = (blur(&a), blur(&c));
    let cell = ba.iter().zip(&bc).map(|(p, q)| (0..3).map(|k| (p[k] - q[k]).abs()).sum::<f32>() / 3.0).sum::<f32>() / ba.len() as f32;
    (px, cell)
}

fn clip_match(args: &[String]) -> Result<(), String> {
    let use_gpu = args.iter().any(|a| a == "--gpu");
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    let (dir, out) = (pos.first().ok_or("CLIPDIR?")?, pos.get(1).ok_or("OUTDIR?")?);
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let before = load(&format!("{dir}/f001.png"))?;
    let after = load(&format!("{dir}/f175.png"))?;
    let base = Prism::clip();
    let g = if use_gpu { gpu::device().map(|(d, q, name)| { eprintln!("adapter: {name}"); (d, q) }) } else { None };
    let mut totals = [[0f32; 4]; 3];
    let mut counts = [0f32; 3];
    println!("frame  card  ours px  ours cell | hard cut px  cut cell");
    for i in 1..=175u32 {
        let clip = load(&format!("{dir}/f{i:03}.png"))?;
        let mut frame = before.clone();
        for (k, (bx, origin, start, pal)) in cards().into_iter().enumerate() {
            let (x0, y0, x1, y1) = bx;
            let t = (i as f32 - start as f32) / 60.0;
            let (a, b) = (crop(&before, x0, y0, x1, y1), crop(&after, x0, y0, x1, y1));
            let (w, h) = ((x1 - x0) as f32, (y1 - y0) as f32);
            let p = Prism { origin: [(origin.0 - x0 as f32) / w, (origin.1 - y0 as f32) / h], palette: pal.map(os_fx::color::hex), ..base.clone() };
            let img = if t < 0.0 {
                a.clone()
            } else if let Some((d, q)) = &g {
                let off = gpu::Offscreen::new(d.clone(), q.clone(), a.w, a.h);
                Gpu { off }.frame(&p, &a, &b, t)
            } else {
                render_par(&p, &a, &b, t, cores())
            };
            for y in 0..img.h {
                for x in 0..img.w {
                    frame.px[((y + y0) * frame.w + x + x0) as usize] = img.px[(y * img.w + x) as usize];
                }
            }
            let (ours_px, ours_cell) = scores(&frame, &clip, bx);
            // The baseline: a hard cut at the clip's midpoint, no effect at all.
            let cut = if t < 0.9 { &before } else { &after };
            let (cut_px, cut_cell) = scores(cut, &clip, bx);
            if t >= 0.0 && t <= 2.4 {
                totals[k] = [totals[k][0] + ours_px, totals[k][1] + ours_cell, totals[k][2] + cut_px, totals[k][3] + cut_cell];
                counts[k] += 1.0;
            }
            println!("{i:5}  {}  {ours_px:7.2}  {ours_cell:9.2} | {cut_px:11.2}  {cut_cell:8.2}", ["L", "R", "B"][k]);
        }
        save(&frame, &format!("{out}/o{i:03}.png"))?;
    }
    for (k, name) in ["L", "R", "B"].iter().enumerate() {
        let m = totals[k].map(|v| v / counts[k].max(1.0));
        println!("mean {name} (effect frames): ours px {:.2} cell {:.2} | hard cut px {:.2} cell {:.2}", m[0], m[1], m[2], m[3]);
    }
    Ok(())
}

fn bench(args: &[String]) -> Result<(), String> {
    let num = |i: usize| args.get(i).and_then(|v| v.parse::<u32>().ok()).ok_or("bench W H N");
    let (w, h, n) = (num(0)?, num(1)?, num(2)?);
    let px = (0..w * h).map(|i| { let v = ((i % w) * 255 / w) as u8; [v, 40, 255 - v, 255] }).collect();
    let a = Image::new(w, h, px);
    let b = Image::filled(w, h, [30, 30, 30, 255]);
    let p = Prism { scale: 1.0, ..Prism::clip() };
    let ts: Vec<f32> = (0..n).map(|i| 0.4 + 0.6 * i as f32 / n as f32).collect();
    for threads in [cores(), 1] {
        let started = Instant::now();
        for t in &ts {
            std::hint::black_box(render_par(&p, &a, &b, *t, threads));
        }
        println!("cpu {threads} thread(s), {w}x{h}: {:.2} ms/frame", started.elapsed().as_secs_f64() * 1000.0 / n as f64);
    }
    if let Some((d, q, name)) = gpu::device() {
        let off = gpu::Offscreen::new(d, q, w, h);
        let (va, vb) = (gpu::upload(&off.device, &off.queue, &a), gpu::upload(&off.device, &off.queue, &b));
        let inputs = off.fx.inputs(&off.device, &va, &vb);
        off.frame(&inputs, &p, 0.5, false);
        let started = Instant::now();
        for t in &ts {
            off.frame(&inputs, &p, *t, false);
        }
        println!("gpu {name}, {w}x{h}: {:.2} ms/frame", started.elapsed().as_secs_f64() * 1000.0 / n as f64);
    }
    Ok(())
}
