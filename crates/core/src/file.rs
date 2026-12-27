//! Maps on disk. A map is a folder:
//!
//! - `map.json`: settings
//! - `commands.jsonl`: the command list, one per line
//! - `undone.jsonl`: steps that can be redone
//! - `versions/<name>/`: named copies to return to, each with the same files
//!
//! The editor and the CLI can use the same map at once. Every read and write holds
//! a lock on the folder, and saving is refused if someone else saved in between.

use crate::{Command, Map, Step, StepInfo};
use std::{fmt, fs, io, path::{Path, PathBuf}, time::SystemTime};

/// What the files looked like when last read or written.
type Stamp = [Option<(SystemTime, u64)>; 3];

const FILES: [&str; 3] = ["map.json", "commands.jsonl", "undone.jsonl"];

pub struct MapFile {
    folder: PathBuf,
    seen: Stamp,
}

#[derive(Debug)]
pub enum SaveError {
    /// Another program saved this map since we last read it.
    ChangedElsewhere,
    Io(io::Error),
}

impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> Self {
        SaveError::Io(e)
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            SaveError::ChangedElsewhere => write!(f, "the map was changed by another program"),
            SaveError::Io(e) => write!(f, "{e}"),
        }
    }
}

/// Held while reading or writing. Windows releases it even if the program crashes.
pub fn lock(folder: &Path) -> io::Result<fs::File> {
    let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(folder.join(".lock"))?;
    f.lock()?;
    Ok(f)
}

fn stamp(folder: &Path) -> Stamp {
    FILES.map(|f| {
        let m = fs::metadata(folder.join(f)).ok()?;
        Some((m.modified().ok()?, m.len()))
    })
}

fn is_map(folder: &Path) -> bool {
    folder.join(FILES[0]).is_file()
}

impl MapFile {
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn open(folder: &Path) -> io::Result<(Map, MapFile)> {
        if !is_map(folder) {
            return Err(io::Error::new(io::ErrorKind::NotFound, "there is no map in this folder"));
        }
        let _lock = lock(folder)?;
        let settings = serde_json::from_str(&fs::read_to_string(folder.join(FILES[0]))?)?;
        let map = Map::from_steps(settings, read_list(folder, FILES[1])?, read_list(folder, FILES[2])?);
        Ok((map, MapFile { folder: folder.into(), seen: stamp(folder) }))
    }

    /// Saves a map in a new folder. Never replaces an existing map.
    pub fn create(folder: &Path, map: &Map) -> io::Result<MapFile> {
        fs::create_dir_all(folder)?;
        let _lock = lock(folder)?;
        if is_map(folder) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "this folder already holds a map"));
        }
        write(folder, map)?;
        Ok(MapFile { folder: folder.into(), seen: stamp(folder) })
    }

    pub fn save(&mut self, map: &Map) -> Result<(), SaveError> {
        let _lock = lock(&self.folder)?;
        if stamp(&self.folder) != self.seen {
            return Err(SaveError::ChangedElsewhere);
        }
        write(&self.folder, map)?;
        self.seen = stamp(&self.folder);
        Ok(())
    }

    /// Saves even if another program changed the map, replacing its version.
    pub fn overwrite(&mut self, map: &Map) -> io::Result<()> {
        let _lock = lock(&self.folder)?;
        write(&self.folder, map)?;
        self.seen = stamp(&self.folder);
        Ok(())
    }

    /// True if another program has saved since this map was last read or saved.
    pub fn changed_elsewhere(&self) -> bool {
        stamp(&self.folder) != self.seen
    }

    /// Maps in the folders inside `parent`, by name.
    pub fn list(parent: &Path) -> Vec<PathBuf> {
        let mut found: Vec<_> = fs::read_dir(parent).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_map(p)).collect();
        found.sort();
        found
    }
}

fn write(folder: &Path, map: &Map) -> io::Result<()> {
    write_list(folder, FILES[1], (0..map.step_count()).map(|i| map.step(i)))?;
    write_list(folder, FILES[2], map.undone.iter().map(|s| (&s.info, s.commands.as_slice())))?;
    replace(&folder.join(FILES[0]), &serde_json::to_string_pretty(&map.settings)?)
}

/// A line is a step, or just a command if there is nothing else to say about it.
fn write_list<'a>(folder: &Path, name: &str, steps: impl Iterator<Item = (&'a StepInfo, &'a [Command])>) -> io::Result<()> {
    #[derive(serde::Serialize)]
    struct Line<'a> {
        step: &'a StepInfo,
        commands: &'a [Command],
    }
    let mut lines = String::new();
    for (step, commands) in steps {
        lines.push_str(&match commands {
            [c] if *step == StepInfo::default() => serde_json::to_string(c)?,
            _ => serde_json::to_string(&Line { step, commands })?,
        });
        lines.push('\n');
    }
    replace(&folder.join(name), &lines)
}

fn read_list(folder: &Path, name: &str) -> io::Result<Vec<Step>> {
    let text = match fs::read_to_string(folder.join(name)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound && name == FILES[2] => return Ok(vec![]),
        other => other?,
    };
    let bad = |line: usize, e: String| io::Error::new(io::ErrorKind::InvalidData, format!("{name} line {}: {e}", line + 1));
    text.lines().enumerate().map(|(i, line)| {
        let step = if line.starts_with("{\"step\"") {
            serde_json::from_str(line)
        } else {
            serde_json::from_str(line).map(|c| Step { info: StepInfo::default(), commands: vec![c] })
        };
        let step: Step = step.map_err(|e| bad(i, e.to_string()))?;
        step.commands.iter().try_for_each(Command::check).map_err(|e| bad(i, e))?;
        Ok(step)
    }).collect()
}

// ---- named versions ----

/// Turns a name into one that is safe for a folder, or None if nothing usable is left.
pub fn folder_name(name: &str) -> Option<String> {
    let s: String = name.trim().chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    // Windows doesn't allow a few old device names, such as "con", as folders.
    let reserved = ["con", "prn", "aux", "nul"].contains(&s.as_str()) || (s.len() == 4 && (s.starts_with("com") || s.starts_with("lpt")));
    (!s.is_empty() && !reserved).then_some(s)
}

/// Keeps a named copy of the map inside its folder. Never replaces an older one.
pub fn save_version(folder: &Path, name: &str, map: &Map) -> io::Result<()> {
    let safe = folder_name(name).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "that name can't be used"))?;
    let to = folder.join("versions").join(safe);
    if is_map(&to) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("there is already a version called \"{name}\"")));
    }
    MapFile::create(&to, map).map(|_| ())
}

/// Named versions, newest first, with the time each was saved.
pub fn versions(folder: &Path) -> Vec<(String, SystemTime)> {
    let mut found: Vec<_> = MapFile::list(&folder.join("versions")).into_iter().filter_map(|p| {
        let time = fs::metadata(p.join(FILES[0])).and_then(|m| m.modified()).ok()?;
        Some((p.file_name()?.to_string_lossy().into_owned(), time))
    }).collect();
    found.sort_by_key(|v| std::cmp::Reverse(v.1));
    found
}

/// Returns to a version, first keeping the map as it is now under a new name, which is returned.
pub fn restore_version(folder: &Path, name: &str, now: &Map, file: &mut MapFile) -> Result<String, String> {
    let old = open_version(folder, name).map_err(|e| e.to_string())?;
    let kept = (1..).map(|n| format!("before-restore-{n}")).find(|n| !is_map(&folder.join("versions").join(n))).expect("numbers don't run out");
    save_version(folder, &kept, now).map_err(|e| e.to_string())?;
    file.save(&old).map_err(|e| e.to_string())?;
    Ok(kept)
}

pub fn open_version(folder: &Path, name: &str) -> io::Result<Map> {
    let known = versions(folder).into_iter().any(|(n, _)| n == name);
    if !known {
        let names: Vec<_> = versions(folder).into_iter().map(|v| v.0).collect();
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("there is no version called \"{name}\"; there are: {}", names.join(", "))));
    }
    MapFile::open(&folder.join("versions").join(name)).map(|(map, _)| map)
}

/// Writes beside the target and swaps it in, so a crash never leaves half a file.
pub fn replace(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("mapmaker-{name}-{}", std::process::id()))
    }

    #[test]
    fn round_trip_keeps_undone_steps() {
        let dir = scratch("round-trip");
        let mut map = demo::island("Test", 7);
        let batch = map.commands()[..3].to_vec();
        map.apply_step(batch.clone(), StepInfo::now("Three", "agent")).unwrap();
        map.apply_step(batch, StepInfo::default()).unwrap();
        map.undo();
        map.undo();
        map.redo();
        map.undo();
        map.undo();
        MapFile::create(&dir, &map).unwrap();
        let back = MapFile::open(&dir).unwrap().0;
        assert!(MapFile::create(&dir, &map).is_err(), "must not replace an existing map");
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(map, back);
        assert_eq!(back.undone().len(), 3);
    }

    #[test]
    fn two_programs_cannot_overwrite_each_other() {
        let dir = scratch("two-programs");
        MapFile::create(&dir, &demo::island("Test", 7)).unwrap();
        let (mut a, mut file_a) = MapFile::open(&dir).unwrap();
        let (mut b, mut file_b) = MapFile::open(&dir).unwrap();
        a.undo();
        file_a.save(&a).unwrap();
        assert!(file_b.changed_elsewhere() && !file_a.changed_elsewhere());
        b.undo();
        b.undo();
        assert!(matches!(file_b.save(&b), Err(SaveError::ChangedElsewhere)));
        assert_eq!(MapFile::open(&dir).unwrap().0, a);
        file_b.overwrite(&b).unwrap();
        assert_eq!(MapFile::open(&dir).unwrap().0, b);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn versions_can_be_returned_to() {
        let dir = scratch("versions");
        let mut map = demo::island("Test", 7);
        MapFile::create(&dir, &map).unwrap();
        save_version(&dir, "Before the War!", &map).unwrap();
        assert!(save_version(&dir, "before the war", &map).is_err());
        let old = map.clone();
        map.undo();
        assert_eq!(versions(&dir)[0].0, "before-the-war");
        assert_eq!(open_version(&dir, "before-the-war").unwrap(), old);
        assert!(open_version(&dir, "../x").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
