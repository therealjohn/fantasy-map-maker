//! Reads points and areas written as map units, percentages or the names of things on the map.

use map_core::{Map, Rect, geometry::Point, intent::Which};

/// For a map of this size, `n` numbers that take turns along x and y, such as "100,200" or "50%,25%".
pub fn numbers(s: &str, n: usize, size: [f32; 2]) -> Result<Vec<f32>, String> {
    let s = s.trim();
    let inner = s.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(s); // as programs write lists
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    let read = |(i, p): (usize, &&str)| match p.strip_suffix('%') {
        Some(v) => v.trim().parse::<f32>().ok().map(|v| v / 100.0 * size[i % 2]),
        None => p.parse().ok(),
    };
    let v: Option<Vec<f32>> = parts.iter().enumerate().map(read).collect();
    v.filter(|v| v.len() == n && v.iter().all(|x| x.is_finite())).ok_or_else(|| format!("\"{s}\" should be {n} numbers with commas between them"))
}

/// Room around a named thing, so that its surroundings show.
const ROOM: f32 = 0.15;

/// "x,y,width,height", or the name of a place or object.
pub fn read(map: &Map, s: &str) -> Result<Rect, String> {
    let [width, height] = map.size();
    if let Ok(v) = numbers(s, 4, map.size()) {
        let [x, y, w, h] = v[..] else { unreachable!("four numbers were asked for") };
        if x < 0.0 || y < 0.0 || w <= 0.0 || h <= 0.0 || x + w > width + 0.5 || y + h > height + 0.5 {
            return Err(format!("an area is x,y,width,height in map units, inside {width} by {height}"));
        }
        return Ok(Rect { min: [x, y], max: [(x + w).min(width), (y + h).min(height)] });
    }
    let place = map.scene().places.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)).map(|p| p.1.clone());
    let points: Vec<Point> = match place {
        Some(outline) => outline,
        None => {
            let which = Which { ids: vec![], names: vec![s.into()] };
            let found = map.find_objects(&which).map_err(|_| format!("\"{s}\" isn't an area (x,y,width,height), or the name of a place or object on the map"))?;
            found.iter().flat_map(|o| o.points()).collect()
        }
    };
    let r = Rect::around(&points, 0.0).ok_or("that has no size")?;
    let by = ((r.max[0] - r.min[0]).max(r.max[1] - r.min[1]) * ROOM).max(400.0);
    Ok(Rect { min: r.min.map(|v| (v - by).max(0.0)), max: [(r.max[0] + by).min(width), (r.max[1] + by).min(height)] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_can_be_numbers_percentages_or_names() {
        let mut map = Map::new("Test");
        assert_eq!(read(&map, "0,0,50%,100%"), Ok(Rect { min: [0.0; 2], max: [4096.0, 6144.0] }));
        assert_eq!(read(&map, "100, 200, 300, 400"), Ok(Rect { min: [100.0, 200.0], max: [400.0, 600.0] }));
        assert_eq!(read(&map, "[100, 200, 300, 400]"), read(&map, "100,200,300,400"));
        assert!(read(&map, "[[1, 2], [3, 4]]").is_err(), "two corners aren't a corner and a size");
        assert!(read(&map, "0,0,9000,10").is_err() && read(&map, "north").is_err());
        map.apply(map_core::Command::Place { name: "North".into(), outline: vec![[1000.0, 1000.0], [2000.0, 1000.0], [2000.0, 2000.0]] }).unwrap();
        assert_eq!(read(&map, "north"), Ok(Rect { min: [600.0, 600.0], max: [2400.0, 2400.0] }));
    }
}
