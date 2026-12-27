//! The list of everything on the map, and the notes and labels among it.

use crate::{Editor, icon_button, theme};
use eframe::egui::*;
use egui_phosphor::regular as icon;
use map_core::{Command, objects::{Id, Kind, Object}};
use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};

const ROW: f32 = 30.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Only {
    All,
    Stamps,
    Lines,
    Shapes,
    Text,
    Notes,
    Hidden,
    Locked,
}

const FILTERS: [(Only, &str); 8] = [
    (Only::All, "Everything"), (Only::Stamps, "Stamps"), (Only::Lines, "Lines"), (Only::Shapes, "Shapes"),
    (Only::Text, "Labels"), (Only::Notes, "Notes"), (Only::Hidden, "Hidden"), (Only::Locked, "Locked"),
];

impl Only {
    fn wants(self, o: &Object) -> bool {
        match (self, &o.kind) {
            (Only::All, _) | (Only::Stamps, Kind::Stamp(_)) | (Only::Lines, Kind::Line(_)) | (Only::Shapes, Kind::Shape(_)) | (Only::Text, Kind::Text(_)) | (Only::Notes, Kind::Note(_)) => true,
            (Only::Hidden, _) => o.hidden,
            (Only::Locked, _) => o.locked,
            _ => false,
        }
    }
}

struct Row {
    id: Id,
    title: String,
    inside: bool,
    /// For a group, how many objects it holds.
    count: usize,
}

type ListKey = (u64, String, Only, bool, Id, usize);

pub struct List {
    search: String,
    only: Only,
    this_layer: bool,
    open: BTreeSet<Id>,
    rows: (Option<ListKey>, Vec<Row>),
    /// The row last clicked, where a Shift+click range starts.
    from: Option<Id>,
    /// What was chosen when last drawn, to scroll to a new choice made on the map.
    seen: BTreeSet<Id>,
    renaming: Option<(Id, String)>,
}

impl Default for List {
    fn default() -> Self {
        List { search: String::new(), only: Only::All, this_layer: false, open: BTreeSet::new(), rows: (None, vec![]), from: None, seen: BTreeSet::new(), renaming: None }
    }
}

fn symbol(o: &Object) -> String {
    if let Kind::Note(n) = &o.kind && let Some(own) = map_render::text::note_icon(&n.icon) {
        return own.into();
    }
    let usual = match o.kind {
        Kind::Stamp(_) => icon::STAMP,
        Kind::Line(_) => icon::PATH,
        Kind::Shape(_) => icon::POLYGON,
        Kind::Text(_) => icon::TEXT_T,
        Kind::Note(_) => icon::MAP_PIN,
        Kind::Group => icon::SELECTION_ALL,
    };
    usual.into()
}

impl Editor {
    fn list_rows(&mut self) {
        let layer = self.object_layer();
        let l = &mut self.list;
        let key = (self.changes, l.search.trim().to_lowercase(), l.only, l.this_layer, layer, l.open.len());
        if l.rows.0.as_ref() == Some(&key) {
            return;
        }
        let scene = self.doc.map.scene();
        let mut members: BTreeMap<Id, Vec<&Arc<Object>>> = BTreeMap::new();
        for o in scene.objects.values().filter(|o| scene.objects.contains_key(&o.group)) {
            members.entry(o.group).or_default().push(o);
        }
        let searching = !key.1.is_empty() || l.only != Only::All;
        let found = |o: &Object| l.only.wants(o) && (key.1.is_empty() || o.title().to_lowercase().contains(&key.1) || matches!(&o.kind, Kind::Note(n) if n.body.to_lowercase().contains(&key.1)));
        let mut rows = vec![];
        // Newest first, because that is what the person just made.
        for o in scene.objects.values().rev().filter(|o| !scene.objects.contains_key(&o.group)) {
            let on_layer = !l.this_layer || scene.layer_of(o) == layer;
            let inside = members.get(&o.id).map(Vec::as_slice).unwrap_or_default();
            let hits: Vec<_> = inside.iter().rev().filter(|m| searching && found(m)).collect();
            if on_layer && (found(o) || !hits.is_empty()) {
                rows.push(Row { id: o.id, title: o.title(), inside: false, count: inside.len() });
                if l.open.contains(&o.id) {
                    let shown = inside.iter().rev().filter(|m| hits.is_empty() || found(m));
                    rows.extend(shown.map(|m| Row { id: m.id, title: m.title(), inside: true, count: 0 }));
                }
            }
        }
        l.rows = (Some(key), rows);
    }

    pub fn object_list(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let l = &mut self.list;
            ui.add(TextEdit::singleline(&mut l.search).hint_text("Search").desired_width(ui.available_width() - 108.0).margin(Margin::symmetric(8, 5)));
            let name = FILTERS.iter().find(|f| f.0 == l.only).map_or("", |f| f.1);
            ComboBox::from_id_salt("list filter").width(96.0).selected_text(name).show_ui(ui, |ui| {
                for (f, name) in FILTERS {
                    ui.selectable_value(&mut l.only, f, name);
                }
                ui.separator();
                ui.checkbox(&mut l.this_layer, "Only this layer");
            });
        });
        self.list_rows();
        if self.list.rows.1.is_empty() {
            let text = if self.doc.map.scene().objects.is_empty() { "Nothing here yet. Place stamps, lines and labels in Build and Label." } else { "Nothing matches." };
            ui.label(text);
            return;
        }
        ui.spacing_mut().item_spacing.y = 2.0;
        let mut area = ScrollArea::vertical().id_salt("objects").auto_shrink(false);
        if self.list.seen != self.objects.chosen {
            self.list.seen.clone_from(&self.objects.chosen);
            let first = self.list.rows.1.iter().position(|r| self.objects.chosen.contains(&r.id));
            if let Some(i) = first.filter(|_| self.list.from.is_none_or(|f| !self.objects.chosen.contains(&f))) {
                area = area.vertical_scroll_offset((i as f32 * (ROW + 2.0) - ui.available_height() / 2.0).max(0.0));
            }
        }
        let count = self.list.rows.1.len();
        area.show_rows(ui, ROW, count, |ui, range| {
            for i in range {
                self.object_row(ui, i);
            }
        });
    }

    fn object_row(&mut self, ui: &mut Ui, i: usize) {
        let Some(row) = self.list.rows.1.get(i) else { return };
        let (id, inside, count, name) = (row.id, row.inside, row.count, row.title.clone());
        let Some(o) = self.doc.map.scene().objects.get(&id).cloned() else { return };
        if self.list.renaming.as_ref().is_some_and(|r| r.0 == id) {
            let (_, text) = self.list.renaming.as_mut().expect("just checked");
            let r = ui.add(TextEdit::singleline(text).desired_width(f32::INFINITY));
            if !r.has_focus() && !r.lost_focus() {
                theme::edit_all(ui, &r, text);
            }
            let (enter, stop) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            if enter || r.clicked_elsewhere() {
                let name = text.trim().to_owned();
                self.change_all(vec![Command::Replace { objects: vec![Arc::new(Object { name, ..(*o).clone() })] }], "Rename");
            }
            if enter || stop || r.clicked_elsewhere() {
                self.list.renaming = None;
            }
            return;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if inside {
                ui.add_space(16.0);
            }
            let chosen = self.objects.chosen.contains(&id);
            let (rect, r, color) = theme::surface(ui, vec2(ui.available_width() - 60.0, ROW), chosen, &name);
            let color = if chosen { color } else if o.hidden { theme::MUTED.gamma_multiply(0.6) } else { theme::TEXT };
            let picture = Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), Vec2::splat(22.0));
            let image = match &o.kind {
                Kind::Stamp(s) => self.catalog.stamp_preview(&s.image),
                _ => None,
            };
            let p = ui.painter();
            match image {
                Some((image, size)) => {
                    let size = size * (22.0 / size.x.max(size.y));
                    p.image(image, Rect::from_center_size(picture.center(), size), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                }
                None if count > 0 => {
                    let open = self.list.open.contains(&id);
                    p.text(picture.center(), Align2::CENTER_CENTER, if open { icon::CARET_DOWN } else { icon::CARET_RIGHT }, FontId::proportional(14.0), color);
                }
                None => {
                    p.text(picture.center(), Align2::CENTER_CENTER, symbol(&o), FontId::proportional(15.0), color);
                }
            }
            let text = if count > 0 { format!("{name} ({count})") } else { name.clone() };
            let text = p.layout_job(text::LayoutJob {
                wrap: text::TextWrapping::truncate_at_width(rect.width() - 38.0),
                ..text::LayoutJob::single_section(text, TextFormat::simple(FontId::proportional(13.0), color))
            });
            p.galley(pos2(rect.left() + 34.0, rect.center().y - text.size().y / 2.0), text, color);

            let arrow = r.interact_pointer_pos().is_some_and(|p| p.x < rect.left() + 32.0);
            if r.double_clicked() {
                self.objects.chosen = self.with_group(id, inside);
                if let Some(f) = self.chosen_box() {
                    self.zoom_to(&f.corners());
                }
            } else if r.clicked() && count > 0 && arrow {
                if !self.list.open.remove(&id) {
                    self.list.open.insert(id);
                }
                self.list.rows.0 = None;
            } else if r.clicked() {
                self.commit_preview();
                let keys = ui.input(|i| i.modifiers);
                let ids = self.with_group(id, inside);
                let start = self.list.from.and_then(|f| self.list.rows.1.iter().position(|r| r.id == f));
                if let Some(start) = start.filter(|_| keys.shift) {
                    let rows: Vec<Id> = self.list.rows.1[start.min(i)..=start.max(i)].iter().map(|r| r.id).collect();
                    let all: Vec<BTreeSet<Id>> = rows.into_iter().map(|r| self.with_group(r, inside)).collect();
                    self.objects.chosen.extend(all.into_iter().flatten());
                } else if keys.command {
                    if self.objects.chosen.contains(&id) {
                        ids.iter().for_each(|i| {
                            self.objects.chosen.remove(i);
                        });
                    } else {
                        self.objects.chosen.extend(ids);
                    }
                } else {
                    self.objects.chosen = ids;
                }
                self.list.from = Some(id);
                if self.tool != crate::Tool::Select {
                    self.set_tool(crate::Tool::Select);
                }
            }
            r.context_menu(|ui| {
                if ui.button("Rename").clicked() {
                    self.list.renaming = Some((id, o.name.clone()));
                }
                if ui.button("Zoom to it").clicked() {
                    self.objects.chosen = self.with_group(id, inside);
                    if let Some(f) = self.chosen_box() {
                        self.zoom_to(&f.corners());
                    }
                }
                if ui.button("Duplicate").clicked() {
                    self.objects.chosen = self.with_group(id, inside);
                    self.duplicate();
                }
                if ui.button("Delete").clicked() {
                    self.change_all(vec![Command::Remove { ids: vec![id] }], &format!("Delete {name}"));
                }
            });
            let set = |ed: &mut Editor, label: &str, next: Object| ed.change_all(vec![Command::Replace { objects: vec![Arc::new(next)] }], label);
            let (lock, tip) = if o.locked { (icon::LOCK, "Unlock") } else { (icon::LOCK_OPEN, "Lock") };
            if icon_button(ui, lock, &format!("{tip} {name}"), true).clicked() {
                set(self, tip, Object { locked: !o.locked, ..(*o).clone() });
            }
            let (eye, tip) = if o.hidden { (icon::EYE_SLASH, "Show") } else { (icon::EYE, "Hide") };
            if icon_button(ui, eye, &format!("{tip} {name}"), true).clicked() {
                set(self, tip, Object { hidden: !o.hidden, ..(*o).clone() });
            }
        });
    }
}
