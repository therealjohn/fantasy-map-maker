//! A sharp picture of just the visible area, used when zoomed in past the editing size.
//! It is drawn a little at a time once the view stops moving, so nothing freezes.
//! Until it is ready, the whole-map picture shows through, enlarged.

use eframe::egui::*;
use map_core::Map;
use map_render::{Canvas, Gpu, Show, Use};
use std::{sync::Arc, thread::JoinHandle, time::{Duration, Instant}};

const SETTLE: Duration = Duration::from_millis(100);
/// Fewest and most commands to draw per frame. The number adapts to keep frames on time.
const PER_FRAME: (usize, usize) = (8, 200);
const SLOW_FRAME: f32 = 0.020;

/// The visible part of the map. `size` and `left_top` are in map units.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct View {
    /// Screen pixels per map unit.
    pub ppu: f32,
    pub left_top: [f32; 2],
    pub size: Vec2,
}

struct Picture {
    canvas: Canvas,
    view: View,
    drawn: usize,
}

#[derive(Default)]
pub struct CloseUp {
    per_frame: usize,
    shown: Option<Picture>,
    next: Option<Picture>,
    /// Reserving graphics memory can take 70 ms, so it happens in the background.
    preparing: Option<JoinHandle<(View, Canvas)>>,
    last_view: Option<(View, Instant)>,
}

fn free(p: &mut Option<Picture>) {
    if let Some(p) = p.take() {
        // Giving back this much graphics memory can take 70 ms. Once the graphics card has
        // finished with the picture, the last owner does that work, so make that a background thread.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(p.canvas);
        });
    }
}

impl CloseUp {
    /// The canvas on screen, which must follow every change to the map.
    pub fn canvas(&mut self) -> Option<&mut Canvas> {
        self.shown.as_mut().map(|p| &mut p.canvas)
    }

    pub fn clear(&mut self) {
        free(&mut self.shown);
        self.stop_redraw();
    }

    /// The map is about to change, so a half-drawn picture is out of date.
    pub fn stop_redraw(&mut self) {
        free(&mut self.next);
    }

    /// The canvas to show over the whole-map picture.
    pub fn shown(&self) -> Option<&Canvas> {
        self.shown.as_ref().map(|p| &p.canvas)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, ctx: &Context, gpu: &Arc<Gpu>, map: &Map, show: Show, view: View, wanted: bool, busy: bool) {
        if !wanted {
            return self.clear();
        }
        if self.last_view.is_none_or(|(v, _)| v != view) {
            self.last_view = Some((view, Instant::now()));
            self.stop_redraw();
        }
        if busy || self.shown.as_ref().is_some_and(|p| p.view == view) {
            return;
        }
        let still_for = self.last_view.map_or(Duration::ZERO, |(_, t)| t.elapsed());
        if still_for < SETTLE {
            return ctx.request_repaint_after(SETTLE - still_for);
        }
        if self.next.is_none() {
            match self.preparing.take() {
                Some(job) if !job.is_finished() => self.preparing = Some(job),
                Some(job) => {
                    let (made_for, mut canvas) = job.join().expect("preparing a canvas never panics");
                    // The view may have moved on while this was being prepared.
                    if made_for == view && canvas.has_room_for(&map.look()) {
                        canvas.set_show(gpu, show);
                        self.per_frame = 20;
                        self.next = Some(Picture { canvas, view, drawn: 0 });
                    }
                }
                None => self.preparing = prepare(ctx, gpu, map, view),
            }
            if self.preparing.is_some() {
                return; // finishing wakes the window
            }
        }
        let count = map.commands().len();
        if let Some(p) = &mut self.next {
            // The last command gets its own frame, because finishing the picture is the heaviest part.
            let slow = ctx.input(|i| i.unstable_dt) > SLOW_FRAME;
            let next = if slow { self.per_frame / 2 } else { self.per_frame + 6 };
            self.per_frame = next.clamp(PER_FRAME.0, PER_FRAME.1);
            let last = if p.drawn + 1 < count { count - 1 } else { count };
            let to = (p.drawn + self.per_frame).min(last);
            p.canvas.draw_part(gpu, map, p.drawn..to);
            p.drawn = to;
            if to == count {
                free(&mut self.shown);
                self.shown = self.next.take();
            }
        }
        ctx.request_repaint();
    }
}

/// The visible area in whole pixels at this scale, so it lands exactly on screen pixels.
/// None if no part of the map is visible.
fn visible(view: View, [w, h]: [f32; 2]) -> Option<[u32; 4]> {
    let range = |from: f32, size: f32, most: f32| {
        let a = (from.max(0.0) * view.ppu).round();
        let b = ((from + size).min(most) * view.ppu).round();
        (b - a >= 1.0).then_some((a, b))
    };
    let (x0, x1) = range(view.left_top[0], view.size.x, w)?;
    let (y0, y1) = range(view.left_top[1], view.size.y, h)?;
    Some([x0, y0, x1 - x0, y1 - y0].map(|v| v as u32))
}

fn prepare(ctx: &Context, gpu: &Arc<Gpu>, map: &Map, view: View) -> Option<JoinHandle<(View, Canvas)>> {
    let [x, y, w, h] = visible(view, map.size())?;
    let (gpu, look, ctx) = (gpu.clone(), map.look(), ctx.clone());
    Some(std::thread::spawn(move || {
        let mut canvas = Canvas::new(&gpu, &look, view.ppu, w, h, Use::CloseUp);
        canvas.move_to(&gpu, x, y);
        ctx.request_repaint();
        (view, canvas)
    }))
}
