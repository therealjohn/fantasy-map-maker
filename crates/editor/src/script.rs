//! Works the real interface from a list of steps, for checking panels without a person.
//! Runs only with `--script <file> <folder for pictures>`, and ignores the real mouse meanwhile.
//!
//! One step per line, with positions in points from the top left of the window:
//! `click x y`, `right x y`, `double x y`, `scroll x y points`, `altscroll x y points`, `move x y`, `drag x y x y`, `pen x y x y` (pressed harder along the way), `shaky x y x y`, `type words`, `key Escape`, `key ctrl+K`,
//! `undo`, `drop path`, `wait frames`,
//! `away frames` (as if another window were in front), `shot name.png`.
//!
//! For filming, steps that move like a hand: `go x y`, `tap x y`, `draw x y x y x y...` (a smooth curve through the points),
//! `write words`, `wheel x y points frames`, and `pace n` for how many points the hand moves in a frame (9 at first). `film folder n` saves every nth frame there, with a pointer, until `cut`.
//! Time in the editor then goes by frames, so the film is smooth however long saving takes.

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
    Film(PathBuf, usize),
    Cut,
}

/// Frames a second, as the editor sees it.
const RATE: f64 = 60.0;

struct Film {
    folder: PathBuf,
    every: usize,
    frames: usize,
}

pub struct Script {
    out: PathBuf,
    steps: VecDeque<Step>,
    waiting: usize,
    away: usize,
    waiting_for_shot: Arc<Mutex<usize>>,
    film: Option<Film>,
    time: f64,
    /// Where the pointer is, and for how many frames its button has been down or up.
    pointer: Pos2,
    pressed: (bool, usize),
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl Script {
    pub fn read(file: &std::path::Path, out: PathBuf) -> Result<Script, String> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let mut steps = VecDeque::from([Step::Wait(60)]);
        let mut hand = Hand { at: pos2(800.0, 480.0), pace: 9.0 };
        for (i, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            add(&mut steps, &mut hand, line.trim()).ok_or_else(|| format!("line {}: can't follow \"{line}\"", i + 1))?;
        }
        Ok(Script { out, steps, waiting: 0, away: 0, waiting_for_shot: Default::default(), film: None, time: 0.0, pointer: pos2(800.0, 480.0), pressed: (false, 99) })
    }

    pub fn feed(&mut self, ctx: &Context, input: &mut RawInput) {
        input.events.clear();
        input.focused = self.away == 0;
        ctx.request_repaint();
        input.time = Some(self.time);
        if input.viewport().visible() == Some(false) {
            return; // the panels aren't drawn while the window is covered or minimized, so they would miss the step
        }
        if self.film.is_some() && *self.waiting_for_shot.lock().expect("not poisoned") > 0 {
            return; // the film stands still until the last frame is saved
        }
        self.time += 1.0 / RATE;
        input.time = Some(self.time);
        self.pressed.1 += 1;
        if let Some(f) = &mut self.film {
            f.frames += 1;
            if f.frames % f.every == 0 {
                let name = f.folder.join(format!("{:05}.png", f.frames / f.every));
                self.shoot(ctx, name, true);
            }
        }
        if self.away > 0 {
            self.away -= 1;
            return;
        }
        if self.waiting > 0 {
            self.waiting -= 1;
            return;
        }
        if self.film.is_none() && *self.waiting_for_shot.lock().expect("not poisoned") > 0 {
            return;
        }
        match self.steps.pop_front() {
            Some(Step::Input(events)) => {
                for e in &events {
                    match e {
                        Event::PointerMoved(p) => self.pointer = *p,
                        Event::PointerButton { pressed, .. } => self.pressed = (*pressed, 0),
                        _ => {}
                    }
                }
                input.events = events;
            }
            Some(Step::Film(folder, every)) => {
                let folder = self.out.join(folder);
                match std::fs::create_dir_all(&folder) {
                    Ok(()) => self.film = Some(Film { folder, every, frames: 0 }),
                    Err(e) => eprintln!("{}: {e}", folder.display()),
                }
            }
            Some(Step::Cut) => self.film = None,
            Some(Step::Drop(path)) => input.dropped_files.push(Arc::new(Dropped(path))),
            Some(Step::Wait(n)) => self.waiting = n,
            Some(Step::Away(n)) => self.away = n,
            Some(Step::Shot(name)) => {
                let path = self.out.join(name);
                self.shoot(ctx, path, false);
            }
            None => ctx.send_viewport_cmd(ViewportCommand::Close),
        }
    }

    /// Saves this frame as a picture, or at half its size.
    fn shoot(&self, ctx: &Context, path: PathBuf, half: bool) {
        let left = self.waiting_for_shot.clone();
        *left.lock().expect("not poisoned") += 1;
        ctx.request_screenshot(move |image: Arc<ColorImage>| {
            let [w, h] = image.resolution();
            let by = if half { 2 } else { 1 };
            let (w2, h2) = (w / by, h / by);
            let mut rgb = Vec::with_capacity(w2 * h2 * 3);
            for y in 0..h2 {
                for x in 0..w2 {
                    let block = (0..by * by).map(|i| image.pixels()[(y * by + i / by) * w + x * by + i % by]);
                    let sum = block.fold([0_usize; 3], |s, p| [s[0] + p.r() as usize, s[1] + p.g() as usize, s[2] + p.b() as usize]);
                    rgb.extend(sum.map(|v| (v / (by * by)) as u8));
                }
            }
            if let Err(e) = export::save_png(&path, w2 as u32, h2 as u32, &rgb) {
                eprintln!("{e}");
            }
            *left.lock().expect("not poisoned") -= 1;
        });
    }

    /// Screenshots don't hold the pointer, so a film draws its own.
    pub fn draw_pointer(&self, ctx: &Context) {
        if self.film.is_none() {
            return;
        }
        let painter = ctx.layer_painter(LayerId::new(Order::Debug, Id::unique("film pointer")));
        let (p, (down, frames)) = (self.pointer, self.pressed);
        if down || frames < 14 {
            let fade = if down { 1.0 } else { 1.0 - frames as f32 / 14.0 };
            let size = if down { 13.0 } else { 13.0 + frames as f32 };
            painter.circle(p, size, Color32::WHITE.gamma_multiply(0.18 * fade), Stroke::new(1.5, Color32::WHITE.gamma_multiply(0.8 * fade)));
        }
        match ctx.output(|o| o.cursor_icon) {
            CursorIcon::None => {} // the brush shows where it is
            CursorIcon::Crosshair => {
                for (width, color) in [(4.0, Color32::from_black_alpha(170)), (1.8, Color32::WHITE)] {
                    painter.line_segment([p - vec2(10.0, 0.0), p + vec2(10.0, 0.0)], Stroke::new(width, color));
                    painter.line_segment([p - vec2(0.0, 10.0), p + vec2(0.0, 10.0)], Stroke::new(width, color));
                }
            }
            _ => {
                let at = |x: f32, y: f32| p + vec2(x, y) * 1.35;
                // An arrow in two parts, because only shapes without dents can be filled.
                let outline = vec![at(0.0, 0.0), at(0.0, 16.0), at(3.8, 12.4), at(6.4, 18.4), at(9.0, 17.3), at(6.4, 11.5), at(11.6, 11.5)];
                painter.add(Shape::closed_line(outline, Stroke::new(3.0, Color32::BLACK)));
                painter.add(Shape::convex_polygon(vec![at(0.0, 0.0), at(0.0, 16.0), at(4.6, 11.5), at(11.6, 11.5)], Color32::WHITE, Stroke::NONE));
                painter.add(Shape::convex_polygon(vec![at(3.2, 11.0), at(6.4, 18.4), at(9.0, 17.3), at(5.8, 10.0)], Color32::WHITE, Stroke::NONE));
            }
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

/// A hand that films use to move the pointer.
struct Hand {
    at: Pos2,
    /// How far it gets in one frame when drawing. It moves twice as fast between drawings.
    pace: f32,
}

/// Moves the pointer there as a hand would: slowly at first and at the end.
fn go(steps: &mut VecDeque<Step>, hand: &mut Hand, to: Pos2) {
    let at = hand.at;
    let frames = (at.distance(to) / (hand.pace * 2.2)).clamp(5.0, 42.0) as usize;
    for i in 1..=frames {
        let t = i as f32 / frames as f32;
        steps.push_back(Step::Input(vec![Event::PointerMoved(at.lerp(to, t * t * (3.0 - 2.0 * t)))]));
    }
    hand.at = to;
}

/// Points along a smooth curve through others, a few apart.
fn curve(through: &[Pos2], pace: f32) -> Vec<Pos2> {
    let point = |i: isize| through[i.clamp(0, through.len() as isize - 1) as usize].to_vec2();
    let mut fine = vec![];
    for i in 0..through.len() as isize - 1 {
        let (a, b, c, d) = (point(i - 1), point(i), point(i + 1), point(i + 2));
        fine.extend((0..64).map(|k| {
            let t = k as f32 / 64.0;
            (((d - a + (b - c) * 3.0) * t + (a * 2.0 - b * 5.0 + c * 4.0 - d)) * t + (c - a)) * (t / 2.0) + b
        }));
    }
    fine.push(point(isize::MAX));
    let mut out = vec![fine[0].to_pos2()];
    let mut gone = 0.0;
    for w in fine.windows(2) {
        gone += (w[1] - w[0]).length();
        if gone >= pace {
            gone = 0.0;
            out.push(w[1].to_pos2());
        }
    }
    out.push(fine[fine.len() - 1].to_pos2());
    out
}

fn add(steps: &mut VecDeque<Step>, hand: &mut Hand, line: &str) -> Option<()> {
    let (what, rest) = line.split_once(' ').unwrap_or((line, ""));
    let numbers: Vec<f32> = rest.split_whitespace().filter_map(|w| w.parse().ok()).collect();
    let press = |pos, button, pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
    match (what, &numbers[..]) {
        ("go", &[x, y]) => {
            go(steps, hand, pos2(x, y));
            return Some(());
        }
        ("pace", &[n]) if n > 0.0 => {
            hand.pace = n;
            return Some(());
        }
        ("tap", &[x, y]) => {
            let at = pos2(x, y);
            go(steps, hand, at);
            steps.extend([Step::Wait(1), Step::Input(vec![press(at, PointerButton::Primary, true)]), Step::Wait(3), Step::Input(vec![press(at, PointerButton::Primary, false)]), Step::Wait(3)]);
            return Some(());
        }
        ("draw", n) if n.len() >= 4 && n.len() % 2 == 0 => {
            let path = curve(&n.chunks(2).map(|p| pos2(p[0], p[1])).collect::<Vec<_>>(), hand.pace);
            go(steps, hand, path[0]);
            steps.push_back(Step::Input(vec![press(path[0], PointerButton::Primary, true)]));
            steps.extend(path.iter().map(|p| Step::Input(vec![Event::PointerMoved(*p)])));
            hand.at = path[path.len() - 1];
            steps.extend([Step::Wait(2), Step::Input(vec![press(hand.at, PointerButton::Primary, false)]), Step::Wait(8)]);
            return Some(());
        }
        ("write", _) => {
            for c in rest.chars() {
                steps.extend([Step::Input(vec![Event::Text(c.into())]), Step::Wait(2)]);
            }
            return Some(());
        }
        ("wheel", &[x, y, by, frames]) => {
            go(steps, hand, pos2(x, y));
            for _ in 0..frames as usize {
                steps.push_back(Step::Input(vec![Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, by / frames), phase: TouchPhase::Move, modifiers: Modifiers::NONE, source: MouseWheelSource::Wheel }]));
            }
            steps.push_back(Step::Wait(14));
            return Some(());
        }
        ("film", _) => {
            let (folder, every) = rest.rsplit_once(' ')?;
            steps.push_back(Step::Film(folder.into(), every.parse().ok().filter(|n| *n > 0)?));
            return Some(());
        }
        ("cut", _) => {
            steps.push_back(Step::Cut);
            return Some(());
        }
        _ => {}
    }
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
