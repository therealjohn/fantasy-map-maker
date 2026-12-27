//! Everything that sits on top of the ground: stamps, lines, shapes, text and notes,
//! and the layers that hold them.

use crate::{Adjust, Command, Fill, Rect, geometry::Point, on_map, unit, within};
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};

/// Identifies an object or a layer in one map. 0 means "not given yet" or "none".
pub type Id = u64;

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

fn one() -> f32 {
    1.0
}

fn is_one(v: &f32) -> bool {
    *v == 1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Object {
    /// Leave out when adding, and the map gives it one.
    #[serde(default, skip_serializing_if = "is_default")]
    pub id: Id,
    #[serde(default, skip_serializing_if = "is_default")]
    pub name: String,
    /// The objects layer it is on. 0 is the first one.
    #[serde(default, skip_serializing_if = "is_default")]
    pub layer: Id,
    /// The group it belongs to, if any.
    #[serde(default, skip_serializing_if = "is_default")]
    pub group: Id,
    /// Higher draws in front. Shapes start at -20, lines at -10, stamps at 0 and text at 10.
    #[serde(default, skip_serializing_if = "is_default")]
    pub order: f32,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub locked: bool,
    #[serde(flatten)]
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Kind {
    Stamp(Stamp),
    Line(Line),
    Shape(Area),
    Text(Text),
    Note(Note),
    /// Holds the objects whose `group` is its id.
    Group,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Add,
}

/// A picture placed on the map.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stamp {
    pub image: String,
    /// The middle of the picture.
    pub at: Point,
    /// Its height, in map units.
    pub size: f32,
    /// Its width compared with the picture's own: 2 is twice as wide.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub stretch: f32,
    /// Degrees, clockwise.
    #[serde(default, skip_serializing_if = "is_default")]
    pub rotation: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub flip_x: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub flip_y: bool,
    /// Strength of the shadow it casts, 0 to 1.
    #[serde(default, skip_serializing_if = "is_default")]
    pub shadow: f32,
    /// 0 to 1.
    #[serde(default, skip_serializing_if = "is_default")]
    pub blur: f32,
    /// How much of its height melts into the map at the bottom, 0 to 1.
    #[serde(default, skip_serializing_if = "is_default")]
    pub fade: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub blend: Blend,
    /// Cuts it off at the coast.
    #[serde(default, skip_serializing_if = "is_default")]
    pub clip_to_land: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub adjust: Adjust,
}

impl Stamp {
    pub fn new(image: &str, at: Point, size: f32) -> Stamp {
        Stamp {
            image: image.into(), at, size, stretch: 1.0, rotation: 0.0, flip_x: false, flip_y: false, shadow: 0.0, blur: 0.0, fade: 0.0,
            blend: Blend::Normal, clip_to_land: false, adjust: Adjust::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
    /// A picture repeated along the line, such as a wall or footprints.
    Stamps,
}

/// A river, road, border or wall.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub points: Vec<Point>,
    /// Curves smoothly through the points instead of turning at each one.
    pub smooth: bool,
    pub closed: bool,
    pub style: LineStyle,
    pub width: f32,
    /// Width at the start and end, as a share of `width`. Rivers look right at about 0.2 and 1.
    pub taper: [f32; 2],
    pub fill: Fill,
    /// A border drawn along both sides.
    pub outline_width: f32,
    pub outline_color: [f32; 3],
    /// Length of dashes, or the space between dots or stamps, as a share of the width.
    pub dash: f32,
    pub gap: f32,
    /// The picture that `stamps` repeats.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub image: String,
    pub clip_to_land: bool,
}

impl Default for Line {
    fn default() -> Self {
        Line {
            points: vec![], smooth: true, closed: false, style: LineStyle::Solid, width: 24.0, taper: [1.0, 1.0],
            fill: Fill { color: Some([0.36, 0.25, 0.16]), ..Fill::default() },
            outline_width: 0.0, outline_color: [0.15, 0.1, 0.07], dash: 2.5, gap: 1.5, image: String::new(), clip_to_land: false,
        }
    }
}

/// A filled or outlined region, such as a kingdom or a lake.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Area {
    /// Outlines. One inside another is a hole.
    pub rings: Vec<Vec<Point>>,
    pub smooth: bool,
    pub fill: Fill,
    pub fill_opacity: f32,
    pub outline_width: f32,
    pub outline_color: [f32; 3],
    pub outline_style: LineStyle,
    pub clip_to_land: bool,
}

impl Default for Area {
    fn default() -> Self {
        Area {
            rings: vec![], smooth: false, fill: Fill { color: Some([0.65, 0.25, 0.2]), ..Fill::default() }, fill_opacity: 0.25,
            outline_width: 14.0, outline_color: [0.45, 0.13, 0.1], outline_style: LineStyle::Solid, clip_to_land: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

/// A picture behind a label. Its ends keep their shape, and the middle stretches to fit the words.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plate {
    /// The name of a stamp.
    pub image: String,
    /// Compared with the size of the letters.
    pub height: f32,
    /// Space between the words and each end, compared with the size of the letters.
    pub room: f32,
    /// How much of the picture at each end keeps its shape, as a share of its width.
    pub ends: f32,
    /// Strength of the shadow it casts, 0 to 1.
    pub shadow: f32,
    pub adjust: Adjust,
}

impl Default for Plate {
    fn default() -> Self {
        Plate { image: "nameplate".into(), height: 1.75, room: 0.25, ends: 0.12, shadow: 0.5, adjust: Adjust::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TextStyle {
    /// A font's name, or the path of a font file.
    pub font: String,
    pub bold: bool,
    pub italic: bool,
    /// Height of the letters, in map units.
    pub size: f32,
    pub color: [f32; 3],
    pub outline_width: f32,
    pub outline_color: [f32; 3],
    /// Strength of a soft shadow, 0 to 1.
    pub shadow: f32,
    /// Extra space between letters, as a share of the size.
    pub spacing: f32,
    pub line_height: f32,
    pub align: Align,
    pub capitals: bool,
    /// Small letters become smaller capitals.
    pub small_capitals: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plate: Option<Plate>,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            font: "Georgia".into(), bold: false, italic: false, size: 120.0, color: [0.13, 0.09, 0.06], outline_width: 10.0, outline_color: [0.96, 0.92, 0.82],
            shadow: 0.0, spacing: 0.0, line_height: 1.2, align: Align::Center, capitals: false, small_capitals: false, plate: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Text {
    pub text: String,
    pub at: Point,
    /// A label style. Changing the style changes every label that uses it.
    pub style: String,
    /// Settings of its own, used instead of the label style.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub own: Option<TextStyle>,
    /// Degrees, clockwise.
    pub rotation: f32,
    /// Bends the text along an arc: the angle it spans in degrees. Positive arches upwards.
    pub curve: f32,
    /// Points the text follows, curving smoothly, instead of `at`, `rotation` and `curve`. Empty for none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<Point>,
}

impl Text {
    /// The middle of the label, whether it follows a path or not.
    pub fn middle(&self) -> Point {
        Rect::around(&self.path, 0.0).map_or(self.at, |r| [0, 1].map(|i| (r.min[i] + r.max[i]) / 2.0))
    }
}

impl Default for Text {
    fn default() -> Self {
        Text { text: String::new(), at: [0.0; 2], style: "City".into(), own: None, rotation: 0.0, curve: 0.0, path: vec![] }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub title: String,
    pub body: String,
    pub at: Point,
    pub color: [f32; 3],
    /// One of `NOTE_ICONS`, or empty for a plain pin.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
}

/// The pictures a note's pin can have.
pub const NOTE_ICONS: [&str; 24] = [
    "star", "flag", "sword", "shield", "skull", "crown", "castle", "house", "tent", "campfire", "treasure", "key",
    "scroll", "book", "warning", "question", "eye", "heart", "person", "ship", "anchor", "mountain", "tree", "paw",
];

impl Default for Note {
    fn default() -> Self {
        Note { title: String::new(), body: String::new(), at: [0.0; 2], color: [0.88, 0.67, 0.33], icon: String::new() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridShape {
    #[default]
    Square,
    /// Hexagons with a point at the top.
    Hex,
    /// Hexagons with a flat top.
    HexFlat,
    Isometric,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Grid {
    pub shape: GridShape,
    /// Width of a cell, in map units.
    pub size: f32,
    pub offset: Point,
    pub width: f32,
    pub color: [f32; 3],
}

impl Default for Grid {
    fn default() -> Self {
        Grid { shape: GridShape::Square, size: 256.0, offset: [0.0; 2], width: 3.0, color: [0.1, 0.08, 0.06] }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "holds", rename_all = "snake_case")]
pub enum Holds {
    Objects,
    Grid(Grid),
    /// Changes the colors of everything beneath it.
    Filter { adjust: Adjust },
    /// Other layers, whose `folder` is its id.
    Folder,
}

/// A layer above the land.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UpperLayer {
    #[serde(default)]
    pub id: Id,
    pub name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub folder: Id,
    #[serde(default = "yes")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub locked: bool,
    #[serde(default = "one")]
    pub opacity: f32,
    #[serde(flatten)]
    pub holds: Holds,
}

fn yes() -> bool {
    true
}

pub const GRID_LAYER: Id = 1;
pub const OBJECTS_LAYER: Id = 2;

/// Where everything above the ground stands after every command so far.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub objects: BTreeMap<Id, Arc<Object>>,
    /// Bottom to top.
    pub layers: Arc<Vec<UpperLayer>>,
    /// Named regions, for finding places again.
    pub places: BTreeMap<String, Vec<Point>>,
    pub styles: BTreeMap<String, TextStyle>,
}

impl Default for Scene {
    fn default() -> Self {
        let layer = |id, name: &str, visible, opacity, holds| UpperLayer { id, name: name.into(), folder: 0, visible, locked: false, opacity, holds };
        let ink = [0.13, 0.09, 0.06];
        let cream = [0.96, 0.92, 0.82];
        let base = TextStyle::default;
        let styles = [
            ("Kingdom", TextStyle { size: 260.0, spacing: 0.25, capitals: true, outline_width: 16.0, ..base() }),
            ("Region", TextStyle { size: 170.0, spacing: 0.12, italic: true, outline_width: 12.0, ..base() }),
            ("City", TextStyle { size: 120.0, bold: true, ..base() }),
            ("Town", TextStyle { size: 90.0, outline_width: 8.0, ..base() }),
            ("Sea", TextStyle { size: 220.0, spacing: 0.2, italic: true, color: cream, outline_width: 0.0, outline_color: ink, shadow: 0.5, ..base() }),
            ("Nameplate", TextStyle {
                font: "Palatino Linotype".into(), size: 80.0, spacing: 0.03, small_capitals: true, color: [0.96, 0.96, 0.97], outline_width: 4.0, outline_color: [0.24, 0.25, 0.3],
                shadow: 0.4, plate: Some(Plate::default()), ..base()
            }),
            ("River", TextStyle { size: 75.0, italic: true, color: [0.12, 0.3, 0.42], outline_width: 6.0, ..base() }),
        ];
        Scene {
            objects: BTreeMap::new(),
            layers: Arc::new(vec![layer(GRID_LAYER, "Grid", false, 0.5, Holds::Grid(Grid::default())), layer(OBJECTS_LAYER, "Objects", true, 1.0, Holds::Objects)]),
            places: BTreeMap::new(),
            styles: styles.into_iter().map(|(n, s)| (n.to_owned(), s)).collect(),
        }
    }
}

fn line_check(width: f32) -> Result<(), String> {
    within("width", width, 0.0, 2000.0)
}

fn color_check(c: &[f32; 3]) -> Result<(), String> {
    c.iter().try_for_each(|v| unit("color", *v))
}

const MOST_POINTS: usize = 20_000;

fn points_check(points: &[Point], least: usize) -> Result<(), String> {
    if !(least..=MOST_POINTS).contains(&points.len()) {
        return Err(format!("this needs {least} to {MOST_POINTS} points, not {}", points.len()));
    }
    on_map(points)
}

impl TextStyle {
    pub fn check(&self) -> Result<(), String> {
        within("size", self.size, 4.0, 4096.0)?;
        within("outline_width", self.outline_width, 0.0, 400.0)?;
        within("spacing", self.spacing, -0.5, 5.0)?;
        within("line_height", self.line_height, 0.3, 5.0)?;
        unit("shadow", self.shadow)?;
        color_check(&self.color)?;
        color_check(&self.outline_color)?;
        let Some(p) = &self.plate else { return Ok(()) };
        if p.image.is_empty() {
            return Err("a plate needs the name of an image".into());
        }
        within("plate height", p.height, 0.5, 10.0)?;
        within("plate room", p.room, 0.0, 10.0)?;
        within("plate ends", p.ends, 0.0, 0.5)?;
        unit("plate shadow", p.shadow)?;
        p.adjust.check()
    }
}

impl Object {
    pub fn new(kind: Kind) -> Object {
        Object { id: 0, name: String::new(), layer: 0, group: 0, order: 0.0, opacity: 1.0, hidden: false, locked: false, kind }
    }

    pub fn check(&self) -> Result<(), String> {
        unit("opacity", self.opacity)?;
        within("order", self.order, -1e6, 1e6)?;
        match &self.kind {
            Kind::Stamp(s) => {
                on_map(&[s.at])?;
                within("size", s.size, 1.0, 16384.0)?;
                within("stretch", s.stretch, 0.05, 20.0)?;
                within("rotation", s.rotation, -360.0, 360.0)?;
                unit("shadow", s.shadow)?;
                unit("blur", s.blur)?;
                unit("fade", s.fade)?;
                if s.image.is_empty() {
                    return Err("a stamp needs the name of an image".into());
                }
                s.adjust.check()
            }
            Kind::Line(l) => {
                points_check(&l.points, 2)?;
                line_check(l.width)?;
                line_check(l.outline_width)?;
                l.taper.iter().try_for_each(|v| within("taper", *v, 0.0, 4.0))?;
                within("dash", l.dash, 0.05, 100.0)?;
                within("gap", l.gap, 0.0, 100.0)?;
                color_check(&l.outline_color)?;
                match l.style {
                    LineStyle::Stamps if l.image.is_empty() => Err("a line of stamps needs the name of an image".into()),
                    LineStyle::Stamps => Ok(()),
                    _ if l.fill.is_empty() => Err("a line needs a color or a texture".into()),
                    _ => l.fill.check(),
                }
            }
            Kind::Shape(a) => {
                if a.rings.is_empty() {
                    return Err("a shape needs at least one ring of points".into());
                }
                a.rings.iter().try_for_each(|r| points_check(r, 3))?;
                line_check(a.outline_width)?;
                unit("fill_opacity", a.fill_opacity)?;
                color_check(&a.outline_color)?;
                if a.fill.is_empty() { Ok(()) } else { a.fill.check() }
            }
            Kind::Text(t) => {
                on_map(&[t.at])?;
                within("rotation", t.rotation, -360.0, 360.0)?;
                within("curve", t.curve, -330.0, 330.0)?;
                if !t.path.is_empty() {
                    points_check(&t.path, 2)?;
                }
                if t.text.trim().is_empty() || t.text.len() > 2000 {
                    return Err("text must be 1 to 2,000 characters".into());
                }
                t.own.as_ref().map_or(Ok(()), TextStyle::check)
            }
            Kind::Note(n) => {
                on_map(&[n.at])?;
                if !n.icon.is_empty() && !NOTE_ICONS.contains(&n.icon.as_str()) {
                    return Err(format!("notes have no icon called \"{}\"; there are: {}", n.icon, NOTE_ICONS.join(", ")));
                }
                color_check(&n.color)
            }
            Kind::Group => Ok(()),
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            Kind::Stamp(_) => "stamp",
            Kind::Line(_) => "line",
            Kind::Shape(_) => "shape",
            Kind::Text(_) => "label",
            Kind::Note(_) => "note",
            Kind::Group => "group",
        }
    }

    /// Its name, or something that describes it.
    pub fn title(&self) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        match &self.kind {
            Kind::Stamp(s) => crate::title(&s.image),
            Kind::Line(l) if l.closed => "Closed line".into(),
            Kind::Line(_) => "Line".into(),
            Kind::Shape(_) => "Shape".into(),
            Kind::Text(t) => t.text.lines().next().unwrap_or_default().into(),
            Kind::Note(n) if n.title.is_empty() => "Note".into(),
            Kind::Note(n) => n.title.clone(),
            Kind::Group => "Group".into(),
        }
    }

    /// The images it draws with: stamps first, then ground textures.
    pub fn images(&self) -> (Option<&str>, Option<&str>) {
        match &self.kind {
            Kind::Stamp(s) => (Some(&s.image), None),
            Kind::Line(l) if l.style == LineStyle::Stamps => (Some(&l.image), None),
            Kind::Line(l) => (None, l.fill.uses()),
            Kind::Shape(a) => (None, a.fill.uses()),
            Kind::Text(t) => (t.own.as_ref().and_then(|s| s.plate.as_ref()).map(|p| p.image.as_str()), None),
            _ => (None, None),
        }
    }

    /// Where it draws within its layer: further back first.
    pub fn depth(&self) -> (f32, f32) {
        let base = match self.kind {
            Kind::Shape(_) => -20.0,
            Kind::Line(_) => -10.0,
            Kind::Stamp(_) | Kind::Group => 0.0,
            Kind::Text(_) => 10.0,
            Kind::Note(_) => 20.0,
        };
        // Stamps lower on the map stand in front of those further up.
        let foot = if let Kind::Stamp(s) = &self.kind { s.at[1] + s.size * 0.5 } else { 0.0 };
        (self.order + base, foot)
    }

    /// Changes every point, and sizes by `scale` and `turn` (degrees) to match.
    pub fn transform(&mut self, map: impl Fn(Point) -> Point, scale: f32, turn: f32) {
        let wrap = |r: f32| (r + 180.0).rem_euclid(360.0) - 180.0;
        match &mut self.kind {
            Kind::Stamp(s) => {
                s.at = map(s.at);
                s.size = (s.size * scale).clamp(1.0, 16384.0);
                if turn != 0.0 {
                    s.rotation = wrap(s.rotation + turn);
                }
            }
            Kind::Line(l) => {
                l.points.iter_mut().for_each(|p| *p = map(*p));
                l.width = (l.width * scale).min(2000.0);
                l.outline_width = (l.outline_width * scale).min(2000.0);
            }
            Kind::Shape(a) => a.rings.iter_mut().flatten().for_each(|p| *p = map(*p)),
            Kind::Text(t) => {
                t.at = map(t.at);
                t.path.iter_mut().for_each(|p| *p = map(*p));
                if turn != 0.0 {
                    t.rotation = wrap(t.rotation + turn);
                }
                // A label that is resized by hand stops following its style's size.
                if scale != 1.0 && let Some(own) = &mut t.own {
                    own.size = (own.size * scale).clamp(4.0, 4096.0);
                    own.outline_width = (own.outline_width * scale).min(400.0);
                }
            }
            Kind::Note(n) => n.at = map(n.at),
            Kind::Group => {}
        }
    }

    /// The points that define where it is.
    pub fn points(&self) -> Vec<Point> {
        match &self.kind {
            Kind::Stamp(s) => vec![s.at],
            Kind::Line(l) => l.points.clone(),
            Kind::Shape(a) => a.rings.concat(),
            Kind::Text(t) if !t.path.is_empty() => t.path.clone(),
            Kind::Text(t) => vec![t.at],
            Kind::Note(n) => vec![n.at],
            Kind::Group => vec![],
        }
    }
}

impl Scene {
    /// The layer an object is on, even if the one it names is gone.
    pub fn layer_of(&self, o: &Object) -> Id {
        let holds_objects = |l: &&UpperLayer| l.holds == Holds::Objects;
        let mut found = self.layers.iter().filter(holds_objects);
        found.clone().find(|l| l.id == o.layer).or_else(|| found.next()).map_or(0, |l| l.id)
    }

    pub fn layer(&self, id: Id) -> Option<&UpperLayer> {
        self.layers.iter().find(|l| l.id == id)
    }

    /// Whether a layer shows, how opaque it is and whether it is locked, counting the folder it is in.
    pub fn layer_state(&self, l: &UpperLayer) -> (bool, f32, bool) {
        match self.layer(l.folder).filter(|f| f.holds == Holds::Folder) {
            Some(f) => (l.visible && f.visible, l.opacity * f.opacity, l.locked || f.locked),
            None => (l.visible, l.opacity, l.locked),
        }
    }

    /// The same for an object: its own settings, its group's and its layer's.
    pub fn state(&self, o: &Object) -> (bool, f32, bool) {
        let (shown, opacity, locked) = self.layer(self.layer_of(o)).map_or((true, 1.0, false), |l| self.layer_state(l));
        let mut state = (shown && !o.hidden, opacity * o.opacity, locked || o.locked);
        if o.group != 0 && let Some(g) = self.objects.get(&o.group) {
            state = (state.0 && !g.hidden, state.1 * g.opacity, state.2 || g.locked);
        }
        state
    }

    /// The map's own grid, or a plain one.
    pub fn grid(&self) -> Grid {
        self.layers.iter().rev().find_map(|l| if let Holds::Grid(g) = &l.holds { Some(*g) } else { None }).unwrap_or_default()
    }

    pub fn members(&self, group: Id) -> impl Iterator<Item = &Arc<Object>> {
        self.objects.values().filter(move |o| group != 0 && o.group == group)
    }

    /// The label's look, from its own settings or its style.
    pub fn text_style<'a>(&'a self, t: &'a Text) -> std::borrow::Cow<'a, TextStyle> {
        use std::borrow::Cow::{Borrowed, Owned};
        t.own.as_ref().or_else(|| self.styles.get(&t.style)).map_or_else(|| Owned(TextStyle::default()), Borrowed)
    }

    /// Every stamp image and ground texture its objects use.
    pub fn images(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        let (mut stamps, mut textures) = (BTreeSet::new(), BTreeSet::new());
        for o in self.objects.values() {
            let (s, t) = o.images();
            stamps.extend(s.map(str::to_owned));
            textures.extend(t.map(str::to_owned));
            // The style may bring a plate too.
            if let Kind::Text(t) = &o.kind && let Some(p) = &self.text_style(t).plate {
                stamps.insert(p.image.clone());
            }
        }
        (stamps, textures)
    }

    /// Follows one command. Fails, changing nothing, if it names an object that isn't there.
    pub fn apply(&mut self, c: &Command) -> Result<(), String> {
        match c {
            Command::Add { objects } => {
                if let Some(o) = objects.iter().find(|o| self.objects.contains_key(&o.id)) {
                    return Err(format!("there is already an object {}", o.id));
                }
                self.objects.extend(objects.iter().map(|o| (o.id, o.clone())));
            }
            Command::Replace { objects } => {
                if let Some(o) = objects.iter().find(|o| !self.objects.contains_key(&o.id)) {
                    return Err(format!("there is no object {}", o.id));
                }
                self.objects.extend(objects.iter().map(|o| (o.id, o.clone())));
            }
            Command::Remove { ids } => {
                if let Some(id) = ids.iter().find(|id| !self.objects.contains_key(id)) {
                    return Err(format!("there is no object {id}"));
                }
                let gone: BTreeSet<Id> = ids.iter().copied().collect();
                self.objects.retain(|id, o| !gone.contains(id) && !(o.group != 0 && gone.contains(&o.group)));
            }
            Command::Layers { layers } => self.layers = layers.clone(),
            Command::Place { name, outline } => {
                if outline.is_empty() {
                    self.places.remove(name).ok_or_else(|| format!("there is no place called \"{name}\""))?;
                } else {
                    self.places.insert(name.clone(), outline.clone());
                }
            }
            Command::LabelStyle { name, style } => {
                self.styles.insert(name.clone(), style.clone());
            }
            _ => {}
        }
        Ok(())
    }

    /// The area around some places or objects by their points alone, ignoring how big they draw.
    pub fn around<'a>(objects: impl IntoIterator<Item = &'a Object>) -> Option<Rect> {
        Rect::around(&objects.into_iter().flat_map(Object::points).collect::<Vec<_>>(), 0.0)
    }
}

pub fn check_layers(layers: &[UpperLayer]) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    for l in layers {
        if l.id == 0 || !ids.insert(l.id) {
            return Err(format!("every layer needs its own id, but {} is missing or repeated", l.id));
        }
        unit("opacity", l.opacity)?;
        match &l.holds {
            Holds::Grid(g) => {
                within("size", g.size, 8.0, 8192.0)?;
                within("width", g.width, 0.1, 200.0)?;
                on_map(&[g.offset])?;
                color_check(&g.color)?;
            }
            Holds::Filter { adjust } => adjust.check()?,
            Holds::Objects | Holds::Folder => {}
        }
    }
    let folders: BTreeSet<Id> = layers.iter().filter(|l| l.holds == Holds::Folder).map(|l| l.id).collect();
    if layers.iter().any(|l| l.folder != 0 && (l.holds == Holds::Folder || !folders.contains(&l.folder))) {
        return Err("a layer's folder must be the id of a folder, and folders can't be inside folders".into());
    }
    if layers.iter().any(|l| l.holds == Holds::Objects) { Ok(()) } else { Err("a map needs at least one layer for objects".into()) }
}

impl Line {
    /// The path it draws, with curves made of short straight pieces.
    pub fn path(&self) -> Vec<Point> {
        if self.smooth { crate::geometry::smooth(&self.points, self.closed) } else { self.points.clone() }
    }
}

impl Area {
    pub fn paths(&self) -> Vec<Vec<Point>> {
        self.rings.iter().map(|r| if self.smooth { crate::geometry::smooth(r, true) } else { r.clone() }).collect()
    }
}

impl Grid {
    /// The nearest corner or middle of a cell.
    pub fn snap(&self, p: Point) -> Point {
        let outline = self.cell(p).1;
        let middle = [0, 1].map(|i| outline.iter().map(|p| p[i]).sum::<f32>() / outline.len() as f32);
        let far = |q: &Point| crate::geometry::distance(*q, p);
        outline.iter().copied().fold(middle, |best, q| if far(&q) < far(&best) { q } else { best })
    }

    /// The number and outline of the cell around a point.
    pub fn cell(&self, p: Point) -> ((i32, i32), Vec<Point>) {
        let q = [(p[0] - self.offset[0]) / self.size, (p[1] - self.offset[1]) / self.size];
        let (id, points) = match self.shape {
            GridShape::Square => {
                let c = q.map(f32::floor);
                (c, vec![c, [c[0] + 1.0, c[1]], [c[0] + 1.0, c[1] + 1.0], [c[0], c[1] + 1.0]])
            }
            GridShape::Hex => hexagon(q),
            GridShape::HexFlat => {
                let (id, points) = hexagon([q[1], q[0]]);
                (id, points.into_iter().map(|p| [p[1], p[0]]).collect())
            }
            GridShape::Isometric => {
                let c = [(q[0] / 2.0 + q[1]).floor(), (q[0] / 2.0 - q[1]).floor()];
                let at = |u: f32, v: f32| [u + v, (u - v) / 2.0];
                (c, vec![at(c[0], c[1]), at(c[0] + 1.0, c[1]), at(c[0] + 1.0, c[1] + 1.0), at(c[0], c[1] + 1.0)])
            }
        };
        let place = |p: Point| [p[0] * self.size + self.offset[0], p[1] * self.size + self.offset[1]];
        ((id[0] as i32, id[1] as i32), points.into_iter().map(place).collect())
    }
}

/// The hexagon around q, for hexagons 1 wide with a point at the top, and its column and row.
fn hexagon(q: Point) -> (Point, Vec<Point>) {
    let tall = 3f32.sqrt();
    let near = |shift: f32| [(q[0] - shift).round() + shift, ((q[1] / tall - shift).round() + shift) * tall];
    let (a, b) = (near(0.0), near(0.5));
    let c = if crate::geometry::distance(a, q) <= crate::geometry::distance(b, q) { a } else { b };
    let (side, tip) = (tall / 6.0, tall / 3.0);
    let points = [[0.0, -tip], [0.5, -side], [0.5, side], [0.0, tip], [-0.5, side], [-0.5, -side]];
    ([(c[0] * 2.0).round(), (c[1] / tall * 2.0).round()], points.map(|p| [c[0] + p[0], c[1] + p[1]]).to_vec())
}

#[cfg(test)]
mod grid_tests {
    use super::*;

    #[test]
    fn every_point_is_inside_its_own_cell() {
        for shape in [GridShape::Square, GridShape::Hex, GridShape::HexFlat, GridShape::Isometric] {
            let g = Grid { shape, size: 100.0, offset: [13.0, 27.0], ..Grid::default() };
            for i in 0..500 {
                let p = [(i * 37 % 1009) as f32 + 0.31, (i * 53 % 997) as f32 + 0.17];
                let (id, outline) = g.cell(p);
                assert!(crate::geometry::inside(p, &outline), "{shape:?} {p:?}");
                let middle = [outline.iter().map(|p| p[0]).sum::<f32>() / outline.len() as f32, outline.iter().map(|p| p[1]).sum::<f32>() / outline.len() as f32];
                assert_eq!(g.cell(middle).0, id);
                let near = |a: Point, b: Point| crate::geometry::distance(a, b) < 0.01;
                assert!(near(g.snap(middle), middle) && outline.iter().all(|c| near(g.snap(*c), *c)), "{shape:?} {p:?}");
            }
        }
    }
}
