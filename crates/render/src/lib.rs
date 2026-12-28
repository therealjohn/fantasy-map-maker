//! Draws a map. The editor, the CLI and exports all use this one renderer.

pub mod check;
pub mod export;
pub mod gamedata;
pub mod library;
mod mesh;
pub mod stage;
pub mod text;
pub mod textures;

use bytemuck::{Pod, Zeroable};
use library::{Library, Source};
use map_core::{Coast, Command, Fill, LandOp, Layer, LayerState, Look, MAX_SHAPE_POINTS, MOST_PAINT_LAYERS, Map, PaintStyle, Rect, Shape, Stroke, objects::Id};
use std::{cell::Cell, collections::{BTreeSet, HashMap}, ops::Range, sync::{Mutex, RwLock}};
use textures::Tile;
pub use wgpu;
use wgpu::util::{BufferInitDescriptor, DeviceExt};

const FIELD: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
const SEED: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
/// Far distances need more precision than near ones.
const FAR_SEED: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;
const FAR: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// Keep in step with `NEAR` and `CELL` in `shaders.wgsl`.
const NEAR: u32 = 24;
const CELL: u32 = 4;
const MASK: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
const PAINT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Already display-encoded, which is also what egui expects.
pub const PICTURE: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CanvasData {
    origin_px: [f32; 2],
    size_px: [f32; 2],
    ppu: f32,
    reach: f32,
    outline_width: f32,
    inner_shadow: f32,
    inner_shadow_strength: f32,
    shallows: f32,
    shallows_strength: f32,
    ripple_count: f32,
    ripple_gap: f32,
    ripple_width: f32,
    ripple_strength: f32,
    live_layer: f32,
    transparent: f32,
    unused: f32,
    live_opacity: f32,
    live_mode: f32,
    land_opacity: f32,
    water_opacity: f32,
    phase: [f32; 2],
    outline_color: [f32; 4],
    shallows_color: [f32; 4],
    ripple_color: [f32; 4],
    base_color: [f32; 4],
    lines: [f32; 4],
    shore: [f32; 4],
    shore_color: [f32; 4],
    glow: [f32; 4],
    glow_color: [f32; 4],
    wide: [f32; 4],
    live_shape: [f32; 4],
    live_seed: [u32; 4],
    extra: [[f32; 4]; MOST_PAINT_LAYERS],
    work: [f32; 4],
    coarse_work: [f32; 4],
    land_fill: FillData,
    water_fill: FillData,
    live_fill: FillData,
}

/// See `Fill` in the shaders.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FillData {
    place: [f32; 4],
    shift: [f32; 4],
    tone: [f32; 4],
    color: [f32; 4],
}

impl FillData {
    fn new(f: &Fill, on_water: bool) -> FillData {
        let (sin, cos) = if f.rotation == 0.0 { (0.0, 1.0) } else { f.rotation.to_radians().sin_cos() };
        let a = f.adjust;
        FillData {
            place: [f.texture_size, cos, sin, if f.color.is_some() { 1.0 } else { 0.0 }],
            shift: [f.offset[0], f.offset[1], a.hue.to_radians(), a.saturation],
            tone: [a.brightness, a.contrast, if a == Default::default() { 0.0 } else { 1.0 }, f.hides_repeats(on_water) as u8 as f32],
            color: linear(f.color.unwrap_or_default()),
        }
    }
}

/// A color as people pick it, turned into amounts of light.
fn linear(c: [f32; 3]) -> [f32; 4] {
    let [r, g, b] = c.map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
    [r, g, b, 1.0]
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Segment {
    ends: [f32; 4],
    shape: [f32; 4],
    seed: u32,
    press: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ShapeData {
    shape: [f32; 4],
    seed: [u32; 4],
    points: [[f32; 2]; MAX_SHAPE_POINTS],
}

/// How one stroke or shape is painted.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PaintData {
    shape: [f32; 4],
    style: [f32; 2],
    seed: u32,
    fill: FillData,
}

impl PaintData {
    /// `side` is land or water. Softness is measured against `size`, and ragged edges against `bays`.
    fn new(side: Layer, style: &PaintStyle, size: f32, bays: f32, rough: f32, seed: u32) -> PaintData {
        let on_water = if side == Layer::Water { 1.0 } else { 0.0 };
        PaintData { shape: [size, rough, style.softness, bays], style: [style.opacity, on_water], seed, fill: FillData::new(&style.fill, on_water > 0.5) }
    }

    fn of(c: &Command, look: &Look) -> Option<PaintData> {
        let (layer, style) = c.paint()?;
        let layer = look.side(layer);
        Some(match (c.stroke(), c.shape()) {
            (Some(s), _) => PaintData::new(layer, style, s.radius, s.bays(), s.rough, s.seed),
            (_, Some(s)) => PaintData::new(layer, style, s.rough_size, s.rough_size, s.rough, s.seed),
            _ => return None,
        })
    }
}

/// What a command draws on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Field,
    Paint(Layer),
}

impl Target {
    fn of(c: &Command) -> Option<Target> {
        if c.is_land() { Some(Target::Field) } else { c.paint().map(|(layer, _)| Target::Paint(layer)) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Pass {
    LandAdd,
    LandSub,
    ShapeAdd,
    ShapeSub,
    ShapeMask,
    Mask,
    ClearField,
    ClearMask,
    ClearPaint,
    Paint,
    Erase,
    Seed,
    Jump,
    Near,
    Gather,
    FarJump,
    Far,
    Compose,
    Shrink,
}

struct Program {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

struct GpuTile {
    view: wgpu::TextureView,
    /// Where it came from, to notice when the file changes.
    source: Option<Source>,
}

/// The graphics card, the compiled shaders and the loaded textures.
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    programs: HashMap<Pass, Program>,
    tiles: RwLock<HashMap<String, GpuTile>>,
    missing: GpuTile,
    /// Stands in for water paint until there is some.
    blank: wgpu::TextureView,
    sampler: wgpu::Sampler,
    jumps: Vec<wgpu::Buffer>,
    stage: stage::Programs,
    /// The pictures that stamps use.
    pub images: stage::Images,
}

/// A pixel rectangle: x, y, width, height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Gpu {
    /// Opens the graphics card without a window. With MAPMAKER_SOFTWARE set, the processor draws
    /// instead, for computers without a graphics card, such as build servers.
    pub fn headless(tiles: &[Tile]) -> Result<Gpu, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: std::env::var_os("MAPMAKER_SOFTWARE").is_some(),
            ..Default::default()
        }))
        .map_err(|e| format!("no usable graphics card: {e}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&device_needs(&adapter)))
            .map_err(|e| format!("could not open the graphics card: {e}"))?;
        Ok(Gpu::new(device, queue, tiles))
    }

    pub fn new(device: wgpu::Device, queue: wgpu::Queue, tiles: &[Tile]) -> Gpu {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ground"),
            source: wgpu::ShaderSource::Wgsl([include_str!("shaders.wgsl"), include_str!("common.wgsl")].concat().into()),
        });
        let programs = PASSES.iter().map(|p| (p.pass, p.build(&device, &shader))).collect();
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 1,
            ..Default::default()
        });
        let jumps = (0..13)
            .map(|i| {
                device.create_buffer_init(&BufferInitDescriptor {
                    label: None,
                    contents: bytemuck::bytes_of(&[(1u32 << i) as f32, 0.0, 0.0, 0.0]),
                    usage: wgpu::BufferUsages::UNIFORM,
                })
            })
            .collect();
        // A missing texture shows as an obvious checkerboard instead of failing.
        let checker = (0..64u32).flat_map(|i| if (i % 8 / 4 + i / 32) % 2 == 0 { [255, 0, 200, 255] } else { [40, 40, 40, 255] });
        let missing = Tile { name: String::new(), width: 8, height: 8, rgba: checker.collect() };
        let missing = upload(&device, &queue, &missing);
        let tiles = tiles.iter().map(|t| (t.name.clone(), upload(&device, &queue, t))).collect();
        let blank = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("blank"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PAINT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        }).create_view(&Default::default());
        let stage = stage::Programs::new(&device);
        Gpu { device, queue, programs, tiles: RwLock::new(tiles), missing, blank, sampler, jumps, stage, images: Default::default() }
    }

    fn tile(&self, name: &str) -> wgpu::TextureView {
        self.tiles.read().expect("not poisoned").get(name).unwrap_or(&self.missing).view.clone()
    }

    /// True if this texture is loaded and its file hasn't changed since.
    pub fn is_loaded(&self, library: &Library, name: &str) -> bool {
        let now = library.get(name).map(|e| &e.source);
        self.tiles.read().expect("not poisoned").get(name).is_some_and(|t| t.source.as_ref() == now)
    }

    /// Loads the textures that aren't loaded yet, or whose files changed. Can run on any thread.
    /// Returns the problems. A texture that can't be loaded is drawn as a checkerboard.
    pub fn load(&self, library: &Library, names: &BTreeSet<String>) -> Vec<String> {
        let todo = names.iter().filter(|n| !self.is_loaded(library, n)).collect();
        load_all(library, todo, |name, tile, source| {
            let ready = GpuTile { source: Some(source), ..upload(&self.device, &self.queue, &tile) };
            self.tiles.write().expect("not poisoned").insert(name, ready);
        })
    }

    pub fn has_stamp(&self, library: &Library, name: &str) -> bool {
        let now = library.get(name).map(|e| &e.source);
        self.images.all.read().expect("not poisoned").get(name).is_some_and(|t| t.source.as_ref() == now)
    }

    /// The same for the pictures that stamps use.
    pub fn load_stamps(&self, library: &Library, names: &BTreeSet<String>) -> Vec<String> {
        let todo: Vec<_> = names.iter().filter(|n| !self.has_stamp(library, n)).collect();
        if todo.is_empty() {
            return vec![];
        }
        let problems = load_all(library, todo, |name, tile, source| {
            let ready = stage::upload_stamp(self, &tile, Some(source));
            self.images.all.write().expect("not poisoned").insert(name, ready);
        });
        self.images.version.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        problems
    }

    /// Loads every texture and stamp a map uses.
    pub fn load_map(&self, library: &Library, map: &Map) -> Vec<String> {
        let (stamps, textures) = map.scene().images();
        let mut names = map.textures();
        names.extend(textures);
        let mut problems = self.load(library, &names);
        problems.extend(self.load_stamps(library, &stamps));
        problems
    }
    fn shape_bind(&self, canvas: &wgpu::Buffer, s: &Shape) -> wgpu::BindGroup {
        let mut points = [[0.0; 2]; MAX_SHAPE_POINTS];
        points[..s.points.len()].copy_from_slice(&s.points);
        let data = self.device.create_buffer_init(&BufferInitDescriptor {
            label: Some("shape"),
            contents: bytemuck::bytes_of(&ShapeData { shape: [s.rough_size, s.rough, s.points.len() as f32, s.rough_size], seed: [s.seed, 0, 0, 0], points }),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        self.bind(Pass::ShapeAdd, &[(0, canvas.as_entire_binding()), (12, data.as_entire_binding())])
    }

    /// Waits until the graphics card has finished everything sent so far.
    pub fn wait(&self) {
        self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).expect("graphics card stopped responding");
    }

    fn segments(&self, segments: &[Segment]) -> wgpu::Buffer {
        self.device.create_buffer_init(&BufferInitDescriptor {
            label: Some("segments"),
            contents: bytemuck::cast_slice(segments),
            usage: wgpu::BufferUsages::VERTEX,
        })
    }

    fn bind(&self, pass: Pass, items: &[(u32, wgpu::BindingResource)]) -> wgpu::BindGroup {
        let entries: Vec<_> = items.iter().map(|(b, r)| wgpu::BindGroupEntry { binding: *b, resource: r.clone() }).collect();
        self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.programs[&pass].layout, entries: &entries })
    }
}

/// Reads images on several threads and hands each one to `ready`. Returns the problems.
fn load_all(library: &Library, todo: Vec<&String>, ready: impl Fn(String, Tile, Source) + Sync) -> Vec<String> {
    let count = todo.len().min(4);
    let (todo, problems) = (Mutex::new(todo), Mutex::new(vec![]));
    std::thread::scope(|s| {
        for _ in 0..count {
            s.spawn(|| loop {
                let Some(name) = todo.lock().expect("not poisoned").pop() else { return };
                match library.get(name).ok_or_else(|| format!("the image \"{name}\" is missing")).and_then(|e| Ok((e.load()?, e))) {
                    Ok((tile, e)) => ready(name.clone(), tile, e.source.clone()),
                    Err(e) => problems.lock().expect("not poisoned").push(e),
                }
            });
        }
    });
    let mut problems = problems.into_inner().expect("not poisoned");
    problems.sort();
    problems
}

/// Turns an amount of light into a color value.
fn encode(v: f32) -> u8 {
    let c = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (c * 255.0 + 0.5) as u8
}

/// What the renderer needs from a graphics device. The editor uses this too.
pub fn device_needs(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
    wgpu::DeviceDescriptor { label: Some("map renderer"), required_features: stage::FEATURES, required_limits: adapter.limits(), ..Default::default() }
}

fn mip_count(w: u32, h: u32) -> u32 {
    w.max(h).ilog2() + 1
}

fn upload(device: &wgpu::Device, queue: &wgpu::Queue, t: &Tile) -> GpuTile {
    let to_shown: Vec<u8> = (0..4096).map(|i| ((i as f32 / 4095.0).powf(1.0 / 2.2) * 255.0 + 0.5) as u8).collect();
    let to_linear: Vec<f32> = (0..256).map(|i| (i as f32 / 255.0).powf(2.2)).collect();
    let mut data = t.rgba.clone();
    let (mut w, mut h) = (t.width as usize, t.height as usize);
    let mut level = t.rgba.clone();
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = Vec::with_capacity(nw * nh * 4);
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let at = |dx: usize, dy: usize| to_linear[level[((y * 2 + dy).min(h - 1) * w + (x * 2 + dx).min(w - 1)) * 4 + c] as usize];
                    let mean = (at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) / 4.0;
                    next.push(to_shown[(mean * 4095.0 + 0.5) as usize]);
                }
            }
        }
        data.extend_from_slice(&next);
        (level, w, h) = (next, nw, nh);
    }
    let texture = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some(&t.name),
            size: wgpu::Extent3d { width: t.width, height: t.height, depth_or_array_layers: 1 },
            mip_level_count: mip_count(t.width, t.height),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &data,
    );
    GpuTile { view: texture.create_view(&Default::default()), source: None }
}

// ---- shader programs ----

struct PassSpec {
    pass: Pass,
    vertex: &'static str,
    fragment: &'static str,
    target: wgpu::TextureFormat,
    blend: Option<(wgpu::BlendFactor, wgpu::BlendFactor, wgpu::BlendOperation)>,
    bindings: &'static [u32],
}

const fn spec(pass: Pass, vertex: &'static str, fragment: &'static str, target: wgpu::TextureFormat, bindings: &'static [u32]) -> PassSpec {
    PassSpec { pass, vertex, fragment, target, blend: None, bindings }
}

const fn blended(mut s: PassSpec, src: wgpu::BlendFactor, dst: wgpu::BlendFactor, op: wgpu::BlendOperation) -> PassSpec {
    s.blend = Some((src, dst, op));
    s
}

use wgpu::{BlendFactor as F, BlendOperation as Op};
const PASSES: &[PassSpec] = &[
    blended(spec(Pass::LandAdd, "segment_vs", "land_add_fs", FIELD, &[0]), F::One, F::One, Op::Max),
    blended(spec(Pass::LandSub, "segment_vs", "land_sub_fs", FIELD, &[0]), F::One, F::One, Op::Min),
    blended(spec(Pass::ShapeAdd, "full_vs", "shape_add_fs", FIELD, &[0, 12]), F::One, F::One, Op::Max),
    blended(spec(Pass::ShapeSub, "full_vs", "shape_sub_fs", FIELD, &[0, 12]), F::One, F::One, Op::Min),
    blended(spec(Pass::ShapeMask, "full_vs", "shape_mask_fs", MASK, &[0, 12]), F::One, F::One, Op::Max),
    blended(spec(Pass::Mask, "segment_vs", "mask_fs", MASK, &[0]), F::One, F::One, Op::Max),
    spec(Pass::ClearField, "full_vs", "clear_field_fs", FIELD, &[]),
    spec(Pass::ClearMask, "full_vs", "clear_field_fs", MASK, &[]),
    spec(Pass::ClearPaint, "full_vs", "clear_zero_fs", PAINT, &[]),
    blended(spec(Pass::Paint, "paint_vs", "paint_fs", PAINT, &[0, 5, 8, 9]), F::One, F::OneMinusSrcAlpha, Op::Add),
    blended(spec(Pass::Erase, "paint_vs", "paint_fs", PAINT, &[0, 5, 8, 9]), F::Zero, F::OneMinusSrcAlpha, Op::Add),
    spec(Pass::Seed, "full_vs", "seed_fs", SEED, &[0, 1]),
    spec(Pass::Jump, "full_vs", "jump_fs", SEED, &[0, 2, 10]),
    spec(Pass::Near, "full_vs", "near_fs", FIELD, &[0, 1, 2]),
    spec(Pass::Gather, "full_vs", "gather_fs", FAR_SEED, &[0, 2]),
    spec(Pass::FarJump, "full_vs", "far_jump_fs", FAR_SEED, &[0, 2, 10]),
    spec(Pass::Far, "full_vs", "far_fs", FAR, &[0, 2]),
    spec(Pass::Compose, "full_vs", "compose_fs", PICTURE, &[0, 3, 4, 5, 6, 7, 8, 9, 13, 14, 15, 16, 17, 18, 19, 20, 21]),
    spec(Pass::Shrink, "full_vs", "shrink_fs", PICTURE, &[11]),
];

impl PassSpec {
    fn build(&self, device: &wgpu::Device, shader: &wgpu::ShaderModule) -> Program {
        let entries: Vec<_> = self
            .bindings
            .iter()
            .map(|&binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: match binding {
                    0 | 10 | 12 => wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    9 => wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    _ => wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: !matches!(binding, 2 | 13 | 21) },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                },
                count: None,
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let segment = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Uint32, 3 => Float32x2];
        let style = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x2, 2 => Uint32, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4];
        let instances = |stride: usize, attributes| {
            Some(wgpu::VertexBufferLayout { array_stride: stride as u64, step_mode: wgpu::VertexStepMode::Instance, attributes })
        };
        let buffers = match self.vertex {
            "segment_vs" => vec![instances(size_of::<Segment>(), &segment)],
            "paint_vs" => vec![instances(size_of::<PaintData>(), &style)],
            _ => vec![],
        };
        let blend = self.blend.map(|(src_factor, dst_factor, operation)| {
            let c = wgpu::BlendComponent { src_factor, dst_factor, operation };
            wgpu::BlendState { color: c, alpha: c }
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(self.fragment),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: shader, entry_point: Some(self.vertex), compilation_options: Default::default(), buffers: &buffers },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(self.fragment),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: self.target, blend, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Program { pipeline, layout }
    }
}

// ---- canvas ----

/// One area of a map at one pixel size, plus a margin so that shadows and
/// ripples from just outside the edge are drawn correctly.
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub margin: u32,
    pub ppu: f32,
    full: Area,
    origin: [f32; 2],
    /// The coast reach that distances were last measured for. Tiny errors in the measurement
    /// depend on it, so a new reach always means measuring again, even a shorter one.
    measured: Cell<f32>,
    data: wgpu::Buffer,
    field: wgpu::TextureView,
    seeds: [wgpu::TextureView; 2],
    /// The coast crossing in each coarse cell, before it spreads outwards.
    gathered: wgpu::TextureView,
    far_seeds: [wgpu::TextureView; 2],
    /// Distance to the coast: per pixel close to it, and per coarse cell further out.
    near: wgpu::TextureView,
    far: wgpu::TextureView,
    mask: wgpu::TextureView,
    paint: wgpu::TextureView,
    /// Only made once something is painted on water.
    water_paint: Option<wgpu::TextureView>,
    /// The extra paint layers that something was painted on, and which side of the coast it was drawn for.
    extra: HashMap<Id, (Layer, wgpu::TextureView)>,
    picture: wgpu::Texture,
    levels: Vec<wgpu::TextureView>,
    draw_bind: HashMap<Pass, wgpu::BindGroup>,
    seed_bind: wgpu::BindGroup,
    jump_binds: Vec<[wgpu::BindGroup; 2]>,
    near_binds: [wgpu::BindGroup; 2],
    gather_bind: wgpu::BindGroup,
    /// For each step: reading from `gathered`, then from each of `far_seeds`.
    far_jump_binds: Vec<[wgpu::BindGroup; 3]>,
    far_binds: [wgpu::BindGroup; 2],
    compose_bind: wgpu::BindGroup,
    shrink_binds: Vec<wgpu::BindGroup>,
    live: Option<Live>,
    look: Look,
    show: Show,
    transparent: bool,
    /// A much coarser canvas that sees far enough for the coast's glow. Only made if there is one.
    wide: Option<Box<Canvas>>,
    /// Whether this is such a canvas. It only measures distances and never makes a picture.
    is_wide: bool,
    /// The land as it was before the stroke being drawn. Only kept when undo is needed.
    land_before: Option<wgpu::TextureView>,
    steps: Vec<Step>,
}

/// What a canvas is for, which decides the extra pictures it keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// Drawn once and read back.
    Export,
    /// The editor's whole map: fast undo, and smaller copies for zooming out.
    Screen,
    /// The editor's close-up of the visible area: fast undo only.
    CloseUp,
}

/// A temporary view of the map. It never changes the map or its exports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Show {
    pub land: bool,
    pub water: bool,
    pub stamps: bool,
    pub lines: bool,
    pub shapes: bool,
    pub text: bool,
    pub notes: bool,
    pub grid: bool,
}

impl Show {
    pub const NOTHING: Show = Show { land: false, water: false, stamps: false, lines: false, shapes: false, text: false, notes: false, grid: false };
    pub const ALL: Show = Show { land: true, water: true, stamps: true, lines: true, shapes: true, text: true, notes: true, grid: true };

    /// Ready-made choices of what to show.
    pub fn presets() -> [(&'static str, Show); 4] {
        let ground = Show { land: true, water: true, ..Show::NOTHING };
        [("Everything", Show::ALL), ("Terrain only", ground), ("Labels only", Show { text: true, ..ground }), ("No labels or notes", Show { text: false, notes: false, ..Show::ALL })]
    }
}

impl Default for Show {
    fn default() -> Self {
        Show::ALL
    }
}

/// How a small area looked before one command, so undo can put it back.
struct Step {
    index: usize,
    target: Target,
    /// None if the command didn't reach this canvas.
    before: Option<(Area, wgpu::Texture)>,
}

/// How many recent steps can be undone instantly, and the most graphics memory they may use.
const KEEP_STEPS: usize = 60;
const KEEP_BYTES: u64 = 512 << 20;

fn step_bytes(a: Area, target: Target) -> u64 {
    a.w as u64 * a.h as u64 * if target == Target::Field { 2 } else { 8 }
}

struct Live {
    kind: LiveKind,
    stroke: Stroke,
}

enum LiveKind {
    Land(LandOp),
    Paint(Layer, PaintStyle),
}

/// Pixels per map unit on the canvas that measures distances for the coast's glow.
const WIDE_PPU: f32 = 0.125;

/// The area in which these commands change the land.
fn land_area(commands: &[Command]) -> Option<Rect> {
    commands.iter().filter(|c| c.is_land()).filter_map(Command::bounds).reduce(|a, b| Rect { min: [0, 1].map(|i| a.min[i].min(b.min[i])), max: [0, 1].map(|i| a.max[i].max(b.max[i])) })
}

/// Pixels of margin needed for coast effects at a given scale.
fn margin_px(reach: f32, ppu: f32) -> u32 {
    (reach * ppu).ceil() as u32 + 2
}

impl Canvas {
    /// A canvas for a whole map, with `long_side` pixels along its longer side.
    pub fn whole_map(gpu: &Gpu, map: &Map, long_side: u32, used_for: Use) -> Canvas {
        let [w, h] = map.size();
        let ppu = long_side as f32 / w.max(h);
        Canvas::new(gpu, &map.look(), ppu, (w * ppu).round() as u32, (h * ppu).round() as u32, used_for)
    }

    pub fn new(gpu: &Gpu, look: &Look, ppu: f32, width: u32, height: u32, used_for: Use) -> Canvas {
        // The editor's whole map leaves room for any coast, so changing it never needs a new canvas.
        let margin = margin_px(if used_for == Use::Screen { Coast::MAX_REACH } else { look.coast.reach() }, ppu);
        let mut c = Canvas::with_margin(gpu, look, ppu, [width, height], margin, used_for);
        c.widen(gpu);
        c
    }

    /// Makes the wide canvas if the look needs one. Returns true if it is new, and so still empty.
    fn widen(&mut self, gpu: &Gpu) -> bool {
        if self.is_wide || self.look.coast.glow <= 0.0 || self.wide.is_some() {
            return false;
        }
        let size = [self.width, self.height].map(|v| (v as f32 / self.ppu * WIDE_PPU).ceil() as u32 + 2);
        let mut wide = Canvas::with_margin(gpu, &self.look, WIDE_PPU, size, margin_px(Coast::MAX_GLOW, WIDE_PPU) + 4 * CELL, Use::Export);
        wide.is_wide = true;
        self.wide = Some(Box::new(wide));
        self.place_wide(gpu);
        self.rebind(gpu, None);
        self.write_data(gpu);
        true
    }

    /// Puts the wide canvas around this one.
    fn place_wide(&mut self, gpu: &Gpu) {
        let at = self.origin.map(|v| ((v + self.margin as f32) / self.ppu * WIDE_PPU).floor().max(0.0) as u32);
        if let Some(w) = &mut self.wide {
            w.move_to(gpu, at[0], at[1]);
        }
    }

    /// Makes the wide canvas follow this one's look, and redraws the land on it inside `area`, in map units.
    /// Goes before drawing this canvas, whose picture depends on it.
    fn update_wide(&mut self, gpu: &Gpu, map: &Map, area: Option<Rect>, count: usize) {
        let new = self.widen(gpu);
        let Some(w) = &mut self.wide else { return };
        if new {
            w.replay(gpu, map, w.full, Some(&[Target::Field]), 0..count);
            return;
        }
        w.set_look_here(gpu, &self.look);
        if let Some(clip) = area.and_then(|r| w.area(r)) {
            w.replay(gpu, map, clip, Some(&[Target::Field]), 0..count);
        }
    }

    fn with_margin(gpu: &Gpu, look: &Look, ppu: f32, [width, height]: [u32; 2], margin: u32, used_for: Use) -> Canvas {
        let (w, h) = (width + margin * 2, height + margin * 2);
        let limit = gpu.device.limits().max_texture_dimension_2d;
        assert!(w <= limit && h <= limit, "canvas {w}x{h} is larger than this graphics card allows ({limit})");
        let make_sized = |label, format, mips, w, h| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: mips,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let make = |label, format, mips| make_sized(label, format, mips, w, h);
        let coarse = |label, format| make_sized(label, format, 1, w / CELL + 2, h / CELL + 2).create_view(&Default::default());
        let view = |label, format| make(label, format, 1).create_view(&Default::default());
        let picture = make("picture", PICTURE, if used_for == Use::Screen { 6 } else { 1 });
        let levels: Vec<_> = (0..picture.mip_level_count())
            .map(|i| picture.create_view(&wgpu::TextureViewDescriptor { base_mip_level: i, mip_level_count: Some(1), ..Default::default() }))
            .collect();
        let data = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("canvas"),
            size: size_of::<CanvasData>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let field = view("field", FIELD);
        let seeds = [view("seeds a", SEED), view("seeds b", SEED)];
        let (near, mask, paint) = (view("near", FIELD), view("mask", MASK), view("paint", PAINT));
        let d = || (0, data.as_entire_binding());
        let tex = wgpu::BindingResource::TextureView;
        let draw_bind = [Pass::LandAdd, Pass::LandSub, Pass::Mask].map(|p| (p, gpu.bind(p, &[d()]))).into_iter()
            .chain([Pass::ClearField, Pass::ClearMask, Pass::ClearPaint].map(|p| (p, gpu.bind(p, &[]))))
            .collect();
        let seed_bind = gpu.bind(Pass::Seed, &[d(), (1, tex(&field))]);
        let jump_binds = gpu.jumps.iter()
            .map(|j| [0, 1].map(|s: usize| gpu.bind(Pass::Jump, &[d(), (2, tex(&seeds[s])), (10, j.as_entire_binding())])))
            .collect();
        let near_binds = [0, 1].map(|s: usize| gpu.bind(Pass::Near, &[d(), (1, tex(&field)), (2, tex(&seeds[s]))]));
        let (gathered, far_seeds, far) = (coarse("gathered", FAR_SEED), [coarse("far seeds a", FAR_SEED), coarse("far seeds b", FAR_SEED)], coarse("far", FAR));
        let gather_bind = gpu.bind(Pass::Gather, &[d(), (2, tex(&seeds[0]))]);
        let far_jump_binds = gpu.jumps.iter()
            .map(|j| [&gathered, &far_seeds[0], &far_seeds[1]].map(|s| gpu.bind(Pass::FarJump, &[d(), (2, tex(s)), (10, j.as_entire_binding())])))
            .collect();
        let far_binds = [0, 1].map(|s: usize| gpu.bind(Pass::Far, &[d(), (2, tex(&far_seeds[s]))]));
        let compose_bind = compose_bind(gpu, &data, [&near, &far], [&paint, &gpu.blank], [&gpu.blank; MOST_PAINT_LAYERS], &mask, &gpu.blank, look, None);
        let shrink_binds = levels.iter().take(levels.len() - 1).map(|l| gpu.bind(Pass::Shrink, &[(11, tex(l))])).collect();
        let c = Canvas {
            width, height, margin, ppu,
            full: Area { x: 0, y: 0, w, h },
            origin: [-(margin as f32); 2],
            measured: Cell::new(0.0),
            data, field, seeds, gathered, far_seeds, near, far, mask, paint, water_paint: None, extra: HashMap::new(), picture, levels,
            draw_bind, seed_bind, jump_binds, near_binds, gather_bind, far_jump_binds, far_binds, compose_bind, shrink_binds,
            live: None,
            look: look.clone(),
            show: Show::default(),
            transparent: false,
            wide: None,
            is_wide: false,
            land_before: (used_for != Use::Export).then(|| view("land before", FIELD)),
            steps: vec![],
        };
        c.write_data(gpu);
        c
    }

    /// The finished picture, including the margin. `uv` gives the part without it.
    pub fn view(&self) -> wgpu::TextureView {
        self.picture.create_view(&Default::default())
    }

    pub fn uv(&self) -> [f32; 4] {
        let (w, h, m) = (self.full.w as f32, self.full.h as f32, self.margin as f32);
        [m / w, m / h, 1.0 - m / w, 1.0 - m / h]
    }

    /// Moves the canvas so its first pixel (after the margin) is this pixel of the whole map.
    pub fn move_to(&mut self, gpu: &Gpu, x: u32, y: u32) {
        let m = self.margin as f32;
        self.origin = [x as f32 - m, y as f32 - m];
        self.place_wide(gpu);
        self.write_data(gpu);
    }

    fn write_data(&self, gpu: &Gpu) {
        let c = &self.look.coast;
        let mut live_mode = 0.0;
        let mut live = PaintData { shape: [1.0, 0.0, 0.0, 1.0], ..Zeroable::zeroed() };
        if let Some(Live { kind: LiveKind::Paint(layer, style), stroke: s }) = &self.live {
            live_mode = if style.fill.is_empty() { 2.0 } else { 1.0 };
            live = PaintData::new(self.look.side(*layer), style, s.radius, s.bays(), s.rough, s.seed);
        }
        let color = |c: [f32; 3]| {
            let [r, g, b] = c.map(|v| v.powf(2.2));
            [r, g, b, 1.0]
        };
        let shown = |s: LayerState, on: bool| if s.visible && on { s.opacity } else { 0.0 };
        gpu.queue.write_buffer(&self.data, 0, bytemuck::bytes_of(&CanvasData {
            origin_px: self.origin,
            size_px: [self.full.w as f32, self.full.h as f32],
            ppu: self.ppu,
            reach: self.reach(),
            outline_width: c.outline_width,
            inner_shadow: c.inner_shadow,
            inner_shadow_strength: c.inner_shadow_strength,
            shallows: c.shallows,
            shallows_strength: c.shallows_strength,
            ripple_count: c.ripple_count as f32,
            ripple_gap: c.ripple_gap,
            ripple_width: c.ripple_width,
            ripple_strength: c.ripple_strength,
            live_layer: match &self.live {
                Some(Live { kind: LiveKind::Paint(l @ Layer::Extra(_), _), .. }) => {
                    self.look.extra.iter().position(|e| Layer::Extra(e.id) == *l).map_or(-1.0, |i| i as f32 + 2.0)
                }
                _ => live.style[1],
            },
            transparent: if self.transparent { 1.0 } else { 0.0 },
            unused: 0.0,
            live_opacity: live.style[0],
            live_mode,
            land_opacity: shown(self.look.land, self.show.land),
            water_opacity: shown(self.look.water, self.show.water),
            phase: self.origin.map(|v| v.rem_euclid(CELL as f32)),
            outline_color: color(c.outline_color),
            shallows_color: color(c.shallows_color),
            ripple_color: color(c.ripple_color),
            base_color: color(self.look.base_color.map(|v| v as f32 / 255.0)),
            lines: [c.outline_strength, c.outline_softness, c.ripple_spread, c.ripple_softness],
            shore: [c.shore, c.shore_strength, c.shore_uneven, if c.shore_over_paint { 1.0 } else { 0.0 }],
            shore_color: color(c.shore_color),
            glow: [c.glow, c.glow_strength, c.glow_uneven, 0.0],
            glow_color: color(c.glow_color),
            wide: self.wide.as_ref().filter(|_| c.glow > 0.0).map_or([0.0; 4], |w| {
                let first = w.origin.map(|v| (v.rem_euclid(CELL as f32) - v) / CELL as f32);
                [w.ppu / CELL as f32, first[0], first[1], 1.0]
            }),
            live_shape: live.shape,
            live_seed: [live.seed, 0, 0, 0],
            extra: std::array::from_fn(|i| {
                let Some(l) = self.look.extra.get(i).filter(|l| self.extra.contains_key(&l.id)) else { return [0.0; 4] };
                [shown(LayerState { visible: l.visible, opacity: l.opacity }, true), if l.on == Layer::Water { 1.0 } else { 0.0 }, 0.0, 0.0]
            }),
            work: [0.0; 4],
            coarse_work: [0.0; 4],
            land_fill: FillData::new(&self.look.land_ground, false),
            water_fill: FillData::new(&self.look.water_ground, true),
            live_fill: live.fill,
        }));
    }

    /// Map area to pixels on this canvas, or None if it is entirely off it.
    fn area(&self, r: Rect) -> Option<Area> {
        let edge = |v: f32, axis: usize, extra: f32, max: u32| (v * self.ppu - self.origin[axis] + extra).clamp(0.0, max as f32) as u32;
        let (x0, y0) = (edge(r.min[0], 0, -2.0, self.full.w), edge(r.min[1], 1, -2.0, self.full.h));
        let (x1, y1) = (edge(r.max[0], 0, 3.0, self.full.w), edge(r.max[1], 1, 3.0, self.full.h));
        (x1 > x0 && y1 > y0).then(|| Area { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
    }

    fn grow(&self, a: Area, by: u32) -> Area {
        let (x, y) = (a.x.saturating_sub(by), a.y.saturating_sub(by));
        Area { x, y, w: (a.x + a.w + by).min(self.full.w) - x, h: (a.y + a.h + by).min(self.full.h) - y }
    }

    /// Redraws everything.
    pub fn draw(&mut self, gpu: &Gpu, map: &Map) {
        self.draw_part(gpu, map, 0..map.commands().len());
    }

    /// Draws a run of commands, so a big redraw can be spread over several frames.
    /// Start from 0 and go in order; the picture is ready once the last command is drawn.
    pub fn draw_part(&mut self, gpu: &Gpu, map: &Map, part: Range<usize>) {
        if part.start == 0 {
            let look = map.look();
            self.forget_layers(&look);
            self.adopt(gpu, &look);
            self.steps.clear();
            self.widen(gpu);
        }
        if let Some(w) = &mut self.wide {
            if part.start == 0 {
                w.adopt(gpu, &self.look);
            }
            w.replay(gpu, map, w.full, Some(&[Target::Field]), part.clone());
        }
        self.replay(gpu, map, self.full, None, part);
    }

    /// Leaves out the base color. Set this before drawing.
    pub fn set_transparent(&mut self, on: bool) {
        self.transparent = on;
    }

    /// Changes what is temporarily shown.
    pub fn set_show(&mut self, gpu: &Gpu, show: Show) {
        let before = (self.show.land, self.show.water);
        self.show = show;
        if before != (show.land, show.water) {
            self.refresh(gpu);
        }
    }

    /// False if this look's coast reaches further than this canvas has room for. It then needs a new canvas.
    pub fn has_room_for(&self, look: &Look) -> bool {
        self.is_wide || margin_px(look.coast.reach(), self.ppu) <= self.margin
    }

    /// How far from the coast this canvas measures.
    fn reach(&self) -> f32 {
        if self.is_wide { self.look.coast.glow } else { self.look.coast.reach() }
    }

    fn reach_px(&self) -> u32 {
        margin_px(self.reach(), self.ppu).min(self.margin)
    }

    /// How far a change to the land shows, in pixels.
    fn effect_px(&self) -> u32 {
        // The wide canvas measures in large cells, so a change there spreads a little further.
        let glow = if self.wide.is_some() { margin_px(self.look.coast.glow + 2.0 * CELL as f32 / WIDE_PPU, self.ppu) } else { 0 };
        self.reach_px().max(glow)
    }

    fn adopt(&mut self, gpu: &Gpu, look: &Look) {
        debug_assert!(self.has_room_for(look));
        self.look.clone_from(look);
        self.rebind(gpu, None);
        self.write_data(gpu);
    }

    /// Points the final picture at the current textures. `live` is what the brush is painting with.
    fn rebind(&mut self, gpu: &Gpu, live: Option<&str>) {
        let paint = [&self.paint, self.water_paint.as_ref().unwrap_or(&gpu.blank)];
        let extra = std::array::from_fn(|i| self.look.extra.get(i).and_then(|l| self.extra.get(&l.id)).map_or(&gpu.blank, |(_, view)| view));
        self.compose_bind = compose_bind(gpu, &self.data, [&self.near, &self.far], paint, extra, &self.mask, self.wide.as_ref().map_or(&gpu.blank, |w| &w.far), &self.look, live);
    }

    /// Lets go of the paint of layers that were removed, or moved to the other side of the coast.
    fn forget_layers(&mut self, look: &Look) {
        self.extra.retain(|id, (side, _)| look.extra(Layer::Extra(*id)).is_some_and(|l| l.on == *side));
        let extra = &self.extra;
        self.steps.retain(|s| !matches!(s.target, Target::Paint(Layer::Extra(id)) if !extra.contains_key(&id)));
    }

    /// Paint layers that show, but whose paint among the first `count` commands isn't drawn yet.
    fn undrawn_layers(&self, map: &Map, count: usize) -> Vec<Target> {
        let layers = self.look.extra.iter().filter(|l| !self.extra.contains_key(&l.id)).map(|l| Layer::Extra(l.id));
        layers.filter(|l| map.commands()[..count].iter().any(|c| c.paint().is_some_and(|p| p.0 == *l))).map(Target::Paint).collect()
    }

    /// Makes room for paint on water or on an extra layer, if this command needs it.
    fn prepare_for(&mut self, gpu: &Gpu, target: Target) {
        let missing = match target {
            Target::Paint(Layer::Water) => self.water_paint.is_none(),
            Target::Paint(Layer::Extra(id)) => !self.extra.contains_key(&id),
            _ => false,
        };
        if missing {
            let like = self.paint.texture();
            let new = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("water paint"),
                size: like.size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: like.dimension(),
                format: like.format(),
                usage: like.usage(),
                view_formats: &[],
            });
            let view = new.create_view(&Default::default());
            if let Target::Paint(layer @ Layer::Extra(id)) = target {
                self.extra.insert(id, (self.look.side(layer), view));
                self.write_data(gpu);
            } else {
                self.water_paint = Some(view);
            }
            self.rebind(gpu, None);
        }
    }

    fn target(&self, t: Target) -> &wgpu::TextureView {
        match t {
            Target::Field => &self.field,
            Target::Paint(Layer::Land) => &self.paint,
            Target::Paint(Layer::Water) => self.water_paint.as_ref().expect("prepared before drawing"),
            Target::Paint(Layer::Extra(id)) => &self.extra.get(&id).expect("prepared before drawing").1,
        }
    }

    /// Shows a different look, for example while a slider is being dragged.
    pub fn set_look(&mut self, gpu: &Gpu, map: &Map, look: &Look) {
        if self.look != *look {
            self.adopt(gpu, look);
            self.update_wide(gpu, map, None, map.commands().len());
            self.refresh(gpu);
        }
    }

    fn set_look_here(&mut self, gpu: &Gpu, look: &Look) {
        if self.look != *look {
            self.adopt(gpu, look);
            self.refresh(gpu);
        }
    }

    fn refresh(&self, gpu: &Gpu) {
        self.write_data(gpu);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        if self.reach() != self.measured.get() {
            // The coast itself hasn't moved, so only the far part needs measuring.
            self.measure_far(gpu, &mut enc, self.full);
        }
        self.compose(gpu, &mut enc, self.full);
        gpu.queue.submit([enc.finish()]);
    }

    /// Updates the picture after the commands `undone` were removed from the end of `map`.
    pub fn undo(&mut self, gpu: &Gpu, map: &Map, undone: &[Command]) {
        let index = map.commands().len();
        let look = map.look();
        let new_look = look != self.look;
        self.forget_layers(&look);
        if new_look {
            self.adopt(gpu, &look);
        }
        self.update_wide(gpu, map, land_area(undone), index);
        self.take_back(gpu, map, index, undone);
        self.steps.retain(|s| s.index < index);
        let undrawn = self.undrawn_layers(map, index);
        if !undrawn.is_empty() {
            self.replay(gpu, map, self.full, Some(&undrawn), 0..index);
        }
        if new_look {
            self.refresh(gpu);
        }
    }

    fn take_back(&mut self, gpu: &Gpu, map: &Map, index: usize, undone: &[Command]) {
        // Only what reached this canvas matters.
        let drawn: Vec<_> = undone.iter().enumerate()
            .filter_map(|(i, c)| Some((index + i, Target::of(c).filter(|t| !matches!(t, Target::Paint(Layer::Extra(id)) if !self.extra.contains_key(id)))?, c.bounds().and_then(|b| self.area(b))?)))
            .collect();
        let Some(clip) = drawn.iter().map(|d| d.2).reduce(around) else { return };
        let kept = drawn.iter().all(|d| self.steps.iter().any(|s| s.index == d.0 && s.before.is_some()));
        if !kept {
            let mut targets: Vec<_> = drawn.iter().map(|d| d.1).collect();
            targets.dedup();
            return self.replay(gpu, map, clip, Some(&targets), 0..index);
        }
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        for step in self.steps.iter().rev().filter(|s| s.index >= index) {
            let Some((area, saved)) = &step.before else { continue };
            let whole = Area { x: 0, y: 0, ..*area };
            copy(&mut enc, saved, whole, self.target(step.target).texture(), *area);
        }
        let land = drawn.iter().any(|d| d.1 == Target::Field);
        self.finish(gpu, &mut enc, clip, land);
        gpu.queue.submit([enc.finish()]);
    }

    /// Updates the picture after commands were added to the end of `map`, from number `from` on.
    pub fn add(&mut self, gpu: &Gpu, map: &Map, from: usize) {
        let added = &map.commands()[from..];
        let look = map.look();
        let mut new_look = look != self.look;
        self.forget_layers(&look);
        if new_look {
            self.adopt(gpu, &look);
        }
        self.update_wide(gpu, map, land_area(added), map.commands().len());
        self.steps.retain(|s| s.index < from);
        let undrawn = self.undrawn_layers(map, from);
        if !undrawn.is_empty() {
            self.replay(gpu, map, self.full, Some(&undrawn), 0..from);
            new_look = true;
        }
        let areas = added.iter().filter_map(|c| c.bounds().and_then(|b| self.area(b)));
        if let Some(clip) = areas.reduce(around) {
            self.replay(gpu, map, clip, None, from..map.commands().len());
        }
        if new_look {
            self.refresh(gpu);
        }
    }

    /// Brings the distances and the picture up to date after drawing inside `clip`.
    fn finish(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, clip: Area, land: bool) {
        if land {
            self.sync_land_before(enc, clip);
            self.measure_coast(gpu, enc, clip);
        }
        self.compose(gpu, enc, if land { self.grow(clip, self.effect_px()) } else { clip });
    }

    /// Copies an area aside so that the command at `index` can be undone instantly.
    fn keep(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, index: usize, target: Target, area: Option<Area>) {
        let Some(land_before) = &self.land_before else { return };
        let source = if target == Target::Field { land_before } else { self.target(target) };
        let before = area.map(|a| {
            let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("undo step"),
                size: wgpu::Extent3d { width: a.w, height: a.h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: source.texture().format(),
                usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            copy(enc, source.texture(), a, &t, Area { x: 0, y: 0, ..a });
            (a, t)
        });
        self.steps.retain(|s| s.index < index);
        self.steps.push(Step { index, target, before });
        let size = |s: &Step| s.before.as_ref().map_or(0, |(a, _)| step_bytes(*a, s.target));
        let mut bytes: u64 = self.steps.iter().map(size).sum();
        while self.steps.len() > KEEP_STEPS || (bytes > KEEP_BYTES && !self.steps.is_empty()) {
            bytes -= size(&self.steps.remove(0));
        }
    }

    /// Draws a run of commands inside `clip`. With `only`, just the ones drawing on those targets.
    /// A run from the start of the map clears the area first.
    fn replay(&mut self, gpu: &Gpu, map: &Map, clip: Area, only: Option<&[Target]>, part: Range<usize>) {
        struct Job<'a> {
            index: usize,
            command: &'a Command,
            target: Target,
            area: Area,
            segments: Range<u32>,
            style: u32,
        }
        let (first, last) = (part.start == 0, part.end == map.commands().len());
        let look = self.look.clone();
        // Paint on a layer that was removed later never shows.
        let wanted = |t: Target| only.is_none_or(|o| o.contains(&t)) && !matches!(t, Target::Paint(l) if !look.has(l));
        let mut segments = vec![];
        let mut styles: Vec<PaintData> = vec![];
        let mut jobs: Vec<Job> = vec![];
        for (index, command) in map.commands().iter().enumerate().take(part.end).skip(part.start) {
            let Some(target) = Target::of(command).filter(|t| wanted(*t)) else { continue };
            let Some(area) = command.bounds().and_then(|b| self.area(b)).and_then(|a| overlap(a, clip)) else { continue };
            let from = segments.len() as u32;
            if let Some(stroke) = command.stroke() {
                push_segments(&mut segments, &stroke.points, &stroke.pressure, stroke, command.paint().map_or(0.0, |(_, s)| s.softness));
            }
            styles.extend(PaintData::of(command, &look));
            jobs.push(Job { index, command, target, area, segments: from..segments.len() as u32, style: styles.len().saturating_sub(1) as u32 });
        }
        segments.push(Segment::zeroed()); // buffers may not be empty
        styles.push(PaintData::zeroed());
        let segments = gpu.segments(&segments);
        let styles = gpu.device.create_buffer_init(&BufferInitDescriptor {
            label: Some("styles"),
            contents: bytemuck::cast_slice(&styles),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let mut paint_binds: HashMap<&str, wgpu::BindGroup> = HashMap::new();
        for j in &jobs {
            self.prepare_for(gpu, j.target);
            if j.command.paint().is_some() {
                let texture = j.command.texture().unwrap_or_default();
                paint_binds.entry(texture).or_insert_with(|| self.paint_bind(gpu, texture));
            }
        }

        // Unless this is an undo, also prepare the latest steps for being undone instantly.
        let mut keep_from = usize::MAX;
        if only.is_none() && self.land_before.is_some() {
            let mut bytes = 0;
            // Counted from the end of the map, not of this part, so every part agrees.
            for (index, c) in map.commands().iter().enumerate().rev().take(KEEP_STEPS) {
                let Some((area, target)) = c.bounds().and_then(|b| self.area(b)).zip(Target::of(c)) else { continue };
                bytes += step_bytes(area, target);
                if bytes > KEEP_BYTES {
                    break;
                }
                keep_from = index;
            }
        }
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        if first {
            if wanted(Target::Field) {
                self.pass(gpu, &mut enc, &self.field, Pass::ClearField, clip, None, &self.draw_bind[&Pass::ClearField], 0..1);
            }
            let extra = self.extra.iter().map(|(id, (_, view))| (Layer::Extra(*id), Some(view)));
            for (layer, view) in [(Layer::Land, Some(&self.paint)), (Layer::Water, self.water_paint.as_ref())].into_iter().chain(extra) {
                if let Some(view) = view.filter(|_| wanted(Target::Paint(layer))) {
                    self.pass(gpu, &mut enc, view, Pass::ClearPaint, clip, None, &self.draw_bind[&Pass::ClearPaint], 0..1);
                }
            }
        }
        for j in jobs {
            if j.index >= keep_from {
                self.keep_during_replay(gpu, &mut enc, j.index, j.target, j.area);
            }
            match j.command {
                Command::LandShape { op, shape } => {
                    let bind = gpu.shape_bind(&self.data, shape);
                    self.pass(gpu, &mut enc, &self.field, shape_pass(*op), j.area, None, &bind, 0..1);
                }
                Command::Land { op, .. } => {
                    let p = land_pass(*op);
                    self.pass(gpu, &mut enc, &self.field, p, j.area, Some(&segments), &self.draw_bind[&p], j.segments);
                }
                Command::Paint { style, .. } | Command::PaintShape { style, .. } => {
                    self.pass(gpu, &mut enc, &self.mask, Pass::ClearMask, j.area, None, &self.draw_bind[&Pass::ClearMask], 0..1);
                    if let Some(shape) = j.command.shape() {
                        self.pass(gpu, &mut enc, &self.mask, Pass::ShapeMask, j.area, None, &gpu.shape_bind(&self.data, shape), 0..1);
                    } else {
                        self.pass(gpu, &mut enc, &self.mask, Pass::Mask, j.area, Some(&segments), &self.draw_bind[&Pass::Mask], j.segments);
                    }
                    let bind = &paint_binds[j.command.texture().unwrap_or_default()];
                    self.pass(gpu, &mut enc, self.target(j.target), paint_pass(style), j.area, Some(&styles), bind, j.style..j.style + 1);
                }
                _ => {}
            }
        }
        if last {
            let land = match only {
                Some(targets) => targets.contains(&Target::Field),
                None => clip == self.full || map.commands()[part].iter().any(Command::is_land),
            };
            self.finish(gpu, &mut enc, clip, land);
        }
        gpu.queue.submit([enc.finish()]);
    }

    fn keep_during_replay(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, index: usize, target: Target, area: Area) {
        if target == Target::Field {
            self.sync_land_before(enc, area);
        }
        self.keep(gpu, enc, index, target, Some(area));
    }

    fn sync_land_before(&self, enc: &mut wgpu::CommandEncoder, area: Area) {
        if let Some(before) = &self.land_before {
            copy(enc, self.field.texture(), area, before.texture(), area);
        }
    }

    fn paint_bind(&self, gpu: &Gpu, texture: &str) -> wgpu::BindGroup {
        use wgpu::BindingResource::{Sampler, TextureView};
        gpu.bind(Pass::Paint, &[(0, self.data.as_entire_binding()), (5, TextureView(&self.mask)), (8, TextureView(&gpu.tile(texture))), (9, Sampler(&gpu.sampler))])
    }

    #[allow(clippy::too_many_arguments)]
    fn pass(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, pass: Pass, a: Area, instances: Option<&wgpu::Buffer>, bind: &wgpu::BindGroup, range: Range<u32>) {
        let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        rp.set_pipeline(&gpu.programs[&pass].pipeline);
        rp.set_scissor_rect(a.x, a.y, a.w, a.h);
        rp.set_bind_group(0, bind, &[]);
        if let Some(b) = instances {
            rp.set_vertex_buffer(0, b.slice(..));
        }
        let corners = if matches!(pass, Pass::LandAdd | Pass::LandSub | Pass::Mask) { 4 } else { 3 };
        rp.draw(0..corners, range);
    }

    /// Updates the distance to the coast after land changed inside `changed`.
    fn measure_coast(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, changed: Area) {
        // Distances change up to NEAR away, and depend on coast up to NEAR beyond that.
        let work = self.grow(changed, NEAR * 2);
        // Pixels outside `work` hold leftovers from earlier updates and must not be read.
        self.set_work(gpu, std::mem::offset_of!(CanvasData, work), work);
        self.pass(gpu, enc, &self.seeds[0], Pass::Seed, work, None, &self.seed_bind, 0..1);
        self.pass(gpu, enc, &self.gathered, Pass::Gather, self.cells(self.grow(changed, 1)), None, &self.gather_bind, 0..1);
        let mut from = 0;
        for step in (0..=NEAR.ilog2() as usize).rev().chain([1, 0]) {
            self.pass(gpu, enc, &self.seeds[1 - from], Pass::Jump, work, None, &self.jump_binds[step][from], 0..1);
            from = 1 - from;
        }
        self.pass(gpu, enc, &self.near, Pass::Near, self.grow(changed, NEAR), None, &self.near_binds[from], 0..1);
        self.measure_far(gpu, enc, changed);
    }

    /// Updates the coarse distances, out to the reach of the coast effects.
    fn measure_far(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, changed: Area) {
        if changed == self.full {
            self.measured.set(self.reach());
        }
        let by = self.reach_px() + CELL * 2;
        let work = self.cells(self.grow(changed, by * 2));
        self.set_work(gpu, std::mem::offset_of!(CanvasData, coarse_work), work);
        let (mut from, mut to) = (0, 0);
        for step in (0..=((by / CELL).max(1).ilog2() as usize).min(gpu.jumps.len() - 1)).rev().chain([1, 0]) {
            self.pass(gpu, enc, &self.far_seeds[to], Pass::FarJump, work, None, &self.far_jump_binds[step][from], 0..1);
            (from, to) = (to + 1, 1 - to);
        }
        self.pass(gpu, enc, &self.far, Pass::Far, self.cells(self.grow(changed, by)), None, &self.far_binds[from - 1], 0..1);
    }

    fn set_work(&self, gpu: &Gpu, offset: usize, a: Area) {
        let edges = [a.x, a.y, a.x + a.w, a.y + a.h].map(|v| v as f32);
        gpu.queue.write_buffer(&self.data, offset as u64, bytemuck::bytes_of(&edges));
    }

    /// The coarse cells that touch an area.
    fn cells(&self, a: Area) -> Area {
        let [px, py] = self.origin.map(|v| v.rem_euclid(CELL as f32) as u32);
        let (x, y) = ((a.x + px) / CELL, (a.y + py) / CELL);
        let (right, bottom) = ((a.x + a.w - 1 + px) / CELL + 1, (a.y + a.h - 1 + py) / CELL + 1);
        Area { x, y, w: right - x, h: bottom - y }
    }

    fn compose(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, a: Area) {
        if self.is_wide {
            return;
        }
        self.pass(gpu, enc, &self.levels[0], Pass::Compose, a, None, &self.compose_bind, 0..1);
        for (i, bind) in self.shrink_binds.iter().enumerate() {
            let s = i + 1;
            let (w, h) = ((self.full.w >> s).max(1), (self.full.h >> s).max(1));
            let (x, y) = ((a.x >> s).min(w - 1), (a.y >> s).min(h - 1));
            let small = Area { x, y, w: (((a.x + a.w) >> s) + 1).min(w) - x, h: (((a.y + a.h) >> s) + 1).min(h) - y };
            self.pass(gpu, enc, &self.levels[s], Pass::Shrink, small, None, bind, 0..1);
        }
    }

    // ---- drawing while the mouse moves ----

    /// Starts a stroke that is shown as it is drawn. Its `stroke.points` should be empty.
    pub fn begin_stroke(&mut self, gpu: &Gpu, like: &Command) {
        let Some(mut stroke) = like.stroke().cloned() else { return };
        if let Some(w) = self.wide.as_mut().filter(|_| like.is_land()) {
            w.begin_stroke(gpu, like);
        }
        stroke.points.clear();
        stroke.pressure.clear();
        let kind = match like {
            Command::Land { op, .. } => LiveKind::Land(*op),
            Command::Paint { layer, style, .. } => {
                self.prepare_for(gpu, Target::Paint(*layer));
                let mut enc = gpu.device.create_command_encoder(&Default::default());
                self.pass(gpu, &mut enc, &self.mask, Pass::ClearMask, self.full, None, &self.draw_bind[&Pass::ClearMask], 0..1);
                gpu.queue.submit([enc.finish()]);
                self.rebind(gpu, Some(&style.fill.texture));
                LiveKind::Paint(*layer, style.clone())
            }
            _ => return,
        };
        self.live = Some(Live { kind, stroke });
        self.write_data(gpu);
    }

    /// Adds points to the current stroke and updates only the area around them.
    /// `pressure` has the share of the radius for each point, or is empty for the full radius.
    pub fn extend_stroke(&mut self, gpu: &Gpu, points: &[[f32; 2]], pressure: &[f32]) {
        if points.is_empty() {
            return;
        }
        if let Some(w) = &mut self.wide {
            w.extend_stroke(gpu, points, pressure);
        }
        let Some(live) = &mut self.live else { return };
        let mut path: Vec<_> = live.stroke.points.last().copied().into_iter().collect();
        path.extend_from_slice(points);
        live.stroke.points.extend_from_slice(points);
        let mut press: Vec<_> = live.stroke.pressure.last().copied().into_iter().collect();
        let new: Vec<_> = (0..points.len()).map(|i| pressure.get(i).copied().unwrap_or(1.0)).collect();
        press.extend_from_slice(&new);
        live.stroke.pressure.extend(new);
        let live = self.live.as_ref().expect("checked above");
        let Some(area) = Rect::around(&path, live.stroke.reach()).and_then(|r| self.area(r)) else { return };
        let mut segments = vec![];
        let softness = if let LiveKind::Paint(_, s) = &live.kind { s.softness } else { 0.0 };
        push_segments(&mut segments, &path, &press, &live.stroke, softness);
        let buffer = gpu.segments(&segments);
        let range = 0..segments.len() as u32;
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        match &live.kind {
            LiveKind::Land(op) => {
                let p = land_pass(*op);
                self.pass(gpu, &mut enc, &self.field, p, area, Some(&buffer), &self.draw_bind[&p], range);
                self.measure_coast(gpu, &mut enc, area);
                self.compose(gpu, &mut enc, self.grow(area, self.effect_px()));
            }
            LiveKind::Paint(..) => {
                self.pass(gpu, &mut enc, &self.mask, Pass::Mask, area, Some(&buffer), &self.draw_bind[&Pass::Mask], range);
                self.compose(gpu, &mut enc, area);
            }
        }
        gpu.queue.submit([enc.finish()]);
    }

    /// Finishes the stroke and returns the command to add to the map, where it will be number `index`.
    pub fn end_stroke(&mut self, gpu: &Gpu, index: usize) -> Option<Command> {
        if let Some(w) = &mut self.wide {
            w.live = None;
        }
        let mut live = self.live.take()?;
        if live.stroke.pressure.iter().all(|p| *p == 1.0) {
            live.stroke.pressure.clear();
        }
        self.write_data(gpu);
        let area = live.stroke.bounds().and_then(|b| self.area(b));
        let done = !live.stroke.points.is_empty();
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        if done {
            let target = match &live.kind {
                LiveKind::Land(_) => Target::Field,
                LiveKind::Paint(layer, _) => Target::Paint(*layer),
            };
            self.keep(gpu, &mut enc, index, target, area);
        }
        let command = match live.kind {
            LiveKind::Land(op) => {
                if let Some(area) = area {
                    self.sync_land_before(&mut enc, area);
                }
                Command::Land { op, stroke: live.stroke }
            }
            LiveKind::Paint(layer, style) => {
                let command = Command::Paint { layer, style, stroke: live.stroke };
                if let (Some(area), Some(data), Some((_, style))) = (area, PaintData::of(&command, &self.look), command.paint()) {
                    let styles = gpu.device.create_buffer_init(&BufferInitDescriptor {
                        label: None,
                        contents: bytemuck::bytes_of(&data),
                        usage: wgpu::BufferUsages::VERTEX,
                    });
                    let bind = self.paint_bind(gpu, command.texture().unwrap_or_default());
                    self.pass(gpu, &mut enc, self.target(Target::Paint(layer)), paint_pass(style), area, Some(&styles), &bind, 0..1);
                    self.compose(gpu, &mut enc, area);
                }
                command
            }
        };
        gpu.queue.submit([enc.finish()]);
        done.then_some(command)
    }

    /// Starts copying the picture (without its margin) back from the graphics card.
    pub fn copy_out(&self, gpu: &Gpu, w: u32, h: u32) -> Pixels {
        copy_out(gpu, &self.picture, self.margin, w, h)
    }

    /// The whole picture as RGB.
    pub fn read_rgb(&self, gpu: &Gpu) -> Result<Vec<u8>, String> {
        let mut out = vec![0; self.width as usize * self.height as usize * 3];
        let pixels = self.copy_out(gpu, self.width, self.height);
        gpu.wait();
        pixels.write(&mut out, self.width as usize, 0, 3)?;
        Ok(out)
    }
}

fn copy_out(gpu: &Gpu, picture: &wgpu::Texture, margin: u32, w: u32, h: u32) -> Pixels {
    let row = (w * 4).next_multiple_of(256);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pixels"),
        size: row as u64 * h as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: picture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: margin, y: margin, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    gpu.queue.submit([enc.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("the picture could not be read back"));
    Pixels { buffer, row: row as usize, w: w as usize, h: h as usize }
}

pub struct Pixels {
    buffer: wgpu::Buffer,
    row: usize,
    w: usize,
    h: usize,
}

impl Pixels {
    /// Copies into an image `image_width` pixels wide, starting at column `x`, with 3 or 4
    /// numbers per pixel. Call `Gpu::wait` first. A drawn pixel is never all zero,
    /// so one that is means the graphics card didn't finish the picture.
    pub fn write(&self, out: &mut [u8], image_width: usize, x: usize, channels: usize) -> Result<(), String> {
        let mut finished = true;
        let data = self.buffer.slice(..).get_mapped_range().expect("wait for the graphics card before reading");
        for y in 0..self.h {
            let from = &data[y * self.row..][..self.w * 4];
            let to = &mut out[(y * image_width + x) * channels..][..self.w * channels];
            for (t, f) in to.chunks_exact_mut(channels).zip(from.as_chunks::<4>().0) {
                t.copy_from_slice(&f[..channels]);
                finished &= *f != [0; 4];
            }
        }
        if finished { Ok(()) } else { Err("the graphics card returned an unfinished picture; nothing was saved".into()) }
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_bind(gpu: &Gpu, data: &wgpu::Buffer, [near, far]: [&wgpu::TextureView; 2], [paint, water_paint]: [&wgpu::TextureView; 2], extra: [&wgpu::TextureView; MOST_PAINT_LAYERS], mask: &wgpu::TextureView, wide: &wgpu::TextureView, look: &Look, live: Option<&str>) -> wgpu::BindGroup {
    use wgpu::BindingResource::{Sampler, TextureView};
    let tiles = [&look.land_ground.texture, &look.water_ground.texture, live.unwrap_or_default()].map(|name| gpu.tile(name));
    let mut items = vec![
        (0, data.as_entire_binding()),
        (3, TextureView(near)),
        (13, TextureView(far)),
        (21, TextureView(wide)),
        (4, TextureView(paint)),
        (14, TextureView(water_paint)),
        (5, TextureView(mask)),
        (6, TextureView(&tiles[0])),
        (7, TextureView(&tiles[1])),
        (8, TextureView(&tiles[2])),
        (9, Sampler(&gpu.sampler)),
    ];
    items.extend(extra.iter().enumerate().map(|(i, view)| (15 + i as u32, TextureView(view))));
    gpu.bind(Pass::Compose, &items)
}

fn paint_pass(style: &PaintStyle) -> Pass {
    if style.fill.is_empty() { Pass::Erase } else { Pass::Paint }
}

/// The smallest area that holds both.
fn around(a: Area, b: Area) -> Area {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Area { x, y, w: (a.x + a.w).max(b.x + b.w) - x, h: (a.y + a.h).max(b.y + b.h) - y }
}

fn copy(enc: &mut wgpu::CommandEncoder, from: &wgpu::Texture, a: Area, to: &wgpu::Texture, b: Area) {
    let at = |texture, p: Area| wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d { x: p.x, y: p.y, z: 0 }, aspect: wgpu::TextureAspect::All };
    enc.copy_texture_to_texture(at(from, a), at(to, b), wgpu::Extent3d { width: a.w, height: a.h, depth_or_array_layers: 1 });
}

fn land_pass(op: LandOp) -> Pass {
    if op == LandOp::Add { Pass::LandAdd } else { Pass::LandSub }
}

fn shape_pass(op: LandOp) -> Pass {
    if op == LandOp::Add { Pass::ShapeAdd } else { Pass::ShapeSub }
}

fn overlap(a: Area, b: Area) -> Option<Area> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    (x1 > x && y1 > y).then(|| Area { x, y, w: x1 - x, h: y1 - y })
}

fn push_segments(out: &mut Vec<Segment>, points: &[[f32; 2]], pressure: &[f32], s: &Stroke, softness: f32) {
    let press = |i: usize| pressure.get(i).copied().unwrap_or(1.0);
    let mut push = |i: usize, j: usize| {
        let (a, b) = (points[i], points[j]);
        out.push(Segment { ends: [a[0], a[1], b[0], b[1]], shape: [s.radius, s.rough, softness, s.bays()], seed: s.seed, press: [press(i), press(j)] })
    };
    match points.len() {
        0 => {}
        1 => push(0, 0),
        n => (1..n).for_each(|i| push(i - 1, i)),
    }
}
