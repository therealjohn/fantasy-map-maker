//! The layers panel: the layers for objects, grids, filters and folders above the land and water.

use crate::{Chosen, Editor, fill, icon_button, theme::{self, Units, segmented, setting, title}};
use eframe::egui::*;
use egui_phosphor::regular as icon;
use map_core::{Adjust, Command, Layer, LayerState, Look, MOST_PAINT_LAYERS, PaintLayer, objects::{Grid, GridShape, Holds, Id, UpperLayer}};
use std::{collections::HashMap, sync::Arc};

/// Puts each folder just above what is in it, keeping the order otherwise. Bottom to top.
fn tidy(layers: Vec<UpperLayer>) -> Vec<UpperLayer> {
    let folders: Vec<Id> = layers.iter().filter(|l| l.holds == Holds::Folder).map(|l| l.id).collect();
    let mut out = vec![];
    for l in &layers {
        if folders.contains(&l.folder) {
            continue;
        }
        if l.holds == Holds::Folder {
            out.extend(layers.iter().filter(|c| c.folder == l.id).cloned());
        }
        out.push(l.clone());
    }
    out
}

/// Edits a name in place. Returns the new one when done, or nothing in it after Escape.
fn rename_field(ui: &mut Ui, text: &mut String) -> Option<String> {
    let r = ui.add(TextEdit::singleline(text).desired_width(f32::INFINITY));
    if !r.has_focus() && !r.lost_focus() {
        theme::edit_all(ui, &r, text);
    }
    let (enter, stop) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    if stop {
        return Some(String::new());
    }
    (enter || r.clicked_elsewhere()).then(|| text.trim().to_owned())
}

fn symbol(l: &UpperLayer) -> &'static str {
    match l.holds {
        Holds::Objects => icon::STACK,
        Holds::Grid(_) => icon::GRID_FOUR,
        Holds::Filter { .. } => icon::CIRCLE_HALF,
        Holds::Folder => icon::FOLDER,
    }
}

/// A paint layer being dragged, by its id.
struct PaintDrag(Id);

/// What a ground layer is called.
pub fn ground_name(look: &Look, layer: Layer) -> String {
    look.extra(layer).map_or_else(|| map_core::title(&layer.to_string()), |l| l.name.clone())
}

impl Editor {
    fn set_paint_layers(&mut self, layers: Vec<PaintLayer>, label: &str) {
        self.commit_all();
        self.change_all(vec![Command::PaintLayers { layers }], label);
    }

    /// Changes one paint layer.
    fn change_paint_layer(&mut self, id: Id, label: &str, change: impl FnOnce(&mut PaintLayer)) {
        let mut layers = self.doc.map.look().extra;
        if let Some(l) = layers.iter_mut().find(|l| l.id == id) {
            change(l);
            self.set_paint_layers(layers, label);
        }
    }

    fn add_paint_layer(&mut self) {
        let look = self.doc.map.look();
        let on = match self.layer {
            Chosen::Ground(l) => look.side(l),
            _ => Layer::Land,
        };
        let name = (1..).map(|i| if i == 1 { "Paint".to_owned() } else { format!("Paint {i}") }).find(|n| look.extra.iter().all(|l| l.name != *n)).expect("numbers don't run out");
        let mut layers = look.extra;
        layers.push(PaintLayer { id: 0, name: name.clone(), on, visible: true, opacity: 1.0 });
        self.set_paint_layers(layers, &format!("Add layer {name}"));
        if let Some(l) = self.doc.map.look().extra.last().filter(|l| l.name == name) {
            self.choose_ground(Layer::Extra(l.id));
            self.set_tool(crate::Tool::Brush);
        }
    }

    /// Chooses a ground layer in the panel, which is then also what the brush paints on.
    fn choose_ground(&mut self, layer: Layer) {
        (self.layer, self.paint_on) = (Chosen::Ground(layer), layer);
    }

    /// After an undo, a paint layer that was in use may be gone.
    pub fn forget_lost_layers(&mut self) {
        let used = [Some(self.paint_on), if let Chosen::Ground(l) = self.layer { Some(l) } else { None }];
        if used.into_iter().flatten().any(|l| matches!(l, Layer::Extra(_))) {
            let look = self.doc.map.look();
            if !look.has(self.paint_on) {
                self.paint_on = Layer::Land;
            }
            if matches!(self.layer, Chosen::Ground(l) if !look.has(l)) {
                self.layer = Chosen::Ground(Layer::Land);
            }
        }
    }

    /// Chooses which layer the brush paints on.
    pub fn paint_target(&mut self, ui: &mut Ui) {
        let look = self.doc.map.look();
        if look.extra.is_empty() {
            return segmented(ui, &mut self.paint_on, &[(Layer::Land, "On land"), (Layer::Water, "On water")], 22.0);
        }
        let mut on = self.paint_on;
        ComboBox::from_id_salt("paint on").width(130.0).selected_text(format!("On {}", ground_name(&look, on))).show_ui(ui, |ui| {
            for side in [Layer::Land, Layer::Water] {
                for l in look.extra.iter().rev().filter(|l| l.on == side) {
                    ui.selectable_value(&mut on, Layer::Extra(l.id), &l.name);
                }
                ui.selectable_value(&mut on, side, map_core::title(&side.to_string()));
            }
        });
        if on != self.paint_on {
            self.choose_ground(on);
        }
    }

    pub fn paint_layer_settings(&mut self, ui: &mut Ui, id: Id) {
        let look = self.doc.map.look();
        let Some(l) = look.extra(Layer::Extra(id)) else { return };
        let mut on = l.on;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Shows on").color(theme::MUTED));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| segmented(ui, &mut on, &[(Layer::Water, "Water"), (Layer::Land, "Land")], 20.0));
        });
        ui.label("Paint here with the Brush. Hiding, fading or deleting this layer leaves the paint beneath as it was.");
        if on != l.on {
            self.change_paint_layer(id, "Move paint layer", |l| l.on = on);
        }
    }

    /// Drops a paint layer above another, or right above the land or water itself.
    fn drop_paint(&mut self, id: Id, onto: Layer) {
        let look = self.doc.map.look();
        let side = look.side(onto);
        let mut layers = look.extra;
        let Some(from) = layers.iter().position(|l| l.id == id).filter(|_| onto != Layer::Extra(id)) else { return };
        let moved = PaintLayer { on: side, ..layers.remove(from) };
        let at = layers.iter().position(|l| Layer::Extra(l.id) == onto).map_or(0, |i| i + 1);
        layers.insert(at, moved);
        self.set_paint_layers(layers, "Move paint layer");
    }

    /// The land or the water, with the paint layers over it.
    fn ground_rows(&mut self, ui: &mut Ui, look: &Look, side: Layer) {
        let brush = |ed: &Editor, l| if ed.tool == crate::Tool::Brush && ed.paint_on == l { "•" } else { "" };
        for l in look.extra.iter().rev().filter(|l| l.on == side) {
            let (id, layer) = (l.id, Layer::Extra(l.id));
            if self.renaming_paint.as_ref().is_some_and(|r| r.0 == id) {
                let (_, text) = self.renaming_paint.as_mut().expect("just checked");
                if let Some(name) = rename_field(ui, text) {
                    self.renaming_paint = None;
                    if !name.is_empty() && name != l.name {
                        self.change_paint_layer(id, "Rename layer", |l| l.name = name);
                    }
                }
                continue;
            }
            let row = theme::layer_row(ui, icon::PAINT_BRUSH, &l.name, brush(self, layer), 14.0, self.layer == Chosen::Ground(layer), Some(l.visible));
            let r = row.response;
            r.dnd_set_drag_payload(PaintDrag(id));
            self.accept_paint(ui, &r, layer);
            if r.double_clicked() {
                self.renaming_paint = Some((id, l.name.clone()));
            } else if r.clicked() {
                self.choose_ground(layer);
            }
            if row.eye {
                self.change(Command::Layer { layer, state: LayerState { visible: !l.visible, opacity: l.opacity } });
            }
            r.context_menu(|ui| {
                if ui.button("Rename").clicked() {
                    self.renaming_paint = Some((id, l.name.clone()));
                }
                if ui.button("Delete").clicked() {
                    let layers = look.extra.iter().filter(|l| l.id != id).cloned().collect();
                    self.set_paint_layers(layers, &format!("Delete layer {}", l.name));
                }
            });
        }
        let (symbol, name) = if side == Layer::Land { (icon::MOUNTAINS, "Land") } else { (icon::WAVES, "Water") };
        let state = look.layer(side);
        let row = theme::layer_row(ui, symbol, name, brush(self, side), 0.0, self.layer == Chosen::Ground(side), Some(state.visible));
        self.accept_paint(ui, &row.response, side);
        if row.response.clicked() {
            self.choose_ground(side);
        }
        if row.eye {
            self.change(Command::Layer { layer: side, state: LayerState { visible: !state.visible, ..state } });
        }
    }

    /// Lets a dragged paint layer be dropped on a row.
    fn accept_paint(&mut self, ui: &Ui, r: &Response, onto: Layer) {
        if r.dnd_hover_payload::<PaintDrag>().is_some_and(|p| Layer::Extra(p.0) != onto) {
            ui.painter().hline(r.rect.x_range(), r.rect.top(), Stroke::new(2.0, theme::PRIMARY));
        }
        if let Some(moved) = r.dnd_release_payload::<PaintDrag>() {
            self.drop_paint(moved.0, onto);
        }
    }

    fn set_layers(&mut self, layers: Vec<UpperLayer>, label: &str) {
        self.layers_preview = None;
        self.change_all(vec![Command::Layers { layers: Arc::new(tidy(layers)) }], label);
    }

    fn add_layer(&mut self, name: &str, holds: Holds) {
        let mut layers = (*self.doc.map.scene().layers).clone();
        let id = layers.iter().map(|l| l.id).max().unwrap_or(0) + 1;
        let count = layers.iter().filter(|l| l.name.starts_with(name)).count();
        let name = if count > 0 { format!("{name} {}", count + 1) } else { name.into() };
        // Just above the current layer, or on top.
        let at = match self.layer {
            Chosen::Upper(now) => layers.iter().position(|l| l.id == now).map_or(layers.len(), |i| i + 1),
            _ => layers.len(),
        };
        let folder = layers.get(at.wrapping_sub(1)).map_or(0, |l| l.folder);
        let folder = if holds == Holds::Folder { 0 } else { folder };
        layers.insert(at, UpperLayer { id, name: name.clone(), folder, visible: true, locked: false, opacity: 1.0, holds });
        self.set_layers(layers, &format!("Add layer {name}"));
        self.layer = Chosen::Upper(id);
    }

    fn duplicate_layer(&mut self, id: Id) {
        let scene = self.doc.map.scene();
        let mut layers = (*scene.layers).clone();
        let Some(at) = layers.iter().position(|l| l.id == id) else { return };
        let new = layers.iter().map(|l| l.id).max().unwrap_or(0) + 1;
        let copy = UpperLayer { id: new, name: format!("{} copy", layers[at].name), ..layers[at].clone() };
        let label = format!("Duplicate layer {}", copy.name.trim_end_matches(" copy"));
        layers.insert(at + 1, copy);
        let mine: Vec<_> = scene.objects.values().filter(|o| scene.layer_of(o) == id).cloned().collect();
        let first = self.doc.map.next_id();
        let ids: HashMap<Id, Id> = mine.iter().enumerate().map(|(i, o)| (o.id, first + i as Id)).collect();
        let objects: Vec<_> = mine.iter().map(|o| {
            let mut o = (**o).clone();
            (o.group, o.id, o.layer) = (ids.get(&o.group).copied().unwrap_or(0), ids[&o.id], new);
            Arc::new(o)
        }).collect();
        let mut commands = vec![Command::Layers { layers: Arc::new(tidy(layers)) }];
        if !objects.is_empty() {
            commands.push(Command::Add { objects });
        }
        self.change_all(commands, &label);
        self.layer = Chosen::Upper(new);
    }

    fn delete_layer(&mut self, id: Id) {
        let scene = self.doc.map.scene();
        let Some(l) = scene.layer(id).cloned() else { return };
        let layers: Vec<_> = scene.layers.iter().filter(|l| l.id != id).cloned().map(|mut l| {
            if l.folder == id {
                l.folder = 0;
            }
            l
        }).collect();
        if !layers.iter().any(|l| l.holds == Holds::Objects) {
            self.message = "A map needs at least one layer for objects".into();
            return;
        }
        // Removing a group also removes what is in it, so leave those out.
        let mine: Vec<Id> = scene.objects.values().filter(|o| scene.layer_of(o) == id).map(|o| o.id).collect();
        let mut commands = vec![];
        if !mine.is_empty() {
            commands.push(Command::Remove { ids: mine });
        }
        commands.push(Command::Layers { layers: Arc::new(tidy(layers)) });
        self.change_all(commands, &format!("Delete layer {}", l.name));
        self.layer = Chosen::Ground(Layer::Land);
    }

    /// Drops one layer above another, joining its folder. Dropping on a folder puts it inside.
    fn drop_layer(&mut self, id: Id, onto: Id) {
        let mut layers = (*self.doc.map.scene().layers).clone();
        let Some(from) = layers.iter().position(|l| l.id == id).filter(|_| id != onto) else { return };
        let mut moved = layers.remove(from);
        let Some(to) = layers.iter().position(|l| l.id == onto) else { return };
        let is_folder = moved.holds == Holds::Folder;
        let (folder, at) = match &layers[to] {
            t if t.holds == Holds::Folder && !is_folder => (t.id, to),
            t => (if is_folder { 0 } else { t.folder }, to + 1),
        };
        moved.folder = folder;
        layers.insert(at, moved);
        self.set_layers(layers, "Move layer");
    }

    fn add_menu(&mut self, ui: &mut Ui) {
        let button = icon_button(ui, icon::PLUS, "Add a layer", true);
        Popup::menu(&button).show(|ui| {
            ui.set_width(210.0);
            for (text, name, holds) in [
                ("Layer for objects", "Objects", Holds::Objects),
                ("Grid", "Grid", Holds::Grid(Grid::default())),
                ("Color filter", "Filter", Holds::Filter { adjust: Adjust::default() }),
                ("Folder", "Folder", Holds::Folder),
            ] {
                if ui.button(text).clicked() {
                    self.add_layer(name, holds);
                }
            }
            let room = self.doc.map.look().extra.len() < MOST_PAINT_LAYERS;
            let paint = ui.add_enabled(room, Button::new("Paint layer")).on_hover_text("Paint that can be hidden, faded or moved on its own");
            if paint.on_disabled_hover_text(format!("A map can have {MOST_PAINT_LAYERS} of these")).clicked() {
                self.add_paint_layer();
            }
        });
    }

    pub fn layers_panel(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Drag to reorder. Right-click for more.").small());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.add_menu(ui));
        });
        let scene = self.scene();
        let mut counts: HashMap<Id, usize> = HashMap::new();
        for o in scene.objects.values().filter(|o| o.kind != map_core::objects::Kind::Group) {
            *counts.entry(scene.layer_of(o)).or_default() += 1;
        }
        let active = self.object_layer();
        for l in scene.layers.iter().rev() {
            self.upper_row(ui, l, counts.get(&l.id).copied().unwrap_or(0), l.id == active && self.tool.is_for_objects());
        }
        let look = self.doc.map.look();
        for side in [Layer::Land, Layer::Water] {
            self.ground_rows(ui, &look, side);
        }
        if theme::layer_row(ui, icon::PALETTE, "Base color", "", 0.0, self.layer == Chosen::Base, None).response.clicked() {
            self.layer = Chosen::Base;
        }
        ui.add_space(8.0);
        match self.layer {
            Chosen::Upper(id) => self.upper_settings(ui, &scene.layers, id),
            _ => self.ground_settings(ui),
        }
    }

    fn upper_row(&mut self, ui: &mut Ui, l: &UpperLayer, count: usize, active: bool) {
        let id = l.id;
        if self.renaming_layer.as_ref().is_some_and(|r| r.0 == id) {
            let (_, text) = self.renaming_layer.as_mut().expect("just checked");
            if let Some(name) = rename_field(ui, text) {
                self.renaming_layer = None;
                if !name.is_empty() && name != l.name {
                    let layers = self.doc.map.scene().layers.iter().cloned().map(|x| if x.id == id { UpperLayer { name: name.clone(), ..x } } else { x }).collect();
                    self.set_layers(layers, "Rename layer");
                }
            }
            return;
        }
        let note = if count > 0 { format!("{count}{}", if active { "  •" } else { "" }) } else if active { "•".into() } else { String::new() };
        let note = if l.locked { format!("{}  {note}", icon::LOCK) } else { note };
        let row = theme::layer_row(ui, symbol(l), &l.name, &note, if l.folder != 0 { 14.0 } else { 0.0 }, self.layer == Chosen::Upper(id), Some(l.visible));
        let r = row.response;
        r.dnd_set_drag_payload(id);
        if let Some(onto) = r.dnd_hover_payload::<Id>().filter(|p| **p != id) {
            let (y, into) = (r.rect.top(), l.holds == Holds::Folder && self.doc.map.scene().layer(*onto).is_some_and(|d| d.holds != Holds::Folder));
            if into {
                ui.painter().rect_stroke(r.rect, 6.0, Stroke::new(1.5, theme::PRIMARY), StrokeKind::Inside);
            } else {
                ui.painter().hline(r.rect.x_range(), y, Stroke::new(2.0, theme::PRIMARY));
            }
        }
        if let Some(moved) = r.dnd_release_payload::<Id>() {
            self.drop_layer(*moved, id);
        }
        if r.double_clicked() {
            self.renaming_layer = Some((id, l.name.clone()));
        } else if r.clicked() {
            self.layer = Chosen::Upper(id);
        }
        if row.eye {
            let alone = ui.input(|i| i.modifiers.alt);
            let layers = &self.doc.map.scene().layers;
            // Alt+click shows only this layer, and again brings the others back.
            let others = layers.iter().any(|x| x.id != id && x.visible && x.id != l.folder);
            let next = layers.iter().cloned().map(|x| {
                let visible = if alone { x.id == id || x.id == l.folder || !others } else if x.id == id { !x.visible } else { x.visible };
                UpperLayer { visible, ..x }
            }).collect();
            self.set_layers(next, &format!("{} layer {}", if l.visible && !alone { "Hide" } else { "Show" }, l.name));
        }
        r.context_menu(|ui| {
            if ui.button("Rename").clicked() {
                self.renaming_layer = Some((id, l.name.clone()));
            }
            if l.holds != Holds::Folder && ui.button("Duplicate").clicked() {
                self.duplicate_layer(id);
            }
            if l.folder != 0 && ui.button("Take out of its folder").clicked() {
                let layers = self.doc.map.scene().layers.iter().cloned().map(|x| if x.id == id { UpperLayer { folder: 0, ..x } } else { x }).collect();
                self.set_layers(layers, "Move layer");
            }
            if ui.button("Delete").clicked() {
                self.delete_layer(id);
            }
        });
    }

    fn upper_settings(&mut self, ui: &mut Ui, layers: &Arc<Vec<UpperLayer>>, id: Id) {
        let Some(i) = layers.iter().position(|l| l.id == id) else {
            self.layer = Chosen::Ground(Layer::Land);
            return;
        };
        let mut l = layers[i].clone();
        title(ui, &l.name);
        setting(ui, if matches!(l.holds, Holds::Filter { .. }) { "Strength" } else { "Layer opacity" }, &mut l.opacity, 0.0..=1.0, Units::Percent);
        ui.checkbox(&mut l.locked, "Locked");
        match &mut l.holds {
            Holds::Objects => {}
            Holds::Folder => {
                ui.label("Drag layers onto the folder to put them in it. Hiding, locking or fading it applies to them all.");
            }
            Holds::Filter { adjust } => {
                ui.label("Changes the colors of everything beneath it.");
                setting(ui, "Hue", &mut adjust.hue, -180.0..=180.0, Units::Degrees);
                setting(ui, "Saturation", &mut adjust.saturation, -1.0..=1.0, Units::Percent);
                setting(ui, "Brightness", &mut adjust.brightness, -1.0..=1.0, Units::Percent);
                setting(ui, "Contrast", &mut adjust.contrast, -1.0..=1.0, Units::Percent);
            }
            Holds::Grid(g) => {
                segmented(ui, &mut g.shape, &[(GridShape::Square, "Square"), (GridShape::Hex, "Hex"), (GridShape::HexFlat, "Flat"), (GridShape::Isometric, "Iso")], 20.0);
                setting(ui, "Cell size", &mut g.size, 32.0..=1024.0, Units::Map);
                setting(ui, "Line width", &mut g.width, 1.0..=24.0, Units::Map);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Shift").color(theme::MUTED));
                    for (v, tip) in g.offset.iter_mut().zip(["Across", "Down"]) {
                        ui.add(DragValue::new(v).speed(1.0).fixed_decimals(0).range(0.0..=4096.0)).on_hover_text(tip);
                    }
                    fill::color_button(ui, &mut g.color);
                });
            }
        }
        if l != layers[i] {
            let mut next = (**layers).clone();
            next[i] = l;
            self.layers_preview = Some(Arc::new(next));
            self.screen.stale = true;
        }
    }
}
