//! Covers land with mountains, forests and rivers, made up from a seed.

use crate::{Command, Fill, MAX_SHAPE_POINTS, Map, PaintStyle, Rect, Shape, demo::Rng, generate, geometry::{self, Point, distance}, intent::{self, RouteKind}, land::{Land, fbm}, names::{Named, Names}, objects::{Id, Kind, Line, Object, Stamp, Text}, scatter::Scatter};
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, collections::{BTreeMap, BinaryHeap}, sync::Arc};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Nature {
    pub seed: u32,
    /// How much of the land has mountains, 0 to 1.
    pub mountains: f32,
    /// How much of the rest has forests, 0 to 1.
    pub forests: f32,
    /// The most rivers. Fewer are made if the land is small.
    pub rivers: u32,
    /// Size of the stamps and of the regions they fill. 1 suits a whole continent.
    pub scale: f32,
    pub mountain_images: Vec<String>,
    pub hill_images: Vec<String>,
    pub tree_images: Vec<String>,
    /// Painted beneath the mountains. Empty paints nothing.
    pub mountain_texture: String,
    pub forest_texture: String,
    pub layer: Id,
    /// The most towns. The first is the capital.
    pub towns: u32,
    /// The capital, then towns, then the smallest places.
    pub town_images: Vec<String>,
    /// Makes up names for everything, and labels the largest.
    pub names: bool,
}

impl Default for Nature {
    fn default() -> Self {
        let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect();
        Nature {
            seed: 1,
            mountains: 0.35,
            forests: 0.45,
            rivers: 5,
            scale: 1.0,
            mountain_images: names(&["mountain", "mountain-2", "mountain-3", "mountain-4", "mountain-5", "mountain-6"]),
            hill_images: names(&["hill", "hill-2", "hill-3", "hill-4"]),
            tree_images: names(&["pine", "pine-2", "pine-3", "pine-4", "pine-5", "pine-6"]),
            mountain_texture: "rock".into(),
            forest_texture: "forest".into(),
            layer: 0,
            towns: 0,
            town_images: names(&["castle", "town", "village"]),
            names: false,
        }
    }
}

impl Nature {
    /// A whole named world.
    pub fn world(seed: u32) -> Nature {
        Nature { seed, towns: 9, names: true, ..Nature::default() }
    }
}

const WORLD: &str = "Make a world (seed ";

/// Everything for a finished world on an empty map: land, mountains, forests, rivers, towns and names.
/// Also gives the step's label, from which `world_seed` tells the seed again.
pub fn world(map: &Map, seed: u32, nature: Nature) -> Result<(Vec<Command>, String), String> {
    let mut commands = generate::Land::world(seed).commands(map.size(), true)?;
    let mut after = map.clone();
    after.apply_step(commands.clone(), crate::StepInfo::default())?;
    commands.extend(nature.commands(&after, None)?);
    Ok((commands, format!("{WORLD}{seed})")))
}

/// The seed of a step that made a world.
pub fn world_seed(label: &str) -> Option<u32> {
    label.strip_prefix(WORLD)?.strip_suffix(')')?.parse().ok()
}

/// Places labels where they don't cover each other or run off the map.
struct Labels<'a> {
    map: &'a Map,
    taken: Vec<Rect>,
    layer: Id,
    scale: f32,
    out: Vec<Object>,
}

impl Labels<'_> {
    /// About how much room a label takes.
    fn room(&self, text: &str, style: &str) -> [f32; 2] {
        let s = self.map.scene().styles.get(style).cloned().unwrap_or_default();
        let letter = if s.capitals { 0.72 } else { 0.52 } + s.spacing;
        [text.chars().count() as f32 * s.size * letter * self.scale, s.size * self.scale * 1.1]
    }

    /// Puts a label at the first of these places that is free.
    fn put(&mut self, text: &str, style: &str, rotation: f32, places: impl IntoIterator<Item = Point>, fits: impl Fn(Rect) -> bool) -> bool {
        let [w, h] = self.room(text, style);
        let (sin, cos) = rotation.to_radians().sin_cos();
        let half = [(w * cos.abs() + h * sin.abs()) / 2.0, (w * sin.abs() + h * cos.abs()) / 2.0];
        let size = self.map.size();
        for at in places {
            let r = Rect { min: [at[0] - half[0], at[1] - half[1]], max: [at[0] + half[0], at[1] + half[1]] };
            let inside = (0..2).all(|i| r.min[i] > size[i] * 0.01 && r.max[i] < size[i] * 0.99);
            if !inside || self.taken.iter().any(|t| t.overlaps(&r)) || !fits(r) {
                continue;
            }
            self.taken.push(Rect { min: [r.min[0] - h * 0.3, r.min[1] - h * 0.45], max: [r.max[0] + h * 0.3, r.max[1] + h * 0.45] });
            let own = ((self.scale - 1.0).abs() > 0.05).then(|| {
                let mut s = self.map.scene().styles.get(style).cloned().unwrap_or_default();
                (s.size, s.outline_width) = (s.size * self.scale, s.outline_width * self.scale);
                s
            });
            self.out.push(Object { layer: self.layer, ..Object::new(Kind::Text(Text { text: text.into(), at, style: style.into(), own, rotation, curve: 0.0, path: vec![] })) });
            return true;
        }
        false
    }
}

/// The map as a coarse grid of cells.
struct Cells {
    step: f32,
    w: usize,
    h: usize,
    land: Vec<bool>,
    /// How far each land cell is from the sea.
    coast: Vec<f32>,
}

impl Cells {
    fn new(map: &Map, outline: Option<&[Point]>) -> (Cells, Vec<bool>) {
        let size = map.size();
        let step = generate::step(size);
        let (w, h) = ((size[0] / step).ceil() as usize, (size[1] / step).ceil() as usize);
        let mut c = Cells { step, w, h, land: vec![], coast: vec![] };
        let land = Land::of(map);
        c.land = (0..w * h).map(|i| land.contains(c.at(i))).collect();
        let sea: Vec<usize> = (0..w * h).filter(|i| !c.land[*i]).collect();
        c.coast = c.spread(&sea, |_, _, far| far).0;
        let wanted = (0..w * h).map(|i| c.land[i] && outline.is_none_or(|o| geometry::inside(c.at(i), o))).collect();
        (c, wanted)
    }

    fn at(&self, i: usize) -> Point {
        [((i % self.w) as f32 + 0.5) * self.step, ((i / self.w) as f32 + 0.5) * self.step]
    }

    fn index(&self, p: Point) -> usize {
        let on = |v: f32, n: usize| ((v / self.step).max(0.0) as usize).min(n - 1);
        on(p[1], self.h) * self.w + on(p[0], self.w)
    }

    fn around(&self, i: usize) -> impl Iterator<Item = usize> + use<> {
        let (x, y, w, h) = ((i % self.w) as isize, (i / self.w) as isize, self.w as isize, self.h as isize);
        (0..9).filter(|k| *k != 4).map(move |k| (x + k % 3 - 1, y + k / 3 - 1)).filter(move |(x, y)| (0..w).contains(x) && (0..h).contains(y)).map(move |(x, y)| (y * w + x) as usize)
    }

    /// The cheapest way from every cell to one of `goals`: what it costs, and the next cell on the way.
    /// `cost(from, to, length)` is for one step away from the goals; infinity closes the way.
    fn spread(&self, goals: &[usize], cost: impl Fn(usize, usize, f32) -> f32) -> (Vec<f32>, Vec<usize>) {
        let mut best = vec![f32::INFINITY; self.w * self.h];
        let mut next: Vec<usize> = (0..best.len()).collect();
        let mut todo = BinaryHeap::new();
        for g in goals {
            best[*g] = 0.0;
            todo.push((Reverse(0u64), *g));
        }
        while let Some((Reverse(c), i)) = todo.pop() {
            if c as f32 / 16.0 > best[i] + 0.1 {
                continue;
            }
            for j in self.around(i) {
                let d = best[i] + cost(i, j, distance(self.at(i), self.at(j)));
                if d < best[j] - 1e-3 {
                    (best[j], next[j]) = (d, i);
                    todo.push((Reverse((d * 16.0) as u64), j));
                }
            }
        }
        (best, next)
    }

    /// The best-scoring share of some cells, without specks.
    fn choose(&self, among: &[bool], share: f32, score: impl Fn(Point, usize) -> f32) -> Vec<bool> {
        let mut scored: Vec<(f32, usize)> = (0..among.len()).filter(|i| among[*i]).map(|i| (score(self.at(i), i), i)).collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut on = vec![false; among.len()];
        scored.iter().take((scored.len() as f32 * share).round() as usize).for_each(|(_, i)| on[*i] = true);
        (0..on.len()).map(|i| on[i] && self.around(i).filter(|j| on[*j]).count() >= 3).collect()
    }

    /// The cells of a mask, from its middle outwards.
    fn middle_out(&self, on: &[bool]) -> Vec<Point> {
        let mut all: Vec<Point> = (0..on.len()).filter(|i| on[*i]).map(|i| self.at(i)).collect();
        let n = all.len().max(1) as f32;
        let middle = [0, 1].map(|i| all.iter().map(|p| p[i]).sum::<f32>() / n);
        all.sort_by(|a, b| distance(*a, middle).total_cmp(&distance(*b, middle)));
        all
    }

    /// Numbers the connected regions of a mask from 1, largest first.
    fn regions(&self, on: &[bool]) -> Vec<u32> {
        let mut label = vec![0; on.len()];
        let mut sizes: Vec<(usize, u32)> = vec![];
        for start in 0..on.len() {
            if !on[start] || label[start] != 0 {
                continue;
            }
            let n = sizes.len() as u32 + 1;
            label[start] = n;
            let (mut todo, mut count) = (vec![start], 0);
            while let Some(i) = todo.pop() {
                count += 1;
                for j in self.around(i).filter(|j| on[*j]) {
                    if label[j] == 0 {
                        label[j] = n;
                        todo.push(j);
                    }
                }
            }
            sizes.push((count, n));
        }
        sizes.sort_by_key(|(count, n)| (Reverse(*count), *n));
        let mut rank = vec![0; sizes.len() + 1];
        sizes.iter().enumerate().for_each(|(i, (_, n))| rank[*n as usize] = i as u32 + 1);
        label.into_iter().map(|n| rank[n as usize]).collect()
    }

    /// Soft outlines around the cells of a mask.
    fn outlines(&self, on: &[bool]) -> Vec<Vec<Point>> {
        let (w, h) = (self.w + 4, self.h + 4);
        let value = |x: isize, y: isize| {
            let inside = (0..self.w as isize).contains(&x) && (0..self.h as isize).contains(&y);
            (inside && on[y as usize * self.w + x as usize]) as u8 as f32
        };
        let v: Vec<f32> = (0..w * h).map(|i| {
            let (x, y) = ((i % w) as isize - 2, (i / w) as isize - 2);
            (0..9).map(|k| value(x + k % 3 - 1, y + k / 3 - 1)).sum::<f32>() / 9.0 - 0.3
        }).collect();
        generate::contours(&v, w, h, |x, y| [(x as f32 - 1.5) * self.step, (y as f32 - 1.5) * self.step]).into_iter().filter(|r| generate::area(r) > self.step * self.step * 6.0).map(|r| {
            let mut tolerance = self.step * 0.15;
            let mut ring = geometry::simplify(&r, tolerance);
            while ring.len() > MAX_SHAPE_POINTS {
                tolerance *= 1.5;
                ring = geometry::simplify(&r, tolerance);
            }
            ring
        }).filter(|r| r.len() >= 3).collect()
    }
}

struct River {
    path: Vec<Point>,
    width: f32,
    line: Object,
}

/// What on the map stamps must keep away from: a path, and how far.
fn in_the_way(map: &Map) -> Vec<(Vec<Point>, f32, Rect)> {
    map.scene().objects.values().filter_map(|o| {
        let (path, by) = match &o.kind {
            Kind::Line(l) => (l.path(), l.width * 0.5 + 40.0),
            Kind::Stamp(s) => (vec![s.at], s.size * 0.5 + 25.0),
            _ => return None,
        };
        let r = Rect::around(&path, by)?;
        Some((path, by, r))
    }).collect()
}

impl Nature {
    pub fn check(&self) -> Result<(), String> {
        crate::unit("mountains", self.mountains)?;
        crate::unit("forests", self.forests)?;
        crate::within("scale", self.scale, 0.2, 4.0)?;
        crate::within("rivers", self.rivers as f32, 0.0, 40.0)?;
        crate::within("towns", self.towns as f32, 0.0, 60.0)?;
        if self.mountain_images.is_empty() || self.tree_images.is_empty() {
            return Err("give at least one image for mountains and one for trees".into());
        }
        if self.towns > 0 && self.town_images.is_empty() {
            return Err("give at least one image for towns".into());
        }
        Ok(())
    }

    /// The commands that add it to a map, only inside `outline` if there is one.
    pub fn commands(&self, map: &Map, outline: Option<&[Point]>) -> Result<Vec<Command>, String> {
        self.check()?;
        let (cells, wanted) = Cells::new(map, outline);
        if !wanted.contains(&true) {
            return Err("there is no land there to cover; draw or generate some first".into());
        }
        let size = map.size();
        let k = self.scale * (size[0].max(size[1]) / 8192.0).clamp(0.25, 1.0);
        let noise = |p: Point, wide: f32, salt: u32, octaves| fbm(p.map(|v| v / (wide * k) + 40.0), self.seed.wrapping_mul(31) ^ salt, octaves);
        let from_coast = |least: f32| -> Vec<bool> { (0..wanted.len()).map(|i| wanted[i] && cells.coast[i] > least * k).collect() };

        // Mountains follow ridges and prefer to be inland.
        let peaks = cells.choose(&from_coast(190.0), self.mountains * 0.45, |p, i| {
            1.0 - (noise(p, 2600.0, 0x11, 4) * 2.6).abs() + noise(p, 3800.0, 0x22, 3) * 0.9 + (cells.coast[i] / (1200.0 * k)).min(1.0) * 0.5
        });
        let rivers = self.rivers(&cells, &wanted, &peaks, k, &noise);
        let open: Vec<bool> = from_coast(90.0).iter().zip(&peaks).map(|(on, peak)| *on && !peak).collect();
        let woods = cells.choose(&open, self.forests * 0.7, |p, _| noise(p, 1700.0, 0x33, 4));

        let blocked = in_the_way(map);
        let towns = self.towns(&cells, &wanted, &peaks, &woods, &rivers, &blocked, k);
        let clear = |p: Point, size: f32| {
            let here = Rect { min: p, max: p };
            // Pictures are tallest in the middle, so they hide more of what is behind them.
            let up = [p[0], p[1] - size * 0.15];
            !rivers.iter().any(|r| geometry::distance_to_path(up, &r.path) < r.width * 0.5 + size * 0.42)
                && !blocked.iter().any(|(path, by, r)| r.overlaps(&here) && geometry::distance_to_path(p, path) < *by)
                && !towns.iter().any(|(at, town)| distance(p, *at) < (town + size) * 0.5)
        };
        let near = |label: &[u32], p: Point| {
            let i = cells.index(p);
            std::iter::once(i).chain(cells.around(i)).map(|j| label[j]).find(|n| *n != 0)
        };
        let stamps = |images: &[String], size: [f32; 2], gap: f32, salt: u64, accept: &dyn Fn(Point) -> bool| -> Vec<Object> {
            if images.is_empty() {
                return vec![];
            }
            let size = size.map(|v| v * k);
            let s = Scatter { images: images.to_vec(), spacing: gap * k, size, turn: 0.0, flip: true, seed: self.seed as u64 * 7919 + salt };
            let like = Object { layer: self.layer, ..Object::new(Kind::Stamp(Stamp { shadow: 0.2, ..Stamp::new(&images[0], [0.0; 2], size[0]) })) };
            s.stamps(&s.points(map.area(), &[], accept), &like)
        };
        let place = |o: &Object| if let Kind::Stamp(s) = &o.kind { (s.at, s.size) } else { ([0.0; 2], 0.0) };

        let ranges = cells.regions(&peaks);
        let forests = cells.regions(&woods);
        let tall = stamps(&self.mountain_images, [240.0, 400.0], 185.0, 1, &|p| ranges[cells.index(p)] != 0 && clear(p, 320.0 * k));
        let mountains: Vec<_> = tall.iter().map(place).collect();
        let hills = stamps(&self.hill_images, [130.0, 190.0], 230.0, 2, &|p| {
            let i = cells.index(p);
            ranges[i] == 0 && forests[i] == 0 && open[i] && near(&ranges, p).is_some() && clear(p, 160.0 * k)
                && mountains.iter().all(|(at, size)| distance(p, *at) > size * 0.55)
        });
        let trees = stamps(&self.tree_images, [88.0, 126.0], 66.0, 3, &|p| {
            forests[cells.index(p)] != 0 && clear(p, 110.0 * k) && mountains.iter().all(|(at, size)| distance(p, *at) > size * 0.5)
        });

        let mut out = vec![];
        for (texture, on, salt) in [(&self.forest_texture, &woods, 5), (&self.mountain_texture, &peaks, 9)] {
            if texture.is_empty() {
                continue;
            }
            for (i, points) in cells.outlines(on).into_iter().enumerate() {
                let style = PaintStyle { fill: Fill::texture(texture), opacity: 0.75, softness: 0.9 };
                let shape = Shape { points, rough: 0.7, rough_size: (190.0 * k).max(8.0), seed: self.seed.wrapping_mul(131).wrapping_add(salt * 1000 + i as u32) };
                out.push(Command::PaintShape { layer: crate::Layer::Land, style, shape });
            }
        }

        // One group for each range and forest, with names that aren't taken.
        let mut next = map.next_id();
        let taken: std::collections::BTreeSet<&str> = map.scene().objects.values().map(|o| o.name.as_str()).collect();
        let mut used: BTreeMap<&str, u32> = BTreeMap::new();
        let mut names = Names::new(self.seed as u64);
        taken.iter().for_each(|n| names.avoid(n));
        let mut name = |what: &'static str| loop {
            if self.names {
                break names.next(match what {
                    "River" => Named::River,
                    "Mountains" => Named::Mountains,
                    "Forest" => Named::Forest,
                    "Town" => Named::Town,
                    "Sea" => Named::Sea,
                    _ => Named::Kingdom,
                });
            }
            let n = used.entry(what).or_default();
            *n += 1;
            let name = format!("{what} {n}");
            if !taken.contains(name.as_str()) {
                break name;
            }
        };
        let mut labels = Labels { map, taken: vec![], layer: self.layer, scale: k.max(0.2), out: vec![] };
        let mut settled = vec![];
        for (i, (at, size)) in towns.iter().enumerate() {
            let most = self.town_images.len() - 1;
            let image = &self.town_images[if i == 0 { 0 } else if i * 2 <= towns.len() { 1.min(most) } else { most }];
            let title = name("Town");
            labels.taken.push(Rect::around(&[*at], size * 0.4).expect("one point has a middle"));
            if self.names {
                let style = if i == 0 { "City" } else { "Town" };
                let away = size * 0.5 + labels.room(&title, style)[1] * 0.45;
                labels.put(&title, style, 0.0, [[at[0], at[1] + away], [at[0], at[1] - away]], |_| true);
            }
            settled.push(Object { name: title, layer: self.layer, ..Object::new(Kind::Stamp(Stamp { shadow: 0.2, ..Stamp::new(image, *at, *size) })) });
        }
        if self.names {
            // The realm goes near the middle of the largest land, and seas where the most water is.
            let lands = cells.regions(&cells.land);
            let realm: Vec<bool> = (0..lands.len()).map(|i| lands[i] == 1 && wanted[i]).collect();
            labels.put(&name("Kingdom"), "Kingdom", 0.0, cells.middle_out(&realm), |_| true);
            if outline.is_none() {
                let shore: Vec<usize> = (0..cells.land.len()).filter(|i| cells.land[*i]).collect();
                // Far from land, yet not squeezed against the edge of the map.
                let mut away = cells.spread(&shore, |_, _, far| far).0;
                for (i, d) in away.iter_mut().enumerate() {
                    let p = cells.at(i);
                    *d = d.min(p[0].min(size[0] - p[0]).min(p[1].min(size[1] - p[1]) * 1.6));
                }
                let mut open: Vec<usize> = (0..away.len()).filter(|i| away[*i].is_finite() && away[*i] > 220.0 * k).collect();
                open.sort_by(|a, b| away[*b].total_cmp(&away[*a]));
                let mut seas: Vec<Point> = vec![];
                for _ in 0..2 {
                    let far = |p: &Point| seas.iter().all(|s| distance(*s, *p) > size[0].max(size[1]) * 0.4);
                    let places: Vec<Point> = open.iter().map(|i| cells.at(*i)).filter(far).collect();
                    let wet = |r: Rect| (0..=12).all(|x| [0.0, 0.5, 1.0].iter().all(|y| !cells.land[cells.index([r.min[0] + (r.max[0] - r.min[0]) * x as f32 / 12.0, r.min[1] + (r.max[1] - r.min[1]) * y])]));
                    if !labels.put(&name("Sea"), "Sea", 0.0, places, wet) {
                        break;
                    }
                    if let Some(Object { kind: Kind::Text(t), .. }) = labels.out.last() {
                        seas.push(t.middle());
                    }
                }
            }
        }
        let rivers: Vec<(River, String)> = rivers.into_iter().map(|r| (r, name("River"))).collect();
        let courses: Vec<(Vec<Point>, f32, String)> = rivers.iter().map(|(r, n)| (r.path.clone(), r.width, n.clone())).collect();
        let mut objects: Vec<Arc<Object>> = rivers.into_iter().map(|(r, name)| Arc::new(Object { name, layer: self.layer, ..r.line })).collect();
        objects.extend(settled.into_iter().map(Arc::new));
        for (what, label, placed) in [("Mountains", &ranges, [tall, hills].concat()), ("Forest", &forests, trees)] {
            let mut groups: BTreeMap<u32, Vec<Object>> = BTreeMap::new();
            for o in placed {
                groups.entry(near(label, place(&o).0).unwrap_or(1)).or_default().push(o);
            }
            for (region, members) in groups {
                let title = name(what);
                if self.names && region <= 5 && members.len() >= if what == "Forest" { 45 } else { 9 } {
                    let here: Vec<bool> = label.iter().map(|n| *n == region).collect();
                    labels.put(&title, "Region", 0.0, cells.middle_out(&here), |_| true);
                }
                objects.push(Arc::new(Object { id: next, name: title, layer: self.layer, ..Object::new(Kind::Group) }));
                objects.extend(members.into_iter().map(|o| Arc::new(Object { group: next, ..o })));
                next += 1;
            }
        }
        if self.names {
            for (path, width, title) in &courses {
                let long: f32 = path.windows(2).map(|w| distance(w[0], w[1])).sum();
                let [room, high] = labels.room(title, "River");
                if long < room * 1.6 || path.len() < 8 {
                    continue;
                }
                // Along the river, reading from left to right.
                for share in [0.55, 0.7, 0.4] {
                    let i = (path.len() as f32 * share) as usize;
                    let (a, b) = (path[i.saturating_sub(path.len() / 12 + 1)], path[(i + path.len() / 12 + 1).min(path.len() - 1)]);
                    let mut turn = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
                    turn = if turn > 90.0 { turn - 180.0 } else if turn < -90.0 { turn + 180.0 } else { turn };
                    let off = width * 0.5 + high * 0.75;
                    let (sin, cos) = turn.to_radians().sin_cos();
                    let places = [-1.0, 1.0].map(|side| [path[i][0] - sin * off * side, path[i][1] + cos * off * side]);
                    if labels.put(title, "River", turn, places, |_| true) {
                        break;
                    }
                }
            }
            objects.extend(labels.out.into_iter().map(Arc::new));
        }
        if !objects.is_empty() {
            out.push(Command::Add { objects });
        }
        if out.is_empty() { Err("the land there is too small for mountains, forests or rivers; try a smaller scale".into()) } else { Ok(out) }
    }

    /// Good places for towns: by rivers and the coast, away from mountains, forests and each other. With their sizes.
    #[allow(clippy::too_many_arguments)]
    fn towns(&self, cells: &Cells, wanted: &[bool], peaks: &[bool], woods: &[bool], rivers: &[River], blocked: &[(Vec<Point>, f32, Rect)], k: f32) -> Vec<(Point, f32)> {
        if self.towns == 0 {
            return vec![];
        }
        let mut rng = Rng::new(self.seed as u64 * 389 + 11);
        let mut good: Vec<(f32, Point)> = (0..wanted.len()).filter_map(|i| {
            let p = cells.at(i);
            if !wanted[i] || peaks[i] || cells.coast[i] < 120.0 * k || blocked.iter().any(|(path, by, _)| geometry::distance_to_path(p, path) < by + 100.0 * k) {
                return None;
            }
            let water = rivers.iter().map(|r| geometry::distance_to_path(p, &r.path) - r.width * 0.5).fold(f32::MAX, f32::min);
            if water < 105.0 * k {
                return None;
            }
            let mut score = rng.unit() * 0.9;
            score += if water < 230.0 * k { 1.0 } else { 0.0 };
            score += if cells.coast[i] < 300.0 * k { 0.5 } else { 0.0 };
            score -= if woods[i] { 0.6 } else { 0.0 };
            Some((score, p))
        }).collect();
        good.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<(Point, f32)> = vec![];
        for (_, p) in good {
            if out.len() == self.towns as usize {
                break;
            }
            if out.iter().all(|t| distance(t.0, p) > 950.0 * k) {
                let size = if out.is_empty() { 260.0 } else if out.len() * 2 <= self.towns as usize { 200.0 } else { 150.0 };
                out.push((p, size * k));
            }
        }
        out
    }

    /// Rivers start high up and take an easy way down to the sea, or into an earlier river.
    fn rivers(&self, cells: &Cells, wanted: &[bool], peaks: &[bool], k: f32, noise: &dyn Fn(Point, f32, u32, u32) -> f32) -> Vec<River> {
        let count = wanted.len();
        let mut goals: Vec<usize> = (0..count).filter(|i| !cells.land[*i]).collect();
        if goals.is_empty() {
            // Land all over: rivers leave the map instead.
            goals = (0..count).filter(|i| i % cells.w == 0 || i % cells.w == cells.w - 1 || i / cells.w == 0 || i / cells.w == cells.h - 1).collect();
        }
        // Sea at the edge of the grid can be far away or missing, so heights come from the goals themselves.
        let height = cells.spread(&goals, |_, _, far| far).0;
        let rough: Vec<f32> = (0..count).map(|i| 1.0 + (noise(cells.at(i), 420.0, 0x44, 3) + 0.6).max(0.0) * 2.4).collect();
        let score = |i: usize| height[i] + if peaks[i] { 900.0 * k } else { 0.0 } + noise(cells.at(i), 700.0, 0x55, 2) * 350.0 * k;
        let mut sources: Vec<usize> = (0..count).filter(|i| wanted[*i] && height[*i] > 480.0 * k).collect();
        sources.sort_by(|a, b| score(*b).total_cmp(&score(*a)));

        let mut rivers: Vec<River> = vec![];
        let mut owner: Vec<Option<usize>> = vec![None; count];
        let mut closed = vec![false; count];
        let mut wet: Vec<Point> = vec![];
        while rivers.len() < self.rivers as usize {
            let Some(at) = sources.iter().position(|i| wet.iter().all(|p| distance(*p, cells.at(*i)) > 850.0 * k)) else { break };
            sources.drain(..at);
            let source = sources[0];
            let (cost, next) = cells.spread(&goals, |a, b, far| {
                if closed[b] { f32::INFINITY } else { far * rough[b] + (height[a] - height[b]).max(0.0) * 3.0 }
            });
            wet.push(cells.at(source));
            if !cost[source].is_finite() {
                continue;
            }
            let mut way = vec![source];
            while next[way[way.len() - 1]] != way[way.len() - 1] {
                way.push(next[way[way.len() - 1]]);
            }
            let end = way[way.len() - 1];
            let joins = owner[end];
            let mut rng = Rng::new(self.seed as u64 * 101 + rivers.len() as u64);
            let last = way.len() - 1;
            let mut points: Vec<Point> = way.iter().enumerate().filter(|(i, _)| i % 3 == 0 && i + 2 < last || *i == last).map(|(i, c)| {
                let loose = if i == last { 0.0 } else { 0.4 };
                cells.at(*c).map(|v| v + rng.range(-loose, loose) * cells.step)
            }).collect();
            if let (Some(j), Some(p)) = (joins, points.last_mut()) {
                let to = cells.at(end);
                *p = rivers[j].path.iter().copied().min_by(|a, b| distance(*a, to).total_cmp(&distance(*b, to))).unwrap_or(to);
            }
            if points.len() < 2 {
                continue;
            }
            let width = if joins.is_some() { 17.0 } else { 27.0 } * k.max(0.3);
            let usual = RouteKind::River.line();
            let line = Line { points: intent::wind(&points, 0.32, self.seed as u64 + rivers.len() as u64), width, outline_width: usual.outline_width * k.min(1.0), clip_to_land: joins.is_none(), ..usual };
            let path = line.path();
            // Others may join it, except right at its start.
            for (i, c) in way.iter().enumerate() {
                if owner[*c].is_some() || !cells.land[*c] {
                    continue;
                }
                if i * 4 < way.len() {
                    closed[*c] = true;
                } else {
                    owner[*c] = Some(rivers.len());
                    goals.push(*c);
                }
            }
            wet.extend(way.iter().map(|c| cells.at(*c)));
            rivers.push(River { path, width, line: Object::new(Kind::Line(line)) });
        }
        rivers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LandOp, StepInfo, USUAL_SIZE};

    fn count(map: &Map, what: &str) -> usize {
        map.scene().objects.values().filter(|o| o.name.starts_with(what)).count()
    }

    #[test]
    fn everything_lands_on_land_and_rivers_reach_the_sea() {
        for (seed, size) in [(1, USUAL_SIZE), (2, [8192.0, 4096.0]), (3, [4608.0, 8192.0]), (4, [2048.0, 2048.0])] {
            let mut map = Map::sized("Test", size).unwrap();
            let long = size[0].max(size[1]);
            map.apply_all(generate::Land { seed, size: (long * 0.4).max(400.0), ..Default::default() }.commands(size, true).unwrap()).unwrap();
            let nature = Nature { seed, ..Nature::default() };
            let commands = nature.commands(&map, None).unwrap();
            assert_eq!(commands, nature.commands(&map, None).unwrap(), "the same seed gives the same result");
            map.apply_step(commands, StepInfo::default()).unwrap();
            assert!(count(&map, "Mountains") > 0 && count(&map, "Forest") > 0 && count(&map, "River") > 0, "{size:?}");
            let land = Land::of(&map);
            let (mut stamps, mut wet) = (0, 0);
            for o in map.scene().objects.values() {
                match &o.kind {
                    Kind::Stamp(s) => {
                        stamps += 1;
                        wet += !land.contains(s.at) as usize;
                    }
                    Kind::Line(l) => {
                        let end = l.points[l.points.len() - 1];
                        let others = map.scene().objects.values().filter(|x| x.id != o.id);
                        let joins = others.filter_map(|x| if let Kind::Line(m) = &x.kind { Some(m.path()) } else { None }).any(|p| geometry::distance_to_path(end, &p) < 2.0);
                        assert!(joins || !land.contains(end), "{} ends on dry land", o.name);
                    }
                    _ => {}
                }
            }
            assert!(stamps > 60 && wet * 50 < stamps, "{wet} of {stamps} stamps are in the sea at {size:?}");
        }
    }

    #[test]
    fn a_world_has_towns_on_dry_land_and_names_that_dont_overlap() {
        for (seed, size) in [(3, USUAL_SIZE), (8, [4096.0, 4096.0]), (12, [8192.0, 4096.0])] {
            let mut map = Map::sized("Test", size).unwrap();
            map.apply_all(generate::Land { seed, ..Default::default() }.commands(size, true).unwrap()).unwrap();
            map.apply_step(Nature::world(seed).commands(&map, None).unwrap(), StepInfo::default()).unwrap();
            let (land, scene) = (Land::of(&map), map.scene());
            let towns: Vec<_> = scene.objects.values().filter_map(|o| match &o.kind {
                Kind::Stamp(s) if ["castle", "town", "village"].contains(&s.image.as_str()) => Some((s.at, o.name.clone())),
                _ => None,
            }).collect();
            assert!(towns.len() >= 3 && towns.iter().all(|(at, name)| land.contains(*at) && !name.is_empty()), "{size:?}: {towns:?}");
            assert_eq!(world_seed(&world(&Map::sized("New", size).unwrap(), seed, Nature::world(seed)).unwrap().1), Some(seed));
            let labels = scene.objects.values().filter(|o| matches!(o.kind, Kind::Text(_))).count();
            assert!(labels > towns.len(), "more than towns are labelled at {size:?}");
        }
    }

    #[test]
    fn it_stays_inside_an_area_and_off_the_sea() {
        let mut map = Map::new("Test");
        assert!(Nature::default().commands(&map, None).unwrap_err().contains("no land"));
        map.apply(Command::land_everywhere(LandOp::Add, map.size())).unwrap();
        let area = Shape::rectangle([1000.0, 1000.0], [4000.0, 4000.0]);
        let commands = Nature { rivers: 0, ..Nature::default() }.commands(&map, Some(&area)).unwrap();
        map.apply_step(commands, StepInfo::default()).unwrap();
        let inside = Rect { min: [900.0; 2], max: [4100.0; 2] };
        let stamps: Vec<_> = map.scene().objects.values().filter(|o| matches!(o.kind, Kind::Stamp(_))).collect();
        assert!(stamps.len() > 50);
        assert!(stamps.iter().all(|o| o.points().iter().all(|p| inside.overlaps(&Rect { min: *p, max: *p }))));
        // With land everywhere, rivers run off the map.
        assert!(Nature::default().commands(&map, None).is_ok());
    }
}
