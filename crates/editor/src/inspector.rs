//! Settings for the chosen objects and for the object tools.

use crate::{Editor, Tool, catalog::Then, fill, icon_button, objects::{Place, Selection, Trace}, theme::{self, Units, segmented, setting, title}};
use eframe::egui::*;
use egui_phosphor::regular as icon;
use map_core::{Adjust, align::Align as Side, geometry::Combine, intent::{self, On, RouteKind}, names::Named, objects::{Align as TextAlign, Area, Blend, Holds, Kind, Line, LineStyle, Note, Object, Plate, Stamp, Text, TextStyle}};
use serde_json::Value;
use std::{collections::BTreeSet, sync::{Arc, LazyLock}};

static FONTS: LazyLock<Vec<String>> = LazyLock::new(|| map_render::text::font_names().into_iter().collect());

/// What changed between two versions of some settings, in a form that can be applied to others.
fn difference(old: &Value, new: &Value) -> Value {
    let (Value::Object(a), Value::Object(b)) = (old, new) else { return new.clone() };
    let mut out = serde_json::Map::new();
    for (k, v) in b {
        match a.get(k) {
            Some(before) if before == v => {}
            Some(before) if before.is_object() && v.is_object() => {
                out.insert(k.clone(), difference(before, v));
            }
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    for k in a.keys().filter(|k| !b.contains_key(*k)) {
        out.insert(k.clone(), Value::Null);
    }
    Value::Object(out)
}

fn color_row(ui: &mut Ui, name: &str, color: &mut [f32; 3]) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).color(theme::MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| fill::color_button(ui, color));
    });
}

/// The picture on a note's pin.
fn icon_choice(ui: &mut Ui, now: &mut String) {
    ui.label(RichText::new("Icon").color(theme::MUTED));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(1.0);
        for name in [""].into_iter().chain(map_core::objects::NOTE_ICONS) {
            let symbol = map_render::text::note_icon(name).map_or(icon::CIRCLE.to_owned(), String::from);
            let label = if name.is_empty() { "Plain".to_owned() } else { map_core::title(name) };
            let (rect, r, color) = theme::surface(ui, Vec2::splat(28.0), now == name, &label);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, symbol, FontId::proportional(17.0), color);
            if r.on_hover_text(label).clicked() {
                *now = name.into();
            }
        }
    });
}

fn adjust_controls(ui: &mut Ui, a: &mut Adjust) {
    setting(ui, "Hue", &mut a.hue, -180.0..=180.0, Units::Degrees);
    setting(ui, "Saturation", &mut a.saturation, -1.0..=1.0, Units::Percent);
    setting(ui, "Brightness", &mut a.brightness, -1.0..=1.0, Units::Percent);
    setting(ui, "Contrast", &mut a.contrast, -1.0..=1.0, Units::Percent);
}

fn choices<T: PartialEq + Copy>(ui: &mut Ui, name: &str, value: &mut T, options: &[(T, &str)]) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).color(theme::MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let now = options.iter().find(|(v, _)| v == value).map_or("", |o| o.1);
            ComboBox::from_id_salt(name).selected_text(now).width(130.0).show_ui(ui, |ui| {
                for (v, text) in options {
                    ui.selectable_value(value, *v, *text);
                }
            });
        });
    });
}

fn stamp_look(ui: &mut Ui, s: &mut Stamp) {
    setting(ui, "Width", &mut s.stretch, 0.2..=4.0, Units::Percent).on_hover_text("Stretches or squeezes it sideways");
    setting(ui, "Shadow", &mut s.shadow, 0.0..=1.0, Units::Percent);
    setting(ui, "Fade at the bottom", &mut s.fade, 0.0..=1.0, Units::Percent).on_hover_text("Melts it into the ground, as if drawn on the map");
    ui.horizontal(|ui| {
        ui.checkbox(&mut s.flip_x, "Flip");
        ui.checkbox(&mut s.flip_y, "Upside down");
    });
    ui.checkbox(&mut s.clip_to_land, "Cut off at the coast");
    CollapsingHeader::new("Colors and blending").show(ui, |ui| {
        adjust_controls(ui, &mut s.adjust);
        setting(ui, "Blur", &mut s.blur, 0.0..=1.0, Units::Percent);
        choices(ui, "Blend", &mut s.blend, &[(Blend::Normal, "Normal"), (Blend::Multiply, "Multiply"), (Blend::Screen, "Screen"), (Blend::Add, "Add")]);
    });
}

const STYLES: [(LineStyle, &str); 4] = [(LineStyle::Solid, "Solid"), (LineStyle::Dashed, "Dashed"), (LineStyle::Dotted, "Dotted"), (LineStyle::Stamps, "Stamps")];

/// Returns what the catalog should be asked for, if anything.
fn line_controls(ui: &mut Ui, l: &mut Line, color: &mut [f32; 3]) -> Option<Then> {
    let mut ask = None;
    segmented(ui, &mut l.style, &STYLES, 20.0);
    if l.style == LineStyle::Stamps {
        if l.image.is_empty() {
            l.image = "rocks".into();
        }
        if ui.add(Button::new(format!("Repeats {}", map_core::title(&l.image)))).on_hover_text("Choose another in the stamp panel").clicked() {
            ask = Some(Then::LineStamp);
        }
    } else {
        *color = l.fill.color.unwrap_or(*color);
        if fill::controls(ui, &mut l.fill, color, false) {
            ask = Some(Then::ObjectFill);
        }
    }
    setting(ui, "Width", &mut l.width, 2.0..=300.0, Units::Map);
    if matches!(l.style, LineStyle::Solid) && !l.closed {
        setting(ui, "Width at the start", &mut l.taper[0], 0.0..=2.0, Units::Percent);
        setting(ui, "Width at the end", &mut l.taper[1], 0.0..=2.0, Units::Percent);
    }
    if l.style == LineStyle::Dashed {
        setting(ui, "Dash length", &mut l.dash, 0.5..=10.0, Units::Percent);
    }
    if l.style != LineStyle::Solid {
        setting(ui, "Gap", &mut l.gap, 0.0..=10.0, Units::Percent);
    }
    if l.style != LineStyle::Stamps {
        setting(ui, "Edge", &mut l.outline_width, 0.0..=60.0, Units::Map);
        if l.outline_width > 0.0 {
            color_row(ui, "Edge color", &mut l.outline_color);
        }
    }
    ui.checkbox(&mut l.smooth, "Curved");
    ui.checkbox(&mut l.closed, "Closed loop");
    ui.checkbox(&mut l.clip_to_land, "Cut off at the coast");
    ask
}

fn area_controls(ui: &mut Ui, a: &mut Area, color: &mut [f32; 3]) -> Option<Then> {
    let mut ask = None;
    setting(ui, "Fill", &mut a.fill_opacity, 0.0..=1.0, Units::Percent);
    if a.fill_opacity > 0.0 {
        *color = a.fill.color.unwrap_or(*color);
        if fill::controls(ui, &mut a.fill, color, false) {
            ask = Some(Then::ObjectFill);
        }
    }
    setting(ui, "Outline", &mut a.outline_width, 0.0..=100.0, Units::Map);
    if a.outline_width > 0.0 {
        color_row(ui, "Outline color", &mut a.outline_color);
        segmented(ui, &mut a.outline_style, &STYLES[..3], 20.0);
    }
    ui.checkbox(&mut a.smooth, "Curved");
    ui.checkbox(&mut a.clip_to_land, "Cut off at the coast");
    ask
}

/// Returns true if the person wants to choose another picture for the plate.
pub fn text_style_controls(ui: &mut Ui, s: &mut TextStyle) -> bool {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Font").color(theme::MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let id = ui.scope_id().with("find font");
            ComboBox::from_id_salt("font").selected_text(s.font.clone()).width(160.0).height(320.0).show_ui(ui, |ui| {
                let mut find: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
                ui.add(TextEdit::singleline(&mut find).hint_text("Search").desired_width(150.0));
                for f in FONTS.iter().filter(|f| f.to_lowercase().contains(&find.to_lowercase())).take(200) {
                    ui.selectable_value(&mut s.font, f.clone(), f);
                }
                ui.data_mut(|d| d.insert_temp(id, find));
            });
        });
    });
    setting(ui, "Size", &mut s.size, 20.0..=600.0, Units::Map);
    ui.horizontal(|ui| {
        ui.checkbox(&mut s.bold, "Bold");
        ui.checkbox(&mut s.italic, "Italic");
    });
    let mut capitals = (s.capitals, s.small_capitals);
    choices(ui, "Capitals", &mut capitals, &[((false, false), "As typed"), ((true, false), "All capitals"), ((false, true), "Small capitals")]);
    (s.capitals, s.small_capitals) = capitals;
    color_row(ui, "Color", &mut s.color);
    setting(ui, "Outline", &mut s.outline_width, 0.0..=60.0, Units::Map);
    if s.outline_width > 0.0 {
        color_row(ui, "Outline color", &mut s.outline_color);
    }
    setting(ui, "Shadow", &mut s.shadow, 0.0..=1.0, Units::Percent);
    setting(ui, "Letter spacing", &mut s.spacing, -0.1..=1.5, Units::Percent);
    setting(ui, "Line height", &mut s.line_height, 0.6..=2.5, Units::Percent);
    segmented(ui, &mut s.align, &[(TextAlign::Left, "Left"), (TextAlign::Center, "Center"), (TextAlign::Right, "Right")], 20.0);
    plate_controls(ui, &mut s.plate)
}

fn plate_controls(ui: &mut Ui, plate: &mut Option<Plate>) -> bool {
    let mut ask = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Nameplate").color(theme::MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let mut now = plate.as_ref().map_or("", |p| p.image.as_str()).to_owned();
            let name = |image: &str| match image {
                "" => "None".to_owned(),
                "nameplate" => "Stone".into(),
                "nameplate-parchment" => "Parchment".into(),
                other => map_core::title(other),
            };
            ComboBox::from_id_salt("nameplate").selected_text(name(&now)).width(130.0).show_ui(ui, |ui| {
                let before = now.clone();
                for image in ["", "nameplate", "nameplate-parchment"] {
                    ui.selectable_value(&mut now, image.into(), name(image));
                }
                ask = ui.selectable_label(false, "Another picture...").clicked();
                if now != before {
                    *plate = (!now.is_empty()).then(|| Plate { image: now, ..plate.clone().unwrap_or_default() });
                }
            });
        });
    });
    if let Some(p) = plate {
        setting(ui, "Plate height", &mut p.height, 1.0..=4.0, Units::Percent);
        setting(ui, "Room at the ends", &mut p.room, 0.0..=2.0, Units::Percent);
        setting(ui, "Plate shadow", &mut p.shadow, 0.0..=1.0, Units::Percent);
        CollapsingHeader::new("Plate colors").show(ui, |ui| {
            adjust_controls(ui, &mut p.adjust);
            setting(ui, "Unstretched ends", &mut p.ends, 0.0..=0.5, Units::Percent).on_hover_text("How much of the picture at each end keeps its shape");
        });
    }
    ask
}

/// Points along a label that doesn't follow a path yet, `half` of its width to each side.
fn bent_path(t: &Text, half: f32) -> Vec<[f32; 2]> {
    let radius = half * 2.0 / t.curve.to_radians();
    let at = |x: f32| if t.curve.abs() < 0.5 { [x, 0.0] } else { [radius * (x / radius).sin(), radius * (1.0 - (x / radius).cos())] };
    let lift = at(half)[1] / 2.0;
    [-1.0, -0.33, 0.33, 1.0].map(|k| {
        let [x, y] = at(half * k);
        let q = map_core::geometry::turn([x, y - lift], t.rotation);
        [t.at[0] + q[0], t.at[1] + q[1]]
    }).to_vec()
}

impl Editor {
    /// The panel for the object tools: what is chosen, or how the tool works.
    pub fn object_settings(&mut self, ui: &mut Ui) {
        let editing = matches!(self.tool, Tool::Select | Tool::Text | Tool::Note) && !self.objects.chosen.is_empty();
        if editing {
            return self.chosen_settings(ui);
        }
        match self.tool {
            Tool::Stamp => self.stamp_settings(ui),
            Tool::Line => {
                title(ui, "Line");
                ui.horizontal(|ui| {
                    for (text, kind) in [("River", RouteKind::River), ("Road", RouteKind::Road), ("Trail", RouteKind::Trail), ("Border", RouteKind::Border)] {
                        if ui.button(text).clicked() {
                            self.objects.line = kind.line();
                        }
                    }
                });
                let mut color = self.ground_color;
                let ask = line_controls(ui, &mut self.objects.line, &mut color);
                self.ask_catalog(ask);
            }
            Tool::Shape => {
                title(ui, "Shape");
                let mut color = self.ground_color;
                let ask = area_controls(ui, &mut self.objects.area, &mut color);
                self.ask_catalog(ask);
            }
            Tool::Text => {
                title(ui, "Label style");
                self.style_settings(ui);
            }
            Tool::Note => {
                title(ui, "Notes");
                ui.label("Click the map to add a note. Notes are left out of exports unless you include them.");
                color_row(ui, "Color", &mut self.objects.note_color);
                icon_choice(ui, &mut self.objects.note_icon);
                self.note_list(ui);
            }
            _ => {
                title(ui, "Select");
                ui.label("Click an object, or drag a box around several. Shift adds to what is chosen. Alt+click picks one thing out of a group.");
                ui.label(RichText::new("What can be selected").color(theme::MUTED));
                let p = &mut self.objects.pickable;
                ui.horizontal_wrapped(|ui| {
                    for (on, name) in [(&mut p.stamps, "Stamps"), (&mut p.lines, "Lines"), (&mut p.shapes, "Shapes"), (&mut p.text, "Text"), (&mut p.notes, "Notes")] {
                        ui.checkbox(on, name);
                    }
                });
                ui.checkbox(&mut self.objects.this_layer_only, "Only on the current layer");
            }
        }
    }

    fn ask_catalog(&mut self, ask: Option<Then>) {
        if let Some(then) = ask {
            self.catalog.ask(then);
        }
    }

    fn note_list(&mut self, ui: &mut Ui) {
        let notes: Vec<_> = self.doc.map.scene().objects.values().filter(|o| matches!(o.kind, Kind::Note(_))).cloned().collect();
        for o in notes {
            let symbol = if let Kind::Note(n) = &o.kind { map_render::text::note_icon(&n.icon) } else { None };
            let symbol = symbol.map_or(icon::MAP_PIN.to_owned(), String::from);
            if ui.add(Button::new(format!("{symbol}  {}", o.title())).frame(false)).clicked() {
                self.objects.chosen = BTreeSet::from([o.id]);
                self.zoom_to(&o.points());
            }
        }
    }

    fn stamp_settings(&mut self, ui: &mut Ui) {
        title(ui, "Stamp");
        let images = self.objects.images.clone();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for name in images.iter().take(12) {
                if let Some(id) = self.catalog.small_preview(name) {
                    let r = theme::swatch(ui, id, &format!("{}. Click to use only this one", map_core::title(name)), false);
                    if r.clicked() {
                        self.objects.images = vec![name.clone()];
                    }
                }
            }
        });
        if images.len() > 1 {
            ui.label(RichText::new(format!("Picks one of {} each time", images.len())).small());
        }
        let k = &mut self.objects;
        setting(ui, "Size", &mut k.size, 10.0..=2000.0, Units::Map);
        setting(ui, "Size variation", &mut k.vary, 0.0..=0.8, Units::Percent);
        setting(ui, "Random turn", &mut k.turn, 0.0..=180.0, Units::Degrees);
        ui.checkbox(&mut k.flip, "Mirror some at random");
        if k.place != Place::One {
            setting(ui, "Spacing", &mut k.spacing, 0.2..=4.0, Units::Percent);
            setting(ui, "Room around lines and towns", &mut k.clear, 0.0..=300.0, Units::Map);
            segmented(ui, &mut k.on, &[(On::Land, "On land"), (On::Water, "On water"), (On::Anywhere, "Anywhere")], 20.0);
        }
        setting(ui, "Opacity", &mut k.stamp.opacity, 0.05..=1.0, Units::Percent);
        if let Kind::Stamp(s) = &mut k.stamp.kind {
            stamp_look(ui, s);
        }
        let mut order = k.stamp.order;
        setting(ui, "Move to front", &mut order, -5.0..=5.0, Units::Whole);
        k.stamp.order = order.round();
    }

    fn style_settings(&mut self, ui: &mut Ui) {
        let styles = self.scene().styles;
        let mut name = self.objects.text_style.clone();
        ComboBox::from_id_salt("label style").width(ui.available_width()).selected_text(&name).show_ui(ui, |ui| {
            for n in styles.keys() {
                ui.selectable_value(&mut name, n.clone(), n);
            }
        });
        self.objects.text_style.clone_from(&name);
        ui.label(RichText::new("Changes here apply to every label with this style").small());
        let Some(old) = styles.get(&name) else { return };
        let mut next = old.clone();
        if text_style_controls(ui, &mut next) {
            self.catalog.ask(Then::Plate);
        }
        if next != *old {
            self.style_preview = Some((name, next));
            self.screen.stale = true;
        }
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.style_name).hint_text("New style name").desired_width(150.0));
            let new = self.style_name.trim().to_owned();
            if ui.add_enabled(!new.is_empty() && !styles.contains_key(&new), Button::new("Add")).clicked() {
                self.change(map_core::Command::LabelStyle { name: new.clone(), style: old.clone() });
                self.objects.text_style = new;
                self.style_name.clear();
            }
        });
    }

    fn chosen_settings(&mut self, ui: &mut Ui) {
        let selection = self.selection();
        let Selection { groups, parts, targets, .. } = &*selection;
        let single = parts.len() == 1;
        let whole_group = groups.len() == 1 && parts.iter().all(|o| o.group == groups[0].id);

        ui.horizontal(|ui| {
            let name = match &parts[..] {
                [o] => o.title(),
                _ if whole_group => format!("{} ({})", groups[0].title(), parts.len()),
                _ => format!("{} objects", parts.len()),
            };
            title(ui, &name);
        });
        self.actions(ui, parts, targets, !groups.is_empty());
        let Some(first) = targets.first().cloned() else {
            ui.label(RichText::new("Locked").color(theme::MUTED));
            if ui.button("Unlock").clicked() {
                let unlocked = groups.iter().chain(parts).filter(|o| o.locked).map(|o| Arc::new(Object { locked: false, ..(**o).clone() })).collect::<Vec<_>>();
                if !unlocked.is_empty() {
                    self.change_all(vec![map_core::Command::Replace { objects: unlocked }], "Unlock");
                } else {
                    self.message = "Its layer is locked. Unlock the layer to change it.".into();
                }
            }
            return;
        };
        let now = self.object(first.id).unwrap_or(first.clone());
        let mut next = (*now).clone();
        let same_kind = targets.iter().all(|o| o.kind_name() == next.kind_name());
        let mut ask = None;
        if same_kind {
            let mut color = self.ground_color;
            match &mut next.kind {
                Kind::Stamp(s) => {
                    if ui.add(Button::new(map_core::title(&s.image)).truncate()).on_hover_text("Swap the picture, keeping its place and size").clicked() {
                        ask = Some(Then::Swap);
                    }
                    setting(ui, "Size", &mut s.size, 10.0..=2000.0, Units::Map);
                    setting(ui, "Rotation", &mut s.rotation, -180.0..=180.0, Units::Degrees);
                    stamp_look(ui, s);
                }
                Kind::Line(l) => ask = line_controls(ui, l, &mut color),
                Kind::Shape(a) => ask = area_controls(ui, a, &mut color),
                Kind::Text(t) => self.text_controls(ui, t, single),
                Kind::Note(n) => self.note_controls(ui, n),
                Kind::Group => {}
            }
        }
        setting(ui, "Opacity", &mut next.opacity, 0.0..=1.0, Units::Percent);
        let mut order = next.order;
        setting(ui, "Move to front", &mut order, -20.0..=20.0, Units::Whole).on_hover_text("Higher numbers draw in front, whatever their position");
        if order != next.order {
            next.order = order.round();
        }
        let layers: Vec<_> = scene_layers(self);
        if layers.len() > 1 {
            let mut layer = self.doc.map.scene().layer_of(&next);
            let options: Vec<_> = layers.iter().map(|(id, n)| (*id, n.as_str())).collect();
            choices(ui, "Layer", &mut layer, &options);
            if layer != self.doc.map.scene().layer_of(&next) {
                next.layer = layer;
            }
        }
        if single && !matches!(next.kind, Kind::Text(_) | Kind::Note(_)) {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Name").color(theme::MUTED));
                ui.add(TextEdit::singleline(&mut next.name).hint_text(first.title()).desired_width(f32::INFINITY));
            });
        }
        if single && let Kind::Shape(a) = &next.kind && !next.name.is_empty()
            && ui.button("Use as a named place").on_hover_text("Lets scatter, views and AI agents refer to this area by its name").clicked()
        {
            let outline = a.paths().into_iter().next().unwrap_or_default();
            self.change(map_core::Command::Place { name: next.name.clone(), outline });
        }
        self.ask_catalog(ask);
        if next != *now {
            let value = |o: &Object| serde_json::to_value(o).unwrap_or_default();
            // Compare with the map, not the last preview, so that nothing is lost between frames.
            let mut change = difference(&value(&first), &value(&next));
            if let Value::Object(c) = &mut change {
                c.remove("id");
            }
            let changed = targets.iter().filter_map(|o| {
                let mut v = value(o);
                intent::merge(&mut v, &change);
                let next: Object = serde_json::from_value(v).ok()?;
                next.check().is_ok().then(|| Arc::new(next))
            }).collect();
            self.set_preview(changed);
        }
    }

    fn actions(&mut self, ui: &mut Ui, parts: &[Arc<Object>], targets: &[Arc<Object>], grouped: bool) {
        let can = !targets.is_empty();
        let kinds = |name: &str| targets.iter().filter(|o| o.kind_name() == name).count();
        let (lines, shapes) = (kinds("line"), kinds("shape"));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            if icon_button(ui, icon::COPY, &self.with_key("Duplicate", "duplicate"), can).clicked() {
                self.duplicate();
            }
            if icon_button(ui, icon::FLIP_HORIZONTAL, &self.with_key("Mirror", "mirror"), can).clicked() {
                self.mirror();
            }
            if icon_button(ui, icon::SELECTION_ALL, &self.with_key("Group", "group"), targets.len() > 1).clicked() {
                self.group_chosen();
            }
            if icon_button(ui, icon::SELECTION_SLASH, &self.with_key("Ungroup", "ungroup"), grouped).clicked() {
                self.ungroup_chosen();
            }
            if icon_button(ui, icon::LOCK, "Lock", can).clicked() {
                self.alter("Lock", |o| o.locked = true);
            }
            if icon_button(ui, icon::EYE_SLASH, "Hide", can).clicked() {
                self.alter("Hide", |o| o.hidden = true);
                self.objects.chosen.clear();
            }
            if icon_button(ui, icon::MAGNIFYING_GLASS_PLUS, "Zoom to it", !parts.is_empty()).clicked()
                && let Some(f) = self.chosen_box()
            {
                self.zoom_to(&f.corners());
            }
            if icon_button(ui, icon::TRASH, &self.with_key("Delete", "delete"), can).clicked() {
                self.delete_chosen();
            }
        });
        if targets.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                for (symbol, name, how) in [
                    (icon::ALIGN_LEFT, "Align left edges", Side::Left), (icon::ALIGN_CENTER_HORIZONTAL, "Align centers", Side::Center), (icon::ALIGN_RIGHT, "Align right edges", Side::Right),
                    (icon::ALIGN_TOP, "Align top edges", Side::Top), (icon::ALIGN_CENTER_VERTICAL, "Align middles", Side::Middle), (icon::ALIGN_BOTTOM, "Align bottom edges", Side::Bottom),
                    (icon::ARROWS_HORIZONTAL, "Space out evenly across", Side::SpaceAcross), (icon::ARROWS_VERTICAL, "Space out evenly down", Side::SpaceDown),
                ] {
                    if icon_button(ui, symbol, name, true).clicked() {
                        self.align_chosen(how);
                    }
                }
            });
        }
        if shapes > 1 {
            ui.horizontal(|ui| {
                for (text, how) in [("Join", Combine::Join), ("Subtract", Combine::Subtract), ("Overlap", Combine::Overlap)] {
                    if ui.button(text).clicked() {
                        self.combine_chosen(how);
                    }
                }
            });
        }
        if lines == 2 && targets.len() == 2 && ui.button("Join lines").clicked() {
            self.join_lines();
        }
        if lines == 1 && targets.len() == 1 && self.objects.handle.is_some() {
            ui.horizontal(|ui| {
                if ui.button("Cut here").clicked() {
                    self.cut_line();
                }
                if ui.button("Remove point").clicked() {
                    self.delete_handle();
                }
            });
        }
    }

    pub fn mirror(&mut self) {
        let Some(f) = self.chosen_box() else { return };
        self.alter("Mirror", |o| {
            o.transform(|p| [f.at[0] * 2.0 - p[0], p[1]], 1.0, 0.0);
            if let Kind::Stamp(s) = &mut o.kind {
                (s.flip_x, s.rotation) = (!s.flip_x, -s.rotation);
            }
        });
    }

    fn text_controls(&mut self, ui: &mut Ui, t: &mut Text, single: bool) {
        if single {
            let r = ui.add(TextEdit::multiline(&mut t.text).desired_rows(2).desired_width(f32::INFINITY));
            if std::mem::take(&mut self.objects.focus_text) {
                theme::edit_all(ui, &r, &t.text);
            }
            if ui.button(format!("{}  Suggest a name", icon::DICE_FIVE)).on_hover_text("Made up to suit the label's style").clicked() {
                let what = match t.style.as_str() {
                    "Kingdom" => Named::Kingdom,
                    "Sea" => Named::Sea,
                    "River" => Named::River,
                    "Region" if t.text.contains("ood") || t.text.contains("orest") => Named::Forest,
                    "Region" => Named::Mountains,
                    _ => Named::Town,
                };
                t.text = self.names.next(what);
            }
        }
        let styles = self.doc.map.scene().styles.clone();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Style").color(theme::MUTED));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ComboBox::from_id_salt("text style").width(150.0).selected_text(&t.style).show_ui(ui, |ui| {
                    for n in styles.keys() {
                        if ui.selectable_value(&mut t.style, n.clone(), n).clicked() {
                            t.own = None;
                            self.objects.text_style.clone_from(n);
                        }
                    }
                });
            });
        });
        if t.path.is_empty() {
            setting(ui, "Rotation", &mut t.rotation, -180.0..=180.0, Units::Degrees);
            setting(ui, "Curve", &mut t.curve, -180.0..=180.0, Units::Degrees);
        }
        let (was, mut follows) = (!t.path.is_empty(), !t.path.is_empty());
        ui.checkbox(&mut follows, "Follow a drawn curve").on_hover_text("Then drag its points with the Select tool. Double-click the curve, beside the words, to add one.");
        if single && follows != was {
            if follows {
                let half = self.chosen_box().map_or(200.0, |b| b.half[0]);
                t.path = bent_path(t, half);
            } else {
                let (a, b) = (t.path[0], t.path[t.path.len() - 1]);
                (t.at, t.rotation, t.curve) = (t.middle(), (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees(), 0.0);
                t.path.clear();
            }
        }
        let mut own = t.own.is_some();
        ui.checkbox(&mut own, "Its own look, not the style's");
        if own {
            let mut s = t.own.clone().or_else(|| styles.get(&t.style).cloned()).unwrap_or_default();
            if text_style_controls(ui, &mut s) {
                self.catalog.ask(Then::Plate);
            }
            t.own = Some(s);
        } else {
            t.own = None;
        }
    }

    fn note_controls(&mut self, ui: &mut Ui, n: &mut Note) {
        let r = ui.add(TextEdit::singleline(&mut n.title).hint_text("Title").desired_width(f32::INFINITY));
        if std::mem::take(&mut self.objects.focus_text) {
            theme::edit_all(ui, &r, &n.title);
        }
        ui.add(TextEdit::multiline(&mut n.body).hint_text("Details").desired_rows(4).desired_width(f32::INFINITY));
        color_row(ui, "Color", &mut n.color);
        icon_choice(ui, &mut n.icon);
    }

    /// Settings of the object tools that belong above the map.
    pub fn object_bar(&mut self, ui: &mut Ui) {
        self.tool_bar(ui);
        ui.add_space(8.0);
        let tip = format!("{}. Uses the size and shape of the Grid layer, even while it is hidden", self.with_key("Corners and middles of cells", "snap"));
        ui.checkbox(&mut self.objects.snap, "Snap to grid").on_hover_text(tip);
        if matches!((self.tool, self.objects.line_trace, self.objects.area_trace), (Tool::Line, Trace::Freehand, _) | (Tool::Shape, _, Trace::Freehand)) {
            ui.add_space(8.0);
            theme::inline_setting(ui, "Smoothing", &mut self.hand.smoothing, 0.0..=1.0, Units::Percent);
        }
    }

    fn tool_bar(&mut self, ui: &mut Ui) {
        let traces = [(Trace::Points, "Point by point"), (Trace::Freehand, "Freehand"), (Trace::Rectangle, "Rectangle"), (Trace::Ellipse, "Ellipse")];
        match self.tool {
            Tool::Stamp => {
                segmented(ui, &mut self.objects.place, &[(Place::One, "Place one"), (Place::Brush, "Scatter brush"), (Place::Fill, "Fill an area")], 22.0);
                theme::inline_setting(ui, "Size", &mut self.objects.size, 10.0..=2000.0, Units::Map);
                if self.objects.place == Place::Brush {
                    theme::inline_setting(ui, "Brush", &mut self.objects.reach, 40.0..=1500.0, Units::Map);
                }
            }
            Tool::Line => {
                segmented(ui, &mut self.objects.line_trace, &traces[..2], 22.0);
                theme::inline_setting(ui, "Width", &mut self.objects.line.width, 2.0..=300.0, Units::Map);
            }
            Tool::Shape => {
                segmented(ui, &mut self.objects.area_trace, &traces, 22.0);
                theme::inline_setting(ui, "Fill", &mut self.objects.area.fill_opacity, 0.0..=1.0, Units::Percent);
            }
            Tool::Text => {
                let styles: Vec<_> = self.doc.map.scene().styles.keys().cloned().collect();
                ui.label(RichText::new("Style").color(theme::MUTED));
                for n in styles {
                    if ui.selectable_label(self.objects.text_style == n, &n).clicked() {
                        self.objects.text_style = n;
                    }
                }
            }
            Tool::Note => {
                ui.label(RichText::new("Click the map to add a note").color(theme::MUTED));
            }
            _ => {
                let n = self.selection().targets.len();
                ui.label(RichText::new(match n {
                    0 => "Nothing selected".into(),
                    1 => "1 object selected".into(),
                    n => format!("{n} objects selected"),
                }).color(theme::MUTED));
            }
        }
    }
}

fn scene_layers(ed: &Editor) -> Vec<(u64, String)> {
    ed.doc.map.scene().layers.iter().rev().filter(|l| l.holds == Holds::Objects).map(|l| (l.id, l.name.clone())).collect()
}
