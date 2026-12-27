//! Controls for what an area is filled with: a texture or a plain color, and its adjustments.

use crate::theme::{self, Units, segmented, setting};
use eframe::egui::*;
use map_core::{Adjust, Fill};

/// Edits a fill. `on_water` says which side of the coast it is on. Returns true if the person wants to choose another texture.
pub fn controls(ui: &mut Ui, fill: &mut Fill, last_color: &mut [f32; 3], on_water: bool) -> bool {
    let mut choose = false;
    let mut plain = fill.color.is_some();
    ui.horizontal(|ui| {
        segmented(ui, &mut plain, &[(false, "Texture"), (true, "Color")], 20.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if plain {
                color_button(ui, last_color);
            } else if ui.add(Button::new(map_core::title(&fill.texture)).truncate()).on_hover_text("Choose another in the texture panel").clicked() {
                choose = true;
            }
        });
    });
    fill.color = plain.then_some(*last_color);
    if plain {
        return choose;
    }
    setting(ui, "Texture size", &mut fill.texture_size, 128.0..=4096.0, Units::Map);
    let mut hide = fill.hides_repeats(on_water);
    if ui.checkbox(&mut hide, "Hide repeats").on_hover_text("Mixes the texture so it doesn't look tiled. Turn off for patterns such as bricks").changed() {
        fill.hide_repeats = (hide != fill.usually_hides_repeats(on_water)).then_some(hide);
    }
    CollapsingHeader::new("Adjust").show(ui, |ui| {
        setting(ui, "Rotation", &mut fill.rotation, -180.0..=180.0, Units::Degrees);
        let a = &mut fill.adjust;
        setting(ui, "Hue", &mut a.hue, -180.0..=180.0, Units::Degrees);
        setting(ui, "Saturation", &mut a.saturation, -1.0..=1.0, Units::Percent);
        setting(ui, "Brightness", &mut a.brightness, -1.0..=1.0, Units::Percent);
        setting(ui, "Contrast", &mut a.contrast, -1.0..=1.0, Units::Percent);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Shift").color(theme::MUTED));
            for (v, tip) in fill.offset.iter_mut().zip(["Across", "Down"]) {
                ui.add(DragValue::new(v).speed(2.0).fixed_decimals(0).range(-4096.0..=4096.0)).on_hover_text(tip);
            }
            let changed = (fill.rotation, fill.offset, fill.adjust) != (0.0, [0.0; 2], Adjust::default());
            if ui.add_enabled(changed, Button::new("Reset")).clicked() {
                (fill.rotation, fill.offset, fill.adjust) = (0.0, [0.0; 2], Adjust::default());
            }
        });
    });
    choose
}

/// Edits a color stored as shown on screen, from 0 to 1.
pub fn color_button(ui: &mut Ui, color: &mut [f32; 3]) -> bool {
    let mut c = color.map(|v| (v * 255.0).round() as u8);
    let changed = ui.color_edit_button_srgb(&mut c).changed();
    if changed {
        *color = c.map(|v| v as f32 / 255.0);
    }
    changed
}
