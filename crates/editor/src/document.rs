//! The open map and its file: saving in the background, and noticing other programs' changes.

use eframe::egui::Context;
use map_core::{Command, Map, StepInfo, file::{self, MapFile, SaveError}, together};
use std::{path::Path, thread::JoinHandle, time::{Duration, Instant}};

/// How long after the last change to save, and how often to look for changes by others.
const SAVE_AFTER: Duration = Duration::from_millis(800);
const LOOK_EVERY: Duration = Duration::from_millis(500);

pub struct Document {
    pub map: Map,
    /// Both this editor and another program changed the map. The person has to choose.
    pub conflict: bool,
    /// The changes don't fit together, so asking the person is the only way.
    pub clash: bool,
    /// None while a background save is using it.
    file: Option<MapFile>,
    /// The map as last read or saved, which is what changes by others are compared with.
    base: Map,
    folder: std::path::PathBuf,
    saving: Option<JoinHandle<Saving>>,
    changed_at: Option<Instant>,
    looked_at: Instant,
    /// Off during scripted tests, which must not alter the map they start from.
    writes: bool,
}

/// The file, the map that was saved, and whether it worked.
type Saving = (MapFile, Map, Result<(), SaveError>);

/// Turns a map's name into a folder name, or None if nothing usable is left.
pub fn folder_name(name: &str) -> Option<String> {
    file::folder_name(name).filter(|n| n != map_render::library::FOLDER)
}

impl Document {
    pub fn create(folder: &Path, name: &str, size: [f32; 2]) -> Result<(), String> {
        MapFile::create(folder, &Map::sized(name, size)?).map(|_| ()).map_err(|e| format!("Could not create {}: {e}", folder.display()))
    }

    pub fn open(folder: &Path, writes: bool) -> Result<Document, String> {
        if !folder.join("map.json").exists() {
            let name = folder.file_name().unwrap_or_default().to_string_lossy();
            Document::create(folder, &name, map_core::USUAL_SIZE)?;
        }
        let (map, file) = MapFile::open(folder).map_err(|e| format!("Could not open {}: {e}", folder.display()))?;
        Ok(Document { base: map.clone(), map, conflict: false, clash: false, file: Some(file), folder: folder.into(), saving: None, changed_at: None, looked_at: Instant::now(), writes })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn saved(&self) -> bool {
        self.changed_at.is_none() && self.saving.is_none()
    }

    fn touched(&mut self) {
        self.changed_at = Some(Instant::now());
    }

    pub fn apply(&mut self, c: Command) -> Result<(), String> {
        self.map.apply(c)?;
        self.touched();
        Ok(())
    }

    /// Applies several commands as one undo step.
    pub fn apply_step(&mut self, commands: Vec<Command>, label: &str) -> Result<(), String> {
        self.map.apply_step(commands, StepInfo::now(label, ""))?;
        self.touched();
        Ok(())
    }

    /// Undoes steps and returns the commands that were taken away.
    pub fn undo(&mut self, count: usize) -> Vec<Command> {
        let taken = self.map.undo_many(count);
        if !taken.is_empty() {
            self.touched();
        }
        taken
    }

    pub fn redo(&mut self, count: usize) {
        if (0..count).map_while(|_| self.map.redo()).count() > 0 {
            self.touched();
        }
    }

    /// Returns to a named version. The map as it is now is kept under the name returned.
    pub fn restore(&mut self, name: &str) -> Result<String, String> {
        self.save_now().map_err(|e| e.to_string())?;
        file::restore_version(&self.folder, name, &self.map, self.file.as_mut().expect("no save is running"))
    }

    fn finish_saving(&mut self) -> Result<(), SaveError> {
        let Some(job) = self.saving.take() else { return Ok(()) };
        let (file, map, result) = job.join().expect("saving never panics");
        self.file = Some(file);
        if result.is_ok() {
            self.base = map;
        }
        self.note(result)
    }

    fn note(&mut self, result: Result<(), SaveError>) -> Result<(), SaveError> {
        match result {
            Ok(()) => Ok(()),
            Err(SaveError::ChangedElsewhere) => {
                self.conflict = true;
                self.changed_at.get_or_insert_with(Instant::now);
                Err(SaveError::ChangedElsewhere)
            }
            Err(e) => {
                self.touched(); // try again shortly
                Err(e)
            }
        }
    }

    /// Call every frame. Returns true if another program changed the map and it should be reloaded.
    pub fn tick(&mut self, ctx: &Context) -> Result<bool, String> {
        ctx.request_repaint_after(LOOK_EVERY);
        if !self.writes || self.conflict {
            return Ok(false);
        }
        let quiet = |r: Result<(), SaveError>| match r {
            Ok(()) | Err(SaveError::ChangedElsewhere) => Ok(()), // a conflict has its own message
            Err(e) => Err(e.to_string()),
        };
        if self.saving.as_ref().is_some_and(|j| j.is_finished()) {
            let r = self.finish_saving();
            quiet(r)?;
        }
        if self.saving.is_some() {
            return Ok(false);
        }
        if self.changed_at.is_some_and(|t| t.elapsed() >= SAVE_AFTER) {
            let mut file = self.file.take().expect("no save is running");
            let (map, ctx) = (self.map.clone(), ctx.clone());
            self.changed_at = None;
            self.saving = Some(std::thread::spawn(move || {
                let result = file.save(&map);
                ctx.request_repaint();
                (file, map, result)
            }));
            return Ok(false);
        }
        if self.changed_at.is_none() && self.looked_at.elapsed() >= LOOK_EVERY {
            self.looked_at = Instant::now();
            return Ok(self.file.as_ref().is_some_and(MapFile::changed_elsewhere));
        }
        Ok(false)
    }

    /// Saves and waits until it is done.
    pub fn save_now(&mut self) -> Result<(), SaveError> {
        self.finish_saving()?;
        if self.changed_at.is_none() || !self.writes {
            return Ok(());
        }
        let result = self.file.as_mut().expect("no save is running").save(&self.map);
        if result.is_ok() {
            self.changed_at = None;
            self.base = self.map.clone();
        }
        self.note(result)
    }

    pub fn reload(&mut self) -> Result<(), String> {
        let (map, file) = MapFile::open(&self.folder).map_err(|e| format!("Could not reload the map: {e}"))?;
        self.base = map.clone();
        (self.map, self.file, self.conflict, self.clash, self.changed_at) = (map, Some(file), false, false, None);
        Ok(())
    }

    /// Settles a conflict by putting our unsaved steps on top of the other program's version.
    /// Returns whether our newest objects got new ids, or None if both changed the same thing.
    pub fn join(&mut self) -> Option<bool> {
        let (theirs, file) = MapFile::open(&self.folder).ok()?;
        let shared = self.base.step_count();
        let intact = theirs.step_count() >= shared && (0..shared).all(|i| self.base.step(i) == theirs.step(i));
        let joined = together::merge(&self.map, &theirs, shared).ok().filter(|_| intact);
        self.clash = joined.is_none();
        let joined = joined?;
        (self.map, self.base, self.file, self.conflict) = (joined.map, theirs, Some(file), false);
        self.touched();
        Some(joined.ids_moved)
    }

    /// Takes one step out of the middle.
    pub fn undo_step(&mut self, index: usize) -> Result<(), String> {
        self.map.undo_step(index)?;
        self.touched();
        Ok(())
    }

    /// Replaces the map with one made from it.
    pub fn set(&mut self, map: Map) {
        self.map = map;
        self.touched();
    }

    /// Settles a conflict by replacing the other program's version.
    pub fn keep_mine(&mut self) -> std::io::Result<()> {
        self.file.as_mut().expect("no save runs during a conflict").overwrite(&self.map)?;
        self.base = self.map.clone();
        (self.conflict, self.clash, self.changed_at) = (false, false, None);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_safe() {
        assert_eq!(folder_name("  The Old Kingdom! ").as_deref(), Some("the-old-kingdom"));
        assert_eq!(folder_name("../../x").as_deref(), Some("x"));
        assert_eq!(folder_name("CON"), None);
        assert_eq!(folder_name("Library"), None, "the textures live there");
        assert_eq!(folder_name(" ?? "), None);
    }

    #[test]
    fn changes_save_by_themselves() {
        let dir = std::env::temp_dir().join(format!("mapmaker-autosave-{}", std::process::id()));
        Document::create(&dir, "Test", map_core::USUAL_SIZE).unwrap();
        let mut doc = Document::open(&dir, true).unwrap();
        doc.apply(Command::BaseColor { color: [9; 3] }).unwrap();
        doc.tick(&Context::default()).unwrap();
        assert!(doc.saving.is_none(), "saves only after a pause");
        let start = Instant::now();
        while !doc.saved() && start.elapsed() < Duration::from_secs(10) {
            doc.tick(&Context::default()).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(doc.saved() && !doc.conflict);
        assert_eq!(MapFile::open(&dir).unwrap().0, doc.map);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn changes_by_both_are_joined() {
        let dir = std::env::temp_dir().join(format!("mapmaker-join-{}", std::process::id()));
        Document::create(&dir, "Test", map_core::USUAL_SIZE).unwrap();
        let mut doc = Document::open(&dir, true).unwrap();
        let place = |name: &str| Command::Place { name: name.into(), outline: vec![[0.0, 0.0], [9.0, 0.0], [9.0, 9.0]] };
        for turn in ["one", "two"] {
            let (mut map, mut file) = MapFile::open(&dir).unwrap();
            map.apply(place(&format!("theirs {turn}"))).unwrap();
            file.save(&map).unwrap();
            doc.apply(place(&format!("ours {turn}"))).unwrap();
            assert!(doc.save_now().is_err() && doc.conflict);
            assert_eq!(doc.join(), Some(false));
            doc.save_now().unwrap();
        }
        assert_eq!(doc.map.scene().places.len(), 4);
        assert_eq!(MapFile::open(&dir).unwrap().0, doc.map);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn conflicts_are_noticed_and_settled() {
        let dir = std::env::temp_dir().join(format!("mapmaker-document-{}", std::process::id()));
        Document::create(&dir, "Test", map_core::USUAL_SIZE).unwrap();
        let color = |n| Command::BaseColor { color: [n; 3] };
        let mut doc = Document::open(&dir, true).unwrap();
        let other = |n| {
            let (mut map, mut file) = MapFile::open(&dir).unwrap();
            map.apply(color(n)).unwrap();
            file.save(&map).unwrap();
        };
        // Someone else saves while nothing is pending here: the next look finds it.
        other(1);
        doc.looked_at -= LOOK_EVERY;
        assert_eq!(doc.tick(&Context::default()), Ok(true));
        doc.reload().unwrap();
        assert_eq!(doc.map.commands(), [color(1)]);
        // Both change it: nothing is overwritten until a choice is made.
        doc.apply(color(2)).unwrap();
        other(3);
        assert!(doc.save_now().is_err() && doc.conflict && !doc.saved());
        assert_eq!(MapFile::open(&dir).unwrap().0.commands(), [color(1), color(3)]);
        doc.keep_mine().unwrap();
        assert!(!doc.conflict && doc.saved());
        assert_eq!(MapFile::open(&dir).unwrap().0.commands(), [color(1), color(2)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
