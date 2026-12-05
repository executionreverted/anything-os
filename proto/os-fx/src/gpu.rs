//! The prism effect on wgpu: one pipeline, one uniform buffer, a bind group per pair of inputs.
//! `Prism::uniforms` fills the buffer; the target is any Rgba8 view the size of the inputs.

use crate::prism::{Image, Prism};

pub const WGSL: &str = include_str!("prism.wgsl");

pub struct PrismGpu {
    pipe: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
}

impl PrismGpu {
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("prism.wgsl"), source: wgpu::ShaderSource::Wgsl(WGSL.into()) });
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("prism"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                tex(1),
                tex(2),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("prism"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("prism"),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: target, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("prism"),
            size: 16 * 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { pipe, layout, uniforms }
    }

    /// The bind group for inputs `a` (before) and `b` (after; may be the same view).
    pub fn inputs(&self, device: &wgpu::Device, a: &wgpu::TextureView, b: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("prism"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(a) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(b) },
            ],
        })
    }

    /// Encodes one frame at `t` into `target` (the inputs' size).
    pub fn encode(&self, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, inputs: &wgpu::BindGroup, target: &wgpu::TextureView, p: &Prism, t: f32, size: [f32; 2]) {
        let bytes: Vec<u8> = p.uniforms(t, size).iter().flatten().flat_map(|f| f.to_ne_bytes()).collect();
        queue.write_buffer(&self.uniforms, 0, &bytes);
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("prism"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(0, inputs, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// An offscreen device on the best adapter (a real GPU first, else llvmpipe); None without one.
/// `WGPU_BACKEND` (vulkan, gl) narrows the backends.
pub fn device() -> Option<(wgpu::Device, wgpu::Queue, String)> {
    let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::VULKAN | wgpu::Backends::GL);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapters = pollster::block_on(instance.enumerate_adapters(backends));
    let adapter = adapters.into_iter().min_by_key(|a| match a.get_info().device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Other => 3,
        wgpu::DeviceType::Cpu => 4,
    })?;
    let name = format!("{} ({:?})", adapter.get_info().name, adapter.get_info().backend);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("os-fx"),
        required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .ok()?;
    Some((device, queue, name))
}

/// Uploads an image as an Rgba8Unorm texture.
pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, img: &Image) -> wgpu::TextureView {
    let size = wgpu::Extent3d { width: img.w, height: img.h, depth_or_array_layers: 1 };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("prism input"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let data: Vec<u8> = img.px.iter().flatten().copied().collect();
    queue.write_texture(tex.as_image_copy(), &data, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(img.w * 4), rows_per_image: Some(img.h) }, size);
    tex.create_view(&Default::default())
}

/// Renders frames offscreen and reads them back (the harness and the GPU-vs-CPU test).
pub struct Offscreen {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub fx: PrismGpu,
    target: wgpu::Texture,
    view: wgpu::TextureView,
    readback: wgpu::Buffer,
    row: u32,
    w: u32,
    h: u32,
}

impl Offscreen {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, w: u32, h: u32) -> Self {
        let fx = PrismGpu::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("prism out"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let row = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("prism readback"),
            size: u64::from(row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self { device, queue, fx, target, view, readback, row, w, h }
    }

    /// One frame; `read`: copy it back (else only the render is timed).
    pub fn frame(&self, inputs: &wgpu::BindGroup, p: &Prism, t: f32, read: bool) -> Option<Image> {
        let mut enc = self.device.create_command_encoder(&Default::default());
        self.fx.encode(&self.queue, &mut enc, inputs, &self.view, p, t, [self.w as f32, self.h as f32]);
        if read {
            enc.copy_texture_to_buffer(
                self.target.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &self.readback,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(self.row), rows_per_image: Some(self.h) },
                },
                wgpu::Extent3d { width: self.w, height: self.h, depth_or_array_layers: 1 },
            );
        }
        self.queue.submit(Some(enc.finish()));
        if !read {
            self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
            return None;
        }
        self.readback.map_async(wgpu::MapMode::Read, .., |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let px = {
            let data = self.readback.get_mapped_range(..).ok()?;
            (0..self.h as usize)
                .flat_map(|y| data[y * self.row as usize..][..self.w as usize * 4].chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect::<Vec<_>>())
                .collect()
        };
        self.readback.unmap();
        Some(Image::new(self.w, self.h, px))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prism::{render, Preset};

    /// The GPU and the CPU reference give the same frames (skipped without an adapter).
    #[test]
    fn gpu_matches_the_cpu_reference() {
        let Some((device, queue, name)) = device() else {
            eprintln!("no adapter: skipped");
            return;
        };
        let (w, h) = (160, 120);
        let mut px = vec![[25, 25, 25, 255]; (w * h) as usize];
        for y in 30..40 {
            for x in 20..140 {
                px[(y * w + x) as usize] = [240, 236, 228, 255];
            }
        }
        let a = Image::new(w, h, px);
        let b = Image::filled(w, h, [40, 90, 200, 255]);
        let off = Offscreen::new(device, queue, w, h);
        let (va, vb) = (upload(&off.device, &off.queue, &a), upload(&off.device, &off.queue, &b));
        let inputs = off.fx.inputs(&off.device, &va, &vb);
        for preset in Preset::ALL {
            let p = Prism { scale: 1.0, ..Prism::preset(preset) };
            for t in [0.1, 0.3, 0.6, 0.8] {
                let gpu = off.frame(&inputs, &p, t, true).expect("frame");
                let cpu = render(&p, &a, &b, t);
                let diffs: Vec<i32> = gpu.px.iter().zip(&cpu.px).flat_map(|(g, c)| (0..3).map(move |k| (g[k] as i32 - c[k] as i32).abs())).collect();
                let off_by_more = diffs.iter().filter(|d| **d > 2).count() as f32 / diffs.len() as f32;
                let mean = diffs.iter().sum::<i32>() as f32 / diffs.len() as f32;
                assert!(off_by_more < 0.005 && mean < 0.3, "{name} {preset:?} t {t}: {:.3}% off by > 2, mean {mean:.3}", off_by_more * 100.0);
            }
        }
    }
}
