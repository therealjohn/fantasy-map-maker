//! Looks a map over for likely mistakes.

use crate::{Gpu, stage::{self, Box2}};
use map_core::{Map, geometry::{self, Point}, land::Land, objects::{Id, Kind, Line, Object}};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Finding {
    pub problem: String,
    pub ids: Vec<Id>,
    /// Where to look.
    pub at: Point,
}

/// Pictures that belong at sea, or anywhere.
const AT_SEA: [&str; 22] = ["ship", "boat", "compass", "whale", "serpent", "kraken", "monster", "fish", "wave", "island", "isle", "rock", "reef", "anchor", "buoy", "lighthouse", "port", "harbor", "harbour", "dock", "bridge", "frame"];

/// True if two boxes, each turned its own way, overlap.
fn overlap(a: &Box2, b: &Box2) -> bool {
    let (p, q) = (a.corners(), b.corners());
    [a.rotation, a.rotation + 90.0, b.rotation, b.rotation + 90.0].into_iter().all(|angle| {
        let axis = geometry::turn([1.0, 0.0], angle);
        let span = |c: &[Point]| c.iter().map(|p| p[0] * axis[0] + p[1] * axis[1]).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        let ((a0, a1), (b0, b1)) = (span(&p), span(&q));
        a0 < b1 && b0 < a1
    })
}

fn is_river(o: &Object, l: &Line) -> bool {
    let c = l.fill.color.unwrap_or([0.0; 3]);
    let blue = l.fill.color.is_some() && c[2] > c[0] + 0.12;
    let name = o.name.to_lowercase();
    ["river", "stream", "creek"].iter().any(|w| name.contains(w)) || l.fill.texture.contains("water") || (blue && l.taper[0] < 1.0)
}

fn named(o: &Object) -> String {
    format!("{} {} (\"{}\")", o.kind_name(), o.id, o.title())
}

/// Everything that looks wrong. The map's images must be loaded; `missing` is what loading reported.
pub fn check(gpu: &Gpu, map: &Map, missing: Vec<String>) -> Vec<Finding> {
    let scene = map.scene();
    let [width, height] = map.size();
    let land = Land::of(map);
    let mut out: Vec<Finding> = missing.into_iter().map(|problem| Finding { problem, ids: vec![], at: [0.0; 2] }).collect();
    let shown: Vec<&Object> = scene.objects.values().map(|o| &**o).filter(|o| scene.state(o).0).collect();
    let mut note = |problem: String, ids: Vec<Id>, at: Point| out.push(Finding { problem, ids, at });

    let mut wet: std::collections::BTreeMap<(Id, &str), Vec<(Id, Point)>> = Default::default();
    let mut labels = vec![];
    let mut lines = vec![];
    for o in &shown {
        let Some(f) = stage::outline(&gpu.images, scene, o) else { continue };
        let corners = f.corners();
        let off = corners.iter().filter(|c| !(0.0..=width).contains(&c[0]) || !(0.0..=height).contains(&c[1])).count();
        if off == 4 {
            note(format!("{} is off the map", named(o)), vec![o.id], f.at);
            continue;
        }
        match &o.kind {
            Kind::Stamp(s) => {
                let words = format!("{} {}", s.image, o.name).to_lowercase();
                // What matters is where it stands, which is near the bottom of the picture.
                let foot = [s.at[0], s.at[1] + s.size * 0.3];
                if !AT_SEA.iter().any(|w| words.contains(w)) && !land.contains(foot) && !land.contains(s.at) {
                    wet.entry((o.group, &s.image)).or_default().push((o.id, s.at));
                }
            }
            Kind::Text(t) => {
                if off > 0 {
                    note(format!("{} runs off the edge of the map", named(o)), vec![o.id], f.at);
                }
                labels.push((*o, f, crate::text::pieces(&gpu.images, t, &scene.text_style(t))));
            }
            Kind::Line(l) => lines.push((*o, l, l.path())),
            _ => {}
        }
    }
    for ((_, image), found) in wet {
        let (ids, at): (Vec<_>, Vec<_>) = found.into_iter().unzip();
        let what = if ids.len() == 1 { "stamp stands".to_owned() } else { format!("{} stamps stand", ids.len()) };
        note(format!("{} {what} in the sea", map_core::title(image)), ids, at[0]);
    }
    for (i, (a, f, own)) in labels.iter().enumerate() {
        for (b, g, other) in &labels[i + 1..] {
            if overlap(f, g) && own.iter().any(|p| other.iter().any(|q| overlap(p, q))) {
                note(format!("{} and {} overlap", named(a), named(b)), vec![a.id, b.id], f.at);
            }
        }
    }
    for (o, l, path) in lines.iter().filter(|(o, l, _)| is_river(o, l) && !l.closed) {
        let (Some(&start), Some(&end)) = (path.first(), path.last()) else { continue };
        let near = l.width * 1.5 + 20.0;
        let edge = |p: Point| p[0] < near || p[1] < near || p[0] > width - near || p[1] > height - near;
        // Close to the end also counts: rivers often stop right at the shore.
        let around = |p: Point| (0..12).map(move |i| geometry::turn([near, 0.0], i as f32 * 30.0)).map(move |q| [p[0] + q[0], p[1] + q[1]]);
        let sea = |p: Point| edge(p) || !land.contains(p) || around(p).any(|q| !land.contains(q));
        let joins = |p: Point| {
            lines.iter().any(|(other, m, q)| other.id != o.id && is_river(other, m) && geometry::distance_to_path(p, q) < near + m.width * 0.5)
                || shown.iter().any(|s| if let Kind::Shape(a) = &s.kind { geometry::inside_rings(p, &a.paths()) } else { false })
        };
        if !sea(end) && !joins(end) && !sea(start) {
            note(format!("{} stops before it reaches the sea, a lake or another river", named(o)), vec![o.id], end);
        } else if !path.iter().any(|p| land.contains(*p)) {
            note(format!("{} is not on land", named(o)), vec![o.id], start);
        }
    }
    out
}
