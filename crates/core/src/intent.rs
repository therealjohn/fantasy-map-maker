//! Requests that say what is wanted, such as "scatter pines in this region". Each one is worked
//! out into ordinary commands, so every result can still be edited by hand.

use crate::{Command, Map, Rect, StepInfo, demo::Rng, geometry::{self, Point, distance}, land::Land, Fill, objects::{Id, Kind, Line, LineStyle, Object, Scene, Stamp}, scatter::Scatter};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

/// A region: the name of a place, or a shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Where {
    Place(String),
    Outline(Vec<Point>),
    Circle { center: Point, radius: f32 },
    /// x, y, width and height.
    Box { rect: [f32; 4] },
}

/// A point: coordinates, or the name of a place or object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Spot {
    At(Point),
    Named(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum On {
    #[default]
    Land,
    Water,
    Anywhere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteKind {
    River,
    Road,
    Trail,
    Border,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Intent {
    /// Spreads stamps over an area as one group.
    Scatter {
        images: Vec<String>,
        area: Where,
        #[serde(default)]
        name: String,
        /// Least distance between stamps. Left out, it follows their size.
        #[serde(default)]
        spacing: Option<f32>,
        #[serde(default = "usual_size")]
        size: [f32; 2],
        #[serde(default)]
        turn: f32,
        #[serde(default = "yes")]
        flip: bool,
        #[serde(default)]
        on: On,
        /// Room to leave around lines and other stamps.
        #[serde(default = "usual_clear")]
        clear: f32,
        #[serde(default)]
        shadow: f32,
        #[serde(default)]
        layer: Id,
        #[serde(default)]
        seed: u64,
    },
    /// A winding river, road, trail or border.
    Route {
        kind: RouteKind,
        from: Spot,
        to: Spot,
        #[serde(default)]
        via: Vec<Spot>,
        #[serde(default)]
        name: String,
        #[serde(default)]
        width: Option<f32>,
        /// 0 is straight, 1 winds a lot.
        #[serde(default)]
        bends: Option<f32>,
        #[serde(default)]
        layer: Id,
        #[serde(default)]
        seed: u64,
    },
    /// Changes some settings of objects, leaving the rest alone.
    Change {
        #[serde(flatten)]
        which: Which,
        set: serde_json::Map<String, Value>,
    },
    /// Moves, resizes or turns objects around their middle.
    Move {
        #[serde(flatten)]
        which: Which,
        #[serde(default)]
        by: Point,
        #[serde(default = "one")]
        scale: f32,
        #[serde(default)]
        turn: f32,
    },
    Delete {
        #[serde(flatten)]
        which: Which,
    },
    /// Makes up landmasses. Paint and objects are kept.
    GenerateLand {
        #[serde(default = "yes")]
        replace: bool,
        #[serde(default)]
        settings: crate::generate::Land,
        /// Covers the new land too, with these settings.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nature: Option<crate::nature::Nature>,
    },
    /// Covers land with mountains, forests and rivers.
    GenerateNature {
        /// Only here. Left out, all land.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        area: Option<Where>,
        #[serde(default)]
        settings: crate::nature::Nature,
    },
    /// Lines objects up with each other or the grid, or spaces them out evenly.
    Align {
        #[serde(flatten)]
        which: Which,
        how: crate::align::Align,
    },
    /// Joins shapes into the first one, cuts the rest out of it, or keeps only where they overlap.
    Combine {
        #[serde(flatten)]
        which: Which,
        how: geometry::Combine,
    },
}

/// Objects by id or by name. Naming a group means everything in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Which {
    pub ids: Vec<Id>,
    pub names: Vec<String>,
}

fn usual_size() -> [f32; 2] {
    [90.0, 120.0]
}
fn usual_clear() -> f32 {
    20.0
}
fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.0
}

const KINDS: [&str; 9] = ["scatter", "route", "change", "move", "delete", "combine", "generate_land", "generate_nature", "align"];

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Plain(Command),
    Intent(Intent),
}

impl Request {
    /// `size` is the map's, for points given as percentages.
    pub fn read(mut v: Value, size: [f32; 2]) -> Result<Request, String> {
        percentages(&mut v, size);
        smooth_strokes(&mut v);
        let kind = v.get("type").and_then(Value::as_str).ok_or("it needs a \"type\"")?.to_owned();
        let request = if KINDS.contains(&kind.as_str()) { strict(v).map(Request::Intent) } else { strict(v).map(Request::Plain) };
        request.map_err(|e| format!("{kind}: {e}"))
    }

    /// Reads a JSON list, a single request, or one request per line.
    pub fn read_all(text: &str, size: [f32; 2]) -> Result<Vec<Request>, String> {
        let mut values = vec![];
        for v in serde_json::Deserializer::from_str(text.trim_start_matches('\u{feff}')).into_iter::<Value>() {
            match v.map_err(|e| format!("not valid JSON: {e}"))? {
                Value::Array(list) => values.extend(list),
                v => values.push(v),
            }
        }
        values.into_iter().enumerate().map(|(i, v)| Request::read(v, size).map_err(|e| format!("command {}: {e}", i + 1))).collect()
    }
}

/// Reads a value, and refuses settings that would be ignored, such as misspelled ones.
/// Saved maps are read without this, so a map from a newer version still opens.
fn strict<T: Serialize + for<'a> Deserialize<'a>>(v: Value) -> Result<T, String> {
    let read = |v: &Value| T::deserialize(v).map_err(|e| e.to_string());
    let made = read(&v)?;
    let kept = serde_json::to_value(&made).map_err(|e| e.to_string())?;
    let mut missing = vec![];
    dropped(&v, &kept, String::new(), &mut missing);
    for path in missing {
        // Settings left at their usual value aren't kept either. Only a setting that is
        // really read will object to nonsense.
        let mut nonsense = v.clone();
        *nonsense.pointer_mut(&path).expect("the path came from this value") = serde_json::json!({ "\u{1}": [] });
        if read(&nonsense).is_ok() {
            let (inside, name) = path.rsplit_once('/').unwrap_or(("", &path));
            let known = kept.pointer(inside).and_then(Value::as_object).map(|o| o.keys().map(String::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            let place = inside.trim_start_matches('/').replace('/', ".");
            let place = if place.is_empty() { String::new() } else { format!(" in {place}") };
            return Err(format!("there is no setting called \"{name}\"{place}; settings here include {known}"));
        }
    }
    Ok(made)
}

/// Finds everything in `given` that is not in `kept`.
fn dropped(given: &Value, kept: &Value, path: String, out: &mut Vec<String>) {
    match (given, kept) {
        (Value::Object(g), Value::Object(k)) => {
            for (name, v) in g {
                let path = format!("{path}/{}", name.replace('~', "~0").replace('/', "~1"));
                match k.get(name) {
                    Some(k) => dropped(v, k, path, out),
                    None => out.push(path),
                }
            }
        }
        (Value::Array(g), Value::Array(k)) => g.iter().zip(k).enumerate().for_each(|(i, (g, k))| dropped(g, k, format!("{path}/{i}"), out)),
        _ => {}
    }
}

/// Turns percentages of the map in points and boxes, such as ["50%", "25%"], into map units.
fn percentages(v: &mut Value, size: [f32; 2]) {
    match v {
        Value::Array(list) => {
            let share = |v: &Value| v.as_str()?.strip_suffix('%')?.trim().parse::<f32>().ok();
            if [2, 4].contains(&list.len()) && list.iter().all(|v| v.is_number() || share(v).is_some()) {
                for (i, v) in list.iter_mut().enumerate() {
                    if let Some(s) = share(v) {
                        *v = (s / 100.0 * size[i % 2]).into();
                    }
                }
            } else {
                list.iter_mut().for_each(|v| percentages(v, size));
            }
        }
        Value::Object(o) => o.values_mut().for_each(|v| percentages(v, size)),
        _ => {}
    }
}

/// `"smooth": true` in a stroke turns its points into a curve through them.
fn smooth_strokes(v: &mut Value) {
    let Some(stroke) = v.get_mut("stroke").and_then(Value::as_object_mut) else { return };
    if stroke.get("smooth").is_none_or(|s| !s.is_boolean()) || stroke.contains_key("pressure") {
        return; // anything else is reported as a mistake
    }
    if stroke.remove("smooth") == Some(Value::Bool(true))
        && let Some(Ok(points)) = stroke.get("points").map(Vec::<Point>::deserialize)
    {
        stroke["points"] = geometry::smooth(&points, false).into_iter().map(|p| Value::from(p.to_vec())).collect();
    }
}

/// Works requests out into plain commands, each one seeing the result of those before it.
pub fn expand(map: &Map, requests: Vec<Request>) -> Result<Vec<Command>, String> {
    let from = map.commands().len();
    let mut work = map.clone();
    for (i, r) in requests.into_iter().enumerate() {
        let commands = match r {
            Request::Plain(c) => Ok(vec![c]),
            Request::Intent(intent) => intent.commands(&work),
        };
        commands.and_then(|c| work.apply_step(c, StepInfo::default())).map_err(|e| format!("command {}: {e}", i + 1))?;
    }
    Ok(work.commands()[from..].to_vec())
}

impl Map {
    pub fn outline_of(&self, w: &Where) -> Result<Vec<Point>, String> {
        let points = match w {
            Where::Place(name) => {
                let places = &self.scene().places;
                let found = places.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|p| p.1.clone());
                return found.ok_or_else(|| {
                    let names: Vec<_> = places.keys().map(String::as_str).collect();
                    format!("no place is called \"{name}\"; there are: {}", if names.is_empty() { "none yet".into() } else { names.join(", ") })
                });
            }
            Where::Outline(points) => points.clone(),
            Where::Circle { center: c, radius: r } => crate::Shape::ellipse([c[0] - r, c[1] - r], [c[0] + r, c[1] + r]),
            Where::Box { rect: [x, y, w, h] } => crate::Shape::rectangle([*x, *y], [x + w, y + h]),
        };
        if points.len() < 3 {
            return Err("an area needs at least 3 points".into());
        }
        crate::on_map(&points)?;
        Ok(points)
    }

    pub fn find_spot(&self, s: &Spot) -> Result<Point, String> {
        let name = match s {
            Spot::At(p) => return crate::on_map(&[*p]).map(|_| *p),
            Spot::Named(n) => n,
        };
        if let Some((_, outline)) = self.scene().places.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Ok(middle(outline));
        }
        let o = self.scene().objects.values().find(|o| o.kind != Kind::Group && o.title().eq_ignore_ascii_case(name));
        o.map(|o| middle(&o.points())).ok_or_else(|| format!("nothing on the map is called \"{name}\""))
    }

    /// The objects meant, with groups replaced by what they hold.
    pub fn find_objects(&self, w: &Which) -> Result<Vec<Arc<Object>>, String> {
        let scene = self.scene();
        let mut found: Vec<Arc<Object>> = vec![];
        for id in &w.ids {
            found.push(scene.objects.get(id).ok_or_else(|| format!("there is no object {id}"))?.clone());
        }
        for name in &w.names {
            let before = found.len();
            found.extend(scene.objects.values().filter(|o| o.title().eq_ignore_ascii_case(name)).cloned());
            if found.len() == before {
                return Err(format!("no object is called \"{name}\""));
            }
        }
        if found.is_empty() {
            return Err("give the \"ids\" or \"names\" of the objects".into());
        }
        let mut out: Vec<Arc<Object>> = vec![];
        for o in found {
            if o.kind == Kind::Group {
                out.extend(scene.members(o.id).cloned());
            }
            out.push(o);
        }
        out.sort_by_key(|o| o.id);
        out.dedup_by_key(|o| o.id);
        Ok(out)
    }
}

fn middle(points: &[Point]) -> Point {
    Rect::around(points, 0.0).map_or([0.0; 2], |r| [(r.min[0] + r.max[0]) / 2.0, (r.min[1] + r.max[1]) / 2.0])
}

impl Intent {
    fn commands(self, map: &Map) -> Result<Vec<Command>, String> {
        match self {
            Intent::Scatter { images, area, name, spacing, size, turn, flip, on, clear, shadow, layer, seed } => {
                if images.is_empty() {
                    return Err("scatter needs at least one image".into());
                }
                let outline = map.outline_of(&area)?;
                let size = [size[0].min(size[1]), size[0].max(size[1])];
                let s = Scatter { images, spacing: spacing.unwrap_or((size[0] + size[1]) * 0.36), size, turn, flip, seed };
                let base = Object { layer, ..Object::new(Kind::Stamp(Stamp { shadow, ..Stamp::new(&s.images[0], [0.0; 2], size[0]) })) };
                base.check()?;
                let points = spread(map, &s, &outline, on, clear);
                if points.is_empty() {
                    return Err(format!("there is no room for any stamps there; {}", if on == On::Land { "is the area on land?" } else { "try a smaller spacing" }));
                }
                let stamps = s.stamps(&points, &base);
                let name = if name.is_empty() { crate::title(&s.images[0]) } else { name };
                Ok(vec![Command::Add { objects: group(map, &name, layer, stamps) }])
            }
            Intent::Route { kind, from, to, via, name, width, bends, layer, seed } => {
                let mut stops = vec![map.find_spot(&from)?];
                for s in via.iter().chain([&to]) {
                    stops.push(map.find_spot(s)?);
                }
                let (bends, width) = match kind {
                    RouteKind::River => (bends.unwrap_or(0.5), width.unwrap_or(34.0)),
                    RouteKind::Road => (bends.unwrap_or(0.25), width.unwrap_or(16.0)),
                    RouteKind::Trail => (bends.unwrap_or(0.4), width.unwrap_or(10.0)),
                    RouteKind::Border => (bends.unwrap_or(0.35), width.unwrap_or(14.0)),
                };
                let line = Line { points: wind(&stops, bends, seed), width, ..kind.line() };
                Ok(vec![Command::Add { objects: vec![Arc::new(Object { name, layer, ..Object::new(Kind::Line(line)) })] }])
            }
            Intent::Change { which, set } => {
                let objects = map.find_objects(&which)?;
                // Settings of the pictures themselves don't apply to the group that holds them.
                let many = objects.len() > 1;
                let mut changed = vec![];
                for o in objects.iter().filter(|o| !many || o.kind != Kind::Group) {
                    let mut v = serde_json::to_value(&**o).map_err(|e| e.to_string())?;
                    merge(&mut v, &Value::Object(set.clone()));
                    v["id"] = o.id.into();
                    let next: Object = serde_json::from_value(v.clone()).map_err(|e| format!("object {}: {e}", o.id))?;
                    let kept = serde_json::to_value(&next).map_err(|e| e.to_string())?;
                    if let Some(k) = set.keys().find(|k| kept.get(k.as_str()).is_none() && !is_known(&next, k)) {
                        return Err(format!("a {} has no setting called \"{k}\"", o.kind_name()));
                    }
                    changed.push(Arc::new(next));
                }
                Ok(vec![Command::Replace { objects: changed }])
            }
            Intent::Move { which, by, scale, turn } => {
                let objects = map.find_objects(&which)?;
                crate::within("scale", scale, 0.01, 100.0)?;
                let about = middle(&objects.iter().flat_map(|o| o.points()).collect::<Vec<_>>());
                Ok(vec![Command::Replace { objects: moved(map.scene(), &objects, about, by, scale, turn) }])
            }
            Intent::Delete { which } => {
                let objects = map.find_objects(&which)?;
                Ok(vec![Command::Remove { ids: objects.iter().map(|o| o.id).collect() }])
            }
            Intent::GenerateLand { replace, settings, nature } => {
                let mut commands = settings.commands(map.size(), replace)?;
                if let Some(nature) = nature {
                    let mut work = map.clone();
                    work.apply_step(commands.clone(), StepInfo::default())?;
                    commands.extend(nature.commands(&work, None)?);
                }
                Ok(commands)
            }
            Intent::GenerateNature { area, settings } => {
                let outline = area.map(|a| map.outline_of(&a)).transpose()?;
                settings.commands(map, outline.as_deref())
            }
            Intent::Align { which, how } => {
                let scene = map.scene();
                let objects = crate::align::align(&map.find_objects(&which)?, how, &scene.grid(), |o| crate::align::rough_area(scene, o))?;
                if objects.is_empty() { Err("they are lined up already".into()) } else { Ok(vec![Command::Replace { objects }]) }
            }
            Intent::Combine { which, how } => combine(&map.find_objects(&which)?, how),
        }
    }
}

/// True if a setting exists but was left out because it has its usual value.
fn is_known(o: &Object, key: &str) -> bool {
    const COMMON: [&str; 7] = ["name", "layer", "group", "order", "opacity", "hidden", "locked"];
    let own: &[&str] = match &o.kind {
        Kind::Stamp(_) => &["stretch", "rotation", "flip_x", "flip_y", "shadow", "blur", "fade", "blend", "clip_to_land", "adjust"],
        Kind::Line(_) => &["image"],
        Kind::Text(_) => &["own", "path"],
        Kind::Note(_) => &["icon"],
        _ => &[],
    };
    COMMON.contains(&key) || own.contains(&key)
}

/// Copies settings over, going into nested ones. Null puts a setting back to normal.
pub fn merge(to: &mut Value, from: &Value) {
    match (to, from) {
        (Value::Object(to), Value::Object(from)) => {
            for (k, v) in from {
                if v.is_null() {
                    to.remove(k);
                } else {
                    merge(to.entry(k.clone()).or_insert(Value::Null), v);
                }
            }
        }
        (to, from) => *to = from.clone(),
    }
}

/// Copies of objects, moved, resized and turned around a point.
pub fn moved(scene: &Scene, objects: &[Arc<Object>], about: Point, by: Point, scale: f32, turn: f32) -> Vec<Arc<Object>> {
    objects.iter().map(|o| {
        let mut o = (**o).clone();
        // A label resized by hand stops following its style.
        if scale != 1.0 && let Kind::Text(t) = &mut o.kind && t.own.is_none() {
            t.own = Some(scene.text_style(t).into_owned());
        }
        o.transform(|p| {
            let q = geometry::turn([(p[0] - about[0]) * scale, (p[1] - about[1]) * scale], turn);
            [about[0] + q[0] + by[0], about[1] + q[1] + by[1]]
        }, scale, turn);
        Arc::new(o)
    }).collect()
}

/// Combines shapes into the first of them and removes the rest.
pub fn combine(objects: &[Arc<Object>], how: geometry::Combine) -> Result<Vec<Command>, String> {
    let shapes: Vec<_> = objects.iter().filter_map(|o| if let Kind::Shape(a) = &o.kind { Some((o, a)) } else { None }).collect();
    let [(first, area), rest @ ..] = &shapes[..] else { return Err("choose at least two shapes".into()) };
    if rest.is_empty() {
        return Err("choose at least two shapes".into());
    }
    let rings = rest.iter().fold(area.paths(), |rings, (_, a)| geometry::combine(&rings, &a.paths(), how));
    let rings: Vec<_> = rings.into_iter().map(|r| geometry::simplify(&r, 1.0)).filter(|r| r.len() >= 3).collect();
    if rings.is_empty() {
        return Err("nothing would be left of the shape".into());
    }
    let next = Object { kind: Kind::Shape(crate::objects::Area { rings, smooth: false, ..(*area).clone() }), ..(***first).clone() };
    Ok(vec![Command::Replace { objects: vec![Arc::new(next)] }, Command::Remove { ids: rest.iter().map(|(o, _)| o.id).collect() }])
}

/// Puts objects in a new group, unless there is only one.
pub fn group(map: &Map, name: &str, layer: Id, mut objects: Vec<Object>) -> Vec<Arc<Object>> {
    if objects.len() > 1 {
        let id = map.next_id();
        objects.iter_mut().for_each(|o| o.group = id);
        objects.insert(0, Object { id, name: name.into(), layer, ..Object::new(Kind::Group) });
    }
    objects.into_iter().map(Arc::new).collect()
}

/// Where scattered stamps go inside an outline.
pub fn spread(map: &Map, s: &Scatter, outline: &[Point], on: On, clear: f32) -> Vec<Point> {
    spread_more(map, s, outline, on, clear, vec![])
}

/// The same, also keeping away from points that aren't on the map yet.
pub fn spread_more(map: &Map, s: &Scatter, outline: &[Point], on: On, clear: f32, mut taken: Vec<Point>) -> Vec<Point> {
    let Some(area) = Rect::around(outline, 0.0) else { return vec![] };
    let area = Rect { min: area.min.map(|v| v.max(0.0)), max: [0, 1].map(|i| area.max[i].min(map.size()[i])) };
    if area.max[0] <= area.min[0] || area.max[1] <= area.min[1] {
        return vec![];
    }
    let land = Land::of(map);
    // What must be kept clear: a path and how wide it is.
    let mut paths: Vec<(Vec<Point>, f32, Rect)> = vec![];
    for o in map.scene().objects.values() {
        let (path, half) = match &o.kind {
            Kind::Line(l) => (l.path(), l.width * 0.5),
            // Small stamps only need the usual spacing. Large ones, such as towns, need room.
            Kind::Stamp(t) if t.size <= s.size[1] * 1.5 => {
                taken.push(t.at);
                continue;
            }
            Kind::Stamp(t) => (vec![t.at], t.size * 0.45),
            _ => continue,
        };
        let by = half + clear + s.size[0] * 0.25;
        if let Some(r) = Rect::around(&path, by).filter(|r| r.overlaps(&area)) {
            paths.push((path, by, r));
        }
    }
    s.points(area, &taken, |p| {
        let foot = [p[0], p[1] + s.size[0] * 0.35];
        geometry::inside(p, outline)
            && match on {
                On::Land => land.contains(p) && land.contains(foot),
                On::Water => !land.contains(p) && !land.contains(foot),
                On::Anywhere => true,
            }
            && !paths.iter().any(|(path, by, r)| r.overlaps(&Rect { min: p, max: p }) && geometry::distance_to_path(p, path) < *by)
    })
}

/// A path through some points that winds from side to side.
pub fn wind(stops: &[Point], bends: f32, seed: u64) -> Vec<Point> {
    let mut rng = Rng::new(seed.wrapping_add(77));
    let mut path = stops.to_vec();
    // Pushing the middle of every piece sideways, again and again, looks like a natural course.
    let mut push = 0.42 * bends.clamp(0.0, 1.5);
    while bends > 0.0 && path.len() < 2000 && path.windows(2).any(|w| distance(w[0], w[1]) > 150.0) {
        let mut next = vec![path[0]];
        for w in path.windows(2) {
            let (a, b) = (w[0], w[1]);
            if distance(a, b) > 90.0 {
                let k = rng.range(0.35, 1.0) * if rng.unit() < 0.5 { -push } else { push };
                next.push([(a[0] + b[0]) / 2.0 - (b[1] - a[1]) * k, (a[1] + b[1]) / 2.0 + (b[0] - a[0]) * k]);
            }
            next.push(b);
        }
        path = next;
        push *= 0.82;
    }
    path
}

impl RouteKind {
    /// How this kind of line usually looks.
    pub fn line(self) -> Line {
        let color = |c: [f32; 3]| Fill { color: Some(c), ..Fill::default() };
        match self {
            RouteKind::River => Line { width: 34.0, taper: [0.2, 1.0], fill: color([0.27, 0.5, 0.58]), outline_width: 5.0, outline_color: [0.13, 0.27, 0.32], ..Line::default() },
            RouteKind::Road => Line { width: 16.0, fill: color([0.72, 0.58, 0.4]), outline_width: 4.0, outline_color: [0.32, 0.22, 0.14], ..Line::default() },
            RouteKind::Trail => Line { width: 10.0, style: LineStyle::Dashed, dash: 2.6, gap: 2.0, fill: color([0.3, 0.2, 0.13]), ..Line::default() },
            RouteKind::Border => Line { width: 14.0, style: LineStyle::Dotted, gap: 1.0, fill: color([0.55, 0.14, 0.12]), ..Line::default() },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn points_can_be_percentages() {
        let r = Request::read(json!({ "type": "place", "name": "50%", "outline": [["50%", "25%"], [100, "100%"], [0, 0]] }), crate::USUAL_SIZE).unwrap();
        assert_eq!(r, Request::Plain(Command::Place { name: "50%".into(), outline: vec![[4096.0, 1536.0], [100.0, 6144.0], [0.0, 0.0]] }));
    }

    #[test]
    fn misspelled_settings_are_reported_wherever_they_are() {
        let stroke = |more: &str| format!(r#"{{ "type": "land", "op": "add", "stroke": {{ "points": [[1, 1]], "radius": 50{more} }} }}"#);
        let read = |text: &str| Request::read(serde_json::from_str(text).unwrap(), crate::USUAL_SIZE);
        assert!(read(&stroke(r#", "rough_size": 40, "rough": 0"#)).is_ok());
        let e = read(&stroke(r#", "rough_sise": 40"#)).unwrap_err();
        assert!(e.contains("rough_sise") && e.contains("stroke") && e.contains("radius"), "{e}");
        for (good, bad) in [
            // Settings at their usual value are dropped when saving, but they are not mistakes.
            (json!({ "type": "add", "objects": [{ "kind": "stamp", "image": "a", "at": [1, 1], "size": 9, "opacity": 1, "blur": 0, "adjust": {}, "id": 0 }] }),
             json!({ "type": "add", "objects": [{ "kind": "stamp", "image": "a", "at": [1, 1], "size": 9, "opacty": 1 }] })),
            (json!({ "type": "add", "objects": [{ "kind": "line", "points": [[1, 1], [2, 2]], "fill": { "color": [1, 0, 0] } }] }),
             json!({ "type": "add", "objects": [{ "kind": "line", "points": [[1, 1], [2, 2]], "fill": { "colour": [1, 0, 0] } }] })),
            (json!({ "type": "ground", "layer": "land", "ground": { "texture": "sand" } }), json!({ "type": "ground", "layer": "land", "ground": { "texture": "sand" }, "opacity": 1 })),
            (json!({ "type": "move", "names": ["a"], "scale": 1 }), json!({ "type": "move", "names": ["a"], "scael": 1 })),
        ] {
            let read = |v: Value| Request::read(v, crate::USUAL_SIZE);
            assert!(read(good.clone()).is_ok(), "{:?}", read(good));
            assert!(read(bad.clone()).is_err(), "{bad}");
        }
    }

    fn world() -> Map {
        let mut map = Map::new("Test");
        let shape = crate::Shape { points: crate::Shape::rectangle([1000.0, 1000.0], [5000.0, 4000.0]), rough: 0.0, rough_size: 100.0, seed: 1 };
        map.apply(Command::LandShape { op: crate::LandOp::Add, shape }).unwrap();
        map
    }

    fn ask(map: &mut Map, v: Value) -> Result<(), String> {
        let c = expand(map, Request::read_all(&v.to_string(), map.size())?)?;
        map.apply_step(c, StepInfo::default())
    }

    #[test]
    fn scatter_stays_on_land_and_off_the_road() {
        let mut map = world();
        ask(&mut map, json!([
            { "type": "place", "name": "East wood", "outline": [[3500, 1200], [7000, 1200], [7000, 3000], [3500, 3000]] },
            { "type": "route", "kind": "road", "from": [3600, 2000], "to": [4900, 2100], "name": "King's road" },
            { "type": "scatter", "images": ["pine", "oak"], "area": "east wood", "name": "Forest", "seed": 4 },
        ])).unwrap();
        assert_eq!(map.step_count(), 2);
        let scene = map.scene();
        let road = scene.objects.values().find(|o| o.name == "King's road").unwrap();
        let Kind::Line(line) = &road.kind else { panic!() };
        let group = scene.objects.values().find(|o| o.kind == Kind::Group).unwrap();
        assert!(scene.members(group.id).count() > 100);
        for o in scene.members(group.id) {
            let Kind::Stamp(s) = &o.kind else { panic!() };
            assert!(s.at[0] <= 5000.0 && s.at[0] >= 3500.0);
            assert!(geometry::distance_to_path(s.at, &line.path()) > 28.0);
        }
    }

    #[test]
    fn objects_can_be_changed_by_name() {
        let mut map = world();
        ask(&mut map, json!([
            { "type": "add", "objects": [{ "kind": "stamp", "image": "town", "at": [2000, 2000], "size": 200, "name": "Oakridge" }] },
            { "type": "change", "names": ["oakridge"], "set": { "size": 300, "shadow": 0.4, "adjust": { "hue": 20 } } },
            { "type": "move", "names": ["Oakridge"], "by": [100, 0], "scale": 0.5 },
        ])).unwrap();
        let o = map.scene().objects.values().next().unwrap().clone();
        let Kind::Stamp(s) = &o.kind else { panic!() };
        assert_eq!((s.at, s.size, s.shadow, s.adjust.hue), ([2100.0, 2000.0], 150.0, 0.4, 20.0));
        let e = ask(&mut map, json!({ "type": "change", "ids": [o.id], "set": { "colour": 1 } })).unwrap_err();
        assert!(e.contains("colour"), "{e}");
        assert!(ask(&mut map, json!({ "type": "scatter", "images": ["pine"], "area": "Nowhere" })).unwrap_err().contains("Nowhere"));
        ask(&mut map, json!({ "type": "delete", "names": ["Oakridge"] })).unwrap();
        assert!(map.scene().objects.is_empty());
    }
}
