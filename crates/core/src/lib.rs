//! The map document. No drawing and no interface code lives here.
//!
//! A map is an ordered list of commands in map units, usually 8192 by 6144 of them, so
//! the same list can be drawn at any pixel size. Anything random is decided by the
//! `seed` stored in each stroke, so a redraw is always identical.

use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, sync::Arc};

pub mod align;
pub mod demo;
pub mod file;
pub mod generate;
pub mod geometry;
pub mod intent;
pub mod land;
pub mod names;
pub mod nature;
pub mod objects;
pub mod scatter;
pub mod together;

use objects::{Id, Kind, Object, Scene, TextStyle, UpperLayer};

/// Lower ids belong to the layers every map starts with.
const FIRST_ID: Id = 10;

/// Width and height of a map unless another size is chosen, in map units.
pub const USUAL_SIZE: [f32; 2] = [8192.0, 6144.0];
/// The shortest and longest a side can be.
pub const SIDES: [f32; 2] = [1024.0, 16384.0];
/// Ready-made sizes, by name.
pub const SIZES: [(&str, [f32; 2]); 6] = [
    ("landscape", USUAL_SIZE),
    ("square", [8192.0, 8192.0]),
    ("portrait", [6144.0, 8192.0]),
    ("wide", [8192.0, 4608.0]),
    ("tall", [4608.0, 8192.0]),
    ("world", [8192.0, 4096.0]),
];

fn is_usual_size(s: &[f32; 2]) -> bool {
    *s == USUAL_SIZE
}

pub fn check_size(size: [f32; 2]) -> Result<(), String> {
    let fine = size.iter().all(|v| (SIDES[0]..=SIDES[1]).contains(v) && v.fract() == 0.0);
    if fine { Ok(()) } else { Err(format!("each side of a map must be {} to {} whole map units", SIDES[0], SIDES[1])) }
}

/// Reads "square", "16:9" or "8192x4096". Shapes such as 16:9 get a long side of 8192.
pub fn read_size(text: &str) -> Result<[f32; 2], String> {
    let text = text.trim().to_lowercase();
    if let Some((_, size)) = SIZES.iter().find(|(n, _)| *n == text) {
        return Ok(*size);
    }
    let two = |mark: char| {
        let (a, b) = text.split_once(mark)?;
        Some([a.trim().parse::<f32>().ok()?, b.trim().parse::<f32>().ok()?])
    };
    let names: Vec<_> = SIZES.iter().map(|s| s.0).collect();
    let size = two('x')
        .or_else(|| two(':').filter(|s| s[0] > 0.0 && s[1] > 0.0).map(|[w, h]| [w, h].map(|v| (v / w.max(h) * USUAL_SIZE[0]).round())))
        .ok_or_else(|| format!("\"{text}\" isn't a map size; use {}, a shape such as 16:9, or map units such as 8192x4096", names.join(", ")))?;
    check_size(size)?;
    Ok(size)
}

/// How far past its radius a fully rough stroke can reach, as a share of the radius.
/// Keep in step with `ROUGH_REACH` in `shaders.wgsl`.
pub const ROUGH_REACH: f32 = 0.55;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub points: Vec<[f32; 2]>,
    pub radius: f32,
    /// 0 is a smooth round brush, 1 is a very ragged one.
    #[serde(default)]
    pub rough: f32,
    /// Size of the bays and headlands made by `rough`, in map units. Left out, they are as
    /// large as the brush. Never larger than the brush, which would break the stroke apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rough_size: Option<f32>,
    #[serde(default)]
    pub seed: u32,
    /// Share of the radius at each point, from pressing a pen harder or softer. Empty is full size everywhere.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pressure: Vec<f32>,
}

/// The lightest touch of a pen still draws this share of the brush.
pub const LEAST_PRESSURE: f32 = 0.05;

/// A filled outline: a rectangle, an ellipse, or any polygon.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub points: Vec<[f32; 2]>,
    /// 0 is an exact edge, 1 is a very ragged one.
    #[serde(default)]
    pub rough: f32,
    /// Size of the bays and headlands made by `rough`, in map units.
    #[serde(default = "rough_size")]
    pub rough_size: f32,
    #[serde(default)]
    pub seed: u32,
}

fn rough_size() -> f32 {
    200.0
}

/// Keep in step with `ShapeData` in `shaders.wgsl`.
pub const MAX_SHAPE_POINTS: usize = 512;

impl Shape {
    pub fn rectangle(a: [f32; 2], b: [f32; 2]) -> Vec<[f32; 2]> {
        vec![a, [b[0], a[1]], b, [a[0], b[1]]]
    }

    pub fn ellipse(a: [f32; 2], b: [f32; 2]) -> Vec<[f32; 2]> {
        let (cx, cy, rx, ry) = ((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (b[0] - a[0]) / 2.0, (b[1] - a[1]) / 2.0);
        (0..96).map(|i| {
            let t = i as f32 / 96.0 * std::f32::consts::TAU;
            [cx + rx * t.cos(), cy + ry * t.sin()]
        }).collect()
    }

    pub fn bounds(&self) -> Option<Rect> {
        Rect::around(&self.points, self.rough_size * self.rough * ROUGH_REACH)
    }

    fn check(&self) -> Result<(), String> {
        if !(3..=MAX_SHAPE_POINTS).contains(&self.points.len()) {
            return Err(format!("a shape needs 3 to {MAX_SHAPE_POINTS} points, not {}", self.points.len()));
        }
        on_map(&self.points)?;
        within("rough_size", self.rough_size, 1.0, 4096.0)?;
        unit("rough", self.rough)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LandOp {
    Add,
    Subtract,
}

/// Changes to a picture's colors. All zero leaves it as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Adjust {
    /// Degrees around the color wheel, -180 to 180.
    pub hue: f32,
    /// -1 to 1, as are the rest.
    pub saturation: f32,
    pub brightness: f32,
    pub contrast: f32,
}

impl Adjust {
    pub fn check(&self) -> Result<(), String> {
        within("hue", self.hue, -180.0, 180.0)?;
        within("saturation", self.saturation, -1.0, 1.0)?;
        within("brightness", self.brightness, -1.0, 1.0)?;
        within("contrast", self.contrast, -1.0, 1.0)
    }
}

/// The ground textures that come with the program.
pub const STARTER_GROUNDS: [&str; 6] = ["grass", "forest", "rock", "sand", "snow", "water"];

/// What an area is covered with: a repeating texture, or a plain color.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fill {
    /// Name of a texture. Ignored if there is a color.
    pub texture: String,
    /// Map units covered by one repeat of the texture.
    pub texture_size: f32,
    /// A plain color instead of a texture, 0 to 1 as shown on screen.
    pub color: Option<[f32; 3]>,
    /// Degrees, clockwise.
    pub rotation: f32,
    /// Moves the texture, in map units.
    pub offset: [f32; 2],
    pub adjust: Adjust,
    /// Lays the texture in overlapping patches, so that it doesn't visibly repeat.
    /// Left out, this is done on water and for the starter grounds. Other textures may be
    /// patterns such as bricks, which need their regular grid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide_repeats: Option<bool>,
}

impl Default for Fill {
    fn default() -> Self {
        Fill { texture: String::new(), texture_size: 1024.0, color: None, rotation: 0.0, offset: [0.0; 2], adjust: Adjust::default(), hide_repeats: None }
    }
}

impl Fill {
    pub fn texture(name: &str) -> Fill {
        Fill { texture: name.into(), ..Fill::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.color.is_none() && self.texture.is_empty()
    }

    /// Whether the texture is laid in patches. `on_water` says which side of the coast it is on.
    pub fn hides_repeats(&self, on_water: bool) -> bool {
        self.hide_repeats.unwrap_or_else(|| self.usually_hides_repeats(on_water))
    }

    pub fn usually_hides_repeats(&self, on_water: bool) -> bool {
        on_water || STARTER_GROUNDS.contains(&self.texture.as_str())
    }

    /// The texture's name, if it uses one.
    pub fn uses(&self) -> Option<&str> {
        (self.color.is_none() && !self.texture.is_empty()).then_some(&self.texture)
    }

    pub fn check(&self) -> Result<(), String> {
        within("texture_size", self.texture_size, 8.0, 65536.0)?;
        within("rotation", self.rotation, -360.0, 360.0)?;
        on_map(&[self.offset])?;
        for v in self.color.iter().flatten() {
            unit("color", *v)?;
        }
        self.adjust.check()
    }

    /// A short name to show people.
    pub fn title(&self) -> String {
        if self.color.is_some() { "a color".into() } else { title(&self.texture) }
    }
}

/// "terrain/red_clay" as people would write it: "Red clay".
pub fn title(name: &str) -> String {
    let short = name.rsplit('/').next().unwrap_or(name).replace(['_', '-'], " ");
    let mut c = short.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// An empty fill erases paint back to the layer's own texture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaintStyle {
    #[serde(flatten)]
    pub fill: Fill,
    pub opacity: f32,
    /// 0 is a hard edge, 1 fades from the centre.
    pub softness: f32,
}

impl PaintStyle {
    fn check(&self) -> Result<(), String> {
        unit("opacity", self.opacity)?;
        unit("softness", self.softness)?;
        self.fill.check()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    Land { op: LandOp, stroke: Stroke },
    LandShape { op: LandOp, shape: Shape },
    Paint {
        #[serde(default = "land_layer")]
        layer: Layer,
        style: PaintStyle,
        stroke: Stroke,
    },
    /// Paints inside an outline. Softness is a share of the shape's `rough_size`.
    PaintShape {
        #[serde(default = "land_layer")]
        layer: Layer,
        style: PaintStyle,
        shape: Shape,
    },
    Layer { layer: Layer, state: LayerState },
    BaseColor { color: [u8; 3] },
    /// The texture a whole layer is made of, under any paint.
    Ground { layer: Layer, ground: Fill },
    Coast { coast: Coast },
    /// Puts new objects on the map.
    Add { objects: Vec<Arc<Object>> },
    /// Swaps objects for new versions of themselves, found by id.
    Replace { objects: Vec<Arc<Object>> },
    /// Takes objects away. Removing a group removes what is in it.
    Remove { ids: Vec<Id> },
    /// The extra layers for paint, bottom to top. Taking one off the list hides its paint.
    PaintLayers { layers: Vec<PaintLayer> },
    /// The layers above the land, bottom to top.
    Layers { layers: Arc<Vec<UpperLayer>> },
    /// Names a region so it can be found again. An empty outline forgets it.
    Place { name: String, outline: Vec<[f32; 2]> },
    LabelStyle { name: String, style: TextStyle },
}

fn land_layer() -> Layer {
    Layer::Land
}

/// What is painted on. Saved as "land", "water", or the id of an extra paint layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Layer {
    Land,
    Water,
    Extra(Id),
}

impl std::fmt::Display for Layer {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Layer::Land => f.write_str("land"),
            Layer::Water => f.write_str("water"),
            Layer::Extra(id) => write!(f, "paint layer {id}"),
        }
    }
}

impl std::str::FromStr for Layer {
    type Err = String;

    fn from_str(s: &str) -> Result<Layer, String> {
        match s {
            "land" => Ok(Layer::Land),
            "water" => Ok(Layer::Water),
            _ => s.parse().map(Layer::Extra).map_err(|_| "a layer is land, water, or the id of a paint layer".into()),
        }
    }
}

impl Serialize for Layer {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Layer::Extra(id) => s.serialize_u64(*id),
            named => s.collect_str(named),
        }
    }
}

impl<'de> Deserialize<'de> for Layer {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Layer, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged, expecting = "a layer is land, water, or the id of a paint layer")]
        enum Written {
            Id(Id),
            Name(String),
        }
        match Written::deserialize(d)? {
            Written::Id(id) => Ok(Layer::Extra(id)),
            Written::Name(n) => n.parse().map_err(serde::de::Error::custom),
        }
    }
}

/// An extra layer of paint over the land or the water, which can be hidden, faded and moved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaintLayer {
    #[serde(default)]
    pub id: Id,
    pub name: String,
    /// Land or water: which side of the coast it shows on.
    #[serde(default = "land_layer")]
    pub on: Layer,
    #[serde(default = "yes")]
    pub visible: bool,
    #[serde(default = "one")]
    pub opacity: f32,
}

fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.0
}

/// Each paint layer needs a picture of its own on the graphics card. Keep in step with `shaders.wgsl`.
pub const MOST_PAINT_LAYERS: usize = 6;

fn check_paint_layers(layers: &[PaintLayer]) -> Result<(), String> {
    if layers.len() > MOST_PAINT_LAYERS {
        return Err(format!("a map can have {MOST_PAINT_LAYERS} extra paint layers, not {}", layers.len()));
    }
    for (i, l) in layers.iter().enumerate() {
        if l.name.trim().is_empty() {
            return Err("a paint layer needs a name".into());
        }
        if matches!(l.on, Layer::Extra(_)) {
            return Err("a paint layer is on land or on water".into());
        }
        if l.id != 0 && layers[..i].iter().any(|o| o.id == l.id) {
            return Err(format!("two paint layers have the id {}", l.id));
        }
        unit("opacity", l.opacity)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerState {
    pub visible: bool,
    pub opacity: f32,
}

/// How the layers look after every command so far.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub land: LayerState,
    pub water: LayerState,
    pub base_color: [u8; 3],
    pub land_ground: Fill,
    pub water_ground: Fill,
    pub coast: Coast,
    /// Extra paint layers, bottom to top.
    pub extra: Vec<PaintLayer>,
}

impl Look {
    /// Land or water: the side of the coast that a layer shows on.
    pub fn side(&self, layer: Layer) -> Layer {
        match layer {
            Layer::Extra(_) => self.extra(layer).map_or(Layer::Land, |l| l.on),
            side => side,
        }
    }

    /// An extra paint layer, unless it was removed.
    pub fn extra(&self, layer: Layer) -> Option<&PaintLayer> {
        self.extra.iter().find(|l| Layer::Extra(l.id) == layer)
    }

    pub fn has(&self, layer: Layer) -> bool {
        !matches!(layer, Layer::Extra(_)) || self.extra(layer).is_some()
    }

    pub fn layer(&self, layer: Layer) -> LayerState {
        match layer {
            Layer::Land => self.land,
            Layer::Water => self.water,
            Layer::Extra(_) => self.extra(layer).map_or(LayerState { visible: false, opacity: 1.0 }, |l| LayerState { visible: l.visible, opacity: l.opacity }),
        }
    }

    pub fn set_layer(&mut self, layer: Layer, state: LayerState) {
        match layer {
            Layer::Land => self.land = state,
            Layer::Water => self.water = state,
            Layer::Extra(id) => {
                if let Some(l) = self.extra.iter_mut().find(|l| l.id == id) {
                    (l.visible, l.opacity) = (state.visible, state.opacity);
                }
            }
        }
    }

    /// The ground on a layer's side of the coast.
    pub fn ground(&self, layer: Layer) -> &Fill {
        if self.side(layer) == Layer::Land { &self.land_ground } else { &self.water_ground }
    }

    pub fn ground_mut(&mut self, layer: Layer) -> &mut Fill {
        if self.side(layer) == Layer::Land { &mut self.land_ground } else { &mut self.water_ground }
    }

    /// Follows one command.
    fn apply(&mut self, c: &Command) {
        match c {
            Command::Layer { layer, state } => self.set_layer(*layer, *state),
            Command::BaseColor { color } => self.base_color = *color,
            Command::Ground { layer, ground } => self.ground_mut(*layer).clone_from(ground),
            Command::Coast { coast } => self.coast = *coast,
            Command::PaintLayers { layers } => self.extra.clone_from(layers),
            _ => {}
        }
    }

    /// The commands that turn this look into `next`.
    pub fn changes(&self, next: &Look) -> Vec<Command> {
        let mut out = vec![];
        for layer in [Layer::Land, Layer::Water] {
            if self.layer(layer) != next.layer(layer) {
                out.push(Command::Layer { layer, state: next.layer(layer) });
            }
            if self.ground(layer) != next.ground(layer) {
                out.push(Command::Ground { layer, ground: next.ground(layer).clone() });
            }
        }
        if self.base_color != next.base_color {
            out.push(Command::BaseColor { color: next.base_color });
        }
        if self.coast != next.coast {
            out.push(Command::Coast { coast: next.coast });
        }
        if self.extra != next.extra {
            out.push(Command::PaintLayers { layers: next.extra.clone() });
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl Rect {
    pub fn around(points: &[[f32; 2]], by: f32) -> Option<Rect> {
        let first = *points.first()?;
        let mut r = Rect { min: first, max: first };
        for p in points {
            for i in 0..2 {
                r.min[i] = r.min[i].min(p[i]);
                r.max[i] = r.max[i].max(p[i]);
            }
        }
        Some(r.grow(by))
    }

    pub fn grow(self, by: f32) -> Rect {
        Rect {
            min: [self.min[0] - by, self.min[1] - by],
            max: [self.max[0] + by, self.max[1] + by],
        }
    }

    pub fn overlaps(&self, o: &Rect) -> bool {
        (0..2).all(|i| self.min[i] <= o.max[i] && self.max[i] >= o.min[i])
    }
}

impl Stroke {
    /// The size of bays that is really used.
    pub fn bays(&self) -> f32 {
        self.rough_size.unwrap_or(self.radius).min(self.radius)
    }

    pub fn reach(&self) -> f32 {
        self.radius + self.bays() * self.rough * ROUGH_REACH
    }

    pub fn bounds(&self) -> Option<Rect> {
        Rect::around(&self.points, self.reach())
    }

    /// The share of the radius used at a point.
    pub fn press(&self, i: usize) -> f32 {
        self.pressure.get(i).copied().unwrap_or(1.0)
    }

    /// How far inside the stroke's plain round edge a point is. Keep in step with `depth` in `shaders.wgsl`.
    pub fn depth(&self, p: [f32; 2]) -> f32 {
        if self.pressure.is_empty() {
            return self.radius - geometry::distance_to_path(p, &self.points);
        }
        let last = self.points.len().saturating_sub(1);
        (0..last.max(1)).map(|i| {
            let j = (i + 1).min(last);
            let (t, d) = geometry::along_segment(p, self.points[i], self.points[j]);
            self.radius * (self.press(i) + (self.press(j) - self.press(i)) * t) - d
        }).fold(f32::NEG_INFINITY, f32::max)
    }

    fn check(&self) -> Result<(), String> {
        if self.points.is_empty() {
            return Err("a stroke needs at least one point".into());
        }
        on_map(&self.points)?;
        if !self.pressure.is_empty() && self.pressure.len() != self.points.len() {
            return Err(format!("pressure needs one number for each point: {}, not {}", self.points.len(), self.pressure.len()));
        }
        self.pressure.iter().try_for_each(|p| within("pressure", *p, LEAST_PRESSURE, 1.0))?;
        if !(1.0..=4096.0).contains(&self.radius) {
            return Err(format!("radius {} is outside 1 to 4096", self.radius));
        }
        within("rough_size", self.rough_size.unwrap_or(1.0), 1.0, 4096.0)?;
        unit("rough", self.rough)
    }
}

fn on_map(points: &[[f32; 2]]) -> Result<(), String> {
    let fine = points.iter().flatten().all(|v| v.is_finite() && v.abs() <= 65536.0);
    if fine { Ok(()) } else { Err("points must be ordinary map coordinates".into()) }
}

fn within(name: &str, v: f32, min: f32, max: f32) -> Result<(), String> {
    if (min..=max).contains(&v) { Ok(()) } else { Err(format!("{name} {v} is outside {min} to {max}")) }
}

fn unit(name: &str, v: f32) -> Result<(), String> {
    if (0.0..=1.0).contains(&v) { Ok(()) } else { Err(format!("{name} {v} is outside 0 to 1")) }
}

impl Command {
    /// Land over a whole map of this size, or none at all.
    pub fn land_everywhere(op: LandOp, size: [f32; 2]) -> Command {
        let m = 2000.0; // well past the edges, so no coast shows there
        let points = Shape::rectangle([-m, -m], [size[0] + m, size[1] + m]);
        Command::LandShape { op, shape: Shape { points, rough: 0.0, rough_size: rough_size(), seed: 0 } }
    }

    /// True if this changes objects or the layers above the land, not the ground itself.
    pub fn changes_scene(&self) -> bool {
        matches!(self, Command::Add { .. } | Command::Replace { .. } | Command::Remove { .. } | Command::Layers { .. } | Command::Place { .. } | Command::LabelStyle { .. })
    }

    fn highest_id(&self) -> Option<Id> {
        match self {
            Command::Add { objects } => objects.iter().map(|o| o.id).max(),
            Command::Layers { layers } => layers.iter().map(|l| l.id).max(),
            Command::PaintLayers { layers } => layers.iter().map(|l| l.id).max(),
            _ => None,
        }
    }

    pub fn is_land(&self) -> bool {
        matches!(self, Command::Land { .. } | Command::LandShape { .. })
    }

    /// The layer and style, if this command paints.
    pub fn paint(&self) -> Option<(Layer, &PaintStyle)> {
        match self {
            Command::Paint { layer, style, .. } | Command::PaintShape { layer, style, .. } => Some((*layer, style)),
            _ => None,
        }
    }

    /// The texture this command uses, if any.
    pub fn texture(&self) -> Option<&str> {
        match self {
            Command::Ground { ground, .. } => ground.uses(),
            _ => self.paint()?.1.fill.uses(),
        }
    }

    /// The stroke, if this command draws one.
    pub fn stroke(&self) -> Option<&Stroke> {
        match self {
            Command::Land { stroke, .. } | Command::Paint { stroke, .. } => Some(stroke),
            _ => None,
        }
    }

    pub fn shape(&self) -> Option<&Shape> {
        match self {
            Command::LandShape { shape, .. } | Command::PaintShape { shape, .. } => Some(shape),
            _ => None,
        }
    }

    /// The area this command draws in. None if it changes the look of the whole map instead.
    pub fn bounds(&self) -> Option<Rect> {
        self.stroke().and_then(Stroke::bounds).or_else(|| self.shape()?.bounds())
    }

    pub fn check(&self) -> Result<(), String> {
        if let Some(s) = self.stroke() {
            s.check()?;
        }
        if let Some(s) = self.shape() {
            s.check()?;
        }
        if let Some((_, style)) = self.paint() {
            style.check()?;
        }
        match self {
            Command::Layer { state, .. } => unit("opacity", state.opacity),
            Command::Ground { layer: Layer::Extra(_), .. } => Err("only land and water have a ground texture; a paint layer holds paint".into()),
            Command::PaintLayers { layers } => check_paint_layers(layers),
            Command::Ground { ground, .. } if ground.is_empty() => Err("a layer needs the name of a texture, or a color".into()),
            Command::Ground { ground, .. } => ground.check(),
            Command::Coast { coast } => coast.check(),
            Command::Add { objects } | Command::Replace { objects } => {
                if objects.is_empty() || objects.len() > MOST_OBJECTS {
                    return Err(format!("between 1 and {MOST_OBJECTS} objects can be added or changed at once"));
                }
                objects.iter().enumerate().try_for_each(|(i, o)| o.check().map_err(|e| format!("object {}: {e}", i + 1)))
            }
            Command::Remove { ids } if ids.is_empty() => Err("there is nothing to remove".into()),
            Command::Layers { layers } => objects::check_layers(layers),
            Command::Place { name, .. } if name.trim().is_empty() => Err("a place needs a name".into()),
            Command::Place { outline, .. } => on_map(outline),
            Command::LabelStyle { name, .. } if name.trim().is_empty() => Err("a label style needs a name".into()),
            Command::LabelStyle { style, .. } => style.check(),
            _ => Ok(()),
        }
    }

    /// What this command does, in a few words.
    pub fn describe(&self) -> String {
        match self {
            Command::Land { op, .. } | Command::LandShape { op, .. } => if *op == LandOp::Add { "Add land" } else { "Remove land" }.into(),
            Command::Paint { layer, style, .. } | Command::PaintShape { layer, style, .. } => {
                let sea = if *layer == Layer::Land { String::new() } else { format!(" on {layer}") };
                if style.fill.is_empty() { format!("Erase paint{sea}") } else { format!("Paint {}{sea}", style.fill.title().to_lowercase()) }
            }
            Command::Layer { layer, state } => format!("{} {layer}", if state.visible { "Change" } else { "Hide" }),
            Command::PaintLayers { .. } => "Change paint layers".into(),
            Command::BaseColor { .. } => "Change base color".into(),
            Command::Ground { layer, ground } if ground.title() == title(&layer.to_string()) => format!("Change {layer} texture"),
            Command::Ground { layer, ground } => format!("{} is now {}", title(&layer.to_string()), ground.title().to_lowercase()),
            Command::Coast { .. } => "Change coast".into(),
            Command::Add { objects } => format!("Add {}", describe_objects(objects)),
            Command::Replace { objects } => format!("Change {}", describe_objects(objects)),
            Command::Remove { ids } if ids.len() == 1 => "Delete an object".into(),
            Command::Remove { ids } => format!("Delete {} objects", ids.len()),
            Command::Layers { .. } => "Change layers".into(),
            Command::Place { name, outline } => format!("{} place {name}", if outline.is_empty() { "Forget" } else { "Name" }),
            Command::LabelStyle { name, .. } => format!("Change {name} labels"),
        }
    }
}

/// The most objects one command can hold.
pub const MOST_OBJECTS: usize = 50_000;

/// "Pine tree", "Forest (240)" or "12 stamps".
fn describe_objects(objects: &[Arc<Object>]) -> String {
    let groups: Vec<_> = objects.iter().filter(|o| o.kind == Kind::Group).collect();
    match (objects, &groups[..]) {
        ([o], _) => o.title(),
        (_, [g]) => format!("{} ({})", g.title(), objects.len() - 1),
        ([first, ..], _) if objects.iter().all(|o| o.kind_name() == first.kind_name()) => format!("{} {}s", objects.len(), first.kind_name()),
        _ => format!("{} objects", objects.len()),
    }
}

/// The look of the coastline. Distances are in map units.
/// Colors are 0 to 1, as shown on screen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Coast {
    pub outline_width: f32,
    pub outline_color: [f32; 3],
    pub outline_strength: f32,
    /// 0 for a crisp line, 1 for one that melts into the ground on both sides.
    pub outline_softness: f32,
    pub inner_shadow: f32,
    pub inner_shadow_strength: f32,
    /// How far a beach reaches inland.
    pub shore: f32,
    pub shore_strength: f32,
    pub shore_color: [f32; 3],
    /// 0 is equally wide everywhere. At 1 it comes and goes along the coast.
    pub shore_uneven: f32,
    /// False keeps the beach beneath paint, so that painted snow or grass reaches the water.
    pub shore_over_paint: bool,
    /// How far light water reaches from the shore.
    pub shallows: f32,
    pub shallows_strength: f32,
    pub shallows_color: [f32; 3],
    /// A second, much wider glow beneath the shallows.
    pub glow: f32,
    pub glow_strength: f32,
    pub glow_color: [f32; 3],
    /// As `shore_uneven`.
    pub glow_uneven: f32,
    pub ripple_count: u32,
    pub ripple_gap: f32,
    /// How much wider each gap is than the one before, as a share of the first.
    pub ripple_spread: f32,
    pub ripple_width: f32,
    pub ripple_strength: f32,
    pub ripple_softness: f32,
    pub ripple_color: [f32; 3],
}

impl Default for Coast {
    fn default() -> Self {
        Coast {
            outline_width: 7.0,
            outline_color: [0.13, 0.09, 0.06],
            outline_strength: 1.0,
            outline_softness: 0.0,
            inner_shadow: 70.0,
            inner_shadow_strength: 0.55,
            shore: 0.0,
            shore_strength: 0.7,
            shore_color: [0.75, 0.68, 0.45],
            shore_uneven: 0.4,
            shore_over_paint: true,
            shallows: 190.0,
            shallows_strength: 0.6,
            shallows_color: [0.50, 0.73, 0.73],
            glow: 0.0,
            glow_strength: 0.5,
            glow_color: [0.42, 0.60, 0.56],
            glow_uneven: 0.4,
            ripple_count: 3,
            ripple_gap: 38.0,
            ripple_spread: 0.0,
            ripple_width: 4.0,
            ripple_strength: 0.5,
            ripple_softness: 0.0,
            ripple_color: [0.88, 0.95, 0.94],
        }
    }
}

impl Coast {
    /// The furthest any coast effect but the glow may reach, in map units.
    pub const MAX_REACH: f32 = 420.0;
    /// The furthest the glow may reach.
    pub const MAX_GLOW: f32 = 1500.0;

    /// Ready-made styles.
    pub fn presets() -> Vec<(&'static str, Coast)> {
        let classic = Coast::default();
        vec![
            ("Classic", classic),
            ("Ink", Coast { outline_width: 14.0, inner_shadow: 30.0, inner_shadow_strength: 0.35, shallows: 0.0, shallows_strength: 0.0, ripple_count: 4, ripple_gap: 26.0, ripple_width: 5.0, ripple_strength: 0.75, ripple_color: [0.13, 0.09, 0.06], ..classic }),
            ("Tropical", Coast { outline_width: 4.0, outline_color: [0.92, 0.84, 0.64], inner_shadow: 40.0, inner_shadow_strength: 0.2, shallows: 340.0, shallows_strength: 0.85, shallows_color: [0.42, 0.86, 0.80], ripple_count: 1, ripple_gap: 60.0, ripple_strength: 0.6, ..classic }),
            ("Soft", Coast { outline_width: 0.0, inner_shadow: 110.0, inner_shadow_strength: 0.4, shallows: 260.0, shallows_strength: 0.5, ripple_count: 0, ..classic }),
            ("Plain", Coast { outline_width: 0.0, inner_shadow: 0.0, inner_shadow_strength: 0.0, shallows: 0.0, shallows_strength: 0.0, ripple_count: 0, ..classic }),
            ("Natural", Coast {
                outline_width: 9.0, outline_color: [0.62, 0.47, 0.32], outline_strength: 0.45, outline_softness: 1.0, inner_shadow: 60.0, inner_shadow_strength: 0.2,
                shore: 190.0, shallows: 150.0, shallows_strength: 0.45, shallows_color: [0.55, 0.76, 0.64], glow: 800.0,
                ripple_gap: 15.0, ripple_spread: 0.25, ripple_width: 4.0, ripple_strength: 0.7, ripple_softness: 0.6, ripple_color: [0.72, 0.90, 0.82], ..classic
            }),
            ("Painted", Coast { outline_width: 3.5, outline_color: [0.36, 0.27, 0.15], inner_shadow: 90.0, inner_shadow_strength: 0.5, shallows: 240.0, shallows_strength: 0.65, shallows_color: [0.56, 0.74, 0.76], ripple_count: 3, ripple_gap: 18.0, ripple_width: 6.0, ripple_strength: 0.7, ripple_color: [0.36, 0.56, 0.60], ..classic }),
        ]
    }

    fn check(&self) -> Result<(), String> {
        for (name, v, most) in [
            ("outline_width", self.outline_width, 100.0), ("inner_shadow", self.inner_shadow, 400.0), ("shallows", self.shallows, 400.0),
            ("shore", self.shore, 400.0), ("glow", self.glow, Coast::MAX_GLOW), ("ripple_spread", self.ripple_spread, 2.0),
            ("ripple_gap", self.ripple_gap, 400.0), ("ripple_width", self.ripple_width, 100.0),
        ] {
            within(name, v, 0.0, most)?;
        }
        for (name, v) in [
            ("outline_strength", self.outline_strength), ("outline_softness", self.outline_softness), ("inner_shadow_strength", self.inner_shadow_strength),
            ("shore_strength", self.shore_strength), ("shore_uneven", self.shore_uneven), ("shallows_strength", self.shallows_strength),
            ("glow_strength", self.glow_strength), ("glow_uneven", self.glow_uneven), ("ripple_strength", self.ripple_strength), ("ripple_softness", self.ripple_softness),
        ] {
            unit(name, v)?;
        }
        for v in [self.outline_color, self.shore_color, self.shallows_color, self.glow_color, self.ripple_color].iter().flatten() {
            unit("color", *v)?;
        }
        if self.ripple_count > 20 || self.reach() > Coast::MAX_REACH {
            return Err(format!("the ripples reach too far: the last must stay within 400 of the coast, and count under 21 (now {} ripples, the last at {:.0})", self.ripple_count, self.ripple_at(self.ripple_count)));
        }
        Ok(())
    }

    /// How far from the coast ripple number `i` is, counting from 1.
    pub fn ripple_at(&self, i: u32) -> f32 {
        let i = i as f32;
        self.ripple_gap * i * (1.0 + self.ripple_spread * (i - 1.0) / 2.0)
    }

    /// Furthest distance from the coast at which any effect but the glow is visible.
    pub fn reach(&self) -> f32 {
        let ripples = self.ripple_at(self.ripple_count) + self.ripple_width * (0.5 + self.ripple_softness).max(1.0);
        self.outline_width.max(self.inner_shadow).max(self.shore).max(self.shallows).max(ripples) + 4.0
    }
}

/// The map's name, and how its layers look before any command changes them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub name: String,
    pub land_texture: String,
    pub water_texture: String,
    pub texture_size: f32,
    #[serde(default)]
    pub coast: Coast,
    /// Width and height in map units.
    #[serde(default = "usual_size", skip_serializing_if = "is_usual_size")]
    pub size: [f32; 2],
}

fn usual_size() -> [f32; 2] {
    USUAL_SIZE
}

/// Who made a step, when and why.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StepInfo {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// The agent that made it. Empty for a person.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
    /// Seconds since 1970. 0 if unknown.
    #[serde(skip_serializing_if = "is_zero")]
    pub time: u64,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

impl StepInfo {
    pub fn now(label: &str, by: &str) -> StepInfo {
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        StepInfo { label: label.into(), by: by.into(), time }
    }
}

/// One entry in the history: everything that a single undo takes back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    #[serde(rename = "step")]
    pub info: StepInfo,
    pub commands: Vec<Command>,
}

impl Step {
    pub fn title(&self) -> String {
        step_title(&self.info, &self.commands)
    }
}

pub fn step_title(info: &StepInfo, commands: &[Command]) -> String {
    match commands {
        _ if !info.label.is_empty() => info.label.clone(),
        [] => "Nothing".into(),
        [c] => c.describe(),
        [first, rest @ ..] => format!("{} and {} more", first.describe(), rest.len()),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Map {
    pub settings: Settings,
    commands: Vec<Command>,
    /// Who made each step, and the number of its first command.
    steps: Vec<(StepInfo, usize)>,
    /// The most recently undone step is last.
    undone: Vec<Step>,
    scene: Scene,
    /// Ids below this may have been used before.
    next_id: Id,
}

impl Map {
    pub fn new(name: &str) -> Map {
        Map {
            settings: Settings {
                name: name.into(),
                land_texture: "grass".into(),
                water_texture: "water".into(),
                texture_size: 1024.0,
                coast: Coast::default(),
                size: USUAL_SIZE,
            },
            commands: vec![],
            steps: vec![],
            undone: vec![],
            scene: Scene::default(),
            next_id: FIRST_ID,
        }
    }

    /// An empty map of a chosen size.
    pub fn sized(name: &str, size: [f32; 2]) -> Result<Map, String> {
        check_size(size)?;
        let mut map = Map::new(name);
        map.settings.size = size;
        Ok(map)
    }

    /// Width and height in map units.
    pub fn size(&self) -> [f32; 2] {
        self.settings.size
    }

    /// The whole map.
    pub fn area(&self) -> Rect {
        Rect { min: [0.0; 2], max: self.settings.size }
    }

    /// Puts together a map that was saved.
    fn from_steps(settings: Settings, steps: Vec<Step>, undone: Vec<Step>) -> Map {
        let mut map = Map { settings, undone, ..Map::new("") };
        steps.into_iter().for_each(|s| map.push(s));
        let ids = map.undone.iter().flat_map(|s| &s.commands).filter_map(Command::highest_id).max();
        map.next_id = map.next_id.max(ids.unwrap_or(0) + 1);
        map
    }

    /// The objects and layers above the land.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// An id nothing has used. Asking again gives the same one until it is used.
    pub fn next_id(&self) -> Id {
        self.next_id
    }

    /// Every command in order. A step can hold several.
    pub fn commands(&self) -> &[Command] {
        &self.commands
    }

    pub fn undone(&self) -> &[Step] {
        &self.undone
    }

    /// A step's details and its commands, counting from 0.
    pub fn step(&self, i: usize) -> (&StepInfo, &[Command]) {
        let end = self.steps.get(i + 1).map_or(self.commands.len(), |s| s.1);
        (&self.steps[i].0, &self.commands[self.steps[i].1..end])
    }

    /// The history, oldest first: each step's details and its title.
    pub fn history(&self) -> impl DoubleEndedIterator<Item = (&StepInfo, String)> + ExactSizeIterator {
        (0..self.steps.len()).map(|i| {
            let (info, commands) = self.step(i);
            (info, step_title(info, commands))
        })
    }

    pub fn step_count(&self) -> usize {
        self.steps.len()
    }

    pub fn look(&self) -> Look {
        let s = &self.settings;
        let shown = LayerState { visible: true, opacity: 1.0 };
        let ground = |texture: &String| Fill { texture: texture.clone(), texture_size: s.texture_size, ..Fill::default() };
        let mut look = Look {
            land: shown,
            water: shown,
            base_color: [222, 205, 170],
            land_ground: ground(&s.land_texture),
            water_ground: ground(&s.water_texture),
            coast: s.coast,
            extra: vec![],
        };
        self.commands.iter().for_each(|c| look.apply(c));
        look
    }

    /// What covers the ground at a point, on this layer's side of the coast: the topmost paint
    /// that shows there, or else the ground itself.
    /// Ragged edges are ignored, so it can be slightly off near the edge of a stroke.
    pub fn fill_at(&self, layer: Layer, at: [f32; 2]) -> Fill {
        let look = self.look();
        let side = look.side(layer);
        let extra = look.extra.iter().rev().filter(|l| l.on == side && l.visible && l.opacity >= 0.3).map(|l| Layer::Extra(l.id));
        extra.chain([side]).find_map(|l| self.paint_at(l, at)).unwrap_or_else(|| look.ground(side).clone())
    }

    /// The last paint on one layer at a point. None if there is none, or it was erased.
    fn paint_at(&self, layer: Layer, at: [f32; 2]) -> Option<Fill> {
        for c in self.commands.iter().rev() {
            let Some((l, style)) = c.paint() else { continue };
            if l != layer || style.opacity < 0.3 {
                continue;
            }
            let covers = match (c.stroke(), c.shape()) {
                (Some(s), _) => s.depth(at) > s.radius * style.softness * 0.5,
                (_, Some(s)) => geometry::inside(at, &s.points),
                _ => false,
            };
            if covers {
                return (!style.fill.is_empty()).then(|| style.fill.clone());
            }
        }
        None
    }

    /// Every texture needed to draw this map, including steps that could be redone.
    pub fn textures(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::from([self.settings.land_texture.clone(), self.settings.water_texture.clone()]);
        let undone = self.undone.iter().flat_map(|s| &s.commands);
        names.extend(self.commands.iter().chain(undone).filter_map(|c| c.texture()).map(str::to_owned));
        names
    }

    pub fn can_undo(&self) -> bool {
        !self.steps.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    pub fn apply(&mut self, c: Command) -> Result<(), String> {
        self.apply_step(vec![c], StepInfo::now("", ""))
    }

    /// Applies every command as a step of its own, or none if any of them is invalid.
    pub fn apply_all(&mut self, cs: Vec<Command>) -> Result<(), String> {
        check_all(&cs)?;
        let mut next = self.clone();
        for c in cs {
            next.apply_step(vec![c], StepInfo::default())?;
        }
        *self = next;
        Ok(())
    }

    /// Applies commands as a single step, so one undo takes them all back. All are applied, or none.
    /// New objects and paint layers without an id are given one.
    pub fn apply_step(&mut self, mut commands: Vec<Command>, info: StepInfo) -> Result<(), String> {
        check_all(&commands)?;
        if commands.is_empty() {
            return Err("there are no commands to apply".into());
        }
        let mut next_id = commands.iter().filter_map(Command::highest_id).fold(self.next_id, |a, b| a.max(b + 1));
        let mut new = || {
            next_id += 1;
            next_id - 1
        };
        for c in &mut commands {
            match c {
                Command::Add { objects } => objects.iter_mut().filter(|o| o.id == 0).for_each(|o| Arc::make_mut(o).id = new()),
                Command::PaintLayers { layers } => layers.iter_mut().filter(|l| l.id == 0).for_each(|l| l.id = new()),
                _ => {}
            }
        }
        // Try it on a copy first, so that nothing changes if any of it fails.
        let mut scene = self.scene.clone();
        let on_extra = |c: &Command| matches!(c, Command::PaintLayers { .. } | Command::Layer { layer: Layer::Extra(_), .. }) || matches!(c.paint(), Some((Layer::Extra(_), _)));
        let mut look = commands.iter().any(on_extra).then(|| self.look());
        for (i, c) in commands.iter().enumerate() {
            scene.apply(c).map_err(|e| format!("command {}: {e}", i + 1))?;
            let Some(look) = &mut look else { continue };
            let layer = if let Command::Layer { layer, .. } = c { Some(*layer) } else { c.paint().map(|p| p.0) };
            if let Some(missing) = layer.filter(|l| !look.has(*l)) {
                return Err(format!("command {}: there is no {missing}; add one with paint_layers", i + 1));
            }
            look.apply(c);
        }
        self.push(Step { info, commands });
        self.undone.clear();
        Ok(())
    }

    fn push(&mut self, step: Step) {
        for c in &step.commands {
            // Already checked, or saved from a map where it was.
            let _ = self.scene.apply(c);
            self.next_id = self.next_id.max(c.highest_id().map_or(0, |id| id + 1));
        }
        self.steps.push((step.info, self.commands.len()));
        self.commands.extend(step.commands);
    }

    /// Takes back the last step and returns the commands that were removed, so their areas can be redrawn.
    pub fn undo(&mut self) -> Option<&[Command]> {
        let (info, first) = self.steps.pop()?;
        let commands = self.commands.split_off(first);
        if commands.iter().any(Command::changes_scene) {
            self.scene = Scene::default();
            for c in &self.commands {
                let _ = self.scene.apply(c);
            }
        }
        self.undone.push(Step { info, commands });
        self.undone.last().map(|s| s.commands.as_slice())
    }

    /// Returns how many commands were added back.
    pub fn redo(&mut self) -> Option<usize> {
        let step = self.undone.pop()?;
        let n = step.commands.len();
        self.push(step);
        Some(n)
    }

    /// Undoes several steps at once. The commands come back in the order they were made.
    pub fn undo_many(&mut self, count: usize) -> Vec<Command> {
        let mut taken: Vec<Vec<Command>> = (0..count).map_while(|_| self.undo().map(<[_]>::to_vec)).collect();
        taken.reverse();
        taken.concat()
    }
}

fn check_all(cs: &[Command]) -> Result<(), String> {
    cs.iter().enumerate().try_for_each(|(i, c)| c.check().map_err(|e| format!("command {}: {e}", i + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_returns_every_step() {
        let mut map = demo::island("Test", 7);
        let before = map.clone();
        let n = map.commands().len();
        for _ in 0..n {
            assert!(map.undo().is_some());
        }
        assert!(!map.can_undo() && map.undo().is_none());
        for _ in 0..n {
            assert!(map.redo().is_some());
        }
        assert_eq!(map, before);
    }

    #[test]
    fn a_bad_batch_changes_nothing() {
        let mut map = demo::island("Test", 7);
        let before = map.clone();
        let mut batch = before.commands()[..3].to_vec();
        if let Command::Land { stroke, .. } = &mut batch[2] {
            stroke.radius = -5.0;
        }
        assert!(map.apply_all(batch).unwrap_err().starts_with("command 3"));
        assert_eq!(map, before);
    }

    #[test]
    fn a_batch_is_one_step() {
        let mut map = demo::island("Test", 7);
        let (before, steps) = (map.commands().to_vec(), map.step_count());
        let batch = before[..4].to_vec();
        map.apply_step(batch.clone(), StepInfo::now("Northern range", "claude")).unwrap();
        assert_eq!((map.commands().len(), map.step_count()), (before.len() + 4, steps + 1));
        let (info, title) = map.history().next_back().unwrap();
        assert_eq!((info.by.as_str(), title.as_str()), ("claude", "Northern range"));
        assert_eq!(map.undo().unwrap(), batch);
        assert_eq!(map.commands(), before);
        assert_eq!(map.redo(), Some(4));
        assert_eq!(map.step_count(), steps + 1);
        assert!(map.apply_step(vec![], StepInfo::default()).is_err());
    }

    #[test]
    fn older_paint_still_loads_and_the_eyedropper_finds_it() {
        let old = r#"{"type":"paint","style":{"texture":"sand","texture_size":700,"opacity":0.9,"softness":0.5},"stroke":{"points":[[100,100],[500,100]],"radius":50}}"#;
        let c: Command = serde_json::from_str(old).unwrap();
        assert_eq!(c.paint().map(|(l, s)| (l, s.fill.texture_size)), Some((Layer::Land, 700.0)));
        assert_eq!(serde_json::from_str::<Command>(&serde_json::to_string(&c).unwrap()).unwrap(), c);
        let mut map = Map::new("Test");
        map.apply(c).unwrap();
        assert_eq!(map.fill_at(Layer::Land, [300.0, 110.0]).texture, "sand");
        assert_eq!(map.fill_at(Layer::Land, [300.0, 400.0]).texture, "grass");
        assert_eq!(map.fill_at(Layer::Water, [300.0, 110.0]).texture, "water");
    }

    #[test]
    fn objects_follow_undo_and_keep_their_ids() {
        use objects::*;
        let stamp = |x: f32| Arc::new(Object::new(Kind::Stamp(Stamp::new("pine", [x, 500.0], 90.0))));
        let mut map = Map::new("Test");
        map.apply(Command::Add { objects: vec![stamp(100.0), stamp(200.0)] }).unwrap();
        let ids: Vec<_> = map.scene().objects.keys().copied().collect();
        assert_eq!(ids, [10, 11]);
        let before = map.scene().clone();
        let mut moved = (*map.scene().objects[&10]).clone();
        moved.transform(|p| [p[0] + 50.0, p[1]], 2.0, 0.0);
        map.apply(Command::Replace { objects: vec![Arc::new(moved)] }).unwrap();
        map.apply(Command::Remove { ids: vec![11] }).unwrap();
        assert_eq!(map.scene().objects.len(), 1);
        assert!(map.apply(Command::Remove { ids: vec![11] }).is_err());
        assert!(map.apply_step(vec![Command::Add { objects: vec![stamp(1.0)] }, Command::Remove { ids: vec![99] }], StepInfo::default()).is_err());
        assert_eq!(map.step_count(), 3, "a failed step changes nothing");
        map.undo();
        map.undo();
        assert_eq!(*map.scene(), before);
        map.redo();
        map.apply(Command::Add { objects: vec![stamp(300.0)] }).unwrap();
        assert!(map.scene().objects.contains_key(&12), "ids aren't used twice");
        let text = serde_json::to_string(map.commands()).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Command>>(&text).unwrap(), map.commands());
    }

    #[test]
    fn removing_a_group_removes_its_members() {
        use objects::*;
        let mut map = Map::new("Test");
        let group = Object { id: 50, name: "Forest".into(), ..Object::new(Kind::Group) };
        let tree = |x| Arc::new(Object { group: 50, ..Object::new(Kind::Stamp(Stamp::new("pine", [x, 1.0], 9.0))) });
        map.apply(Command::Add { objects: vec![Arc::new(group), tree(1.0), tree(2.0)] }).unwrap();
        assert_eq!(map.history().next().unwrap().1, "Add Forest (2)");
        assert_eq!(map.scene().members(50).count(), 2);
        map.apply(Command::Remove { ids: vec![50] }).unwrap();
        assert!(map.scene().objects.is_empty());
    }

    #[test]
    fn scatter_keeps_its_distance() {
        let s = scatter::Scatter { images: vec!["a".into()], spacing: 60.0, size: [50.0, 80.0], turn: 0.0, flip: true, seed: 3 };
        let area = Rect { min: [0.0, 0.0], max: [2000.0, 1000.0] };
        let points = s.points(area, &[[1000.0, 500.0]], |p| p[0] > 200.0);
        assert!((250..500).contains(&points.len()), "{} points", points.len());
        for (i, a) in points.iter().enumerate() {
            assert!(a[0] > 200.0 && geometry::distance(*a, [1000.0, 500.0]) >= 60.0);
            assert!(points[..i].iter().all(|b| geometry::distance(*a, *b) >= 60.0));
        }
        assert_eq!(points, s.points(area, &[[1000.0, 500.0]], |p| p[0] > 200.0));
    }

    #[test]
    fn layers_follow_undo() {
        let mut map = Map::new("Test");
        let hidden = LayerState { visible: false, opacity: 0.5 };
        map.apply(Command::Layer { layer: Layer::Water, state: hidden }).unwrap();
        map.apply(Command::BaseColor { color: [1, 2, 3] }).unwrap();
        assert_eq!((map.look().water, map.look().base_color), (hidden, [1, 2, 3]));
        map.undo();
        map.undo();
        assert_eq!(map.look(), Map::new("Test").look());
        let bad = LayerState { visible: true, opacity: 2.0 };
        assert!(map.apply(Command::Layer { layer: Layer::Land, state: bad }).is_err());
    }

    #[test]
    fn looks_turn_into_commands_and_back() {
        let mut map = Map::new("Test");
        let mut next = map.look();
        next.ground_mut(Layer::Land).texture = "sand".into();
        next.coast = Coast::presets()[1].1;
        next.water.opacity = 0.5;
        map.apply_all(map.look().changes(&next)).unwrap();
        assert_eq!(map.commands().len(), 3);
        assert_eq!(map.look(), next);
        assert!(map.textures().contains("sand") && map.textures().contains("grass"));
    }

    /// Maps saved before beaches, glows, plates, paths and stretching must look the same as they did.
    #[test]
    fn older_coasts_labels_and_stamps_load_unchanged() {
        let coast: Coast = serde_json::from_str(r#"{ "outline_width": 9, "ripple_count": 3, "ripple_gap": 20 }"#).unwrap();
        assert_eq!((coast.shore, coast.glow, coast.outline_strength, coast.outline_softness, coast.ripple_softness), (0.0, 0.0, 1.0, 0.0, 0.0));
        assert_eq!([1, 2, 3].map(|i| coast.ripple_at(i)), [20.0, 40.0, 60.0]);
        let stamp: Object = serde_json::from_str(r#"{ "kind": "stamp", "image": "oak", "at": [5, 6], "size": 90 }"#).unwrap();
        assert!(matches!(&stamp.kind, Kind::Stamp(s) if s.stretch == 1.0));
        let label: Object = serde_json::from_str(r#"{ "kind": "text", "text": "Hi", "at": [5, 6], "own": { "size": 90 } }"#).unwrap();
        assert!(matches!(&label.kind, Kind::Text(t) if t.path.is_empty() && t.own.as_ref().is_some_and(|s| s.plate.is_none() && !s.small_capitals)));
        for o in [stamp, label] {
            let saved = serde_json::to_string(&o).unwrap();
            assert!(!["stretch", "path", "plate"].iter().any(|w| saved.contains(w)), "{saved}");
        }
    }

    #[test]
    fn bad_plates_paths_and_stretches_are_refused() {
        let map = Map::new("Test");
        let ok = |text: &str| {
            let c: Command = serde_json::from_str(&format!(r#"{{ "type": "add", "objects": [{text}] }}"#)).unwrap();
            map.clone().apply(c).is_ok()
        };
        assert!(ok(r#"{ "kind": "text", "text": "Hi", "path": [[100, 100], [900, 300]], "own": { "plate": { "image": "nameplate" } } }"#));
        assert!(!ok(r#"{ "kind": "text", "text": "Hi", "path": [[100, 100]] }"#));
        assert!(!ok(r#"{ "kind": "text", "text": "Hi", "own": { "plate": { "image": "" } } }"#));
        assert!(!ok(r#"{ "kind": "text", "text": "Hi", "own": { "plate": { "ends": 0.9 } } }"#));
        assert!(ok(r#"{ "kind": "stamp", "image": "oak", "at": [500, 600], "size": 90, "stretch": 2 }"#));
        assert!(!ok(r#"{ "kind": "stamp", "image": "oak", "at": [500, 600], "size": 90, "stretch": 0 }"#));
        assert!(!ok(r#"{ "kind": "stamp", "image": "oak", "at": [500, 600], "size": 90, "fade": 2 }"#));
    }

    #[test]
    fn every_preset_is_valid_and_bad_coasts_are_not() {
        for (name, coast) in Coast::presets() {
            coast.check().unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        assert!(Coast { ripple_count: 9, ripple_gap: 100.0, ..Default::default() }.check().is_err());
        assert!(Coast { shallows: f32::NAN, ..Default::default() }.check().is_err());
        assert!(serde_json::from_str::<Coast>(r#"{"shalows": 3}"#).is_err(), "misspelt settings must be reported");
    }
}
