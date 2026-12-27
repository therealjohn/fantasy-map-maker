//! Search for any action by name, with Ctrl+K.

use crate::{Editor, SidePanel, Tool, theme};
use eframe::egui::*;
use map_core::align::Align as How;

pub struct Action {
    /// What it is called in the saved shortcuts.
    pub id: &'static str,
    pub name: &'static str,
    /// The usual keys.
    pub keys: &'static [&'static str],
    /// Works while typing too.
    pub always: bool,
    pub run: fn(&mut Editor, &Context),
}

pub const ACTIONS: &[Action] = &[
    Action { id: "select", name: "Select objects", keys: &["V"], always: false, run: |e, _| e.set_tool(Tool::Select) },
    Action { id: "land", name: "Draw land", keys: &["L"], always: false, run: |e, _| e.set_tool(Tool::Land) },
    Action { id: "brush", name: "Paint with a texture", keys: &["B"], always: false, run: |e, _| e.set_tool(Tool::Brush) },
    Action { id: "generate", name: "Generate land, mountains, forests and rivers", keys: &["G"], always: false, run: |e, _| e.set_tool(Tool::Generate) },
    Action { id: "world", name: "Make a whole world on an empty map", keys: &[], always: false, run: |e, ctx| e.make_world(ctx) },
    Action { id: "stamp", name: "Place stamps", keys: &["S"], always: false, run: |e, _| e.set_tool(Tool::Stamp) },
    Action { id: "line", name: "Draw a line", keys: &["P"], always: false, run: |e, _| e.set_tool(Tool::Line) },
    Action { id: "shape", name: "Draw a shape", keys: &["U"], always: false, run: |e, _| e.set_tool(Tool::Shape) },
    Action { id: "text", name: "Add a label", keys: &["T"], always: false, run: |e, _| e.set_tool(Tool::Text) },
    Action { id: "note", name: "Add a note", keys: &["N"], always: false, run: |e, _| e.set_tool(Tool::Note) },
    Action { id: "pan", name: "Pan and zoom", keys: &["Z"], always: false, run: |e, _| e.set_tool(Tool::Pan) },
    Action { id: "switch", name: "Switch between add and remove, or paint and erase", keys: &["X"], always: false, run: |e, _| e.switch_drawing() },
    Action { id: "smaller", name: "Smaller brush", keys: &["OpenBracket"], always: false, run: |e, _| e.resize_brush(0.87) },
    Action { id: "larger", name: "Larger brush", keys: &["CloseBracket"], always: false, run: |e, _| e.resize_brush(1.15) },
    Action { id: "pick", name: "Pick a texture from the map", keys: &["I"], always: false, run: |e, _| e.start_picking() },
    Action { id: "find", name: "Search textures and stamps", keys: &["F"], always: false, run: |e, _| e.find_pictures() },
    Action { id: "snap", name: "Snap to the grid, on or off", keys: &["M"], always: false, run: |e, _| e.objects.snap = !e.objects.snap },
    Action { id: "panels", name: "Hide or show the panels", keys: &["Tab"], always: false, run: |e, _| e.panels = !e.panels },
    Action { id: "undo", name: "Undo", keys: &["Ctrl+Z"], always: true, run: |e, _| e.step_history(true) },
    Action { id: "redo", name: "Redo", keys: &["Ctrl+Shift+Z", "Ctrl+Y"], always: true, run: |e, _| e.step_history(false) },
    Action { id: "save", name: "Save now", keys: &["Ctrl+S"], always: true, run: |e, _| e.save() },
    Action { id: "export", name: "Export an image", keys: &["Ctrl+E"], always: true, run: |e, _| e.exporter.open = !e.exporter.open },
    Action { id: "fit", name: "Fit the map to the window", keys: &["Ctrl+0"], always: true, run: |e, _| e.fit_view() },
    Action { id: "actual", name: "Actual size", keys: &["Ctrl+1"], always: true, run: |e, c| e.zoom = e.actual_size(c) },
    Action { id: "zoom-chosen", name: "Zoom to what is selected", keys: &["Ctrl+2"], always: true, run: |e, _| e.zoom_to_chosen() },
    Action { id: "palette", name: "Find an action", keys: &["Ctrl+K"], always: true, run: |e, _| e.palette.open = !e.palette.open },
    Action { id: "all", name: "Select everything", keys: &["Ctrl+A"], always: false, run: |e, _| e.choose_all() },
    Action { id: "duplicate", name: "Duplicate", keys: &["Ctrl+D"], always: false, run: |e, _| e.duplicate() },
    Action { id: "group", name: "Group", keys: &["Ctrl+G"], always: false, run: |e, _| e.group_chosen() },
    Action { id: "ungroup", name: "Ungroup", keys: &["Ctrl+Shift+G"], always: false, run: |e, _| e.ungroup_chosen() },
    Action { id: "mirror", name: "Mirror", keys: &["H"], always: false, run: |e, _| e.mirror() },
    Action { id: "delete", name: "Delete what is selected", keys: &["Delete", "Backspace"], always: false, run: |e, _| {
        if !e.delete_handle() {
            e.delete_chosen();
        }
    } },
    Action { id: "align-left", name: "Align left edges", keys: &[], always: false, run: |e, _| e.align_chosen(How::Left) },
    Action { id: "align-center", name: "Align centers, left to right", keys: &[], always: false, run: |e, _| e.align_chosen(How::Center) },
    Action { id: "align-right", name: "Align right edges", keys: &[], always: false, run: |e, _| e.align_chosen(How::Right) },
    Action { id: "align-top", name: "Align top edges", keys: &[], always: false, run: |e, _| e.align_chosen(How::Top) },
    Action { id: "align-middle", name: "Align middles, top to bottom", keys: &[], always: false, run: |e, _| e.align_chosen(How::Middle) },
    Action { id: "align-bottom", name: "Align bottom edges", keys: &[], always: false, run: |e, _| e.align_chosen(How::Bottom) },
    Action { id: "align-across", name: "Space out evenly across", keys: &[], always: false, run: |e, _| e.align_chosen(How::SpaceAcross) },
    Action { id: "align-down", name: "Space out evenly down", keys: &[], always: false, run: |e, _| e.align_chosen(How::SpaceDown) },
    Action { id: "align-grid", name: "Move to the grid", keys: &[], always: false, run: |e, _| e.align_chosen(How::Grid) },
    Action { id: "show-all", name: "Show everything that is hidden", keys: &[], always: false, run: |e, _| e.set_show(map_render::Show::ALL) },
    Action { id: "layers-panel", name: "Layers panel", keys: &[], always: false, run: |e, _| e.side = SidePanel::Layers },
    Action { id: "objects-panel", name: "Objects panel", keys: &[], always: false, run: |e, _| e.side = SidePanel::Objects },
    Action { id: "history-panel", name: "History panel", keys: &[], always: false, run: |e, _| e.side = SidePanel::History },
    Action { id: "agents-panel", name: "Agents panel", keys: &[], always: false, run: |e, _| e.side = SidePanel::Agents },
    Action { id: "missing", name: "Find missing pictures", keys: &[], always: false, run: |e, _| e.open_missing() },
    Action { id: "shortcuts", name: "Change keyboard shortcuts", keys: &[], always: false, run: |e, _| e.open_keys() },
];

#[derive(Default)]
pub struct Palette {
    pub open: bool,
    text: String,
    at: usize,
}

impl Editor {
    pub fn palette_window(&mut self, ctx: &Context) {
        if !self.palette.open {
            return;
        }
        let mut run = None;
        let modal = Modal::new(Id::unique("palette")).show(ctx, |ui| {
            ui.set_width(420.0);
            let (up, down, enter) = ui.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::ArrowDown), i.key_pressed(Key::Enter)));
            let mut p = std::mem::take(&mut self.palette);
            let r = ui.add(TextEdit::singleline(&mut p.text).hint_text("Find an action").desired_width(f32::INFINITY).margin(Margin::symmetric(10, 8)));
            r.request_focus();
            if r.changed() {
                p.at = 0;
            }
            let words: Vec<String> = p.text.to_lowercase().split_whitespace().map(str::to_owned).collect();
            let found: Vec<&Action> = ACTIONS.iter().filter(|a| words.iter().all(|w| a.name.to_lowercase().contains(w))).collect();
            if found.is_empty() {
                ui.label("No action has that name.");
                self.palette = p;
                return;
            }
            p.at = (p.at + down as usize).saturating_sub(up as usize).min(found.len() - 1);
            ui.spacing_mut().item_spacing.y = 1.0;
            ScrollArea::vertical().max_height(330.0).show(ui, |ui| {
                for (i, a) in found.iter().enumerate() {
                    let (rect, r, color) = theme::surface(ui, vec2(ui.available_width(), 30.0), i == p.at, a.name);
                    ui.painter().text(rect.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, a.name, FontId::proportional(13.5), if i == p.at { color } else { theme::TEXT });
                    ui.painter().text(rect.right_center() - vec2(12.0, 0.0), Align2::RIGHT_CENTER, self.keys_shown(a), FontId::proportional(12.0), theme::MUTED);
                    if i == p.at && (up || down) {
                        r.scroll_to_me(None);
                    }
                    if r.clicked() || (enter && i == p.at) {
                        run = Some(a.run);
                    }
                }
            });
            self.palette = p;
        });
        if run.is_some() || modal.should_close() {
            self.palette = Palette::default();
        }
        if let Some(run) = run {
            run(self, ctx);
        }
    }
}
