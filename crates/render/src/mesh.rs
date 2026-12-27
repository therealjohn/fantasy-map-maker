//! Turns objects into triangles, in map units, so the same triangles work at any zoom.

use crate::{FillData, stage::Images};
use bytemuck::{Pod, Zeroable};
use lyon_tessellation as lyon;
use map_core::{Fill, Rect, geometry::{self, Point, distance, turn}, objects::{Area, Blend, Kind, Line, LineStyle, Note, Object, Plate, Scene, Stamp}};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Vertex {
    pub at: Point,
    pub uv: [f32; 4],
    pub grow: Point,
    pub piece: u32,
}

/// See `Piece` in `stage.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct PieceData {
    pub how: [f32; 4],
    pub line: [f32; 4],
    pub edge: [f32; 4],
    pub fill: FillData,
}

const STAMP: f32 = 0.0;
const SHADOW: f32 = 1.0;
const STRIP: f32 = 2.0;
const FLAT: f32 = 3.0;
const CAPSULE: f32 = 4.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Image {
    None,
    Stamp(String),
    Ground(String),
}

pub(crate) struct Piece {
    pub data: PieceData,
    pub image: Image,
    pub blend: Blend,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

/// The parts of an object, and for a stamp the width, height and border of its picture.
#[derive(Default)]
pub(crate) struct Mesh(pub Vec<Piece>, (f32, f32, f32));

fn plain(kind: f32, opacity: f32, color: [f32; 3]) -> PieceData {
    PieceData { how: [kind, opacity, 0.0, 0.0], line: [0.0; 4], edge: [color[0], color[1], color[2], 1.0], fill: FillData::zeroed() }
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

fn scale(a: Point, k: f32) -> Point {
    [a[0] * k, a[1] * k]
}

fn unit(a: Point, b: Point) -> Point {
    let d = distance(a, b).max(1e-6);
    [(b[0] - a[0]) / d, (b[1] - a[1]) / d]
}

/// The corners of a stamp's picture, or of its shadow.
fn stamp_corners(s: &Stamp, (width, height, pad): (f32, f32, f32), shadow: bool) -> [Point; 4] {
    // The picture has an empty border so that blurs and soft edges fit inside it.
    let (hh, hw) = (s.size * 0.5 * (height + pad * 2.0) / height, s.size * 0.5 * s.stretch * (width + pad * 2.0) / height);
    let by = if shadow { s.size * 0.05 } else { 0.0 };
    [[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]].map(|c| add(add(s.at, [by, by]), turn(c, s.rotation)))
}

impl Piece {
    fn new(data: PieceData, image: Image) -> Piece {
        Piece { data, image, blend: Blend::Normal, vertices: vec![], indices: vec![] }
    }

    fn quad(&mut self, corners: [Point; 4], uv: [[f32; 4]; 4], grow: [Point; 4]) {
        let first = self.vertices.len() as u32;
        self.vertices.extend((0..4).map(|i| Vertex { at: corners[i], uv: uv[i], grow: grow[i], piece: 0 }));
        self.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
    }
}

impl Mesh {
    pub fn of(o: &Object, scene: &Scene, images: &Images) -> Mesh {
        let mut m = Mesh::default();
        match &o.kind {
            Kind::Stamp(s) => m.stamp(s, images),
            Kind::Line(l) => m.line(l, images),
            Kind::Shape(a) => m.area(a),
            Kind::Text(t) => crate::text::mesh(&mut m, images, t, &scene.text_style(t)),
            Kind::Note(n) => m.note(n),
            Kind::Group => {}
        }
        m
    }

    /// Updates the triangles of a stamp that was only moved, turned or resized, which is much
    /// quicker than making them again. Returns false if they have to be made again.
    pub fn follow(&mut self, old: &Object, new: &Object) -> bool {
        let (Kind::Stamp(a), Kind::Stamp(b)) = (&old.kind, &new.kind) else { return false };
        // Every setting is named here, so that a new one can't be forgotten.
        let Stamp { at: _, size: _, stretch: _, rotation: _, image, flip_x, flip_y, shadow, blur, fade, blend, clip_to_land, adjust } = a;
        let same = *image == b.image && (*flip_x, *flip_y, *shadow, *blur, *fade, *blend, *clip_to_land) == (b.flip_x, b.flip_y, b.shadow, b.blur, b.fade, b.blend, b.clip_to_land) && *adjust == b.adjust;
        if !same {
            return false;
        }
        let shape = self.1;
        let last = self.0.len() - 1;
        for (i, p) in self.0.iter_mut().enumerate() {
            let corners = stamp_corners(b, shape, i < last);
            p.vertices.iter_mut().zip(corners).for_each(|(v, at)| v.at = at);
        }
        true
    }

    fn stamp(&mut self, s: &Stamp, images: &Images) {
        let shape = images.shape(&s.image);
        self.1 = shape;
        let height = shape.1;
        let (l, r) = if s.flip_x { (1.0, 0.0) } else { (0.0, 1.0) };
        let (t, b) = if s.flip_y { (1.0, 0.0) } else { (0.0, 1.0) };
        let uv = [[l, t, 0.0, 0.0], [r, t, 0.0, 0.0], [r, b, 0.0, 0.0], [l, b, 0.0, 0.0]];
        let clip = if s.clip_to_land { 1.0 } else { 0.0 };
        // The fade, and the picture's empty border as a share of the whole.
        let fade = [s.fade, shape.2 / (height + shape.2 * 2.0)];
        if s.shadow > 0.0 {
            let mut p = Piece::new(plain(SHADOW, s.shadow, [0.0; 3]), Image::Stamp(s.image.clone()));
            p.data.how[3] = clip;
            p.data.line[0] = (height * 0.035).max(1.0).log2();
            p.data.line[2..].copy_from_slice(&fade);
            p.quad(stamp_corners(s, shape, true), uv, [[0.0; 2]; 4]);
            self.0.push(p);
        }
        let mut p = Piece::new(plain(STAMP, 1.0, [0.0; 3]), Image::Stamp(s.image.clone()));
        p.data.how[3] = clip;
        p.data.line[0] = s.blur * (height * 0.12).max(1.0).log2();
        p.data.line[2..].copy_from_slice(&fade);
        p.data.fill = FillData::new(&Fill { adjust: s.adjust, ..Fill::default() }, false);
        p.blend = s.blend;
        p.quad(stamp_corners(s, shape, false), uv, [[0.0; 2]; 4]);
        self.0.push(p);
    }

    /// The picture behind a label: a strip of columns, each with its top, its bottom and how far across the picture it is.
    pub fn plate(&mut self, columns: &[(Point, Point, f32)], p: &Plate, height: f32, images: &Images) {
        let pixels = images.shape(&p.image).1;
        let mut strip = |mut data: PieceData, by: f32, blur: f32| {
            data.line[0] = blur;
            let mut piece = Piece::new(data, Image::Stamp(p.image.clone()));
            for w in columns.windows(2) {
                let ((a, d, l), (b, c, r)) = (w[0], w[1]);
                piece.quad([a, b, c, d].map(|q| add(q, [by, by])), [[l, 0.0, 0.0, 0.0], [r, 0.0, 0.0, 0.0], [r, 1.0, 0.0, 0.0], [l, 1.0, 0.0, 0.0]], [[0.0; 2]; 4]);
            }
            self.0.push(piece);
        };
        if p.shadow > 0.0 {
            strip(plain(SHADOW, p.shadow, [0.0; 3]), height * 0.05, (pixels * 0.035).max(1.0).log2());
        }
        let mut data = plain(STAMP, 1.0, [0.0; 3]);
        data.fill = FillData::new(&Fill { adjust: p.adjust, ..Fill::default() }, false);
        strip(data, 0.0, 0.0);
    }

    fn line(&mut self, l: &Line, images: &Images) {
        let path = tidy(l.path(), l.closed);
        if path.len() < 2 {
            return;
        }
        let clip = if l.clip_to_land { 1.0 } else { 0.0 };
        if l.style == LineStyle::Stamps {
            let (width, height, _) = images.shape(&l.image);
            let long = l.width * width / height;
            for (at, along) in spaced(&path, l.closed, long * (1.0 + l.gap)) {
                let rotation = along[1].atan2(along[0]).to_degrees();
                self.stamp(&Stamp { rotation, clip_to_land: l.clip_to_land, ..Stamp::new(&l.image, at, l.width) }, images);
            }
            return;
        }
        self.strip(&path, l.closed, l.width, l.taper, &l.fill, l.outline_width, l.outline_color, (l.style, l.dash, l.gap), clip);
    }

    #[allow(clippy::too_many_arguments)]
    fn strip(&mut self, path: &[Point], closed: bool, width: f32, taper: [f32; 2], fill: &Fill, outline: f32, outline_color: [f32; 3], (style, mut dash, mut gap): (LineStyle, f32, f32), clip: f32) {
        let path = round_corners(path, closed, width * 0.5);
        let n = path.len();
        let count = if closed { n + 1 } else { n };
        let mut lengths = vec![0.0];
        for i in 1..count {
            lengths.push(lengths[i - 1] + distance(path[i - 1], path[i % n]));
        }
        let total = lengths[count - 1];
        let taper = if closed { [1.0, 1.0] } else { taper };
        if closed || style == LineStyle::Dotted {
            // Stretch the pattern so that it meets itself, or so that dots end where the line ends.
            let period = if style == LineStyle::Dotted { (1.0 + gap) * width } else { (dash + gap) * width };
            let fit = total / ((total / period).round().max(1.0) * period);
            (dash, gap) = if style == LineStyle::Dotted { (dash, (1.0 + gap) * fit - 1.0) } else { (dash * fit, gap * fit) };
        }
        let mut data = plain(STRIP, 1.0, outline_color);
        data.how[3] = clip;
        data.line = [outline, dash, gap, match style { LineStyle::Dashed => 1.0, LineStyle::Dotted => 2.0, _ => 0.0 }];
        data.fill = FillData::new(fill, false);
        let mut p = Piece::new(data, ground(fill));
        let mut row = |at: Point, across: Point, s: f32, half: f32| {
            let reach = half + outline;
            for side in [-1.0, 1.0] {
                p.vertices.push(Vertex { at: add(at, scale(across, reach * side)), uv: [s, reach * side, half, total], grow: scale(across, side), piece: 0 });
            }
        };
        let half = |s: f32| width * 0.5 * (taper[0] + (taper[1] - taper[0]) * s / total);
        for i in 0..count {
            let at = path[i % n];
            let before = if i > 0 || closed { Some(unit(path[(i + n - 1) % n], at)) } else { None };
            let after = if i + 1 < n || closed { Some(unit(at, path[(i + 1) % n])) } else { None };
            let (a, b) = (before.or(after).unwrap_or([1.0, 0.0]), after.or(before).unwrap_or([1.0, 0.0]));
            let sum = [a[0] + b[0], a[1] + b[1]];
            let long = (sum[0].hypot(sum[1])).max(1e-3);
            let (nx, ny) = (-sum[1] / long, sum[0] / long);
            // Wider at bends, so both sides stay straight.
            let widen = (1.0 / (nx * -a[1] + ny * a[0]).max(0.6)).min(1.6);
            let across = [nx * widen, ny * widen];
            let (s, h) = (lengths[i], half(lengths[i]));
            let cap = (h + outline) * 1.1 + 2.0;
            if i == 0 && !closed {
                row(add(at, scale(b, -cap)), across, -cap, h);
            }
            row(at, across, s, h);
            if i + 1 == count && !closed {
                row(add(at, scale(a, cap)), across, s + cap, h);
            }
        }
        let rows = p.vertices.len() as u32 / 2;
        p.indices = (0..rows - 1).flat_map(|r| [0, 1, 3, 0, 3, 2].map(|i| r * 2 + i)).collect();
        self.0.push(p);
    }

    fn area(&mut self, a: &Area) {
        let rings: Vec<_> = a.paths().into_iter().map(|r| tidy(r, true)).filter(|r| r.len() >= 3).collect();
        let clip = if a.clip_to_land { 1.0 } else { 0.0 };
        if !a.fill.is_empty() && a.fill_opacity > 0.0 {
            let mut data = plain(FLAT, a.fill_opacity, [0.0; 3]);
            data.how[3] = clip;
            data.fill = FillData::new(&a.fill, false);
            let mut p = Piece::new(data, ground(&a.fill));
            fill_rings(&mut p, &rings);
            self.0.push(p);
        }
        if a.outline_width > 0.0 {
            let color = Fill { color: Some(a.outline_color), ..Fill::default() };
            for r in &rings {
                self.strip(r, true, a.outline_width, [1.0; 2], &color, 0.0, [0.0; 3], (a.outline_style, 2.5, 1.5), clip);
            }
        }
    }

    pub fn flat(&mut self, rings: &[Vec<Point>], color: [f32; 3], opacity: f32) {
        if rings.is_empty() {
            return;
        }
        let fill = Fill { color: Some(color), ..Fill::default() };
        let mut data = plain(FLAT, opacity, color);
        data.fill = FillData::new(&fill, false);
        let mut p = Piece::new(data, Image::None);
        fill_rings(&mut p, rings);
        self.0.push(p);
    }

    fn capsule(&mut self, a: Point, b: Point, radius: f32, soft: bool, color: [f32; 3], opacity: f32) {
        let mut data = plain(CAPSULE, opacity, color);
        data.line = [radius, if soft { 1.0 } else { 0.0 }, 0.0, 0.0];
        let mut p = Piece::new(data, Image::None);
        let r = Rect::around(&[a, b], radius).expect("two points");
        let uv = [[a[0], a[1], b[0], b[1]]; 4];
        p.quad([r.min, [r.max[0], r.min[1]], r.max, [r.min[0], r.max[1]]], uv, [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]);
        self.0.push(p);
    }

    fn note(&mut self, n: &Note) {
        let [x, y] = n.at;
        let head = [x, y - NOTE_HEIGHT];
        let dark = n.color.map(|c| c * 0.3);
        self.capsule([x + 6.0, y + 4.0], [x + 6.0, y + 4.0], 26.0, true, [0.0; 3], 0.5);
        self.capsule(n.at, head, 16.0, false, dark, 1.0);
        // A capsule takes its full width.
        self.capsule(head, head, NOTE_SIZE * 2.0, false, dark, 1.0);
        self.capsule(head, head, NOTE_SIZE * 2.0 - 16.0, false, n.color, 1.0);
        match crate::text::note_icon_shape(&n.icon) {
            Some(rings) => {
                let rings: Vec<Vec<Point>> = rings.iter().map(|r| r.iter().map(|p| [head[0] + p[0] * 88.0, head[1] + p[1] * 88.0]).collect()).collect();
                self.flat(&rings, dark, 1.0);
            }
            None => self.capsule(head, head, 30.0, false, dark, 1.0),
        }
    }
}

/// How far a note's round head is above its point, and the head's radius.
pub(crate) const NOTE_HEIGHT: f32 = 125.0;
pub(crate) const NOTE_SIZE: f32 = 46.0;

fn ground(f: &Fill) -> Image {
    f.uses().map_or(Image::None, |t| Image::Ground(t.to_owned()))
}

/// Without points that repeat the one before.
fn tidy(mut path: Vec<Point>, closed: bool) -> Vec<Point> {
    path.dedup_by(|a, b| distance(*a, *b) < 0.05);
    while closed && path.len() > 1 && distance(path[0], path[path.len() - 1]) < 0.05 {
        path.pop();
    }
    path
}

fn round_corners(path: &[Point], closed: bool, radius: f32) -> Vec<Point> {
    let n = path.len();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let at = path[i];
        if !closed && (i == 0 || i + 1 == n) {
            out.push(at);
            continue;
        }
        let (before, after) = (path[(i + n - 1) % n], path[(i + 1) % n]);
        let (a, b) = (unit(before, at), unit(at, after));
        let straight = a[0] * b[0] + a[1] * b[1];
        if straight > 0.94 {
            out.push(at);
            continue;
        }
        let cut = radius.min(distance(before, at) * 0.45).min(distance(at, after) * 0.45);
        let (from, to) = (add(at, scale(a, -cut)), add(at, scale(b, cut)));
        for s in 0..=6 {
            let t = s as f32 / 6.0;
            let mix = |p: Point, q: Point| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
            out.push(mix(mix(from, at), mix(at, to)));
        }
    }
    out
}

/// Points at even steps along a path, with the direction there.
fn spaced(path: &[Point], closed: bool, step: f32) -> Vec<(Point, Point)> {
    let ends: Vec<Point> = path.iter().chain(path.first().filter(|_| closed)).copied().collect();
    let total: f32 = ends.windows(2).map(|w| distance(w[0], w[1])).sum();
    let count = (total / step.max(1.0)).round().clamp(1.0, 5000.0);
    let step = total / count;
    let (mut out, mut next, mut done) = (vec![], step * 0.5, 0.0);
    for w in ends.windows(2) {
        let (long, along) = (distance(w[0], w[1]), unit(w[0], w[1]));
        while next <= done + long && out.len() < count as usize {
            out.push((add(w[0], scale(along, next - done)), along));
            next += step;
        }
        done += long;
    }
    out
}

/// Fills outlines, with a soft edge one pixel wide.
fn fill_rings(p: &mut Piece, rings: &[Vec<Point>]) {
    let mut path = lyon::path::Path::builder();
    for r in rings {
        let at = |q: &Point| lyon::math::point(q[0], q[1]);
        path.begin(at(&r[0]));
        r[1..].iter().for_each(|q| {
            path.line_to(at(q));
        });
        path.end(true);
    }
    let mut out: lyon::VertexBuffers<Vertex, u32> = lyon::VertexBuffers::new();
    let make = |v: lyon::FillVertex| Vertex { at: v.position().to_array(), uv: [1.0, 0.0, 0.0, 0.0], grow: [0.0; 2], piece: 0 };
    let done = lyon::FillTessellator::new().tessellate_path(
        &path.build(),
        &lyon::FillOptions::even_odd().with_tolerance(0.05),
        &mut lyon::BuffersBuilder::new(&mut out, make),
    );
    if done.is_err() {
        return;
    }
    let first = p.vertices.len() as u32;
    p.vertices.extend(out.vertices);
    p.indices.extend(out.indices.into_iter().map(|i| first + i));
    for r in rings {
        let n = r.len();
        // Which side of this outline is empty?
        let middle = scale(add(r[0], r[1]), 0.5);
        let d = unit(r[0], r[1]);
        let small = (distance(r[0], r[1]) * 0.05).clamp(0.01, 0.5);
        let side = if geometry::inside_rings(add(middle, scale([-d[1], d[0]], small)), rings) { -1.0 } else { 1.0 };
        let first = p.vertices.len() as u32;
        for i in 0..n {
            let (a, b) = (unit(r[(i + n - 1) % n], r[i]), unit(r[i], r[(i + 1) % n]));
            let sum = [-(a[1] + b[1]), a[0] + b[0]];
            let long = sum[0].hypot(sum[1]).max(1e-3);
            let out = scale(sum, side / long);
            for (cover, by) in [(1.0, 0.0), (0.0, 1.0)] {
                p.vertices.push(Vertex { at: r[i], uv: [cover, 0.0, 0.0, 0.0], grow: scale(out, by), piece: 0 });
            }
        }
        for i in 0..n as u32 {
            let (a, b) = (first + i * 2, first + (i + 1) % n as u32 * 2);
            p.indices.extend([a, a + 1, b + 1, a, b + 1, b]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_that_follows_looks_like_a_new_one() {
        let (scene, images) = (Scene::default(), Images::default());
        let stamp = |s: Stamp| Object::new(Kind::Stamp(s));
        let old = stamp(Stamp { rotation: 20.0, shadow: 0.5, flip_x: true, ..Stamp::new("house", [100.0, 200.0], 300.0) });
        let new = stamp(Stamp { rotation: -75.0, stretch: 1.7, shadow: 0.5, flip_x: true, ..Stamp::new("house", [913.7, 41.3], 77.0) });
        let (mut followed, fresh) = (Mesh::of(&old, &scene, &images), Mesh::of(&new, &scene, &images));
        assert!(followed.follow(&old, &new));
        assert_eq!(followed.0.len(), 2);
        for (a, b) in followed.0.iter().zip(&fresh.0) {
            assert_eq!(bytemuck::bytes_of(&a.data), bytemuck::bytes_of(&b.data));
            assert_eq!(bytemuck::cast_slice::<_, u8>(&a.vertices), bytemuck::cast_slice::<_, u8>(&b.vertices));
            assert_eq!((&a.indices, &a.image, a.blend), (&b.indices, &b.image, b.blend));
        }
        let other = stamp(Stamp::new("house", [913.7, 41.3], 77.0));
        assert!(!followed.follow(&new, &other), "it no longer has a shadow");
    }
}
