//! Answers questions about a map, and draws names and ids over views.

use crate::region;
use map_core::{Command, Layer, Map, Rect, StepInfo, geometry::{self, Point}, intent::{Spot, Which}, land::Land, objects::{Align, Area, Holds, Id, Kind, LineStyle, Object, Text, TextStyle, UpperLayer}};
use map_render::library::Library;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

/// The most objects listed at once.
const MOST: usize = 100;

#[derive(clap::Args, Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ask {
    /// What is at this point: x,y in map units or percentages
    #[arg(long)]
    pub point: Option<String>,
    /// List what is near a point, or near the place or object with this name
    #[arg(long)]
    pub near: Option<String>,
    /// How far around --near to look, in map units
    #[arg(long)]
    pub within: Option<f32>,
    /// Everything about an object, by id or name. A group lists what is in it.
    #[arg(long)]
    pub object: Option<String>,
}

fn round(p: Point) -> [i64; 2] {
    p.map(|v| v.round() as i64)
}

fn middle(o: &Object) -> Point {
    Rect::around(&o.points(), 0.0).map_or([0.0; 2], |r| [(r.min[0] + r.max[0]) / 2.0, (r.min[1] + r.max[1]) / 2.0])
}

/// "x,y" in map units or percentages, or a name.
fn spot(map: &Map, s: &str) -> Result<Point, String> {
    let numbers = region::numbers(s, 2, map.size());
    map.find_spot(&numbers.map_or_else(|_| Spot::Named(s.into()), |v| Spot::At([v[0], v[1]])))
}

fn brief(map: &Map, o: &Object) -> Value {
    let mut v = json!({ "id": o.id, "kind": o.kind_name(), "name": o.title() });
    match &o.kind {
        Kind::Group => {
            let members: Vec<_> = map.scene().members(o.id).collect();
            let r = Rect::around(&members.iter().flat_map(|m| m.points()).collect::<Vec<_>>(), 0.0);
            v["objects"] = json!(members.len());
            v["covers"] = json!(r.map(|r| [round(r.min), round(r.max)]));
            v["images"] = json!(members.iter().filter_map(|m| m.images().0).collect::<std::collections::BTreeSet<_>>());
        }
        Kind::Stamp(s) => (v["image"], v["at"], v["size"]) = (json!(s.image), json!(round(s.at)), json!(s.size.round())),
        Kind::Line(l) => {
            let ends = l.path();
            (v["from"], v["to"], v["width"]) = (json!(ends.first().map(|p| round(*p))), json!(ends.last().map(|p| round(*p))), json!(l.width));
        }
        Kind::Text(t) => (v["at"], v["style"]) = (json!(round(t.middle())), json!(t.style)),
        _ => v["at"] = json!(round(middle(o))),
    }
    if o.hidden {
        v["hidden"] = json!(true);
    }
    v
}

/// A list of objects, with groups standing for what they hold.
fn list(map: &Map) -> Value {
    let top: Vec<_> = map.scene().objects.values().filter(|o| o.group == 0).collect();
    let mut out: Vec<_> = top.iter().take(MOST).map(|o| brief(map, o)).collect();
    if top.len() > MOST {
        out.push(json!(format!("and {} more; use near or object to find them", top.len() - MOST)));
    }
    json!(out)
}

pub fn inspect(map: &Map, folder: &Path, ask: &Ask) -> Result<Value, String> {
    let scene = map.scene();
    if let Some(p) = &ask.point {
        let p = spot(map, p)?;
        let land = Land::of(map).contains(p);
        let layer = if land { Layer::Land } else { Layer::Water };
        let fill = map.fill_at(layer, p);
        let places: Vec<_> = scene.places.iter().filter(|(_, o)| geometry::inside(p, o)).map(|(n, _)| n).collect();
        return Ok(json!({ "point": round(p), "land": land, "texture": fill.uses(), "color": fill.color, "in_places": places }));
    }
    if let Some(at) = &ask.near {
        let (p, within) = (spot(map, at)?, ask.within.unwrap_or(500.0));
        let distance = |o: &Object| match &o.kind {
            Kind::Line(l) => geometry::distance_to_path(p, &l.path()),
            Kind::Shape(a) if geometry::inside_rings(p, &a.paths()) => 0.0,
            Kind::Shape(a) => a.paths().iter().map(|r| geometry::distance_to_path(p, r)).fold(f32::MAX, f32::min),
            _ => geometry::distance(p, middle(o)),
        };
        let mut found: Vec<_> = scene.objects.values().filter(|o| o.kind != Kind::Group).map(|o| (distance(o), o)).filter(|f| f.0 <= within).collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let objects: Vec<_> = found.iter().take(MOST).map(|(d, o)| {
            let mut v = brief(map, o);
            v["distance"] = json!(d.round());
            v
        }).collect();
        return Ok(json!({ "around": round(p), "within": within, "count": found.len(), "objects": objects }));
    }
    if let Some(name) = &ask.object {
        let which = match name.parse::<Id>() {
            Ok(id) => Which { ids: vec![id], names: vec![] },
            Err(_) => Which { ids: vec![], names: vec![name.clone()] },
        };
        let found = map.find_objects(&which)?;
        return Ok(json!({ "count": found.len(), "objects": found.iter().take(MOST).collect::<Vec<_>>() }));
    }
    let lib = Library::for_map(folder);
    let mut used = map.textures();
    let (stamps, textures) = scene.images();
    used.extend(textures);
    let missing = lib.missing(map);
    let look = map.look();
    let count = |f: fn(&Command) -> bool| map.commands().iter().filter(|c| f(c)).count();
    // Asking about a grid of points gives the share of land closely enough.
    let land = Land::of(map);
    let [width, height] = map.size();
    let grid: Vec<Point> = (0..48).flat_map(|y| (0..64).map(move |x| [(x as f32 + 0.5) * width / 64.0, (y as f32 + 0.5) * height / 48.0])).collect();
    let share = grid.iter().filter(|p| land.contains(**p)).count() * 100 / grid.len();
    let places: Vec<_> = scene.places.iter().map(|(n, o)| {
        let r = Rect::around(o, 0.0).unwrap_or(map.area());
        json!({ "name": n, "covers": [round(r.min), round(r.max)] })
    }).collect();
    Ok(json!({
        "name": map.settings.name, "version": map.version(), "size": map.size(),
        "land_percent": share,
        "land_strokes": count(|c| matches!(c, Command::Land { .. })), "land_shapes": count(|c| matches!(c, Command::LandShape { .. })), "paint": count(|c| c.paint().is_some()),
        "layers": { "land": look.land, "water": look.water, "base_color": look.base_color }, "paint_layers": look.extra,
        "ground": { "land": look.land_ground, "water": look.water_ground }, "coast": look.coast,
        "textures": used, "stamps": stamps, "missing_images": missing,
        "places": places, "upper_layers": scene.layers, "label_styles": scene.styles.keys().collect::<Vec<_>>(),
        "object_count": scene.objects.values().filter(|o| o.kind != Kind::Group).count(), "objects": list(map),
        "steps": map.step_count(), "commands": map.commands().len(), "can_redo": map.undone().len(),
        "paused": map_core::together::is_paused(folder),
        "drafts": map_core::together::drafts(folder).iter().map(|d| json!({ "name": d.name, "by": d.by })).collect::<Vec<_>>(),
    }))
}

/// An area as the tools take it.
pub fn area(r: Rect) -> String {
    let [x, y] = r.min.map(f32::round);
    format!("{x},{y},{},{}", (r.max[0] - x).floor().max(1.0), (r.max[1] - y).floor().max(1.0))
}

/// What the person using the editor has in front of them.
pub fn at_editor(map: &Map, folder: &str, now: &crate::mcp::Now) -> Value {
    let chosen: Vec<_> = now.selected.iter().filter_map(|id| map.scene().objects.get(id)).collect();
    json!({
        "map": folder, "name": map.settings.name, "version": map.version(), "size": map.size(),
        "view": area(now.view), "tool": now.tool, "layer": now.layer,
        "selected_count": chosen.len(), "selected": chosen.iter().take(MOST).map(|o| brief(map, o)).collect::<Vec<_>>(),
        "mouse": now.pointer.map(round), "paused": map_core::together::is_paused(&now.folder),
    })
}

/// Adds the ids of objects and the outlines of places to a copy of the map, above everything else.
/// `scale` is map units per pixel, so the writing is the same size in every view.
pub fn annotate(map: &Map, view: Rect, scale: f32, ids: bool, places: bool) -> Result<Map, String> {
    let mut map = map.clone();
    let layer = map.next_id();
    let mut layers = map.scene().layers.to_vec();
    layers.push(UpperLayer { id: layer, name: "Notes".into(), folder: 0, visible: true, locked: false, opacity: 1.0, holds: Holds::Objects });
    let label = |text: String, at: Point, size: f32, color: [f32; 3]| {
        let own = TextStyle { font: "Segoe UI".into(), bold: true, size: size * scale, color, outline_width: 5.0 * scale, outline_color: [0.05; 3], align: Align::Center, ..TextStyle::default() };
        Object { layer, ..Object::new(Kind::Text(Text { text, at, own: Some(own), ..Text::default() })) }
    };
    let mut new = vec![];
    let inside = |p: &Point| (view.min[0]..=view.max[0]).contains(&p[0]) && (view.min[1]..=view.max[1]).contains(&p[1]);
    if places {
        for (name, outline) in &map.scene().places {
            let area = Area { rings: vec![outline.clone()], fill_opacity: 0.0, outline_width: 3.0 * scale, outline_color: [1.0, 0.85, 0.2], outline_style: LineStyle::Dashed, ..Area::default() };
            let area = Object { layer, ..Object::new(Kind::Shape(area)) };
            new.push(label(name.clone(), middle(&area), 22.0, [1.0, 0.9, 0.4]));
            new.push(area);
        }
    }
    if ids {
        let scene = map.scene();
        // A group's number says enough for everything in it; more would hide the map.
        for o in scene.objects.values().filter(|o| o.group == 0 && scene.state(o).0) {
            let points: Vec<Point> = if o.kind == Kind::Group { scene.members(o.id).flat_map(|m| m.points()).collect() } else { o.points() };
            let Some(r) = Rect::around(&points, 0.0) else { continue };
            let mut at = [(r.min[0] + r.max[0]) / 2.0, (r.min[1] + r.max[1]) / 2.0];
            // The middle of a line or a group can be empty, so use the nearest part of it.
            if let Some(p) = points.iter().filter(|p| inside(p)).min_by(|a, b| geometry::distance(**a, at).total_cmp(&geometry::distance(**b, at))) {
                at = *p;
            }
            if inside(&at) {
                new.push(label(o.id.to_string(), at, 16.0, [1.0; 3]));
            }
        }
    }
    if new.is_empty() {
        return Ok(map);
    }
    map.apply_step(vec![Command::Layers { layers: Arc::new(layers) }, Command::Add { objects: new.into_iter().map(Arc::new).collect() }], StepInfo::default())?;
    Ok(map)
}
