//! Spreads stamps over an area with natural spacing.

use crate::{Rect, demo::Rng, geometry::{Point, distance}, objects::{Kind, Object, Stamp}};

/// How scattered stamps vary.
#[derive(Clone, Debug, PartialEq)]
pub struct Scatter {
    /// One of these is picked at random for each stamp.
    pub images: Vec<String>,
    /// Least distance between two stamps, in map units.
    pub spacing: f32,
    /// Smallest and largest height.
    pub size: [f32; 2],
    /// Most degrees to turn either way.
    pub turn: f32,
    /// Mirrors about half of them.
    pub flip: bool,
    pub seed: u64,
}

/// The most stamps one scatter makes.
pub const MOST: usize = 20_000;

impl Scatter {
    /// Points inside `area` that `accept` allows, none closer together than the spacing or closer than that to `taken`.
    pub fn points(&self, area: Rect, taken: &[Point], accept: impl Fn(Point) -> bool) -> Vec<Point> {
        let mut rng = Rng::new(self.seed);
        let gap = self.spacing.max(2.0);
        // Cells are small enough that each holds at most one point.
        let cell = gap / std::f32::consts::SQRT_2;
        let (w, h) = (area.max[0] - area.min[0], area.max[1] - area.min[1]);
        let (columns, rows) = ((w / cell) as usize + 1, (h / cell) as usize + 1);
        if columns.saturating_mul(rows) > 40_000_000 {
            return vec![];
        }
        let mut cells: Vec<Option<Point>> = vec![None; columns * rows];
        let at = |p: Point| (((p[0] - area.min[0]) / cell) as usize, ((p[1] - area.min[1]) / cell) as usize);
        let inside = |p: Point| (area.min[0]..=area.max[0]).contains(&p[0]) && (area.min[1]..=area.max[1]).contains(&p[1]);
        for p in taken.iter().filter(|p| inside(**p)) {
            let (x, y) = at(*p);
            cells[y * columns + x] = Some(*p);
        }
        let mut out = vec![];
        // About six tries per cell fills the area without visible gaps.
        for _ in 0..columns * rows * 6 {
            let p = [area.min[0] + w * rng.unit(), area.min[1] + h * rng.unit()];
            let (x, y) = at(p);
            let near = (y.saturating_sub(2)..(y + 3).min(rows)).flat_map(|r| (x.saturating_sub(2)..(x + 3).min(columns)).map(move |c| r * columns + c));
            if near.into_iter().filter_map(|i| cells[i]).any(|q| distance(p, q) < gap) || !accept(p) {
                continue;
            }
            cells[y * columns + x] = Some(p);
            out.push(p);
            if out.len() == MOST {
                break;
            }
        }
        out
    }

    /// Turns points into stamps. `like` gives everything that doesn't vary.
    pub fn stamps(&self, points: &[Point], like: &Object) -> Vec<Object> {
        let mut rng = Rng::new(self.seed ^ 0x5bd1_e995);
        let Kind::Stamp(base) = &like.kind else { return vec![] };
        points.iter().map(|p| {
            let i = (rng.unit() * self.images.len() as f32) as usize;
            let stamp = Stamp {
                image: self.images[i.min(self.images.len() - 1)].clone(),
                at: *p,
                size: rng.range(self.size[0], self.size[1]),
                rotation: if self.turn > 0.0 { rng.range(-self.turn, self.turn) } else { base.rotation },
                flip_x: base.flip_x ^ (self.flip && rng.unit() < 0.5),
                ..base.clone()
            };
            Object { kind: Kind::Stamp(stamp), ..like.clone() }
        }).collect()
    }
}
