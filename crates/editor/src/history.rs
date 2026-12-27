//! The history panel: every step, newest at the bottom, and named versions to return to.

use crate::{Editor, icon_button, theme};
use eframe::egui::*;
use egui_phosphor::regular as icon;
use map_core::{Command, StepInfo, file, objects::Kind, step_title};

const ROW: f32 = 34.0;

#[derive(Default)]
pub struct History {
    /// How many steps there were when last drawn, to scroll to new ones.
    seen: usize,
    name: String,
    /// Versions on disk, read when the menu opens.
    versions: Vec<String>,
}

fn symbol(commands: &[Command]) -> &'static str {
    match commands {
        [Command::Land { .. } | Command::LandShape { .. }] => icon::MOUNTAINS,
        [Command::Paint { style, .. } | Command::PaintShape { style, .. }] if style.fill.is_empty() => icon::ERASER,
        [Command::Paint { .. } | Command::PaintShape { .. }] => icon::PAINT_BRUSH,
        [Command::Add { objects } | Command::Replace { objects }] => match objects.first().map(|o| &o.kind) {
            _ if objects.len() > 1 => icon::STAMP,
            Some(Kind::Line(_)) => icon::PATH,
            Some(Kind::Shape(_)) => icon::POLYGON,
            Some(Kind::Text(_)) => icon::TEXT_T,
            Some(Kind::Note(_)) => icon::MAP_PIN,
            _ => icon::STAMP,
        },
        [Command::Remove { .. }] => icon::TRASH,
        [Command::LabelStyle { .. }] => icon::TEXT_AA,
        [_] => icon::STACK,
        _ => icon::LIST_CHECKS,
    }
}

/// "just now", "5 min", "3 h" or "12 d" since a time in seconds since 1970.
pub fn ago(time: u64) -> String {
    if time == 0 {
        return String::new();
    }
    match StepInfo::now("", "").time.saturating_sub(time) {
        0..60 => "just now".into(),
        s @ 60..3600 => format!("{} min", s / 60),
        s @ 3600..86400 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86400),
    }
}

impl Editor {
    pub fn history_panel(&mut self, ui: &mut Ui) {
        self.versions_menu(ui);
        let (done, undone) = (self.doc.map.step_count(), self.doc.map.undone().len());
        let mut goto = None;
        let follow = self.history.seen != done;
        self.history.seen = done;
        ui.spacing_mut().item_spacing.y = 2.0;
        let mut area = ScrollArea::vertical().auto_shrink(false);
        if follow {
            // Keep the newest step in view.
            area = area.vertical_scroll_offset(((done as f32 + 3.0) * (ROW + 2.0) - ui.available_height()).max(0.0));
        }
        area.show_rows(ui, ROW, done + undone + 1, |ui, range| {
            for row in range {
                if row == 0 {
                    if step_row(ui, icon::FILE, None, "Start", "", done == 0, false).clicked() {
                        goto = Some(0);
                    }
                    continue;
                }
                let i = row - 1;
                let later = i >= done;
                let (info, commands) = if later {
                    let s = &self.doc.map.undone()[undone - 1 - (i - done)];
                    (s.info.clone(), s.commands.as_slice())
                } else {
                    let (info, commands) = self.doc.map.step(i);
                    (info.clone(), commands)
                };
                let (text, symbol) = (step_title(&info, commands), symbol(commands));
                let texture = commands.first().and_then(Command::texture).filter(|_| commands.len() == 1).map(str::to_owned);
                let image = texture.and_then(|t| self.catalog.small_preview(&t));
                let note = [info.by.clone(), ago(info.time)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
                if step_row(ui, symbol, image, &text, &note, row == done, later).clicked() {
                    goto = Some(row);
                }
            }
        });
        if let Some(step) = goto {
            self.go_to_step(step);
        }
    }

    fn versions_menu(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Click a step to go back to it").small());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let button = icon_button(ui, icon::BOOKMARK_SIMPLE, "Versions", true);
                if button.clicked() {
                    self.history.versions = file::versions(self.doc.folder()).into_iter().map(|v| v.0).collect();
                }
                let mut restore = None;
                Popup::menu(&button).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                    ui.set_width(230.0);
                    theme::title(ui, "Keep this version");
                    ui.horizontal(|ui| {
                        let field = ui.add(TextEdit::singleline(&mut self.history.name).hint_text("Name").desired_width(150.0));
                        if button.clicked() {
                            field.request_focus();
                        }
                        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        let name = self.history.name.trim().to_owned();
                        if ui.add_enabled(!name.is_empty(), Button::new("Save")).clicked() || enter && !name.is_empty() {
                            match file::save_version(self.doc.folder(), &name, &self.doc.map) {
                                Ok(()) => {
                                    self.message = format!("Kept \"{name}\"");
                                    self.history.name.clear();
                                    Popup::close_all(ui.ctx());
                                }
                                Err(e) => self.message = format!("Not kept: {e}"),
                            }
                        }
                    });
                    if !self.history.versions.is_empty() {
                        ui.separator();
                        theme::title(ui, "Return to");
                        for v in &self.history.versions {
                            if ui.add(Button::new(v).frame(false)).clicked() {
                                restore = Some(v.clone());
                            }
                        }
                    }
                });
                if let Some(name) = restore {
                    Popup::close_all(ui.ctx());
                    match self.doc.restore(&name) {
                        Ok(kept) => {
                            self.follow_file();
                            self.message = format!("Returned to \"{name}\". What you had is kept as \"{kept}\".");
                        }
                        Err(e) => self.message = format!("Could not return to that version: {e}"),
                    }
                }
            });
        });
    }
}

fn step_row(ui: &mut Ui, symbol: &str, image: Option<TextureId>, text: &str, note: &str, current: bool, later: bool) -> Response {
    let (rect, r, color) = theme::surface(ui, vec2(ui.available_width(), ROW), current, text);
    let color = if current { color } else if later { theme::MUTED.gamma_multiply(0.6) } else { theme::TEXT };
    let p = ui.painter();
    let picture = Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), Vec2::splat(22.0));
    match image {
        Some(id) => {
            let tint = if later { Color32::from_gray(110) } else { Color32::WHITE };
            p.add(epaint::RectShape::filled(picture, 4.0, tint).with_texture(id, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))));
        }
        None => {
            p.text(picture.center(), Align2::CENTER_CENTER, symbol, FontId::proportional(16.0), color);
        }
    }
    let note = p.layout_no_wrap(note.into(), FontId::proportional(11.0), theme::MUTED);
    let note_width = note.size().x;
    p.galley(pos2(rect.right() - note_width - 6.0, rect.center().y - note.size().y / 2.0), note, theme::MUTED);
    let name = p.layout_job(text::LayoutJob {
        wrap: text::TextWrapping::truncate_at_width(rect.width() - note_width - 50.0),
        ..text::LayoutJob::single_section(text.into(), TextFormat::simple(FontId::proportional(13.0), color))
    });
    p.galley(pos2(rect.left() + 36.0, rect.center().y - name.size().y / 2.0), name, color);
    r
}
