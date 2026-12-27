//! Keyboard shortcuts: which keys do what, and the window to change them.

use crate::{Editor, icon_button, palette::{ACTIONS, Action}, theme};
use eframe::egui::*;
use egui_phosphor::regular as icon;

#[derive(Default)]
pub struct Keys {
    pub open: bool,
    /// The action waiting for its new keys.
    listening: Option<&'static str>,
    search: String,
    /// Tab, taken before the panels use it to move between controls.
    tabs: Vec<Modifiers>,
}

/// Which keys are held, and the key pressed.
type Combo = (bool, bool, bool, Key);

/// Keys that always do the same thing.
const FIXED: [Key; 7] = [Key::Escape, Key::Enter, Key::Space, Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown];

fn combo(m: Modifiers, key: Key) -> Combo {
    (m.command || m.ctrl, m.shift, m.alt, key)
}

fn read(text: &str) -> Option<Combo> {
    let mut parts: Vec<&str> = text.split('+').collect();
    let key = Key::from_name(parts.pop()?)?;
    let held = |name: &str| parts.contains(&name);
    Some((held("Ctrl"), held("Shift"), held("Alt"), key))
}

fn write((ctrl, shift, alt, key): Combo, name: impl Fn(Key) -> &'static str) -> String {
    let held = [(ctrl, "Ctrl+"), (shift, "Shift+"), (alt, "Alt+")];
    held.iter().filter(|h| h.0).map(|h| h.1).chain([name(key)]).collect()
}

/// How keys are shown to people: "Ctrl+[" rather than "Ctrl+OpenBracket".
fn show(text: &str) -> String {
    read(text).map_or_else(|| text.to_owned(), |c| write(c, |k| if k == Key::Delete { "Del" } else { k.symbol_or_name() }))
}

impl Editor {
    fn keys_of(&self, a: &Action) -> Vec<String> {
        let changed = self.catalog.library.saved.shortcuts.get(a.id);
        changed.cloned().unwrap_or_else(|| a.keys.iter().map(|k| (*k).to_owned()).collect())
    }

    /// The keys for an action, as shown to people. Empty if it has none.
    pub fn keys_shown(&self, a: &Action) -> String {
        self.keys_of(a).iter().map(|k| show(k)).collect::<Vec<_>>().join(" or ")
    }

    pub fn first_key(&self, id: &str) -> Option<String> {
        ACTIONS.iter().find(|a| a.id == id).and_then(|a| self.keys_of(a).first().map(|k| show(k)))
    }

    /// Some words with an action's keys after them, for tooltips.
    pub fn with_key(&self, text: &str, id: &str) -> String {
        self.first_key(id).map_or_else(|| text.to_owned(), |k| format!("{text} ({k})"))
    }

    /// Puts keys in a hint, where it names actions like {this}. A part about an action without keys is left out.
    pub fn fill_in_keys(&self, hint: &str) -> String {
        let fill = |part: &str| {
            let mut out = part.to_owned();
            while let Some((before, rest)) = out.split_once('{') {
                let (id, after) = rest.split_once('}')?;
                out = format!("{before}{}{after}", self.first_key(id)?);
            }
            Some(out)
        };
        hint.split(".  ").filter_map(fill).collect::<Vec<_>>().join(".  ")
    }

    /// Takes Tab before it moves between controls, unless something is being typed or a window is open.
    pub fn take_tab(&mut self, ctx: &Context, input: &mut RawInput) {
        let elsewhere = ctx.egui_wants_keyboard_input() || self.palette.open || self.exporter.open || self.catalog.finding || self.keys.open && self.keys.listening.is_none();
        let used = ACTIONS.iter().any(|a| self.keys_of(a).iter().any(|k| k.ends_with("Tab")));
        if elsewhere || !(used || self.keys.listening.is_some()) {
            return;
        }
        input.events.retain(|e| match e {
            Event::Key { key: Key::Tab, pressed, modifiers, .. } => {
                if *pressed {
                    self.keys.tabs.push(*modifiers);
                }
                false
            }
            _ => true,
        });
    }

    /// Runs the actions whose keys were just pressed.
    pub fn run_shortcuts(&mut self, ctx: &Context) {
        let mut pressed: Vec<Combo> = std::mem::take(&mut self.keys.tabs).into_iter().map(|m| combo(m, Key::Tab)).collect();
        pressed.extend(ctx.input(|i| i.events.iter().filter_map(|e| match e {
            Event::Key { key, pressed: true, modifiers, .. } => Some(combo(*modifiers, *key)),
            _ => None,
        }).collect::<Vec<_>>()));
        if let Some(id) = self.keys.listening {
            if let Some(c) = pressed.first() {
                self.keys.listening = None;
                self.rebind(ctx, id, *c);
                ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_))));
            }
            return;
        }
        for c in pressed {
            let busy = ctx.egui_wants_keyboard_input() || self.drawing.is_some() || self.palette.open || self.keys.open;
            let found = ACTIONS.iter().find(|a| (a.always || !busy) && self.keys_of(a).iter().any(|k| read(k) == Some(c)));
            if let Some(a) = found {
                ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { key, pressed: true, modifiers, .. } if combo(*modifiers, *key) == c)));
                (a.run)(self, ctx);
                if a.id == "find" || a.id == "palette" {
                    // The letter itself must not end up in the search box.
                    ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Text(_))));
                }
            }
        }
    }

    fn rebind(&mut self, ctx: &Context, id: &'static str, c: Combo) {
        if c.3 == Key::Escape {
            return;
        }
        if FIXED.contains(&c.3) || c.0 && matches!(c.3, Key::C | Key::X | Key::V) {
            self.message = format!("{} always does the same thing, so it can't be used", write(c, |k| k.symbol_or_name()));
            return;
        }
        let mut change = vec![(id, vec![write(c, |k| k.name())])];
        for a in ACTIONS.iter().filter(|a| a.id != id) {
            let mut keys = self.keys_of(a);
            let before = keys.len();
            keys.retain(|k| read(k) != Some(c));
            if keys.len() < before {
                self.message = format!("{} was \"{}\"", write(c, |k| k.symbol_or_name()), a.name);
                change.push((a.id, keys));
            }
        }
        self.save_keys(ctx, change);
    }

    fn save_keys(&mut self, ctx: &Context, change: Vec<(&'static str, Vec<String>)>) {
        self.catalog.save_change(ctx, move |s| {
            for (id, keys) in change {
                let usual = ACTIONS.iter().find(|a| a.id == id).is_some_and(|a| a.keys == keys);
                if usual { s.shortcuts.remove(id) } else { s.shortcuts.insert(id.into(), keys) };
            }
        });
    }

    pub fn keys_window(&mut self, ctx: &Context) {
        if !self.keys.open {
            return;
        }
        let mut change = None;
        let mut reset = false;
        let modal = Modal::new(Id::unique("shortcuts")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.horizontal(|ui| {
                theme::title(ui, "Keyboard shortcuts");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let changed = !self.catalog.library.saved.shortcuts.is_empty();
                    reset = ui.add_enabled(changed, Button::new("Reset all")).clicked();
                });
            });
            ui.label("Click the keys of an action, then press the new ones. Escape cancels.");
            ui.add(TextEdit::singleline(&mut self.keys.search).hint_text("Find an action").desired_width(f32::INFINITY).margin(Margin::symmetric(8, 6)));
            let words = self.keys.search.to_lowercase();
            ScrollArea::vertical().max_height(460.0).min_scrolled_height(460.0).auto_shrink(false).show(ui, |ui| {
                for a in ACTIONS.iter().filter(|a| words.split_whitespace().all(|w| a.name.to_lowercase().contains(w))) {
                    ui.horizontal(|ui| {
                        ui.set_height(30.0);
                        ui.label(RichText::new(a.name).color(theme::TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(10.0);
                            let keys = self.keys_shown(a);
                            if icon_button(ui, icon::X, &format!("No keys for {}", a.name.to_lowercase()), !keys.is_empty()).clicked() {
                                change = Some((a.id, vec![]));
                            }
                            let waiting = self.keys.listening == Some(a.id);
                            let text = if waiting { "Press keys".into() } else if keys.is_empty() { "None".into() } else { keys };
                            if ui.add(Button::selectable(waiting, text).min_size(vec2(110.0, 24.0))).clicked() {
                                self.keys.listening = if waiting { None } else { Some(a.id) };
                                ui.memory_mut(|m| m.stop_text_input());
                            }
                        });
                    });
                }
            });
            if !self.message.is_empty() {
                ui.label(RichText::new(&self.message).color(theme::TEXT));
            }
        });
        if let Some(c) = change {
            self.save_keys(ctx, vec![c]);
        }
        if reset {
            self.catalog.save_change(ctx, |s| s.shortcuts.clear());
        }
        if modal.should_close() && self.keys.listening.is_none() {
            self.keys = Keys::default();
            self.message.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_usual_shortcut_is_readable_and_used_once() {
        let mut seen = std::collections::HashMap::new();
        for a in ACTIONS {
            for k in a.keys {
                let c = read(k).unwrap_or_else(|| panic!("{k}"));
                assert_eq!(write(c, |k| k.name()), *k);
                assert_eq!(seen.insert(c, a.id), None, "{k} is used twice");
            }
        }
        assert_eq!(show("Ctrl+OpenBracket"), "Ctrl+[");
    }
}
