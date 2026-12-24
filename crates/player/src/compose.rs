//! The compositor: what the player shows, drawn with the GPU (wgpu) into a
//! target the size of the box: the picture fitted and centred on black,
//! then what's drawn over it (captions, notes: `Overlay`). It draws into a
//! window's surface (the screen on Linux and Windows) or into a texture of its own that's
//! read back (`render`): stills, and tests that check frames by their
//! pixels, come from the same drawing as the screen. Effects and tracks will
//! be more passes here.
//!
//! Where there's no GPU (a VM, CI), wgpu's software adapters draw the same
//! (WARP, lavapipe), slowly. `Gpu::Software` asks for one only: tests use it,
//! so they never take a machine's real GPU.
//!
//! wgpu ends the program on an error nothing takes: a picture larger than the
//! GPU draws, or no memory left for one. Here that costs the picture alone.
//! Every device is made by `open_device`, which has such errors written out,
//! and what's drawn is `watched`, so whoever asked for it hears that it failed.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Context, Result, bail, ensure};

use crate::Overlay;
use crate::decode::{self, Frame};

/// Textures drawn in a box, as a quad in clip space: the picture, opaque,
/// from its three planes of YUV turned into RGB by its matrix (`fs_picture`:
/// `decode::rgb_matrix`); the overlay, premultiplied RGBA, blended over it
/// (`fs_over`).
const SHADER: &str = "
struct Out { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

fn quad(i: u32, corners: vec4<f32>) -> Out {
    let corner = vec2<f32>(f32(i & 1u), f32(i >> 1u));
    var out: Out;
    out.uv = vec2<f32>(corner.x, 1.0 - corner.y);
    out.pos = vec4<f32>(mix(corners.xy, corners.zw, corner), 0.0, 1.0);
    return out;
}

struct Picture { corners: vec4<f32>, r: vec4<f32>, g: vec4<f32>, b: vec4<f32> };
@group(0) @binding(0) var luma: texture_2d<f32>;
@group(0) @binding(1) var cb: texture_2d<f32>;
@group(0) @binding(2) var cr: texture_2d<f32>;
@group(0) @binding(3) var planes: sampler;
@group(0) @binding(4) var<uniform> picture: Picture;

@vertex
fn vs_picture(@builtin(vertex_index) i: u32) -> Out {
    return quad(i, picture.corners);
}

@fragment
fn fs_picture(in: Out) -> @location(0) vec4<f32> {
    let yuv = vec4<f32>(
        textureSample(luma, planes, in.uv).r,
        textureSample(cb, planes, in.uv).r,
        textureSample(cr, planes, in.uv).r,
        1.0,
    );
    let rgb = vec3<f32>(dot(picture.r, yuv), dot(picture.g, yuv), dot(picture.b, yuv));
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

struct Box_ { corners: vec4<f32> };
@group(0) @binding(0) var over: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
@group(0) @binding(2) var<uniform> box_: Box_;

@vertex
fn vs_over(@builtin(vertex_index) i: u32) -> Out {
    return quad(i, box_.corners);
}

@fragment
fn fs_over(in: Out) -> @location(0) vec4<f32> {
    return textureSample(over, smp, in.uv);
}
";

/// Which adapter to draw with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gpu {
    /// A real GPU if there's one, else a software one.
    Any,
    /// A software one only (tests, and wherever a real GPU mustn't be used).
    Software,
}

/// An image read back: `width` by `height` pixels of 8-bit RGBA, opaque.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The GPU and what's drawn with it, for one target format.
pub struct Compositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    adapter: wgpu::AdapterInfo,
    pipeline: wgpu::RenderPipeline,
    over_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    over_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    picture: Option<Planes>,
    over: Option<Quad>,
}

/// A frame's three planes, as textures of one 8-bit value each, and the
/// uniform with the box it's drawn in and its matrix to RGB.
struct Planes {
    textures: [wgpu::Texture; 3],
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    size: (u32, u32),
    /// What's in it (`Frame::id`).
    id: u64,
}

/// A texture and the box it's drawn in.
struct Quad {
    texture: wgpu::Texture,
    corners: wgpu::Buffer,
    bind: wgpu::BindGroup,
    size: (u32, u32),
    /// What's in it (`Frame::id`, `Overlay::id`).
    id: u64,
}

/// The format `render` draws in: what's read back is RGBA as is.
const OFFSCREEN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl Compositor {
    /// A compositor of its own, drawing offscreen (`render`).
    pub fn new(gpu: Gpu) -> Result<Compositor> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: gpu == Gpu::Software,
            ..Default::default()
        }))
        .context("no GPU adapter (nor a software one)")?;
        let (device, queue) = open_device(&adapter)?;
        let (compositor, wrong) =
            watched(&device.clone(), || Compositor::with_device(device, queue, OFFSCREEN, adapter.get_info()));
        if let Some(wrong) = wrong {
            bail!(wrong);
        }
        Ok(compositor)
    }

    /// A compositor on `device`, drawing into targets of `format`.
    pub fn with_device(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        adapter: wgpu::AdapterInfo,
    ) -> Compositor {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("compose"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let uniform = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("picture"),
            entries: &[
                texture(0),
                texture(1),
                texture(2),
                sampler(3),
                uniform(4, wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let over_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("over"),
            entries: &[texture(0), sampler(1), uniform(2, wgpu::ShaderStages::VERTEX)],
        });
        let pipeline = |name: &str, layout: &wgpu::BindGroupLayout, blend: Option<wgpu::BlendState>| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(&format!("vs_{name}")),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(&format!("fs_{name}")),
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let picture = pipeline("picture", &layout, None);
        let over = pipeline("over", &over_layout, Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Compositor {
            device,
            queue,
            format,
            adapter,
            pipeline: picture,
            over_pipeline: over,
            layout,
            over_layout,
            sampler,
            picture: None,
            over: None,
        }
    }

    /// The adapter it draws with (its name, and whether it's software).
    pub fn adapter(&self) -> &wgpu::AdapterInfo {
        &self.adapter
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// Draws `frame` fitted in `target` (`size` pixels) on black, and
    /// `overlay` over it (its box in CSS pixels, `scale` device pixels each).
    /// An overlay larger than the GPU draws is left out.
    pub fn draw(
        &mut self,
        target: &wgpu::TextureView,
        size: (u32, u32),
        frame: Option<&Frame>,
        overlay: Option<(&Overlay, f64)>,
    ) -> wgpu::CommandBuffer {
        let (w, h) = (size.0.max(1) as f64, size.1.max(1) as f64);
        // A box in pixels from the top-left, in clip space (rows count from the bottom).
        let clip = |x: f64, y: f64, bw: f64, bh: f64| {
            let c = |v: f64, size: f64| (v / size * 2.0 - 1.0) as f32;
            [c(x, w), -c(y + bh, h), c(x + bw, w), -c(y, h)]
        };
        if let Some(frame) = frame {
            if self.picture.as_ref().is_none_or(|p| p.id != frame.id) {
                let planes = self.picture.take();
                self.picture = Some(self.fill_planes(planes, frame));
            }
            let (fx, fy, fw, fh) = fit(frame, (w, h));
            let [r, g, b] = decode::rgb_matrix(frame.colour);
            let uniform = [clip(fx, fy, fw, fh), r, g, b].concat();
            self.queue.write_buffer(&self.picture.as_ref().unwrap().uniform, 0, &bytes(&uniform));
        }
        let largest = self.device.limits().max_texture_dimension_2d;
        let overlay = overlay.filter(|(overlay, _)| {
            let fits = overlay.size.0.max(overlay.size.1) <= largest;
            if !fits {
                say("what goes over it is larger than the GPU draws");
            }
            fits
        });
        if let Some((overlay, scale)) = overlay {
            if self.over.as_ref().is_none_or(|q| q.id != overlay.id) {
                let quad = self.over.take();
                self.over = Some(self.fill(quad, overlay.size, &overlay.pixels, overlay.id));
            }
            let r = overlay.rect;
            let corners = clip(r.x * scale, r.y * scale, r.width * scale, r.height * scale);
            self.queue.write_buffer(&self.over.as_ref().unwrap().corners, 0, &bytes(&corners));
        }
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("compose"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if let (Some(_), Some(planes)) = (frame, self.picture.as_ref()) {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &planes.bind, &[]);
                pass.draw(0..4, 0..1);
            }
            if let (Some(_), Some(quad)) = (overlay, self.over.as_ref()) {
                pass.set_pipeline(&self.over_pipeline);
                pass.set_bind_group(0, &quad.bind, &[]);
                pass.draw(0..4, 0..1);
            }
        }
        encoder.finish()
    }

    /// Draws as `draw` does into an image of its own, `size` pixels, and
    /// reads it back. Only for a compositor made by `new` (its format).
    pub fn render(
        &mut self,
        size: (u32, u32),
        frame: Option<&Frame>,
        overlay: Option<(&Overlay, f64)>,
    ) -> Result<Image> {
        anyhow::ensure!(self.format == OFFSCREEN, "this compositor draws for a window");
        let (image, wrong) = watched(&self.device.clone(), || self.read_back(size, frame, overlay));
        if let Some(wrong) = wrong {
            self.forget();
            bail!(wrong);
        }
        image
    }

    /// `render`, whose errors are the caller's to take.
    fn read_back(
        &mut self,
        size: (u32, u32),
        frame: Option<&Frame>,
        overlay: Option<(&Overlay, f64)>,
    ) -> Result<Image> {
        let (width, height) = (size.0.max(1), size.1.max(1));
        let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("render"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OFFSCREEN,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let drawn = self.draw(&target.create_view(&Default::default()), (width, height), frame, overlay);
        // Rows are copied out padded to the copy alignment.
        let row = width * 4;
        let padded = row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: padded as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            extent,
        );
        self.queue.submit([drawn, encoder.finish()]);
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::wait_indefinitely())?;
        rx.recv()?.context("reading the image back")?;
        let mapped = slice.get_mapped_range()?;
        let mut rgba = Vec::with_capacity((row * height) as usize);
        for line in mapped.chunks(padded as usize) {
            rgba.extend_from_slice(&line[..row as usize]);
        }
        drop(mapped);
        buffer.unmap();
        Ok(Image { width, height, rgba })
    }

    /// Lets go of the pictures it holds, which are no good if there was no
    /// memory for them: the next `draw` makes them anew.
    fn forget(&mut self) {
        (self.picture, self.over) = (None, None);
    }

    /// `quad` (made anew if there's none or its size differs) holding
    /// `rgba`, `size` pixels of four bytes, known as `id`.
    fn fill(&self, quad: Option<Quad>, size: (u32, u32), rgba: &[u8], id: u64) -> Quad {
        let extent = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
        let mut quad = match quad {
            Some(quad) if quad.size == size => quad,
            _ => {
                let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("quad"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                let corners = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("box"),
                    size: 16,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let view = texture.create_view(&Default::default());
                let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("quad"),
                    layout: &self.over_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: corners.as_entire_binding() },
                    ],
                });
                Quad { texture, corners, bind, size, id: u64::MAX }
            }
        };
        self.queue.write_texture(
            quad.texture.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.0 * 4), rows_per_image: Some(size.1) },
            extent,
        );
        quad.id = id;
        quad
    }

    /// `planes` (made anew if there are none or their size differs)
    /// holding `frame`'s.
    fn fill_planes(&self, planes: Option<Planes>, frame: &Frame) -> Planes {
        let size = (frame.width, frame.height);
        let (cw, ch) = frame.chroma();
        let extents = [size, (cw, ch), (cw, ch)].map(|(width, height)| wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        });
        let mut planes = match planes {
            Some(planes) if planes.size == size => planes,
            _ => {
                let textures = extents.map(|size| {
                    self.device.create_texture(&wgpu::TextureDescriptor {
                        label: Some("plane"),
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::R8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    })
                });
                let uniform = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("picture"),
                    size: 64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let views = textures.each_ref().map(|t| t.create_view(&Default::default()));
                let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("picture"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&views[0]) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[1]) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&views[2]) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                        wgpu::BindGroupEntry { binding: 4, resource: uniform.as_entire_binding() },
                    ],
                });
                Planes { textures, uniform, bind, size, id: u64::MAX }
            }
        };
        let (y, u, v) = frame.planes();
        for ((texture, data), extent) in planes.textures.iter().zip([y, u, v]).zip(extents) {
            self.queue.write_texture(
                texture.as_image_copy(),
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(extent.width),
                    rows_per_image: Some(extent.height),
                },
                extent,
            );
        }
        planes.id = frame.id;
        planes
    }

    /// Submits what `draw` made.
    pub fn submit(&self, drawn: wgpu::CommandBuffer) {
        self.queue.submit([drawn]);
    }

    /// Shows a window surface's texture drawn into.
    pub fn present(&self, output: wgpu::SurfaceTexture) {
        self.queue.present(output);
    }
}

/// How many paints in a row may fail before the GPU is given up: a third of a
/// second of playing.
const FAILURES: u32 = 10;

/// Paints failed since the last one that drew.
#[derive(Default)]
struct FailedPaints(u32);

/// What came of trying to paint.
enum Tried {
    Drew,
    /// The window is hidden, busy or out of date: the next paint draws.
    Skipped,
    /// What was wrong.
    Failed(String),
    /// The GPU is lost, and why.
    Gone(String),
}

impl FailedPaints {
    /// Counts a paint in. An error once the GPU is to be given up: at once
    /// when it's gone, as a lost device never comes back, or when so many
    /// paints have failed in a row.
    fn count(&mut self, tried: Tried) -> Result<()> {
        match tried {
            Tried::Drew => self.0 = 0,
            Tried::Skipped => {}
            Tried::Failed(wrong) => {
                self.0 += 1;
                ensure!(self.0 < FAILURES, wrong);
            }
            Tried::Gone(why) => bail!("the GPU is gone: {why}"),
        }
        Ok(())
    }
}

/// The compositor drawing into a window's wgpu surface (Linux's and
/// Windows' screens; each makes the surface and sets it up its own way).
pub struct SurfacePainter {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    compositor: Compositor,
    /// The largest side the GPU draws, in pixels.
    largest: u32,
    failed: FailedPaints,
    /// Why the device is lost, once it is.
    lost: Arc<OnceLock<String>>,
}

impl SurfacePainter {
    /// Draws on `surface` with `device` (`open_device`), configured as
    /// `config` says. An error if the GPU can't.
    pub fn new(
        surface: wgpu::Surface<'static>,
        mut config: wgpu::SurfaceConfiguration,
        (device, queue): (wgpu::Device, wgpu::Queue),
        info: wgpu::AdapterInfo,
    ) -> Result<SurfacePainter> {
        let largest = device.limits().max_texture_dimension_2d;
        (config.width, config.height) = decode::within(config.width, config.height, largest);
        // Painting on a surface that was never set up panics, whatever takes
        // wgpu's errors, and a device lost here is no error to it.
        let lost = Arc::new(OnceLock::new());
        let gone = lost.clone();
        device.set_device_lost_callback(move |_, why| {
            let _ = gone.set(why);
        });
        let (compositor, wrong) = watched(&device.clone(), || {
            surface.configure(&device, &config);
            Compositor::with_device(device, queue, config.format, info)
        });
        if let Some(wrong) = wrong {
            bail!(wrong);
        }
        if let Some(why) = lost.get() {
            bail!("the GPU is gone: {why}");
        }
        Ok(SurfacePainter { surface, config, compositor, largest, failed: FailedPaints::default(), lost })
    }

    /// The largest side it draws, in pixels: the picture of a larger window is
    /// drawn that large, and Windows stretches it over the window.
    pub fn largest(&self) -> u32 {
        self.largest
    }

    /// Whether the GPU is lost (`paint` has given an error for it).
    pub fn is_lost(&self) -> bool {
        self.lost.get().is_some()
    }

    /// Draws `frame` fitted in the window of `size` pixels, on black, and
    /// `overlay` over it (its box in CSS pixels, `scale` device pixels
    /// each). A paint that fails is written out once and the next one starts
    /// afresh; an error once the GPU is of no use (`FailedPaints::count`).
    pub fn paint(&mut self, size: (u32, u32), frame: Option<&Frame>, overlay: Option<(&Overlay, f64)>) -> Result<()> {
        let mut tried = self.watched_paint(size, frame, overlay);
        if matches!(tried, Tried::Failed(_)) {
            // Once more at once: a paused picture has no next paint.
            tried = self.watched_paint(size, frame, overlay);
        }
        self.failed.count(tried)
    }

    /// `try_paint`, with what wgpu had to say against it.
    fn watched_paint(&mut self, size: (u32, u32), frame: Option<&Frame>, overlay: Option<(&Overlay, f64)>) -> Tried {
        let device = self.compositor.device().clone();
        let (tried, wrong) = watched(&device, || self.try_paint(size, frame, overlay));
        // That the device is lost is no error to wgpu, and says more than one
        // that came of it.
        if let Some(why) = self.lost.get() {
            return Tried::Gone(why.clone());
        }
        let Some(wrong) = wrong else { return tried };
        say(&wrong);
        // The surface is set up again too.
        self.config.width = 0;
        self.compositor.forget();
        Tried::Failed(wrong)
    }

    /// Paints, or leaves it to the next paint where the window is hidden or
    /// busy. One that's out of date (its display or size changed under it) is
    /// set up again first.
    fn try_paint(&mut self, size: (u32, u32), frame: Option<&Frame>, overlay: Option<(&Overlay, f64)>) -> Tried {
        let (width, height) = decode::within(size.0.max(1), size.1.max(1), self.largest);
        let overlay = overlay.map(|(o, scale)| (o, scale * width as f64 / size.0.max(1) as f64));
        if (self.config.width, self.config.height) != (width, height) {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(self.compositor.device(), &self.config);
        }
        let mut current = self.surface.get_current_texture();
        if matches!(current, wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost) {
            // Once more at once, here too.
            self.surface.configure(self.compositor.device(), &self.config);
            current = self.surface.get_current_texture();
        }
        let output = match current {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            // For an error, which is told, or a lost device.
            wgpu::CurrentSurfaceTexture::Validation => return Tried::Gone("nothing to draw in".into()),
            // Hidden, the screen is busy, or its display is still changing:
            // the next frame draws.
            _ => return Tried::Skipped,
        };
        let view = output.texture.create_view(&Default::default());
        let drawn = self.compositor.draw(&view, (width, height), frame, overlay);
        self.compositor.submit(drawn);
        self.compositor.present(output);
        Tried::Drew
    }
}

/// A device of `adapter`'s to draw with, for pictures as large as it draws.
/// It's asked for no more than that and what any GPU has, as an old one's
/// OpenGL has no compute shaders, which the defaults ask for.
/// What goes wrong on it is written out, where wgpu would end the program.
pub fn open_device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue)> {
    let required_limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
    let wanted = wgpu::DeviceDescriptor { required_limits, ..Default::default() };
    let (device, queue) = pollster::block_on(adapter.request_device(&wanted))?;
    device.on_uncaptured_error(Arc::new(|error: wgpu::Error| say(&cause(&error))));
    Ok((device, queue))
}

/// What `work` gives, and what wgpu had to say against it, if anything. Only
/// what this thread does is watched.
fn watched<T>(device: &wgpu::Device, work: impl FnOnce() -> T) -> (T, Option<String>) {
    let kinds = [wgpu::ErrorFilter::OutOfMemory, wgpu::ErrorFilter::Internal, wgpu::ErrorFilter::Validation];
    let scopes = kinds.map(|kind| device.push_error_scope(kind));
    let done = work();
    // The last one opened is the first to close.
    let wrong: Vec<_> = scopes.into_iter().rev().filter_map(|scope| pollster::block_on(scope.pop())).collect();
    // What there was no memory for is refused wherever it's used next, so the
    // want of memory, which comes last here, is why.
    (done, wrong.last().map(cause))
}

/// The last line of a wgpu error, which is where the reason is: the lines
/// before say which call it was in.
fn cause(error: &wgpu::Error) -> String {
    let text = error.to_string();
    text.lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or("no reason given").to_string()
}

/// Says what's wrong, once and not for every frame. A paint does, with the
/// screen's lock held, so it mustn't wait for that to be written (`say.rs`).
fn say(wrong: &str) {
    static SAID: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    if SAID.lock().unwrap().insert(wrong.to_string()) {
        crate::say::say(format!("The player's picture: {wrong}"));
    }
}

/// Where `frame` goes in a box of `size` pixels: fitted and centred, as
/// x, y, width, height in whole pixels.
pub fn fit(frame: &Frame, size: (f64, f64)) -> (f64, f64, f64, f64) {
    let (w, h) = size;
    let fit = (w / frame.width as f64).min(h / frame.height as f64);
    let (fw, fh) = ((frame.width as f64 * fit).round(), (frame.height as f64 * fit).round());
    (((w - fw) / 2.0).round(), ((h - fh) / 2.0).round(), fw, fh)
}

/// How many pixels a surface of `size` has to each of the page's: `scale`, or
/// the most at which neither side is over `largest`.
pub fn scale_within(size: (i32, i32), scale: i32, largest: u32) -> i32 {
    scale.min(largest as i32 / size.0.max(size.1).max(1)).max(1)
}

/// Floats as bytes, for a uniform buffer.
fn bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

#[cfg(test)]
mod tests;
