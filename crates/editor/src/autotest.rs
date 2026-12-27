//! Drives the real editor with scripted mouse input and measures it.
//! Runs only with `--autotest <folder>`, and ignores the real mouse meanwhile.

use crate::{Editor, DrawMode, Tool};
use map_core::Command;
use eframe::egui::*;
use map_render::{export, wgpu};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::{Arc, Mutex}, time::Instant};

const PHASES: &[(&str, usize)] = &[("settle", 60), ("land", 240), ("brush", 240), ("pan", 180), ("zoom", 180), ("zoom in", 60), ("sharpen", 90), ("draw close up", 120), ("undo", 60), ("coast", 60), ("lasso", 90), ("scatter", 150), ("pick all", 20), ("move all", 150), ("move group", 120), ("finish", 40)];

type Shot = (String, Arc<ColorImage>);

pub struct Autotest {
    out: PathBuf,
    card: wgpu::AdapterInfo,
    pub map_area: Rect,
    /// Where the drags that move objects start: on a stamp.
    grab: Pos2,
    phase: usize,
    step: usize,
    last: Option<Instant>,
    frames: Vec<Vec<(f64, f64)>>,
    shots: Arc<Mutex<Vec<Shot>>>,
}

impl Autotest {
    pub fn new(out: PathBuf, card: wgpu::AdapterInfo) -> Autotest {
        let _ = std::fs::create_dir_all(&out);
        Autotest { out, card, map_area: Rect::ZERO, grab: Pos2::ZERO, phase: 0, step: 0, last: None, frames: vec![vec![]; PHASES.len()], shots: Default::default() }
    }

    fn at(&self, t: f32) -> Pos2 {
        // A looping path across the map, about 1,300 points a second: a brisk hand movement.
        if PHASES[self.phase].0.starts_with("move") {
            return self.grab + vec2((t * 6.0).sin(), (t * 9.4).sin()) * 160.0 * (t * 8.0).min(1.0);
        }
        let r = self.map_area.shrink2(self.map_area.size() * vec2(0.14, 0.2));
        pos2(r.left() + r.width() * (0.5 - 0.5 * (t * 6.0).cos()), r.center().y + r.height() * 0.5 * (t * 9.4).sin())
    }

    pub fn feed(&mut self, _ctx: &Context, input: &mut RawInput) {
        input.events.clear();
        let (name, count) = PHASES[self.phase];
        let t = self.step as f32 / count as f32;
        let press = |button, pressed, pos| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
        let button = if name == "pan" { PointerButton::Middle } else { PointerButton::Primary };
        match name {
            "land" | "brush" | "pan" | "lasso" | "draw close up" | "scatter" | "move all" | "move group" => {
                // Several positions per frame, as a real mouse gives.
                for i in 0..4 {
                    input.events.push(Event::PointerMoved(self.at((self.step as f32 + i as f32 / 4.0) / count as f32)));
                }
                if self.step == 1 || self.step == count - 1 {
                    input.events.push(press(button, self.step == 1, self.at(t)));
                }
            }
            "undo" if self.step.is_multiple_of(10) => input.events.push(Event::Key {
                key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND,
            }),
            "zoom" | "zoom in" => {
                input.events.push(Event::PointerMoved(self.map_area.center() + vec2(40.0, 30.0)));
                let y = if t < 0.5 || name == "zoom in" { 14.0 } else { -14.0 };
                input.events.push(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, y), phase: TouchPhase::Move, source: MouseWheelSource::Unknown, modifiers: Modifiers::NONE });
            }
            _ => {}
        }
    }
}

fn stats(frames: &[(f64, f64)]) -> Value {
    let pick = |f: fn(&(f64, f64)) -> f64| {
        let mut v: Vec<f64> = frames.iter().map(f).collect();
        v.sort_by(f64::total_cmp);
        let at = |q: f64| (v[((v.len() - 1) as f64 * q).round() as usize] * 100.0).round() / 100.0;
        json!({ "median": at(0.5), "p95": at(0.95), "worst": at(1.0) })
    };
    // Which step each late frame was, and how long it took. Screenshots cause some of them.
    let late: Vec<_> = frames.iter().enumerate().filter(|(_, f)| f.0 > 25.0).map(|(i, f)| [i as f64 + 7.0, f.0.round(), f.1.round()]).collect();
    json!({ "frame_interval_ms": pick(|f| f.0), "app_work_ms": pick(|f| f.1), "late_frames": late, "frames": frames.len() })
}

pub fn run(ed: &mut Editor, ctx: &Context, frame: &eframe::Frame) {
    let Some(auto) = &mut ed.auto else { return };
    ctx.request_repaint();
    let now = Instant::now();
    if let Some(last) = auto.last.replace(now) {
        let work = frame.info().cpu_usage.unwrap_or(0.0) as f64 * 1000.0;
        // The first frames of a phase include the screenshot taken before it.
        if auto.step > 6 {
            auto.frames[auto.phase].push(((now - last).as_secs_f64() * 1000.0, work));
        }
    }
    auto.step += 1;
    let (name, count) = PHASES[auto.phase];
    let shots = auto.shots.clone();
    let shot = |file: &str| {
        let (shots, file) = (shots.clone(), file.to_owned());
        ctx.request_screenshot(move |image| shots.lock().expect("not poisoned").push((file, image)));
    };
    let step = auto.step;
    if name == "draw close up" && step == 1 {
        ed.land_size = 60.0;
    }
    ed.draw_mode = if name == "lasso" { DrawMode::Lasso } else { DrawMode::Brush };
    if name == "coast" {
        // The same calls as dragging a slider in the Coast panel.
        let mut look = ed.doc.map.look();
        look.coast.shallows = 100.0 + step as f32 * 5.0;
        ed.show_look(&look);
        if step == count {
            ed.change(Command::Coast { coast: look.coast });
        }
    }
    let Some(auto) = &mut ed.auto else { return };
    match (name, auto.step) {
        ("settle", 58) => shot("1-start.png"),
        ("land", 200) => shot("2-drawing-land.png"),
        ("brush", 200) => shot("3-painting.png"),
        ("draw close up", 100) => shot("4-close-up.png"),
        ("lasso", 60) => shot("5-lasso.png"),
        ("scatter", 120) => shot("7-scatter.png"),
        ("move all", 100) => shot("8-move-all.png"),
        ("coast", 45) => shot("6-coast.png"),
        _ => {}
    }
    if auto.step < count {
        return;
    }
    auto.step = 0;
    auto.phase += 1;
    match PHASES.get(auto.phase) {
        Some(("land" | "lasso" | "draw close up", _)) => ed.tool = Tool::Land,
        Some(("brush", _)) => ed.tool = Tool::Brush,
        Some(("scatter", _)) => {
            ed.zoom = 0.0;
            ed.set_tool(Tool::Stamp);
            ed.objects.place = crate::objects::Place::Brush;
        }
        Some(("pick all", _)) => {
            // Undo took these away earlier, if the map had them.
            let mut full = ed.doc.map.clone();
            map_core::demo::add_stamps(&mut full, 7, 5000);
            let (_, added) = full.step(full.step_count() - 1);
            ed.change_all(added.to_vec(), "Add stamps");
            (ed.zoom, ed.centre) = (0.11, Vec2::from(ed.doc.map.size()) / 2.0);
            ed.choose_all();
            let front = ed.doc.map.scene().objects.values().max_by(|a, b| a.depth().1.total_cmp(&b.depth().1)).map(|o| o.points()[0]).unwrap_or_default();
            let grab = ed.map_area.center() + (vec2(front[0], front[1]) - ed.centre) * ed.zoom;
            ed.auto.as_mut().expect("running").grab = grab;
        }
        Some(("move group", _)) => {
            // Whatever is under the start of the drag.
            ed.objects.chosen.clear();
        }
        Some(_) => {}
        None => {
            let result = finish(ed);
            let ok = result.is_ok();
            let _ = std::fs::write(ed.auto.as_ref().expect("running").out.join("result.json"), result.unwrap_or_else(|e| e));
            std::process::exit(if ok { 0 } else { 1 });
        }
    }
}

fn finish(ed: &Editor) -> Result<String, String> {
    let auto = ed.auto.as_ref().expect("running");
    for (name, image) in auto.shots.lock().map_err(|e| e.to_string())?.iter() {
        let rgb: Vec<u8> = image.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
        export::save_png(&auto.out.join(name), image.resolution()[0] as u32, image.resolution()[1] as u32, &rgb)?;
    }
    export::save_png(&auto.out.join("editor-canvas.png"), ed.canvas.width, ed.canvas.height, &ed.canvas.read_rgb(&ed.gpu)?)?;
    map_core::file::MapFile::create(&auto.out.join("map"), &ed.doc.map).map_err(|e| e.to_string())?;
    let mut v = json!({ "graphics": format!("{} ({})", auto.card.name, auto.card.backend), "commands": ed.doc.map.commands().len(), "objects": ed.doc.map.scene().objects.len(), "last_steps": ed.doc.map.history().rev().take(3).map(|s| s.1).collect::<Vec<_>>() });
    for (i, (name, _)) in PHASES.iter().enumerate().skip(1).take(PHASES.len() - 2) {
        v[*name] = stats(&auto.frames[i]);
    }
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}
