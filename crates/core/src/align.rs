//! Lines objects up with each other or with the grid, and spaces them out evenly.

use crate::{Rect, geometry::Point, objects::{Grid, Id, Kind, Object, Scene}};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
    /// The same gap between them from left to right.
    SpaceAcross,
    /// The same gap between them from top to bottom.
    SpaceDown,
    /// Each one to the nearest corner or middle of a grid cell.
    Grid,
}

/// How far to move each box.
fn moves(boxes: &[Rect], how: Align, grid: &Grid) -> Vec<Point> {
    let all = |i: usize| boxes.iter().fold((f32::MAX, f32::MIN), |(lo, hi), b| (lo.min(b.min[i]), hi.max(b.max[i])));
    let along = |i: usize, f: &dyn Fn(&Rect) -> f32| boxes.iter().map(|b| if i == 0 { [f(b), 0.0] } else { [0.0, f(b)] }).collect();
    let spaced = |i: usize| {
        let mut order: Vec<usize> = (0..boxes.len()).collect();
        order.sort_by(|a, b| (boxes[*a].min[i] + boxes[*a].max[i]).total_cmp(&(boxes[*b].min[i] + boxes[*b].max[i])));
        let (lo, hi) = all(i);
        let filled: f32 = boxes.iter().map(|b| b.max[i] - b.min[i]).sum();
        let gap = (hi - lo - filled) / (boxes.len() as f32 - 1.0).max(1.0);
        let (mut at, mut out) = (lo, vec![[0.0; 2]; boxes.len()]);
        for b in order {
            out[b][i] = at - boxes[b].min[i];
            at += boxes[b].max[i] - boxes[b].min[i] + gap;
        }
        out
    };
    match how {
        Align::Left => along(0, &|b| all(0).0 - b.min[0]),
        Align::Right => along(0, &|b| all(0).1 - b.max[0]),
        Align::Center => along(0, &|b| (all(0).0 + all(0).1 - b.min[0] - b.max[0]) / 2.0),
        Align::Top => along(1, &|b| all(1).0 - b.min[1]),
        Align::Bottom => along(1, &|b| all(1).1 - b.max[1]),
        Align::Middle => along(1, &|b| (all(1).0 + all(1).1 - b.min[1] - b.max[1]) / 2.0),
        Align::SpaceAcross => spaced(0),
        Align::SpaceDown => spaced(1),
        Align::Grid => boxes.iter().map(|b| {
            let at = [(b.min[0] + b.max[0]) / 2.0, (b.min[1] + b.max[1]) / 2.0];
            let to = grid.snap(at);
            [to[0] - at[0], to[1] - at[1]]
        }).collect(),
    }
}

/// Moved copies of some objects. Everything given from one group moves together.
/// `area` gives the space an object takes up.
pub fn align(objects: &[Arc<Object>], how: Align, grid: &Grid, area: impl Fn(&Object) -> Option<Rect>) -> Result<Vec<Arc<Object>>, String> {
    type Item<'a> = (Rect, Vec<&'a Arc<Object>>);
    let mut items: BTreeMap<(Id, Id), Item> = BTreeMap::new();
    for o in objects.iter().filter(|o| o.kind != Kind::Group) {
        let Some(r) = area(o) else { continue };
        let key = if o.group != 0 { (o.group, 0) } else { (0, o.id) };
        let item = items.entry(key).or_insert((r, vec![]));
        item.0 = Rect { min: [0, 1].map(|i| item.0.min[i].min(r.min[i])), max: [0, 1].map(|i| item.0.max[i].max(r.max[i])) };
        item.1.push(o);
    }
    let least = match how {
        Align::Grid => 1,
        Align::SpaceAcross | Align::SpaceDown => 3,
        _ => 2,
    };
    // Parts of a single group can be lined up with each other.
    if items.len() == 1 && least > 1 && objects.len() > 1 {
        items = objects.iter().filter(|o| o.kind != Kind::Group).filter_map(|o| Some(((0, o.id), (area(o)?, vec![o])))).collect();
    }
    if items.len() < least {
        return Err(format!("choose at least {least} objects or groups for that"));
    }
    let boxes: Vec<Rect> = items.values().map(|i| i.0).collect();
    Ok(items.into_values().zip(moves(&boxes, how, grid)).filter(|(_, by)| *by != [0.0; 2]).flat_map(|((_, members), by)| {
        members.into_iter().map(move |o| {
            let mut o = (**o).clone();
            o.transform(|p| [p[0] + by[0], p[1] + by[1]], 1.0, 0.0);
            Arc::new(o)
        })
    }).collect())
}

/// About how much space an object takes up, without looking at its picture or font.
pub fn rough_area(scene: &Scene, o: &Object) -> Option<Rect> {
    let half = match &o.kind {
        Kind::Stamp(s) => [s.size * s.stretch / 2.0, s.size / 2.0],
        Kind::Text(t) => {
            let size = scene.text_style(t).size;
            let longest = t.text.lines().map(|l| l.chars().count()).max().unwrap_or(1);
            [size * 0.28 * longest as f32, size * 0.5 * t.text.lines().count().max(1) as f32]
        }
        _ => [0.0; 2],
    };
    let r = Rect::around(&o.points(), 0.0)?;
    Some(Rect { min: [r.min[0] - half[0], r.min[1] - half[1]], max: [r.max[0] + half[0], r.max[1] + half[1]] })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::Stamp;

    #[test]
    fn objects_line_up_and_space_out() {
        let stamp = |id, x: f32, y: f32, size, group| Arc::new(Object { id, group, ..Object::new(Kind::Stamp(Stamp::new("pine", [x, y], size))) });
        let all = [stamp(1, 100.0, 100.0, 100.0, 0), stamp(2, 200.0, 300.0, 50.0, 0), stamp(3, 1000.0, 250.0, 100.0, 9), stamp(4, 1100.0, 280.0, 100.0, 9)];
        let scene = Scene::default();
        let grid = Grid { size: 100.0, ..Grid::default() };
        let run = |how, some: &[Arc<Object>]| -> BTreeMap<Id, Point> {
            let moved = align(some, how, &grid, |o| rough_area(&scene, o)).unwrap();
            let at = |o: &Arc<Object>| (o.id, o.points()[0]);
            some.iter().map(at).chain(moved.iter().map(at)).collect()
        };
        let left = run(Align::Left, &all);
        assert_eq!((left[&2], left[&3], left[&4]), ([75.0, 300.0], [100.0, 250.0], [200.0, 280.0]), "a group moves as one");
        let spaced = run(Align::SpaceAcross, &all);
        // 1100 wide, holding 100, 50 and 200, leaves two gaps of 375.
        assert_eq!((spaced[&1], spaced[&2], spaced[&3]), ([100.0, 100.0], [550.0, 300.0], [1000.0, 250.0]));
        assert_eq!(run(Align::Bottom, &all[2..])[&3], [1000.0, 280.0], "parts of one group");
        assert_eq!(run(Align::Grid, &all[1..2])[&2], [200.0, 300.0]);
        assert!(align(&all[..2], Align::SpaceDown, &grid, |o| rough_area(&scene, o)).is_err());
    }
}
