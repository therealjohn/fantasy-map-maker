//! Makes up landmasses from a seed.

use crate::{Command, LandOp, MAX_SHAPE_POINTS, Shape, demo::Rng, geometry::{Point, distance, simplify}, land::fbm};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Land {
    pub seed: u32,
    /// Share of the map that is sea, 0 to 1.
    pub ocean: f32,
    /// How large pieces of land tend to be, in map units.
    pub size: f32,
    /// How ragged the coast is, 0 to 1.
    pub rough: f32,
    /// How many small islands to keep, 0 to 1.
    pub islands: f32,
    /// Keeps land away from the edges of the map.
    pub open_edges: bool,
}

impl Default for Land {
    fn default() -> Self {
        Land { seed: 1, ocean: 0.62, size: 3200.0, rough: 0.7, islands: 0.5, open_edges: true }
    }
}

/// Map units between the points where the height of the land is worked out.
pub(crate) fn step(size: [f32; 2]) -> f32 {
    (size[0].max(size[1]) / 128.0).min(64.0)
}

pub(crate) fn area(ring: &[Point]) -> f32 {
    let next = ring.iter().cycle().skip(1);
    ring.iter().zip(next).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f32>() / 2.0
}

/// The outlines of everywhere a grid of numbers is above zero. Its border must be below.
/// Going around, the high side is always on the left, so holes run the other way.
pub(crate) fn contours(v: &[f32], w: usize, h: usize, at: impl Fn(usize, usize) -> Point) -> Vec<Vec<Point>> {
    // Follow the zero line through the cells.
    let mut next: HashMap<(usize, bool), (usize, bool)> = HashMap::new();
    let mut place: HashMap<(usize, bool), Point> = HashMap::new();
    for y in 0..h - 1 {
        for x in 0..w - 1 {
            let c = [y * w + x, y * w + x + 1, (y + 1) * w + x + 1, (y + 1) * w + x];
            // Edges: top, right, bottom, left, named by their first corner and whether they run down.
            let edges = [(c[0], false), (c[1], true), (c[3], false), (c[0], true)];
            let land = c.map(|i| v[i] > 0.0);
            let mut crossing = |e: usize| {
                let (i, down) = edges[e];
                let j = if down { i + w } else { i + 1 };
                let t = v[i] / (v[i] - v[j]);
                let (a, b) = (at(i % w, i / w), at(j % w, j / w));
                place.insert(edges[e], [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
                edges[e]
            };
            // Walk around the cell: coasts start where land begins and end where it stops.
            let starts: Vec<usize> = (0..4).filter(|&e| !land[e] && land[(e + 1) % 4]).collect();
            let stops: Vec<usize> = (0..4).filter(|&e| land[e] && !land[(e + 1) % 4]).collect();
            for s in &starts {
                let stop = (1..4).map(|k| (s + k) % 4).find(|e| stops.contains(e)).expect("land that starts also stops");
                let (a, b) = (crossing(*s), crossing(stop));
                next.insert(b, a);
            }
        }
    }
    let mut rings = vec![];
    let mut starts: Vec<_> = next.keys().copied().collect();
    starts.sort_unstable();
    for start in starts {
        let mut ring = vec![];
        let mut at = start;
        while let Some(to) = next.remove(&at) {
            ring.push(place[&at]);
            at = to;
        }
        if ring.len() >= 4 {
            rings.push(ring);
        }
    }
    rings
}

impl Land {
    /// Land for a whole world, different in kind as well as in shape for each seed.
    pub fn world(seed: u32) -> Land {
        let mut rng = Rng::new(seed as u64 * 53 + 5);
        Land { seed, ocean: rng.range(0.5, 0.68), size: rng.range(2400.0, 4200.0), islands: rng.range(0.3, 0.8), ..Land::default() }
    }

    pub fn check(&self) -> Result<(), String> {
        crate::within("ocean", self.ocean, 0.05, 0.95)?;
        crate::within("size", self.size, 400.0, 12000.0)?;
        crate::unit("rough", self.rough)?;
        crate::unit("islands", self.islands)
    }

    /// Coastlines for a map of this size, largest first. A lake is a ring inside land, and comes after it.
    pub fn outlines(&self, size: [f32; 2]) -> Vec<(LandOp, Vec<Point>)> {
        let step = step(size);
        let (columns, rows) = ((size[0] / step).ceil() as usize, (size[1] / step).ceil() as usize);
        // One extra cell all around, always sea, so that every coast closes.
        let (w, h) = (columns + 3, rows + 3);
        let at = |x: usize, y: usize| [(x as f32 - 1.0) * step, (y as f32 - 1.0) * step];
        let height = |p: Point| {
            let q = [p[0] / self.size + 31.0, p[1] / self.size + 17.0];
            let bend = [fbm([q[0] * 1.7, q[1] * 1.7], self.seed ^ 0x51, 3) * 0.35, fbm([q[0] * 1.7 + 9.0, q[1] * 1.7], self.seed ^ 0xa7, 3) * 0.35];
            let mut v = fbm([q[0] + bend[0], q[1] + bend[1]], self.seed, 5) + fbm([q[0] * 4.0, q[1] * 4.0], self.seed ^ 0x33, 3) * 0.22 * self.islands;
            if self.open_edges {
                let edge = (p[0].min(size[0] - p[0]) / size[0]).min(p[1].min(size[1] - p[1]) / size[1]);
                let near = 1.0 - (edge / 0.16).clamp(0.0, 1.0);
                v -= near * near * 1.3;
            }
            v
        };
        let mut v: Vec<f32> = (0..w * h).map(|i| height(at(i % w, i / w))).collect();
        let on_map = |i: usize| (1..w - 1).contains(&(i % w)) && (1..h - 1).contains(&(i / w));
        let mut sorted: Vec<f32> = (0..w * h).filter(|i| on_map(*i)).map(|i| v[i]).collect();
        sorted.sort_by(f32::total_cmp);
        let sea = sorted[((sorted.len() - 1) as f32 * self.ocean) as usize];
        let lowest = sorted[0].min(sea - 1.0);
        for (i, v) in v.iter_mut().enumerate() {
            *v = if on_map(i) { *v - sea } else { lowest - sea };
        }

        let rings = contours(&v, w, h, at);
        let smallest = 500.0 + 260_000.0 * (1.0 - self.islands).powi(2);
        let mut out: Vec<(LandOp, Vec<Point>)> = rings.into_iter().filter_map(|ring| {
            let a = area(&ring);
            // Going around with land on one side tells islands from lakes.
            let op = if a > 0.0 { LandOp::Add } else { LandOp::Subtract };
            let mut tolerance = 4.0;
            let mut ring = simplify(&ring, tolerance);
            while ring.len() > MAX_SHAPE_POINTS {
                tolerance *= 1.5;
                ring = simplify(&ring, tolerance);
            }
            let long = ring.windows(2).map(|w| distance(w[0], w[1])).sum::<f32>();
            (ring.len() >= 3 && a.abs() > smallest && long > 60.0).then_some((op, ring))
        }).collect();
        out.sort_by(|a, b| area(&b.1).abs().total_cmp(&area(&a.1).abs()));
        out
    }

    /// The commands that draw it. With `replace`, all land there now is removed first.
    pub fn commands(&self, size: [f32; 2], replace: bool) -> Result<Vec<Command>, String> {
        self.check()?;
        let mut out: Vec<Command> = replace.then(|| Command::land_everywhere(LandOp::Subtract, size)).into_iter().collect();
        for (i, (op, points)) in self.outlines(size).into_iter().enumerate() {
            let shape = Shape { points, rough: self.rough, rough_size: 60.0 + self.rough * 90.0, seed: self.seed.wrapping_mul(97).wrapping_add(i as u32) };
            out.push(Command::LandShape { op, shape });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Map, StepInfo, land};

    #[test]
    fn land_covers_about_as_much_as_asked() {
        for (seed, ocean) in [(1, 0.7), (2, 0.5), (3, 0.62), (9, 0.35)] {
            let g = Land { seed, ocean, ..Land::default() };
            let mut map = Map::new("Test");
            map.apply_step(g.commands(crate::USUAL_SIZE, true).unwrap(), StepInfo::default()).unwrap();
            let land = land::Land::of(&map);
            let points = (0..60 * 45).map(|i| [(i % 60) as f32 * 136.0 + 60.0, (i / 60) as f32 * 136.0 + 60.0]);
            let share = points.filter(|p| !land.contains(*p)).count() as f32 / (60.0 * 45.0);
            assert!((share - ocean).abs() < 0.09, "seed {seed}: {share} sea, wanted {ocean}");
        }
        let make = |size| Land::default().commands(size, true).unwrap();
        assert_eq!(make(crate::USUAL_SIZE), make(crate::USUAL_SIZE));
        for (_, size) in crate::SIZES {
            let inside = |p: &Point| (0..2).all(|i| (-1.0..=size[i] + 1.0).contains(&p[i]));
            assert!(make(size)[1..].iter().all(|c| c.shape().unwrap().points.iter().all(inside)), "{size:?}");
        }
    }
}
