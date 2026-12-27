//! Labels: finds fonts, lays letters out and turns them into outlines.

use crate::{mesh::Mesh, stage::{Box2, Images}};
use i_overlay::{core::fill_rule::FillRule, float::simplify::SimplifyShape, mesh::float::{outline::offset::OutlineOffset, style::{LineJoin, OutlineStyle}}};
use map_core::{Rect, geometry::{self, Point, distance, turn}, objects::{Align, Text, TextStyle}};
use rustybuzz::{Face, UnicodeBuffer, ttf_parser};
use std::{collections::{BTreeSet, HashMap}, path::Path, sync::{Arc, LazyLock, Mutex, RwLock}};

static FONTS: LazyLock<RwLock<fontdb::Database>> = LazyLock::new(|| {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    db.set_serif_family("Georgia");
    RwLock::new(db)
});

/// Makes the font files in a folder available to labels.
pub fn add_fonts(folder: &Path) {
    if folder.is_dir() {
        let mut db = FONTS.write().expect("not poisoned");
        let known: BTreeSet<_> = db.faces().map(|f| f.source.clone()).filter_map(|s| match s {
            fontdb::Source::File(p) | fontdb::Source::SharedFile(p, _) => Some(p),
            _ => None,
        }).collect();
        for file in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()) {
            let is_font = file.extension().is_some_and(|e| ["ttf", "otf", "ttc"].iter().any(|t| e.eq_ignore_ascii_case(t)));
            if is_font && !known.contains(&file) {
                let _ = db.load_font_file(&file);
            }
        }
    }
}

/// The names of every font that can be used.
pub fn font_names() -> BTreeSet<String> {
    FONTS.read().expect("not poisoned").faces().filter_map(|f| f.families.first().map(|n| n.0.clone())).collect()
}

/// True if this computer has the font.
pub fn has_font(name: &str) -> bool {
    FONTS.read().expect("not poisoned").faces().any(|f| f.families.iter().any(|n| n.0.eq_ignore_ascii_case(name)))
}

type Rings = Vec<Vec<Point>>;

/// Letters that stand in for small ones, compared with the full size.
const SMALL: f32 = 0.78;

/// A label's outlines before it is turned and moved into place, around 0, 0.
struct Shaped {
    /// See `Mesh::plate`.
    plate: Vec<(Point, Point, f32)>,
    /// Small boxes that follow a bent label, whose one big box covers a lot that is empty.
    pieces: Vec<Rect>,
    letters: Rings,
    /// The outline, and wider and wider copies for the shadow.
    outline: Rings,
    shadow: Vec<Rings>,
    /// The box around it all. Its middle is 0, 0 unless the label follows a path.
    middle: Point,
    half: Point,
}

/// The path a label follows, seen from its middle. Rounded, so that moving it changes nothing.
fn own_path(t: &Text) -> Vec<Point> {
    let m = t.middle();
    t.path.iter().map(|p| [0, 1].map(|i| ((p[i] - m[i]) * 16.0).round() / 16.0)).collect()
}

/// Where a point goes on a line of text that follows a path: `x` along it from its middle, `y` below it.
struct Way {
    path: Vec<Point>,
    lengths: Vec<f32>,
    /// Directions are taken over this distance, so that letters turn gently.
    near: f32,
}

impl Way {
    fn new(points: &[Point], near: f32) -> Option<Way> {
        let mut path = geometry::smooth(points, false);
        path.dedup_by(|a, b| distance(*a, *b) < 0.01);
        let mut lengths = vec![0.0];
        for w in path.windows(2) {
            lengths.push(lengths[lengths.len() - 1] + distance(w[0], w[1]));
        }
        (path.len() > 1).then_some(Way { path, lengths, near })
    }

    fn long(&self) -> f32 {
        self.lengths[self.lengths.len() - 1]
    }

    /// Past either end it goes straight on.
    fn at(&self, s: f32) -> Point {
        let i = self.lengths.partition_point(|l| *l <= s).clamp(1, self.path.len() - 1);
        let (a, b) = (self.path[i - 1], self.path[i]);
        let t = (s - self.lengths[i - 1]) / (self.lengths[i] - self.lengths[i - 1]);
        [0, 1].map(|k| a[k] + (b[k] - a[k]) * t)
    }

    /// The point, and how far the text is turned there.
    fn place(&self, s: f32, y: f32) -> (Point, f32) {
        let (a, b, at) = (self.at(s - self.near), self.at(s + self.near), self.at(s));
        let angle = (b[1] - a[1]).atan2(b[0] - a[0]);
        ([at[0] - y * angle.sin(), at[1] + y * angle.cos()], angle.to_degrees())
    }
}

static SHAPED: LazyLock<Mutex<HashMap<String, Arc<Shaped>>>> = LazyLock::new(Default::default);

fn shaped(images: &Images, t: &Text, s: &TextStyle) -> Arc<Shaped> {
    let picture = s.plate.as_ref().map_or((1.0, 1.0, 0.0), |p| images.shape(&p.image));
    let path = own_path(t);
    let key = format!("{}|{}|{path:?}|{picture:?}|{}", t.text, t.curve, serde_json::to_string(s).unwrap_or_default());
    if let Some(s) = SHAPED.lock().expect("not poisoned").get(&key) {
        return s.clone();
    }
    let made = Arc::new(shape(t, s, &path, picture));
    let mut all = SHAPED.lock().expect("not poisoned");
    if all.len() > 2000 {
        all.clear();
    }
    all.insert(key, made.clone());
    made
}

/// Collects a letter's outline as short straight pieces.
struct Pen {
    rings: Rings,
    scale: f32,
}

impl Pen {
    fn last(&self) -> Point {
        self.rings.last().and_then(|r| r.last()).copied().unwrap_or_default()
    }
    fn push(&mut self, p: Point) {
        if let Some(r) = self.rings.last_mut() {
            r.push(p);
        }
    }
    fn at(&self, x: f32, y: f32) -> Point {
        [x * self.scale, -y * self.scale]
    }
}

impl ttf_parser::OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.rings.push(vec![self.at(x, y)]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.push(self.at(x, y));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.last(), self.at(x1, y1), self.at(x, y));
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            self.push([0, 1].map(|k| (1.0 - t) * (1.0 - t) * a[k] + 2.0 * t * (1.0 - t) * b[k] + t * t * c[k]));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.last(), self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        for i in 1..=10 {
            let t = i as f32 / 10.0;
            let u = 1.0 - t;
            self.push([0, 1].map(|k| u * u * u * a[k] + 3.0 * u * u * t * b[k] + 3.0 * u * t * t * c[k] + t * t * t * d[k]));
        }
    }
    fn close(&mut self) {}
}

fn clean(rings: Rings) -> Rings {
    let rings: Rings = rings.into_iter().filter(|r| r.len() >= 3).collect();
    if rings.is_empty() { rings } else { rings.simplify_shape(FillRule::NonZero).into_iter().flatten().collect() }
}

fn grown(rings: &Rings, by: f32) -> Rings {
    if rings.is_empty() || by <= 0.0 {
        return vec![];
    }
    rings.outline(&OutlineStyle::new(by).line_join(LineJoin::Round(0.25))).into_iter().flatten().collect()
}

/// Splits a line where it changes between full-sized letters and small capitals.
fn sizes(line: &str, small: bool) -> Vec<(String, f32)> {
    let mut out: Vec<(String, f32)> = vec![];
    for c in line.chars() {
        let size = if small && c.is_lowercase() { SMALL } else { 1.0 };
        if out.last().is_none_or(|l| l.1 != size) {
            out.push((String::new(), size));
        }
        let run = &mut out.last_mut().expect("just added").0;
        if size < 1.0 { run.extend(c.to_uppercase()) } else { run.push(c) }
    }
    out
}

fn shape(t: &Text, s: &TextStyle, path: &[Point], (picture_width, picture_height, pad): (f32, f32, f32)) -> Shaped {
    let empty = Shaped { plate: vec![], pieces: vec![], letters: vec![], outline: vec![], shadow: vec![], middle: [0.0; 2], half: [s.size, s.size * 0.5] };
    let db = FONTS.read().expect("not poisoned");
    let query = fontdb::Query {
        families: &[fontdb::Family::Name(&s.font), fontdb::Family::Serif, fontdb::Family::SansSerif],
        weight: if s.bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL },
        style: if s.italic { fontdb::Style::Italic } else { fontdb::Style::Normal },
        ..Default::default()
    };
    let Some(id) = db.query(&query).or_else(|| db.faces().next().map(|f| f.id)) else { return empty };
    let text = if s.capitals && !s.small_capitals { t.text.to_uppercase() } else { t.text.clone() };
    db.with_face_data(id, |data, index| {
        let face = Face::from_slice(data, index)?;
        let scale = s.size / face.units_per_em() as f32;
        // Each letter's outline around its own middle, and where that middle goes along the line.
        let mut lines: Vec<(Vec<(Rings, f32)>, f32)> = vec![];
        for line in text.lines() {
            let (mut x, mut letters) = (0.0, vec![]);
            for (run, size) in sizes(line.trim_end(), s.small_capitals) {
                let scale = scale * size;
                let mut buffer = UnicodeBuffer::new();
                buffer.push_str(&run);
                let glyphs = rustybuzz::shape(&face, &[], buffer);
                for (info, place) in glyphs.glyph_infos().iter().zip(glyphs.glyph_positions()) {
                    let mut pen = Pen { rings: vec![], scale };
                    face.outline_glyph(ttf_parser::GlyphId(info.glyph_id as u16), &mut pen);
                    let wide = place.x_advance as f32 * scale;
                    let (dx, dy) = (place.x_offset as f32 * scale - wide / 2.0, -place.y_offset as f32 * scale);
                    pen.rings.iter_mut().flatten().for_each(|p| *p = [p[0] + dx, p[1] + dy]);
                    letters.push((pen.rings, x + wide / 2.0));
                    x += wide + s.spacing * s.size;
                }
            }
            lines.push((letters, (x - s.spacing * s.size).max(0.0)));
        }
        let widest = lines.iter().map(|l| l.1).fold(0.0, f32::max);
        let capital = face.capital_height().map_or(s.size * 0.7, |h| h as f32 * scale);
        let step = s.size * s.line_height;
        let tall = step * (lines.len().max(1) - 1) as f32;
        let way = Way::new(path, s.size * 0.35);
        let bent = way.is_some() || t.curve.abs() >= 0.5;
        // Where a point of the straight label goes, and how far it is turned there.
        let put = |x: f32, y: f32| match &way {
            Some(w) => w.place(match s.align {
                Align::Left => widest / 2.0,
                Align::Center => w.long() / 2.0,
                Align::Right => w.long() - widest / 2.0,
            } + x, y),
            None if !bent => ([x, y], 0.0),
            // On a curve, the line of text becomes part of a circle.
            None => {
                let radius = widest.max(1.0) / t.curve.to_radians();
                let angle = x / radius;
                let (sin, cos) = angle.sin_cos();
                let r = radius - y;
                ([r * sin, radius - r * cos], angle.to_degrees())
            }
        };
        let mut all = vec![];
        for (i, (letters, width)) in lines.into_iter().enumerate() {
            let left = match s.align {
                Align::Left => -widest / 2.0,
                Align::Center => -width / 2.0,
                Align::Right => widest / 2.0 - width,
            };
            let base = step * i as f32 - tall / 2.0 + capital / 2.0;
            for (rings, x) in letters {
                let (at, tilt) = put(left + x, base);
                all.extend(rings.into_iter().map(|r| r.into_iter().map(|p| {
                    let q = turn(p, tilt);
                    [at[0] + q[0], at[1] + q[1]]
                }).collect::<Vec<_>>()));
            }
        }
        let mut letters = clean(all);
        let bounds = Rect::around(&letters.concat(), 0.0)?;
        // A curved label is centred on the letters themselves.
        let shift = if bent && way.is_none() { (bounds.min[1] + bounds.max[1]) / 2.0 } else { 0.0 };
        letters.iter_mut().flatten().for_each(|p| p[1] -= shift);
        let plate = s.plate.as_ref().map_or(vec![], |p| {
            let high = p.height * s.size + tall;
            let per_pixel = high / picture_height;
            let (end, border) = (p.ends * picture_width * per_pixel, pad * per_pixel);
            let side = widest / 2.0 + p.room * s.size + end;
            // Across the picture, whose empty border counts too.
            let u = |share: f32| (pad + share * picture_width) / (picture_width + pad * 2.0);
            // A short name uses only the outer parts of the middle, because squeezing all of it in would blur it.
            let part = ((side - end) / (picture_width * per_pixel)).min(0.5 - p.ends);
            let stops = [
                (-side - border, 0.0), (-side, u(0.0)), (-side + end, u(p.ends)), (0.0, u(p.ends + part)),
                (0.0, u(1.0 - p.ends - part)), (side - end, u(1.0 - p.ends)), (side, u(1.0)), (side + border, 1.0),
            ];
            let mut columns = vec![];
            for w in stops.windows(2) {
                let steps = if bent { ((w[1].0 - w[0].0) / (s.size * 0.25)).ceil().clamp(1.0, 200.0) as usize } else { 1 };
                columns.extend((0..=steps).skip(if columns.is_empty() { 0 } else { 1 }).map(|i| {
                    let t = i as f32 / steps as f32;
                    let x = w[0].0 + (w[1].0 - w[0].0) * t;
                    let edge = |y: f32| {
                        let p = put(x, y).0;
                        [p[0], p[1] - shift]
                    };
                    (edge(-high / 2.0 - border), edge(high / 2.0 + border), w[0].1 + (w[1].1 - w[0].1) * t)
                }));
            }
            columns
        });
        let r = Rect::around(&letters.concat(), s.outline_width)?;
        // The empty border of the picture isn't part of the box.
        let inner = picture_height / (picture_height + pad * 2.0);
        let sides: Vec<[Point; 2]> = plate.iter().skip(1).take(plate.len().saturating_sub(2)).map(|(a, b, _)| {
            [-0.5, 0.5].map(|k| [0, 1].map(|i| (a[i] + b[i]) / 2.0 + (b[i] - a[i]) * k * inner))
        }).collect();
        let mut pieces = vec![];
        if bent {
            pieces.extend(letters.iter().filter_map(|r| Rect::around(r, s.outline_width)));
            pieces.extend(sides.windows(2).filter_map(|w| Rect::around(&w.concat(), 0.0)));
        }
        let r = sides.iter().flatten().fold(r, |r, p| Rect { min: [0, 1].map(|i| r.min[i].min(p[i])), max: [0, 1].map(|i| r.max[i].max(p[i])) });
        let (middle, half) = if way.is_some() {
            ([0, 1].map(|i| (r.min[i] + r.max[i]) / 2.0), [0, 1].map(|i| (r.max[i] - r.min[i]) / 2.0))
        } else {
            ([0.0; 2], [0, 1].map(|i| r.min[i].abs().max(r.max[i].abs())))
        };
        let outline = grown(&letters, s.outline_width);
        let around = if outline.is_empty() { &letters } else { &outline };
        let shadow = if s.shadow > 0.0 { (1..=6).map(|i| grown(around, s.size * 0.035 * i as f32)).collect() } else { vec![] };
        Some(Shaped { plate, pieces, outline, shadow, letters, middle, half })
    }).flatten().unwrap_or(empty)
}

/// A path already says which way a label is turned.
fn rotation(t: &Text) -> f32 {
    if t.path.is_empty() { t.rotation } else { 0.0 }
}

pub(crate) fn mesh(m: &mut Mesh, images: &Images, t: &Text, s: &TextStyle) {
    let shaped = shaped(images, t, s);
    let (at, rotation) = (t.middle(), rotation(t));
    let put = |p: Point, by: f32| {
        let q = turn(p, rotation);
        [at[0] + q[0] + by, at[1] + q[1] + by]
    };
    let place = |rings: &Rings, by: f32| -> Rings { rings.iter().map(|r| r.iter().map(|p| put(*p, by)).collect()).collect() };
    if let Some(p) = &s.plate {
        let columns: Vec<_> = shaped.plate.iter().map(|(a, b, u)| (put(*a, 0.0), put(*b, 0.0), *u)).collect();
        m.plate(&columns, p, p.height * s.size, images);
    }
    for ring in &shaped.shadow {
        m.flat(&place(ring, s.size * 0.02), [0.0; 3], 1.0 - (1.0 - s.shadow * 0.9).powf(1.0 / 6.0));
    }
    if s.outline_width > 0.0 {
        m.flat(&place(&shaped.outline, 0.0), s.outline_color, 1.0);
    }
    m.flat(&place(&shaped.letters, 0.0), s.color, 1.0);
}

pub(crate) fn outline(images: &Images, t: &Text, s: &TextStyle) -> Option<Box2> {
    let (shaped, m) = (shaped(images, t, s), t.middle());
    Some(Box2 { at: [m[0] + shaped.middle[0], m[1] + shaped.middle[1]], half: shaped.half, rotation: rotation(t) })
}

/// Boxes that cover a label closely, even when it is bent.
pub(crate) fn pieces(images: &Images, t: &Text, s: &TextStyle) -> Vec<Box2> {
    let (shaped, m, rotation) = (shaped(images, t, s), t.middle(), rotation(t));
    if shaped.pieces.is_empty() {
        return outline(images, t, s).into_iter().collect();
    }
    shaped.pieces.iter().map(|r| {
        let q = turn([0, 1].map(|i| (r.min[i] + r.max[i]) / 2.0), rotation);
        Box2 { at: [m[0] + q[0], m[1] + q[1]], half: [0, 1].map(|i| (r.max[i] - r.min[i]) / 2.0), rotation }
    }).collect()
}

/// The letter that stands for a note's icon in the Phosphor icon fonts.
pub fn note_icon(name: &str) -> Option<char> {
    Some(match name {
        "star" => '\u{E46A}',
        "flag" => '\u{E244}',
        "sword" => '\u{E5BA}',
        "shield" => '\u{E40A}',
        "skull" => '\u{E916}',
        "crown" => '\u{E614}',
        "castle" => '\u{E9D0}',
        "house" => '\u{E2C2}',
        "tent" => '\u{E8BA}',
        "campfire" => '\u{E9D8}',
        "treasure" => '\u{EDE2}',
        "key" => '\u{E2D6}',
        "scroll" => '\u{EB7A}',
        "book" => '\u{E0E6}',
        "warning" => '\u{E4E0}',
        "question" => '\u{E3E8}',
        "eye" => '\u{E220}',
        "heart" => '\u{E2A8}',
        "person" => '\u{E3A8}',
        "ship" => '\u{E786}',
        "anchor" => '\u{E514}',
        "mountain" => '\u{E7AE}',
        "tree" => '\u{E6DA}',
        "paw" => '\u{E648}',
        _ => return None,
    })
}

/// The outlines of a note's icon, 1 high and centred on 0, 0.
pub(crate) fn note_icon_shape(name: &str) -> Option<&'static Rings> {
    static SHAPES: LazyLock<HashMap<&str, Rings>> = LazyLock::new(|| {
        let face = Face::from_slice(include_bytes!("../assets/note-icons.ttf"), 0).expect("the built-in icons can be read");
        map_core::objects::NOTE_ICONS.into_iter().filter_map(|name| {
            let mut pen = Pen { rings: vec![], scale: 1.0 };
            face.outline_glyph(face.glyph_index(note_icon(name)?)?, &mut pen)?;
            let mut rings = clean(pen.rings);
            let r = Rect::around(&rings.concat(), 0.0)?;
            let size = (r.max[0] - r.min[0]).max(r.max[1] - r.min[1]);
            rings.iter_mut().flatten().for_each(|p| *p = [0, 1].map(|i| (p[i] - (r.min[i] + r.max[i]) / 2.0) / size));
            Some((name, rings))
        }).collect()
    });
    SHAPES.get(name)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_note_icon_can_be_drawn() {
        for name in map_core::objects::NOTE_ICONS {
            assert!(super::note_icon_shape(name).is_some_and(|r| !r.is_empty()), "{name}");
        }
    }
}
