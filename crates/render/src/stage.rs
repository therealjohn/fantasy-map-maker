//! Draws the objects, grids and filters above the ground, for the screen and for exports alike.

use crate::{Canvas, Gpu, PICTURE, Show, mesh::{self, Image, Mesh, PieceData, Vertex}, mip_count, textures::Tile, FillData};
use bytemuck::{Pod, Zeroable};
use map_core::{Fill, Rect, geometry::{self, Point, turn}, objects::{Blend, GridShape, Holds, Id, Kind, Object, Scene, TextStyle}};
use std::{collections::{BTreeMap, HashMap, hash_map::Entry}, hash::{BuildHasherDefault, Hasher}, num::NonZeroU32, ops::Range, sync::{Arc, RwLock, atomic::{AtomicU64, Ordering::Relaxed}}};
use wgpu::util::{BufferInitDescriptor, DeviceExt};

/// Pictures one draw call can use. Keep in step with `stage.wgsl`.
const TABLE: usize = 64;

/// Graphics card features needed on top of the usual ones.
pub const FEATURES: wgpu::Features = wgpu::Features::TEXTURE_BINDING_ARRAY.union(wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING);

// ---- stamp pictures ----

/// A stamp's picture, trimmed to what can be seen, with a small empty border added.
pub(crate) struct StampImage {
    view: wgpu::TextureView,
    pub source: Option<crate::library::Source>,
    /// Without the border.
    width: f32,
    height: f32,
    pad: f32,
    /// Which parts can be seen, as a small grid, for clicking on it.
    solid: Vec<bool>,
}

const SOLID: usize = 48;

/// The stamp pictures loaded so far.
#[derive(Default)]
pub struct Images {
    pub(crate) all: RwLock<HashMap<String, StampImage>>,
    /// Counts changes, so meshes made for old pictures can be thrown away.
    pub(crate) version: AtomicU64,
}

impl Images {
    /// Width, height and border in pixels. A missing picture counts as square.
    pub(crate) fn shape(&self, name: &str) -> (f32, f32, f32) {
        self.all.read().expect("not poisoned").get(name).map_or((8.0, 8.0, 0.0), |i| (i.width, i.height, i.pad))
    }

    /// Width divided by height.
    pub fn aspect(&self, name: &str) -> f32 {
        let (w, h, _) = self.shape(name);
        w / h
    }

    /// Height of the picture in pixels, which decides how large it can be drawn before it looks soft.
    pub fn height(&self, name: &str) -> Option<f32> {
        self.all.read().expect("not poisoned").get(name).map(|i| i.height)
    }

    fn solid(&self, name: &str, u: f32, v: f32) -> bool {
        let all = self.all.read().expect("not poisoned");
        let Some(i) = all.get(name) else { return true };
        let cell = |t: f32| ((t * SOLID as f32) as usize).min(SOLID - 1);
        i.solid[cell(v) * SOLID + cell(u)]
    }
}

/// The edges of what can be seen: left, top, right, bottom.
pub(crate) fn visible_part(t: &Tile) -> Option<[usize; 4]> {
    let (w, h) = (t.width as usize, t.height as usize);
    let seen = |x: usize, y: usize| t.rgba[(y * w + x) * 4 + 3] > 8;
    let top = (0..h).find(|&y| (0..w).any(|x| seen(x, y)))?;
    let bottom = (0..h).rfind(|&y| (0..w).any(|x| seen(x, y)))?;
    let left = (0..w).find(|&x| (top..=bottom).any(|y| seen(x, y)))?;
    let right = (0..w).rfind(|&x| (top..=bottom).any(|y| seen(x, y)))?;
    Some([left, top, right + 1, bottom + 1])
}

pub(crate) fn upload_stamp(gpu: &Gpu, t: &Tile, source: Option<crate::library::Source>) -> StampImage {
    let [left, top, right, bottom] = visible_part(t).unwrap_or([0, 0, t.width as usize, t.height as usize]);
    let (tw, th) = (right - left, bottom - top);
    let pad = tw.max(th) / 10 + 2;
    let (w, h) = (tw + pad * 2, th + pad * 2);
    let linear: Vec<f32> = (0..256).map(|i| (i as f32 / 255.0).powf(2.2)).collect();
    // Colors are multiplied by opacity, so that empty pixels don't bleed into the edges of smaller copies.
    let mut level = vec![[0.0f32; 4]; w * h];
    for y in 0..th {
        for x in 0..tw {
            let p = &t.rgba[((y + top) * t.width as usize + x + left) * 4..][..4];
            let a = p[3] as f32 / 255.0;
            level[(y + pad) * w + x + pad] = [linear[p[0] as usize] * a, linear[p[1] as usize] * a, linear[p[2] as usize] * a, a];
        }
    }
    let shown: Vec<u8> = (0..4096).map(|i| crate::encode(i as f32 / 4095.0)).collect();
    let mut data: Vec<u8> = Vec::with_capacity(w * h * 6);
    let (mut lw, mut lh) = (w, h);
    loop {
        for p in &level {
            let c = |v: f32| shown[(v.clamp(0.0, 1.0) * 4095.0 + 0.5) as usize];
            data.extend([c(p[0]), c(p[1]), c(p[2]), (p[3] * 255.0 + 0.5) as u8]);
        }
        if lw == 1 && lh == 1 {
            break;
        }
        let (nw, nh) = ((lw / 2).max(1), (lh / 2).max(1));
        let at = |x: usize, y: usize| level[y.min(lh - 1) * lw + x.min(lw - 1)];
        let next = (0..nw * nh).map(|i| {
            let (x, y) = (i % nw * 2, i / nw * 2);
            let four = [at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1)];
            [0, 1, 2, 3].map(|c| four.iter().map(|p| p[c]).sum::<f32>() / 4.0)
        }).collect();
        (level, lw, lh) = (next, nw, nh);
    }
    let texture = gpu.device.create_texture_with_data(&gpu.queue, &wgpu::TextureDescriptor {
        label: Some(&t.name),
        size: wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        mip_level_count: mip_count(w as u32, h as u32),
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    }, wgpu::util::TextureDataOrder::LayerMajor, &data);
    let mut solid = vec![false; SOLID * SOLID];
    for (i, s) in solid.iter_mut().enumerate() {
        let part = |cell: usize, long: usize| (cell * long / SOLID)..((cell + 1) * long).div_ceil(SOLID).min(long);
        *s = part(i / SOLID, th).any(|y| part(i % SOLID, tw).any(|x| t.rgba[((y + top) * t.width as usize + x + left) * 4 + 3] > 60));
    }
    StampImage { view: texture.create_view(&Default::default()), source, width: tw as f32, height: th as f32, pad: pad as f32, solid }
}

// ---- programs ----

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewData {
    origin: [f32; 2],
    size: [f32; 2],
    ppu: f32,
    clip_ppu: f32,
    clip_origin: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CoverData {
    fill: FillData,
    grid: [f32; 4],
    how: [f32; 4],
}

pub(crate) struct Programs {
    view: wgpu::BindGroupLayout,
    objects: wgpu::BindGroupLayout,
    sheet: wgpu::BindGroupLayout,
    over: wgpu::BindGroupLayout,
    draw: HashMap<Blend, wgpu::RenderPipeline>,
    place: wgpu::RenderPipeline,
    grid: wgpu::RenderPipeline,
    filter: wgpu::RenderPipeline,
    finish: wgpu::RenderPipeline,
    clamped: wgpu::Sampler,
}

impl Programs {
    pub fn new(device: &wgpu::Device) -> Programs {
        let code = [include_str!("stage.wgsl"), include_str!("common.wgsl")].concat();
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("stage"), source: wgpu::ShaderSource::Wgsl(code.into()) });
        let uniform = wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None };
        let storage = wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None };
        let texture = wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let layout = |items: &[(u32, wgpu::BindingType, Option<NonZeroU32>)]| {
            let entries: Vec<_> = items.iter().map(|(binding, ty, count)| wgpu::BindGroupLayoutEntry { binding: *binding, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, ty: *ty, count: *count }).collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("stage"), entries: &entries })
        };
        let view = layout(&[(0, uniform, None), (1, sampler, None), (2, sampler, None), (3, texture, None)]);
        let objects = layout(&[(0, storage, None), (1, texture, NonZeroU32::new(TABLE as u32))]);
        let sheet = layout(&[(0, uniform, None), (1, texture, None)]);
        let over = layout(&[(1, texture, None), (2, uniform, None)]);
        use wgpu::BlendFactor::{Dst, One, OneMinusSrc, OneMinusSrcAlpha};
        let over_blend = |src, dst| wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: src, dst_factor: dst, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: One, dst_factor: OneMinusSrcAlpha, operation: wgpu::BlendOperation::Add },
        };
        let attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4, 2 => Float32x2, 3 => Uint32];
        let pipeline = |group: &wgpu::BindGroupLayout, vertex: &str, fragment: &str, blend: Option<wgpu::BlendState>| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&view), Some(group)], immediate_size: 0 });
            let buffers = [Some(wgpu::VertexBufferLayout { array_stride: size_of::<Vertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attributes })];
            let objects = vertex == "object_vs";
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(vertex), compilation_options: Default::default(), buffers: if objects { &buffers } else { &[] } },
                primitive: wgpu::PrimitiveState { topology: if objects { wgpu::PrimitiveTopology::TriangleList } else { wgpu::PrimitiveTopology::TriangleStrip }, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: PICTURE, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let draw = [
            (Blend::Normal, over_blend(One, OneMinusSrcAlpha)),
            (Blend::Multiply, over_blend(Dst, OneMinusSrcAlpha)),
            (Blend::Screen, over_blend(One, OneMinusSrc)),
            (Blend::Add, over_blend(One, One)),
        ].into_iter().map(|(b, s)| (b, pipeline(&objects, "object_vs", "object_fs", Some(s)))).collect();
        let place = pipeline(&sheet, "sheet_vs", "sheet_fs", None);
        let grid = pipeline(&over, "over_vs", "grid_fs", Some(over_blend(One, OneMinusSrcAlpha)));
        let filter = pipeline(&over, "over_vs", "filter_fs", None);
        let finish = pipeline(&over, "over_vs", "finish_fs", None);
        let clamped = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        Programs { view, objects, sheet, over, draw, place, grid, filter, finish, clamped }
    }
}

// ---- the stage ----

/// The picture being put together. Filters read one texture while writing the other.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    textures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
    now: usize,
}

impl Frame {
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Frame {
        let make = || gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("frame"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PICTURE,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let textures = [make(), make()];
        let views = [0, 1].map(|i: usize| textures[i].create_view(&Default::default()));
        Frame { width, height, textures, views, now: 0 }
    }

    /// Changes whenever a filter layer is added or removed, so ask again after every drawing.
    pub fn view(&self) -> &wgpu::TextureView {
        &self.views[self.now]
    }

    /// Which of its two textures holds the finished picture.
    pub fn side(&self) -> usize {
        self.now
    }

    pub fn views(&self) -> &[wgpu::TextureView; 2] {
        &self.views
    }

    /// The picture's pixels, without the transparency.
    pub fn read_rgb(&self, gpu: &Gpu) -> Result<Vec<u8>, String> {
        let mut out = vec![0; self.width as usize * self.height as usize * 3];
        let pixels = crate::copy_out(gpu, self.texture(), 0, self.width, self.height);
        gpu.wait();
        pixels.write(&mut out, self.width as usize, 0, 3)?;
        Ok(out)
    }

    pub(crate) fn texture(&self) -> &wgpu::Texture {
        &self.textures[self.now]
    }
}

enum Step {
    Objects { indices: Range<u32>, table: usize, blend: Blend },
    Grid(CoverData),
    Filter(CoverData),
}

#[derive(Default)]
struct Drawing {
    pieces: Option<wgpu::Buffer>,
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
    tables: Vec<wgpu::BindGroup>,
    steps: Vec<Step>,
}

/// Holds the objects ready to draw. Cheap to update, because unchanged objects keep their triangles.
#[derive(Default)]
pub struct Stage {
    meshes: Meshes,
    styles: BTreeMap<String, TextStyle>,
    images: u64,
    drawing: Drawing,
    /// Kept between changes, so that memory isn't reserved again for every frame of a drag.
    room: Room,
}

/// What decides the drawing order of an object, its id, and how opaque it is.
type Listed = ((f32, f32), Id, f32);
type Meshes = HashMap<Id, (Arc<Object>, Mesh), BuildHasherDefault<IdHasher>>;

/// Spreads out ids and picture names. Much quicker than the usual hashing.
#[derive(Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }

    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut eight = [0; 8];
            eight[..part.len()].copy_from_slice(part);
            self.write_u64(u64::from_le_bytes(eight));
        }
    }

    fn write_u32(&mut self, n: u32) {
        self.write_u64(n as u64);
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

#[derive(Default)]
struct Room {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    pieces: Vec<PieceData>,
}

fn wanted(show: &Show, o: &Object) -> bool {
    match o.kind {
        Kind::Stamp(_) => show.stamps,
        Kind::Line(_) => show.lines,
        Kind::Shape(_) => show.shapes,
        Kind::Text(_) => show.text,
        Kind::Note(_) => show.notes,
        Kind::Group => false,
    }
}

impl Stage {
    /// Prepares a few objects that aren't on the map yet, to draw over the rest.
    pub fn set_loose(&mut self, gpu: &Gpu, scene: &Scene, objects: impl IntoIterator<Item = Object>) {
        let mut loose = Scene { styles: scene.styles.clone(), layers: scene.layers.clone(), ..Scene::default() };
        let layers = Arc::make_mut(&mut loose.layers);
        layers.retain(|l| l.holds == Holds::Objects);
        layers.iter_mut().for_each(|l| (l.visible, l.folder) = (true, 0));
        for (i, mut o) in objects.into_iter().enumerate() {
            (o.id, o.group) = (i as Id + 1, 0);
            loose.objects.insert(o.id, Arc::new(o));
        }
        if loose.objects.is_empty() {
            (self.drawing, _) = (Drawing::default(), self.meshes.clear());
        } else {
            self.set(gpu, &loose, &Show::ALL, None);
        }
    }

    /// Prepares everything above the ground. With `only`, just that layer.
    pub fn set(&mut self, gpu: &Gpu, scene: &Scene, show: &Show, only: Option<Id>) {
        let version = gpu.images.version.load(Relaxed);
        if version != self.images {
            self.meshes.clear();
            self.images = version;
        }
        if self.styles != scene.styles {
            self.meshes.retain(|_, (o, _)| !matches!(o.kind, Kind::Text(_)));
            self.styles.clone_from(&scene.styles);
        }
        let mut lists: HashMap<Id, Vec<Listed>> = HashMap::new();
        let mut ready = 0;
        for o in scene.objects.values().filter(|o| wanted(show, o)) {
            let (shown, opacity, _) = scene.state(o);
            let layer = scene.layer_of(o);
            if !shown || opacity <= 0.0 || only.is_some_and(|l| l != layer) {
                continue;
            }
            ready += 1;
            match self.meshes.entry(o.id) {
                Entry::Occupied(mut e) => {
                    let (old, mesh) = e.get_mut();
                    if !Arc::ptr_eq(old, o) {
                        if !mesh.follow(old, o) {
                            *mesh = Mesh::of(o, scene, &gpu.images);
                        }
                        *old = o.clone();
                    }
                }
                Entry::Vacant(e) => {
                    e.insert((o.clone(), Mesh::of(o, scene, &gpu.images)));
                }
            }
            // Notes go on top of everything.
            lists.entry(if matches!(o.kind, Kind::Note(_)) { Id::MAX } else { layer }).or_default().push((o.depth(), o.id, opacity));
        }

        if self.meshes.len() > ready {
            self.meshes.retain(|id, _| scene.objects.contains_key(id));
        }

        let mut room = std::mem::take(&mut self.room);
        room.vertices.clear();
        room.indices.clear();
        room.pieces.clear();
        let mut b = Builder { room, ..Builder::default() };
        for l in scene.layers.iter() {
            let (shown, opacity, _) = scene.layer_state(l);
            if !shown || only.is_some_and(|o| o != l.id) {
                continue;
            }
            match &l.holds {
                Holds::Objects => b.list(lists.remove(&l.id), &self.meshes),
                Holds::Grid(g) if show.grid => {
                    let shape = match g.shape {
                        GridShape::Square => 0.0,
                        GridShape::Hex => 1.0,
                        GridShape::HexFlat => 2.0,
                        GridShape::Isometric => 3.0,
                    };
                    let mut fill = FillData::zeroed();
                    fill.color = [g.color[0], g.color[1], g.color[2], 1.0];
                    b.other(Step::Grid(CoverData { fill, grid: [g.size, g.offset[0], g.offset[1], g.width], how: [shape, opacity, 0.0, 0.0] }));
                }
                Holds::Filter { adjust } if only.is_none() => {
                    let fill = FillData::new(&Fill { adjust: *adjust, ..Fill::default() }, false);
                    b.other(Step::Filter(CoverData { fill, grid: [0.0; 4], how: [0.0, opacity, 0.0, 0.0] }));
                }
                _ => {}
            }
        }
        b.list(lists.remove(&Id::MAX), &self.meshes);
        self.drawing = b.finish(gpu, std::mem::take(&mut self.drawing), &mut self.room);
    }

    /// True if there is nothing above the ground.
    pub fn is_empty(&self) -> bool {
        self.drawing.steps.is_empty()
    }

    /// Draws the ground pictures and everything above them. `origin` is the map position of the
    /// frame's first pixel, in pixels. The last ground picture also says where land is.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, gpu: &Gpu, frame: &mut Frame, origin: [f32; 2], ppu: f32, ground: &[&Canvas], over: Option<&Stage>, transparent: bool) {
        let p = &gpu.stage;
        let buffer = |data: &[u8]| gpu.device.create_buffer_init(&BufferInitDescriptor { label: Some("stage"), contents: data, usage: wgpu::BufferUsages::UNIFORM });
        let clip = ground.last().expect("there is always a ground picture");
        let view = buffer(bytemuck::bytes_of(&ViewData {
            origin, size: [frame.width as f32, frame.height as f32], ppu, clip_ppu: clip.ppu, clip_origin: clip.origin,
        }));
        use wgpu::BindingResource::{Sampler, TextureView};
        let bind = |layout: &wgpu::BindGroupLayout, items: &[(u32, wgpu::BindingResource)]| {
            let entries: Vec<_> = items.iter().map(|(b, r)| wgpu::BindGroupEntry { binding: *b, resource: r.clone() }).collect();
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &entries })
        };
        let view = bind(&p.view, &[(0, view.as_entire_binding()), (1, Sampler(&gpu.sampler)), (2, Sampler(&p.clamped)), (3, TextureView(&clip.near))]);
        let sheets: Vec<_> = ground.iter().map(|c| {
            let edges = [c.origin[0], c.origin[1], c.origin[0] + c.full.w as f32, c.origin[1] + c.full.h as f32];
            let m = c.margin as f32;
            let inside = [edges[0] + m, edges[1] + m, edges[2] - m, edges[3] - m].map(|v| v / c.ppu);
            let data = buffer(bytemuck::cast_slice(&[inside, c.uv()]));
            bind(&p.sheet, &[(0, data.as_entire_binding()), (1, TextureView(&c.view()))])
        }).collect();

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let mut pass = begin(&mut enc, frame.view(), true);
        pass.set_bind_group(0, &view, &[]);
        pass.set_pipeline(&p.place);
        for s in &sheets {
            pass.set_bind_group(1, s, &[]);
            pass.draw(0..4, 0..1);
        }
        let finish = Drawing { steps: transparent.then(|| Step::Filter(CoverData::zeroed())).into_iter().collect(), ..Drawing::default() };
        let all = [Some(&self.drawing), over.map(|o| &o.drawing), Some(&finish)].into_iter().flatten();
        for (d, step) in all.flat_map(|d| d.steps.iter().map(move |s| (d, s))) {
            match step {
                Step::Objects { indices, table, blend } => {
                    let (Some(v), Some(ix)) = (&d.vertices, &d.indices) else { continue };
                    pass.set_pipeline(&p.draw[blend]);
                    pass.set_bind_group(1, &d.tables[*table], &[]);
                    pass.set_vertex_buffer(0, v.slice(..));
                    pass.set_index_buffer(ix.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(indices.clone(), 0, 0..1);
                }
                Step::Grid(c) => {
                    let group = bind(&p.over, &[(1, TextureView(&gpu.blank)), (2, buffer(bytemuck::bytes_of(c)).as_entire_binding())]);
                    pass.set_pipeline(&p.grid);
                    pass.set_bind_group(1, &group, &[]);
                    pass.draw(0..3, 0..1);
                }
                Step::Filter(c) => {
                    drop(pass);
                    let group = bind(&p.over, &[(1, TextureView(frame.view())), (2, buffer(bytemuck::bytes_of(c)).as_entire_binding())]);
                    frame.now = 1 - frame.now;
                    pass = begin(&mut enc, frame.view(), true);
                    pass.set_bind_group(0, &view, &[]);
                    pass.set_pipeline(if std::ptr::eq(d, &finish) { &p.finish } else { &p.filter });
                    pass.set_bind_group(1, &group, &[]);
                    pass.draw(0..3, 0..1);
                }
            }
        }
        drop(pass);
        gpu.queue.submit([enc.finish()]);
    }
}

fn begin<'e>(enc: &'e mut wgpu::CommandEncoder, to: &wgpu::TextureView, clear: bool) -> wgpu::RenderPass<'e> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("stage"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: to,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: if clear { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load }, store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
    })
}

#[derive(Default)]
struct Builder<'a> {
    room: Room,
    /// For each table, the pictures in it.
    tables: Vec<Vec<&'a Image>>,
    slots: HashMap<&'a Image, usize, BuildHasherDefault<IdHasher>>,
    steps: Vec<Step>,
}

impl<'a> Builder<'a> {
    fn other(&mut self, s: Step) {
        self.steps.push(s);
    }

    fn list(&mut self, list: Option<Vec<Listed>>, meshes: &'a Meshes) {
        let mut list = list.unwrap_or_default();
        list.sort_unstable_by(|a, b| a.0.0.total_cmp(&b.0.0).then(a.0.1.total_cmp(&b.0.1)).then(a.1.cmp(&b.1)));
        for (_, id, opacity) in list {
            for p in &meshes[&id].1.0 {
                self.piece(p, opacity);
            }
        }
    }

    fn piece(&mut self, p: &'a mesh::Piece, opacity: f32) {
        if p.indices.is_empty() {
            return;
        }
        let slot = if p.image == Image::None {
            0
        } else if let Some(&s) = self.slots.get(&p.image) {
            s
        } else {
            if self.tables.last().is_none_or(|t| t.len() == TABLE) {
                self.tables.push(vec![]);
                self.slots.clear();
            }
            let table = self.tables.last_mut().expect("just added");
            table.push(&p.image);
            self.slots.insert(&p.image, table.len() - 1);
            table.len() - 1
        };
        if self.tables.is_empty() {
            self.tables.push(vec![]);
        }
        let table = self.tables.len() - 1;
        let mut data = p.data;
        data.how[1] *= opacity;
        data.how[2] = slot as f32;
        let (first, piece) = (self.room.vertices.len() as u32, self.room.pieces.len() as u32);
        self.room.pieces.push(data);
        self.room.vertices.extend(p.vertices.iter().map(|v| Vertex { piece, ..*v }));
        let from = self.room.indices.len() as u32;
        self.room.indices.extend(p.indices.iter().map(|i| first + i));
        let to = self.room.indices.len() as u32;
        match self.steps.last_mut() {
            Some(Step::Objects { indices, table: t, blend }) if *t == table && *blend == p.blend => indices.end = to,
            _ => self.steps.push(Step::Objects { indices: from..to, table, blend: p.blend }),
        }
    }

    /// Copies everything to the graphics card, into the `old` buffers where it fits.
    fn finish(self, gpu: &Gpu, old: Drawing, room: &mut Room) -> Drawing {
        if self.room.pieces.is_empty() {
            return Drawing { steps: self.steps, ..Drawing::default() };
        }
        let fill = |old: Option<wgpu::Buffer>, contents: &[u8], usage| {
            let need = contents.len() as u64;
            let buffer = old.filter(|b| (need..=need * 4).contains(&b.size())).unwrap_or_else(|| gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("objects"), size: need, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
            }));
            gpu.queue.write_buffer(&buffer, 0, contents);
            buffer
        };
        let pieces = fill(old.pieces, bytemuck::cast_slice(&self.room.pieces), wgpu::BufferUsages::STORAGE);
        let stamps = gpu.images.all.read().expect("not poisoned");
        let tables = self.tables.iter().map(|t| {
            let views: Vec<_> = (0..TABLE).map(|i| match t.get(i) {
                Some(Image::Stamp(n)) => stamps.get(n).map_or_else(|| gpu.missing.view.clone(), |s| s.view.clone()),
                Some(Image::Ground(n)) => gpu.tile(n),
                _ => gpu.missing.view.clone(),
            }).collect();
            let views: Vec<_> = views.iter().collect();
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("objects"),
                layout: &gpu.stage.objects,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: pieces.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureViewArray(&views) },
                ],
            })
        }).collect();
        let drawing = Drawing {
            vertices: Some(fill(old.vertices, bytemuck::cast_slice(&self.room.vertices), wgpu::BufferUsages::VERTEX)),
            indices: Some(fill(old.indices, bytemuck::cast_slice(&self.room.indices), wgpu::BufferUsages::INDEX)),
            pieces: Some(pieces),
            tables,
            steps: self.steps,
        };
        *room = self.room;
        drawing
    }
}

// ---- finding objects ----

/// The box around an object, turned with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box2 {
    pub at: Point,
    pub half: Point,
    pub rotation: f32,
}

impl Box2 {
    pub fn corners(&self) -> [Point; 4] {
        let [w, h] = self.half;
        [[-w, -h], [w, -h], [w, h], [-w, h]].map(|c| {
            let c = turn(c, self.rotation);
            [self.at[0] + c[0], self.at[1] + c[1]]
        })
    }

    fn holds(&self, p: Point, by: f32) -> bool {
        let q = turn([p[0] - self.at[0], p[1] - self.at[1]], -self.rotation);
        q[0].abs() <= self.half[0] + by && q[1].abs() <= self.half[1] + by
    }
}

/// The box around an object. None for groups and empty text.
pub fn outline(images: &Images, scene: &Scene, o: &Object) -> Option<Box2> {
    let around = |points: &[Point], by: f32| {
        let r = Rect::around(points, by)?;
        Some(Box2 { at: [(r.min[0] + r.max[0]) / 2.0, (r.min[1] + r.max[1]) / 2.0], half: [(r.max[0] - r.min[0]) / 2.0, (r.max[1] - r.min[1]) / 2.0], rotation: 0.0 })
    };
    match &o.kind {
        Kind::Stamp(s) => Some(Box2 { at: s.at, half: [s.size * 0.5 * s.stretch * images.aspect(&s.image), s.size * 0.5], rotation: s.rotation }),
        Kind::Line(l) => around(&l.path(), l.width * 0.5 + l.outline_width),
        Kind::Shape(a) => around(&a.paths().concat(), a.outline_width * 0.5),
        Kind::Text(t) => crate::text::outline(images, t, &scene.text_style(t)),
        Kind::Note(n) => Some(Box2 { at: [n.at[0], n.at[1] - (mesh::NOTE_HEIGHT + mesh::NOTE_SIZE) / 2.0], half: [mesh::NOTE_SIZE, (mesh::NOTE_HEIGHT + mesh::NOTE_SIZE) / 2.0], rotation: 0.0 }),
        Kind::Group => None,
    }
}

/// The upright area an object covers.
pub fn bounds(images: &Images, scene: &Scene, o: &Object) -> Option<Rect> {
    outline(images, scene, o).and_then(|f| Rect::around(&f.corners(), 0.0))
}

/// True if a click at `p` touches the object. `near` is how far off still counts, in map units.
pub fn touches(images: &Images, scene: &Scene, o: &Object, p: Point, near: f32) -> bool {
    match &o.kind {
        Kind::Stamp(s) => {
            let Some(f) = outline(images, scene, o).filter(|f| f.holds(p, 0.0)) else { return false };
            let q = turn([p[0] - f.at[0], p[1] - f.at[1]], -f.rotation);
            let uv = [0, 1].map(|i| q[i] / f.half[i] * 0.5 + 0.5);
            let flip = |on: bool, t: f32| if on { 1.0 - t } else { t };
            images.solid(&s.image, flip(s.flip_x, uv[0]), flip(s.flip_y, uv[1]))
        }
        Kind::Line(l) => {
            let mut path = l.path();
            path.extend(l.closed.then(|| path[0]));
            geometry::distance_to_path(p, &path) <= l.width * 0.5 + l.outline_width + near
        }
        Kind::Shape(a) => {
            let paths = a.paths();
            let filled = !a.fill.is_empty() && a.fill_opacity > 0.0 && geometry::inside_rings(p, &paths);
            filled || paths.into_iter().any(|mut r| {
                r.extend(r.first().copied());
                geometry::distance_to_path(p, &r) <= a.outline_width * 0.5 + near
            })
        }
        Kind::Text(t) => crate::text::pieces(images, t, &scene.text_style(t)).iter().any(|f| f.holds(p, near)),
        Kind::Note(_) => outline(images, scene, o).is_some_and(|f| f.holds(p, near)),
        Kind::Group => false,
    }
}

/// Objects at a point that can be seen, the front one first.
pub fn at_point(images: &Images, scene: &Scene, show: &Show, p: Point, near: f32) -> Vec<Id> {
    let rank: HashMap<Id, usize> = scene.layers.iter().enumerate().map(|(i, l)| (l.id, i)).collect();
    let mut found: Vec<_> = scene.objects.values()
        .filter(|o| wanted(show, o) && scene.state(o).0 && touches(images, scene, o, p, near))
        .map(|o| (if matches!(o.kind, Kind::Note(_)) { usize::MAX } else { rank[&scene.layer_of(o)] }, o.depth(), o.id))
        .collect();
    found.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    found.into_iter().map(|f| f.2).collect()
}
