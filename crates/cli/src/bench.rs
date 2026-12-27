//! Speed measurements, checked against the targets below. Each figure
//! includes waiting for the graphics card to finish, so it is the full cost of an update.

use map_core::{Command, Fill, LandOp, Layer, PaintStyle, Shape, Stroke, demo};
use map_render::{Canvas, Gpu, Show, Use, library::Library, stage::{Frame, Stage}};
use serde_json::{Value, json};
use std::time::Instant;

#[derive(Default)]
struct Report {
    results: serde_json::Map<String, Value>,
    missed: Vec<String>,
}

impl Report {
    /// `target` applies to the slowest sample.
    fn add(&mut self, name: &str, target: f64, mut ms: Vec<f64>) {
        ms.sort_by(f64::total_cmp);
        let at = |q: f64| (ms[((ms.len() - 1) as f64 * q).round() as usize] * 100.0).round() / 100.0;
        if at(1.0) > target {
            self.missed.push(format!("{name}: {} ms, target {target} ms", at(1.0)));
        }
        self.results.insert(name.into(), json!({ "median_ms": at(0.5), "p95_ms": at(0.95), "worst_ms": at(1.0), "target_ms": target }));
    }
}

fn time(gpu: &Gpu, f: impl FnOnce()) -> f64 {
    let t = Instant::now();
    f();
    gpu.wait();
    t.elapsed().as_secs_f64() * 1000.0
}

/// A quick mouse drag: 120 updates, each moving 60 map units.
fn drag(gpu: &Gpu, canvas: &mut Canvas, like: &Command, index: usize) -> (Vec<f64>, f64) {
    canvas.begin_stroke(gpu, like);
    let updates = (0..120).map(|i| {
        let t = i as f32;
        let p = [1000.0 + (t * 60.0) % 6200.0, 3000.0 + (t * 0.21).sin() * 1500.0];
        time(gpu, || canvas.extend_stroke(gpu, &[p], &[]))
    });
    (updates.collect(), time(gpu, || { canvas.end_stroke(gpu, index); }))
}

pub fn run(gpu: &Gpu) -> Result<Value, String> {
    let mut map = demo::heavy(7, 2000);
    let count = map.commands().len();
    let mut canvas = Canvas::whole_map(gpu, &map, 4096, Use::Screen);
    canvas.draw(gpu, &map); // first use warms up the driver
    gpu.wait();
    let mut r = Report::default();
    r.add("draw_whole_map", 2000.0, (0..5).map(|_| time(gpu, || canvas.draw(gpu, &map))).collect());

    let mut undo = |canvas: &mut Canvas, n: usize| -> Vec<f64> {
        (0..n).map(|_| time(gpu, || {
            let c = map.undo().map(<[_]>::to_vec).expect("the map has 2,000 steps");
            canvas.undo(gpu, &map, &c);
        })).collect()
    };
    r.add("undo_recent_50", 50.0, undo(&mut canvas, 50));
    undo(&mut canvas, 10);
    r.add("undo_older", 250.0, undo(&mut canvas, 50));
    r.add("redo", 50.0, (0..50).map(|_| time(gpu, || {
        map.redo();
        canvas.add(gpu, &map, map.commands().len() - 1);
    })).collect());
    while map.redo().is_some() {}

    // What an agent might send at once.
    let mut batch = demo::heavy(9, 230).commands()[30..].to_vec();
    batch.truncate(200);
    let from = map.commands().len();
    map.apply_step(batch, Default::default())?;
    r.add("add_200_command_batch", 250.0, vec![time(gpu, || canvas.add(gpu, &map, from))]);
    let taken = map.undo_many(1);
    r.add("undo_200_command_batch", 250.0, vec![time(gpu, || canvas.undo(gpu, &map, &taken))]);

    // Zooming in: a new sharp picture of the visible area at 400%.
    r.add("sharpen_after_zoom", 250.0, (0..8).map(|i| time(gpu, || {
        let mut close = Canvas::new(gpu, &map.look(), 2.0, 2048, 1700, Use::CloseUp);
        close.move_to(gpu, 2500 + i * 1000, 4000);
        close.draw(gpu, &map);
    })).collect());

    let mut look = map.look();
    r.add("coast_slider", 50.0, (0..30).map(|i| {
        look.coast.shallows = 100.0 + i as f32 * 10.0;
        time(gpu, || canvas.set_look(gpu, &map, &look))
    }).collect());
    canvas.set_look(gpu, &map, &map.look());
    gpu.wait();
    r.add("land_shape", 100.0, (0..10).map(|i| {
        let points = Shape::ellipse([500.0, 500.0], [3000.0 + i as f32 * 400.0, 5000.0]);
        map.apply(Command::LandShape { op: LandOp::Add, shape: Shape { points, rough: 0.8, rough_size: 250.0, seed: i } }).expect("a valid shape");
        time(gpu, || canvas.add(gpu, &map, map.commands().len() - 1))
    }).collect());
    while map.commands().len() > count {
        map.undo();
    }

    // The hardest case: the widest coast, zoomed in to 800%.
    let mut wide = map.look();
    wide.coast.shallows = 400.0;
    let mut close = Canvas::new(gpu, &wide, 4.0, 2048, 1700, Use::CloseUp);
    close.move_to(gpu, 14000, 11000);
    close.draw(gpu, &map);
    close.set_look(gpu, &map, &wide);
    gpu.wait();
    let brush = Command::Land { op: LandOp::Add, stroke: Stroke { points: vec![], radius: 60.0, rough: 0.8, rough_size: None, seed: 5, pressure: vec![] } };
    close.begin_stroke(gpu, &brush);
    r.add("land_update_wide_coast_800_percent", 16.0, (0..100).map(|i| {
        let t = i as f32;
        time(gpu, || close.extend_stroke(gpu, &[[3550.0 + t * 4.0, 2950.0 + (t * 0.21).sin() * 150.0]], &[]))
    }).collect());
    drop(close);

    canvas.draw(gpu, &map);
    gpu.wait();
    for radius in [60.0, 200.0, 500.0] {
        let stroke = Stroke { points: vec![], radius, rough: 0.8, rough_size: None, seed: 5, pressure: vec![] };
        let style = PaintStyle { fill: Fill::texture("sand"), opacity: 1.0, softness: 0.5 };
        let (land, land_end) = drag(gpu, &mut canvas, &Command::Land { op: LandOp::Add, stroke: stroke.clone() }, count);
        let (paint, paint_end) = drag(gpu, &mut canvas, &Command::Paint { layer: Layer::Land, style, stroke }, count + 1);
        r.add(&format!("land_update_size_{radius}"), 16.0, land);
        r.add(&format!("paint_update_size_{radius}"), 16.0, paint);
        r.add(&format!("release_size_{radius}"), 100.0, vec![land_end, paint_end]);
    }
    objects(gpu, &mut map, &canvas, &mut r)?;
    if r.missed.is_empty() {
        return Ok(json!({ "map": "4K editing size, 2,000 strokes, then 5,000 stamps", "all_targets_met": true, "results": r.results }));
    }
    println!("{}", serde_json::to_string_pretty(&r.results).expect("plain JSON"));
    Err(format!("speed targets missed:\n  {}", r.missed.join("\n  ")))
}

/// The same map with 5,000 stamps, shown in a window of 2,000 by 1,500 pixels.
fn objects(gpu: &Gpu, map: &mut map_core::Map, canvas: &Canvas, r: &mut Report) -> Result<(), String> {
    use map_core::intent;
    demo::add_stamps(map, 7, 5000);
    let library = Library::open(std::path::Path::new("no library"), None);
    let problems = gpu.load_map(&library, map);
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    let mut frame = Frame::new(gpu, 2000, 1500);
    let mut stage = Stage::default();
    let mut draw = |stage: &Stage, i: usize| stage.draw(gpu, &mut frame, [i as f32, 0.0], 0.25, &[canvas], None, false);
    r.add("objects_first_time", 500.0, vec![time(gpu, || {
        stage.set(gpu, map.scene(), &Show::ALL, None);
        draw(&stage, 0);
    })]);
    r.add("objects_pan", 16.0, (0..100).map(|i| time(gpu, || draw(&stage, i))).collect());
    let all: Vec<_> = map.scene().objects.values().cloned().collect();
    for (name, count) in [("objects_drag_one", 1), ("objects_drag_500", 500), ("objects_drag_all", all.len())] {
        r.add(name, if count <= 500 { 16.0 } else { 50.0 }, (0..40).map(|i| {
            time(gpu, || {
                let mut scene = map.scene().clone();
                for o in intent::moved(&scene.clone(), &all[..count.min(all.len())], [0.0; 2], [i as f32, 3.0], 1.0, 0.0) {
                    scene.objects.insert(o.id, o);
                }
                stage.set(gpu, &scene, &Show::ALL, None);
                draw(&stage, 0);
            })
        }).collect());
    }
    Ok(())
}
