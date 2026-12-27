//! The Generate tool: makes up landmasses, mountains, forests and rivers. The result is shown
//! over the map until it is applied. Working it out happens on another thread.

use crate::{Editor, catalog::{NatureKind, Then}, theme::{Units, setting, title}};
use eframe::egui::*;
use map_core::{Command, Fill, LandOp, Map, StepInfo, generate::Land, nature::Nature, objects::{Area, Kind, Object}};
use std::{collections::BTreeSet, thread::JoinHandle};

/// Everything that decides the result.
#[derive(Clone, Debug, PartialEq)]
struct Plan {
    /// New land, and whether it replaces what is there. None keeps the land as it is.
    land: Option<(Land, bool)>,
    nature: Option<Nature>,
}

type Made = Result<(Vec<Command>, Vec<Object>), String>;

pub struct LandGen {
    land_on: bool,
    nature_on: bool,
    land: Land,
    nature: Nature,
    replace: bool,
    working: Option<(Plan, usize, JoinHandle<Made>)>,
    /// What is drawn over the map now, for which plan and how many commands on the map.
    drawn: Option<(Plan, usize, Result<Vec<Command>, String>)>,
    /// Apply as soon as the work is done.
    wanted: bool,
}

impl Default for LandGen {
    fn default() -> Self {
        LandGen { land_on: true, nature_on: true, land: Land::default(), nature: Nature::default(), replace: true, working: None, drawn: None, wanted: false }
    }
}

impl LandGen {
    pub fn use_images(&mut self, what: NatureKind, images: Vec<String>) {
        match what {
            NatureKind::Mountains => self.nature.mountain_images = images,
            NatureKind::Hills => self.nature.hill_images = images,
            NatureKind::Trees => self.nature.tree_images = images,
        }
    }
}

const SEA: [f32; 3] = [0.2, 0.36, 0.44];

fn area(rings: Vec<Vec<[f32; 2]>>, color: [f32; 3], fill_opacity: f32) -> Object {
    let fill = Fill { color: Some(color), ..Fill::default() };
    Object::new(Kind::Shape(Area { rings, smooth: false, fill, fill_opacity, outline_width: 0.0, ..Area::default() }))
}

/// Works out the commands, and objects that show about what they will look like.
fn work_out(map: &Map, plan: &Plan) -> Made {
    let (mut commands, mut shown) = (vec![], vec![]);
    let mut after = map.clone();
    if let Some((land, replace)) = &plan.land {
        commands = land.commands(map.size(), *replace)?;
        after.apply_step(commands.clone(), StepInfo::default())?;
        let [w, h] = map.size();
        if *replace {
            shown.push(area(vec![vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]], SEA, 0.85));
        }
        shown.extend(land.outlines(map.size()).into_iter().map(|(op, ring)| area(vec![ring], if op == LandOp::Add { [0.58, 0.6, 0.34] } else { SEA }, 0.9)));
    }
    if let Some(nature) = &plan.nature {
        let more = nature.commands(&after, None)?;
        for c in &more {
            match c {
                Command::PaintShape { style, shape, .. } => shown.push(area(vec![shape.points.clone()], if style.fill.texture == nature.forest_texture { [0.3, 0.36, 0.2] } else { [0.45, 0.4, 0.33] }, 0.45)),
                Command::Add { objects } => shown.extend(objects.iter().filter(|o| o.kind != Kind::Group).map(|o| {
                    let mut o = Object { id: 0, group: 0, ..(**o).clone() };
                    if let Kind::Line(l) = &mut o.kind {
                        l.clip_to_land = false; // the land isn't on the map yet
                    }
                    o
                })),
                _ => {}
            }
        }
        commands.extend(more);
    }
    for (i, o) in shown.iter_mut().filter(|o| matches!(o.kind, Kind::Shape(_))).enumerate() {
        o.order = i as f32 * 0.001; // in this order, yet still behind lines and stamps
    }
    Ok((commands, shown))
}

impl Editor {
    pub fn generate_settings(&mut self, ui: &mut Ui) {
        title(ui, "Generate");
        let g = &mut self.landgen;
        let ready = g.land_on || g.nature_on;
        let pressed = ui.add_enabled_ui(ready, |ui| crate::theme::primary_button(ui, "Make it")).inner.on_hover_text("Objects and paint already there are kept. One undo takes it all back.").clicked();
        g.wanted |= pressed;
        if let Some((_, _, Err(e))) = &g.drawn {
            ui.label(RichText::new(map_core::title(e)).color(crate::theme::DANGER));
        }
        ui.horizontal(|ui| {
            ui.label("Seed");
            ui.add(DragValue::new(&mut g.land.seed).speed(0.1));
            if ui.button("Try another").clicked() {
                g.land.seed = g.land.seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) % 100_000;
            }
        });
        ui.checkbox(&mut g.land_on, "New land");
        if g.land_on {
            ui.indent("land", |ui| {
                setting(ui, "Sea", &mut g.land.ocean, 0.05..=0.95, Units::Percent);
                setting(ui, "Land size", &mut g.land.size, 800.0..=9000.0, Units::Map);
                setting(ui, "Small islands", &mut g.land.islands, 0.0..=1.0, Units::Percent);
                setting(ui, "Coast roughness", &mut g.land.rough, 0.0..=1.0, Units::Percent);
                ui.checkbox(&mut g.land.open_edges, "Keep land away from the edges");
                ui.checkbox(&mut g.replace, "Replace the land there is now");
            });
        }
        ui.checkbox(&mut g.nature_on, "Mountains, forests, rivers and towns");
        let mut ask = None;
        if g.nature_on {
            let n = &mut g.nature;
            ui.indent("nature", |ui| {
                setting(ui, "Mountains", &mut n.mountains, 0.0..=1.0, Units::Percent);
                setting(ui, "Forests", &mut n.forests, 0.0..=1.0, Units::Percent);
                let mut rivers = n.rivers as f32;
                setting(ui, "Rivers", &mut rivers, 0.0..=20.0, Units::Whole);
                n.rivers = rivers.round() as u32;
                let mut towns = n.towns as f32;
                setting(ui, "Towns", &mut towns, 0.0..=30.0, Units::Whole);
                n.towns = towns.round() as u32;
                ui.checkbox(&mut n.names, "Make up names");
                setting(ui, "Scale", &mut n.scale, 0.3..=2.5, Units::Percent);
                let mut paint = !n.forest_texture.is_empty();
                if ui.checkbox(&mut paint, "Paint the ground beneath").changed() {
                    let usual = Nature::default();
                    (n.mountain_texture, n.forest_texture) = if paint { (usual.mountain_texture, usual.forest_texture) } else { Default::default() };
                }
                for (name, images, what) in [("Mountain stamps", &n.mountain_images, NatureKind::Mountains), ("Hill stamps", &n.hill_images, NatureKind::Hills), ("Tree stamps", &n.tree_images, NatureKind::Trees)] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name).color(crate::theme::MUTED));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let now = images.first().map_or("None".into(), |i| map_core::title(map_render::library::family(i)));
                            if ui.add(Button::new(now).truncate()).on_hover_text("Choose another in the stamp panel").clicked() {
                                ask = Some(Then::Nature(what));
                            }
                        });
                    });
                }
            });
        }
        if let Some(then) = ask {
            self.catalog.ask(then);
        }
        self.show_plan(ui.ctx());
    }

    /// Keeps what is drawn over the map in step with the settings, and applies it when asked.
    fn show_plan(&mut self, ctx: &Context) {
        let count = self.doc.map.commands().len();
        let layer = self.object_layer();
        let g = &mut self.landgen;
        g.nature.seed = g.land.seed;
        let plan = Plan { land: g.land_on.then_some((g.land, g.replace)), nature: g.nature_on.then(|| Nature { layer, ..g.nature.clone() }) };
        if plan.land.is_none() && plan.nature.is_none() {
            (g.drawn, g.wanted) = (None, false);
            return self.set_loose([]);
        }
        if g.working.as_ref().is_some_and(|w| w.2.is_finished()) {
            let (made_for, at, job) = g.working.take().expect("just checked");
            let (commands, shown) = match job.join().expect("generating never panics") {
                Ok((c, s)) => (Ok(c), s),
                Err(e) => (Err(e), vec![]),
            };
            self.landgen.drawn = Some((made_for, at, commands));
            self.set_loose(shown);
        }
        let g = &mut self.landgen;
        let current = g.drawn.as_ref().is_some_and(|(p, at, _)| *p == plan && *at == count);
        if !current && g.working.is_none() {
            let (map, gpu, library, ctx, for_job) = (self.doc.map.clone(), self.gpu.clone(), self.catalog.library.clone(), ctx.clone(), plan.clone());
            let job = std::thread::spawn(move || {
                let made = work_out(&map, &for_job);
                if let Some(n) = &for_job.nature {
                    let stamps: BTreeSet<String> = [&n.mountain_images, &n.hill_images, &n.tree_images, &n.town_images].into_iter().flatten().filter(|s| !gpu.has_stamp(&library, s)).cloned().collect();
                    let grounds: BTreeSet<String> = [&n.mountain_texture, &n.forest_texture].into_iter().filter(|t| !t.is_empty() && !gpu.is_loaded(&library, t)).cloned().collect();
                    gpu.load_stamps(&library, &stamps);
                    gpu.load(&library, &grounds);
                }
                ctx.request_repaint();
                made
            });
            g.working = Some((plan, count, job));
        } else if current && std::mem::take(&mut g.wanted) {
            let Some((plan, _, Ok(commands))) = g.drawn.take() else { return };
            let what = if plan.land.is_some() { "land" } else { "mountains, forests and rivers" };
            let seed = self.landgen.land.seed;
            self.change_all(commands, &format!("Generate {what} (seed {seed})"));
            self.set_loose([]);
            self.set_tool(crate::Tool::Select);
        }
    }

    pub fn stop_generating(&mut self) {
        self.landgen.wanted = false;
        self.landgen.working = None;
        if self.landgen.drawn.take().is_some() {
            self.set_loose([]);
        }
    }
}
