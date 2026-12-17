//! GPU compositor on wgpu (Metal on macOS, DirectX 12 or Vulkan on Windows).
//!
//! Mirrors [`crate::Compositor`] exactly: the same layout maths
//! ([`crate::layout::place`], [`Motion::camera`]) and the same transition
//! timing ([`crate::transition::ease`]), so both paths produce the same
//! picture and can be compared in tests. The work is done as alpha-blended
//! textured quads (`quad.wgsl`):
//!
//! 1. each visible clip is drawn into its own frame-sized texture (fit,
//!    cover, rotation and Ken Burns are one destination rectangle);
//! 2. a transition combines the two clip textures (alpha, offset, scissor
//!    or scale) into the output texture;
//! 3. the output is read back as an RGBA [`Frame`] for the preview image
//!    and the encoder.
//!
//! Stills are uploaded once with a mipmap chain so strong downscaling stays
//! sharp; video frames reuse one texture per video. Validation errors are
//! logged, never panics.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bytemuck::{Pod, Zeroable};
use clipforge_core::project::{Clip, ClipSource, Motion, Quarter, TransitionKind};
use clipforge_core::timeline::entry_overlap;
use clipforge_core::{Fit, MediaId, Project, Ticks};

use crate::colour;
use crate::draw::RectF;
use crate::frame::{Frame, Frame16};
use crate::quality::RenderQuality;
use crate::source::{HlgImage, SourceImage, SourceProvider};
use crate::text::{TextImage, TextRenderer, text_draw};
use crate::transition::{ease, opening_colour};
use crate::{FrameRenderer, PLACEHOLDER_RGB};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Targets of the HDR (HLG) render path: enough precision for 10-bit output.
const HDR_TARGET: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Uniform slots per frame (each 256 bytes, the dynamic offset alignment).
/// Letter-by-letter text motions draw one piece per moving letter.
const SLOTS: u64 = 1024;
const SLOT_SIZE: u64 = 256;
/// Upper bound for cached still textures (bytes, including mip chains).
const STILL_BUDGET: u64 = 768 * 1024 * 1024;
/// Default upper bound for cached video textures (one per video; a 4K
/// export over hundreds of clips would otherwise keep them all).
const VIDEO_BUDGET: u64 = 512 * 1024 * 1024;

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct QuadUniform {
    dst: [f32; 4],
    uv: [f32; 4],
    colour: [f32; 4],
    params: [f32; 4],
    /// cos, sin of a clockwise turn around the centre; half the target size.
    xf: [f32; 4],
}

/// A texture the shader can sample, with its bind group.
struct Sampled {
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    size: (u32, u32),
    bytes: u64,
    /// Holds HLG pixels (an HDR video frame); otherwise SDR, which the HDR
    /// path converts in the shader.
    hlg: bool,
}

/// Identity of the frame a video texture holds.
enum FrameId {
    Sdr(Arc<Vec<u8>>),
    Hlg(Arc<Vec<u16>>),
}

/// A frame-sized render target that can also be sampled.
struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bind_group: wgpu::BindGroup,
}

struct CachedStill {
    sampled: Sampled,
    last_used: u64,
}

struct CachedVideo {
    sampled: Sampled,
    last_used: u64,
    /// The uploaded frame, to skip re-uploading repeats. Holding the `Arc`
    /// (not just its address) matters: once a frame is freed the allocator
    /// may hand its address to the next one, and a stale picture would stick.
    frame: FrameId,
}

/// Text blocks uploaded recently; the `Arc` identifies the rendered image
/// (the text renderer hands out the same `Arc` for the same text).
const TEXT_TEXTURES: usize = 16;

struct State {
    text_textures: Vec<(Arc<TextImage>, Sampled)>,
    stills: HashMap<(MediaId, u64, u32, u32), CachedStill>,
    videos: HashMap<MediaId, CachedVideo>,
    still_bytes: u64,
    video_bytes: u64,
    video_budget: u64,
    clock: u64,
    /// Frame-sized targets for (width, height, HDR).
    targets: Option<((u32, u32, bool), [Target; 3])>,
    readback: Option<(u64, wgpu::Buffer)>,
}

/// wgpu-based implementation of [`FrameRenderer`].
pub struct GpuCompositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_name: String,
    pipeline: wgpu::RenderPipeline,
    /// Same shader into 16-bit float targets (HDR output).
    pipeline_hdr: wgpu::RenderPipeline,
    /// Texture format of HLG video frames: 16-bit normalised where the GPU
    /// supports it, else half float (converted on upload).
    hlg_format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    /// 1 × 1 white texture for solid draws (set right after construction).
    white: Option<Sampled>,
    text: TextRenderer,
    state: Mutex<State>,
}

impl std::fmt::Debug for GpuCompositor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuCompositor")
            .field("adapter", &self.adapter_name)
            .finish()
    }
}

/// What a source lookup wants: a still near this long edge, or the video
/// frame at this source time.
#[derive(Copy, Clone)]
enum Want {
    Still(u32),
    Video(Ticks),
}

/// A scissor rectangle in frame pixels: x, y, width, height.
type Scissor = (u32, u32, u32, u32);

/// What a transition blends from: an outgoing clip (index, local time) or,
/// with `None`, the opening colour of the first clip's transition.
type BlendFrom = Option<(usize, Ticks)>;

/// The whole picture as a uv rectangle.
const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// One draw in a pass.
#[derive(Copy, Clone)]
enum Paint<'a> {
    /// Sample a texture into a destination rectangle (frame pixels).
    Texture {
        bind_group: &'a wgpu::BindGroup,
        dst: RectF,
        rotate: Quarter,
        /// The part of the turned picture drawn (x0, y0, x1, y1 in
        /// fractions); `[0, 0, 1, 1]` is the whole.
        uv: [f32; 4],
        /// Clockwise radians about the centre of `dst`.
        rotation: f64,
        alpha: f32,
        scissor: Option<Scissor>,
        /// The texture holds SDR pixels (converted to HLG in HDR output).
        sdr: bool,
    },
    /// A part of a texture (`uv`), turned around the centre of `dst` by
    /// `rotation` radians clockwise (text pieces).
    Piece {
        bind_group: &'a wgpu::BindGroup,
        dst: RectF,
        uv: [f32; 4],
        rotation: f64,
        alpha: f32,
        scissor: Option<Scissor>,
    },
    /// A solid colour over the whole target.
    Solid { rgb: [u8; 3], alpha: f32 },
    /// A solid colour in a rectangle (a collage cell still loading, a text
    /// box).
    Fill {
        bind_group: &'a wgpu::BindGroup,
        dst: RectF,
        rgb: [u8; 3],
        alpha: f32,
        scissor: Option<Scissor>,
    },
}

impl GpuCompositor {
    /// Opens the best adapter. `None` if the machine has no usable GPU (or
    /// only a software adapter is requested and missing).
    #[must_use]
    pub fn new() -> Option<GpuCompositor> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()?;
        let info = adapter.get_info();
        let features = adapter.features() & wgpu::Features::TEXTURE_FORMAT_16BIT_NORM;
        let hlg_format = if features.contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM) {
            wgpu::TextureFormat::Rgba16Unorm
        } else {
            wgpu::TextureFormat::Rgba16Float
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("clipforge compositor"),
            required_features: features,
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .ok()?;
        device.on_uncaptured_error(Arc::new(|e: wgpu::Error| {
            tracing::error!(error = %e, "GPU validation error");
        }));
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("quad"),
            source: wgpu::ShaderSource::Wgsl(include_str!("quad.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("quad"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<QuadUniform>() as u64
                        ),
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("quad"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let make_pipeline = |format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("quad"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline = make_pipeline(FORMAT);
        let pipeline_hdr = make_pipeline(HDR_TARGET);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("quad uniforms"),
            size: SLOTS * SLOT_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut gpu = GpuCompositor {
            white: None,
            text: TextRenderer::new(),
            device,
            queue,
            adapter_name: format!("{} ({:?})", info.name, info.backend),
            pipeline,
            pipeline_hdr,
            hlg_format,
            layout,
            sampler,
            uniforms,
            state: Mutex::new(State {
                text_textures: Vec::new(),
                stills: HashMap::new(),
                videos: HashMap::new(),
                still_bytes: 0,
                video_bytes: 0,
                video_budget: VIDEO_BUDGET,
                clock: 0,
                targets: None,
                readback: None,
            }),
        };
        gpu.white = Some(gpu.upload(
            &SourceImage {
                width: 1,
                height: 1,
                rgba: Arc::new(vec![255; 4]),
            },
            false,
        ));
        tracing::info!(adapter = %gpu.adapter_name, "GPU compositor ready");
        Some(gpu)
    }

    /// Name and backend of the adapter in use, for logs and the UI.
    #[must_use]
    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    fn bind_group(&self, view: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.uniforms,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<QuadUniform>() as u64),
                    }),
                },
            ],
        })
    }

    /// Uploads an image; with `mips`, also builds the mipmap chain.
    fn upload(&self, img: &SourceImage, mips: bool) -> Sampled {
        let (w, h) = (img.width.max(1), img.height.max(1));
        let levels = if mips {
            32 - w.max(h).leading_zeros()
        } else {
            1
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("source"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        self.write_level0(&texture, img);
        if levels > 1 {
            self.build_mips(&texture, levels);
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = self.bind_group(&view);
        let bytes = u64::from(w) * u64::from(h) * 4 * if levels > 1 { 4 } else { 3 } / 3;
        Sampled {
            _texture: texture,
            bind_group,
            size: (w, h),
            bytes,
            hlg: false,
        }
    }

    /// Uploads a 16-bit HLG video frame (no mipmaps).
    fn upload_hlg(&self, img: &HlgImage) -> Sampled {
        let (w, h) = (img.width.max(1), img.height.max(1));
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hlg source"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.hlg_format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.write_hlg(&texture, img);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = self.bind_group(&view);
        Sampled {
            _texture: texture,
            bind_group,
            size: (w, h),
            bytes: u64::from(w) * u64::from(h) * 8,
            hlg: true,
        }
    }

    fn write_hlg(&self, texture: &wgpu::Texture, img: &HlgImage) {
        let expected = img.width as usize * img.height as usize * 4;
        if img.rgba16.len() < expected {
            return;
        }
        let samples = &img.rgba16[..expected];
        let bytes: Vec<u8> = if self.hlg_format == wgpu::TextureFormat::Rgba16Unorm {
            bytemuck::cast_slice(samples).to_vec()
        } else {
            // Half floats for GPUs without 16-bit normalised textures.
            samples
                .iter()
                .flat_map(|v| f32_to_f16(f32::from(*v) / 65_535.0).to_le_bytes())
                .collect()
        };
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(img.width * 8),
                rows_per_image: Some(img.height),
            },
            wgpu::Extent3d {
                width: img.width,
                height: img.height,
                depth_or_array_layers: 1,
            },
        );
    }

    fn write_level0(&self, texture: &wgpu::Texture, img: &SourceImage) {
        let expected = img.width as usize * img.height as usize * 4;
        if img.rgba.len() < expected {
            return;
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &img.rgba[..expected],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(img.width * 4),
                rows_per_image: Some(img.height),
            },
            wgpu::Extent3d {
                width: img.width,
                height: img.height,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Box-filters each level from the previous one with the quad pipeline.
    fn build_mips(&self, texture: &wgpu::Texture, levels: u32) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("mips"),
            });
        let full = RectF {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        let mut uniforms = Vec::new();
        for level in 1..levels {
            let src = texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level - 1,
                mip_level_count: Some(1),
                ..Default::default()
            });
            let dst = texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            });
            let bg = self.bind_group(&src);
            // Uniform slots are reused per level via separate submits below.
            uniforms.push((bg, dst));
        }
        for (i, (bg, dst)) in uniforms.iter().enumerate() {
            let slot = (i as u64) % SLOTS;
            self.queue.write_buffer(
                &self.uniforms,
                slot * SLOT_SIZE,
                bytemuck::bytes_of(&quad(full, 1, 1, Quarter::None, 1.0, None, false)),
            );
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("mip"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: dst,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.pipeline);
                #[allow(clippy::cast_possible_truncation)]
                pass.set_bind_group(0, bg, &[(slot * SLOT_SIZE) as u32]);
                pass.draw(0..4, 0..1);
            }
            // Each level needs its own uniform contents before the next write.
            if (i as u64 + 1).is_multiple_of(SLOTS) {
                self.queue.submit(Some(
                    std::mem::replace(
                        &mut encoder,
                        self.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("mips"),
                            }),
                    )
                    .finish(),
                ));
            }
        }
        self.queue.submit(Some(encoder.finish()));
    }

    fn make_targets(&self, w: u32, h: u32, hdr: bool) -> [Target; 3] {
        let make = |label| {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: if hdr { HDR_TARGET } else { FORMAT },
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = self.bind_group(&view);
            Target {
                texture,
                view,
                bind_group,
            }
        };
        [make("clip a"), make("clip b"), make("output")]
    }

    /// Records one pass: clear to `clear` (or keep the target with `None`),
    /// then the paints in order.
    #[allow(clippy::too_many_arguments)]
    fn pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        clear: Option<[u8; 3]>,
        paints: &[Paint<'_>],
        slot: &mut u64,
        hdr: bool,
    ) {
        let load = match clear {
            Some(clear) => {
                let sdr = clear.map(|c| f32::from(c) / 255.0);
                // Clear colours are SDR (backgrounds, placeholders).
                let c = if hdr { colour::sdr_to_hlg(sdr) } else { sdr };
                wgpu::LoadOp::Clear(wgpu::Color {
                    r: f64::from(c[0]),
                    g: f64::from(c[1]),
                    b: f64::from(c[2]),
                    a: 1.0,
                })
            }
            None => wgpu::LoadOp::Load,
        };
        // The uniform ring holds `SLOTS` draws per submit: when it is full,
        // the pass ends, the work so far is submitted (its uniform writes
        // apply before it runs), and a new pass goes on from slot 0 on top
        // of what is drawn (as the mips do).
        let mut load = load;
        let mut start = 0;
        loop {
            let mut resume = None;
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("compose"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(if hdr {
                    &self.pipeline_hdr
                } else {
                    &self.pipeline
                });
                for (i, paint) in paints.iter().enumerate().skip(start) {
                    if *slot >= SLOTS {
                        resume = Some(i);
                        break;
                    }
                    let (bind_group, uniform, scissor) = match *paint {
                        Paint::Texture {
                            bind_group,
                            dst,
                            rotate,
                            uv,
                            rotation,
                            alpha,
                            scissor,
                            sdr,
                        } => {
                            let mut u = quad(dst, size.0, size.1, rotate, alpha, None, hdr && sdr);
                            u.uv = uv;
                            turn(&mut u, rotation);
                            (bind_group, u, scissor)
                        }
                        Paint::Piece {
                            bind_group,
                            dst,
                            uv,
                            rotation,
                            alpha,
                            scissor,
                        } => {
                            let mut u = quad(dst, size.0, size.1, Quarter::None, alpha, None, hdr);
                            u.uv = uv;
                            turn(&mut u, rotation);
                            (bind_group, u, scissor)
                        }
                        Paint::Fill {
                            bind_group,
                            dst,
                            rgb,
                            alpha,
                            scissor,
                        } => (
                            bind_group,
                            quad(dst, size.0, size.1, Quarter::None, alpha, Some(rgb), hdr),
                            scissor,
                        ),
                        Paint::Solid { rgb, alpha } => {
                            let Some(white) = self.white.as_ref() else {
                                continue;
                            };
                            let full = RectF {
                                x: 0.0,
                                y: 0.0,
                                width: f64::from(size.0),
                                height: f64::from(size.1),
                            };
                            (
                                &white.bind_group,
                                quad(full, size.0, size.1, Quarter::None, alpha, Some(rgb), hdr),
                                None,
                            )
                        }
                    };
                    match scissor {
                        Some((_, _, 0, _) | (_, _, _, 0)) => continue,
                        Some((x, y, w, h)) => pass.set_scissor_rect(x, y, w, h),
                        None => pass.set_scissor_rect(0, 0, size.0, size.1),
                    }
                    self.queue.write_buffer(
                        &self.uniforms,
                        *slot * SLOT_SIZE,
                        bytemuck::bytes_of(&uniform),
                    );
                    #[allow(clippy::cast_possible_truncation)]
                    pass.set_bind_group(0, bind_group, &[(*slot * SLOT_SIZE) as u32]);
                    pass.draw(0..4, 0..1);
                    *slot += 1;
                }
            }
            let Some(i) = resume else { return };
            let done = std::mem::replace(
                encoder,
                self.device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("compose"),
                    }),
            );
            self.queue.submit(Some(done.finish()));
            *slot = 0;
            load = wgpu::LoadOp::Load;
            start = i;
        }
    }

    /// Texture for a clip's source at the given time, uploading if needed.
    /// Returns the bind group (by cache key) and the source size.
    #[allow(clippy::too_many_arguments)]
    fn source<'s>(
        &self,
        state: &'s mut State,
        clip: &Clip,
        picture: u64,
        local: Ticks,
        want_edge: u32,
        sources: &dyn SourceProvider,
        hdr: bool,
    ) -> Option<&'s Sampled> {
        let want = match clip.source {
            ClipSource::Photo { .. } => {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let edge = if clip.motion != Motion::None {
                    (f64::from(want_edge) * Motion::SCALE).ceil() as u32
                } else {
                    want_edge
                };
                Want::Still(edge)
            }
            ClipSource::Video { in_point, .. } => Want::Video(in_point + local),
            ClipSource::Title { .. } | ClipSource::Collage { .. } => return None,
        };
        self.source_media(state, clip.media, picture, want, want_edge, sources, hdr)
    }

    /// Texture of a photo (`Want::Still`) or of a video frame at a source
    /// time, uploading if needed.
    #[allow(clippy::too_many_arguments)]
    fn source_media<'s>(
        &self,
        state: &'s mut State,
        media: MediaId,
        picture: u64,
        want: Want,
        want_edge: u32,
        sources: &dyn SourceProvider,
        hdr: bool,
    ) -> Option<&'s Sampled> {
        match want {
            Want::Still(edge) => {
                let img = sources.still(media, edge)?;
                let key = (media, picture, img.width, img.height);
                state.clock += 1;
                let clock = state.clock;
                if !state.stills.contains_key(&key) {
                    let sampled = self.upload(&img, true);
                    state.still_bytes += sampled.bytes;
                    state.stills.insert(
                        key,
                        CachedStill {
                            sampled,
                            last_used: clock,
                        },
                    );
                    evict_stills(state, key);
                }
                let entry = state.stills.get_mut(&key)?;
                entry.last_used = clock;
                Some(&entry.sampled)
            }
            Want::Video(time) => {
                // HDR output takes HDR videos at full range; everything else
                // (and SDR output) uses the 8-bit frame.
                if hdr && let Some(img) = sources.video_frame_hlg(media, time, want_edge) {
                    let reuse = state.videos.get(&media).is_some_and(|v| {
                        v.sampled.hlg && v.sampled.size == (img.width, img.height)
                    });
                    state.clock += 1;
                    let clock = state.clock;
                    if reuse {
                        if let Some(v) = state.videos.get_mut(&media)
                            && !matches!(&v.frame, FrameId::Hlg(f) if Arc::ptr_eq(f, &img.rgba16))
                        {
                            self.write_hlg(&v.sampled._texture, &img);
                            v.frame = FrameId::Hlg(Arc::clone(&img.rgba16));
                        }
                    } else {
                        let sampled = self.upload_hlg(&img);
                        insert_video(
                            state,
                            media,
                            CachedVideo {
                                sampled,
                                last_used: clock,
                                frame: FrameId::Hlg(Arc::clone(&img.rgba16)),
                            },
                        );
                    }
                    let v = state.videos.get_mut(&media)?;
                    v.last_used = clock;
                    return Some(&v.sampled);
                }
                let img = sources.video_frame(media, time, want_edge)?;
                let reuse = state
                    .videos
                    .get(&media)
                    .is_some_and(|v| !v.sampled.hlg && v.sampled.size == (img.width, img.height));
                state.clock += 1;
                let clock = state.clock;
                if reuse {
                    if let Some(v) = state.videos.get_mut(&media)
                        && !matches!(&v.frame, FrameId::Sdr(f) if Arc::ptr_eq(f, &img.rgba))
                    {
                        self.write_level0(&v.sampled._texture, &img);
                        v.frame = FrameId::Sdr(Arc::clone(&img.rgba));
                    }
                } else {
                    let sampled = self.upload(&img, false);
                    insert_video(
                        state,
                        media,
                        CachedVideo {
                            sampled,
                            last_used: clock,
                            frame: FrameId::Sdr(Arc::clone(&img.rgba)),
                        },
                    );
                }
                let v = state.videos.get_mut(&media)?;
                v.last_used = clock;
                Some(&v.sampled)
            }
        }
    }

    /// The text track over the finished frame in target 2.
    #[allow(clippy::too_many_arguments)]
    fn draw_texts(
        &self,
        state: &mut State,
        project: &Project,
        t: Ticks,
        (w, h): (u32, u32),
        encoder: &mut wgpu::CommandEncoder,
        slot: &mut u64,
        hdr: bool,
    ) {
        let mut draws = Vec::new();
        // Upper lanes are drawn on top.
        for item in clipforge_core::text::paint_order(&project.texts, t) {
            let Some(img) = self.text.image(item, (w, h)) else {
                continue;
            };
            let Some(d) = text_draw(item, &img, t, (w, h)) else {
                continue;
            };
            let (img, d) = self.text.resolve(&img, d);
            let img = Arc::clone(d.source(&img));
            let bg = self.text_texture(state, &img);
            draws.push((bg, img, d));
        }
        if draws.is_empty() {
            return;
        }
        let Some((_, targets)) = state.targets.as_ref() else {
            return;
        };
        #[allow(clippy::cast_possible_truncation)]
        let white = self.white.as_ref().map(|w| &w.bind_group);
        let paints: Vec<Paint<'_>> = draws
            .iter()
            .flat_map(|(bg, img, d)| {
                let backdrop = d
                    .backdrop
                    .as_ref()
                    .zip(white)
                    .map(|(b, white)| Paint::Fill {
                        bind_group: white,
                        dst: b.dst,
                        rgb: [b.colour[0], b.colour[1], b.colour[2]],
                        alpha: f32::from(b.colour[3]) / 255.0 * b.alpha,
                        scissor: b.clip.map(|c| scissor_of(c, w, h)),
                    });
                backdrop.into_iter().chain(d.pieces.iter().map(move |p| {
                    let scissor = p.clip.map(|c| scissor_of(c, w, h));
                    if p.is_whole(img) {
                        Paint::Texture {
                            uv: WHOLE,
                            rotation: 0.0,
                            bind_group: bg,
                            dst: p.dst,
                            rotate: Quarter::None,
                            alpha: p.alpha,
                            scissor,
                            sdr: true,
                        }
                    } else {
                        let (iw, ih) = (f64::from(img.width), f64::from(img.height));
                        Paint::Piece {
                            bind_group: bg,
                            dst: p.dst,
                            uv: [
                                (p.src.x / iw) as f32,
                                (p.src.y / ih) as f32,
                                ((p.src.x + p.src.width) / iw) as f32,
                                ((p.src.y + p.src.height) / ih) as f32,
                            ],
                            rotation: p.rotation,
                            alpha: p.alpha,
                            scissor,
                        }
                    }
                }))
            })
            .collect();
        self.pass(encoder, &targets[2].view, (w, h), None, &paints, slot, hdr);
    }

    /// Bind group of an uploaded text block, uploading it on first use.
    fn text_texture(&self, state: &mut State, img: &Arc<TextImage>) -> wgpu::BindGroup {
        if let Some(pos) = state
            .text_textures
            .iter()
            .position(|(i, _)| Arc::ptr_eq(i, img))
        {
            // Most recently used last.
            let entry = state.text_textures.remove(pos);
            let bg = entry.1.bind_group.clone();
            state.text_textures.push(entry);
            return bg;
        }
        let sampled = self.upload(
            &SourceImage {
                width: img.width,
                height: img.height,
                rgba: Arc::new(img.rgba.clone()),
            },
            false,
        );
        let bg = sampled.bind_group.clone();
        if state.text_textures.len() >= TEXT_TEXTURES {
            state.text_textures.remove(0);
        }
        state.text_textures.push((Arc::clone(img), sampled));
        bg
    }

    /// Copies a target to the CPU: tightly packed rows of `bytes_per_pixel`.
    fn read_back(
        &self,
        state: &mut State,
        texture: &wgpu::Texture,
        w: u32,
        h: u32,
        bytes_per_pixel: u32,
    ) -> Option<Vec<u8>> {
        let row = w * bytes_per_pixel;
        let padded =
            row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let size = u64::from(padded) * u64::from(h);
        if state.readback.as_ref().is_none_or(|(s, _)| *s != size) {
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            state.readback = Some((size, buffer));
        }
        let (_, buffer) = state.readback.as_ref()?;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("readback"),
            });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        if let Err(e) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            tracing::error!(error = %e, "GPU poll failed");
            return None;
        }
        rx.recv().ok()?.ok()?;
        let mut bytes = Vec::with_capacity((row * h) as usize);
        {
            let view = buffer.get_mapped_range(..).ok()?;
            for y in 0..h as usize {
                let start = y * padded as usize;
                bytes.extend_from_slice(&view[start..start + row as usize]);
            }
        }
        buffer.unmap();
        Some(bytes)
    }
}

/// Caches a video texture and drops the least recently used others beyond
/// the video budget (the new one always stays).
fn insert_video(state: &mut State, media: MediaId, video: CachedVideo) {
    state.video_bytes += video.sampled.bytes;
    if let Some(old) = state.videos.insert(media, video) {
        state.video_bytes = state.video_bytes.saturating_sub(old.sampled.bytes);
    }
    while state.video_bytes > state.video_budget && state.videos.len() > 1 {
        let Some(oldest) = state
            .videos
            .iter()
            .filter(|(k, _)| **k != media)
            .min_by_key(|(_, v)| v.last_used)
            .map(|(k, _)| *k)
        else {
            break;
        };
        if let Some(e) = state.videos.remove(&oldest) {
            state.video_bytes = state.video_bytes.saturating_sub(e.sampled.bytes);
        }
    }
}

fn evict_stills(state: &mut State, keep: (MediaId, u64, u32, u32)) {
    while state.still_bytes > STILL_BUDGET && state.stills.len() > 1 {
        let Some(oldest) = state
            .stills
            .iter()
            .filter(|(k, _)| **k != keep)
            .min_by_key(|(_, v)| v.last_used)
            .map(|(k, _)| *k)
        else {
            break;
        };
        if let Some(e) = state.stills.remove(&oldest) {
            state.still_bytes = state.still_bytes.saturating_sub(e.sampled.bytes);
        }
    }
}

/// Uniform for a quad covering `dst` (frame pixels) in a `w × h` target.
/// Turns the quad clockwise by `rotation` radians about its centre.
fn turn(u: &mut QuadUniform, rotation: f64) {
    if rotation != 0.0 {
        #[allow(clippy::cast_possible_truncation)]
        let (sin, cos) = (rotation.sin() as f32, rotation.cos() as f32);
        u.xf[0] = cos;
        u.xf[1] = sin;
    }
}

fn quad(
    dst: RectF,
    w: u32,
    h: u32,
    rotate: Quarter,
    alpha: f32,
    solid: Option<[u8; 3]>,
    convert_to_hlg: bool,
) -> QuadUniform {
    #[allow(clippy::cast_possible_truncation)]
    let nx = |x: f64| (x / f64::from(w) * 2.0 - 1.0) as f32;
    #[allow(clippy::cast_possible_truncation)]
    let ny = |y: f64| (1.0 - y / f64::from(h) * 2.0) as f32;
    let turns = match rotate {
        Quarter::None => 0.0,
        Quarter::Cw90 => 1.0,
        Quarter::Cw180 => 2.0,
        Quarter::Cw270 => 3.0,
    };
    let c = solid.unwrap_or([0, 0, 0]);
    QuadUniform {
        dst: [
            nx(dst.x),
            ny(dst.y),
            nx(dst.x + dst.width),
            ny(dst.y + dst.height),
        ],
        uv: [0.0, 0.0, 1.0, 1.0],
        colour: [
            f32::from(c[0]) / 255.0,
            f32::from(c[1]) / 255.0,
            f32::from(c[2]) / 255.0,
            1.0,
        ],
        params: [
            turns,
            alpha.clamp(0.0, 1.0),
            if solid.is_some() { 1.0 } else { 0.0 },
            if convert_to_hlg { 1.0 } else { 0.0 },
        ],
        #[allow(clippy::cast_precision_loss)]
        xf: [1.0, 0.0, w as f32 / 2.0, h as f32 / 2.0],
    }
}

/// Where a picture lands in `target` (the frame or a collage cell): the
/// destination rectangle, the uv window into the picture as shown and the
/// turn. Same maths as the CPU compositor ([`frame_placement`]).
fn placement_of(
    size: (u32, u32),
    rotate: Quarter,
    target: clipforge_core::transform::Area,
    fit: Fit,
    area: Option<clipforge_core::CropArea>,
    transform: &clipforge_core::Transform,
    camera: (f64, f64, f64),
) -> Option<(RectF, [f32; 4], f64)> {
    let turned = if rotate.swaps_dimensions() {
        (size.1, size.0)
    } else {
        size
    };
    let p = crate::layout::frame_placement(turned, target, fit, area, transform, camera)?;
    #[allow(clippy::cast_possible_truncation)]
    let uv = [
        p.src.x as f32,
        p.src.y as f32,
        (p.src.x + p.src.width) as f32,
        (p.src.y + p.src.height) as f32,
    ];
    let dst = RectF {
        x: p.dst.x,
        y: p.dst.y,
        width: p.dst.width,
        height: p.dst.height,
    };
    Some((dst, uv, p.rotation))
}

impl GpuCompositor {
    /// Changes the memory budget for cached video textures.
    pub fn set_video_budget(&self, bytes: u64) {
        if let Ok(mut s) = self.state.lock() {
            s.video_budget = bytes;
        }
    }

    /// Bytes of video textures currently cached.
    #[must_use]
    pub fn video_cache_bytes(&self) -> u64 {
        self.state.lock().map_or(0, |s| s.video_bytes)
    }

    /// Renders the frame at `t` into the output target and reads it back:
    /// 8-bit RGBA, or with `hdr` half-float RGBA (HLG, BT.2020). `None`
    /// means nothing to draw (beyond the end) or a GPU failure.
    fn compose(
        &self,
        project: &Project,
        t: Ticks,
        quality: RenderQuality,
        sources: &dyn SourceProvider,
        hdr: bool,
    ) -> Option<Vec<u8>> {
        let (w, h) = quality.frame_size(project.settings.aspect);
        let at = clipforge_core::timeline::frame_at(&project.clips, t);
        if at.is_none() && !project.texts.iter().any(|i| i.visible_at(t)) {
            return None;
        }
        let Ok(mut guard) = self.state.lock() else {
            return None;
        };
        let state = &mut *guard;
        if state
            .targets
            .as_ref()
            .is_none_or(|(s, _)| *s != (w, h, hdr))
        {
            state.targets = Some(((w, h, hdr), self.make_targets(w, h, hdr)));
        }
        let want_edge = quality
            .source_edge(clipforge_core::Aspect::Landscape16x9)
            .max(w.max(h));
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        let mut slot = 0u64;

        // Renders a clip into target `idx`; returns false if nothing to draw.
        let draw_clip = |state: &mut State,
                         clip: &Clip,
                         local: Ticks,
                         idx: usize,
                         encoder: &mut wgpu::CommandEncoder,
                         slot: &mut u64| {
            // The clip's own rotation plus its media's library fix.
            let rotate = project.clip_rotation(clip);
            let camera = if clip.is_photo() && clip.motion != Motion::None {
                let d = clip.duration();
                #[allow(clippy::cast_precision_loss)]
                let p = if d > Ticks::ZERO {
                    local.flicks() as f64 / d.flicks() as f64
                } else {
                    0.0
                };
                clip.motion.camera(p)
            } else {
                (1.0, 0.0, 0.0)
            };
            if let ClipSource::Collage { collage, .. } = &clip.source {
                // Every cell: its picture, scissored to the cell, on the
                // collage background.
                let mut cells = Vec::with_capacity(collage.slots.len());
                for (index, (id, cell)) in collage
                    .slots
                    .iter()
                    .zip(collage.rects(f64::from(w), f64::from(h)))
                    .enumerate()
                {
                    let media = project.media_ref(*id);
                    let framing = collage.framing_of(index);
                    let want = match media.map(|m| m.kind) {
                        Some(clipforge_core::RefKind::Video) => Want::Video(local),
                        Some(clipforge_core::RefKind::Photo) => Want::Still(want_edge),
                        _ => continue,
                    };
                    let rotate = media.map_or(Quarter::None, |m| m.rotate).plus(framing.turn);
                    let cell_f = RectF {
                        x: cell.x,
                        y: cell.y,
                        width: cell.width,
                        height: cell.height,
                    };
                    match self
                        .source_media(
                            state,
                            *id,
                            crate::picture_stamp(project, *id),
                            want,
                            want_edge,
                            sources,
                            hdr,
                        )
                        .map(|s| (s.size, s.bind_group.clone(), !s.hlg))
                    {
                        Some((size, bg, sdr)) => {
                            let placed = placement_of(
                                size,
                                rotate,
                                clipforge_core::transform::Area {
                                    x: cell.x,
                                    y: cell.y,
                                    width: cell.width,
                                    height: cell.height,
                                },
                                Fit::Cover,
                                project.crop_for(*id, rotate),
                                &framing.transform,
                                crate::layout::NO_CAMERA,
                            )
                            .map(|(dst, uv, rotation)| (bg, dst, uv, rotation, sdr));
                            cells.push((placed, rotate, cell_f));
                        }
                        None => cells.push((None, rotate, cell_f)),
                    }
                }
                let Some((_, targets)) = state.targets.as_ref() else {
                    return;
                };
                let view = &targets[idx].view;
                let white = self.white.as_ref().map(|w| &w.bind_group);
                let mut paints = Vec::with_capacity(cells.len());
                for (picture, rotate, cell) in &cells {
                    let scissor = Some(scissor_of(*cell, w, h));
                    match (picture, white) {
                        (Some((bg, dst, uv, rotation, sdr)), _) => paints.push(Paint::Texture {
                            uv: *uv,
                            rotation: *rotation,
                            bind_group: bg,
                            dst: *dst,
                            rotate: *rotate,
                            alpha: 1.0,
                            scissor,
                            sdr: *sdr,
                        }),
                        // Not loaded yet: the placeholder colour in the cell.
                        (None, Some(white)) => paints.push(Paint::Fill {
                            bind_group: white,
                            dst: *cell,
                            rgb: PLACEHOLDER_RGB,
                            alpha: 1.0,
                            scissor,
                        }),
                        (None, None) => {}
                    }
                }
                let clear = crate::title_rgb(collage.background);
                self.pass(encoder, view, (w, h), Some(clear), &paints, slot, hdr);
                return;
            }
            let source = self
                .source(
                    state,
                    clip,
                    crate::picture_stamp(project, clip.media),
                    local,
                    want_edge,
                    sources,
                    hdr,
                )
                .map(|s| (s.size, s.bind_group.clone(), !s.hlg));
            let Some((_, targets)) = state.targets.as_ref() else {
                return;
            };
            let view = &targets[idx].view;
            let area = project.crop_for(clip.media, rotate);
            let transform = if clip.is_photo() {
                clip.transform
            } else {
                clipforge_core::Transform::IDENTITY
            };
            // (rectangle, uv, turn) of the one quad: the fit, the crop area,
            // the free transform and the camera (same placement as the CPU).
            let picture = source.and_then(|(size, bg, sdr)| {
                placement_of(
                    size,
                    rotate,
                    clipforge_core::transform::Area {
                        x: 0.0,
                        y: 0.0,
                        width: f64::from(w),
                        height: f64::from(h),
                    },
                    clip.fit,
                    area,
                    &transform,
                    camera,
                )
                .map(|(dst, uv, rotation)| (dst, uv, rotation, bg, sdr))
            });
            let clear = match clip.source {
                ClipSource::Title { background, .. } => crate::title_rgb(background),
                _ if picture.is_some() => [0, 0, 0],
                _ => PLACEHOLDER_RGB,
            };
            let mut paints = Vec::with_capacity(2);
            if let Some((dst, uv, rotation, bg, sdr)) = &picture {
                paints.push(Paint::Texture {
                    uv: *uv,
                    rotation: *rotation,
                    bind_group: bg,
                    dst: *dst,
                    rotate,
                    alpha: 1.0,
                    scissor: None,
                    sdr: *sdr,
                });
            }
            self.pass(encoder, view, (w, h), Some(clear), &paints, slot, hdr);
        };

        if let Some(at) = at {
            let (cur_idx, cur_local) = at.current;
            let current = &project.clips[cur_idx];
            let kind = current.transition_in.kind;
            // First clip or after a gap: the transition plays in from black.
            let opening = entry_overlap(&project.clips, cur_idx);
            // (from, progress, kind to draw); `from` None = the opening colour
            // of the clip's own transition (a fade from a colour is a dissolve).
            let blend: Option<(BlendFrom, f32, TransitionKind)> = if let Some(out) = at.outgoing {
                Some((Some(out), at.progress, kind))
            } else if opening > Ticks::ZERO && cur_local < opening {
                #[allow(clippy::cast_precision_loss)]
                let p = cur_local.flicks() as f32 / opening.flicks() as f32;
                Some((
                    None,
                    p,
                    if kind.is_fade() {
                        TransitionKind::CrossDissolve
                    } else {
                        kind
                    },
                ))
            } else {
                None
            };
            let opening_rgb = opening_colour(kind);

            match blend {
                None => draw_clip(state, current, cur_local, 2, &mut encoder, &mut slot),
                Some((from, p, draw_kind)) => {
                    // `to` into A, `from` into B (or a solid colour).
                    draw_clip(state, current, cur_local, 0, &mut encoder, &mut slot);
                    let from_rgb = match from {
                        Some((i, local)) => {
                            draw_clip(state, &project.clips[i], local, 1, &mut encoder, &mut slot);
                            None
                        }
                        None => Some(opening_rgb),
                    };
                    let (_, targets) = state.targets.as_ref()?;
                    let full = RectF {
                        x: 0.0,
                        y: 0.0,
                        width: f64::from(w),
                        height: f64::from(h),
                    };
                    let to = |dst: RectF, alpha: f32, scissor: Option<Scissor>| Paint::Texture {
                        uv: WHOLE,
                        rotation: 0.0,
                        bind_group: &targets[0].bind_group,
                        dst,
                        rotate: Quarter::None,
                        alpha,
                        scissor,
                        sdr: false,
                    };
                    let from_paint = |dst: RectF| match from_rgb {
                        Some(rgb) => Paint::Solid { rgb, alpha: 1.0 },
                        None => Paint::Texture {
                            uv: WHOLE,
                            rotation: 0.0,
                            bind_group: &targets[1].bind_group,
                            dst,
                            rotate: Quarter::None,
                            alpha: 1.0,
                            scissor: None,
                            sdr: false,
                        },
                    };
                    let paints = transition_paints(draw_kind, p, w, h, full, &to, &from_paint);
                    self.pass(
                        &mut encoder,
                        &targets[2].view,
                        (w, h),
                        Some([0, 0, 0]),
                        &paints,
                        &mut slot,
                        hdr,
                    );
                }
            }
        } else if let Some((_, targets)) = state.targets.as_ref() {
            // Past the clips: black under the text track.
            self.pass(
                &mut encoder,
                &targets[2].view,
                (w, h),
                Some([0, 0, 0]),
                &[],
                &mut slot,
                hdr,
            );
        }
        self.draw_texts(state, project, t, (w, h), &mut encoder, &mut slot, hdr);
        self.queue.submit(Some(encoder.finish()));
        let (key, targets) = state.targets.take()?;
        let bytes = self.read_back(state, &targets[2].texture, w, h, if hdr { 8 } else { 4 });
        state.targets = Some((key, targets));
        bytes
    }
}

impl FrameRenderer for GpuCompositor {
    fn render(
        &self,
        project: &Project,
        t: Ticks,
        quality: RenderQuality,
        sources: &dyn SourceProvider,
    ) -> Frame {
        let (w, h) = quality.frame_size(project.settings.aspect);
        let Some(mut rgba) = self.compose(project, t, quality, sources, false) else {
            return Frame::black(w, h);
        };
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Frame {
            width: w,
            height: h,
            rgba,
        }
    }

    fn render_hlg(
        &self,
        project: &Project,
        t: Ticks,
        quality: RenderQuality,
        sources: &dyn SourceProvider,
    ) -> Option<Frame16> {
        let (w, h) = quality.frame_size(project.settings.aspect);
        let rgba16 = match self.compose(project, t, quality, sources, true) {
            Some(bytes) => bytes
                .as_chunks::<2>()
                .0
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    if i % 4 == 3 {
                        u16::MAX
                    } else {
                        let v = f16_to_f32(u16::from_le_bytes(*b));
                        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                        let q = (v.clamp(0.0, 1.0) * 65_535.0).round() as u16;
                        q
                    }
                })
                .collect(),
            // Nothing to draw: black.
            None => [0, 0, 0, u16::MAX].repeat(w as usize * h as usize),
        };
        Some(Frame16 {
            width: w,
            height: h,
            rgba16,
        })
    }

    fn supports_hlg(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "gpu"
    }
}

/// A frame-pixel rectangle as a scissor, clamped to the frame. Pixel
/// centres decide, like the CPU path.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn scissor_of(c: RectF, w: u32, h: u32) -> Scissor {
    let x0 = (c.x - 0.5).ceil().clamp(0.0, f64::from(w)) as u32;
    let y0 = (c.y - 0.5).ceil().clamp(0.0, f64::from(h)) as u32;
    let x1 = (c.x + c.width - 0.5).ceil().clamp(0.0, f64::from(w)) as u32;
    let y1 = (c.y + c.height - 0.5).ceil().clamp(0.0, f64::from(h)) as u32;
    (x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
}

/// The draws of a transition pass (same timing as `transition::apply`).
fn transition_paints<'a>(
    kind: TransitionKind,
    progress: f32,
    w: u32,
    h: u32,
    full: RectF,
    to: &dyn Fn(RectF, f32, Option<Scissor>) -> Paint<'a>,
    from: &dyn Fn(RectF) -> Paint<'a>,
) -> Vec<Paint<'a>> {
    let p = progress.clamp(0.0, 1.0);
    let shifted = |dx: i64, dy: i64| {
        #[allow(clippy::cast_precision_loss)]
        RectF {
            x: dx as f64,
            y: dy as f64,
            width: full.width,
            height: full.height,
        }
    };
    match kind {
        TransitionKind::Cut => vec![to(full, 1.0, None)],
        TransitionKind::CrossDissolve => vec![from(full), to(full, p, None)],
        TransitionKind::FadeThroughBlack | TransitionKind::FadeThroughWhite => {
            let rgb = if kind == TransitionKind::FadeThroughWhite {
                [255, 255, 255]
            } else {
                [0, 0, 0]
            };
            if p < 0.5 {
                vec![
                    from(full),
                    Paint::Solid {
                        rgb,
                        alpha: p * 2.0,
                    },
                ]
            } else {
                vec![
                    Paint::Solid { rgb, alpha: 1.0 },
                    to(full, (p - 0.5) * 2.0, None),
                ]
            }
        }
        TransitionKind::SlideLeft
        | TransitionKind::SlideRight
        | TransitionKind::SlideUp
        | TransitionKind::SlideDown => {
            let e = f64::from(ease(p));
            let (fw, fh) = (i64::from(w), i64::from(h));
            #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
            let shift = |len: i64| (len as f64 * e).round() as i64;
            let (fx, fy, tx, ty) = match kind {
                TransitionKind::SlideLeft => (-shift(fw), 0, fw - shift(fw), 0),
                TransitionKind::SlideRight => (shift(fw), 0, shift(fw) - fw, 0),
                TransitionKind::SlideUp => (0, -shift(fh), 0, fh - shift(fh)),
                _ => (0, shift(fh), 0, shift(fh) - fh),
            };
            vec![
                Paint::Solid {
                    rgb: [0, 0, 0],
                    alpha: 1.0,
                },
                from(shifted(fx, fy)),
                to(shifted(tx, ty), 1.0, None),
            ]
        }
        TransitionKind::WipeLeft
        | TransitionKind::WipeRight
        | TransitionKind::WipeUp
        | TransitionKind::WipeDown => {
            let e = ease(p);
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let edge = |len: u32| ((len as f32) * e).round() as u32;
            let scissor = match kind {
                TransitionKind::WipeLeft => (w - edge(w), 0, edge(w), h),
                TransitionKind::WipeRight => (0, 0, edge(w), h),
                TransitionKind::WipeUp => (0, h - edge(h), w, edge(h)),
                _ => (0, 0, w, edge(h)),
            };
            vec![from(full), to(full, 1.0, Some(scissor))]
        }
        TransitionKind::Zoom => {
            let e = ease(p);
            let scale = 0.6 + 0.4 * f64::from(e);
            vec![from(full), to(full.zoomed(scale, 0.0, 0.0, w, h), e, None)]
        }
    }
}

/// IEEE 754 half → single precision.
fn f16_to_f32(h: u16) -> f32 {
    let sign = u32::from(h >> 15) << 31;
    let exp = u32::from((h >> 10) & 0x1f);
    let mant = u32::from(h & 0x3ff);
    let bits = match (exp, mant) {
        (0, 0) => sign,
        (0, m) => {
            // Subnormal: normalise.
            let mut e = 127 - 15 + 1;
            let mut m = m;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((m & 0x3ff) << 13)
        }
        (0x1f, m) => sign | 0x7f80_0000 | (m << 13),
        (e, m) => sign | ((e + 127 - 15) << 23) | (m << 13),
    };
    f32::from_bits(bits)
}

/// Single → half precision (round to nearest), for values in 0..1.
fn f32_to_f16(v: f32) -> u16 {
    let v = v.clamp(0.0, 65_504.0);
    if v < 6.103_515_6e-5 {
        // Subnormal half: v / 2^-24.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        return (v / 5.960_464_5e-8).round() as u16;
    }
    let bits = v.to_bits();
    let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mant = bits & 0x7f_ffff;
    // Round the 23-bit mantissa to 10 bits.
    let rounded = mant + 0x1000;
    let (exp, mant) = if rounded & 0x80_0000 != 0 {
        (exp + 1, 0)
    } else {
        (exp, rounded >> 13)
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let h = ((exp as u32) << 10 | (mant & 0x3ff)) as u16;
    h
}

#[cfg(test)]
mod half_tests {
    use super::{f16_to_f32, f32_to_f16};

    #[test]
    fn half_floats_round_trip_the_unit_range() {
        for i in 0..=1000 {
            #[allow(clippy::cast_precision_loss)]
            let v = i as f32 / 1000.0;
            let back = f16_to_f32(f32_to_f16(v));
            assert!((back - v).abs() <= v * 0.001 + 1e-6, "{v} → {back}");
        }
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0x3800), 0.5);
        assert_eq!(f32_to_f16(1.0), 0x3c00);
    }
}
