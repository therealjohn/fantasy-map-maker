//! Short news over the map: what just happened, and a button for what people often want next.

use crate::{Editor, exporter, theme};
use eframe::egui::*;
use std::{path::PathBuf, time::{Duration, Instant}};

#[derive(Clone, Debug)]
pub enum Next {
    Undo,
    AnotherWorld,
    ShowFile(PathBuf),
    OpenFile(PathBuf),
}

struct Toast {
    text: String,
    buttons: Vec<(&'static str, Next)>,
    born: Instant,
    ends: Instant,
    /// How many steps the map had. Buttons that undo only make sense until it changes.
    steps: usize,
}

/// Only the newest is shown, so they never pile up.
#[derive(Default)]
pub struct Toasts(Option<Toast>);

const FADE: f32 = 0.16;

impl Editor {
    pub fn say(&mut self, text: impl Into<String>, buttons: Vec<(&'static str, Next)>) {
        if self.auto.is_some() {
            return; // speed checks measure only the map
        }
        let (text, now) = (text.into(), Instant::now());
        // Long enough to read, and to reach a button.
        let seconds = 2.2 + text.len() as f32 * 0.045 + if buttons.is_empty() { 0.0 } else { 4.0 };
        // The same news again only stays longer.
        let born = self.toasts.0.as_ref().filter(|t| t.text == text && t.ends > now).map_or(now, |t| t.born);
        self.toasts.0 = Some(Toast { text, buttons, born, ends: now + Duration::from_secs_f32(seconds.min(12.0)), steps: self.doc.map.step_count() });
    }

    pub fn show_toast(&mut self, ctx: &Context) {
        // Windows with their own place for messages show them there.
        if !self.message.is_empty() && !self.keys.open && !self.catalog.finding {
            let text = std::mem::take(&mut self.message);
            self.say(text, vec![]);
        }
        let Some(t) = &mut self.toasts.0 else { return };
        if t.steps != self.doc.map.step_count() && t.buttons.iter().any(|b| matches!(b.1, Next::Undo | Next::AnotherWorld)) {
            t.ends = t.ends.min(Instant::now());
        }
        let left = t.ends.saturating_duration_since(Instant::now()).as_secs_f32();
        if left <= 0.0 {
            self.toasts.0 = None;
            return;
        }
        let shown = (t.born.elapsed().as_secs_f32() / FADE).min(left / FADE).clamp(0.0, 1.0);
        let at = pos2(self.map_area.center().x, self.map_area.bottom() - 10.0 - 8.0 * shown);
        let mut next = None;
        let r = Area::new(Id::unique("toast")).order(Order::Foreground).pivot(Align2::CENTER_BOTTOM).fixed_pos(at).show(ctx, |ui| {
            ui.set_opacity(shown);
            Frame::new().fill(theme::RAISED).stroke(Stroke::new(1.0, theme::BORDER)).corner_radius(10.0).inner_margin(Margin::symmetric(14, 8)).shadow(Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(110) }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = 28.0;
                    ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
                    ui.label(RichText::new(&t.text).color(theme::TEXT));
                    for (name, what) in &t.buttons {
                        if ui.button(*name).clicked() {
                            next = Some(what.clone());
                        }
                    }
                });
            });
        });
        if r.response.contains_pointer() {
            t.ends = t.ends.max(Instant::now() + Duration::from_secs(2)); // still being read
        }
        if shown < 1.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_secs_f32((left - FADE).max(0.01)));
        }
        if let Some(next) = next {
            self.toasts.0 = None;
            match next {
                Next::Undo => self.step_history(true),
                Next::AnotherWorld => self.make_world(ctx),
                Next::ShowFile(p) => exporter::reveal(&p),
                Next::OpenFile(p) => exporter::open_file(&p),
            }
        }
    }
}
