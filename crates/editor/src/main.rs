//! The editor. It turns mouse movement into map commands and shows the result;
//! all map rules live in `map-core` and all drawing in `map-render`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agents;
mod autotest;
mod catalog;
mod closeup;
mod document;
mod exporter;
mod fill;
mod hand;
mod history;
mod inspector;
mod keys;
mod landgen;
mod layers;
mod list;
mod memory;
mod menu;
mod objects;
mod palette;
mod screen;
mod script;
mod server;
mod shelf;
mod theme;
mod toast;
mod welcome;

use eframe::egui::*;
use egui_winit as _; // see Cargo.toml
use egui_phosphor::regular as icon;
use catalog::{Catalog, Then};
use closeup::CloseUp;
use document::Document;
use eframe::egui_wgpu::RenderState;
use map_core::{Coast, Command, Fill, LandOp, Layer, PaintStyle, file::MapFile, geometry, objects::{Grid, Id as ObjectId, Kind, TextStyle, UpperLayer}};
use map_render::{Canvas, Gpu, Show, Use, library::Library, wgpu};
use std::{collections::BTreeMap, path::{Path, PathBuf}, sync::Arc};
use theme::{Units, icon_button, inline_setting, segmented, setting, title};

const EDIT_SIZE: u32 = 4096;
/// Closest zoom, in screen pixels per map unit.
const CLOSEST: f32 = 4.0;

/// Runs something on every picture of the map: the whole one, and the close-up if there is one.
macro_rules! each_canvas {
    ($self:ident, $c:ident => $do:expr) => {{
        let $c = &mut $self.canvas;
        $do;
        if let Some($c) = $self.close.canvas() {
            $do;
        }
    }};
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Workspace {
    Terrain,
    Build,
    Label,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Select,
    Land,
    Brush,
    Generate,
    Stamp,
    Line,
    Shape,
    Text,
    Note,
    Pan,
}

impl Tool {
    /// Works on objects rather than on the land and water.
    fn is_for_objects(self) -> bool {
        matches!(self, Tool::Select | Tool::Stamp | Tool::Line | Tool::Shape | Tool::Text | Tool::Note)
    }

    /// The workspace it belongs to. None if it is in all of them.
    fn workspace(self) -> Option<Workspace> {
        match self {
            Tool::Land | Tool::Brush | Tool::Generate => Some(Workspace::Terrain),
            Tool::Stamp | Tool::Line | Tool::Shape => Some(Workspace::Build),
            Tool::Text | Tool::Note => Some(Workspace::Label),
            Tool::Select | Tool::Pan => None,
        }
    }
}

/// The layer chosen in the panel.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Chosen {
    Upper(ObjectId),
    Ground(Layer),
    Base,
}

/// How the Land and Brush tools draw.
#[derive(Clone, Copy, PartialEq, Debug)]
enum DrawMode {
    Brush,
    Rectangle,
    Ellipse,
    Lasso,
    /// Whole cells of the grid.
    Cells,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum SidePanel {
    Layers,
    Objects,
    History,
    Agents,
}

struct Editor {
    state: RenderState,
    gpu: Arc<Gpu>,
    canvas: Canvas,
    screen: screen::Screen,
    close: CloseUp,
    doc: Document,
    show: Show,
    layer: Chosen,
    /// A layer setting that is being dragged and isn't an undo step yet.
    preview: Option<map_core::Look>,
    /// The same for the layers above the land, and for a label style.
    layers_preview: Option<Arc<Vec<UpperLayer>>>,
    style_preview: Option<(String, TextStyle)>,
    renaming_layer: Option<(ObjectId, String)>,
    renaming_paint: Option<(ObjectId, String)>,
    objects: objects::Objects,
    list: list::List,
    landgen: landgen::LandGen,
    palette: palette::Palette,
    keys: keys::Keys,
    /// False while Tab has hidden everything but the map.
    panels: bool,
    filter_name: String,
    /// Counts up whenever objects change.
    changes: u64,
    /// Where the map is drawn in the window.
    map_area: Rect,
    /// Grid cells covered by the current drag.
    cells: BTreeMap<(i32, i32), Vec<[f32; 2]>>,
    new_name: String,
    /// Width and height for the next new map.
    new_size: [f32; 2],
    style_name: String,
    message: String,
    workspace: Workspace,
    tool: Tool,
    land_op: LandOp,
    draw_mode: DrawMode,
    /// Size of the bays along the edge of a rough shape.
    shape_detail: f32,
    /// The shape being dragged out: its corners, or every point of a lasso.
    shape: Vec<[f32; 2]>,
    land_size: f32,
    land_rough: f32,
    brush: PaintStyle,
    /// The last plain colors chosen, for the brush and for layers.
    brush_color: [f32; 3],
    ground_color: [f32; 3],
    /// The layer the brush paints on.
    paint_on: Layer,
    /// The next click takes the texture under it.
    picking: bool,
    erasing: bool,
    brush_size: f32,
    brush_rough: f32,
    catalog: Catalog,
    side: SidePanel,
    history: history::History,
    exporter: exporter::Exporter,
    agents: agents::Agents,
    /// The part of the map on screen.
    view: map_core::Rect,
    /// Where the mouse last clicked or rested on the map, and where it is resting now, since when.
    pointed: Option<[f32; 2]>,
    resting: (Pos2, f64),
    /// Last point added to the stroke being drawn.
    drawing: Option<[f32; 2]>,
    strokes_started: u32,
    centre: Vec2,
    hand: hand::Hand,
    /// Screen points per map unit. Zero means "fit to the window".
    zoom: f32,
    /// The zoom drawn last, and the one that fits the whole map.
    zoom_shown: f32,
    zoom_fit: f32,
    /// The view is on its way somewhere.
    glide: Option<Glide>,
    toasts: toast::Toasts,
    welcome: welcome::Welcome,
    shelf: shelf::Shelf,
    names: map_core::names::Names,
    /// Where the map was right-clicked.
    menu_at: [f32; 2],
    /// The window's size, and whether it is maximized.
    window: ([f32; 2], bool),
    /// Where the settings are remembered. None while testing.
    memory_file: Option<PathBuf>,
    auto: Option<autotest::Autotest>,
    script: Option<script::Script>,
}

/// A smooth move of the view: zoom and middle, from and to.
struct Glide {
    from: (f32, Vec2),
    to: (f32, Vec2),
    /// Ends with the map fitted to the window, whatever its size becomes.
    fit: bool,
    start: Option<f64>,
}

const GLIDE_SECONDS: f64 = 0.28;

impl Editor {
    /// Opens a map, or starts an empty one if the folder has none.
    fn open(ctx: &Context, state: &RenderState, folder: &Path, auto: Option<PathBuf>) -> Result<Editor, String> {
        let doc = Document::open(folder, auto.is_none())?;
        let library = Library::for_map(folder);
        let gpu = Arc::new(Gpu::new(state.device.clone(), state.queue.clone(), &[]));
        let mut problems = library.problems.clone();
        problems.extend(gpu.load_map(&library, &doc.map));
        // The tools start with these.
        let tools = objects::Objects::default();
        gpu.load(&library, &["forest".to_owned()].into());
        let plates = doc.map.scene().styles.values().filter_map(|s| Some(s.plate.as_ref()?.image.clone())).chain(["nameplate", "nameplate-parchment"].map(str::to_owned));
        gpu.load_stamps(&library, &tools.images.iter().cloned().chain(plates).collect());
        let mut canvas = Canvas::whole_map(&gpu, &doc.map, EDIT_SIZE, Use::Screen);
        canvas.draw(&gpu, &doc.map);
        let (view, centre) = (doc.map.area(), Vec2::from(doc.map.size()) / 2.0);
        Ok(Editor {
            catalog: Catalog::new(ctx, library),
            state: state.clone(),
            gpu, canvas, doc,
            screen: screen::Screen::new(),
            close: CloseUp::default(),
            show: Show::ALL,
            layer: Chosen::Ground(Layer::Land),
            preview: None,
            layers_preview: None,
            style_preview: None,
            renaming_layer: None,
            renaming_paint: None,
            objects: tools,
            list: Default::default(),
            landgen: Default::default(),
            palette: Default::default(),
            keys: Default::default(),
            panels: true,
            filter_name: String::new(),
            changes: 0,
            map_area: Rect::ZERO,
            cells: BTreeMap::new(),
            new_name: String::new(),
            new_size: map_core::USUAL_SIZE,
            style_name: String::new(),
            message: problems.join("; "),
            workspace: Workspace::Terrain,
            tool: Tool::Land,
            land_op: LandOp::Add,
            draw_mode: DrawMode::Brush,
            shape_detail: 150.0,
            shape: vec![],
            land_size: 220.0,
            land_rough: 0.8,
            brush: PaintStyle { fill: Fill::texture("forest"), opacity: 0.95, softness: 0.6 },
            brush_color: [0.55, 0.5, 0.35],
            ground_color: [0.45, 0.55, 0.4],
            paint_on: Layer::Land,
            picking: false,
            side: SidePanel::Layers,
            history: Default::default(),
            exporter: exporter::Exporter::new(folder),
            agents: agents::Agents::new(folder),
            view,
            pointed: None,
            resting: (Pos2::ZERO, 0.0),
            erasing: false,
            brush_size: 200.0,
            brush_rough: 0.6,
            drawing: None,
            strokes_started: 0,
            centre,
            hand: Default::default(),
            zoom: 0.0,
            zoom_shown: 0.1,
            zoom_fit: 0.1,
            glide: None,
            toasts: Default::default(),
            welcome: Default::default(),
            shelf: Default::default(),
            names: map_core::names::Names::new(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |t| t.as_millis() as u64)),
            menu_at: [0.0; 2],
            window: ([1600.0, 960.0], false),
            memory_file: None,
            auto: auto.map(|out| autotest::Autotest::new(out, state.adapter.get_info())),
            script: None,
        })
    }

    /// Switches to another map. If it can't be opened, the current one stays.
    fn switch(&mut self, ctx: &Context, folder: &Path) {
        if let Err(e) = self.doc.save_now() {
            self.message = format!("Not switching maps, because this one could not be saved: {e}");
            return;
        }
        match Editor::open(ctx, &self.state, folder, None) {
            Ok(mut next) => {
                next.recall(&self.memory());
                next.memory_file = self.memory_file.take();
                next.script = self.script.take();
                next.agents.keep_connection(&mut self.agents);
                next.remember();
                self.close.clear();
                self.screen.free(&self.state);
                *self = next;
            }
            Err(e) => self.message = e,
        }
    }

    // ---- changing the map ----

    /// Applies a finished change and shows it.
    fn change(&mut self, c: Command) {
        self.change_all(vec![c], "");
    }

    /// Applies several commands as one undo step.
    fn change_all(&mut self, commands: Vec<Command>, label: &str) {
        if commands.is_empty() {
            return;
        }
        self.close.stop_redraw();
        let from = self.doc.map.commands().len();
        match self.doc.apply_step(commands, label) {
            Ok(()) => self.show_added(from),
            Err(e) => self.message = e,
        }
    }

    /// Draws the commands from number `from` on, which were just added to the map.
    fn show_added(&mut self, from: usize) {
        self.make_room(&self.doc.map.look());
        each_canvas!(self, c => c.add(&self.gpu, &self.doc.map, from));
        if self.doc.map.commands()[from..].iter().any(Command::changes_scene) {
            self.scene_changed();
        }
    }

    fn scene_changed(&mut self) {
        self.changes += 1;
        objects::tidy(self);
    }

    /// Takes away the pictures of commands that are no longer in the map.
    fn show_undone(&mut self, taken: &[Command]) {
        self.make_room(&self.doc.map.look());
        each_canvas!(self, c => c.undo(&self.gpu, &self.doc.map, taken));
        if taken.iter().any(Command::changes_scene) {
            self.scene_changed();
        }
    }

    /// The close-up is drawn again from scratch if a coast now reaches further than it has room for.
    fn make_room(&mut self, look: &map_core::Look) {
        if self.close.canvas().is_some_and(|c| !c.has_room_for(look)) {
            self.close.clear();
        }
    }

    /// Shows a look that isn't part of the map yet.
    fn show_look(&mut self, look: &map_core::Look) {
        self.close.stop_redraw();
        self.make_room(look);
        each_canvas!(self, c => c.set_look(&self.gpu, &self.doc.map, look));
    }

    fn set_tool(&mut self, tool: Tool) {
        self.commit_all();
        if tool != self.tool {
            self.set_loose([]);
            self.objects.points.clear();
            self.stop_generating();
        }
        self.tool = tool;
        self.picking = false;
        self.catalog.pick_for = None;
        self.workspace = tool.workspace().unwrap_or(self.workspace);
    }

    fn set_workspace(&mut self, w: Workspace) {
        if w != self.workspace {
            self.workspace = w;
            if self.tool.workspace().is_some() {
                self.set_tool(match w {
                    Workspace::Terrain => Tool::Land,
                    Workspace::Build => Tool::Stamp,
                    Workspace::Label => Tool::Text,
                });
            }
        }
    }

    /// Turns every setting that is only being previewed into undo steps.
    fn commit_all(&mut self) {
        self.objects.stop_dragging();
        if !self.objects.preview.is_empty() {
            self.commit_preview();
        }
        if let Some(layers) = self.layers_preview.take() {
            self.screen.stale = true;
            if layers != self.doc.map.scene().layers {
                self.change(Command::Layers { layers });
            }
        }
        if let Some((name, style)) = self.style_preview.take() {
            self.screen.stale = true;
            if self.doc.map.scene().styles.get(&name) != Some(&style) {
                self.change(Command::LabelStyle { name, style });
            }
        }
        if let Some(next) = self.preview.take() {
            self.change_all(self.doc.map.look().changes(&next), "");
        }
    }

    /// Moves the view so that these points fill most of it.
    fn zoom_to(&mut self, points: &[[f32; 2]]) {
        let Some(a) = map_core::Rect::around(points, 60.0) else { return };
        let size = vec2(a.max[0] - a.min[0], a.max[1] - a.min[1]);
        let room = self.map_area.size().max(vec2(200.0, 200.0)) * 0.7;
        self.glide_to((room.x / size.x).min(room.y / size.y).min(1.0), vec2(a.min[0] + a.max[0], a.min[1] + a.max[1]) / 2.0, false);
    }

    fn glide_to(&mut self, zoom: f32, centre: Vec2, fit: bool) {
        self.glide = Some(Glide { from: (self.zoom_shown, self.centre), to: (zoom, centre), fit, start: None });
    }

    fn fit_view(&mut self) {
        if self.zoom > 0.0 {
            self.glide_to(self.zoom_fit, Vec2::from(self.doc.map.size()) / 2.0, true);
        }
    }

    /// Moves the view one frame further on its way.
    fn continue_glide(&mut self, ctx: &Context) {
        let Some(g) = &mut self.glide else { return };
        let now = ctx.input(|i| i.time);
        let t = ((now - *g.start.get_or_insert(now)) / GLIDE_SECONDS).min(1.0) as f32;
        let eased = 1.0 - (1.0 - t).powi(3);
        let ((z0, c0), (z1, c1)) = (g.from, g.to);
        let zoom = z0 * (z1 / z0).powf(eased);
        // Moving in step with the zoom keeps the way there straight on screen.
        let share = if (z1 / z0 - 1.0).abs() > 0.01 { (1.0 / z0 - 1.0 / zoom) / (1.0 / z0 - 1.0 / z1) } else { eased };
        (self.zoom, self.centre) = (zoom, c0 + (c1 - c0) * share);
        if t >= 1.0 {
            self.zoom = if g.fit { 0.0 } else { z1 };
            self.glide = None;
        }
        ctx.request_repaint();
    }

    /// Keeps the settings for next time.
    fn remember(&self) {
        if let Some(f) = &self.memory_file {
            self.memory().write(f);
        }
    }

    fn zoom_to_chosen(&mut self) {
        if let Some(f) = self.chosen_box() {
            self.zoom_to(&f.corners());
        }
    }

    fn choose_all(&mut self) {
        let scene = self.doc.map.scene();
        self.objects.chosen = scene.objects.values().filter(|o| { let (shown, _, locked) = scene.state(o); shown && !locked }).map(|o| o.id).collect();
        self.set_tool(Tool::Select);
    }

    /// The grid that cells are filled by: the map's own, or a plain one.
    fn grid(&self) -> Grid {
        self.doc.map.scene().grid()
    }

    fn cover_cell(&mut self, at: [f32; 2]) {
        let (id, outline) = self.grid().cell(at);
        let size = self.doc.map.size();
        let clamp = |p: [f32; 2]| [0, 1].map(|i| p[i].clamp(-400.0, size[i] + 400.0));
        self.cells.entry(id).or_insert_with(|| outline.into_iter().map(clamp).collect());
    }

    /// Turns the covered grid cells into land or paint, as one undo step.
    fn finish_cells(&mut self) {
        let cells: Vec<_> = std::mem::take(&mut self.cells).into_values().collect();
        let mut rings: Vec<Vec<[f32; 2]>> = vec![];
        for c in &cells {
            rings = geometry::combine(&rings, std::slice::from_ref(c), geometry::Combine::Join);
        }
        // Cells joined into rings, unless they surround a hole, which one outline can't show.
        let whole = cells.iter().all(|c| {
            let middle = [c.iter().map(|p| p[0]).sum::<f32>() / c.len() as f32, c.iter().map(|p| p[1]).sum::<f32>() / c.len() as f32];
            rings.iter().filter(|r| geometry::inside(middle, r)).count() == 1
        }) && rings.iter().all(|r| r.len() <= map_core::MAX_SHAPE_POINTS && rings.iter().filter(|o| geometry::inside(r[0], o)).count() <= 1);
        let commands = if whole { rings } else { cells }.into_iter().map(|points| {
            let shape = map_core::Shape { points, rough: 0.0, rough_size: 250.0, seed: 0 };
            if self.tool == Tool::Brush { Command::PaintShape { layer: self.paint_on, style: self.paint_style(), shape } } else { Command::LandShape { op: self.land_op, shape } }
        }).collect();
        self.change_all(commands, if self.tool == Tool::Brush { "Paint grid cells" } else { "Land in grid cells" });
    }

    fn handle(&mut self, e: catalog::Event) {
        match e {
            catalog::Event::Message(m) => self.message = m,
            catalog::Event::Ready(name, Then::Brush) => {
                self.catalog.used(&name);
                (self.brush.fill.texture, self.brush.fill.color) = (name, None);
                self.set_tool(Tool::Brush);
                self.erasing = false;
            }
            catalog::Event::Ready(name, Then::Stamp) => {
                self.objects.images = self.catalog.library.variants(&name).into_iter().map(str::to_owned).collect();
                self.set_tool(Tool::Stamp);
            }
            catalog::Event::Ready(name, Then::AlsoStamp) => {
                let images = &mut self.objects.images;
                match images.iter().position(|n| *n == name) {
                    Some(i) if images.len() > 1 => {
                        images.remove(i);
                    }
                    Some(_) => {}
                    None => images.push(name),
                }
                self.set_tool(Tool::Stamp);
            }
            catalog::Event::Ready(name, Then::Nature(what)) => {
                let images = self.catalog.library.variants(&name).into_iter().map(str::to_owned).collect();
                self.landgen.use_images(what, images);
            }
            catalog::Event::Ready(name, Then::Swap) => self.alter("Swap image", |o| {
                if let Kind::Stamp(s) = &mut o.kind {
                    s.image.clone_from(&name);
                }
            }),
            catalog::Event::Ready(name, then @ (Then::LineStamp | Then::ObjectFill)) => {
                let set = |kind: &mut Kind| match kind {
                    Kind::Line(l) if then == Then::LineStamp => l.image.clone_from(&name),
                    Kind::Line(l) => (l.fill.texture, l.fill.color) = (name.clone(), None),
                    Kind::Shape(a) => (a.fill.texture, a.fill.color) = (name.clone(), None),
                    _ => {}
                };
                if self.tool == Tool::Select {
                    self.alter("Change fill", |o| set(&mut o.kind));
                } else {
                    let (mut line, mut area) = (Kind::Line(self.objects.line.clone()), Kind::Shape(self.objects.area.clone()));
                    if self.tool == Tool::Line { set(&mut line) } else { set(&mut area) }
                    if let (Kind::Line(l), Kind::Shape(a)) = (line, area) {
                        (self.objects.line, self.objects.area) = (l, a);
                    }
                }
            }
            catalog::Event::Ready(name, Then::Plate) => {
                let styles = self.scene().styles;
                let set = |s: &mut TextStyle| s.plate.get_or_insert_default().image.clone_from(&name);
                if !self.objects.chosen.is_empty() {
                    self.alter("Change nameplate", |o| {
                        if let Kind::Text(t) = &mut o.kind {
                            set(t.own.get_or_insert_with(|| styles.get(&t.style).cloned().unwrap_or_default()));
                        }
                    });
                } else if let Some(mut style) = styles.get(&self.objects.text_style).cloned() {
                    set(&mut style);
                    self.change(Command::LabelStyle { name: self.objects.text_style.clone(), style });
                }
            }
            catalog::Event::Ready(name, Then::Ground(layer)) => {
                let mut ground = self.doc.map.look().ground(layer).clone();
                if ground.uses() != Some(&name) {
                    (ground.texture, ground.color) = (name, None);
                    self.change(Command::Ground { layer, ground });
                }
            }
            catalog::Event::Ready(_, Then::Redraw) => {
                self.canvas.draw(&self.gpu, &self.doc.map);
                self.close.clear();
                self.screen.stale = true;
            }
        }
    }

    /// Turns the dragged-out shape into land or paint.
    fn finish_shape(&mut self) {
        let points = self.shape_outline();
        self.shape.clear();
        let big_enough = map_core::Rect::around(&points, 0.0).is_some_and(|r| r.max[0] - r.min[0] > 8.0 && r.max[1] - r.min[1] > 8.0);
        if points.len() >= 3 && big_enough {
            let shape = map_core::Shape { points, rough: self.land_rough, rough_size: self.shape_detail, seed: self.next_seed() };
            self.change(if self.tool == Tool::Brush {
                let shape = map_core::Shape { rough: self.brush_rough, ..shape };
                Command::PaintShape { layer: self.paint_on, style: self.paint_style(), shape }
            } else {
                Command::LandShape { op: self.land_op, shape }
            });
        }
    }

    fn shape_outline(&self) -> Vec<[f32; 2]> {
        match (self.draw_mode, &self.shape[..]) {
            (DrawMode::Rectangle, [a, .., b]) => map_core::Shape::rectangle(*a, *b),
            (DrawMode::Ellipse, [a, .., b]) => map_core::Shape::ellipse(*a, *b),
            _ => self.shape.clone(),
        }
    }

    fn drag_shape(&mut self, at: [f32; 2], square: bool) {
        let Some(&start) = self.shape.first() else { return };
        if self.draw_mode != DrawMode::Lasso {
            let (mut dx, mut dy) = (at[0] - start[0], at[1] - start[1]);
            if square {
                let side = dx.abs().max(dy.abs());
                (dx, dy) = (side.copysign(dx), side.copysign(dy));
            }
            self.shape = vec![start, [start[0] + dx, start[1] + dy]];
            return;
        }
        let last = self.shape.last().copied().unwrap_or(start);
        if (at[0] - last[0]).hypot(at[1] - last[1]) >= 10.0 {
            self.shape.push(at);
        }
        if self.shape.len() >= map_core::MAX_SHAPE_POINTS {
            // Too detailed: keep every other point and carry on.
            let mut i = 0;
            self.shape.retain(|_| {
                i += 1;
                i % 2 == 1
            });
        }
    }

    fn paint_style(&self) -> PaintStyle {
        let mut style = self.brush.clone();
        if self.erasing {
            style.fill = Fill::default();
        } else if style.fill.color.is_some() {
            style.fill.texture.clear();
        }
        style
    }

    /// True if the layer being drawn on is showing. Otherwise says why not.
    fn can_draw(&mut self) -> bool {
        let layer = if self.tool == Tool::Brush { self.paint_on } else { Layer::Land };
        let look = self.doc.map.look();
        let side = look.side(layer);
        let on = if side == Layer::Land { self.show.land } else { self.show.water };
        // Paint on an extra layer can't be seen while the land or water beneath it is hidden.
        let hidden = if !on || !look.layer(side).visible { Some(side) } else { Some(layer).filter(|l| !look.layer(*l).visible) };
        self.message = hidden.map(|l| format!("The {} layer is hidden. Show it to draw on it.", layers::ground_name(&look, l))).unwrap_or_default();
        hidden.is_none()
    }

    /// Takes the texture or color at a point for the brush, with its size and adjustments.
    fn pick(&mut self, ctx: &Context, at: [f32; 2]) {
        self.picking = false;
        self.brush.fill = self.doc.map.fill_at(self.paint_on, at);
        self.set_tool(Tool::Brush);
        self.erasing = false;
        self.brush_color = self.brush.fill.color.unwrap_or(self.brush_color);
        if let Some(name) = self.brush.fill.uses().map(str::to_owned) {
            self.catalog.load(ctx, &self.gpu, &name, Then::Brush);
        }
    }

    /// Shows the map as another program just saved it.
    fn follow_file(&mut self) {
        let old = self.doc.map.commands().to_vec();
        match self.doc.reload() {
            Ok(()) => {
                self.gpu_follow(&old);
                // Say what an agent just did.
                let n = self.doc.map.step_count();
                if self.message.is_empty() && self.doc.map.commands().len() > old.len() && n > 0 {
                    let (info, commands) = self.doc.map.step(n - 1);
                    if !info.by.is_empty() {
                        self.message = format!("{}: {}", info.by, map_core::step_title(info, commands));
                        self.agents.just_changed(&self.doc.map, commands);
                    }
                }
            }
            Err(e) => self.message = e,
        }
    }

    /// Both this editor and another program changed the map. Usually the changes fit together.
    fn settle(&mut self) {
        if self.drawing.is_some() || self.objects.dragging() {
            return; // once the hand is lifted
        }
        let old = self.doc.map.commands().to_vec();
        if let Some(ids_moved) = self.doc.join() {
            if ids_moved {
                self.objects.chosen.clear();
            }
            self.gpu_follow(&old);
        }
    }

    /// Shows a map whose commands were `old` a moment ago.
    fn show_changes(&mut self, old: &[Command]) {
        self.close.stop_redraw();
        // Usually steps were only added or undone, which is much quicker to show than everything.
        let new = self.doc.map.commands();
        let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let ground = |c: &[Command]| c.iter().any(|c| !c.changes_scene());
        if same == old.len() {
            self.show_added(same);
        } else if same == new.len() {
            self.show_undone(&old[same..]);
        } else if ground(&old[same..]) || ground(&new[same..]) {
            self.canvas.draw(&self.gpu, &self.doc.map);
            self.close.clear();
        }
        self.scene_changed();
    }

    /// Each stroke gets its own ragged edge. The seed is saved with the stroke.
    fn next_seed(&mut self) -> u32 {
        self.strokes_started += 1;
        (self.doc.map.commands().len() as u32 + self.strokes_started).wrapping_mul(2_654_435_761)
    }

    fn next_command(&mut self) -> Command {
        let seed = self.next_seed();
        let rough_size = Some(self.shape_detail);
        let stroke = |radius, rough| map_core::Stroke { points: vec![], radius, rough, rough_size, seed, pressure: vec![] };
        match self.tool {
            Tool::Brush => Command::Paint { layer: self.paint_on, style: self.paint_style(), stroke: stroke(self.brush_size, self.brush_rough) },
            _ => Command::Land { op: self.land_op, stroke: stroke(self.land_size, self.land_rough) },
        }
    }

    fn radius(&mut self) -> &mut f32 {
        match self.tool {
            Tool::Brush => &mut self.brush_size,
            Tool::Stamp if self.objects.place == objects::Place::Brush => &mut self.objects.reach,
            Tool::Stamp => &mut self.objects.size,
            Tool::Line => &mut self.objects.line.width,
            _ => &mut self.land_size,
        }
    }

    fn start_stroke(&mut self, at: [f32; 2]) {
        let press = self.hand.press();
        if !self.can_draw() {
            return;
        }
        self.close.stop_redraw();
        let next = self.next_command();
        each_canvas!(self, c => {
            c.begin_stroke(&self.gpu, &next);
            c.extend_stroke(&self.gpu, &[at], &[press]);
        });
        self.drawing = Some(at);
        self.hand.start(at);
    }

    /// Adds points to the stroke, each with how hard the pen was pressed.
    fn continue_stroke(&mut self, moves: &[([f32; 2], f32)]) {
        let Some(mut last) = self.drawing else { return };
        let gap = (*self.radius() * 0.04).max(1.0);
        let (kept, press): (Vec<_>, Vec<_>) = moves.iter().copied().filter(|(p, _)| {
            let far = (p[0] - last[0]).hypot(p[1] - last[1]) >= gap;
            if far {
                last = *p;
            }
            far
        }).unzip();
        each_canvas!(self, c => c.extend_stroke(&self.gpu, &kept, &press));
        self.drawing = Some(last);
    }

    fn finish_stroke(&mut self) {
        self.drawing = None;
        let index = self.doc.map.commands().len();
        if let Some(c) = self.close.canvas() {
            c.end_stroke(&self.gpu, index);
        }
        if let Some(c) = self.canvas.end_stroke(&self.gpu, index)
            && let Err(e) = self.doc.apply(c)
        {
            self.message = e;
            self.canvas.draw(&self.gpu, &self.doc.map);
            self.close.clear();
        }
    }

    fn step_history(&mut self, back: bool) {
        if self.drawing.is_some() {
            return;
        }
        self.commit_all();
        let step = self.doc.map.step_count();
        let title = |ed: &Editor| ed.doc.map.history().next_back().map(|(_, t)| t);
        let undone = title(self);
        self.go_to_step(if back { step.saturating_sub(1) } else { step + 1 });
        if self.doc.map.step_count() != step
            && let Some(what) = if back { undone } else { title(self) }
        {
            self.say(format!("{}: {what}", if back { "Undid" } else { "Redid" }), vec![]);
        }
    }

    /// Undoes or redoes until this many steps are done.
    fn go_to_step(&mut self, step: usize) {
        self.close.stop_redraw();
        let now = self.doc.map.step_count();
        if step < now {
            let taken = self.doc.undo(now - step);
            self.show_undone(&taken);
        } else if step > now {
            let from = self.doc.map.commands().len();
            self.doc.redo(step - now);
            self.show_added(from);
        }
    }

    fn save(&mut self) {
        self.message = self.doc.save_now().err().map(|e| format!("Could not save: {e}")).unwrap_or_default();
    }

    /// The zoom at which one pixel of the editing picture fills one screen pixel.
    fn actual_size(&self, ctx: &Context) -> f32 {
        self.canvas.ppu / ctx.pixels_per_point()
    }

    /// Handles keys that can't be changed. The rest are in the table of actions.
    fn shortcuts(&mut self, ctx: &Context) {
        self.run_shortcuts(ctx);
        if ctx.egui_wants_keyboard_input() || self.drawing.is_some() || self.palette.open || self.keys.open {
            return;
        }
        let pressed = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
        if pressed(Modifiers::NONE, Key::Enter) && !self.objects.points.is_empty() {
            self.finish_trace(false);
        }
        for (key, by) in [(Key::ArrowLeft, [-1.0, 0.0]), (Key::ArrowRight, [1.0, 0.0]), (Key::ArrowUp, [0.0, -1.0]), (Key::ArrowDown, [0.0, 1.0])] {
            for (keys, far) in [(Modifiers::NONE, 4.0), (Modifiers::SHIFT, 40.0)] {
                if pressed(keys, key) {
                    self.alter("Move", |o| o.transform(|p| [p[0] + by[0] * far, p[1] + by[1] * far], 1.0, 0.0));
                }
            }
        }
        // Copies travel as text, so they can be pasted into another map.
        for e in ctx.input(|i| i.events.clone()) {
            match e {
                Event::Copy | Event::Cut if !self.objects.chosen.is_empty() => {
                    if let Some(text) = self.copy_chosen() {
                        ctx.copy_text(text);
                    }
                    if matches!(e, Event::Cut) {
                        self.delete_chosen();
                    }
                }
                Event::Paste(text) => self.paste_text(ctx, &text),
                _ => {}
            }
        }
        if Popup::is_any_open(ctx) {
            return; // Escape closes the menu first
        }
        // Taken only when there is something to cancel, so that Escape also closes menus.
        if (!self.shape.is_empty() || self.catalog.pick_for.is_some() || self.picking || self.exporter.drawing.is_some()) && pressed(Modifiers::NONE, Key::Escape) {
            self.shape.clear();
            self.exporter.drawing = None;
            self.picking = false;
            self.catalog.pick_for = None;
        } else if self.tool.is_for_objects() && (self.objects.busy() || !self.objects.chosen.is_empty() || self.tool != Tool::Select) && pressed(Modifiers::NONE, Key::Escape) {
            self.step_back();
        }
    }

    fn start_picking(&mut self) {
        self.set_tool(Tool::Brush);
        self.picking = true;
    }

    fn find_pictures(&mut self) {
        self.panels = true;
        if self.workspace == Workspace::Label {
            self.set_workspace(Workspace::Build);
        }
        self.catalog.focus_search = true;
    }

    /// Paint or erase, or add or remove land.
    fn switch_drawing(&mut self) {
        if self.tool == Tool::Brush {
            self.erasing = !self.erasing;
        } else {
            self.land_op = if self.land_op == LandOp::Add { LandOp::Subtract } else { LandOp::Add };
        }
    }

    fn resize_brush(&mut self, by: f32) {
        let r = self.radius();
        *r = (*r * by).clamp(10.0, 1200.0);
    }

    // ---- panels ----

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            self.menu(ui);
            ui.label(RichText::new(&self.doc.map.settings.name).family(theme::semibold()).size(14.0).color(theme::TEXT));
            ui.add_space(8.0);
            let mut w = self.workspace;
            segmented(ui, &mut w, &[(Workspace::Terrain, "Terrain"), (Workspace::Build, "Build"), (Workspace::Label, "Label")], 26.0);
            self.set_workspace(w);
            ui.add_space(8.0);
            let undo = self.doc.map.history().next_back().filter(|_| self.doc.map.can_undo()).map_or("Undo".into(), |(_, t)| format!("Undo: {t}"));
            if icon_button(ui, icon::ARROW_U_UP_LEFT, &self.with_key(&undo, "undo"), self.doc.map.can_undo()).clicked() {
                self.step_history(true);
            }
            if icon_button(ui, icon::ARROW_U_UP_RIGHT, &self.with_key("Redo", "redo"), self.doc.map.can_redo()).clicked() {
                self.step_history(false);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::primary_button(ui, "Export").on_hover_text(self.with_key("Export", "export")).clicked() {
                    self.exporter.open = !self.exporter.open;
                }
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.x = 2.0;
                let mut show = self.show;
                theme::toggle(ui, icon::GRID_FOUR, "Grid", &mut show.grid);
                theme::toggle(ui, icon::WAVES, "Water", &mut show.water);
                theme::toggle(ui, icon::MOUNTAINS, "Land", &mut show.land);
                theme::toggle(ui, icon::MAP_PIN, "Notes", &mut show.notes);
                theme::toggle(ui, icon::TEXT_T, "Text", &mut show.text);
                theme::toggle(ui, icon::POLYGON, "Shapes", &mut show.shapes);
                theme::toggle(ui, icon::PATH, "Lines", &mut show.lines);
                theme::toggle(ui, icon::TREE, "Stamps", &mut show.stamps);
                let more = icon_button(ui, icon::FUNNEL, "Show only some types", true);
                Popup::menu(&more).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| self.filter_menu(ui, &mut show));
                self.set_show(show);
                ui.label(RichText::new("Show").color(theme::MUTED));
            });
        });
    }

    fn open_missing(&mut self) {
        self.message.clear();
        self.catalog.finding = true;
    }

    fn open_keys(&mut self) {
        self.message.clear();
        self.keys.open = true;
    }

    /// Ready-made and saved choices of what to show.
    fn filter_menu(&mut self, ui: &mut Ui, show: &mut Show) {
        ui.set_width(210.0);
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            let mut row = |ui: &mut Ui, name: &str, set: Show| {
                let on = *show == set;
                if ui.add(Button::selectable(on, name)).clicked() {
                    *show = set;
                }
            };
            for (name, set) in Show::presets() {
                row(ui, name, set);
            }
            let saved = self.catalog.library.saved.filters.clone();
            if !saved.is_empty() {
                ui.separator();
            }
            for (name, set) in &saved {
                ui.horizontal(|ui| {
                    if icon_button(ui, icon::X, &format!("Forget {name}"), true).clicked() {
                        let name = name.clone();
                        self.catalog.save_change(ui.ctx(), move |s| {
                            s.filters.remove(&name);
                        });
                    }
                    row(ui, name, *set);
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(&mut self.filter_name).hint_text("Name what is shown now").desired_width(150.0));
                let name = self.filter_name.trim().to_owned();
                let free = !name.is_empty() && Show::presets().iter().all(|(n, _)| !n.eq_ignore_ascii_case(&name));
                if ui.add_enabled(free, Button::new("Save")).on_hover_text("Use it in any map").clicked() {
                    let now = *show;
                    self.catalog.save_change(ui.ctx(), move |s| {
                        s.filters.insert(name, now);
                    });
                    self.filter_name.clear();
                }
            });
        });
    }

    fn set_show(&mut self, show: Show) {
        if show != self.show {
            self.show = show;
            each_canvas!(self, c => c.set_show(&self.gpu, show));
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        let button = icon_button(ui, icon::LIST, "Maps", true);
        let here = self.doc.folder().to_owned();
        let parent = here.parent().map(Path::to_owned).unwrap_or_default();
        let mut open = None;
        if button.clicked() {
            self.shelf.refresh(ui.ctx(), &parent);
        }
        self.shelf.update(ui.ctx());
        Popup::menu(&button).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(256.0);
            title(ui, "New map");
            self.new_map_size(ui);
            ui.horizontal(|ui| {
                if icon_button(ui, icon::DICE_FIVE, "Suggest a name", true).clicked() {
                    self.new_name = self.names.next(map_core::names::Named::Kingdom);
                }
                let field = ui.add(TextEdit::singleline(&mut self.new_name).hint_text("Name").desired_width(136.0));
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let folder = document::folder_name(&self.new_name);
                let create = ui.add_enabled(folder.is_some(), Button::new("Create")).clicked();
                if let Some(folder) = folder.filter(|_| create || enter) {
                    let folder = parent.join(folder);
                    match Document::create(&folder, self.new_name.trim(), self.new_size) {
                        Ok(()) => open = Some(folder),
                        Err(e) => self.message = e,
                    }
                }
            });
            ui.separator();
            title(ui, "Open");
            ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for m in &self.shelf.items {
                    let name = m.folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let is_here = m.folder == here;
                    let (rect, r, _) = theme::surface(ui, vec2(244.0, 52.0), is_here, &name);
                    let frame = Rect::from_min_size(rect.min + vec2(5.0, 5.0), vec2(56.0, 42.0));
                    let p = ui.painter();
                    p.rect_filled(frame, 5.0, theme::BORDER);
                    if let Some(picture) = &m.picture {
                        let size = picture.resolution_vec2();
                        let part = frame.size() / (frame.width() / size.x).max(frame.height() / size.y);
                        let uv = Rect::from_center_size(pos2(0.5, 0.5), part / size);
                        p.add(epaint::RectShape::filled(frame, 5.0, Color32::WHITE).with_texture(picture.id(), uv));
                    }
                    let text = |y: f32, s: String, size: f32, color| {
                        let job = text::LayoutJob { wrap: text::TextWrapping::truncate_at_width(168.0), ..text::LayoutJob::single_section(s, TextFormat::simple(FontId::proportional(size), color)) };
                        p.galley(pos2(frame.right() + 11.0, rect.top() + y), p.layout_job(job), color);
                    };
                    text(8.0, name, 13.0, theme::TEXT);
                    text(28.0, if is_here { "Open now".into() } else { shelf::ago(m.changed) }, 11.5, theme::MUTED);
                    if r.clicked() && !is_here {
                        open = Some(m.folder.clone());
                    }
                }
            });
            ui.separator();
            if ui.add(Button::new("Find an action").shortcut_text(self.first_key("palette").unwrap_or_default()).min_size(vec2(244.0, 0.0))).clicked() {
                self.palette.open = true;
                ui.close();
            }
            if ui.add(Button::new("Keyboard shortcuts").min_size(vec2(244.0, 0.0))).clicked() {
                self.open_keys();
                ui.close();
            }
        });
        if let Some(folder) = open {
            Popup::close_all(ui.ctx());
            self.switch(ui.ctx(), &folder);
        }
    }

    /// The shape and size a new map gets.
    fn new_map_size(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for (name, size) in map_core::SIZES {
                let (rect, r, color) = theme::surface(ui, vec2(71.0, 52.0), self.new_size == size, name);
                let shape = Vec2::from(size) / size[0].max(size[1]) * 24.0;
                ui.painter().rect_stroke(Rect::from_center_size(rect.center_top() + vec2(0.0, 19.0), shape), 2.0, Stroke::new(1.5, color), StrokeKind::Middle);
                ui.painter().text(rect.center_bottom() - vec2(0.0, 10.0), Align2::CENTER_CENTER, map_core::title(name), FontId::proportional(11.5), color);
                if r.clicked() {
                    self.new_size = size;
                }
            }
        });
        ui.horizontal(|ui| {
            let sides = map_core::SIDES[0]..=map_core::SIDES[1];
            for (i, tip) in ["Width in map units", "Height in map units"].into_iter().enumerate() {
                if i == 1 {
                    ui.label("by");
                }
                ui.add(DragValue::new(&mut self.new_size[i]).speed(16.0).fixed_decimals(0).range(sides.clone())).on_hover_text(tip);
            }
            ui.label(RichText::new("Can't be changed later").small());
        });
        self.new_size = self.new_size.map(f32::round);
    }

    fn draw_modes(&mut self, ui: &mut Ui) {
        segmented(ui, &mut self.draw_mode, &[(DrawMode::Brush, "Brush"), (DrawMode::Lasso, "Lasso"), (DrawMode::Rectangle, "Rectangle"), (DrawMode::Ellipse, "Ellipse"), (DrawMode::Cells, "Grid cells")], 22.0);
        ui.add_space(8.0);
    }

    fn context_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| match self.tool {
            Tool::Land => {
                segmented(ui, &mut self.land_op, &[(LandOp::Add, "Add land"), (LandOp::Subtract, "Remove land")], 22.0);
                ui.add_space(8.0);
                self.draw_modes(ui);
                if self.draw_mode == DrawMode::Cells {
                    return;
                }
                if self.draw_mode == DrawMode::Brush {
                    inline_setting(ui, "Size", &mut self.land_size, 10.0..=1200.0, Units::Map);
                    ui.add_space(8.0);
                    inline_setting(ui, "Smoothing", &mut self.hand.smoothing, 0.0..=1.0, Units::Percent);
                    ui.add_space(8.0);
                }
                inline_setting(ui, "Bay size", &mut self.shape_detail, 20.0..=1200.0, Units::Map);
                ui.add_space(8.0);
                inline_setting(ui, "Roughness", &mut self.land_rough, 0.0..=1.0, Units::Percent);
            }
            Tool::Brush => {
                segmented(ui, &mut self.erasing, &[(false, "Paint"), (true, "Erase")], 22.0);
                self.paint_target(ui);
                self.draw_modes(ui);
                if self.draw_mode == DrawMode::Brush {
                    inline_setting(ui, "Size", &mut self.brush_size, 10.0..=1200.0, Units::Map);
                    ui.add_space(8.0);
                    inline_setting(ui, "Smoothing", &mut self.hand.smoothing, 0.0..=1.0, Units::Percent);
                }
                ui.add_space(8.0);
                inline_setting(ui, "Opacity", &mut self.brush.opacity, 0.05..=1.0, Units::Percent);
            }
            Tool::Pan => {
                ui.label(RichText::new("Drag to move the map. Scroll to zoom.").color(theme::MUTED));
            }
            Tool::Generate => {
                ui.label(RichText::new("Adjust the settings on the right until you like the result, then make it.").color(theme::MUTED));
            }
            _ => self.object_bar(ui),
        });
    }

    fn tools(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let every: [(Option<Workspace>, Tool, &str, &str); 10] = [
                (None, Tool::Select, icon::CURSOR, "Select"),
                (Some(Workspace::Terrain), Tool::Land, icon::MOUNTAINS, "Land"),
                (Some(Workspace::Terrain), Tool::Brush, icon::PAINT_BRUSH, "Brush"),
                (Some(Workspace::Terrain), Tool::Generate, icon::SPARKLE, "Generate"),
                (Some(Workspace::Build), Tool::Stamp, icon::STAMP, "Stamp"),
                (Some(Workspace::Build), Tool::Line, icon::PATH, "Line"),
                (Some(Workspace::Build), Tool::Shape, icon::POLYGON, "Shape"),
                (Some(Workspace::Label), Tool::Text, icon::TEXT_T, "Text"),
                (Some(Workspace::Label), Tool::Note, icon::NOTE, "Note"),
                (None, Tool::Pan, icon::HAND, "Pan"),
            ];
            let now = self.workspace;
            for (_, tool, i, name) in every.into_iter().filter(|t| t.0.is_none_or(|w| w == now)) {
                let hint = if tool == Tool::Pan { "Pan and zoom, or hold Space" } else { name };
                if theme::tool(ui, self.tool == tool, i, name).on_hover_text(self.with_key(hint, &name.to_lowercase())).clicked() {
                    self.set_tool(tool);
                }
            }
        });
    }

    fn assets(&mut self, ui: &mut Ui) {
        if self.workspace == Workspace::Label && self.catalog.pick_for.is_none() {
            title(ui, "On this map");
            return self.object_list(ui);
        }
        let (now, selected) = if self.workspace == Workspace::Build {
            (Then::Stamp, if self.tool == Tool::Stamp { self.objects.images.clone() } else { vec![] })
        } else {
            let brush = self.tool == Tool::Brush && !self.erasing;
            (Then::Brush, self.brush.fill.uses().filter(|_| brush).map(str::to_owned).into_iter().collect())
        };
        if let Some(e) = self.catalog.show(ui, &self.doc.map, &self.gpu, now, &selected) {
            self.handle(e);
        }
    }

    fn properties(&mut self, ui: &mut Ui) {
        match self.tool {
            Tool::Land => {
                title(ui, "Land");
                if self.draw_mode == DrawMode::Brush {
                    setting(ui, "Size", &mut self.land_size, 10.0..=1200.0, Units::Map);
                }
                setting(ui, "Bay size", &mut self.shape_detail, 20.0..=1200.0, Units::Map);
                setting(ui, "Roughness", &mut self.land_rough, 0.0..=1.0, Units::Percent);
                if self.draw_mode == DrawMode::Brush {
                    self.hand.controls(ui);
                }
                ui.horizontal(|ui| {
                    for (text, op) in [("Cover all", LandOp::Add), ("Clear all", LandOp::Subtract)] {
                        if ui.button(text).on_hover_text(if op == LandOp::Add { "Land over the whole map" } else { "Remove all land. Paint is kept, and shows again on new land" }).clicked() && self.can_draw() {
                            self.change(Command::land_everywhere(op, self.doc.map.size()));
                        }
                    }
                });
            }
            Tool::Brush => {
                ui.horizontal(|ui| {
                    title(ui, if self.erasing { "Erase paint" } else { "Paint" });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icon::EYEDROPPER, &self.with_key("Pick from the map", "pick"), true).clicked() {
                            self.picking = true;
                        }
                    });
                });
                if !self.erasing {
                    self.recent_textures(ui);
                    let on_water = self.doc.map.look().side(self.paint_on) == Layer::Water;
                    if fill::controls(ui, &mut self.brush.fill, &mut self.brush_color, on_water) {
                        self.catalog.focus_search = true;
                    }
                }
                if self.draw_mode == DrawMode::Brush {
                    setting(ui, "Size", &mut self.brush_size, 10.0..=1200.0, Units::Map);
                }
                setting(ui, "Edge size", &mut self.shape_detail, 20.0..=1200.0, Units::Map);
                setting(ui, "Opacity", &mut self.brush.opacity, 0.05..=1.0, Units::Percent);
                setting(ui, "Softness", &mut self.brush.softness, 0.0..=1.0, Units::Percent);
                setting(ui, "Roughness", &mut self.brush_rough, 0.0..=1.0, Units::Percent);
                if self.draw_mode == DrawMode::Brush {
                    self.hand.controls(ui);
                }
            }
            Tool::Pan => {
                title(ui, "Map");
                ui.label(format!("{} by {} map units", self.doc.map.size()[0], self.doc.map.size()[1]));
                ui.label(format!("Editing at {} by {} pixels", self.canvas.width, self.canvas.height));
            }
            Tool::Generate => self.generate_settings(ui),
            _ => self.object_settings(ui),
        }
    }

    fn recent_textures(&mut self, ui: &mut Ui) {
        if self.catalog.recent.len() < 2 {
            return;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for name in self.catalog.recent.clone() {
                let Some(id) = self.catalog.small_preview(&name) else { continue };
                let on = self.brush.fill.uses() == Some(&name);
                let r = theme::swatch(ui, id, &map_core::title(&name), on);
                if r.clicked() {
                    self.catalog.load(ui.ctx(), &self.gpu, &name, Then::Brush);
                }
            }
        });
    }

    /// Settings for the land, the water or the base color.
    fn ground_settings(&mut self, ui: &mut Ui) {
        let shown = self.preview.clone().unwrap_or_else(|| self.doc.map.look());
        let mut next = shown.clone();
        match self.layer {
            Chosen::Ground(layer) => {
                let mut state = next.layer(layer);
                setting(ui, "Layer opacity", &mut state.opacity, 0.0..=1.0, Units::Percent);
                next.set_layer(layer, state);
                if let Layer::Extra(id) = layer {
                    self.paint_layer_settings(ui, id);
                }
                ui.add_space(4.0);
                if !matches!(layer, Layer::Extra(_)) && fill::controls(ui, next.ground_mut(layer), &mut self.ground_color, layer == Layer::Water) {
                    self.catalog.ask(Then::Ground(layer));
                }
                if layer == Layer::Land {
                    ui.add_space(8.0);
                    self.coast_panel(ui, &mut next.coast);
                }
            }
            _ => {
                ui.horizontal(|ui| {
                    ui.color_edit_button_srgb(&mut next.base_color);
                    ui.label("Shows where the layers above are hidden or see-through");
                });
            }
        }
        // Show changes as they are made, but add one undo step when the mouse is released.
        if next != shown {
            self.show_look(&next);
            self.preview = Some(next);
        }
    }

    fn coast_panel(&mut self, ui: &mut Ui, coast: &mut Coast) {
        title(ui, "Coast");
        let mut styles: Vec<_> = Coast::presets().into_iter().map(|(n, c)| (n.to_owned(), c)).collect();
        styles.extend(self.catalog.library.saved.coasts.clone());
        let current = styles.iter().find(|(_, c)| c == coast).map_or("Custom", |(n, _)| n.as_str()).to_owned();
        ComboBox::from_id_salt("coast style").width(ui.available_width()).selected_text(current).show_ui(ui, |ui| {
            for (name, c) in styles {
                ui.selectable_value(coast, c, name);
            }
        });
        ui.add_space(4.0);
        let colored = |ui: &mut Ui, name: &str, color: &mut [f32; 3]| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(name).color(theme::MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    fill::color_button(ui, color);
                });
            });
        };
        CollapsingHeader::new("Outline").default_open(true).show(ui, |ui| {
            setting(ui, "Width", &mut coast.outline_width, 0.0..=60.0, Units::Map);
            setting(ui, "Strength", &mut coast.outline_strength, 0.0..=1.0, Units::Percent);
            setting(ui, "Softness", &mut coast.outline_softness, 0.0..=1.0, Units::Percent).on_hover_text("Melts the line into the ground on both sides");
            colored(ui, "Color", &mut coast.outline_color);
        });
        CollapsingHeader::new("Beach").default_open(true).show(ui, |ui| {
            setting(ui, "Distance", &mut coast.shore, 0.0..=400.0, Units::Map);
            setting(ui, "Strength", &mut coast.shore_strength, 0.0..=1.0, Units::Percent);
            setting(ui, "Unevenness", &mut coast.shore_uneven, 0.0..=1.0, Units::Percent);
            colored(ui, "Color", &mut coast.shore_color);
            ui.checkbox(&mut coast.shore_over_paint, "Cover paint").on_hover_text("Turn this off to let painted snow or grass reach the water");
        });
        CollapsingHeader::new("Sea glow").show(ui, |ui| {
            setting(ui, "Distance", &mut coast.glow, 0.0..=Coast::MAX_GLOW, Units::Map);
            setting(ui, "Strength", &mut coast.glow_strength, 0.0..=1.0, Units::Percent);
            setting(ui, "Unevenness", &mut coast.glow_uneven, 0.0..=1.0, Units::Percent);
            colored(ui, "Color", &mut coast.glow_color);
        });
        CollapsingHeader::new("Shallow water").show(ui, |ui| {
            setting(ui, "Distance", &mut coast.shallows, 0.0..=400.0, Units::Map);
            setting(ui, "Strength", &mut coast.shallows_strength, 0.0..=1.0, Units::Percent);
            colored(ui, "Color", &mut coast.shallows_color);
        });
        CollapsingHeader::new("Ripples").show(ui, |ui| {
            let mut count = coast.ripple_count as f32;
            setting(ui, "Lines", &mut count, 0.0..=10.0, Units::Whole);
            // The rings together may reach 400 units from the shore.
            let widest = |c: &Coast, count: u32| (400.0 / (Coast { ripple_gap: 1.0, ..*c }).ripple_at(count.max(1))).min(150.0);
            let before = (coast.ripple_count, coast.ripple_spread);
            coast.ripple_count = count.round() as u32;
            let most = widest(coast, coast.ripple_count);
            setting(ui, "Gap", &mut coast.ripple_gap, 4.0..=most, Units::Map);
            setting(ui, "Widening", &mut coast.ripple_spread, 0.0..=2.0, Units::Percent).on_hover_text("How much each gap grows, further from the shore");
            if before != (coast.ripple_count, coast.ripple_spread) {
                coast.ripple_gap = coast.ripple_gap.min(widest(coast, coast.ripple_count));
            }
            setting(ui, "Softness", &mut coast.ripple_softness, 0.0..=1.0, Units::Percent);
            setting(ui, "Width", &mut coast.ripple_width, 1.0..=20.0, Units::Map);
            setting(ui, "Strength", &mut coast.ripple_strength, 0.0..=1.0, Units::Percent);
            colored(ui, "Color", &mut coast.ripple_color);
        });
        CollapsingHeader::new("Land shading").show(ui, |ui| {
            setting(ui, "Distance", &mut coast.inner_shadow, 0.0..=400.0, Units::Map);
            setting(ui, "Strength", &mut coast.inner_shadow_strength, 0.0..=1.0, Units::Percent);
        });
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.style_name).hint_text("Name this style").desired_width(150.0));
            let name = self.style_name.trim().to_owned();
            let free = !name.is_empty() && Coast::presets().iter().all(|(n, _)| !n.eq_ignore_ascii_case(&name));
            if ui.add_enabled(free, Button::new("Save")).on_hover_text("Use this coast in any map").clicked() {
                self.catalog.save_coast(ui.ctx(), name, *coast);
                self.style_name.clear();
            }
        });
    }

    fn status(&mut self, ui: &mut Ui, fit: f32) {
        ui.horizontal_centered(|ui| {
            if self.doc.clash {
                ui.label(RichText::new("Another program changed this map while you had unsaved changes.").small().color(theme::DANGER));
                if ui.small_button("Use its version").clicked() {
                    self.follow_file();
                }
                if ui.small_button("Keep mine").clicked()
                    && let Err(e) = self.doc.keep_mine()
                {
                    self.message = format!("Could not save: {e}");
                }
                return;
            }
            let (i, text) = if self.doc.saved() { (icon::CHECK_CIRCLE, "Saved") } else { (icon::FLOPPY_DISK, "Saving") };
            ui.label(RichText::new(format!("{i}  {text}")).small());
            ui.separator();
            if self.agents.paused {
                ui.label(RichText::new("Agents paused").small().color(theme::TEXT));
                ui.separator();
            } else if let Some(name) = self.agents.busy_one() {
                ui.label(RichText::new(format!("{}  {name} is connected", icon::PLUGS_CONNECTED)).small().color(theme::TEXT));
                ui.separator();
            }
            if self.show != Show::ALL {
                ui.label(RichText::new("Some items hidden").small().color(theme::TEXT));
                if ui.small_button("Show all").clicked() {
                    self.set_show(Show::ALL);
                }
                ui.separator();
            }
            if let Some(p) = self.exporter.progress() {
                ui.label(RichText::new("Exporting").small());
                ui.add(ProgressBar::new(p).desired_width(110.0).desired_height(8.0));
                if ui.small_button("Cancel").clicked() {
                    self.exporter.cancel();
                }
                ui.separator();
            } else if let Some(path) = self.exporter.last.clone() {
                if ui.small_button("Show exported file").clicked() {
                    exporter::reveal(&path);
                    self.exporter.last = None;
                }
                ui.separator();
            }
            let hint = match self.tool {
                _ if self.exporter.drawing.is_some() => "Drag across the part of the map to export.  Esc cancels",
                _ if self.picking => "Click the map to paint with what is there.  Esc cancels",
                Tool::Select => "Click or drag a box to select.  Shift adds.  Drag to move.  Double-click a label to change its words.  Right-click for more",
                Tool::Stamp if self.objects.place == objects::Place::One => "Click to place.  {smaller} and {larger} change size.  Shift+click a stamp in the panel to mix several",
                Tool::Stamp => "Drag across the map to scatter.  {smaller} and {larger} change size.  Esc cancels",
                Tool::Line | Tool::Shape if self.objects.points.is_empty() => "Click for each point, or drag, depending on the mode above",
                Tool::Line | Tool::Shape => "Enter, right-click or double-click finishes.  Click the first point to close it.  Esc cancels",
                Tool::Text => "Click the map to add a label, or drag to draw the curve it follows. Click a label to change it",
                Tool::Note => "Click the map to add a note, or a pin to change it",
                Tool::Generate => "Shows what it would look like.  Nothing changes until you make it",
                _ if self.draw_mode == DrawMode::Cells => "Drag across grid cells to fill them.  {switch} switches",
                Tool::Brush if self.draw_mode != DrawMode::Brush => "Drag out a shape to paint.  Shift keeps it even.  Esc cancels.  {switch} switches paint and erase",
                Tool::Pan => "Drag to pan, scroll to zoom, {fit} to fit",
                Tool::Land if self.draw_mode != DrawMode::Brush => "Drag out a shape.  Shift keeps it even.  Esc cancels.  {switch} switches add and remove",
                Tool::Land => "Drag to draw.  {switch} switches add and remove.  {smaller} and {larger}, or Alt+scroll, change size.  Hold Space to pan",
                Tool::Brush => "Drag to paint.  {switch} switches paint and erase.  {pick} picks from the map.  {smaller} and {larger}, or Alt+scroll, change size.  Hold Space to pan",
            };
            let missing = self.catalog.missing(&self.doc.map).len();
            if missing > 0 {
                let text = if missing == 1 { "1 missing picture".into() } else { format!("{missing} missing pictures") };
                if ui.small_button(format!("{}  {text}", icon::WARNING)).on_hover_text("Find the files").clicked() {
                    self.open_missing();
                }
                ui.separator();
            }
            if !self.panels {
                if ui.small_button("Show panels").on_hover_text(self.with_key("Show panels", "panels")).clicked() {
                    self.panels = true;
                }
                ui.separator();
            }
            ui.label(RichText::new(self.fill_in_keys(hint)).small());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icon::CORNERS_OUT, &self.with_key("Fit to window", "fit"), true).clicked() {
                    self.fit_view();
                }
                let zoom = if self.zoom > 0.0 { self.zoom } else { fit };
                let percent = zoom / self.actual_size(ui.ctx()) * 100.0;
                ui.label(RichText::new(format!("{percent:.0}%")).small());
            });
        });
    }

    fn map_view(&mut self, ui: &mut Ui) {
        let (rect, r) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.map_area = rect;
        let map_size = Vec2::from(self.doc.map.size());
        let fit = ((rect.width() - 32.0) / map_size.x).min((rect.height() - 32.0) / map_size.y).max(0.001);
        self.zoom_fit = fit;
        self.continue_glide(ui.ctx());
        if self.zoom <= 0.0 {
            self.centre = map_size / 2.0;
        }
        let mut zoom = if self.zoom > 0.0 { self.zoom } else { fit };

        let (scroll, pinch, alt, space, middle, pointer) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta(), i.modifiers.alt, i.key_down(Key::Space), i.pointer.middle_down(), i.pointer.latest_pos()));
        let sized = matches!(self.tool, Tool::Land | Tool::Brush | Tool::Stamp | Tool::Line);
        // Pinching on a touchpad zooms like the wheel. With Alt, the wheel changes the size of the brush instead.
        let scroll = scroll + pinch.ln() / 0.004;
        if r.hovered() && scroll != 0.0 && alt && sized {
            self.resize_brush((scroll * 0.004).exp());
        } else if let Some(p) = pointer.filter(|_| r.hovered() && scroll != 0.0) {
            self.glide = None;
            // Keep the spot under the cursor still while zooming.
            let offset = p - rect.center();
            let next = (zoom * (scroll * 0.004).exp()).clamp(fit * 0.5, CLOSEST / ui.pixels_per_point());
            self.centre += offset / zoom - offset / next;
            (zoom, self.zoom) = (next, next);
        }
        let panning = self.drawing.is_none() && self.shape.is_empty() && (self.tool == Tool::Pan || space || middle);
        // A click that closes a menu does nothing else.
        let menu_open = Popup::is_any_open(ui.ctx());
        let tracing = !self.objects.points.is_empty();
        if panning && r.dragged() {
            self.glide = None;
            self.centre -= r.drag_delta() / zoom;
            self.zoom = zoom;
        }
        self.centre = self.centre.clamp(Vec2::ZERO, map_size);
        self.zoom_shown = zoom;

        // Line the map up with whole screen pixels so the close-up stays crisp.
        let ppp = ui.pixels_per_point();
        let origin = ((rect.center() - self.centre * zoom).to_vec2() * ppp).round() / ppp;
        let origin = origin.to_pos2();
        let to_map = |p: Pos2| [(p.x - origin.x) / zoom, (p.y - origin.y) / zoom];
        let visible = map_core::Rect::around(&[to_map(rect.min), to_map(rect.max)], 0.0).unwrap_or(self.doc.map.area());
        self.view = map_core::Rect {
            min: [0, 1].map(|i| visible.min[i].clamp(0.0, map_size[i] - 8.0)),
            max: [0, 1].map(|i| visible.max[i].clamp(8.0, map_size[i])),
        };
        let choosing_area = self.exporter.drawing.is_some();
        let export_area = self.draw_export_area(ui.ctx(), &r, to_map);
        let drawable = !choosing_area && !menu_open && matches!(self.tool, Tool::Land | Tool::Brush);
        let shaping = self.draw_mode != DrawMode::Brush;
        if !choosing_area && !panning && !menu_open && self.tool.is_for_objects() {
            if ui.input(|i| i.pointer.primary_pressed()) && r.contains_pointer() {
                self.commit_all();
            }
            self.object_mouse(ui, &r, pointer.map(to_map), zoom);
        }
        if drawable && !panning && self.picking {
            let (pressed, at) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.interact_pos()));
            if let Some(p) = at.filter(|_| pressed && r.contains_pointer()) {
                self.pick(ui.ctx(), to_map(p));
            }
        } else if drawable && !panning && self.draw_mode == DrawMode::Cells {
            for e in &ui.input(|i| i.events.clone()) {
                match e {
                    Event::PointerMoved(p) if !self.cells.is_empty() => self.cover_cell(to_map(*p)),
                    Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } if r.contains_pointer() && self.can_draw() => self.cover_cell(to_map(*pos)),
                    Event::PointerButton { button: PointerButton::Primary, pressed: false, .. } if !self.cells.is_empty() => self.finish_cells(),
                    _ => {}
                }
            }
        } else if drawable && !panning && shaping {
            let (events, square) = ui.input(|i| (i.events.clone(), i.modifiers.shift));
            for e in &events {
                match e {
                    Event::PointerMoved(p) => self.drag_shape(to_map(*p), square),
                    Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } if r.contains_pointer() => {
                        if self.can_draw() {
                            self.shape = vec![to_map(*pos)];
                        }
                    }
                    Event::PointerButton { button: PointerButton::Primary, pressed: false, .. } => self.finish_shape(),
                    _ => {}
                }
            }
        } else if drawable && !panning {
            // Every mouse position since the last frame is used, so fast strokes stay smooth.
            let events = ui.input(|i| i.events.clone());
            let mut moves = vec![];
            for e in &events {
                match e {
                    Event::Touch { force, phase, .. } => self.hand.touch(*force, *phase),
                    Event::PointerMoved(p) if self.drawing.is_some() => self.hand.follow(to_map(*p), zoom, &mut moves),
                    Event::PointerButton { pos, button: PointerButton::Primary, pressed, .. } => {
                        if *pressed && r.contains_pointer() && self.drawing.is_none() {
                            self.start_stroke(to_map(*pos));
                        } else if !*pressed && self.drawing.is_some() {
                            self.hand.catch_up(to_map(*pos), &mut moves);
                            self.continue_stroke(&moves);
                            self.finish_stroke();
                        }
                        moves.clear();
                    }
                    _ => {}
                }
            }
            self.continue_stroke(&moves);
        }
        if self.drawing.is_some() && !ui.input(|i| i.pointer.primary_down()) {
            self.finish_stroke(); // the button was released outside the window
        }
        let idle = self.drawing.is_none() && !tracing && !choosing_area && !self.objects.dragging();
        if idle {
            if let Some(p) = pointer.filter(|_| r.secondary_clicked()) {
                self.aim_menu(to_map(p), zoom);
            }
            r.context_menu(|ui| self.map_menu(ui));
        }

        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, theme::BACKDROP);
        let map_rect = Rect::from_min_size(origin, map_size * zoom);
        let view = closeup::View { ppu: zoom * ppp, left_top: to_map(rect.min), size: rect.size() / zoom };
        let busy = self.drawing.is_some() || self.glide.is_some() || r.dragged() || self.preview.is_some();
        self.close.update(ui.ctx(), &self.gpu, &self.doc.map, self.show, view, zoom > self.actual_size(ui.ctx()) * 1.02, busy);
        let show = self.show;
        let stale = self.screen.is_stale(show);
        if stale && !self.objects.preview.is_empty() && self.layers_preview.is_none() && self.style_preview.is_none() {
            let scene = self.moving_scene();
            self.screen.prepare(&self.gpu, show, &scene);
            self.objects.moving = Some(scene);
        } else if stale {
            self.screen.prepare(&self.gpu, show, &self.scene());
        }
        let size = (rect.size() * ppp).round();
        let first = ((rect.min - origin) * ppp).round();
        let ground: Vec<&Canvas> = [Some(&self.canvas), self.close.shown()].into_iter().flatten().collect();
        let picture = self.screen.draw(&self.state, &self.gpu, [size.x as u32, size.y as u32], [first.x, first.y], zoom * ppp, &ground);
        painter.image(picture, Rect::from_min_size(rect.min, size / ppp), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        painter.rect_stroke(map_rect, 0.0, Stroke::new(1.0, theme::BORDER), StrokeKind::Outside);

        let on_screen = |p: [f32; 2]| origin + vec2(p[0], p[1]) * zoom;
        self.object_marks(&painter, on_screen, zoom, pointer.filter(|p| rect.contains(*p) && r.contains_pointer()));
        for c in self.cells.values() {
            painter.add(Shape::convex_polygon(c.iter().map(|p| on_screen(*p)).collect(), Color32::from_white_alpha(60), Stroke::new(1.0, Color32::WHITE)));
        }

        if let Some(a) = export_area {
            let at = |p: [f32; 2]| origin + vec2(p[0], p[1]) * zoom;
            painter.rect_stroke(Rect::from_min_max(at(a.min), at(a.max)), 0.0, Stroke::new(2.0, theme::PICK), StrokeKind::Middle);
        }
        if choosing_area && r.contains_pointer() {
            ui.set_cursor_icon(CursorIcon::Crosshair);
        }
        if self.shape.len() > 1 {
            let line: Vec<_> = self.shape_outline().iter().map(|p| origin + vec2(p[0], p[1]) * zoom).collect();
            painter.add(Shape::closed_line(line.clone(), Stroke::new(3.5, Color32::from_black_alpha(140))));
            painter.add(Shape::closed_line(line, Stroke::new(1.5, Color32::WHITE)));
        }
        self.agent_marks(ui.ctx(), &painter, on_screen);
        if let Some(p) = pointer.filter(|p| rect.contains(*p) && r.contains_pointer()) {
            self.note_pointer(ui.ctx(), p, to_map(p));
            let placing = self.tool.is_for_objects() && self.tool != Tool::Select;
            if !panning && (placing || drawable && (shaping || self.picking)) {
                ui.set_cursor_icon(CursorIcon::Crosshair);
            } else if panning {
                ui.set_cursor_icon(if r.dragged() { CursorIcon::Grabbing } else { CursorIcon::Grab });
            } else if drawable {
                ui.set_cursor_icon(CursorIcon::None);
                let size = *self.radius() * zoom;
                // With smoothing, the brush trails behind the pointer.
                let brush = self.hand.at().filter(|_| self.drawing.is_some()).map_or(p, on_screen);
                if brush.distance(p) > 2.0 {
                    painter.line_segment([brush, p], Stroke::new(1.0, Color32::from_white_alpha(170)));
                    painter.circle_filled(p, 2.5, Color32::WHITE);
                }
                let (p, size) = (brush, size * if self.drawing.is_some() { self.hand.press() } else { 1.0 });
                painter.circle_stroke(p, size, Stroke::new(2.5, Color32::from_black_alpha(120)));
                painter.circle_stroke(p, size, Stroke::new(1.0, Color32::from_white_alpha(230)));
                painter.circle_filled(p, 1.5, Color32::WHITE);
            }
        }
    }
}

impl eframe::App for Editor {
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        if let Some(auto) = &mut self.auto {
            auto.feed(ctx, input);
        }
        script::feed(self, ctx, input);
        self.take_tab(ctx, input);
    }

    fn on_exit(&mut self) {
        self.finish_stroke();
        self.commit_all();
        if let Err(e) = self.doc.save_now() {
            eprintln!("could not save: {e}");
        }
        self.remember();
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        ctx.input(|i| {
            let v = i.viewport();
            if v.minimized == Some(true) {
                return;
            }
            self.window.1 = v.maximized.unwrap_or(false);
            // The size to go back to, not that of the whole screen.
            if let Some(r) = v.inner_rect.filter(|r| !self.window.1 && r.width() > 100.0) {
                self.window.0 = r.size().into();
            }
        });
        self.shortcuts(&ctx);
        self.forget_lost_layers();
        self.export_update();
        if self.drawing.is_none() {
            for e in self.catalog.update(&ctx, &self.gpu, &self.doc.map) {
                self.handle(e);
            }
        }
        // Settings become one undo step when the mouse is released and typing has finished.
        if !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input() && !self.objects.dragging() {
            self.commit_all(); // a drag is finished by the map view, which knows where it ended
        }
        let previewing = self.preview.is_some() || self.layers_preview.is_some() || self.style_preview.is_some() || self.objects.busy();
        if self.drawing.is_none() && !previewing && self.shape.is_empty() && self.cells.is_empty() {
            match self.doc.tick(&ctx) {
                Ok(true) => self.follow_file(),
                Ok(false) if self.doc.conflict && !self.doc.clash => self.settle(),
                Ok(false) => {}
                Err(e) => self.message = format!("Could not save: {e}"),
            }
        }
        let panels = self.panels;
        if panels {
            edge(Panel::top("top"), 48.0, theme::panel(10, 0)).show(ui, |ui| self.top_bar(ui));
            edge(Panel::top("context"), 42.0, theme::panel(12, 0)).show(ui, |ui| self.context_bar(ui));
        }
        let sides = if panels { 72.0 + 236.0 + 268.0 } else { 0.0 };
        let view = ui.available_size() - vec2(sides + 32.0, 30.0 + 32.0);
        let map_size = self.doc.map.size();
        let fit = (view.x / map_size[0]).min(view.y / map_size[1]);
        edge(Panel::bottom("status"), 30.0, theme::panel(12, 0)).show(ui, |ui| self.status(ui, fit));
        if panels {
            self.side_panels(ui);
        }
        CentralPanel::no_frame().show(ui, |ui| {
            if let Some(auto) = &mut self.auto {
                auto.map_area = ui.max_rect();
            }
            self.map_view(ui);
        });
        self.tell_agents();
        self.welcome_card(&ctx);
        self.show_toast(&ctx);
        self.catalog.overlay(&ctx);
        self.missing_window(&ctx);
        self.export_window(&ctx);
        self.compare_window(&ctx);
        self.palette_window(&ctx);
        self.keys_window(&ctx);
        if let Some(s) = &self.script {
            s.draw_pointer(&ctx);
        }
        autotest::run(self, &ctx, frame);
    }
}

fn edge(p: Panel, size: f32, f: Frame) -> Panel {
    p.exact_size(size).resizable(false).frame(f).show_separator_line(true)
}

impl Editor {
    fn side_panels(&mut self, ui: &mut Ui) {
        edge(Panel::left("tools"), 72.0, theme::panel(8, 8)).show(ui, |ui| self.tools(ui));
        edge(Panel::left("assets"), 236.0, theme::panel(12, 12)).show(ui, |ui| self.assets(ui));
        edge(Panel::right("right"), 268.0, theme::panel(14, 12)).show(ui, |ui| {
            // Tool settings above, and layers or history below.
            let half = (ui.available_height() * 0.44).round();
            ScrollArea::vertical().id_salt("tool").max_height(half).auto_shrink(false).show(ui, |ui| {
                self.properties(ui);
            });
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);
            segmented(ui, &mut self.side, &[(SidePanel::Layers, "Layers"), (SidePanel::Objects, "Objects"), (SidePanel::History, "History"), (SidePanel::Agents, "Agents")], 22.0);
            match self.side {
                SidePanel::Layers => {
                    ScrollArea::vertical().id_salt("layers").auto_shrink(false).show(ui, |ui| self.layers_panel(ui));
                }
                SidePanel::Objects => self.object_list(ui),
                SidePanel::History => self.history_panel(ui),
                SidePanel::Agents => self.agents_panel(ui),
            }
        });
    }
}

/// The map to open when none is named: the last one open, one in the maps folder here, or the last one changed in Documents.
fn usual_map(last: Option<&Path>) -> PathBuf {
    if let Some(last) = last.filter(|p| p.join("map.json").is_file()) {
        return last.into();
    }
    if Path::new("maps").is_dir() {
        return "maps/my-map".into();
    }
    let maps = dirs::document_dir().unwrap_or_default().join("Fantasy Maps");
    let changed = |p: &PathBuf| std::fs::metadata(p.join("commands.jsonl")).and_then(|m| m.modified()).ok();
    MapFile::list(&maps).into_iter().max_by_key(changed).unwrap_or_else(|| maps.join("My map"))
}

fn main() -> eframe::Result {
    // mapmaker-editor [map folder] [--autotest output-folder] [--script steps.txt output-folder] [--memory settings.json] [--port number]
    let mut args = std::env::args().skip(1);
    let (mut folder, mut auto) = (None, None);
    let (mut script, mut memory_file, mut port) = (None, None, None);
    let opening = std::time::Instant::now();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--autotest" => auto = args.next().map(PathBuf::from),
            "--script" => {
                let (file, out) = (args.next().unwrap_or_default(), args.next().unwrap_or_default());
                match script::Script::read(Path::new(&file), out.into()) {
                    Ok(s) => script = Some(s),
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(2);
                    }
                }
            }
            "--memory" => memory_file = args.next().map(PathBuf::from),
            "--port" => match args.next().and_then(|p| p.parse().ok()) {
                Some(p) => port = Some(p),
                None => {
                    eprintln!("--port needs a number");
                    std::process::exit(2);
                }
            },
            _ => folder = Some(PathBuf::from(a)),
        }
    }
    let testing = auto.is_some() || script.is_some();
    let memory_file = memory_file.or_else(|| memory::usual_file(testing));
    let memory = memory::Memory::read(memory_file.as_deref());
    let folder = folder.unwrap_or_else(|| usual_map(memory.map.as_deref()));
    let window = if memory.window.iter().all(|v| (600.0..10_000.0).contains(v)) { memory.window } else { [1600.0, 960.0] };
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("the icon can be read");
    let mut options = eframe::NativeOptions {
        viewport: ViewportBuilder::default().with_title("Fantasy Map Maker").with_icon(icon).with_inner_size(window).with_maximized(memory.maximized).with_active(!testing),
        persist_window: false,
        centered: true,
        ..Default::default()
    };
    options.wgpu_options.surface.desired_maximum_frame_latency = Some(1);
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.power_preference = wgpu::PowerPreference::HighPerformance;
        setup.device_descriptor = std::sync::Arc::new(map_render::device_needs);
    }
    eframe::run_native("Fantasy Map Maker", options, Box::new(|cc| {
        theme::install(&cc.egui_ctx);
        let state = cc.wgpu_render_state.as_ref().ok_or("No graphics card available")?;
        let mut editor = Editor::open(&cc.egui_ctx, state, &folder, auto)?;
        if script.is_some() {
            println!("opened {} in {} ms", folder.display(), opening.elapsed().as_millis());
        }
        if memory_file.is_some() {
            editor.recall(&memory);
            editor.memory_file = memory_file;
        }
        editor.script = script;
        editor.agents.port = port;
        // Two editors being tested must not get in each other's way.
        editor.agents.connect(&cc.egui_ctx, port.is_some() || (memory.agents && !testing));
        Ok(Box::new(editor))
    }))
}
