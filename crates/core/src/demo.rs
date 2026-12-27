//! Made-up maps for testing. The same seed always gives the same map.

use crate::*;

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
}

/// A wandering stroke from `start` towards `angle`.
fn wander(rng: &mut Rng, start: [f32; 2], mut angle: f32, step: f32, count: usize) -> Vec<[f32; 2]> {
    let mut p = start;
    let mut out = vec![p];
    for _ in 1..count {
        angle += rng.range(-0.5, 0.5);
        p = [p[0] + angle.cos() * step, p[1] + angle.sin() * step];
        out.push(p);
    }
    out
}

pub fn paint(rng: &mut Rng, texture: &str, start: [f32; 2], angle: f32, radius: f32, count: usize) -> Command {
    Command::Paint {
        layer: Layer::Land,
        style: PaintStyle { fill: Fill::texture(texture), opacity: 0.95, softness: 0.6 },
        stroke: Stroke {
            points: wander(rng, start, angle, radius * 0.7, count),
            radius,
            rough: 0.6,
            rough_size: None,
            seed: rng.range(0.0, 1e6) as u32,
            pressure: vec![],
        },
    }
}

fn land(rng: &mut Rng, op: LandOp, points: Vec<[f32; 2]>, radius: f32, rough: f32) -> Command {
    Command::Land { op, stroke: Stroke { points, radius, rough, rough_size: None, seed: rng.range(0.0, 1e6) as u32, pressure: vec![] } }
}

/// One continent with bays, smaller islands and several biomes.
pub fn island(name: &str, seed: u64) -> Map {
    let mut rng = Rng::new(seed);
    let r = &mut rng;
    let mut map = Map::new(name);
    let mut cs = vec![];
    for (start, angle, radius, n) in [
        ([2500.0, 2300.0], 0.25, 900.0, 5),
        ([3300.0, 3600.0], -0.2, 800.0, 5),
        ([5300.0, 2500.0], 0.9, 560.0, 4),
        ([2300.0, 2900.0], 1.3, 520.0, 4),
    ] {
        let pts = wander(r, start, angle, radius * 0.75, n);
        cs.push(land(r, LandOp::Add, pts, radius, 0.85));
    }
    for (start, angle, radius, n) in [
        ([4300.0, 1100.0], 1.5, 170.0, 7),
        ([3900.0, 5000.0], -1.3, 190.0, 6),
        ([6900.0, 3500.0], 3.1, 150.0, 6),
    ] {
        let pts = wander(r, start, angle, radius * 0.9, n);
        cs.push(land(r, LandOp::Subtract, pts, radius, 0.8));
    }
    for _ in 0..12 {
        let a = r.range(0.0, std::f32::consts::TAU);
        let start = [4096.0 + a.cos() * r.range(3000.0, 3650.0), 3072.0 + a.sin() * r.range(2250.0, 2650.0)];
        let (radius, angle) = (r.range(70.0, 230.0), r.range(0.0, 6.0));
        let pts = wander(r, start, angle, radius, 2);
        cs.push(land(r, LandOp::Add, pts, radius, 0.95));
    }
    for (texture, start, angle, radius, n) in [
        ("snow", [2100.0, 1700.0], 0.1, 330.0, 9),
        ("rock", [2300.0, 2250.0], 0.15, 230.0, 14),
        ("forest", [2200.0, 3100.0], 0.3, 380.0, 8),
        ("forest", [4900.0, 3100.0], 0.8, 300.0, 6),
        ("sand", [3700.0, 4200.0], -0.1, 390.0, 9),
        ("rock", [5000.0, 2500.0], 0.7, 170.0, 9),
    ] {
        cs.push(paint(r, texture, start, angle, radius, n));
    }
    map.apply_all(cs).expect("the demo map is valid");
    map
}

/// The demo map with extra brush strokes, up to `strokes` commands in total.
pub fn heavy(seed: u64, strokes: usize) -> Map {
    let mut map = island("Speed test", seed);
    let mut rng = Rng::new(seed + 1);
    let names = ["forest", "rock", "sand", "snow", "grass"];
    let extra = (map.commands().len()..strokes)
        .map(|i| {
            let start = [rng.range(1200.0, 7000.0), rng.range(1000.0, 5200.0)];
            let (angle, radius) = (rng.range(0.0, std::f32::consts::TAU), rng.range(40.0, 200.0));
            let n = rng.range(4.0, 30.0) as usize;
            paint(&mut rng, names[i % names.len()], start, angle, radius, n)
        })
        .collect();
    map.apply_all(extra).expect("the speed test map is valid");
    map
}

/// Adds this many stamps to a map, in groups on land, as one step.
pub fn add_stamps(map: &mut Map, seed: u64, count: usize) {
    use crate::{objects::{Kind, Object, Stamp}, scatter::Scatter};
    let land = crate::land::Land::of(map);
    let images = ["pine", "pine-2", "pine-3", "oak", "oak-2", "mountain", "mountain-2", "hill", "house", "rocks"].map(str::to_owned).to_vec();
    let s = Scatter { images, spacing: 30.0, size: [60.0, 150.0], turn: 0.0, flip: true, seed };
    let mut points = s.points(map.area(), &[], |p| land.contains(p));
    points.truncate(count);
    let like = Object::new(Kind::Stamp(Stamp { shadow: 0.3, ..Stamp::new("pine", [0.0; 2], 100.0) }));
    let stamps = s.stamps(&points, &like);
    let first = map.next_id();
    let mut objects: Vec<std::sync::Arc<Object>> = vec![];
    for (i, part) in stamps.chunks(100).enumerate() {
        let id = first + i as u64;
        objects.push(Object { id, name: format!("Forest {}", i + 1), ..Object::new(Kind::Group) }.into());
        objects.extend(part.iter().map(|o| Object { group: id, ..o.clone() }.into()));
    }
    map.apply_step(vec![Command::Add { objects }], crate::StepInfo::default()).expect("the scattered stamps are valid");
}
