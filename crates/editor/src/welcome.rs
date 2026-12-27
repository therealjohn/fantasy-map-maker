//! What an empty map shows, and making a whole world with one click.

use crate::{Editor, Tool, theme, toast::Next};
use eframe::egui::*;
use map_core::{Command, StepInfo, nature::{self, Nature}, objects::Kind};
use std::{thread::JoinHandle, time::{SystemTime, UNIX_EPOCH}};

type Made = Result<(Vec<Command>, String), String>;

#[derive(Default)]
pub struct Welcome {
    /// Not wanted any more for this map.
    pub done: bool,
    working: Option<JoinHandle<Made>>,
}

impl Editor {
    fn last_is_world(&self) -> bool {
        self.doc.map.history().next_back().is_some_and(|(info, _)| nature::world_seed(&info.label).is_some())
    }

    /// Makes up a world, in place of the last one made if there is one.
    pub fn make_world(&mut self, ctx: &Context) {
        if self.welcome.working.is_some() {
            return;
        }
        let mut map = self.doc.map.clone();
        if self.last_is_world() {
            map.undo();
        }
        if map.step_count() > 0 {
            self.message = "This map already has things on it. Start a new map for a whole world, or use the Generate tool.".into();
            return;
        }
        let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |t| (t.as_nanos() / 1_000_003 % 100_000) as u32);
        let (gpu, library, ctx) = (self.gpu.clone(), self.catalog.library.clone(), ctx.clone());
        self.welcome.working = Some(std::thread::spawn(move || {
            let made = nature::world(&map, seed, Nature::world(seed)).and_then(|(commands, label)| {
                map.apply_step(commands.clone(), StepInfo::default())?;
                gpu.load_map(&library, &map);
                Ok((commands, label))
            });
            ctx.request_repaint();
            made
        }));
    }

    fn finish_world(&mut self) {
        if !self.welcome.working.as_ref().is_some_and(JoinHandle::is_finished) {
            return;
        }
        let made = self.welcome.working.take().expect("just checked").join().expect("making a world never panics");
        if self.last_is_world() {
            self.go_to_step(self.doc.map.step_count() - 1);
        }
        if self.doc.map.step_count() > 0 {
            return; // something was drawn meanwhile, which matters more
        }
        match made {
            Ok((commands, label)) => {
                self.change_all(commands, &label);
                self.fit_view();
                let realm = self.doc.map.scene().objects.values().find_map(|o| match &o.kind {
                    Kind::Text(t) if t.style == "Kingdom" => Some(t.text.clone()),
                    _ => None,
                });
                let text = realm.map_or("Here is a new world".into(), |r| format!("Welcome to {r}"));
                self.say(text, vec![("Try another", Next::AnotherWorld), ("Undo", Next::Undo)]);
            }
            Err(e) => self.message = e,
        }
    }

    pub fn welcome_card(&mut self, ctx: &Context) {
        self.finish_world();
        self.welcome.done |= self.doc.map.step_count() > 0 || self.auto.is_some();
        let drawing = self.drawing.is_some() || !self.shape.is_empty() || !self.cells.is_empty() || self.objects.busy();
        if self.welcome.done || drawing || self.tool == Tool::Generate {
            return;
        }
        let working = self.welcome.working.is_some();
        let mut make = false;
        Area::new(Id::unique("welcome")).order(Order::Middle).pivot(Align2::CENTER_CENTER).fixed_pos(self.map_area.center()).show(ctx, |ui| {
            Frame::new().fill(theme::PANEL).stroke(Stroke::new(1.0, theme::BORDER)).corner_radius(14.0).inner_margin(24.0).shadow(Shadow { offset: [0, 8], blur: 32, spread: 0, color: Color32::from_black_alpha(130) }).show(ui, |ui| {
                ui.set_width(330.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("An empty sea").family(theme::semibold()).size(20.0).color(theme::TEXT));
                    ui.label(RichText::new("Start with a whole world and make it yours,\nor draw your own coast.").color(theme::MUTED));
                    ui.add_space(8.0);
                    if working {
                        ui.add(Spinner::new().size(22.0).color(theme::TEXT));
                        ui.label("Raising mountains");
                        return;
                    }
                    make = theme::primary_button(ui, "Make me a world").on_hover_text("Land, mountains, forests, rivers, towns and names. One undo takes it all back").clicked();
                    if ui.button("I'll draw it myself").clicked() {
                        self.welcome.done = true;
                        self.set_tool(Tool::Land);
                        self.say("Drag across the sea to raise land", vec![]);
                    }
                });
            });
        });
        if make {
            self.make_world(ctx);
        }
    }
}
