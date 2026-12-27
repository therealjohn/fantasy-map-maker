//! Small geometry helpers.

pub type Point = [f32; 2];

pub fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub fn distance_to_segment(p: Point, a: Point, b: Point) -> f32 {
    along_segment(p, a, b).1
}

/// How far along a segment its nearest point is, from 0 to 1, and how far away that is.
pub fn along_segment(p: Point, a: Point, b: Point) -> (f32, f32) {
    let (ab, ap) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let t = ((ap[0] * ab[0] + ap[1] * ab[1]) / (ab[0] * ab[0] + ab[1] * ab[1]).max(1e-6)).clamp(0.0, 1.0);
    (t, (ap[0] - ab[0] * t).hypot(ap[1] - ab[1] * t))
}

pub fn distance_to_path(p: Point, path: &[Point]) -> f32 {
    match path {
        [] => f32::INFINITY,
        [a] => distance(p, *a),
        _ => path.windows(2).map(|w| distance_to_segment(p, w[0], w[1])).fold(f32::INFINITY, f32::min),
    }
}

/// True if a point is inside a closed outline.
pub fn inside(p: Point, outline: &[Point]) -> bool {
    let mut odd = false;
    let Some(mut b) = outline.last().copied() else { return false };
    for &a in outline {
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            odd = !odd;
        }
        b = a;
    }
    odd
}

/// Removes points that hardly change a path's shape. `closed` paths keep at least 3 points.
pub fn simplify(path: &[Point], tolerance: f32) -> Vec<Point> {
    if path.len() < 3 {
        return path.to_vec();
    }
    let mut keep = vec![false; path.len()];
    (keep[0], keep[path.len() - 1]) = (true, true);
    let mut todo = vec![(0, path.len() - 1)];
    while let Some((a, b)) = todo.pop() {
        let far = (a + 1..b).map(|i| (distance_to_segment(path[i], path[a], path[b]), i)).max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((d, i)) = far.filter(|(d, _)| *d > tolerance) {
            debug_assert!(d.is_finite());
            keep[i] = true;
            todo.extend([(a, i), (i, b)]);
        }
    }
    path.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// A smooth curve through every point, as short straight pieces.
pub fn smooth(points: &[Point], closed: bool) -> Vec<Point> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let at = |i: isize| -> Point {
        if closed {
            return points[i.rem_euclid(n as isize) as usize];
        }
        // Past the ends, carry on in a straight line.
        let mirror = |a: Point, b: Point| [a[0] * 2.0 - b[0], a[1] * 2.0 - b[1]];
        match i {
            -1 => mirror(points[0], points[1]),
            i if i as usize == n => mirror(points[n - 1], points[n - 2]),
            i => points[i as usize],
        }
    };
    let spans = if closed { n } else { n - 1 };
    let mut out = vec![points[0]];
    for i in 0..spans as isize {
        let [a, b, c, d] = [at(i - 1), at(i), at(i + 1), at(i + 2)];
        // Spacing by the square root of distance keeps the curve from looping at uneven points.
        let gap = |p: Point, q: Point| distance(p, q).sqrt().max(1e-3);
        let (ab, bc, cd) = (gap(a, b), gap(b, c), gap(c, d));
        let steps = ((distance(b, c) / 6.0) as usize).clamp(4, 48);
        for s in 1..=steps {
            let t = s as f32 / steps as f32;
            let slope = |k: usize| {
                let into = (b[k] - a[k]) / ab - (c[k] - a[k]) / (ab + bc) + (c[k] - b[k]) / bc;
                let out = (c[k] - b[k]) / bc - (d[k] - b[k]) / (bc + cd) + (d[k] - c[k]) / cd;
                (into * bc, out * bc)
            };
            let p = |k: usize| {
                let (m0, m1) = slope(k);
                let (t2, t3) = (t * t, t * t * t);
                (2.0 * t3 - 3.0 * t2 + 1.0) * b[k] + (t3 - 2.0 * t2 + t) * m0 + (3.0 * t2 - 2.0 * t3) * c[k] + (t3 - t2) * m1
            };
            out.push([p(0), p(1)]);
        }
    }
    if closed {
        out.pop(); // the same as the first
    }
    out
}

/// Inside an odd number of outlines, so that an outline within another is a hole.
pub fn inside_rings(p: Point, rings: &[Vec<Point>]) -> bool {
    rings.iter().filter(|r| inside(p, r)).count() % 2 == 1
}

pub fn turn(p: Point, degrees: f32) -> Point {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [p[0] * cos - p[1] * sin, p[0] * sin + p[1] * cos]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Combine {
    Join,
    Subtract,
    Overlap,
}

/// Joins two filled regions, cuts one out of the other, or keeps only where they overlap.
pub fn combine(a: &[Vec<Point>], b: &[Vec<Point>], how: Combine) -> Vec<Vec<Point>> {
    use i_overlay::{core::{fill_rule::FillRule, overlay_rule::OverlayRule}, float::single::SingleFloatOverlay};
    let rule = match how {
        Combine::Join => OverlayRule::Union,
        Combine::Subtract => OverlayRule::Difference,
        Combine::Overlap => OverlayRule::Intersect,
    };
    a.to_vec().overlay(&b.to_vec(), rule, FillRule::EvenOdd).into_iter().flatten().collect()
}
