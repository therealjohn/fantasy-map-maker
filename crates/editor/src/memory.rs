//! What the editor remembers: the map, the window and how the tools were set.

use crate::{Editor, SidePanel};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub map: Option<PathBuf>,
    pub window: [f32; 2],
    pub maximized: bool,
    side: String,
    land_size: f32,
    land_rough: f32,
    bay_size: f32,
    brush_size: f32,
    brush_rough: f32,
    brush: map_core::PaintStyle,
    smoothing: f32,
    pen_size: bool,
    stamps: Vec<String>,
    stamp_size: f32,
    text_style: String,
    snap: bool,
    /// Agents may connect to the editor.
    pub agents: bool,
}

impl Default for Memory {
    fn default() -> Self {
        Memory {
            map: None, window: [1600.0, 960.0], maximized: false, side: "Layers".into(), land_size: 220.0, land_rough: 0.8, bay_size: 150.0, brush_size: 200.0, brush_rough: 0.6,
            brush: map_core::PaintStyle { fill: map_core::Fill::texture("forest"), opacity: 0.95, softness: 0.6 },
            smoothing: 0.0, pen_size: true, stamps: ["pine", "pine-2", "pine-3", "pine-4", "pine-5", "pine-6"].map(str::to_owned).to_vec(), stamp_size: 130.0, text_style: "City".into(), snap: false, agents: true,
        }
    }
}

/// Where it is kept, unless the editor is being tested.
pub fn usual_file(testing: bool) -> Option<PathBuf> {
    if testing { None } else { Some(dirs::config_dir()?.join("Fantasy Map Maker").join("editor.json")) }
}

impl Memory {
    /// Anything that can't be read is simply forgotten.
    pub fn read(file: Option<&Path>) -> Memory {
        file.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn write(&self, file: &Path) {
        if let (Some(folder), Ok(text)) = (file.parent(), serde_json::to_string_pretty(self))
            && std::fs::create_dir_all(folder).is_ok()
        {
            let _ = std::fs::write(file, text);
        }
    }
}

const SIDES: [SidePanel; 4] = [SidePanel::Layers, SidePanel::Objects, SidePanel::History, SidePanel::Agents];

impl Editor {
    pub fn memory(&self) -> Memory {
        Memory {
            map: std::path::absolute(self.doc.folder()).ok(),
            window: self.window.0,
            maximized: self.window.1,
            side: format!("{:?}", self.side),
            land_size: self.land_size,
            land_rough: self.land_rough,
            bay_size: self.shape_detail,
            brush_size: self.brush_size,
            brush_rough: self.brush_rough,
            brush: self.brush.clone(),
            smoothing: self.hand.smoothing,
            pen_size: self.hand.pen_size,
            stamps: self.objects.images.clone(),
            stamp_size: self.objects.size,
            text_style: self.objects.text_style.clone(),
            snap: self.objects.snap,
            agents: self.agents.allowed,
        }
    }

    /// Sets the tools as they were. Pictures that are gone keep their usual setting.
    pub fn recall(&mut self, m: &Memory) {
        let within = |v: f32, least: f32, most: f32| if v.is_finite() { v.clamp(least, most) } else { least };
        self.window = (m.window, m.maximized);
        self.side = SIDES.into_iter().find(|s| format!("{s:?}") == m.side).unwrap_or(SidePanel::Layers);
        self.land_size = within(m.land_size, 10.0, 1200.0);
        self.brush_size = within(m.brush_size, 10.0, 1200.0);
        self.objects.size = within(m.stamp_size, 10.0, 1200.0);
        self.shape_detail = within(m.bay_size, 20.0, 1200.0);
        self.land_rough = within(m.land_rough, 0.0, 1.0);
        self.brush_rough = within(m.brush_rough, 0.0, 1.0);
        self.hand.smoothing = within(m.smoothing, 0.0, 1.0);
        self.hand.pen_size = m.pen_size;
        self.objects.snap = m.snap;
        self.agents.allowed = m.agents;
        let library = self.catalog.library.clone();
        let brush = map_core::PaintStyle { opacity: within(m.brush.opacity, 0.0, 1.0), softness: within(m.brush.softness, 0.0, 1.0), ..m.brush.clone() };
        match brush.fill.uses() {
            Some(name) if library.get(name).is_some() => {
                self.gpu.load(&library, &[name.to_owned()].into());
                self.brush = brush;
            }
            None if brush.fill.color.is_some() => self.brush = brush,
            _ => {}
        }
        if !m.stamps.is_empty() && m.stamps.iter().all(|s| library.get(s).is_some()) {
            self.gpu.load_stamps(&library, &m.stamps.iter().cloned().collect());
            self.objects.images.clone_from(&m.stamps);
        }
        if self.doc.map.scene().styles.contains_key(&m.text_style) {
            self.objects.text_style.clone_from(&m.text_style);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_back_and_damage_is_forgotten() {
        let file = std::env::temp_dir().join(format!("mapmaker-memory-{}.json", std::process::id()));
        let m = Memory { land_size: 90.0, map: Some("D:/maps/x".into()), ..Memory::default() };
        m.write(&file);
        assert_eq!(Memory::read(Some(&file)), m);
        std::fs::write(&file, "{ \"brush_size\": 77 }").unwrap();
        assert_eq!(Memory::read(Some(&file)), Memory { brush_size: 77.0, ..Memory::default() }, "older files may lack settings");
        std::fs::write(&file, "nonsense").unwrap();
        assert_eq!(Memory::read(Some(&file)), Memory::default());
        std::fs::remove_file(&file).unwrap();
    }
}
