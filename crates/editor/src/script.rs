//! Works the real interface from a list of steps, for checking panels without a person.
//! Runs only with `--script <file> <folder for pictures>`, and ignores the real mouse meanwhile.
//!
//! One step per line, with positions in points from the top left of the window:
//! `click x y`, `right x y`, `double x y`, `scroll x y points`, `altscroll x y points`, `move x y`, `drag x y x y`, `pen x y x y` (pressed harder along the way), `shaky x y x y`, `type words`, `key Escape`, `key ctrl+K`,
//! `undo`, `drop path`, `wait frames`,
//! `away frames` (as if another window were in front), `shot name.png`.

use crate::Editor;
use eframe::egui::*;
use map_render::export;
use std::{collections::VecDeque, path::PathBuf, sync::{Arc, Mutex}};

enum Step {
    Input(Vec<Event>),
    Drop(PathBuf),
    Shot(String),
    Wait(usize),
    Away(usize),
}

pub struct Script {
    out: PathBuf,
    steps: VecDeque<Step>,
    waiting: usize,
    away: usize,
    waiting_for_shot: Arc<Mutex<usize>>,
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl Script {
    pub fn read(file: &std::path::Path, out: PathBuf) -> Result<Script, String> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let mut steps = VecDeque::from([Step::Wait(60)]);
        for (i, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            add(&mut steps, line.trim()).ok_or_else(|| format!("line {}: can't follow \"{line}\"", i + 1))?;
        }
        Ok(Script { out, steps, waiting: 0, away: 0, waiting_for_shot: Default::default() })
    }

    pub fn feed(&mut self, ctx: &Context, input: &mut RawInput) {
        input.events.clear();
        input.focused = self.away == 0;
        ctx.request_repaint();
        if self.away > 0 {
            self.away -= 1;
            return;
        }
        if self.waiting > 0 {
            self.waiting -= 1;
            return;
        }
        if *self.waiting_for_shot.lock().expect("not poisoned") > 0 {
            return;
        }
        match self.steps.pop_front() {
            Some(Step::Input(events)) => input.events = events,
            Some(Step::Drop(path)) => input.dropped_files.push(Arc::new(Dropped(path))),
            Some(Step::Wait(n)) => self.waiting = n,
            Some(Step::Away(n)) => self.away = n,
            Some(Step::Shot(name)) => {
                let (left, path) = (self.waiting_for_shot.clone(), self.out.join(name));
                *left.lock().expect("not poisoned") += 1;
                ctx.request_screenshot(move |image: Arc<ColorImage>| {
                    let rgb: Vec<u8> = image.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
                    if let Err(e) = export::save_png(&path, image.resolution()[0] as u32, image.resolution()[1] as u32, &rgb) {
                        eprintln!("{e}");
                    }
                    *left.lock().expect("not poisoned") -= 1;
                });
            }
            None => ctx.send_viewport_cmd(ViewportCommand::Close),
        }
    }
}

impl DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn add(steps: &mut VecDeque<Step>, line: &str) -> Option<()> {
    let (what, rest) = line.split_once(' ').unwrap_or((line, ""));
    let numbers: Vec<f32> = rest.split_whitespace().filter_map(|w| w.parse().ok()).collect();
    let press = |pos, button, pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
    let mut input = |events: Vec<Event>| steps.push_back(Step::Input(events));
    match (what, &numbers[..]) {
        ("click" | "right", &[x, y]) => {
            let (at, button) = (pos2(x, y), if what == "click" { PointerButton::Primary } else { PointerButton::Secondary });
            input(vec![Event::PointerMoved(at)]);
            input(vec![press(at, button, true)]);
            input(vec![press(at, button, false)]);
            steps.push_back(Step::Wait(12));
        }
        ("double", &[x, y]) => {
            let at = pos2(x, y);
            input(vec![Event::PointerMoved(at)]);
            for _ in 0..2 {
                input(vec![press(at, PointerButton::Primary, true)]);
                input(vec![press(at, PointerButton::Primary, false)]);
            }
            steps.push_back(Step::Wait(12));
        }
        ("scroll" | "altscroll", &[x, y, by]) => {
            let modifiers = if what == "scroll" { Modifiers::NONE } else { Modifiers::ALT };
            input(vec![Event::ModifiersChanged(modifiers)]);
            input(vec![Event::PointerMoved(pos2(x, y))]);
            input(vec![Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, by), phase: TouchPhase::Move, modifiers, source: MouseWheelSource::Wheel }]);
            steps.push_back(Step::Wait(30));
            steps.push_back(Step::Input(vec![Event::ModifiersChanged(Modifiers::NONE)]));
        }
        ("move", &[x, y]) => {
            input(vec![Event::PointerMoved(pos2(x, y))]);
            steps.push_back(Step::Wait(60)); // long enough for a tooltip
        }
        ("drag", &[x0, y0, x1, y1]) => {
            let (a, b) = (pos2(x0, y0), pos2(x1, y1));
            input(vec![Event::PointerMoved(a)]);
            input(vec![press(a, PointerButton::Primary, true)]);
            for i in 1..=20 {
                input(vec![Event::PointerMoved(a.lerp(b, i as f32 / 20.0))]);
            }
            input(vec![press(b, PointerButton::Primary, false)]);
            steps.push_back(Step::Wait(12));
        }
        ("pen", &[x0, y0, x1, y1]) => {
            let (a, b) = (pos2(x0, y0), pos2(x1, y1));
            let touch = |phase, pos, force| Event::Touch { device_id: TouchDeviceId(1), id: TouchId(1), phase, pos, force: Some(force) };
            input(vec![touch(TouchPhase::Start, a, 0.05), Event::PointerMoved(a), press(a, PointerButton::Primary, true)]);
            for i in 1..=20 {
                let t = i as f32 / 20.0;
                input(vec![touch(TouchPhase::Move, a.lerp(b, t), t), Event::PointerMoved(a.lerp(b, t))]);
            }
            input(vec![touch(TouchPhase::End, b, 0.0), press(b, PointerButton::Primary, false), Event::PointerGone]);
            steps.push_back(Step::Wait(12));
        }
        ("shaky", &[x0, y0, x1, y1]) => {
            let (a, b) = (pos2(x0, y0), pos2(x1, y1));
            input(vec![Event::PointerMoved(a)]);
            input(vec![press(a, PointerButton::Primary, true)]);
            for i in 1..=60 {
                input(vec![Event::PointerMoved(a.lerp(b, i as f32 / 60.0) + vec2(0.0, if i % 2 == 0 { 7.0 } else { -7.0 }))]);
            }
            input(vec![press(b, PointerButton::Primary, false)]);
            steps.push_back(Step::Wait(12));
        }
        ("type", _) => input(vec![Event::Text(rest.into())]),
        ("key", _) => {
            let mut modifiers = Modifiers::NONE;
            let mut name = rest;
            while let Some((held, more)) = name.split_once('+') {
                modifiers |= match held {
                    "ctrl" => Modifiers::COMMAND | Modifiers::CTRL,
                    "shift" => Modifiers::SHIFT,
                    _ => return None,
                };
                name = more;
            }
            input(vec![Event::Key { key: Key::from_name(name)?, physical_key: None, pressed: true, repeat: false, modifiers }]);
        }
        ("undo", _) => input(vec![Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }]),
        ("drop", _) => steps.push_back(Step::Drop(rest.into())),
        ("wait", &[n]) => steps.push_back(Step::Wait(n as usize)),
        ("away", &[n]) => steps.push_back(Step::Away(n as usize)),
        ("shot", _) => steps.push_back(Step::Shot(rest.into())),
        _ => return None,
    }
    Some(())
}

pub fn feed(ed: &mut Editor, ctx: &Context, input: &mut RawInput) {
    if let Some(s) = &mut ed.script {
        s.feed(ctx, input);
    }
}
