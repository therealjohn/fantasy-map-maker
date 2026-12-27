//! The look of the editor: colours, fonts and the small set of controls every panel uses.

use eframe::egui::*;

// shadcn/ui's default neutral palette, dark. Gray throughout, so that the map has the only strong colors.
pub const PANEL: Color32 = Color32::from_gray(10);
/// Around the map.
pub const BACKDROP: Color32 = Color32::from_gray(23);
/// Buttons, text fields and tab strips.
pub const RAISED: Color32 = Color32::from_gray(23);
pub const HOVER: Color32 = Color32::from_gray(34);
pub const SELECTED: Color32 = Color32::from_gray(48);
pub const BORDER: Color32 = Color32::from_gray(42);
/// The unfilled part of a slider.
pub const RAIL: Color32 = Color32::from_gray(58);
pub const TEXT: Color32 = Color32::from_gray(250);
pub const MUTED: Color32 = Color32::from_gray(161);
/// Main buttons, slider fills, and the outline of whatever is chosen or has the keyboard.
pub const PRIMARY: Color32 = Color32::from_gray(229);
pub const ON_PRIMARY: Color32 = Color32::from_gray(23);
/// Problems that need attention.
pub const DANGER: Color32 = Color32::from_rgb(255, 100, 103);
/// Selections drawn over the map, where gray would be lost.
pub const PICK: Color32 = Color32::from_rgb(96, 165, 250);

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    // Windows' own interface font. egui's built-in font is used if it is missing.
    let mut bold = fonts.families[&FontFamily::Proportional].clone();
    for (key, file) in [("ui", "segoeui.ttf"), ("ui-semibold", "seguisb.ttf")] {
        let folder = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        if let Ok(bytes) = std::fs::read(format!("{folder}\\Fonts\\{file}")) {
            fonts.font_data.insert(key.into(), FontData::from_owned(bytes).into());
            if key == "ui" {
                fonts.families.get_mut(&FontFamily::Proportional).expect("always present").insert(0, key.into());
            } else {
                bold.insert(0, key.into());
            }
        }
    }
    fonts.families.insert(semibold(), bold);
    ctx.set_fonts(fonts);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.set_theme(Theme::Dark);
    ctx.style_mut_of(Theme::Dark, |s| {
        for (style, size) in [(TextStyle::Body, 13.0), (TextStyle::Button, 13.0), (TextStyle::Small, 11.5), (TextStyle::Heading, 15.0)] {
            s.text_styles.insert(style, FontId::proportional(size));
        }
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size = vec2(36.0, 22.0);
        s.spacing.slider_rail_height = 4.0;
        s.spacing.scroll = style::ScrollStyle::thin();
        let v = &mut s.visuals;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.extreme_bg_color = RAISED;
        v.faint_bg_color = RAISED;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.selection.bg_fill = PRIMARY;
        v.selection.stroke = Stroke::new(1.0, ON_PRIMARY);
        v.slider_trailing_fill = true;
        v.handle_shape = style::HandleShape::Circle;
        let w = &mut v.widgets;
        for (state, fill, border, text) in [
            (&mut w.noninteractive, PANEL, BORDER, MUTED),
            (&mut w.inactive, RAISED, BORDER, TEXT),
            (&mut w.hovered, HOVER, BORDER, TEXT),
            (&mut w.active, HOVER, PRIMARY, TEXT),
            (&mut w.open, HOVER, BORDER, TEXT),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, border);
            state.fg_stroke = Stroke::new(1.0, text);
            state.corner_radius = CornerRadius::same(8);
            state.expansion = 0.0;
        }
        w.inactive.bg_fill = RAIL; // slider rail and handle
    });
}

pub fn panel(x: i8, y: i8) -> Frame {
    Frame::new().fill(PANEL).inner_margin(Margin::symmetric(x, y))
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).family(semibold()).size(13.0).color(TEXT));
}

/// A clickable area with a fill that shows hover, focus and selection. Contents are painted by the caller.
pub fn surface(ui: &mut Ui, size: Vec2, selected: bool, name: &str) -> (Rect, Response, Color32) {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, name));
    let fill = if selected { SELECTED } else if r.hovered() { HOVER } else { Color32::TRANSPARENT };
    ui.painter().rect_filled(rect, 8.0, fill);
    if r.has_focus() {
        ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.5, PRIMARY), StrokeKind::Inside);
    }
    let text = if selected || r.hovered() { TEXT } else { MUTED };
    (rect, r, text)
}

/// A tool in the left rail: icon above its name.
pub fn tool(ui: &mut Ui, selected: bool, icon: &str, name: &str) -> Response {
    let (rect, r, color) = surface(ui, vec2(56.0, 50.0), selected, name);
    let p = ui.painter();
    p.text(rect.center_top() + vec2(0.0, 18.0), Align2::CENTER_CENTER, icon, FontId::proportional(20.0), color);
    p.text(rect.center_bottom() - vec2(0.0, 11.0), Align2::CENTER_CENTER, name, FontId::proportional(11.0), color);
    r
}

pub fn icon_button(ui: &mut Ui, icon: &str, name: &str, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, r, color) = surface(ui, vec2(29.0, 28.0), false, name);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional(17.0), color);
        r
    })
    .inner
    .on_hover_text(name)
}

/// An icon that switches something on and off. Off is dimmed and struck through.
pub fn toggle(ui: &mut Ui, icon: &str, name: &str, on: &mut bool) {
    let (rect, r, _) = surface(ui, vec2(30.0, 28.0), false, name);
    let color = if *on { TEXT } else { MUTED.gamma_multiply(0.6) };
    let p = ui.painter();
    p.text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional(17.0), color);
    if !*on {
        p.line_segment([rect.center() + vec2(-8.0, 8.0), rect.center() + vec2(8.0, -8.0)], Stroke::new(1.5, MUTED));
    }
    if r.on_hover_text(format!("{} {name}", if *on { "Hide" } else { "Show" })).clicked() {
        *on = !*on;
    }
}

pub struct Row {
    pub response: Response,
    pub eye: bool,
}

/// A layer. `visible` is None for layers that can't be hidden.
pub fn layer_row(ui: &mut Ui, icon: &str, name: &str, note: &str, indent: f32, selected: bool, visible: Option<bool>) -> Row {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(indent);
        let (rect, r, color) = surface(ui, vec2(ui.available_width() - 34.0, 32.0), selected, name);
        let color = if selected { color } else if visible == Some(false) { MUTED.gamma_multiply(0.7) } else { TEXT };
        let y = rect.center().y;
        let p = ui.painter();
        p.text(pos2(rect.left() + 18.0, y), Align2::CENTER_CENTER, icon, FontId::proportional(16.0), color);
        let note = p.text(pos2(rect.right() - 8.0, y), Align2::RIGHT_CENTER, note, FontId::proportional(11.5), MUTED);
        let name_text = p.layout_job(text::LayoutJob {
            wrap: text::TextWrapping::truncate_at_width(note.left() - rect.left() - 42.0),
            ..text::LayoutJob::single_section(name.into(), TextFormat::simple(FontId::proportional(13.0), color))
        });
        p.galley(pos2(rect.left() + 36.0, y - name_text.size().y / 2.0), name_text, color);
        let mut eye = false;
        if let Some(visible) = visible {
            let (symbol, action) = if visible { (egui_phosphor::regular::EYE, "Hide") } else { (egui_phosphor::regular::EYE_SLASH, "Show") };
            eye = icon_button(ui, symbol, &format!("{action} {name}"), true).clicked();
        }
        Row { response: r.interact(Sense::click_and_drag()), eye }
    })
    .inner
}

pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    let hover = Color32::from_gray(207);
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = PRIMARY;
        w.hovered.weak_bg_fill = hover;
        w.active.weak_bg_fill = hover;
        ui.add(Button::new(RichText::new(text).family(semibold()).color(ON_PRIMARY)))
    })
    .inner
}

/// A row of choices where one is always on.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)], height: f32) {
    Frame::new().fill(RAISED).corner_radius(10.0).inner_margin(3.0).show(ui, |ui| {
        // Less space around each name when they would not fit otherwise.
        let width = |name: &str| ui.painter().layout_no_wrap(name.to_owned(), FontId::new(13.0, semibold()), TEXT).size().x + 2.0;
        let names: f32 = options.iter().map(|o| width(o.1)).sum();
        let space = ((ui.available_width() - names) / options.len() as f32).clamp(6.0, 24.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (option, name) in options {
                let on = value == option;
                let font = FontId::new(13.0, if on { semibold() } else { FontFamily::Proportional });
                let galley = ui.painter().layout_no_wrap((*name).to_owned(), font, Color32::PLACEHOLDER);
                let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x + space, height), Sense::click());
                r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *name));
                if on || r.hovered() {
                    ui.painter().rect_filled(rect, 8.0, if on { SELECTED } else { HOVER });
                }
                if r.has_focus() {
                    ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.5, PRIMARY), StrokeKind::Inside);
                }
                ui.painter().galley(rect.center() - galley.size() / 2.0, galley, if on { TEXT } else { MUTED });
                if r.clicked() {
                    *value = *option;
                }
            }
        });
    });
}

#[derive(Clone, Copy)]
pub enum Units {
    Map,
    Percent,
    Whole,
    Degrees,
}

/// Makes room for a value set outside the usual range, so that showing it never changes it.
fn including(range: std::ops::RangeInclusive<f32>, value: f32) -> std::ops::RangeInclusive<f32> {
    range.start().min(value)..=range.end().max(value)
}

fn number(value: &mut f32, range: std::ops::RangeInclusive<f32>, units: Units) -> DragValue<'_> {
    let d = DragValue::new(value).update_while_editing(false).range(range);
    match units {
        Units::Map => d.speed(2.0).fixed_decimals(0),
        Units::Whole => d.speed(0.05).fixed_decimals(0),
        Units::Degrees => d.speed(0.5).fixed_decimals(0).suffix("°"),
        Units::Percent => d
            .speed(0.005)
            .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
            .custom_parser(|s| s.trim().trim_end_matches('%').parse::<f64>().ok().map(|v| v / 100.0)),
    }
}

/// Name and value on one line, slider below.
pub fn setting(ui: &mut Ui, name: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, units: Units) -> Response {
    let range = including(range, *value);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        let typed = ui.horizontal(|ui| {
            ui.label(RichText::new(name).color(MUTED));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.add(number(value, range.clone(), units))).inner
        }).inner;
        ui.spacing_mut().slider_width = ui.available_width();
        let curved = matches!(units, Units::Map) && *range.start() >= 4.0;
        typed | ui.add(Slider::new(value, range).show_value(false).logarithmic(curved)).on_hover_text(name)
    })
    .inner
}

/// The same setting squeezed onto one line, for the context bar.
pub fn inline_setting(ui: &mut Ui, name: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, units: Units) {
    let range = including(range, *value);
    ui.label(RichText::new(name).color(MUTED));
    ui.spacing_mut().slider_width = 110.0;
    let curved = matches!(units, Units::Map) && *range.start() >= 4.0;
    ui.add(Slider::new(value, range.clone()).show_value(false).logarithmic(curved)).on_hover_text(name);
    ui.add(number(value, range, units));
}

#[derive(Clone, Copy, Default)]
pub struct Marks {
    pub selected: bool,
    pub favorite: bool,
    pub warning: bool,
    pub loading: bool,
    /// Shown whole on a plain background, instead of filling the card.
    pub stamp: bool,
}

pub fn card_height(width: f32) -> f32 {
    width * 0.72 + 24.0
}

/// A texture's picture and name. `image` is its id and size, once it is ready.
pub fn texture_card(ui: &mut Ui, width: f32, image: Option<(TextureId, Vec2)>, name: &str, marks: Marks) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(width, card_height(width)), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, marks.selected, name));
    let picture = Rect::from_min_size(rect.min, vec2(width, width * 0.72));
    let p = ui.painter();
    if let Some((id, size)) = image.filter(|_| marks.stamp) {
        p.rect_filled(picture, 8.0, Color32::from_gray(115));
        let room = picture.shrink(6.0).size();
        let shown = size * (room.x / size.x).min(room.y / size.y).min(1.0);
        p.image(id, Rect::from_center_size(picture.center(), shown), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
    } else if let Some((id, size)) = image {
        // Fill the card without stretching the texture.
        let shown = picture.size() / (picture.width() / size.x).max(picture.height() / size.y);
        let uv = Rect::from_min_size(Pos2::ZERO, shown / size);
        p.add(epaint::RectShape::filled(picture, 8.0, Color32::WHITE).with_texture(id, uv));
    } else {
        p.rect_filled(picture, 8.0, BORDER);
    }
    let (thick, color) = if marks.selected || r.has_focus() { (2.0, PRIMARY) } else if r.hovered() { (1.0, MUTED) } else { (1.0, BORDER) };
    p.rect_stroke(picture, 8.0, Stroke::new(thick, color), StrokeKind::Outside);
    let badge = |at: Pos2, icon: &str| {
        p.circle_filled(at, 10.0, Color32::from_black_alpha(170));
        p.text(at, Align2::CENTER_CENTER, icon, FontId::proportional(13.0), PRIMARY);
    };
    if marks.favorite {
        badge(picture.right_top() + vec2(-13.0, 13.0), egui_phosphor::regular::STAR);
    }
    if marks.warning {
        badge(picture.left_top() + vec2(13.0, 13.0), egui_phosphor::regular::WARNING);
    }
    if marks.loading {
        badge(picture.center(), egui_phosphor::regular::HOURGLASS);
    }
    let color = if marks.selected || r.hovered() { TEXT } else { MUTED };
    let name = p.layout_job(text::LayoutJob {
        wrap: text::TextWrapping::truncate_at_width(width - 4.0),
        ..text::LayoutJob::single_section(name.into(), TextFormat::simple(FontId::proportional(12.0), color))
    });
    p.galley(picture.left_bottom() + vec2(2.0, 5.0), name, color);
    r
}

/// A small square picture to click.
pub fn swatch(ui: &mut Ui, image: TextureId, name: &str, selected: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, name));
    let p = ui.painter();
    p.add(epaint::RectShape::filled(rect, 5.0, Color32::WHITE).with_texture(image, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))));
    let (thick, color) = if selected || r.has_focus() { (2.0, PRIMARY) } else if r.hovered() { (1.0, MUTED) } else { (1.0, BORDER) };
    p.rect_stroke(rect, 5.0, Stroke::new(thick, color), StrokeKind::Outside);
    r.on_hover_text(name)
}

/// Puts the cursor in a text field with everything selected, so that typing replaces it.
pub fn edit_all(ui: &Ui, field: &Response, text: &str) {
    field.request_focus();
    let mut state = TextEdit::load_state(ui.ctx(), field.id).unwrap_or_default();
    state.cursor.set_char_range(Some(text::CCursorRange::two(text::CCursor::new(0), text::CCursor::new(text.chars().count()))));
    state.store(ui.ctx(), field.id);
}
