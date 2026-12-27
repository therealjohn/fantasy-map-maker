//! Answers "is this point land?" exactly as the renderer draws it, ragged edges included.
//! The noise must stay in step with `shaders.wgsl`; a test in the renderer checks that it does.

use crate::{Command, LandOp, Map, ROUGH_REACH, Rect, geometry::{self, Point}};

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let (mut a, mut b) = (
        (x as u32).wrapping_mul(1_664_525).wrapping_add(seed.wrapping_mul(2_654_435_769)),
        (y as u32).wrapping_mul(22_695_477).wrapping_add(seed ^ 1_013_904_223),
    );
    a = a.wrapping_add(b.wrapping_mul(1_664_525));
    b = b.wrapping_add(a.wrapping_mul(1_664_525));
    (a, b) = (a ^ (a >> 16), b ^ (b >> 16));
    a = a.wrapping_add(b.wrapping_mul(1_664_525));
    ((a ^ (a >> 15)) & 0xff_ffff) as f32 / 16_777_215.0
}

fn value_noise(p: Point, seed: u32) -> f32 {
    let c = p.map(f32::floor);
    let u = [p[0] - c[0], p[1] - c[1]].map(|f| f * f * f * (f * (f * 6.0 - 15.0) + 10.0));
    let (x, y) = (c[0] as i32, c[1] as i32);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let top = mix(hash(x, y, seed), hash(x + 1, y, seed), u[0]);
    let bottom = mix(hash(x, y + 1, seed), hash(x + 1, y + 1, seed), u[0]);
    mix(top, bottom, u[1]) * 2.0 - 1.0
}

/// Smooth noise from -1 to 1.
pub fn fbm(p: Point, seed: u32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut q) = (0.0, 0.5, p);
    for i in 0..octaves {
        sum += value_noise(q, seed.wrapping_add(i * 101)) * amp;
        q = [q[0] * 1.62 - q[1] * 1.21, q[0] * 1.21 + q[1] * 1.62];
        amp *= 0.52;
    }
    (sum * 1.25).clamp(-1.0, 1.0)
}

fn ragged(plain: f32, p: Point, size: f32, rough: f32, seed: u32) -> f32 {
    let amp = size * rough * ROUGH_REACH;
    if amp <= 0.0 || plain.abs() > amp {
        return plain;
    }
    plain + amp * fbm(p.map(|v| v / (size * 1.1) + 17.0), seed, 6)
}

/// The map's land, ready for asking about many points.
pub struct Land<'a>(Vec<(&'a Command, Rect)>);

impl Land<'_> {
    pub fn of(map: &Map) -> Land<'_> {
        Land(map.commands().iter().filter(|c| c.is_land()).filter_map(|c| Some((c, c.bounds()?))).collect())
    }

    pub fn contains(&self, p: Point) -> bool {
        let here = Rect { min: p, max: p };
        // The last command that reaches this point decides.
        self.0.iter().rev().filter(|(_, r)| r.overlaps(&here)).find_map(|(c, _)| {
            let (op, depth) = match c {
                Command::Land { op, stroke: s } => (op, ragged(s.depth(p), p, s.bays(), s.rough, s.seed)),
                Command::LandShape { op, shape: s } => {
                    let closed: Vec<Point> = s.points.iter().chain(s.points.first()).copied().collect();
                    let edge = geometry::distance_to_path(p, &closed);
                    let plain = if geometry::inside(p, &s.points) { edge } else { -edge };
                    (op, ragged(plain, p, s.rough_size, s.rough, s.seed))
                }
                _ => return None,
            };
            (depth > 0.0).then_some(*op == LandOp::Add)
        }).unwrap_or(false)
    }
}
