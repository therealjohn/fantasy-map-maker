//! What the right mouse button offers on the map.

use crate::{Editor, Tool};
use eframe::egui::*;
use map_core::{geometry::Point, objects::Kind};

impl Editor {
    fn menu_item(&self, ui: &mut Ui, name: &str, action: &str) -> bool {
        let clicked = ui.add(Button::new(name).shortcut_text(self.first_key(action).unwrap_or_default())).clicked();
        if clicked {
            ui.close();
        }
        clicked
    }

    /// Chooses what was right-clicked, unless it is part of what is chosen already.
    pub fn aim_menu(&mut self, at: Point, zoom: f32) {
        self.menu_at = at;
        if !self.tool.is_for_objects() {
            return;
        }
        match self.object_at(at, zoom, &|_| true) {
            Some(id) if !self.objects.chosen.contains(&id) => self.objects.chosen = self.with_group(id, false),
            Some(_) => {}
            None => self.objects.chosen.clear(),
        }
        if !self.objects.chosen.is_empty() {
            self.set_tool(Tool::Select);
        }
    }

    pub fn map_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(190.0);
        let selection = self.selection();
        if self.tool.is_for_objects() && !selection.parts.is_empty() {
            if let [o] = &selection.targets[..] {
                let words = match o.kind {
                    Kind::Text(_) => Some("Change the words"),
                    Kind::Note(_) => Some("Change the note"),
                    _ => None,
                };
                if words.is_some_and(|w| ui.button(w).clicked()) {
                    self.objects.focus_text = true;
                    ui.close();
                }
            }
            if selection.targets.is_empty() {
                if ui.button("Unlock").clicked() {
                    self.lock_chosen(false);
                    ui.close();
                }
                if self.menu_item(ui, "Zoom to it", "zoom-chosen") {
                    self.zoom_to_chosen();
                }
                return;
            }
            if self.menu_item(ui, "Duplicate", "duplicate") {
                self.duplicate();
            }
            if self.menu_item(ui, "Mirror", "mirror") {
                self.mirror();
            }
            let others = || self.doc.map.scene().objects.values().filter(|o| !self.objects.chosen.contains(&o.id)).map(|o| o.order);
            if ui.button("Bring to front").clicked() {
                let front = others().fold(0.0, f32::max) + 1.0;
                self.alter("Bring to front", |o| o.order = front);
                ui.close();
            } else if ui.button("Send to back").clicked() {
                let back = others().fold(0.0, f32::min) - 1.0;
                self.alter("Send to back", |o| o.order = back);
                ui.close();
            }
            ui.separator();
            if !selection.groups.is_empty() {
                if self.menu_item(ui, "Ungroup", "ungroup") {
                    self.ungroup_chosen();
                }
            } else if selection.targets.len() > 1 && self.menu_item(ui, "Group", "group") {
                self.group_chosen();
            }
            if self.menu_item(ui, "Zoom to it", "zoom-chosen") {
                self.zoom_to_chosen();
            }
            if ui.button("Lock").clicked() {
                self.lock_chosen(true);
                ui.close();
            }
            ui.separator();
            if self.menu_item(ui, "Delete", "delete") {
                self.delete_chosen();
            }
            return;
        }
        if !self.objects.clipboard.is_empty() && ui.button("Paste here").clicked() {
            self.paste_at(self.menu_at);
            ui.close();
        }
        for (name, tool) in [("Add a label here", Tool::Text), ("Add a note here", Tool::Note)] {
            if ui.button(name).clicked() {
                self.set_tool(tool);
                self.add_words(self.menu_at);
                ui.close();
            }
        }
        if ui.button("Paint with this texture").clicked() {
            let ctx = ui.ctx().clone();
            self.pick(&ctx, self.menu_at);
            ui.close();
        }
        ui.separator();
        if self.menu_item(ui, "Select everything", "all") {
            self.choose_all();
        }
        if self.menu_item(ui, "Fit to the window", "fit") {
            self.fit_view();
        }
        if self.menu_item(ui, "Find an action", "palette") {
            self.palette.open = true;
        }
    }
}
