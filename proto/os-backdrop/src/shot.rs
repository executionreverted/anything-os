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
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut it = args.iter();
    let out = it.next().ok_or("usage: os-backdrop shot OUT.ppm [--size WxH] [--at S] [--full] [--heart] [--bench N] [MESSAGE]...")?.clone();
    let mut a = Args { out, size: (1920, 1080), at: 1.0, bench: 0, full: false, heart: false, outro: None, from: None, msgs: Vec::new() };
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
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN | wgpu::Backends::GL));
    let adapter = adapters.into_iter().min_by_key(tier::rank).ok_or("no adapter")?;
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
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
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
    if a.heart {
        passes.render_heart_with(&heart.uniforms(heart_t(0), w as f32, h as f32, 1.0), &view, copy);
    } else {
        passes.render_with(&field.uniforms(t, 1.0), &view, copy);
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
        for i in 0..a.bench {
            let at = t + i as f32 * dt;
            let started = Instant::now();
            if a.heart {
                passes.render_heart(&heart.uniforms(heart_t(i), w as f32, h as f32, 1.0), &view);
            } else {
                passes.render(&field.uniforms(at, 1.0), &view);
            }
            passes.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("poll: {e}"))?;
            times.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        let min = times.iter().copied().fold(f64::INFINITY, f64::min);
        let what = match (a.heart, a.outro) {
            (true, Some(_)) => "heartbeat outro",
            (true, None) => "heartbeat",
            _ => "field",
        };
        println!("{what}: {} ({:?}), tier {}, {w}x{h}: {} frames, mean {mean:.2} ms, min {min:.2} ms", info.name, info.backend, tier.as_str(), a.bench);
    }
    Ok(())
}
