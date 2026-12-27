//! Lines with map coordinates, drawn over a view so that people and agents can point at places.

use map_core::Rect;

/// Digits 0 to 9, five rows of three bits each.
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7], [2, 6, 2, 2, 7], [7, 1, 7, 4, 7], [7, 1, 7, 1, 7], [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7], [7, 4, 7, 5, 7], [7, 1, 1, 2, 2], [7, 5, 7, 5, 7], [7, 5, 7, 1, 7],
];

struct Picture<'a> {
    rgb: &'a mut [u8],
    w: usize,
    h: usize,
}

impl Picture<'_> {
    fn mix(&mut self, x: usize, y: usize, color: u8, amount: f32) {
        if x < self.w && y < self.h {
            for c in &mut self.rgb[(y * self.w + x) * 3..][..3] {
                *c = (*c as f32 * (1.0 - amount) + color as f32 * amount) as u8;
            }
        }
    }

    fn number(&mut self, x: usize, y: usize, n: u32, scale: usize) {
        let digits: Vec<usize> = n.to_string().bytes().map(|b| (b - b'0') as usize).collect();
        for dy in 0..7 * scale {
            for dx in 0..(digits.len() * 4 + 1) * scale {
                self.mix(x + dx, y + dy, 0, 0.65);
            }
        }
        for (i, d) in digits.iter().enumerate() {
            for p in 0..15 * scale * scale {
                let (px, py) = (p % (3 * scale), p / (3 * scale));
                if DIGITS[*d][py / scale] >> (2 - px / scale) & 1 == 1 {
                    self.mix(x + (i * 4 + 1) * scale + px, y + scale + py, 255, 1.0);
                }
            }
        }
    }
}

/// Distance between lines: the roundest number giving about eight across.
fn spacing(width: f32) -> f32 {
    [50.0, 100.0, 200.0, 250.0, 500.0, 1000.0].into_iter().find(|s| width / s <= 10.0).unwrap_or(1000.0)
}

pub fn draw(rgb: &mut [u8], w: usize, view: Rect, ppu: f32) {
    let h = rgb.len() / 3 / w;
    let mut p = Picture { rgb, w, h };
    let step = spacing(view.max[0] - view.min[0]);
    let scale = (w / 500).clamp(1, 6);
    let lines = |axis: usize| {
        let first = (view.min[axis] / step).ceil() as u32;
        (first..).map(move |i| i as f32 * step).take_while(move |v| *v <= view.max[axis]).map(move |v| (v as u32, ((v - view.min[axis]) * ppu) as usize))
    };
    for (_, x) in lines(0) {
        (0..h).for_each(|y| p.mix(x, y, if y / 6 % 2 == 0 { 255 } else { 0 }, 0.45));
    }
    for (_, y) in lines(1) {
        (0..w).for_each(|x| p.mix(x, y, if x / 6 % 2 == 0 { 255 } else { 0 }, 0.45));
    }
    lines(0).for_each(|(n, x)| p.number(x + 2, 2, n, scale));
    lines(1).filter(|(_, y)| *y > 8 * scale).for_each(|(n, y)| p.number(2, y + 2, n, scale));
}
