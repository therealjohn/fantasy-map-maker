//! The promise behind the whole design: however a map is drawn, the picture is the same.
//! These tests need a graphics card.

use map_core::{Adjust, Coast, Command, Fill, LandOp, Layer, LayerState, Map, PaintLayer, PaintStyle, Shape, StepInfo, Stroke, demo};
use map_render::{Canvas, Gpu, Use, export, textures};
use std::sync::LazyLock;

static GPU: LazyLock<Gpu> = LazyLock::new(|| Gpu::headless(&textures::starters()).expect("a graphics card"));

fn assert_same(a: &[u8], b: &[u8], what: &str) {
    assert_eq!(a.len(), b.len());
    // Rounding in the coast calculation may nudge a handful of pixels; nobody could see it.
    let visible = a.chunks(3).zip(b.chunks(3)).filter(|(p, q)| p.iter().zip(*q).any(|(x, y)| x.abs_diff(*y) > 8)).count();
    let share = visible as f64 / (a.len() / 3) as f64;
    let mean = |v: &[u8]| v.iter().map(|b| *b as u64).sum::<u64>() as f64 / v.len() as f64;
    assert!(share < 0.000_01, "{what}: {visible} pixels visibly differ (mean brightness {:.2} and {:.2})", mean(a), mean(b));
}

fn strokes() -> Vec<Command> {
    let path = |shift: f32| (0..60).map(|i| {
        let t = i as f32 / 60.0;
        [900.0 + 6400.0 * (0.5 - 0.5 * (t * 6.0).cos()), 3072.0 + shift + 1900.0 * (t * 9.4).sin()]
    }).collect::<Vec<_>>();
    let stroke = |shift, radius, seed| Stroke { points: path(shift), radius, rough: 0.8, rough_size: (seed % 2 == 0).then_some(60.0), seed, pressure: vec![] };
    let style = |t: &str| PaintStyle { fill: Fill { texture_size: 700.0, ..Fill::texture(t) }, opacity: 0.8, softness: 0.5 };
    let varied = Fill { rotation: 30.0, offset: [40.0, 90.0], adjust: Adjust { hue: 60.0, saturation: 0.3, brightness: -0.1, contrast: 0.4 }, ..Fill::texture("rock") };
    let blue = Fill { color: Some([0.2, 0.3, 0.8]), ..Fill::default() };
    let paint = |layer, fill, shift, seed| Command::Paint { layer, style: PaintStyle { fill, opacity: 0.7, softness: 0.3 }, stroke: stroke(shift, 110.0, seed) };
    vec![
        Command::Land { op: LandOp::Add, stroke: stroke(0.0, 220.0, 1) },
        Command::Paint { layer: Layer::Land, style: style("forest"), stroke: stroke(80.0, 200.0, 2) },
        Command::Land { op: LandOp::Subtract, stroke: stroke(300.0, 90.0, 3) },
        Command::Paint { layer: Layer::Land, style: style(""), stroke: stroke(-60.0, 120.0, 4) },
        paint(Layer::Water, varied.clone(), 500.0, 5),
        paint(Layer::Land, varied, -200.0, 6),
        paint(Layer::Land, blue, 200.0, 7),
        paint(Layer::Water, Fill::default(), 520.0, 8),
    ]
}

fn draw_live(canvas: &mut Canvas, map: &mut Map, strokes: Vec<Command>) {
    for c in strokes {
        canvas.begin_stroke(&GPU, &c);
        let mut press = c.stroke().unwrap().pressure.chunks(3);
        for p in c.stroke().unwrap().points.chunks(3) {
            canvas.extend_stroke(&GPU, p, press.next().unwrap_or_default());
        }
        let done = canvas.end_stroke(&GPU, map.commands().len()).expect("a finished stroke");
        assert_eq!(done, c);
        map.apply(done).unwrap();
    }
}

#[test]
fn drawing_live_matches_a_fresh_redraw() {
    let mut map = demo::island("Test", 7);
    let mut live = Canvas::whole_map(&GPU, &map, 4096, Use::Screen);
    live.draw(&GPU, &map);
    draw_live(&mut live, &mut map, strokes());
    let mut fresh = Canvas::whole_map(&GPU, &map, 4096, Use::Export);
    fresh.draw(&GPU, &map);
    assert_same(&live.read_rgb(&GPU).unwrap(), &fresh.read_rgb(&GPU).unwrap(), "live drawing");
}

/// Undoes and redoes everything in `n` steps, checking the picture against fresh redraws.
fn undo_and_redo(canvas: &mut Canvas, map: &mut Map, n: usize) {
    let long = canvas.width.max(canvas.height);
    let picture = |map: &Map| {
        let mut fresh = Canvas::whole_map(&GPU, map, long, Use::Export);
        fresh.draw(&GPU, map);
        fresh.read_rgb(&GPU).unwrap()
    };
    for i in 0..n {
        let taken = map.undo().unwrap().to_vec();
        canvas.undo(&GPU, map, &taken);
        if i % 3 == 0 || i + 1 == n {
            assert_same(&canvas.read_rgb(&GPU).unwrap(), &picture(map), &format!("undo {}", i + 1));
        }
    }
    for i in 0..n {
        let n = map.redo().unwrap();
        canvas.add(&GPU, map, map.commands().len() - n);
        if i % 3 == 0 || i + 1 == n {
            assert_same(&canvas.read_rgb(&GPU).unwrap(), &picture(map), &format!("redo {}", i + 1));
        }
    }
}

#[test]
fn undo_and_redo_after_drawing() {
    let mut map = demo::island("Test", 7);
    let mut canvas = Canvas::whole_map(&GPU, &map, 4096, Use::Screen);
    canvas.draw(&GPU, &map);
    draw_live(&mut canvas, &mut map, strokes());
    let half = LayerState { visible: true, opacity: 0.4 };
    let hidden = LayerState { visible: false, opacity: 1.0 };
    for c in [Command::Layer { layer: Layer::Land, state: half }, Command::BaseColor { color: [200, 40, 40] }, Command::Layer { layer: Layer::Water, state: hidden }] {
        map.apply(c).unwrap();
        canvas.add(&GPU, &map, map.commands().len() - 1);
    }
    undo_and_redo(&mut canvas, &mut map, 13);
}

#[test]
fn undo_works_past_the_instant_steps() {
    let mut map = demo::heavy(3, 90);
    let mut canvas = Canvas::whole_map(&GPU, &map, 4096, Use::Screen);
    canvas.draw(&GPU, &map);
    for _ in 0..70 {
        let taken = map.undo().unwrap().to_vec();
        canvas.undo(&GPU, &map, &taken);
    }
    undo_and_redo(&mut canvas, &mut map, 4);
}

#[test]
fn a_close_up_matches_an_export() {
    let mut map = demo::island("Test", 7);
    let (x, y, w, h) = (9000, 6200, 1500, 1100);
    let mut close = Canvas::new(&GPU, &map.look(), 2.0, w, h, Use::CloseUp);
    close.move_to(&GPU, x, y);
    close.draw(&GPU, &map);
    draw_live(&mut close, &mut map, strokes());
    let mut fresh = Canvas::new(&GPU, &map.look(), 2.0, w, h, Use::Export);
    fresh.move_to(&GPU, x, y);
    fresh.draw(&GPU, &map);
    assert_same(&close.read_rgb(&GPU).unwrap(), &fresh.read_rgb(&GPU).unwrap(), "close-up");
}

#[test]
fn tiles_leave_no_seams() {
    let map = demo::island("Test", 7);
    let path = std::env::temp_dir().join(format!("mapmaker-tiles-{}.png", std::process::id()));
    export::export_png(&GPU, &map, 4096, 700, &path).unwrap();
    let tiled = textures::load_image(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let tiled: Vec<u8> = tiled.rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut whole = Canvas::whole_map(&GPU, &map, 4096, Use::Export);
    whole.draw(&GPU, &map);
    assert_same(&tiled, &whole.read_rgb(&GPU).unwrap(), "tiled export");
}

#[test]
fn drawing_in_parts_changes_nothing() {
    let mut map = demo::heavy(3, 90);
    let mut canvas = Canvas::whole_map(&GPU, &map, 4096, Use::Screen);
    for part in [0..37, 37..38, 38..89, 89..90] {
        canvas.draw_part(&GPU, &map, part);
    }
    undo_and_redo(&mut canvas, &mut map, 4);
}

/// Every format and an off-centre area match the same part of the whole map.
#[test]
fn formats_and_areas_match() {
    let map = demo::island("Test", 7);
    let mut whole = Canvas::whole_map(&GPU, &map, 4096, Use::Export);
    whole.draw(&GPU, &map);
    let whole = whole.read_rgb(&GPU).unwrap();
    let region = map_core::Rect { min: [2000.0, 1000.0], max: [4000.0, 2500.0] };
    let want: Vec<u8> = (500..1250).flat_map(|y| whole[(y * 4096 + 1000) * 3..][..3000].to_vec()).collect();
    for (format, most) in [(export::Format::Png, 0.0), (export::Format::Jpeg, 3.0), (export::Format::Webp, 4.0)] {
        let s = export::Settings { region, width: 1000, format, quality: 95, tile: 400, ..Default::default() };
        let path = std::env::temp_dir().join(format!("mapmaker-format-{}.{}", std::process::id(), format.extension()));
        export::export(&GPU, &map, &s, &path, &Default::default()).unwrap();
        let real = std::fs::metadata(&path).unwrap().len() as f64;
        let guess = export::estimate_bytes(&GPU, &map, &s).unwrap() as f64;
        assert!((0.6..1.7).contains(&(guess / real)), "{format:?}: guessed {guess} bytes, was {real}");
        let got = textures::load_image(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let got: Vec<u8> = got.rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        if format == export::Format::Png {
            assert_same(&got, &want, "exported area");
        }
        let mean = got.iter().zip(&want).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / want.len() as f64;
        assert!(mean <= most + 0.01, "{format:?} is off by {mean:.2} on average");
    }
    let cancelled = export::Progress::default();
    cancelled.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join("mapmaker-cancelled.png");
    assert!(export::export(&GPU, &map, &Default::default(), &path, &cancelled).is_err() && !path.exists());
}

#[test]
fn hidden_layers_are_see_through() {
    let map = demo::island("Test", 7);
    let s = export::Settings { width: 800, transparent: true, show: map_render::Show { water: false, ..map_render::Show::ALL }, ..Default::default() };
    let path = std::env::temp_dir().join(format!("mapmaker-clear-{}.png", std::process::id()));
    export::export(&GPU, &map, &s, &path, &Default::default()).unwrap();
    let got = textures::load_image(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let alpha = |x: usize, y: usize| got.rgba[(y * 800 + x) * 4 + 3];
    assert_eq!((alpha(5, 5), alpha(300, 300)), (0, 255));
}

fn shape(op: LandOp, points: Vec<[f32; 2]>, rough: f32) -> Command {
    Command::LandShape { op, shape: Shape { points, rough, rough_size: 260.0, seed: 9 } }
}

fn phase_two_commands() -> Vec<Command> {
    let preset = |i: usize| Command::Coast { coast: Coast::presets()[i].1 };
    vec![
        shape(LandOp::Add, Shape::ellipse([500.0, 3000.0], [3600.0, 5900.0]), 0.9),
        preset(2), // reaches further than before, so distances must be measured again
        shape(LandOp::Subtract, Shape::rectangle([3000.0, 1500.0], [4600.0, 2600.0]), 0.0),
        preset(4), // reaches less
        Command::Ground { layer: Layer::Land, ground: Fill { texture_size: 700.0, rotation: 45.0, ..Fill::texture("sand") } },
        shape(LandOp::Add, vec![[5000.0, 500.0], [7900.0, 900.0], [6000.0, 2600.0]], 0.5),
        preset(1),
        Command::Ground { layer: Layer::Water, ground: Fill { color: Some([0.1, 0.3, 0.5]), ..Fill::default() } },
        Command::land_everywhere(LandOp::Subtract, map_core::USUAL_SIZE),
    ]
}

#[test]
fn shapes_coasts_and_grounds_match_a_fresh_redraw() {
    let mut map = demo::island("Test", 7);
    let mut canvas = Canvas::whole_map(&GPU, &map, 4096, Use::Screen);
    canvas.draw(&GPU, &map);
    for c in phase_two_commands() {
        map.apply(c).unwrap();
        canvas.add(&GPU, &map, map.commands().len() - 1);
    }
    undo_and_redo(&mut canvas, &mut map, 9);
}

#[test]
fn filling_covers_everything_and_clearing_leaves_only_sea() {
    let mut map = demo::island("Test", 7);
    let mut picture = |op| {
        map.apply(Command::land_everywhere(op, map.size())).unwrap();
        let mut c = Canvas::whole_map(&GPU, &map, 512, Use::Export);
        c.draw(&GPU, &map);
        c.read_rgb(&GPU).unwrap()
    };
    let (full, empty) = (picture(LandOp::Add), picture(LandOp::Subtract));
    let corner = |p: &[u8]| [p[0] as i32, p[1] as i32, p[2] as i32];
    let ([r, _, b], [r2, _, b2]) = (corner(&full), corner(&empty));
    assert!(r > b, "grass reaches the corner: {r} {b}");
    assert!(b2 > r2, "sea reaches the corner: {r2} {b2}");
}

/// Wide coasts are measured on a coarse grid. Where a canvas starts must not show.
#[test]
fn wide_coasts_agree_wherever_the_canvas_starts() {
    let mut map = demo::island("Test", 7);
    map.apply(Command::Coast { coast: Coast { shallows: 400.0, ripple_count: 8, ripple_gap: 50.0, ..Default::default() } }).unwrap();
    let draw = |x: u32, y: u32, w: u32, h: u32| {
        let mut c = Canvas::new(&GPU, &map.look(), 2.5, w, h, Use::Export);
        c.move_to(&GPU, x, y);
        c.draw(&GPU, &map);
        c.read_rgb(&GPU).unwrap()
    };
    let (w, h) = (1800, 1400);
    let whole = draw(9000, 7000, w, h);
    for (dx, dy) in [(1, 2), (301, 163), (602, 407)] {
        let part = draw(9000 + dx, 7000 + dy, 1000, 900);
        let same: Vec<u8> = (0..900).flat_map(|y| {
            let from = ((y + dy) * w + dx) as usize * 3;
            whole[from..from + 3000].iter().copied()
        }).collect();
        assert_same(&part, &same, &format!("starting at {dx}, {dy}"));
    }
}

/// A step with many commands of every kind, as agents make them, undoes and redoes as one.
#[test]
fn batches_match_a_fresh_redraw() {
    let mut map = demo::island("Test", 7);
    let mut canvas = Canvas::whole_map(&GPU, &map, 4096, Use::Screen);
    canvas.draw(&GPU, &map);
    let paint_shape = |layer, points, softness| Command::PaintShape {
        layer,
        style: PaintStyle { fill: Fill::texture("sand"), opacity: 0.9, softness },
        shape: Shape { points, rough: 0.6, rough_size: 260.0, seed: 4 },
    };
    let shapes = vec![
        paint_shape(Layer::Land, Shape::rectangle([2000.0, 1500.0], [4000.0, 3500.0]), 0.0),
        paint_shape(Layer::Water, Shape::ellipse([5000.0, 3000.0], [8000.0, 5900.0]), 1.0),
    ];
    // More commands than are kept for instant undo.
    let many: Vec<_> = demo::heavy(5, 100).commands().to_vec();
    for step in [phase_two_commands()[..6].to_vec(), shapes, strokes(), many, phase_two_commands()] {
        let from = map.commands().len();
        map.apply_step(step, StepInfo::default()).unwrap();
        canvas.add(&GPU, &map, from);
    }
    undo_and_redo(&mut canvas, &mut map, 5);
}

/// A plain color comes out exactly as chosen, whether it is the ground or painted.
#[test]
fn plain_colors_are_exact() {
    let mut map = Map::new("Test");
    map.apply(Command::land_everywhere(LandOp::Add, map.size())).unwrap();
    let fill = |color| Fill { color: Some(color), ..Fill::default() };
    map.apply(Command::Ground { layer: Layer::Land, ground: fill([0.8, 0.4, 0.2]) }).unwrap();
    let style = PaintStyle { fill: fill([0.2, 0.6, 0.4]), opacity: 1.0, softness: 0.0 };
    let shape = Shape { points: Shape::rectangle([4096.0, 0.0], [8192.0, 6144.0]), rough: 0.0, rough_size: 100.0, seed: 0 };
    map.apply(Command::PaintShape { layer: Layer::Land, style, shape }).unwrap();
    let mut c = Canvas::whole_map(&GPU, &map, 1024, Use::Export);
    c.draw(&GPU, &map);
    let p = c.read_rgb(&GPU).unwrap();
    for (x, want) in [(250, [204, 102, 51]), (800, [51, 153, 102])] {
        for y in [200, 400, 600] {
            let got = &p[(y * 1024 + x) * 3..][..3];
            assert!(got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1), "at {x}, {y}: {got:?}, not {want:?}");
        }
    }
}

/// Objects of every kind, overlapping the edges between export tiles.
fn with_objects() -> Map {
    let mut map = demo::island("Test", 7);
    let requests = map_core::intent::Request::read_all(include_str!("objects.json"), map_core::USUAL_SIZE).unwrap();
    let commands = map_core::intent::expand(&map, requests).unwrap();
    map.apply_step(commands, StepInfo::default()).unwrap();
    demo::add_stamps(&mut map, 3, 300);
    let library = map_render::library::Library::open(std::path::Path::new("no library"), None);
    assert_eq!(GPU.load_map(&library, &map), Vec::<String>::new());
    map
}

#[test]
fn objects_leave_no_seams_between_tiles() {
    let map = with_objects();
    let s = export::Settings { width: 2048, ..Default::default() };
    let whole = export::picture(&GPU, &map, &s).unwrap();
    let plain = export::picture(&GPU, &demo::island("Test", 7), &s).unwrap();
    let changed = whole.iter().zip(&plain).filter(|(a, b)| a != b).count();
    assert!(changed > whole.len() / 50, "the objects should show");
    let path = std::env::temp_dir().join(format!("mapmaker-object-tiles-{}.png", std::process::id()));
    export::export(&GPU, &map, &export::Settings { tile: 331, ..s }, &path, &Default::default()).unwrap();
    let tiled = textures::load_image(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let tiled: Vec<u8> = tiled.rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    assert_same(&tiled, &whole, "objects across tiles");
}

/// Changing a few objects must look the same as preparing everything again.
#[test]
fn moving_objects_matches_a_fresh_drawing() {
    use map_render::{Show, stage::{Frame, Stage}};
    let mut map = with_objects();
    let mut canvas = Canvas::whole_map(&GPU, &map, 4096, Use::Screen);
    canvas.draw(&GPU, &map);
    let mut kept = Stage::default();
    kept.set(&GPU, map.scene(), &Show::ALL, None);
    let some: Vec<_> = map.scene().objects.values().step_by(3).cloned().collect();
    let moved = map_core::intent::moved(map.scene(), &some, [4000.0, 3000.0], [60.0, -35.0], 1.2, 20.0);
    map.apply(Command::Replace { objects: moved }).unwrap();
    kept.set(&GPU, map.scene(), &Show::ALL, None);
    let mut fresh = Stage::default();
    fresh.set(&GPU, map.scene(), &Show::ALL, None);
    let pictures = [&kept, &fresh].map(|s| {
        let mut frame = Frame::new(&GPU, 1600, 1200);
        s.draw(&GPU, &mut frame, [0.0, 0.0], 1600.0 / 8192.0, &[&canvas], None, false);
        frame.read_rgb(&GPU).unwrap()
    });
    assert_same(&pictures[0], &pictures[1], "moved objects");
}

/// Scattering and the map check ask the core where land is, so it must agree with the picture.
#[test]
fn the_core_and_the_picture_agree_on_land() {
    let mut map = demo::island("Test", 7);
    map.apply_all(phase_two_commands()).unwrap();
    map.apply_all(map_core::generate::Land { seed: 4, size: 2500.0, ..Default::default() }.commands(map_core::USUAL_SIZE, false).unwrap()).unwrap();
    let plain = |v: f32| Fill { color: Some([v; 3]), ..Fill::default() };
    map.apply_all(vec![
        Command::Ground { layer: Layer::Land, ground: plain(1.0) },
        Command::Ground { layer: Layer::Water, ground: plain(0.0) },
        Command::Coast { coast: Coast { outline_width: 0.0, shallows_strength: 0.0, ripple_count: 0, inner_shadow_strength: 0.0, ..Coast::default() } },
    ]).unwrap();
    // Without the paint, which would hide the plain colors.
    let steps: Vec<Command> = map.commands().iter().filter(|c| c.paint().is_none()).cloned().collect();
    let mut bare = Map::new("Bare");
    bare.apply_all(steps).unwrap();
    let s = export::Settings { width: 2048, ..Default::default() };
    let picture = export::picture(&GPU, &bare, &s).unwrap();
    let land = map_core::land::Land::of(&bare);
    let (mut asked, mut wrong) = (0, 0);
    for y in (3..1536).step_by(7) {
        for x in (3..2048).step_by(7) {
            let shade = picture[(y * 2048 + x) * 3];
            if (20..236).contains(&shade) {
                continue; // right on the coast
            }
            asked += 1;
            wrong += (land.contains([(x as f32 + 0.5) * 4.0, (y as f32 + 0.5) * 4.0]) != (shade > 128)) as usize;
        }
    }
    assert!(asked > 50_000);
    assert!(wrong * 1000 < asked, "{wrong} of {asked} points disagree");
}

#[test]
fn masks_add_up_to_the_land() {
    let mut map = demo::island("Test", 7);
    map.apply_all(strokes()).unwrap();
    let m = map_render::gamedata::masks(&GPU, &map, 1024, &Default::default()).unwrap();
    assert_eq!(m.land.len(), 1024 * 768);
    assert!(m.grounds.len() > 4);
    let named = |g: &&map_render::gamedata::Mask| g.layer == Layer::Land && g.fill.texture == "forest";
    assert!(m.grounds.iter().find(named).unwrap().pixels.iter().filter(|v| **v > 100).count() > 5000);
    for (i, land) in m.land.iter().enumerate() {
        let total = |layer| m.grounds.iter().filter(|g| g.layer == layer).map(|g| g.pixels[i] as i32).sum::<i32>();
        assert!((total(Layer::Land) - *land as i32).abs() <= 6, "land at {i}: {} and {land}", total(Layer::Land));
        assert!((total(Layer::Water) - (255 - *land as i32)).abs() <= 6, "water at {i}: {} and {land}", total(Layer::Water));
    }
    // Large enough to be drawn in tiles.
    let whole = map_render::gamedata::masks(&GPU, &map, 3000, &Default::default()).unwrap();
    assert_eq!(whole.grounds.len(), m.grounds.len());
}

fn extra(id: u64, on: Layer, opacity: f32) -> PaintLayer {
    PaintLayer { id, name: format!("Extra {id}"), on, visible: true, opacity }
}

/// The strokes, each on an extra layer and drawn by a pen pressed harder and softer.
fn strokes_on_layers() -> Vec<Command> {
    strokes().into_iter().enumerate().filter_map(|(i, c)| match c {
        Command::Paint { style, mut stroke, .. } => {
            stroke.pressure = (0..stroke.points.len()).map(|p| 0.55 + 0.45 * (p as f32 * 0.7).sin()).collect();
            Some(Command::Paint { layer: Layer::Extra(50 + i as u64 % 3), style, stroke })
        }
        _ => None,
    }).collect()
}

fn fresh(map: &Map) -> Vec<u8> {
    let mut c = Canvas::whole_map(&GPU, map, 2048, Use::Export);
    c.draw(&GPU, map);
    c.read_rgb(&GPU).unwrap()
}

/// Hiding, moving, removing and bringing back extra layers all match a fresh redraw.
#[test]
fn extra_paint_layers_match_a_fresh_redraw() {
    let mut map = demo::island("Test", 7);
    let mut canvas = Canvas::whole_map(&GPU, &map, 2048, Use::Screen);
    canvas.draw(&GPU, &map);
    let bare = fresh(&map);
    let all = vec![extra(50, Layer::Land, 1.0), extra(51, Layer::Water, 0.6), extra(52, Layer::Land, 0.8)];
    let do_it = |map: &mut Map, canvas: &mut Canvas, layers: &[PaintLayer]| {
        let from = map.commands().len();
        map.apply(Command::PaintLayers { layers: layers.to_vec() }).unwrap();
        canvas.add(&GPU, map, from);
        assert_same(&canvas.read_rgb(&GPU).unwrap(), &fresh(map), &format!("{layers:?}"));
    };
    do_it(&mut map, &mut canvas, &all);
    draw_live(&mut canvas, &mut map, strokes_on_layers());
    let painted = fresh(&map);
    assert_same(&canvas.read_rgb(&GPU).unwrap(), &painted, "drawing on layers");
    assert!(painted.iter().zip(&bare).filter(|(a, b)| a.abs_diff(**b) > 8).count() > 100_000, "the paint should show");

    let mut hidden = all.clone();
    hidden[0].visible = false;
    do_it(&mut map, &mut canvas, &hidden);
    let mut moved = all.clone();
    moved.swap(0, 2);
    moved[2].on = Layer::Water;
    do_it(&mut map, &mut canvas, &moved);
    do_it(&mut map, &mut canvas, &all[1..2]);
    do_it(&mut map, &mut canvas, &[]);
    assert_same(&canvas.read_rgb(&GPU).unwrap(), &bare, "without layers");
    do_it(&mut map, &mut canvas, &all);
    assert_same(&canvas.read_rgb(&GPU).unwrap(), &painted, "layers brought back");
    undo_and_redo(&mut canvas, &mut map, 13);
}

#[test]
fn maps_of_every_shape_match_an_export() {
    for size in [[8192.0, 8192.0], [8192.0, 4096.0], [4608.0, 8192.0], [1536.0, 3072.0], [16384.0, 2048.0]] {
        let mut map = Map::sized("Test", size).unwrap();
        map.apply_all(map_core::generate::Land { seed: 4, ..Default::default() }.commands(size, true).unwrap()).unwrap();
        let mut canvas = Canvas::whole_map(&GPU, &map, 2048, Use::Screen);
        canvas.draw(&GPU, &map);
        let shape = [canvas.width as f32 / size[0], canvas.height as f32 / size[1]];
        assert!((shape[0] - shape[1]).abs() * size[0].max(size[1]) <= 1.0, "{size:?} became {shape:?}");
        assert_eq!(canvas.width.max(canvas.height), 2048);
        let s = export::Settings { width: canvas.width, ..export::Settings::whole(&map) };
        assert_eq!(s.height(), canvas.height);
        let picture = canvas.read_rgb(&GPU).unwrap();
        assert_same(&export::raster(&GPU, &map, &export::Settings { tile: 700, ..s }, &Default::default()).unwrap(), &picture, &format!("a map of {size:?}"));
        // Generated land keeps clear of the edges.
        let edge = &picture[..canvas.width as usize * 3];
        let far = edge.chunks(3).filter(|p| p[0] > p[2]).count();
        assert_eq!(far, 0, "land touches the edge of {size:?}");
    }
}

/// The core and the shaders agree on how pressing a pen changes the width.
#[test]
fn pen_pressure_agrees_with_the_core() {
    let mut map = Map::new("Test");
    let white = Fill { color: Some([1.0; 3]), ..Fill::default() };
    let black = Fill { color: Some([0.0; 3]), ..Fill::default() };
    let stroke = Stroke { points: vec![[1000.0, 1000.0], [4000.0, 4500.0], [7000.0, 1500.0]], radius: 500.0, rough: 0.3, rough_size: None, seed: 3, pressure: vec![0.1, 1.0, 0.4] };
    map.apply_all(vec![
        Command::Ground { layer: Layer::Land, ground: white },
        Command::Ground { layer: Layer::Water, ground: black },
        Command::Coast { coast: Coast { outline_width: 0.0, shallows_strength: 0.0, ripple_count: 0, inner_shadow_strength: 0.0, ..Coast::default() } },
        Command::Land { op: LandOp::Add, stroke },
    ]).unwrap();
    let (picture, land) = (fresh(&map), map_core::land::Land::of(&map));
    let (mut wrong, mut dry) = (0, 0);
    for (i, p) in picture.chunks(3).enumerate().step_by(37) {
        if (20..236).contains(&p[0]) {
            continue;
        }
        let at = [(i % 2048) as f32 * 4.0 + 2.0, (i / 2048) as f32 * 4.0 + 2.0];
        dry += (p[0] > 128) as usize;
        wrong += (land.contains(at) != (p[0] > 128)) as usize;
    }
    assert!(dry > 1000 && wrong * 200 < dry, "{wrong} wrong, {dry} on land");
}

/// Water used to show the same waves every 1,024 units.
#[test]
fn water_does_not_repeat_unless_asked_to() {
    let sea = |hide_repeats| {
        let mut map = Map::new("Sea");
        map.apply(Command::Ground { layer: Layer::Water, ground: Fill { hide_repeats, ..Fill::texture("water") } }).unwrap();
        fresh(&map)
    };
    let wide = 2048usize;
    let repeat = wide / 8; // the map is 8,192 units wide
    // How much brighter each spot is than the one 8 pixels along, compared with one repeat further on.
    let alike = |v: &[u8]| {
        let light = |x: usize, y: usize| v[(y * wide + x) * 3 + 1] as f64;
        let (mut both, mut one, mut two) = (0.0, 0.0, 0.0);
        for y in (0..1500).step_by(3) {
            for x in (0..wide - repeat - 8).step_by(5) {
                let a = light(x, y) - light(x + 8, y);
                let b = light(x + repeat, y) - light(x + repeat + 8, y);
                (both, one, two) = (both + a * b, one + a * a, two + b * b);
            }
        }
        both / (one * two).sqrt()
    };
    let (plain, mixed) = (alike(&sea(Some(false))), alike(&sea(None)));
    assert!(plain > 0.8 && mixed.abs() < 0.1, "plain {plain:.3}, mixed {mixed:.3}");
}

/// The program's own grounds hide their repeats by default. A person's own textures may be patterns.
#[test]
fn only_starter_grounds_hide_repeats_by_default() {
    for name in map_core::STARTER_GROUNDS {
        assert!(Fill::texture(name).hides_repeats(false), "{name}");
        assert!(!Fill { hide_repeats: Some(false), ..Fill::texture(name) }.hides_repeats(true), "{name}");
    }
    assert!(!Fill::texture("my-bricks").hides_repeats(false));
    assert_eq!(map_render::textures::starter_grounds().collect::<Vec<_>>(), map_core::STARTER_GROUNDS);
}

fn soft_coast() -> Coast {
    Coast { ripple_spread: 0.5, ripple_softness: 0.7, outline_softness: 0.8, shore: 200.0, shore_over_paint: false, glow: 1200.0, glow_strength: 0.8, ..Default::default() }
}

/// The wide glow is kept in a small picture of its own, which must follow every change.
#[test]
fn a_wide_glow_follows_drawing_and_undo() {
    let mut map = demo::island("Test", 7);
    map.apply(Command::Coast { coast: soft_coast() }).unwrap();
    let mut canvas = Canvas::whole_map(&GPU, &map, 4096, Use::Screen);
    canvas.draw(&GPU, &map);
    draw_live(&mut canvas, &mut map, strokes());
    for coast in [Coast::default(), Coast { glow: 600.0, ..soft_coast() }] {
        map.apply(Command::Coast { coast }).unwrap();
        canvas.add(&GPU, &map, map.commands().len() - 1);
    }
    undo_and_redo(&mut canvas, &mut map, 10);
}

#[test]
fn a_wide_glow_agrees_wherever_the_canvas_starts() {
    let mut map = demo::island("Test", 7);
    map.apply(Command::Coast { coast: soft_coast() }).unwrap();
    let draw = |x: u32, y: u32, w: u32, h: u32| {
        let mut c = Canvas::new(&GPU, &map.look(), 1.0, w, h, Use::Export);
        c.move_to(&GPU, x, y);
        c.draw(&GPU, &map);
        c.read_rgb(&GPU).unwrap()
    };
    let (w, h) = (1800, 1400);
    let whole = draw(300, 200, w, h);
    for (dx, dy) in [(1, 2), (301, 163), (602, 407)] {
        let part = draw(300 + dx, 200 + dy, 1000, 900);
        let same: Vec<u8> = (0..900).flat_map(|y| {
            let from = ((y + dy) * w + dx) as usize * 3;
            whole[from..from + 3000].iter().copied()
        }).collect();
        assert_same(&part, &same, &format!("glow from {dx}, {dy}"));
    }
}
