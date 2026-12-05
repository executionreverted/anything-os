//! The wgpu renderer: the field pass into a logical/6 Rgba16Float texture, then the composite
//! pass onto the layer surface (`Gpu`), or onto a texture for `os-backdrop shot` (`Passes`). Present mode is Mailbox, else Immediate, else AutoNoVsync —
//! never Fifo, which blocks inside Mesa's Wayland WSI once frame callbacks stop (§3.1).
//!
//! Lean (llvmpipe) draws a moving dot mode differently (`Passes::render_lean`): the frame is kept in
//! a canvas, each frame redraws only the runs of cells that changed with a pipeline specialised to
//! what is on screen (`LeanKey`), and the canvas is copied onto the surface. Measured with lavapipe
//! at 1080p (4 threads): a whole frame is ~55 ms of CPU, a Lean scene frame 1-10 ms
//! (`lean_scenes_stay_in_budget`).

use crate::heartbeat::Uniforms as HeartUniforms;
use crate::params::{Uniforms, CELL};

const FIELD_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

pub struct Gpu {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// Non-sRGB view of the surface, so the shader's values (already sRGB) land unchanged.
    view_format: wgpu::TextureFormat,
    passes: Passes,
    pub adapter_name: String,
    /// Lean: dot modes are drawn through the kept canvas (`Passes::render_lean`); needs a surface
    /// that can be copied to.
    pub lean: bool,
}

/// The two passes, whatever the composite lands on.
pub struct Passes {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    uniforms: wgpu::Buffer,
    field_pipe: wgpu::RenderPipeline,
    comp_pipe: wgpu::RenderPipeline,
    field_group: wgpu::BindGroup,
    comp_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Field texture view and the composite bind group that reads it (rebuilt on resize).
    field: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    /// The dithered backdrop photo, one R8 texel per print dot, 255 = ink (photo.rs); 1 × 1 blank
    /// without one.
    photo: wgpu::TextureView,
    /// The dot mode's cells (scene/mod.rs `Grid`), one Rgba8 texel per cell; 1 × 1 without one.
    scene: (wgpu::Texture, (u32, u32)),
    scene_view: wgpu::TextureView,
    /// The heartbeat (heart.wgsl): its uniforms, pipeline and bind group.
    heart_uniforms: wgpu::Buffer,
    heart_pipe: wgpu::RenderPipeline,
    /// The outro's desk with its hole (heart.wgsl `desk_fs`).
    desk_pipe: wgpu::RenderPipeline,
    heart_group: wgpu::BindGroup,
    /// Lean dot modes (field.wgsl `lean_fs`): per `LeanKey`, a whole-frame pipeline and one that
    /// draws a quad per run of changed cells; built when first needed.
    lean_pipes: Vec<(LeanKey, wgpu::RenderPipeline, wgpu::RenderPipeline)>,
    module: wgpu::ShaderModule,
    /// The scene's cells as last handed over (`set_scene`), for the Lean diff.
    cells: Vec<[u8; 4]>,
    /// The Lean frame kept between frames; built by the first `render_lean`.
    canvas: Option<Canvas>,
    target_format: wgpu::TextureFormat,
}

/// Lean (llvmpipe) draws a dot mode into this texture and copies it to the target: a frame redraws
/// only the cells that changed since the last, which is what makes a moving scene affordable on a
/// CPU rasteriser (a whole 1080p frame is ~50 ms of CPU there).
struct Canvas {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
    /// What the canvas shows: the uniforms that touch every pixel (`overlay`) and the cells.
    overlay: Vec<f32>,
    cells: Vec<[u8; 4]>,
    /// Per-instance runs for `cell_vs` (`runs`), grown as needed.
    instances: wgpu::Buffer,
    capacity: u64,
}

/// What a Lean pipeline is specialised for (field.wgsl `LEAN_*` constants): a CPU rasteriser runs
/// every side of a branch, so what is off is compiled out instead of skipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LeanKey {
    pub marks: bool,
    pub edge: bool,
    pub shape: u32,
    pub turned: bool,
}

impl LeanKey {
    pub fn of(u: &Uniforms) -> Self {
        Self {
            marks: u.marks[0] > 0.0 && u.misc[3] < 0.0,
            edge: u.edge[..3].iter().any(|c| *c > 0.0),
            shape: (u.scene[2] + 0.5) as u32,
            turned: u.scene[3] != 0.0,
        }
    }

    fn constants(self) -> [(&'static str, f64); 4] {
        let b = |v: bool| if v { 1.0 } else { 0.0 };
        [("LEAN_MARKS", b(self.marks)), ("LEAN_EDGE", b(self.edge)), ("LEAN_SHAPE", f64::from(self.shape)), ("LEAN_TURNED", b(self.turned))]
    }
}

/// What a Lean frame drew.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeanDraw {
    /// The whole frame (first frame, a resize, a change beyond the cells, or most cells changed).
    Whole,
    /// Only these many cells (in `runs` quads).
    Cells { cells: u32, runs: u32 },
}

/// The uniforms that reach every pixel of a Lean dot-mode frame besides the cells: when they change
/// the whole frame is drawn. The light's drift is left out (a dot mode hides the light; the marks
/// keep the shade they were drawn with until the next whole frame).
pub fn overlay(u: &Uniforms) -> Vec<f32> {
    let mut v = Vec::with_capacity(48);
    v.extend_from_slice(&u.res);
    v.extend_from_slice(&u.misc[1..]);
    v.extend_from_slice(&u.grid);
    v.extend_from_slice(&u.marks);
    v.extend_from_slice(&u.focus);
    v.extend_from_slice(&u.edge);
    v.extend_from_slice(&u.shift);
    v.extend_from_slice(&u.scene);
    v.extend_from_slice(&u.ground);
    v.extend_from_slice(&[u.ripple[3], u.ring[3]]);
    v
}

/// The cells of `now` that differ from `drawn`, as runs along a row: (first column, row, length).
/// A run is one quad: on a CPU rasteriser every primitive has a setup cost, so a moving shape costs
/// its outline's rows, not its cells.
pub fn runs(drawn: &[[u8; 4]], now: &[[u8; 4]], cols: u32) -> Vec<[u32; 3]> {
    let mut out: Vec<[u32; 3]> = Vec::new();
    for (i, _) in drawn.iter().zip(now).enumerate().filter(|(_, (a, b))| a != b) {
        let (x, y) = (i as u32 % cols, i as u32 / cols);
        match out.last_mut() {
            Some(r) if r[1] == y && r[0] + r[2] == x => r[2] += 1,
            _ => out.push([x, y, 1]),
        }
    }
    out
}

/// Lean draws the whole frame once more than this share of the cells changed: one full-screen pass
/// then costs less than that many quads.
pub const WHOLE_SHARE: f32 = 0.6;

#[derive(Debug)]
pub struct NoPresentMode;

fn present_mode(modes: &[wgpu::PresentMode]) -> Result<wgpu::PresentMode, NoPresentMode> {
    use wgpu::PresentMode::*;
    [Mailbox, Immediate].into_iter().find(|m| modes.contains(m)).map_or_else(
        || {
            // AutoNoVsync may still resolve to Fifo; only accept it when something else exists.
            if modes.iter().any(|m| *m != Fifo && *m != AutoVsync) {
                Ok(AutoNoVsync)
            } else {
                Err(NoPresentMode)
            }
        },
        Ok,
    )
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    layout: &wgpu::BindGroupLayout,
    entry: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(entry),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// The heartbeat's pipeline: one instanced quad per dot, premultiplied "over" the desk (colour and
/// alpha), so a dot over the outro's opened desk shows over the desktop.
/// Also returns the outro's desk pipeline (a full-screen pass, no blending).
fn heart_pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, format: wgpu::TextureFormat) -> (wgpu::RenderPipeline, wgpu::RenderPipeline) {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("heart.wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("heart.wgsl").into()),
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("heart"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    let over = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    };
    let dots = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("heart"),
        layout: Some(&pl),
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState { color: over, alpha: over }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let desk = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("heart desk"),
        layout: Some(&pl),
        vertex: wgpu::VertexState { module: &module, entry_point: Some("desk_vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("desk_fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    });
    (dots, desk)
}

impl Gpu {
    /// Sets up device and pipelines; the surface is configured by the first `resize`. `translucent`:
    /// prefer a premultiplied-alpha surface (the screensaver fades in over the desktop), else opaque.
    pub fn new(surface: wgpu::Surface<'static>, adapter: wgpu::Adapter, translucent: bool) -> Result<Self, String> {
        let caps = surface.get_capabilities(&adapter);
        let mode = present_mode(&caps.present_modes)
            .map_err(|_| format!("no non-Fifo present mode in {:?}", caps.present_modes))?;
        let (device, queue) = Passes::device(&adapter)?;
        let mut config = surface
            .get_default_config(&adapter, 1, 1)
            .ok_or("surface is not supported by the adapter")?;
        let format = caps.formats.iter().copied().find(|f| !f.is_srgb()).unwrap_or(config.format);
        let view_format = format.remove_srgb_suffix();
        config.format = format;
        config.view_formats = vec![view_format];
        config.present_mode = mode;
        config.alpha_mode = if translucent && caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes[0]
        };
        config.desired_maximum_frame_latency = 1;
        // Lean copies its kept canvas onto the surface (Full's surface stays as it was).
        let lean = crate::tier::of(&adapter) == crate::tier::Tier::Cpu && caps.usages.contains(wgpu::TextureUsages::COPY_DST);
        if lean {
            config.usage |= wgpu::TextureUsages::COPY_DST;
        }
        log::info!("render: {:?} {:?}, view {:?}, alpha {:?}", mode, format, view_format, config.alpha_mode);
        Ok(Self {
            surface,
            config,
            view_format,
            passes: Passes::new(device, queue, view_format),
            adapter_name: adapter.get_info().name,
            lean,
        })
    }

    /// Physical surface size; the field texture follows the logical size.
    pub fn resize(&mut self, width: u32, height: u32, logical: (f32, f32)) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.surface.configure(&self.passes.device, &self.config);
        self.passes.resize(logical);
    }

    /// Shows the backdrop photo's print (or none) from the next frame on.
    pub fn set_photo(&mut self, print: Option<&crate::photo::Print>) {
        self.passes.set_photo(print);
    }

    /// The dot mode's cells for the next frames.
    pub fn set_scene(&mut self, grid: &crate::scene::Grid) {
        self.passes.set_scene(grid);
    }

    /// The surface shows what is under it where the frame is not opaque.
    pub fn translucent(&self) -> bool {
        self.config.alpha_mode == wgpu::CompositeAlphaMode::PreMultiplied
    }

    /// Draws one frame. `before_present` runs just before the present commits the surface.
    /// Returns false when the frame was skipped (nothing committed; the caller retries later).
    pub fn draw(&mut self, u: &Uniforms, before_present: impl FnOnce()) -> bool {
        if self.passes.field.is_none() {
            return false;
        }
        if self.lean && u.scene[1] > 0.5 {
            return self.present(
                |passes, _, texture| {
                    let drawn = passes.render_lean(u, texture, |_| {});
                    log::debug!("lean frame: {drawn:?}");
                },
                before_present,
            );
        }
        self.present(|passes, target, _| passes.render(u, target), before_present)
    }

    /// Draws one heartbeat frame; as `draw`.
    pub fn draw_heart(&mut self, h: &HeartUniforms, before_present: impl FnOnce()) -> bool {
        self.present(|passes, target, _| passes.render_heart(h, target), before_present)
    }

    fn present(&mut self, render: impl FnOnce(&mut Passes, &wgpu::TextureView, &wgpu::Texture), before_present: impl FnOnce()) -> bool {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.passes.device, &self.config);
                return false;
            }
            other => {
                log::debug!("render: frame skipped: {other:?}");
                return false;
            }
        };
        let target = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.view_format),
            ..Default::default()
        });
        render(&mut self.passes, &target, &frame.texture);
        before_present();
        self.passes.queue.present(frame);
        true
    }
}

impl Passes {
    pub fn device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), String> {
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("os-backdrop"),
            required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| format!("request_device: {e}"))
    }

    /// Pipelines whose composite writes `target_format`; the field texture comes with `resize`.
    pub fn new(device: wgpu::Device, queue: wgpu::Queue, target_format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("field.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("field.wgsl").into()),
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uniforms"),
            size: Uniforms::SIZE as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let field_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("field"),
            entries: &[uniform_entry(0)],
        });
        let comp_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("composite"),
            entries: &[
                uniform_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let field_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("field"),
            layout: &field_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("field"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let field_pipe = pipeline(&device, &module, &field_layout, "field_fs", FIELD_FORMAT);
        let comp_pipe = pipeline(&device, &module, &comp_layout, "composite_fs", target_format);
        let photo = photo_texture(&device, &queue, None);
        let scene = scene_texture(&device, 1, 1);
        let scene_view = scene.create_view(&Default::default());
        let heart_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("heart"),
            size: HeartUniforms::SIZE as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let heart_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("heart"),
            layout: &field_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: heart_uniforms.as_entire_binding() }],
        });
        let (heart_pipe, desk_pipe) = heart_pipeline(&device, &field_layout, target_format);
        Self {
            device,
            queue,
            uniforms,
            field_pipe,
            comp_pipe,
            field_group,
            comp_layout,
            sampler,
            field: None,
            photo,
            scene: (scene, (1, 1)),
            scene_view,
            heart_uniforms,
            heart_pipe,
            desk_pipe,
            heart_group,
            lean_pipes: Vec::new(),
            module,
            cells: Vec::new(),
            canvas: None,
            target_format,
        }
    }

    /// Shows `print` (or no photo) from the next frame on.
    pub fn set_photo(&mut self, print: Option<&crate::photo::Print>) {
        self.photo = photo_texture(&self.device, &self.queue, print);
        if let Some((view, _)) = self.field.take() {
            let group = self.comp_group(&view);
            self.field = Some((view, group));
        }
    }

    /// Uploads the dot mode's cells (a new texture only when the grid's size changes).
    pub fn set_scene(&mut self, grid: &crate::scene::Grid) {
        let dims = (grid.cols, grid.rows);
        if self.scene.1 != dims {
            let tex = scene_texture(&self.device, dims.0, dims.1);
            self.scene_view = tex.create_view(&Default::default());
            self.scene = (tex, dims);
            if let Some((view, _)) = self.field.take() {
                let group = self.comp_group(&view);
                self.field = Some((view, group));
            }
        }
        self.cells.clone_from(&grid.cells);
        let data: Vec<u8> = grid.cells.iter().flatten().copied().collect();
        let size = wgpu::Extent3d { width: dims.0, height: dims.1, depth_or_array_layers: 1 };
        self.queue.write_texture(
            self.scene.0.as_image_copy(),
            &data,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(dims.0 * 4), rows_per_image: Some(dims.1) },
            size,
        );
    }

    fn comp_group(&self, field: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composite"),
            layout: &self.comp_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(field) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&self.photo) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&self.scene_view) },
            ],
        })
    }

    /// The field texture for this logical size.
    pub fn resize(&mut self, logical: (f32, f32)) {
        let size = wgpu::Extent3d {
            width: (logical.0 / CELL).ceil().max(1.0) as u32,
            height: (logical.1 / CELL).ceil().max(1.0) as u32,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("field"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FIELD_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let group = self.comp_group(&view);
        self.field = Some((view, group));
    }

    /// Encodes and submits both passes, the composite into `target`; `extra` adds commands after
    /// them (a readback). Nothing happens before the first `resize`.
    pub fn render_with(&self, u: &Uniforms, target: &wgpu::TextureView, extra: impl FnOnce(&mut wgpu::CommandEncoder)) {
        let Some((field_view, comp_group)) = &self.field else { return };
        self.queue.write_buffer(&self.uniforms, 0, &u.bytes());
        let mut enc = self.device.create_command_encoder(&Default::default());
        for (view, pipe, group) in [
            (field_view, &self.field_pipe, &self.field_group),
            (target, &self.comp_pipe, comp_group),
        ] {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
        extra(&mut enc);
        self.queue.submit(Some(enc.finish()));
    }

    pub fn render(&self, u: &Uniforms, target: &wgpu::TextureView) {
        self.render_with(u, target, |_| {});
    }

    /// Encodes and submits one heartbeat pass into `target` (the desk cleared at the fade, then the
    /// dots); `extra` as in `render_with`.
    pub fn render_heart_with(&self, h: &HeartUniforms, target: &wgpu::TextureView, extra: impl FnOnce(&mut wgpu::CommandEncoder)) {
        self.queue.write_buffer(&self.heart_uniforms, 0, &h.bytes());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let [r, g, b, a] = h.clear().map(f64::from);
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("heart"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_bind_group(0, &self.heart_group, &[]);
            if h.leaving() {
                pass.set_pipeline(&self.desk_pipe);
                pass.draw(0..3, 0..1);
            }
            if h.grid[2] > 0.0 && h.grid[1] > 0.0 {
                pass.set_pipeline(&self.heart_pipe);
                pass.set_bind_group(0, &self.heart_group, &[]);
                pass.draw(0..6, 0..h.dots());
            }
        }
        extra(&mut enc);
        self.queue.submit(Some(enc.finish()));
    }

    /// A Lean dot-mode frame: the cells that changed since the last frame (or the whole frame, see
    /// `WHOLE_SHARE` and `overlay`) drawn into the kept canvas, which is then copied onto `target`.
    /// `extra` as in `render_with`.
    pub fn render_lean(&mut self, u: &Uniforms, target: &wgpu::Texture, extra: impl FnOnce(&mut wgpu::CommandEncoder)) -> LeanDraw {
        let Some((field_view, comp_group)) = &self.field else { return LeanDraw::Whole };
        let size = (target.width(), target.height());
        let cols = self.scene.1 .0.max(1);
        if self.canvas.as_ref().is_none_or(|c| c.size != size) {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("lean canvas"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.target_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let instances = instance_buffer(&self.device, 1024);
            self.canvas = Some(Canvas { texture, view, size, overlay: Vec::new(), cells: Vec::new(), instances, capacity: 1024 });
        }
        let spec = LeanKey::of(u);
        if !self.lean_pipes.iter().any(|p| p.0 == spec) {
            let whole = lean_pipeline(&self.device, &self.module, &self.comp_layout, self.target_format, spec, false);
            let cells = lean_pipeline(&self.device, &self.module, &self.comp_layout, self.target_format, spec, true);
            self.lean_pipes.push((spec, whole, cells));
        }
        let (_, lean_pipe, cell_pipe) = self.lean_pipes.iter().find(|p| p.0 == spec).expect("pipeline");
        let canvas = self.canvas.as_mut().expect("canvas");
        let key = overlay(u);
        // Rings and ripples move the marks every frame; a turned grid's cells are not screen-aligned.
        let waves = u.ripple[3] > 0.0 || u.ring[3] > 0.0;
        let same = canvas.overlay == key && canvas.cells.len() == self.cells.len() && !waves && u.scene[3] == 0.0;
        let runs = if same { runs(&canvas.cells, &self.cells, cols) } else { Vec::new() };
        let cells: u32 = runs.iter().map(|r| r[2]).sum();
        let whole = !same || cells as f32 > self.cells.len() as f32 * WHOLE_SHARE;
        self.queue.write_buffer(&self.uniforms, 0, &u.bytes());
        let mut enc = self.device.create_command_encoder(&Default::default());
        let pass = |enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, load: wgpu::LoadOp<wgpu::Color>| {
            enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lean"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            })
            .forget_lifetime()
        };
        let drew = if whole {
            // The field texture carries the marks' shade and the edge light's falloff.
            let mut p = pass(&mut enc, field_view, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
            p.set_pipeline(&self.field_pipe);
            p.set_bind_group(0, &self.field_group, &[]);
            p.draw(0..3, 0..1);
            drop(p);
            let mut p = pass(&mut enc, &canvas.view, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
            p.set_pipeline(lean_pipe);
            p.set_bind_group(0, comp_group, &[]);
            p.draw(0..3, 0..1);
            drop(p);
            canvas.overlay = key;
            LeanDraw::Whole
        } else {
            if !runs.is_empty() {
                let bytes: Vec<u8> = runs.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
                if bytes.len() as u64 > canvas.capacity {
                    canvas.capacity = (bytes.len() as u64).next_power_of_two();
                    canvas.instances = instance_buffer(&self.device, canvas.capacity);
                }
                self.queue.write_buffer(&canvas.instances, 0, &bytes);
                let mut p = pass(&mut enc, &canvas.view, wgpu::LoadOp::Load);
                p.set_pipeline(cell_pipe);
                p.set_bind_group(0, comp_group, &[]);
                p.set_vertex_buffer(0, canvas.instances.slice(..bytes.len() as u64));
                p.draw(0..6, 0..runs.len() as u32);
            }
            LeanDraw::Cells { cells, runs: runs.len() as u32 }
        };
        canvas.cells.clone_from(&self.cells);
        enc.copy_texture_to_texture(
            canvas.texture.as_image_copy(),
            target.as_image_copy(),
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        );
        extra(&mut enc);
        self.queue.submit(Some(enc.finish()));
        drew
    }

    pub fn render_heart(&self, h: &HeartUniforms, target: &wgpu::TextureView) {
        self.render_heart_with(h, target, |_| {});
    }
}

/// A Lean pipeline (`lean_fs` specialised by `key`, no blending): the whole frame (a full-screen
/// triangle), or with `cells` one quad per run of changed cells (field.wgsl `cell_vs`).
fn lean_pipeline(device: &wgpu::Device, module: &wgpu::ShaderModule, layout: &wgpu::BindGroupLayout, format: wgpu::TextureFormat, key: LeanKey, cells: bool) -> wgpu::RenderPipeline {
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("lean"), bind_group_layouts: &[Some(layout)], immediate_size: 0 });
    let constants = key.constants();
    let runs = [Some(wgpu::VertexBufferLayout {
        array_stride: 12,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &[wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32x3, offset: 0, shader_location: 0 }],
    })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("lean"),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(if cells { "cell_vs" } else { "vs" }),
            compilation_options: Default::default(),
            buffers: if cells { &runs } else { &[] },
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("lean_fs"),
            compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn instance_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: Some("cells"), size, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
}

fn scene_texture(device: &wgpu::Device, w: u32, h: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene"),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// The photo's mask as an R8 texture (a blank texel without one).
fn photo_texture(device: &wgpu::Device, queue: &wgpu::Queue, print: Option<&crate::photo::Print>) -> wgpu::TextureView {
    let (w, h, data) = print.map_or((1, 1, &[0u8][..]), |p| (p.w, p.h, &p.mask[..]));
    let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("photo"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        data,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w), rows_per_image: Some(h) },
        size,
    );
    texture.create_view(&Default::default())
}

#[cfg(test)]
mod tests {
    use wgpu::naga;

    #[test]
    fn the_shader_prints_the_photo_as_photo_rs_says() {
        let src = include_str!("field.wgsl");
        let [paper, dark] = crate::photo::INK;
        assert!(src.contains(&format!("const PHOTO_DOT: f32 = {:.1};", crate::photo::DOT)));
        assert!(src.contains(&format!("const PHOTO_INK: vec2f = vec2f({paper:.2}, {dark:.2});")));
        assert!(src.contains(&format!("const PAPER_DOT_INK: f32 = {:.1};", crate::still::PAPER_DOT_INK)), "the grille prints as still.rs does");
    }

    #[test]
    fn changed_cells_merge_into_runs_along_a_row() {
        let (a, b) = ([0u8; 4], [1u8; 4]);
        // 4 × 2: row 0 changes at 1, 2 and 3; row 1 at 0 and 2.
        let drawn = vec![a; 8];
        let now = vec![a, b, b, b, b, a, b, a];
        assert_eq!(super::runs(&drawn, &now, 4), vec![[1, 0, 3], [0, 1, 1], [2, 1, 1]], "a run never wraps to the next row");
        assert!(super::runs(&now, &now, 4).is_empty());
    }

    #[test]
    fn the_lean_overlay_ignores_the_light_but_not_the_marks_or_the_edge() {
        let mut u = crate::params::Uniforms::default();
        let key = super::overlay(&u);
        u.misc[0] = 3.0;
        u.pools[1] = [1.0, 2.0, 3.0, 4.0];
        u.alpha[0] = 0.5;
        assert_eq!(super::overlay(&u), key, "the light's drift does not redraw the frame");
        let changes: [fn(&mut crate::params::Uniforms); 4] = [|u| u.edge[0] = 0.2, |u| u.marks[2] = 1.0, |u| u.scene[0] = 12.0, |u| u.ring[3] = 1.0];
        for f in changes {
            let mut v = u;
            f(&mut v);
            assert_ne!(super::overlay(&v), key);
        }
    }

    /// The Lean budget: every dot mode moving at its `Mode::lean_fps` on a CPU rasteriser at
    /// 1920 × 1080 stays under 1% of one core, counting the process' CPU time on every thread
    /// (llvmpipe's included): the scene's step, the redrawn cells and the copy to the target, but
    /// not the compositor's share. Needs lavapipe or llvmpipe:
    /// `WGPU_BACKEND=vulkan VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json LP_NUM_THREADS=4
    /// cargo test --release -- --ignored lean_scenes_stay_in_budget --nocapture`.
    #[test]
    #[ignore]
    fn lean_scenes_stay_in_budget() {
        use crate::scene::{pulse::Activity, Engine, Inks, Mode, Setting, Tone, Tones};
        let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::VULKAN | wgpu::Backends::GL);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
        let adapters = pollster::block_on(instance.enumerate_adapters(backends));
        let Some(adapter) = adapters.into_iter().find(|a| crate::tier::of(a) == crate::tier::Tier::Cpu) else {
            println!("no CPU rasteriser here: nothing measured");
            return;
        };
        println!("{}", adapter.get_info().name);
        let (w, h) = (1920u32, 1080u32);
        let (device, queue) = super::Passes::device(&adapter).unwrap();
        let mut passes = super::Passes::new(device, queue, wgpu::TextureFormat::Rgba8Unorm);
        passes.resize((w as f32, h as f32));
        let target = passes.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let readback = passes.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(w * h * 4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        // The target's pixels (1920 × 4 bytes a row is already copy-aligned).
        let read = |p: &super::Passes| -> Vec<u8> {
            let mut enc = p.device.create_command_encoder(&Default::default());
            enc.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &readback, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) } },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            p.queue.submit(Some(enc.finish()));
            readback.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
            p.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let px = readback.get_mapped_range(..).unwrap().to_vec();
            readback.unmap();
            px
        };
        let mut field = crate::params::Field::new(crate::tier::Tier::Cpu);
        field.resize(w as f32, h as f32);
        // The shell's tile grid, so the crop marks are drawn as on a desktop.
        let grid = crate::ipc::Grid { x: 93.0, y: 69.0, dx: 222.0, dy: 182.0, cols: 8, top: 60.0, edit: false };
        assert!(field.apply(&crate::ipc::ClientMsg::Grid(grid), 0.0).redraw);
        let wait = |p: &super::Passes| p.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let mut over = Vec::new();
        for m in Mode::ALL.into_iter().filter(|m| *m != Mode::Heartbeat) {
            for theme in [crate::heartbeat::Palette::Paper, crate::heartbeat::Palette::Graphite] {
                let mut e = Engine::new(Setting { mode: m, motion: 1.0, inks: Inks::Theme, tone: Tone::Auto }, Tones::of(theme));
                e.lean = true;
                e.resize(w, h, 1.0);
                e.set_agent(Activity::Tool);
                let fps = e.fps();
                assert!(fps > 0.0 && fps <= 2.0, "{m:?}: Lean is stop-motion");
                let frame = |e: &mut Engine, passes: &mut super::Passes, t: f32| {
                    e.frame(t);
                    passes.set_scene(e.grid());
                    let mut u = field.uniforms(t, 1.0);
                    (u.scene, u.ground) = e.uniforms();
                    let drawn = passes.render_lean(&u, &target, |_| {});
                    wait(passes);
                    drawn
                };
                // The first frame is a whole one (as after a mode change); then a minute of frames.
                frame(&mut e, &mut passes, 0.0);
                let n = 60;
                let (mut whole, mut cells) = (0, 0u64);
                let cpu0 = crate::shot::cpu_secs();
                for i in 1..=n {
                    match frame(&mut e, &mut passes, i as f32 / fps) {
                        super::LeanDraw::Whole => whole += 1,
                        super::LeanDraw::Cells { cells: c, .. } => cells += u64::from(c),
                    }
                }
                let ms = (crate::shot::cpu_secs() - cpu0) * 1000.0 / n as f64;
                let share = ms * fps as f64 / 1000.0 * 100.0;
                // A minute of redrawn cells shows what one whole frame of the same state shows.
                let kept = read(&passes);
                passes.canvas = None;
                let mut u = field.uniforms(n as f32 / fps, 1.0);
                (u.scene, u.ground) = e.uniforms();
                assert_eq!(passes.render_lean(&u, &target, |_| {}), super::LeanDraw::Whole);
                wait(&passes);
                let fresh = read(&passes);
                let differ = kept.chunks_exact(4).zip(fresh.chunks_exact(4)).filter(|(a, b)| a != b).count();
                assert_eq!(differ, 0, "{m:?} {theme:?}: the kept canvas differs from a whole frame in {differ} px");
                println!("{:14} {theme:9?}: {ms:6.2} ms CPU/frame at {fps} fps = {share:.2}% of a core ({whole} whole frames, {:.0} cells/frame)", m.key(), cells as f64 / n as f64);
                if share >= 1.0 {
                    over.push(format!("{m:?} {theme:?}: {share:.2}%"));
                }
            }
        }
        assert!(over.is_empty(), "over 1% of a core: {over:?}");
    }

    #[test]
    fn shader_parses_and_validates() {
        let module = naga::front::wgsl::parse_str(include_str!("field.wgsl")).unwrap_or_else(|e| panic!("{e}"));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
    }
}
