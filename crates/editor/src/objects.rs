//! Working with objects on the map: choosing, moving, placing and drawing them.

use crate::{Chosen, Editor, Tool, theme};
use eframe::egui::*;
use map_core::{Command, demo::Rng, geometry::{self, Point, distance}, intent::{self, On, RouteKind}, objects::{Area, Holds, Id, Kind, Line, Note, Object, Scene, Stamp, Text}, scatter::Scatter};
use map_render::stage::{self, Box2};
use std::{cell::RefCell, collections::{BTreeMap, BTreeSet}, rc::Rc, sync::Arc};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    One,
    Brush,
    Fill,
}

/// How lines and shapes are drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Trace {
    Freehand,
    Points,
    Rectangle,
    Ellipse,
}

#[derive(Clone, Debug)]
enum Drag {
    /// Nothing yet: a press that may turn into something.
    Box { from: Point, add: bool },
    Move { from: Point, clicked: Id, was_chosen: bool },
    Scale { about: Point, from: Point },
    Turn { about: Point, from: Point },
    /// Makes a stamp wider or narrower.
    Stretch(Id),
    Handle { id: Id, ring: usize, index: usize },
}

/// What is chosen, looked up once and kept until the choice or the map changes.
#[derive(Default)]
pub struct Selection {
    /// The number of changes to the map, and the ids.
    key: (u64, BTreeSet<Id>),
    pub groups: Vec<Arc<Object>>,
    /// Everything but the groups.
    pub parts: Vec<Arc<Object>>,
    /// The parts that aren't locked.
    pub targets: Vec<Arc<Object>>,
}

/// A scene with changed copies in it.
pub struct Moving {
    /// The number of changes to the map when it was made, and the ids of the copies.
    key: (u64, Vec<Id>),
    scene: Scene,
}

impl std::ops::Deref for Moving {
    type Target = Scene;

    fn deref(&self) -> &Scene {
        &self.scene
    }
}

pub struct Objects {
    pub chosen: BTreeSet<Id>,
    selection: RefCell<Rc<Selection>>,
    /// The scene as last shown during a change, so that a drag only has to replace what it moves.
    pub moving: Option<Moving>,
    drag: Option<Drag>,
    pointer: Point,
    /// Where the button went down on screen, to tell a click from a drag.
    pressed_at: Pos2,
    moved: bool,
    /// Changed copies, shown before they become an undo step.
    pub preview: BTreeMap<Id, Arc<Object>>,
    /// The point last clicked on a line or shape: ring and number.
    pub handle: Option<(Id, usize, usize)>,
    pub clipboard: Vec<Arc<Object>>,
    /// Which types a click can choose.
    pub pickable: map_render::Show,
    pub this_layer_only: bool,

    pub stamp: Object,
    pub images: Vec<String>,
    pub place: Place,
    pub spacing: f32,
    pub vary: f32,
    pub turn: f32,
    pub flip: bool,
    pub on: On,
    pub clear: f32,
    pub reach: f32,
    pub size: f32,
    /// Picks the next image and its variations.
    roll: u64,
    placed: Vec<Object>,
    dabbed: Option<Point>,

    pub line: Line,
    pub line_trace: Trace,
    pub area: Area,
    pub area_trace: Trace,
    /// The line or shape being drawn.
    pub points: Vec<Point>,
    /// Places and moves things to the nearest corner or middle of a grid cell.
    pub snap: bool,
    pub text_style: String,
    pub note_color: [f32; 3],
    pub note_icon: String,
    /// Puts the cursor in the text box of the label just made.
    pub focus_text: bool,
}

impl Default for Objects {
    fn default() -> Self {
        Objects {
            chosen: BTreeSet::new(), selection: Default::default(), moving: None, drag: None, pointer: [0.0; 2], pressed_at: Pos2::ZERO, moved: false, preview: BTreeMap::new(), handle: None, clipboard: vec![],
            pickable: map_render::Show::ALL, this_layer_only: false,
            stamp: Object::new(Kind::Stamp(Stamp { shadow: 0.25, ..Stamp::new("pine", [0.0; 2], 200.0) })),
            images: ["pine", "pine-2", "pine-3", "pine-4", "pine-5", "pine-6"].map(str::to_owned).to_vec(),
            place: Place::One, spacing: 0.7, vary: 0.15, turn: 0.0, flip: true, on: On::Land, clear: 20.0, reach: 350.0, size: 130.0, roll: 1, placed: vec![], dabbed: None,
            line: RouteKind::River.line(), line_trace: Trace::Freehand, area: Area::default(), area_trace: Trace::Points, points: vec![],
            text_style: "City".into(), note_color: Note::default().color, note_icon: String::new(), snap: false, focus_text: false,
        }
    }
}

/// How close, in screen points, a click must be to a handle or thin line.
const NEAR: f32 = 9.0;
const TURN_AWAY: f32 = 28.0;

/// The point of some objects that lands on the grid when they are moved together.
fn anchor(objects: &[Arc<Object>]) -> Option<Point> {
    if let [o] = objects {
        return o.points().first().copied();
    }
    let points: Vec<Point> = objects.iter().flat_map(|o| o.points()).collect();
    map_core::Rect::around(&points, 0.0).map(|r| [(r.min[0] + r.max[0]) / 2.0, (r.min[1] + r.max[1]) / 2.0])
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

impl Objects {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Lets go of what is being dragged, leaving it where it is.
    pub fn stop_dragging(&mut self) {
        self.drag = None;
    }

    pub fn busy(&self) -> bool {
        self.drag.is_some() || !self.preview.is_empty() || !self.points.is_empty() || !self.placed.is_empty()
    }

    fn next_stamp(&self, at: Point) -> Object {
        let mut o = self.stamp.clone();
        let mut rng = Rng::new(self.roll * 7919);
        if let Kind::Stamp(s) = &mut o.kind {
            (s.at, s.size) = (at, self.size * (1.0 + rng.range(-self.vary, self.vary)));
            if let Some(image) = self.images.get((rng.unit() * self.images.len() as f32) as usize) {
                s.image.clone_from(image);
            }
            s.rotation += rng.range(-1.0, 1.0) * self.turn;
            s.flip_x ^= self.flip && rng.unit() < 0.5;
        }
        o
    }

    fn scatter(&self) -> Scatter {
        let size = [self.size * (1.0 - self.vary), self.size * (1.0 + self.vary)];
        Scatter { images: self.images.clone(), spacing: (self.size * self.spacing).max(8.0), size, turn: self.turn, flip: self.flip, seed: self.roll }
    }
}

impl Editor {
    /// The objects as they look now, including changes that aren't undo steps yet.
    pub fn scene(&self) -> Scene {
        let mut scene = self.doc.map.scene().clone();
        for (id, o) in &self.objects.preview {
            scene.objects.insert(*id, o.clone());
        }
        if let Some(layers) = &self.layers_preview {
            scene.layers = layers.clone();
        }
        if let Some((name, style)) = &self.style_preview {
            scene.styles.insert(name.clone(), style.clone());
        }
        scene
    }

    /// The scene with the changed copies, made from the one shown last if the same objects changed.
    pub fn moving_scene(&mut self) -> Moving {
        let preview = &self.objects.preview;
        match self.objects.moving.take() {
            Some(mut m) if m.key.0 == self.changes && m.key.1.iter().eq(preview.keys()) => {
                let mut changed = preview.iter().peekable();
                for (id, o) in m.scene.objects.iter_mut() {
                    if let Some((_, next)) = changed.next_if(|c| c.0 == id) {
                        o.clone_from(next);
                    }
                }
                m
            }
            _ => Moving { key: (self.changes, preview.keys().copied().collect()), scene: self.scene() },
        }
    }

    /// An object as it looks now.
    pub fn object(&self, id: Id) -> Option<Arc<Object>> {
        self.objects.preview.get(&id).or_else(|| self.doc.map.scene().objects.get(&id)).cloned()
    }

    /// The layer new objects go on.
    pub fn object_layer(&self) -> Id {
        let layers = &self.doc.map.scene().layers;
        let holds = |id: Id| layers.iter().any(|l| l.id == id && l.holds == Holds::Objects);
        match self.layer {
            Chosen::Upper(id) if holds(id) => id,
            _ => layers.iter().rev().find(|l| l.holds == Holds::Objects).map_or(0, |l| l.id),
        }
    }

    pub fn selection(&self) -> Rc<Selection> {
        let mut kept = self.objects.selection.borrow_mut();
        if kept.key.0 != self.changes || kept.key.1 != self.objects.chosen {
            let scene = self.doc.map.scene();
            let all = self.objects.chosen.iter().filter_map(|id| scene.objects.get(id)).cloned();
            let (groups, parts): (Vec<_>, Vec<_>) = all.partition(|o| o.kind == Kind::Group);
            let targets = parts.iter().filter(|o| !scene.state(o).2).cloned().collect();
            *kept = Rc::new(Selection { key: (self.changes, self.objects.chosen.clone()), groups, parts, targets });
        }
        kept.clone()
    }

    /// The chosen objects that can be changed, with groups replaced by what they hold.
    pub fn targets(&self) -> Vec<Arc<Object>> {
        self.selection().targets.clone()
    }

    pub fn set_preview(&mut self, objects: Vec<Arc<Object>>) {
        self.objects.preview = objects.into_iter().map(|o| (o.id, o)).collect();
        self.screen.stale = true;
    }

    /// Turns the previewed changes into an undo step.
    pub fn commit_preview(&mut self) {
        self.objects.moving = None;
        let scene = self.doc.map.scene();
        let changed: Vec<_> = std::mem::take(&mut self.objects.preview).into_values().filter(|o| scene.objects.get(&o.id).is_some_and(|old| old != o)).collect();
        self.screen.stale = true;
        if !changed.is_empty() {
            let label = match &changed[..] {
                [o] => format!("Change {}", o.title()),
                _ => format!("Change {} objects", changed.len()),
            };
            self.change_all(vec![Command::Replace { objects: changed }], &label);
        }
    }

    /// Changes the chosen objects at once.
    pub fn alter(&mut self, label: &str, change: impl Fn(&mut Object)) {
        let changed: Vec<_> = self.targets().iter().map(|o| {
            let mut o = (**o).clone();
            change(&mut o);
            Arc::new(o)
        }).collect();
        if !changed.is_empty() {
            self.change_all(vec![Command::Replace { objects: changed }], label);
        }
    }

    pub fn add_objects(&mut self, objects: Vec<Arc<Object>>, label: &str) {
        let first = self.doc.map.next_id();
        let before = self.doc.map.step_count();
        self.change_all(vec![Command::Add { objects }], label);
        if self.doc.map.step_count() > before {
            self.objects.chosen = self.doc.map.scene().objects.range(first..).map(|(id, _)| *id).collect();
        }
    }

    /// True if objects can be added to the current layer. Otherwise says why not.
    fn can_place(&mut self) -> bool {
        let scene = self.doc.map.scene();
        let Some(l) = scene.layer(self.object_layer()) else { return false };
        let (shown, _, locked) = scene.layer_state(l);
        self.message = match (shown, locked) {
            (false, _) => format!("The {} layer is hidden. Show it to add to it.", l.name),
            (_, true) => format!("The {} layer is locked.", l.name),
            _ => String::new(),
        };
        self.message.is_empty()
    }

    // ---- actions on what is chosen ----

    pub fn delete_chosen(&mut self) {
        let mut ids: Vec<Id> = self.targets().iter().map(|o| o.id).collect();
        let scene = self.doc.map.scene();
        // A group goes when nothing is left in it.
        let groups: BTreeSet<Id> = ids.iter().filter_map(|id| scene.objects.get(id)).map(|o| o.group).filter(|g| *g != 0).collect();
        let empty: Vec<Id> = groups.into_iter().filter(|g| scene.objects.contains_key(g) && scene.members(*g).all(|o| ids.contains(&o.id))).collect();
        ids.extend(empty);
        if !ids.is_empty() {
            let label = if ids.len() == 1 { format!("Delete {}", scene.objects[&ids[0]].title()) } else { String::new() };
            self.objects.chosen.clear();
            self.change_all(vec![Command::Remove { ids }], &label);
        }
    }

    /// Keeps a copy of what is chosen, and returns it as text for other maps.
    pub fn copy_chosen(&mut self) -> Option<String> {
        let scene = self.doc.map.scene();
        self.objects.clipboard = self.objects.chosen.iter().filter_map(|id| scene.objects.get(id)).cloned().collect();
        serde_json::to_string(&self.objects.clipboard).ok()
    }

    pub fn paste_text(&mut self, ctx: &Context, text: &str) {
        let Ok(objects) = serde_json::from_str::<Vec<Arc<Object>>>(text) else { return };
        if objects.is_empty() || objects.iter().any(|o| o.check().is_err()) {
            return;
        }
        self.objects.clipboard = objects;
        self.paste([40.0, 40.0]);
        // Another map may use images that aren't loaded here.
        self.message = self.gpu.load_map(&self.catalog.library, &self.doc.map).join("; ");
        self.screen.stale = true;
        ctx.request_repaint();
    }

    pub fn paste(&mut self, by: Point) {
        let (mut next, layer) = (self.doc.map.next_id(), self.object_layer());
        let mut ids = std::collections::HashMap::new();
        for o in &self.objects.clipboard {
            ids.insert(o.id, next);
            next += 1;
        }
        let scene = self.doc.map.scene();
        let copies: Vec<_> = intent::moved(scene, &self.objects.clipboard, [0.0; 2], by, 1.0, 0.0).into_iter().map(|o| {
            let layer = if scene.layer(o.layer).is_some() || o.layer == 0 { o.layer } else { layer };
            Arc::new(Object { id: ids[&o.id], group: ids.get(&o.group).copied().unwrap_or(0), layer, ..(*o).clone() })
        }).collect();
        if !copies.is_empty() {
            let label = if copies.len() == 1 { format!("Paste {}", copies[0].title()) } else { format!("Paste {} objects", copies.len()) };
            self.add_objects(copies, &label);
        }
    }

    /// Pastes with the middle of the copies at a point.
    pub fn paste_at(&mut self, at: Point) {
        let points: Vec<Point> = self.objects.clipboard.iter().flat_map(|o| o.points()).collect();
        if let Some(r) = map_core::Rect::around(&points, 0.0) {
            self.paste([at[0] - (r.min[0] + r.max[0]) / 2.0, at[1] - (r.min[1] + r.max[1]) / 2.0]);
            self.set_tool(Tool::Select);
        }
    }

    pub fn lock_chosen(&mut self, locked: bool) {
        let objects: Vec<_> = self.selection().parts.iter().filter(|o| o.locked != locked).map(|o| Arc::new(Object { locked, ..(**o).clone() })).collect();
        if !objects.is_empty() {
            self.change_all(vec![Command::Replace { objects }], if locked { "Lock" } else { "Unlock" });
        }
    }

    pub fn duplicate(&mut self) {
        let kept = std::mem::take(&mut self.objects.clipboard);
        self.copy_chosen();
        self.paste([40.0, 40.0]);
        self.objects.clipboard = kept;
    }

    pub fn group_chosen(&mut self) {
        let members = self.targets();
        if members.len() < 2 {
            return;
        }
        let id = self.doc.map.next_id();
        let layer = self.doc.map.scene().layer_of(&members[0]);
        let group = Object { id, name: "Group".into(), layer, ..Object::new(Kind::Group) };
        let old: BTreeSet<Id> = members.iter().map(|o| o.group).collect();
        let moved = members.iter().map(|o| Arc::new(Object { group: id, ..(**o).clone() })).collect();
        let mut commands = vec![Command::Add { objects: vec![Arc::new(group)] }, Command::Replace { objects: moved }];
        let scene = self.doc.map.scene();
        let empty: Vec<_> = old.into_iter().filter(|g| scene.objects.contains_key(g) && scene.members(*g).all(|o| self.objects.chosen.contains(&o.id))).collect();
        if !empty.is_empty() {
            commands.push(Command::Remove { ids: empty });
        }
        self.change_all(commands, "Group objects");
        self.objects.chosen.insert(id);
    }

    pub fn ungroup_chosen(&mut self) {
        let scene = self.doc.map.scene();
        let groups: BTreeSet<Id> = self.objects.chosen.iter().filter_map(|id| scene.objects.get(id)).map(|o| if o.kind == Kind::Group { o.id } else { o.group }).filter(|g| scene.objects.contains_key(g)).collect();
        if groups.is_empty() {
            return;
        }
        let members: Vec<_> = groups.iter().flat_map(|g| scene.members(*g)).map(|o| Arc::new(Object { group: 0, ..(**o).clone() })).collect();
        self.objects.chosen = members.iter().map(|o| o.id).collect();
        let mut commands = vec![Command::Remove { ids: groups.into_iter().collect() }];
        if !members.is_empty() {
            commands.insert(0, Command::Replace { objects: members });
        }
        self.change_all(commands, "Ungroup");
    }

    /// The nearest corner or middle of a grid cell, if snapping is on.
    fn snapped(&self, p: Point) -> Point {
        if self.objects.snap { self.grid().snap(p) } else { p }
    }

    /// Lines up what is chosen, or spaces it out.
    pub fn align_chosen(&mut self, how: map_core::align::Align) {
        let scene = self.doc.map.scene();
        let area = |o: &Object| map_core::Rect::around(&stage::outline(&self.gpu.images, scene, o)?.corners(), 0.0);
        match map_core::align::align(&self.targets(), how, &self.grid(), area) {
            Ok(objects) if objects.is_empty() => {}
            Ok(objects) => self.change_all(vec![Command::Replace { objects }], match how {
                map_core::align::Align::SpaceAcross | map_core::align::Align::SpaceDown => "Space out evenly",
                map_core::align::Align::Grid => "Move to the grid",
                _ => "Align",
            }),
            Err(e) => self.message = map_core::title(&e),
        }
    }

    pub fn combine_chosen(&mut self, how: geometry::Combine) {
        match intent::combine(&self.targets(), how) {
            Ok(commands) => self.change_all(commands, match how {
                geometry::Combine::Join => "Join shapes",
                geometry::Combine::Subtract => "Subtract shapes",
                geometry::Combine::Overlap => "Keep overlap",
            }),
            Err(e) => self.message = e,
        }
    }

    /// Joins two lines end to end.
    pub fn join_lines(&mut self) {
        let lines: Vec<_> = self.targets().into_iter().filter(|o| matches!(o.kind, Kind::Line(_))).collect();
        let [a, b] = &lines[..] else { return };
        let (Kind::Line(la), Kind::Line(lb)) = (&a.kind, &b.kind) else { return };
        let (mut pa, mut pb) = (la.points.clone(), lb.points.clone());
        // Turn them so that the nearest ends meet.
        let gap = |p: &[Point], q: &[Point]| distance(p[p.len() - 1], q[0]);
        let mut best = (f32::MAX, false, false);
        for (ra, rb) in [(false, false), (false, true), (true, false), (true, true)] {
            let flip = |p: &[Point], r: bool| if r { p.iter().rev().copied().collect::<Vec<_>>() } else { p.to_vec() };
            let d = gap(&flip(&pa, ra), &flip(&pb, rb));
            if d < best.0 {
                best = (d, ra, rb);
            }
        }
        if best.1 {
            pa.reverse();
        }
        if best.2 {
            pb.reverse();
        }
        if best.0 < 2.0 {
            pb.remove(0);
        }
        pa.extend(pb);
        let start = la.taper[best.1 as usize];
        let end = lb.taper[!best.2 as usize] * lb.width / la.width.max(1.0);
        let joined = Object { kind: Kind::Line(Line { points: pa, taper: [start, end.min(4.0)], ..la.clone() }), ..(**a).clone() };
        self.change_all(vec![Command::Replace { objects: vec![Arc::new(joined)] }, Command::Remove { ids: vec![b.id] }], "Join lines");
    }

    /// Cuts a line in two at the chosen point.
    pub fn cut_line(&mut self) {
        let Some((id, _, i)) = self.objects.handle else { return };
        let Some(o) = self.object(id) else { return };
        let Kind::Line(l) = &o.kind else { return };
        let part = |points: Vec<Point>, taper| Kind::Line(Line { points, closed: false, taper, ..l.clone() });
        self.objects.handle = None;
        if l.closed {
            let mut points = l.points.clone();
            points.rotate_left(i);
            points.push(points[0]);
            return self.change_all(vec![Command::Replace { objects: vec![Arc::new(Object { kind: part(points, l.taper), ..(*o).clone() })] }], "Open line");
        }
        if i == 0 || i + 1 >= l.points.len() {
            self.message = "Choose a point between the ends to cut there".into();
            return;
        }
        let (a, b) = (l.points[..=i].to_vec(), l.points[i..].to_vec());
        // Both parts keep the width the line has at the cut.
        let length = |p: &[Point]| p.windows(2).map(|p| distance(p[0], p[1])).sum::<f32>();
        let middle = l.taper[0] + (l.taper[1] - l.taper[0]) * length(&a) / length(&l.points).max(1.0);
        self.change_all(vec![
            Command::Replace { objects: vec![Arc::new(Object { kind: part(a, [l.taper[0], middle]), ..(*o).clone() })] },
            Command::Add { objects: vec![Arc::new(Object { id: 0, kind: part(b, [middle, l.taper[1]]), ..(*o).clone() })] },
        ], "Cut line");
    }

    pub fn delete_handle(&mut self) -> bool {
        let Some((id, ring, i)) = self.objects.handle.take() else { return false };
        let Some(mut o) = self.object(id).map(|o| (*o).clone()) else { return false };
        let points = match &mut o.kind {
            Kind::Line(l) if l.points.len() > 2 => &mut l.points,
            Kind::Text(t) if t.path.len() > 2 => &mut t.path,
            Kind::Shape(a) if a.rings.get(ring).is_some_and(|r| r.len() > 3) => &mut a.rings[ring],
            _ => return false,
        };
        if i < points.len() {
            points.remove(i);
        }
        self.change_all(vec![Command::Replace { objects: vec![Arc::new(o)] }], "Remove point");
        true
    }

    /// The box around everything chosen.
    pub fn chosen_box(&self) -> Option<Box2> {
        let scene = self.doc.map.scene();
        let selection = self.selection();
        if let [o] = &selection.parts[..] {
            return stage::outline(&self.gpu.images, scene, self.objects.preview.get(&o.id).unwrap_or(o));
        }
        // Both lists are in order of id, so walking along them together finds the changed copies.
        let mut changed = self.objects.preview.values().peekable();
        let mut points = Vec::with_capacity(selection.parts.len() * 4);
        for o in &selection.parts {
            while changed.next_if(|c| c.id < o.id).is_some() {}
            let o = changed.next_if(|c| c.id == o.id).unwrap_or(o);
            points.extend(stage::outline(&self.gpu.images, scene, o).into_iter().flat_map(|b| b.corners()));
        }
        let r = map_core::Rect::around(&points, 0.0)?;
        Some(Box2 { at: [(r.min[0] + r.max[0]) / 2.0, (r.min[1] + r.max[1]) / 2.0], half: [(r.max[0] - r.min[0]) / 2.0, (r.max[1] - r.min[1]) / 2.0], rotation: 0.0 })
    }

    /// Everything a click on this object chooses: its whole group, or just itself.
    pub fn with_group(&self, id: Id, alone: bool) -> BTreeSet<Id> {
        let scene = self.doc.map.scene();
        let group = scene.objects.get(&id).map_or(0, |o| if o.kind == Kind::Group { id } else { o.group });
        if alone || !scene.objects.contains_key(&group) {
            return BTreeSet::from([id]);
        }
        scene.members(group).map(|o| o.id).chain([group]).collect()
    }

    pub fn pick_object(&self, p: Point, zoom: f32) -> Option<Id> {
        self.object_at(p, zoom, &|locked| !locked)
    }

    /// The topmost object at a point, among those whose being locked or not is wanted.
    pub fn object_at(&self, p: Point, zoom: f32, wanted: &dyn Fn(bool) -> bool) -> Option<Id> {
        let scene = self.doc.map.scene();
        let mut show = self.show;
        let want = self.objects.pickable;
        show.stamps &= want.stamps;
        show.lines &= want.lines;
        show.shapes &= want.shapes;
        show.text &= want.text;
        show.notes &= want.notes;
        let layer = self.object_layer();
        stage::at_point(&self.gpu.images, scene, &show, p, NEAR * 0.6 / zoom).into_iter().find(|id| {
            let o = &scene.objects[id];
            wanted(scene.state(o).2) && (!self.objects.this_layer_only || scene.layer_of(o) == layer)
        })
    }

    /// The points of the one chosen line or shape, which can be dragged.
    fn handles(&self) -> Vec<(Id, usize, usize, Point)> {
        let selection = self.selection();
        let [o] = &selection.targets[..] else { return vec![] };
        let Some(o) = self.object(o.id) else { return vec![] };
        let list = |ring: usize, points: &[Point]| points.iter().enumerate().map(|(i, p)| (o.id, ring, i, *p)).collect::<Vec<_>>();
        match &o.kind {
            Kind::Line(l) => list(0, &l.points),
            Kind::Text(t) => list(0, &t.path),
            Kind::Shape(a) => a.rings.iter().enumerate().flat_map(|(i, r)| list(i, r)).collect(),
            _ => vec![],
        }
    }

    /// The curve that the one chosen label follows.
    fn label_curve(&self) -> Option<Vec<Point>> {
        match &self.targets()[..] {
            [o] => match &o.kind {
                Kind::Text(t) if t.path.len() > 1 => Some(geometry::smooth(&t.path, false)),
                _ => None,
            },
            _ => None,
        }
    }

    /// The middles of both sides of the one chosen stamp, which can be dragged to stretch it.
    fn sides(&self) -> Option<(Id, [Point; 2])> {
        let selection = self.selection();
        let ([o], [_]) = (&selection.targets[..], &selection.parts[..]) else { return None };
        if !matches!(o.kind, Kind::Stamp(_)) {
            return None;
        }
        let f = self.chosen_box()?;
        Some((o.id, [-1.0, 1.0].map(|k| {
            let q = geometry::turn([f.half[0] * k, 0.0], f.rotation);
            [f.at[0] + q[0], f.at[1] + q[1]]
        })))
    }

    // ---- the mouse ----

    /// Handles the mouse for the object tools. `at` is where it is on the map.
    pub fn object_mouse(&mut self, ui: &Ui, r: &Response, at: Option<Point>, zoom: f32) {
        let (pressed, down, released, double, keys, right) = ui.input(|i| {
            (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.button_double_clicked(PointerButton::Primary), i.modifiers, i.pointer.secondary_clicked())
        });
        let Some(at) = at else { return };
        let exact = at;
        // Lines and shapes drawn freehand, and scattered stamps, stay where the hand goes.
        let one_place = match self.tool {
            Tool::Stamp => self.objects.place == Place::One,
            Tool::Line | Tool::Shape => self.trace() != Trace::Freehand,
            _ => true,
        };
        let at = if self.tool != Tool::Select && one_place { self.snapped(at) } else { at };
        let pressed = pressed && r.contains_pointer();
        let moved = self.objects.pointer != at;
        self.objects.pointer = at;
        match self.tool {
            Tool::Select => self.select_mouse(ui, at, zoom, pressed, down, released, double, keys),
            Tool::Stamp => self.stamp_mouse(at, r, pressed, down, released, moved),
            Tool::Line | Tool::Shape => self.trace_mouse(at, zoom, r, pressed, down, released, double, right, keys, moved),
            Tool::Text if !pressed && !self.objects.points.is_empty() => self.draw_label(at, released, zoom),
            Tool::Text | Tool::Note if pressed => {
                let hit = self.pick_object(exact, zoom).filter(|id| match &self.doc.map.scene().objects[id].kind {
                    Kind::Text(_) => self.tool == Tool::Text,
                    Kind::Note(_) => self.tool == Tool::Note,
                    _ => false,
                });
                if let Some(id) = hit {
                    self.objects.focus_text = true;
                    self.objects.chosen = BTreeSet::from([id]);
                } else if self.tool == Tool::Text && self.can_place() {
                    // It becomes a plain label on a click, or follows the curve if the mouse is dragged.
                    self.objects.points = vec![at];
                    if released {
                        self.draw_label(at, true, zoom);
                    }
                } else {
                    self.add_words(at);
                }
            }
            _ => {}
        }
    }

    fn draw_label(&mut self, at: Point, released: bool, zoom: f32) {
        let points = &mut self.objects.points;
        if points.last().is_some_and(|p| distance(*p, at) * zoom > 3.0) {
            points.push(at);
        }
        if !released {
            return;
        }
        let mut path = std::mem::take(points);
        let (first, last) = (path[0], path[path.len() - 1]);
        if distance(first, last) * zoom < 40.0 {
            return self.add_words(first);
        }
        path = geometry::simplify(&path, 10.0 / zoom);
        // Enough points to bend it further by hand.
        while path.len() < 4 {
            let longest = (1..path.len()).max_by(|a, b| distance(path[a - 1], path[*a]).total_cmp(&distance(path[b - 1], path[*b]))).unwrap_or(1);
            let (a, b) = (path[longest - 1], path[longest]);
            path.insert(longest, [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]);
        }
        // Drawn from right to left, the words would be upside down.
        if last[0] < first[0] {
            path.reverse();
        }
        self.add_label(first, path);
    }

    /// Adds a label, or with the Note tool a note, ready for typing.
    pub fn add_words(&mut self, at: Point) {
        self.add_label(at, vec![]);
    }

    fn add_label(&mut self, at: Point, path: Vec<Point>) {
        if !self.can_place() {
            return;
        }
        self.objects.focus_text = true;
        let kind = if self.tool == Tool::Text {
            Kind::Text(Text { text: "New label".into(), at, path, style: self.objects.text_style.clone(), ..Text::default() })
        } else {
            Kind::Note(Note { title: "New note".into(), at, color: self.objects.note_color, icon: self.objects.note_icon.clone(), ..Note::default() })
        };
        let o = Object { layer: self.object_layer(), ..Object::new(kind) };
        self.add_objects(vec![Arc::new(o)], if self.tool == Tool::Text { "Add label" } else { "Add note" });
    }

    #[allow(clippy::too_many_arguments)]
    fn select_mouse(&mut self, ui: &Ui, at: Point, zoom: f32, pressed: bool, down: bool, released: bool, double: bool, keys: Modifiers) {
        let on_screen = ui.input(|i| i.pointer.latest_pos()).unwrap_or_default();
        // Known only when the button comes up for the second time.
        if double && !self.objects.moved {
            self.objects.drag = None;
            self.commit_preview();
            let hit = self.pick_object(at, zoom);
            // Beside the words of a chosen label, its curve gets another point.
            if hit.is_none_or(|id| !self.objects.chosen.contains(&id)) && self.label_curve().is_some_and(|c| geometry::distance_to_path(at, &c) < NEAR / zoom) && self.add_point(at) {
                return;
            }
            if let Some(id) = hit {
                self.objects.focus_text = matches!(self.doc.map.scene().objects[&id].kind, Kind::Text(_) | Kind::Note(_));
                if self.objects.focus_text || self.handles().len() < 2 || !self.add_point(at) {
                    self.objects.chosen = BTreeSet::from([id]);
                }
            }
            return;
        }
        if pressed {
            (self.objects.moved, self.objects.pressed_at) = (false, on_screen);
            self.commit_preview();
            let near = NEAR / zoom;
            let frame = self.chosen_box().filter(|_| !self.selection().targets.is_empty());
            let handles = self.handles();
            let handle = handles.iter().filter(|h| distance(h.3, at) < near).min_by(|a, b| distance(a.3, at).total_cmp(&distance(b.3, at)));
            if let Some(&(id, ring, index, _)) = handle {
                self.objects.handle = Some((id, ring, index));
                self.objects.drag = Some(Drag::Handle { id, ring, index });
                return;
            }
            self.objects.handle = None;
            if let Some(f) = frame {
                let up = geometry::turn([0.0, -f.half[1] - TURN_AWAY / zoom], f.rotation);
                if distance([f.at[0] + up[0], f.at[1] + up[1]], at) < near {
                    self.objects.drag = Some(Drag::Turn { about: f.at, from: at });
                    return;
                }
                if let Some((id, sides)) = self.sides() && sides.iter().any(|p| distance(*p, at) < near) {
                    self.objects.drag = Some(Drag::Stretch(id));
                    return;
                }
                // A click on the curve may be the first half of a double-click, so the label stays chosen.
                if self.pick_object(at, zoom).is_none() && self.label_curve().is_some_and(|c| geometry::distance_to_path(at, &c) < near) {
                    return;
                }
                if handles.is_empty() && f.corners().iter().any(|c| distance(*c, at) < near) {
                    self.objects.drag = Some(Drag::Scale { about: f.at, from: at });
                    return;
                }
            }
            match self.pick_object(at, zoom) {
                Some(id) => {
                    let ids = self.with_group(id, keys.alt);
                    let was_chosen = self.objects.chosen.contains(&id);
                    if keys.shift || keys.command {
                        if was_chosen {
                            ids.iter().for_each(|i| {
                                self.objects.chosen.remove(i);
                            });
                        } else {
                            self.objects.chosen.extend(ids);
                        }
                        return;
                    }
                    if !was_chosen || keys.alt {
                        self.objects.chosen = ids;
                    }
                    self.objects.drag = Some(Drag::Move { from: at, clicked: id, was_chosen });
                }
                None => self.objects.drag = Some(Drag::Box { from: at, add: keys.shift || keys.command }),
            }
            return;
        }
        let Some(drag) = self.objects.drag.clone() else { return };
        if down || released {
            if on_screen.distance(self.objects.pressed_at) > 3.0 {
                self.objects.moved = true;
            }
            if self.objects.moved {
                self.drag_objects(&drag, at, keys.shift);
            }
        }
        if released || !down {
            self.objects.drag = None;
            match drag {
                Drag::Box { from, add } => {
                    if !add {
                        self.objects.chosen.clear();
                    }
                    if self.objects.moved {
                        let found = self.inside_box(from, at);
                        self.objects.chosen.extend(found);
                    }
                }
                // A plain click on one of several chosen objects chooses just that one.
                Drag::Move { clicked, was_chosen: true, .. } if !self.objects.moved && self.objects.chosen.len() > 1 => {
                    self.objects.chosen = self.with_group(clicked, false);
                }
                _ => {}
            }
            self.commit_preview();
        }
    }

    fn inside_box(&self, a: Point, b: Point) -> BTreeSet<Id> {
        let Some(area) = map_core::Rect::around(&[a, b], 0.0) else { return BTreeSet::new() };
        let (scene, layer, want) = (self.doc.map.scene(), self.object_layer(), self.objects.pickable);
        let show = self.show;
        scene.objects.values().filter(|o| {
            let on = match o.kind {
                Kind::Stamp(_) => want.stamps && show.stamps,
                Kind::Line(_) => want.lines && show.lines,
                Kind::Shape(_) => want.shapes && show.shapes,
                Kind::Text(_) => want.text && show.text,
                Kind::Note(_) => want.notes && show.notes,
                Kind::Group => false,
            };
            let (shown, _, locked) = scene.state(o);
            on && shown && !locked && (!self.objects.this_layer_only || scene.layer_of(o) == layer)
                && stage::outline(&self.gpu.images, scene, o).is_some_and(|f| area.overlaps(&map_core::Rect { min: f.at, max: f.at }))
        }).flat_map(|o| self.with_group(o.id, false)).collect()
    }

    fn drag_objects(&mut self, drag: &Drag, at: Point, even: bool) {
        let scene = self.doc.map.scene();
        let selection = self.selection();
        let targets = &selection.targets;
        let snapped = self.snapped(at);
        let next = match drag {
            Drag::Box { .. } => return,
            Drag::Move { from, .. } => {
                let mut by = sub(at, *from);
                if self.objects.snap && let Some(middle) = anchor(targets) {
                    let to = self.snapped([middle[0] + by[0], middle[1] + by[1]]);
                    by = sub(to, middle);
                }
                if even {
                    by = if by[0].abs() > by[1].abs() { [by[0], 0.0] } else { [0.0, by[1]] };
                }
                intent::moved(scene, targets, [0.0; 2], by, 1.0, 0.0)
            }
            Drag::Scale { about, from } => {
                let scale = (distance(*about, at) / distance(*about, *from).max(1.0)).clamp(0.02, 50.0);
                intent::moved(scene, targets, *about, [0.0; 2], scale, 0.0)
            }
            Drag::Turn { about, from } => {
                let angle = |p: Point| (p[1] - about[1]).atan2(p[0] - about[0]).to_degrees();
                let mut turn = angle(at) - angle(*from);
                if even {
                    turn = (turn / 15.0).round() * 15.0;
                }
                intent::moved(scene, targets, *about, [0.0; 2], 1.0, turn)
            }
            Drag::Stretch(id) => {
                let Some(mut o) = scene.objects.get(id).map(|o| (**o).clone()) else { return };
                let Kind::Stamp(s) = &mut o.kind else { return };
                let across = geometry::turn(sub(at, s.at), -s.rotation)[0].abs();
                let own = s.size * 0.5 * self.gpu.images.aspect(&s.image);
                let stretch = (across / own.max(0.1)).clamp(0.05, 20.0);
                // It is easy to get its own shape back.
                s.stretch = if (stretch - 1.0).abs() < 0.03 { 1.0 } else { stretch };
                vec![Arc::new(o)]
            }
            Drag::Handle { id, ring, index } => {
                let Some(mut o) = scene.objects.get(id).map(|o| (**o).clone()) else { return };
                let points = match &mut o.kind {
                    Kind::Line(l) => Some(&mut l.points),
                    Kind::Text(t) => Some(&mut t.path),
                    Kind::Shape(a) => a.rings.get_mut(*ring),
                    _ => None,
                };
                let Some(p) = points.and_then(|p| p.get_mut(*index)) else { return };
                *p = snapped;
                vec![Arc::new(o)]
            }
        };
        self.set_preview(next);
    }

    /// Adds a point to the chosen line or shape where it was double-clicked.
    fn add_point(&mut self, at: Point) -> bool {
        let targets = self.targets();
        let [o] = &targets[..] else { return false };
        let mut o = (**o).clone();
        let id = o.id;
        let nearest = |points: &[Point], closed: bool| {
            let n = points.len();
            (0..if closed { n } else { n - 1 }).map(|i| (geometry::distance_to_segment(at, points[i], points[(i + 1) % n]), i + 1)).min_by(|a, b| a.0.total_cmp(&b.0))
        };
        let (ring, i) = match &mut o.kind {
            Kind::Line(l) => {
                let Some((_, i)) = nearest(&l.points, l.closed) else { return false };
                l.points.insert(i, at);
                (0, i)
            }
            Kind::Text(t) if t.path.len() > 1 => {
                let Some((_, i)) = nearest(&t.path, false) else { return false };
                t.path.insert(i, at);
                (0, i)
            }
            Kind::Shape(a) => {
                let best = a.rings.iter().enumerate().filter_map(|(r, p)| nearest(p, true).map(|(d, i)| (d, r, i))).min_by(|a, b| a.0.total_cmp(&b.0));
                let Some((_, r, i)) = best else { return false };
                a.rings[r].insert(i, at);
                (r, i)
            }
            _ => return false,
        };
        self.change_all(vec![Command::Replace { objects: vec![Arc::new(o)] }], "Add point");
        self.objects.handle = Some((id, ring, i));
        true
    }

    fn stamp_mouse(&mut self, at: Point, r: &Response, pressed: bool, down: bool, released: bool, moved: bool) {
        if pressed && self.can_place() {
            match self.objects.place {
                Place::One => {
                    let o = Object { layer: self.object_layer(), ..self.objects.next_stamp(at) };
                    let label = format!("Add {}", o.title());
                    self.objects.roll += 1;
                    self.add_objects(vec![Arc::new(o)], &label);
                    self.objects.chosen.clear();
                }
                Place::Brush => {
                    (self.objects.placed, self.objects.dabbed) = (vec![], None);
                    self.dab(at);
                }
                Place::Fill => self.objects.points = vec![at],
            }
        } else if down && self.objects.place == Place::Brush && self.objects.dabbed.is_some_and(|p| distance(p, at) > self.objects.reach * 0.3) {
            self.dab(at);
        } else if down && self.objects.place == Place::Fill && self.objects.points.last().is_some_and(|p| distance(*p, at) > 12.0) {
            self.objects.points.push(at);
        }
        if released && self.objects.dabbed.take().is_some() {
            let placed = std::mem::take(&mut self.objects.placed);
            self.place_group(placed);
        }
        if released && self.objects.place == Place::Fill {
            let outline = std::mem::take(&mut self.objects.points);
            if outline.len() >= 3 {
                let s = self.objects.scatter();
                let points = intent::spread(&self.doc.map, &s, &outline, self.objects.on, self.objects.clear);
                let placed = s.stamps(&points, &self.objects.stamp);
                self.place_group(placed);
            }
        }
        if !down && (moved || pressed) {
            let ghost = (self.objects.place == Place::One && r.contains_pointer()).then(|| {
                let mut o = self.objects.next_stamp(at);
                o.opacity *= 0.65;
                o
            });
            self.set_loose(ghost);
        }
    }

    fn place_group(&mut self, placed: Vec<Object>) {
        self.objects.roll += 1;
        self.set_loose([]);
        if placed.is_empty() {
            self.message = "Nothing fits there. Try a smaller spacing, or another setting for where stamps may go.".into();
            return;
        }
        let layer = self.object_layer();
        let name = map_core::title(map_render::library::family(&self.objects.images[0]).rsplit('/').next().unwrap_or_default());
        let placed: Vec<_> = placed.into_iter().map(|o| Object { layer, ..o }).collect();
        let count = placed.len();
        let objects = intent::group(&self.doc.map, &name, layer, placed);
        self.add_objects(objects, &format!("Scatter {name} ({count})"));
        self.objects.chosen.clear();
    }

    /// One touch of the scatter brush.
    fn dab(&mut self, at: Point) {
        let k = &mut self.objects;
        k.dabbed = Some(at);
        k.roll += 1;
        let outline = map_core::Shape::ellipse([at[0] - k.reach, at[1] - k.reach], [at[0] + k.reach, at[1] + k.reach]);
        let taken = k.placed.iter().flat_map(Object::points).collect();
        let s = k.scatter();
        let points = intent::spread_more(&self.doc.map, &s, &outline, k.on, k.clear, taken);
        k.placed.extend(s.stamps(&points, &k.stamp));
        let placed = k.placed.clone();
        self.set_loose(placed);
    }

    pub fn set_loose(&mut self, objects: impl IntoIterator<Item = Object>) {
        self.screen.loose.set_loose(&self.gpu, self.doc.map.scene(), objects);
    }

    fn trace(&self) -> Trace {
        if self.tool == Tool::Line { self.objects.line_trace } else { self.objects.area_trace }
    }

    /// The line or shape that these points make.
    fn traced(&self, points: Vec<Point>, closed: bool) -> Object {
        let layer = self.object_layer();
        let kind = if self.tool == Tool::Line {
            Kind::Line(Line { points, closed: closed || self.objects.line.closed, ..self.objects.line.clone() })
        } else {
            let smooth = self.objects.area.smooth && !matches!(self.objects.area_trace, Trace::Rectangle);
            Kind::Shape(Area { rings: vec![points], smooth, ..self.objects.area.clone() })
        };
        Object { layer, ..Object::new(kind) }
    }

    fn corners(&self, a: Point, mut b: Point, even: bool) -> Vec<Point> {
        if even {
            let side = (b[0] - a[0]).abs().max((b[1] - a[1]).abs());
            b = [a[0] + side.copysign(b[0] - a[0]), a[1] + side.copysign(b[1] - a[1])];
        }
        if self.trace() == Trace::Ellipse {
            // A few points are enough, because the outline is smoothed.
            map_core::Shape::ellipse(a, b).into_iter().step_by(8).collect()
        } else {
            map_core::Shape::rectangle(a, b)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn trace_mouse(&mut self, at: Point, zoom: f32, r: &Response, pressed: bool, down: bool, released: bool, double: bool, right: bool, keys: Modifiers, moved: bool) {
        let trace = self.trace();
        let by_points = trace == Trace::Points;
        if pressed && (!self.objects.points.is_empty() || self.can_place()) {
            let points = &self.objects.points;
            if by_points && points.len() > 2 && distance(points[0], at) * zoom < NEAR {
                return self.finish_trace(true);
            }
            if by_points && double && points.len() > 1 {
                return self.finish_trace(false);
            }
            self.objects.points.push(at);
            self.hand.start(at);
        } else if right && by_points && r.contains_pointer() && self.objects.points.len() > 1 {
            return self.finish_trace(false);
        } else if trace == Trace::Freehand && (down || released) && !self.objects.points.is_empty() {
            let mut way = vec![];
            self.hand.follow(at, zoom, &mut way);
            if released {
                self.hand.catch_up(at, &mut way);
            }
            for (p, _) in way {
                if self.objects.points.last().is_some_and(|last| distance(*last, p) * zoom > 3.0) {
                    self.objects.points.push(p);
                }
            }
        }
        if self.objects.points.is_empty() {
            return;
        }
        if released && !by_points {
            if !matches!(trace, Trace::Freehand) {
                let outline = self.corners(self.objects.points[0], at, keys.shift);
                let big = distance(self.objects.points[0], at) * zoom > 5.0;
                self.objects.points = if big { outline } else { vec![] };
            } else {
                self.objects.points = geometry::simplify(&self.objects.points, 4.0 / zoom);
            }
            return self.finish_trace(false);
        }
        if moved || pressed {
            let mut points = match trace {
                Trace::Rectangle | Trace::Ellipse => self.corners(self.objects.points[0], at, keys.shift),
                _ => self.objects.points.clone(),
            };
            if by_points {
                points.push(at);
            }
            points.dedup();
            let least = if self.tool == Tool::Line { 2 } else { 3 };
            let o = (points.len() >= least).then(|| self.traced(points, false));
            self.set_loose(o);
        }
    }

    pub fn finish_trace(&mut self, closed: bool) {
        let mut points = std::mem::take(&mut self.objects.points);
        points.dedup_by(|a, b| distance(*a, *b) < 1.0);
        self.set_loose([]);
        if points.len() >= if self.tool == Tool::Line { 2 } else { 3 } {
            let o = self.traced(points, closed);
            let label = if self.tool == Tool::Line { "Draw line" } else { "Draw shape" };
            self.add_objects(vec![Arc::new(o)], label);
        }
    }

    /// Escape: stops what is being done, then lets go of what is chosen, then returns to Select.
    pub fn step_back(&mut self) -> bool {
        if !self.objects.preview.is_empty() && self.objects.drag.is_none() {
            // Settings and typing count as done. Only a drag is called off.
            self.commit_preview();
        }
        let k = &mut self.objects;
        if k.busy() {
            (k.drag, k.points, k.placed, k.dabbed) = (None, vec![], vec![], None);
            k.preview.clear();
            self.screen.stale = true;
            self.set_loose([]);
        } else if !k.chosen.is_empty() {
            k.chosen.clear();
            k.handle = None;
        } else if self.tool.is_for_objects() && self.tool != Tool::Select {
            self.set_tool(Tool::Select);
        } else {
            return false;
        }
        true
    }

    // ---- drawn over the map ----

    pub fn object_marks(&self, painter: &Painter, to_screen: impl Fn(Point) -> Pos2, zoom: f32, pointer: Option<Pos2>) {
        let (dark, bright) = (Stroke::new(3.0, Color32::from_black_alpha(130)), Stroke::new(1.5, theme::PICK));
        let outline = |f: &Box2, strokes: &[Stroke]| {
            let line: Vec<_> = f.corners().iter().map(|c| to_screen(*c)).collect();
            strokes.iter().for_each(|s| {
                painter.add(Shape::closed_line(line.clone(), *s));
            });
        };
        let dot = |p: Pos2, on: bool| {
            painter.circle_filled(p, 5.5, Color32::from_black_alpha(160));
            painter.circle_filled(p, 4.0, if on { theme::PICK } else { Color32::WHITE });
        };
        let scene = self.doc.map.scene();
        if !self.objects.chosen.is_empty() && self.tool.is_for_objects() {
            let selection = self.selection();
            if (2..400).contains(&selection.parts.len()) {
                for o in &selection.parts {
                    let o = self.objects.preview.get(&o.id).unwrap_or(o);
                    if let Some(f) = stage::outline(&self.gpu.images, scene, o) {
                        outline(&f, &[Stroke::new(1.0, theme::PICK.gamma_multiply(0.55))]);
                    }
                }
            }
            if let Some(f) = self.chosen_box() {
                outline(&f, &[dark, bright]);
                if self.tool == Tool::Select && !selection.targets.is_empty() {
                    let handles = self.handles();
                    if let Some(c) = self.label_curve() {
                        painter.add(Shape::line(c.iter().map(|p| to_screen(*p)).collect(), bright));
                    }
                    let up = |d: f32| {
                        let v = geometry::turn([0.0, -f.half[1] - d / zoom], f.rotation);
                        to_screen([f.at[0] + v[0], f.at[1] + v[1]])
                    };
                    painter.line_segment([up(0.0), up(TURN_AWAY)], bright);
                    dot(up(TURN_AWAY), false);
                    if handles.is_empty() {
                        f.corners().iter().for_each(|c| dot(to_screen(*c), false));
                    }
                    if let Some((_, sides)) = self.sides() {
                        sides.iter().for_each(|p| dot(to_screen(*p), false));
                    }
                    for (id, ring, i, p) in handles {
                        dot(to_screen(p), self.objects.handle == Some((id, ring, i)));
                    }
                }
            }
        }
        if let Some(Drag::Box { from, .. }) = &self.objects.drag
            && self.objects.moved
        {
            let area = Rect::from_two_pos(to_screen(*from), to_screen(self.objects.pointer));
            painter.rect(area, 0.0, theme::PICK.gamma_multiply(0.12), Stroke::new(1.0, theme::PICK), StrokeKind::Middle);
        }
        if matches!(self.tool, Tool::Line | Tool::Shape) && self.trace() == Trace::Points {
            self.objects.points.iter().for_each(|p| dot(to_screen(*p), false));
        }
        if self.tool == Tool::Text && self.objects.points.len() > 1 {
            painter.add(Shape::line(self.objects.points.iter().map(|p| to_screen(*p)).collect(), bright));
        }
        if self.tool == Tool::Stamp {
            if self.objects.points.len() > 1 {
                painter.add(Shape::line(self.objects.points.iter().map(|p| to_screen(*p)).collect(), bright));
            }
            if let Some(p) = pointer.filter(|_| self.objects.place == Place::Brush) {
                painter.circle_stroke(p, self.objects.reach * zoom, Stroke::new(2.5, Color32::from_black_alpha(120)));
                painter.circle_stroke(p, self.objects.reach * zoom, Stroke::new(1.0, Color32::from_white_alpha(230)));
            }
        }
    }
}

/// Nothing chosen may point at an object that is gone, for example after an undo.
pub fn tidy(ed: &mut Editor) {
    let all = &ed.doc.map.scene().objects;
    ed.objects.chosen.retain(|id| all.contains_key(id));
    ed.objects.preview.retain(|id, _| all.contains_key(id));
    ed.objects.handle = ed.objects.handle.filter(|h| all.contains_key(&h.0) && ed.objects.chosen.contains(&h.0));
    ed.screen.stale = true;
}
