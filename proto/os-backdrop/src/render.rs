//! The wgpu renderer: the field pass into a logical/6 Rgba16Float texture, then the composite
//! pass onto the layer surface (`Gpu`), or onto a texture for `os-backdrop shot` (`Passes`). Present mode is Mailbox, else Immediate, else AutoNoVsync —
//! never Fifo, which blocks inside Mesa's Wayland WSI once frame callbacks stop (§3.1).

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
}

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
        log::info!("render: {:?} {:?}, view {:?}, alpha {:?}", mode, format, view_format, config.alpha_mode);
        Ok(Self {
            surface,
            config,
            view_format,
            passes: Passes::new(device, queue, view_format),
            adapter_name: adapter.get_info().name,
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
        self.present(|passes, target| passes.render(u, target), before_present)
    }

    /// Draws one heartbeat frame; as `draw`.
    pub fn draw_heart(&mut self, h: &HeartUniforms, before_present: impl FnOnce()) -> bool {
        self.present(|passes, target| passes.render_heart(h, target), before_present)
    }

    fn present(&mut self, render: impl FnOnce(&Passes, &wgpu::TextureView), before_present: impl FnOnce()) -> bool {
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
        render(&self.passes, &target);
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

    pub fn render_heart(&self, h: &HeartUniforms, target: &wgpu::TextureView) {
        self.render_heart_with(h, target, |_| {});
    }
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
    fn shader_parses_and_validates() {
        let module = naga::front::wgsl::parse_str(include_str!("field.wgsl")).unwrap_or_else(|e| panic!("{e}"));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}"));
    }
}
