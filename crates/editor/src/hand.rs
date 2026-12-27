//! Steadies the hand while drawing, and follows how hard a pen is pressed.

use crate::theme::{Units, setting};
use eframe::egui::*;
use map_core::{LEAST_PRESSURE, geometry::{Point, distance}};

/// How far the brush trails behind the pointer at full smoothing, in screen points.
const LONGEST: f32 = 140.0;

pub struct Hand {
    /// 0 follows the pointer exactly.
    pub smoothing: f32,
    /// Lets a pen's pressure change the size of the brush.
    pub pen_size: bool,
    /// Where the brush is, which trails behind the pointer.
    brush: Option<Point>,
    pointer: Point,
    /// How hard the pen is pressed. None for a mouse.
    force: Option<f32>,
}

impl Default for Hand {
    fn default() -> Self {
        Hand { smoothing: 0.0, pen_size: true, brush: None, pointer: [0.0; 2], force: None }
    }
}

impl Hand {
    pub fn touch(&mut self, force: Option<f32>, phase: TouchPhase) {
        self.force = if matches!(phase, TouchPhase::End | TouchPhase::Cancel) { None } else { force };
    }

    /// Share of the brush size to draw with now.
    pub fn press(&self) -> f32 {
        // Light touches count for a bit more, because few people press a pen all the way down.
        self.force.filter(|_| self.pen_size).map_or(1.0, |f| f.clamp(0.0, 1.0).powf(0.7).max(LEAST_PRESSURE))
    }

    pub fn at(&self) -> Option<Point> {
        self.brush
    }

    pub fn start(&mut self, at: Point) {
        (self.brush, self.pointer) = (Some(at), at);
    }

    /// Follows the pointer as if pulling the brush by a string, and adds where the brush went.
    pub fn follow(&mut self, to: Point, zoom: f32, out: &mut Vec<(Point, f32)>) {
        let press = self.press();
        let string = self.smoothing * LONGEST / zoom;
        let (from, Some(mut brush)) = (self.pointer, self.brush) else { return };
        self.pointer = to;
        if string <= 0.0 {
            self.brush = Some(to);
            return out.push((to, press));
        }
        // Short steps, so that the path doesn't depend on how often the mouse reports.
        let steps = (distance(from, to) / (string * 0.2)).ceil().clamp(1.0, 200.0) as usize;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let p = [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t];
            let far = distance(brush, p);
            if far > string {
                let k = 1.0 - string / far;
                brush = [brush[0] + (p[0] - brush[0]) * k, brush[1] + (p[1] - brush[1]) * k];
                out.push((brush, press));
            }
        }
        self.brush = Some(brush);
    }

    /// Brings the brush to where the pointer was let go.
    pub fn catch_up(&mut self, to: Point, out: &mut Vec<(Point, f32)>) {
        if self.brush.take().is_some_and(|b| b != to) && self.smoothing > 0.0 {
            let press = out.last().map_or(self.press(), |l| l.1);
            out.push((to, press));
        }
    }

    pub fn controls(&mut self, ui: &mut Ui) {
        setting(ui, "Smoothing", &mut self.smoothing, 0.0..=1.0, Units::Percent).on_hover_text("The brush trails behind the pointer, which evens out a shaky hand");
        ui.checkbox(&mut self.pen_size, "Pen pressure changes the size").on_hover_text("For drawing tablets. A mouse always draws at full size");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothing_evens_out_a_shaky_line_and_still_arrives() {
        let shaky: Vec<Point> = (0..200).map(|i| [i as f32 * 10.0, if i % 2 == 0 { 15.0 } else { -15.0 }]).collect();
        let wobble = |smoothing| {
            let mut hand = Hand { smoothing, ..Hand::default() };
            let mut out = vec![];
            hand.start(shaky[0]);
            shaky[1..].iter().for_each(|p| hand.follow(*p, 1.0, &mut out));
            hand.catch_up(shaky[199], &mut out);
            assert_eq!(out.last().map(|l| l.0), Some(shaky[199]));
            let ups: Vec<f32> = out[..out.len() - 1].windows(2).map(|w| (w[1].0[1] - w[0].0[1]).abs()).collect();
            ups.iter().sum::<f32>()
        };
        assert!(wobble(0.5) < wobble(0.0) * 0.25, "{} and {}", wobble(0.5), wobble(0.0));
    }
}
