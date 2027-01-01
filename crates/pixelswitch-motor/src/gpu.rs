//! Everything drawn, with wgpu: inputs to the mixer's format, the mix, and pictures
//! placed on others (multiview, outputs).

use std::collections::HashMap;
use std::sync::Mutex;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use anyhow::Context;
use gstreamer_video as gst_video;
use pixelswitch_proto::t;
use pixelswitch_proto::{Effect, Key};
use tracing::{error, info};
use wgpu::util::DeviceExt;

use crate::input::{Frame, Pixels, lock};

/// The buses' own format. Not sRGB: the values of the video go through as they are.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const QUAD_FLOATS: usize = 13;

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter: wgpu::Adapter,
    pub name: String,
    shader: wgpu::ShaderModule,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    sampler: wgpu::Sampler,
    convert: wgpu::RenderPipeline,
    mix: wgpu::RenderPipeline,
    luma: wgpu::RenderPipeline,
    chroma: wgpu::RenderPipeline,
    pack: wgpu::RenderPipeline,
    /// One for each format of the monitors.
    paint: Mutex<HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>>,
    /// Held to hand over work, and to configure a window.
    turn: Mutex<()>,
    none: wgpu::TextureView,
    white: wgpu::BindGroup,
}

/// A picture that can be drawn on and shown.
#[derive(Clone)]
pub struct Target {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// To paint it on another.
    pub bind: wgpu::BindGroup,
}

/// A picture as NV12: light, and colour at half the size.
pub struct Planes {
    pub luma: wgpu::Texture,
    pub chroma: wgpu::Texture,
    bind: wgpu::BindGroup,
}

impl Planes {
    pub fn draw(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder) {
        for (texture, pipeline) in [(&self.luma, &gpu.luma), (&self.chroma, &gpu.chroma)] {
            let view = texture.create_view(&Default::default());
            let mut pass = pass(enc, &view);
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// A picture as UYVY, what goes along an SDI cable: two pixels in each of its own.
pub struct Packed {
    pub texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl Packed {
    pub fn draw(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, picture: &Target) {
        let mut pass = pass(enc, &self.view);
        pass.set_pipeline(&gpu.pack);
        pass.set_bind_group(0, &picture.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// All of a picture.
pub const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A picture in its place: x, y, width and height as fractions of the target.
pub struct Quad<'a> {
    pub rect: [f32; 4],
    pub color: [f32; 4],
    /// None: just the colour.
    pub picture: Option<&'a wgpu::BindGroup>,
    /// The part of the picture that is seen: x, y, width and height.
    pub part: [f32; 4],
    /// The colour that is not seen.
    pub key: Option<&'a Key>,
}

fn bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

impl Gpu {
    /// `wanted`: part of the name of the GPU to use; None: the most powerful.
    pub fn new(instance: &wgpu::Instance, wanted: Option<&str>) -> anyhow::Result<Gpu> {
        let adapter = match wanted {
            None => pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() }))?,
            Some(w) => pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()))
                .into_iter()
                .find(|a| a.get_info().name.to_lowercase().contains(&w.to_lowercase()))
                .with_context(|| t!("no hay ninguna GPU «{w}»", "there is no GPU “{w}”"))?,
        };
        let i = adapter.get_info();
        info!("GPU: {} ({:?}, {:?}, {} {})", i.name, i.device_type, i.backend, i.driver, i.driver_info);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
        // By default wgpu closes the program: the mixer goes on, and the next frames try again.
        device.on_uncaptured_error(std::sync::Arc::new(|e: wgpu::Error| error!("error de la GPU: {e}")));

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: None, source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()) });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                texture(1),
                texture(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&layout)], ..Default::default() });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let convert = pipeline(&device, &shader, &pipeline_layout, "convert", FORMAT);
        let mix = pipeline(&device, &shader, &pipeline_layout, "mixer", FORMAT);
        let luma = pipeline(&device, &shader, &pipeline_layout, "luma", wgpu::TextureFormat::R8Unorm);
        let chroma = pipeline(&device, &shader, &pipeline_layout, "chroma", wgpu::TextureFormat::Rg8Unorm);
        let pack = pipeline(&device, &shader, &pipeline_layout, "pack", FORMAT);
        // Made now, for the buses and for the usual monitor: with the mix going, it would lose
        // frames while they are compiled.
        let paint = [FORMAT, wgpu::TextureFormat::Bgra8Unorm].map(|f| (f, pipeline(&device, &shader, &pipeline_layout, "paint", f)));
        let white = device.create_texture_with_data(&queue, &descriptor(1, 1, FORMAT, wgpu::TextureUsages::TEXTURE_BINDING), Default::default(), &[255; 4]);
        let none = white.create_view(&Default::default());
        let params = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 32, usage: wgpu::BufferUsages::UNIFORM, mapped_at_creation: false });
        let white = bind(&device, &layout, &sampler, &none, &none, &params);
        Ok(Gpu { name: i.name, adapter, shader, layout, pipeline_layout, sampler, convert, mix, luma, chroma, pack, paint: Mutex::new(paint.into()), turn: Mutex::default(), none, white, device, queue })
    }

    /// All work goes through here, and not straight to `queue`: see `configure`.
    pub fn submit(&self, enc: wgpu::CommandEncoder) {
        let work = enc.finish();
        let _turn = lock(&self.turn);
        self.queue.submit([work]);
    }

    /// wgpu waits for the GPU to be idle, and if another thread hands it work meanwhile it
    /// gives up: the window stays blank, and the notices of what was finished are lost.
    pub fn configure(&self, surface: &wgpu::Surface, config: &wgpu::SurfaceConfiguration) {
        let _turn = lock(&self.turn);
        surface.configure(&self.device, config);
    }

    pub fn texture(&self, width: u32, height: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
        self.device.create_texture(&descriptor(width, height, format, usage))
    }

    fn params(&self) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 32, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
    }

    fn bind(&self, a: &wgpu::TextureView, b: &wgpu::TextureView, params: &wgpu::Buffer) -> wgpu::BindGroup {
        bind(&self.device, &self.layout, &self.sampler, a, b, params)
    }

    /// A black picture. Cleared, because a new texture is transparent.
    pub fn target(&self, width: u32, height: u32) -> Target {
        use wgpu::TextureUsages as U;
        let texture = self.texture(width, height, FORMAT, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC);
        let view = texture.create_view(&Default::default());
        let bind = self.bind(&view, &self.none, &self.params());
        let mut enc = self.device.create_command_encoder(&Default::default());
        drop(pass(&mut enc, &view));
        self.submit(enc);
        Target { texture, view, bind }
    }

    /// For pictures of that size.
    pub fn packed(&self, width: u32, height: u32) -> Packed {
        let texture = self.texture(width / 2, height, FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        Packed { view: texture.create_view(&Default::default()), texture }
    }

    /// To give `picture` as video.
    pub fn planes(&self, picture: &Target) -> Planes {
        use wgpu::TextureUsages as U;
        let (w, h) = (picture.texture.width(), picture.texture.height());
        let make = |w, h, f| self.texture(w, h, f, U::RENDER_ATTACHMENT | U::COPY_SRC);
        let params = self.params();
        self.queue.write_buffer(&params, 0, &bytes(&[0.5 / w as f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]));
        Planes {
            luma: make(w, h, wgpu::TextureFormat::R8Unorm),
            chroma: make(w / 2, h / 2, wgpu::TextureFormat::Rg8Unorm),
            bind: self.bind(&picture.view, &self.none, &params),
        }
    }

    /// Text in white over nothing, and its size in pixels.
    pub fn text(&self, text: &str, height: f32) -> (wgpu::BindGroup, u32, u32) {
        let font = FontRef::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).expect("letra incluida");
        let font = font.as_scaled(PxScale::from(height));
        let mut glyphs = Vec::new();
        let mut x = 0.0;
        for c in text.chars() {
            let id = font.glyph_id(c);
            glyphs.push(id.with_scale_and_position(font.scale(), point(x, font.ascent())));
            x += font.h_advance(id);
        }
        let (w, h) = ((x.ceil() as u32).clamp(1, 4096), (font.height().ceil() as u32).max(1));
        let mut data = vec![0u8; (w * h * 4) as usize];
        for g in glyphs {
            let Some(o) = font.outline_glyph(g) else { continue };
            let at = o.px_bounds().min;
            o.draw(|gx, gy, cover| {
                let (px, py) = (gx as i32 + at.x as i32, gy as i32 + at.y as i32);
                if (0..w as i32).contains(&px) && (0..h as i32).contains(&py) {
                    let i = ((py as u32 * w + px as u32) * 4) as usize;
                    let a = data[i + 3].max((cover * 255.0) as u8);
                    data[i..i + 4].copy_from_slice(&[255, 255, 255, a]);
                }
            });
        }
        (self.still(w, h, &data), w, h)
    }

    /// To paint a picture that does not change: straight RGBA.
    pub fn still(&self, width: u32, height: u32, data: &[u8]) -> wgpu::BindGroup {
        let texture = self.device.create_texture_with_data(&self.queue, &descriptor(width, height, FORMAT, wgpu::TextureUsages::TEXTURE_BINDING), Default::default(), data);
        self.bind(&texture.create_view(&Default::default()), &self.none, &self.params())
    }

    /// Draws `quads`, back to front, over black. `area`: the part of the target in use.
    pub fn paint(&self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, format: wgpu::TextureFormat, area: Option<[f32; 4]>, quads: &[Quad]) {
        self.quads(enc, view, format, area, quads, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
    }

    /// Over what the bus already has.
    pub fn paint_over(&self, enc: &mut wgpu::CommandEncoder, bus: &Target, quads: &[Quad]) {
        self.quads(enc, &bus.view, FORMAT, None, quads, wgpu::LoadOp::Load);
    }

    fn quads(&self, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, format: wgpu::TextureFormat, area: Option<[f32; 4]>, quads: &[Quad], load: wgpu::LoadOp<wgpu::Color>) {
        let mut vertices = Vec::with_capacity(quads.len() * 6 * QUAD_FLOATS);
        for q in quads {
            let [x, y, w, h] = q.rect;
            let [px0, py0, pw, ph] = q.part;
            let (x0, x1, y0, y1) = (x * 2.0 - 1.0, (x + w) * 2.0 - 1.0, 1.0 - y * 2.0, 1.0 - (y + h) * 2.0);
            let key = keying(q.key);
            for (px, py, u, v) in [(x0, y0, 0.0, 0.0), (x1, y0, 1.0, 0.0), (x0, y1, 0.0, 1.0), (x0, y1, 0.0, 1.0), (x1, y0, 1.0, 0.0), (x1, y1, 1.0, 1.0)] {
                vertices.extend([px, py, px0 + u * pw, py0 + v * ph]);
                vertices.extend(q.color);
                vertices.extend(key);
            }
        }
        let buffer = (!vertices.is_empty()).then(|| self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents: &bytes(&vertices), usage: wgpu::BufferUsages::VERTEX }));
        let pipeline = lock(&self.paint).entry(format).or_insert_with(|| pipeline(&self.device, &self.shader, &self.pipeline_layout, "paint", format)).clone();
        let mut pass = begin(enc, view, load);
        let Some(buffer) = &buffer else { return };
        if let Some([x, y, w, h]) = area {
            pass.set_viewport(x, y, w, h, 0.0, 1.0);
        }
        pass.set_pipeline(&pipeline);
        pass.set_vertex_buffer(0, buffer.slice(..));
        for (i, q) in quads.iter().enumerate() {
            pass.set_bind_group(0, q.picture.unwrap_or(&self.white), &[]);
            pass.draw(i as u32 * 6..i as u32 * 6 + 6, 0..1);
        }
    }
}

fn descriptor(width: u32, height: u32, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    }
}

fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, sampler: &wgpu::Sampler, a: &wgpu::TextureView, b: &wgpu::TextureView, params: &wgpu::Buffer) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Sampler(sampler) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(a) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(b) },
            wgpu::BindGroupEntry { binding: 3, resource: params.as_entire_binding() },
        ],
    })
}

fn pipeline(device: &wgpu::Device, shader: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, fragment: &str, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let quads = fragment == "paint";
    let attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4, 4 => Float32];
    let buffers = [Some(wgpu::VertexBufferLayout { array_stride: QUAD_FLOATS as u64 * 4, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attributes })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fragment),
        layout: Some(layout),
        vertex: wgpu::VertexState { module: shader, entry_point: Some(if quads { "quad" } else { "full" }), buffers: if quads { &buffers } else { &[] }, compilation_options: Default::default() },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            targets: &[Some(wgpu::ColorTargetState { format, blend: quads.then_some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn pass<'a>(enc: &'a mut wgpu::CommandEncoder, view: &wgpu::TextureView) -> wgpu::RenderPass<'a> {
    begin(enc, view, wgpu::LoadOp::Clear(wgpu::Color::BLACK))
}

fn begin<'a>(enc: &'a mut wgpu::CommandEncoder, view: &wgpu::TextureView, load: wgpu::LoadOp<wgpu::Color>) -> wgpu::RenderPass<'a> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
    })
}

/// The largest rectangle of shape `aspect` centred in `width`×`height`.
pub fn fit(aspect: f64, width: f64, height: f64) -> [f32; 4] {
    let (w, h) = if width / height > aspect { (height * aspect, height) } else { (width, width / aspect) };
    [((width - w) / 2.0) as f32, ((height - h) / 2.0) as f32, w as f32, h as f32]
}

/// For the shader: the colour to take off, divided by its own strength squared; how much of
/// it something has when it begins to go, and when it is gone; and how much glow is taken.
fn keying(key: Option<&Key>) -> [f32; 5] {
    let Some((k, [u, v])) = key.and_then(|k| Some((k, k.hue()?))) else { return [0.0; 5] };
    let strength = u * u + v * v;
    let gone = (1.0 - k.reach).max(0.03);
    [u / strength, v / strength, gone * (1.0 - k.soft) * 0.98, gone, k.spill]
}

/// How a picture's values become colours.
pub fn colour(info: &gst_video::VideoInfo) -> [f32; 8] {
    use gst_video::VideoColorMatrix as M;
    let c = info.colorimetry();
    let m = match c.matrix() {
        M::Bt601 | M::Smpte240m | M::Fcc => [1.402, -0.344_136, -0.714_136, 1.772],
        M::Bt2020 => [1.4746, -0.164_553, -0.571_353, 1.8814],
        M::Bt709 => [1.5748, -0.187_324, -0.468_124, 1.8556],
        // Unknown: what the size suggests.
        _ if info.height() <= 576 => [1.402, -0.344_136, -0.714_136, 1.772],
        _ => [1.5748, -0.187_324, -0.468_124, 1.8556],
    };
    let (offset, y, uv) = if c.range() == gst_video::VideoColorRange::Range0_255 { (0.0, 1.0, 1.0) } else { (16.0 / 255.0, 255.0 / 219.0, 255.0 / 224.0) };
    [1.0, offset, y, uv, m[0], m[1], m[2], m[3]]
}

/// An input's picture on the GPU: as it came, and in the mixer's format.
pub struct Picture {
    pub target: Target,
    /// At half the size, for the multiview: there, what costs is reading large pictures.
    small: Target,
    /// Which of the two are behind what came. Only the ones to be used are made.
    behind: [bool; 2],
    shape: f64,
    params: wgpu::Buffer,
    /// Size, NV12 or not, and its textures.
    came: Option<((u32, u32, bool), Vec<wgpu::Texture>, wgpu::BindGroup)>,
}

impl Picture {
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Picture {
        Picture { target: gpu.target(width, height), small: gpu.target(width / 2, height / 2), behind: [false; 2], shape: 1.0, params: gpu.params(), came: None }
    }

    /// It is not seen until `refresh`.
    pub fn put(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, frame: Frame) {
        let Frame { width, height, nv12, aspect, colour, pixels } = frame;
        self.fit_textures(gpu, width, height, nv12);
        let Some((_, textures, _)) = &self.came else { return };
        match pixels {
            Pixels::Ready(load) => load.copy(enc, textures),
            Pixels::Plain(planes) => {
                for (t, (data, row)) in textures.iter().zip(&planes) {
                    gpu.queue.write_texture(t.as_image_copy(), data, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(*row), rows_per_image: None }, t.size());
                }
            }
        }
        // One pixel is a plain colour: it fills everything.
        self.shape = if (width, height) == (1, 1) { self.aspect() } else { aspect };
        gpu.queue.write_buffer(&self.params, 0, &bytes(&colour));
        self.behind = [true; 2];
    }

    /// Brings up to date what is going to be used: `target`, and what `thumb` gives.
    pub fn refresh(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, whole: bool, thumb: bool) {
        let large = self.large();
        if (whole || (thumb && large)) && std::mem::take(&mut self.behind[0]) {
            self.draw(gpu, enc, &self.target);
        }
        if thumb && !large && std::mem::take(&mut self.behind[1]) {
            self.draw(gpu, enc, &self.small);
        }
    }

    /// To paint it at a quarter of the size.
    pub fn thumb(&self) -> &wgpu::BindGroup {
        if self.large() { &self.target.bind } else { &self.small.bind }
    }

    /// Made small in one go, its thin lines would flicker.
    fn large(&self) -> bool {
        self.came.as_ref().is_some_and(|c| c.0.0 > self.target.texture.width() || c.0.1 > self.target.texture.height())
    }

    /// Black: there is no signal.
    pub fn clear(&mut self, enc: &mut wgpu::CommandEncoder) {
        self.behind = [false; 2];
        pass(enc, &self.target.view);
    }

    fn aspect(&self) -> f64 {
        self.target.texture.width() as f64 / self.target.texture.height() as f64
    }

    fn fit_textures(&mut self, gpu: &Gpu, width: u32, height: u32, nv12: bool) {
        let key = (width, height, nv12);
        if self.came.as_ref().is_some_and(|c| c.0 == key) {
            return;
        }
        let make = |w, h, f| gpu.texture(w, h, f, wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST);
        let textures = if nv12 {
            vec![make(width, height, wgpu::TextureFormat::R8Unorm), make(width.div_ceil(2), height.div_ceil(2), wgpu::TextureFormat::Rg8Unorm)]
        } else {
            vec![make(width, height, wgpu::TextureFormat::Bgra8Unorm)]
        };
        let views: Vec<_> = textures.iter().map(|t| t.create_view(&Default::default())).collect();
        let bind = gpu.bind(&views[0], views.get(1).unwrap_or(&gpu.none), &self.params);
        self.came = Some((key, textures, bind));
    }

    fn draw(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, on: &Target) {
        let Some((_, _, bind)) = &self.came else { return };
        let [x, y, w, h] = fit(self.shape, on.texture.width() as f64, on.texture.height() as f64);
        let mut pass = pass(enc, &on.view);
        pass.set_viewport(x, y, w, h, 0.0, 1.0);
        pass.set_pipeline(&gpu.convert);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The program's mix.
pub struct Mix {
    params: wgpu::Buffer,
    /// Which pictures are bound, to do it again only when they change.
    bound: Option<((usize, usize), wgpu::BindGroup)>,
}

impl Mix {
    pub fn new(gpu: &Gpu) -> Mix {
        Mix { params: gpu.params(), bound: None }
    }

    /// `from` and `to` come with their number.
    pub fn draw(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, on: &Target, from: (usize, &Target), to: (usize, &Target), effect: Effect, position: f32, black: f32) {
        let key = (from.0, to.0);
        if self.bound.as_ref().is_none_or(|b| b.0 != key) {
            self.bound = Some((key, gpu.bind(&from.1.view, &to.1.view, &self.params)));
        }
        let effect = match effect {
            Effect::Mix => 0.0,
            Effect::WipeRight => 1.0,
            Effect::WipeDown => 2.0,
            Effect::Circle => 3.0,
            Effect::Dip => 4.0,
        };
        let aspect = on.texture.width() as f32 / on.texture.height() as f32;
        gpu.queue.write_buffer(&self.params, 0, &bytes(&[position, effect, black, aspect, 0.0, 0.0, 0.0, 0.0]));
        let mut pass = pass(enc, &on.view);
        pass.set_pipeline(&gpu.mix);
        pass.set_bind_group(0, &self.bound.as_ref().expect("hecho arriba").1, &[]);
        pass.draw(0..3, 0..1);
    }
}
