//! `os-backdrop shot`: renders the field offscreen, for frame strips in design reviews and to measure
//! what a frame costs on this machine's adapter. Needs no compositor.
//!
//! `os-backdrop shot OUT.ppm [--size WxH] [--at S] [--full] [--heart] [--bench N] [MESSAGE]...`
//!
//! `--heart` renders the heartbeat (heartbeat.rs) at beat time `--at` instead of the field;
//! `--outro S [--from X,Y]` shows the saver's outro S seconds in, from that wake point (default the
//! centre), and `--bench` then loops the outro. The PPM drops alpha: the opened hole reads black.
//!
//! Each MESSAGE is a protocol line (ipc.rs) with an optional `"at"`: the field second it arrives
//! (default 0). The field runs from 0 to `--at` (default 1) the way its tier runs it (`--full`: as on
//! a GPU, whatever the adapter), then one frame
//! is written as a binary PPM. `--bench N` then renders N more frames and prints the time per frame
//! (both passes, without the copy to a Wayland buffer).
//!
//! `--tone auto|light|dark` prints the shot in that backdrop tone (as `OS_BACKDROP_TONE`); `--wall S`
//! sets the clock's Unix time (with `--cpu`).
//!
//! `--scene MODE [--motion 0..100] [--inks NAME] [--still]` renders a dot mode (scene/mod.rs) instead
//! of the light field, at scene time `--at` (`--still`: the one frame Lean shows). With `--bench N`
//! it also prints the scene's CPU cost per frame (stepping and writing the cells) apart from the
//! GPU passes. `--cpu` paints the frame with the still tier's CPU painter instead of wgpu. On the cpu
//! tier (llvmpipe, lavapipe) a scene runs as Lean runs it: stop-motion at `Mode::lean_fps`, drawn
//! through the kept canvas (render.rs `render_lean`), and the bench says how many cells each frame
//! redrew.

use crate::ipc::ClientMsg;
use crate::params::Field;
use crate::render::Passes;
use crate::tier::{self, Tier};
use serde_json::Value;
use std::time::Instant;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// The field is stepped at this rate up to the shot.
const STEP_HZ: f32 = 60.0;

struct Args {
    out: String,
    size: (u32, u32),
    at: f32,
    bench: u32,
    full: bool,
    heart: bool,
    outro: Option<f32>,
    from: Option<[f32; 2]>,
    msgs: Vec<(f32, ClientMsg)>,
    scene: Option<crate::scene::Setting>,
    still: bool,
    cpu: bool,
    /// Unix time for the clock (`--wall S`), in place of now.
    wall: Option<f64>,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut it = args.iter();
    let out = it.next().ok_or("usage: os-backdrop shot OUT.ppm [--size WxH] [--at S] [--full] [--heart] [--bench N] [MESSAGE]...")?.clone();
    let mut a = Args { out, size: (1920, 1080), at: 1.0, bench: 0, full: false, heart: false, outro: None, from: None, msgs: Vec::new(), scene: None, still: false, cpu: false, wall: None };
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--size" => {
                let v = value()?;
                let (w, h) = v.split_once('x').ok_or(format!("bad size {v}"))?;
                a.size = (w.parse().map_err(|_| format!("bad size {v}"))?, h.parse().map_err(|_| format!("bad size {v}"))?);
            }
            "--at" => a.at = value()?.parse().map_err(|_| "bad --at".to_string())?,
            "--full" => a.full = true,
            "--heart" => a.heart = true,
            "--outro" => a.outro = Some(value()?.parse().map_err(|_| "bad --outro".to_string())?),
            "--from" => {
                let v = value()?;
                let (x, y) = v.split_once(',').ok_or(format!("bad --from {v}"))?;
                a.from = Some([x.parse().map_err(|_| format!("bad --from {v}"))?, y.parse().map_err(|_| format!("bad --from {v}"))?]);
            }
            "--bench" => a.bench = value()?.parse().map_err(|_| "bad --bench".to_string())?,
            "--scene" => {
                let v = value()?;
                let mode = crate::scene::Mode::parse(&v).ok_or(format!("bad --scene {v}"))?;
                a.scene = Some(crate::scene::Setting { mode, ..a.scene.unwrap_or_default() });
            }
            "--motion" => {
                let m: f32 = value()?.parse().map_err(|_| "bad --motion".to_string())?;
                a.scene = Some(crate::scene::Setting { motion: (m / 100.0).clamp(0.0, 1.0), ..a.scene.unwrap_or_default() });
            }
            "--inks" => {
                let v = value()?;
                let inks = crate::scene::Inks::parse(&v).ok_or(format!("bad --inks {v}"))?;
                a.scene = Some(crate::scene::Setting { inks, ..a.scene.unwrap_or_default() });
            }
            "--still" => a.still = true,
            "--tone" => {
                let v = value()?;
                crate::scene::Tone::parse(&v).ok_or(format!("bad --tone {v}"))?;
                // Read by theme.rs wherever the shot asks for the palette; set before any thread runs.
                std::env::set_var("OS_BACKDROP_TONE", v.trim());
            }
            "--cpu" => a.cpu = true,
            "--wall" => a.wall = Some(value()?.parse().map_err(|_| "bad --wall".to_string())?),
            line => {
                let mut v: Value = serde_json::from_str(line).map_err(|e| format!("bad message {line}: {e}"))?;
                let at = v.as_object_mut().and_then(|o| o.remove("at")).and_then(|t| t.as_f64()).unwrap_or(0.0) as f32;
                let msg = serde_json::from_value(v).map_err(|e| format!("bad message {line}: {e}"))?;
                a.msgs.push((at, msg));
            }
        }
    }
    a.msgs.sort_by(|x, y| x.0.total_cmp(&y.0));
    Ok(a)
}

pub fn run(args: &[String]) -> i32 {
    match shot(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("os-backdrop shot: {e}");
            1
        }
    }
}

fn shot(args: &[String]) -> Result<(), String> {
    let a = parse(args)?;
    if a.cpu {
        return cpu_shot(&a);
    }
    // WGPU_BACKEND picks the API (vulkan with lavapipe measures the llvmpipe case on any machine).
    let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::VULKAN | wgpu::Backends::GL);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapters = pollster::block_on(instance.enumerate_adapters(backends));
    let adapter = adapters.into_iter().min_by_key(|a| tier::rank(&a.get_info(), None, false)).ok_or("no adapter")?;
    let tier = if a.full { Tier::Gpu } else { tier::of(&adapter) };
    let info = adapter.get_info();
    let (device, queue) = Passes::device(&adapter)?;
    let mut passes = Passes::new(device, queue, FORMAT);
    let (w, h) = a.size;
    passes.resize((w as f32, h as f32));
    // The backdrop photo, as the running backdrop prints it (OS_BACKDROP_PHOTO or settings.json).
    passes.set_photo(crate::theme::photo().and_then(|p| crate::photo::load(&p, (w as f32, h as f32), !crate::theme::paper())).as_ref());

    // The field, run up to the shot as its tier would (Lean snaps its springs).
    let mut field = Field::new(tier).with_paper(crate::theme::paper());
    field.resize(w as f32, h as f32);
    let dt = 1.0 / STEP_HZ;
    let mut pending = a.msgs.iter().peekable();
    let mut t = 0.0;
    loop {
        while let Some((_, msg)) = pending.next_if(|(at, _)| *at <= t) {
            field.apply(msg, t);
        }
        field.tick(t);
        if t >= a.at {
            break;
        }
        if tier == Tier::Gpu {
            field.step(dt);
        } else {
            field.snap();
        }
        t += dt;
    }

    let texture = passes.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shot"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let row = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let readback = passes.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shot"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut heart = crate::heartbeat::Show::new(0.0, 0.0, false, crate::theme::palette());
    if a.outro.is_some() {
        heart.leave(a.at, a.from.unwrap_or([w as f32 * 0.5, h as f32 * 0.5]), false);
    }
    // The heartbeat's time for the shot and for bench frame `i`.
    let heart_t = |i: u32| match a.outro {
        Some(o) => a.at + (o + i as f32 * dt) % crate::heartbeat::OUTRO_LEN,
        None => a.at + i as f32 * dt,
    };
    let copy = |enc: &mut wgpu::CommandEncoder| {
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    };
    let mut engine = a.scene.map(|s| {
        let mut e = crate::scene::Engine::new(s, crate::scene::Tones::of(crate::theme::palette()));
        e.resize(w, h, 1.0);
        e.lean = tier == Tier::Cpu;
        e
    });
    let lean = tier == Tier::Cpu && engine.as_ref().is_some_and(|e| e.on());
    let scene_u = |e: &crate::scene::Engine, u: &mut crate::params::Uniforms| {
        if e.on() {
            (u.scene, u.ground) = e.uniforms();
        }
    };
    let mut u = field.uniforms(t, 1.0);
    if let Some(e) = &mut engine {
        if a.still {
            e.still();
        } else {
            run_scene(e, a.at);
        }
        passes.set_scene(e.grid());
        scene_u(e, &mut u);
    }
    if a.heart {
        passes.render_heart_with(&heart.uniforms(heart_t(0), w as f32, h as f32, 1.0), &view, copy);
    } else if lean {
        passes.render_lean(&u, &texture, copy);
    } else {
        passes.render_with(&u, &view, copy);
    }
    readback.map_async(wgpu::MapMode::Read, .., |r| {
        if let Err(e) = r {
            log::error!("shot: map: {e}");
        }
    });
    passes.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("poll: {e}"))?;
    let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
    {
        let data = readback.get_mapped_range(..).map_err(|e| format!("map: {e:?}"))?;
        for y in 0..h as usize {
            let line = &data[y * row as usize..][..w as usize * 4];
            ppm.extend(line.chunks_exact(4).flat_map(|px| [px[0], px[1], px[2]]));
        }
    }
    std::fs::write(&a.out, ppm).map_err(|e| format!("{}: {e}", a.out))?;

    if a.bench > 0 {
        let mut times = Vec::with_capacity(a.bench as usize);
        let mut scene_ms = Vec::with_capacity(a.bench as usize);
        let cpu0 = cpu_secs();
        let fps = engine.as_ref().map_or(STEP_HZ, |e| e.fps().max(1.0));
        let mut redrawn = (0u32, 0u64, 0u64);
        for i in 0..a.bench {
            let at = t + i as f32 * dt;
            let started = Instant::now();
            if a.heart {
                passes.render_heart(&heart.uniforms(heart_t(i), w as f32, h as f32, 1.0), &view);
            } else if let Some(e) = &mut engine {
                let s0 = Instant::now();
                e.frame(a.at + i as f32 / fps);
                scene_ms.push(s0.elapsed().as_secs_f64() * 1000.0);
                passes.set_scene(e.grid());
                let mut u = field.uniforms(at, 1.0);
                scene_u(e, &mut u);
                if lean {
                    match passes.render_lean(&u, &texture, |_| {}) {
                        crate::render::LeanDraw::Whole => redrawn.0 += 1,
                        crate::render::LeanDraw::Cells { cells, runs } => {
                            redrawn.1 += u64::from(cells);
                            redrawn.2 += u64::from(runs);
                        }
                    }
                } else {
                    passes.render(&u, &view);
                }
            } else {
                passes.render(&field.uniforms(at, 1.0), &view);
            }
            passes.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("poll: {e}"))?;
            times.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        let cpu = (cpu_secs() - cpu0) * 1000.0 / a.bench as f64;
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        let min = times.iter().copied().fold(f64::INFINITY, f64::min);
        let what = match (a.heart, a.outro, &engine) {
            (true, Some(_), _) => "heartbeat outro".to_string(),
            (true, None, _) => "heartbeat".to_string(),
            (_, _, Some(e)) => {
                let cells = scene_ms.iter().sum::<f64>() / scene_ms.len().max(1) as f64;
                let parts = f64::from((a.bench - redrawn.0).max(1));
                let lean = if lean { format!(", lean: {} whole frames, else {:.0} cells in {:.0} runs a frame", redrawn.0, redrawn.1 as f64 / parts, redrawn.2 as f64 / parts) } else { String::new() };
                format!("scene {} (cells on the CPU {cells:.2} ms/frame at {} fps{lean})", e.setting.mode.key(), e.fps())
            }
            _ => "field".to_string(),
        };
        println!("{what}: {} ({:?}), tier {}, {w}x{h}: {} frames, mean {mean:.2} ms, min {min:.2} ms, CPU {cpu:.2} ms/frame (all threads)", info.name, info.backend, tier.as_str(), a.bench);
    }
    Ok(())
}

/// CPU seconds this process has used, on every thread (the rasteriser's included).
pub fn cpu_secs() -> f64 {
    // SAFETY: getrusage fills the zeroed struct it is given.
    let mut r: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut r) };
    let tv = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    tv(r.ru_utime) + tv(r.ru_stime)
}

/// Steps a scene from 0 to `at` the way the backdrop does (at the mode's own rate).
fn run_scene(e: &mut crate::scene::Engine, at: f32) {
    let fps = e.fps().max(1.0);
    let n = (at * fps).round() as u32;
    for i in 0..=n {
        e.frame(i as f32 / fps);
    }
}

/// The still tier's CPU painter, for a scene or the field: a PPM, and with `--bench` the time per
/// frame (the scene stepped at its rate and painted whole).
fn cpu_shot(a: &Args) -> Result<(), String> {
    let (w, h) = a.size;
    let mut field = Field::new(Tier::Still).with_paper(crate::theme::paper());
    field.resize(w as f32, h as f32);
    // The messages set the agent's state (the pulse reads it); the CPU still shows no rings.
    for (_, msg) in &a.msgs {
        field.apply(msg, 0.0);
    }
    let mut u = field.uniforms(a.at, 1.0);
    let mut engine = a.scene.map(|s| {
        let mut e = crate::scene::Engine::new(s, crate::scene::Tones::of(crate::theme::palette()));
        e.resize(w, h, 1.0);
        e.set_agent(crate::scene::pulse::Activity::of(field.mode()));
        if a.wall.is_some() {
            e.wall = a.wall;
        }
        e
    });
    let mut canvas = vec![0u8; (w * h * 4) as usize];
    let mut paint = |e: Option<&mut crate::scene::Engine>, t: Option<f32>, canvas: &mut [u8]| {
        if let Some(e) = e {
            match t {
                Some(t) => {
                    e.frame(t);
                }
                None if a.still => {
                    e.still();
                }
                None => run_scene(e, a.at),
            }
            (u.scene, u.ground) = e.uniforms();
            crate::still::paint(&u, None, Some(e.grid()), canvas, w as usize, h as usize);
        } else {
            crate::still::paint(&u, None, None, canvas, w as usize, h as usize);
        }
    };
    paint(engine.as_mut(), None, &mut canvas);
    let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
    ppm.extend(canvas.chunks_exact(4).flat_map(|px| [px[2], px[1], px[0]]));
    std::fs::write(&a.out, ppm).map_err(|e| format!("{}: {e}", a.out))?;
    if a.bench > 0 {
        let fps = engine.as_ref().map_or(STEP_HZ, |e| e.setting.mode.fps().max(1.0));
        let started = Instant::now();
        for i in 0..a.bench {
            paint(engine.as_mut(), Some(a.at + i as f32 / fps), &mut canvas);
        }
        let ms = started.elapsed().as_secs_f64() * 1000.0 / a.bench as f64;
        let what = engine.as_ref().map_or("field".to_string(), |e| format!("scene {}", e.setting.mode.key()));
        println!("{what}: CPU painter, {w}x{h}: {} frames, mean {ms:.2} ms", a.bench);
    }
    Ok(())
}
