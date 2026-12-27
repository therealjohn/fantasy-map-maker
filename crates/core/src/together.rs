//! People and agents working on the same map: noticing what others changed, joining changes that
//! don't clash, taking back one step out of the middle, drafts, and pausing outside changes.

use crate::{Command, Layer, Map, Rect, Step, StepInfo, file::{self, MapFile}, objects::{Id, Object}};
use std::{collections::BTreeSet, fs, io, path::{Path, PathBuf}, sync::Arc};

/// What some commands change.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Touched {
    pub objects: BTreeSet<Id>,
    /// Settings with one value for the whole map, such as "coast" or "label style City".
    pub settings: BTreeSet<String>,
    /// Where land or paint changed.
    pub areas: Vec<Rect>,
}

impl Touched {
    pub fn by<'a>(commands: impl IntoIterator<Item = &'a Command>) -> Touched {
        let mut t = Touched::default();
        let mut set = |s: String| t.settings.insert(s);
        for c in commands {
            match c {
                Command::Layer { layer, .. } => _ = set(format!("{layer} layer")),
                Command::PaintLayers { .. } => _ = set("paint layers".into()),
                Command::Ground { layer, .. } => _ = set(format!("{layer} texture")),
                Command::BaseColor { .. } => _ = set("base color".into()),
                Command::Coast { .. } => _ = set("coast".into()),
                Command::Layers { .. } => _ = set("upper layers".into()),
                Command::Place { name, .. } => _ = set(format!("place {name}")),
                Command::LabelStyle { name, .. } => _ = set(format!("label style {name}")),
                Command::Add { objects } | Command::Replace { objects } => t.objects.extend(objects.iter().map(|o| o.id)),
                Command::Remove { ids } => t.objects.extend(ids),
                Command::Land { .. } | Command::LandShape { .. } | Command::Paint { .. } | Command::PaintShape { .. } => t.areas.extend(c.bounds()),
            }
        }
        t
    }

    /// The first thing both change, in words. Areas count only if `areas` is set.
    pub fn clash(&self, other: &Touched, areas: bool) -> Option<String> {
        if let Some(id) = self.objects.intersection(&other.objects).next() {
            return Some(format!("object {id}"));
        }
        if let Some(s) = self.settings.intersection(&other.settings).next() {
            return Some(format!("the {s}"));
        }
        let both = self.areas.iter().find_map(|a| other.areas.iter().find(|b| a.overlaps(b)));
        both.filter(|_| areas).map(|r| format!("the land or paint around {:.0}, {:.0}", (r.min[0] + r.max[0]) / 2.0, (r.min[1] + r.max[1]) / 2.0))
    }
}

/// Gives every object and layer a command mentions a new id.
fn renumber(c: &mut Command, id: impl Fn(Id) -> Id) {
    let object = |o: &mut Arc<Object>| {
        let o = Arc::make_mut(o);
        (o.id, o.group, o.layer) = (id(o.id), id(o.group), id(o.layer));
    };
    match c {
        Command::Add { objects } | Command::Replace { objects } => objects.iter_mut().for_each(object),
        Command::Remove { ids } => ids.iter_mut().for_each(|i| *i = id(*i)),
        Command::Layers { layers } => {
            for l in Arc::make_mut(layers) {
                (l.id, l.folder) = (id(l.id), id(l.folder));
            }
        }
        Command::PaintLayers { layers } => layers.iter_mut().for_each(|l| l.id = id(l.id)),
        Command::Paint { layer: Layer::Extra(i), .. } | Command::PaintShape { layer: Layer::Extra(i), .. } | Command::Layer { layer: Layer::Extra(i), .. } => *i = id(*i),
        _ => {}
    }
}

/// A map with the changes from both sides, and how far the ids made on our side moved.
#[derive(Debug)]
pub struct Merged {
    pub map: Map,
    pub ids_moved: bool,
}

/// Puts our newest steps on top of theirs. Both started from the same first `base` steps.
/// Fails, saying what clashes, if both changed the same thing or undid shared steps.
pub fn merge(ours: &Map, theirs: &Map, base: usize) -> Result<Merged, String> {
    let shared = |i| ours.step(i) == theirs.step(i);
    if ours.step_count() < base || theirs.step_count() < base || !(0..base).all(shared) {
        return Err("earlier steps were undone".into());
    }
    let new = |m: &Map| -> Vec<Step> { (base..m.step_count()).map(|i| m.step(i)).map(|(info, c)| Step { info: info.clone(), commands: c.to_vec() }).collect() };
    let (mut mine, other) = (new(ours), new(theirs));
    fn all(steps: &[Step]) -> impl Iterator<Item = &Command> {
        steps.iter().flat_map(|s| &s.commands)
    }
    // Both sides number new objects from the same point, so ours move up past theirs.
    let mut made: BTreeSet<Id> = BTreeSet::new();
    let start = if base == 0 { crate::FIRST_ID } else { (0..base).flat_map(|i| ours.step(i).1).filter_map(Command::highest_id).fold(crate::FIRST_ID, |a, b| a.max(b + 1)) };
    for c in all(&mine) {
        match c {
            Command::Add { objects } => made.extend(objects.iter().map(|o| o.id)),
            Command::Layers { layers } => made.extend(layers.iter().map(|l| l.id).filter(|id| *id >= start)),
            Command::PaintLayers { layers } => made.extend(layers.iter().map(|l| l.id).filter(|id| *id >= start)),
            _ => {}
        }
    }
    let by = match made.first() {
        Some(first) if all(&other).any(|c| c.highest_id().is_some()) => theirs.next_id().saturating_sub(*first),
        _ => 0,
    };
    if by > 0 {
        let id = |i: Id| if made.contains(&i) { i + by } else { i };
        mine.iter_mut().flat_map(|s| &mut s.commands).for_each(|c| renumber(c, id));
    }
    if let Some(what) = Touched::by(all(&mine)).clash(&Touched::by(all(&other)), false) {
        return Err(format!("both changed {what}"));
    }
    let mut map = theirs.clone();
    for s in mine {
        map.apply_step(s.commands, s.info)?;
    }
    Ok(Merged { map, ids_moved: by > 0 })
}

impl Map {
    /// A short name for the map as it is now, to say which version someone last saw.
    pub fn version(&self) -> String {
        self.version_at(self.step_count())
    }

    fn version_at(&self, steps: usize) -> String {
        // FNV-1a: small, and the same on every computer.
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for i in 0..steps {
            let text = serde_json::to_vec(self.step(i).1).expect("commands are plain data");
            for b in text {
                hash = (hash ^ b as u64).wrapping_mul(0x100_0000_01b3);
            }
        }
        format!("{steps}-{:08x}", (hash ^ (hash >> 32)) as u32)
    }

    /// Fails if someone other than `by` has since changed what these commands change.
    pub fn check_seen(&self, seen: &str, commands: &[Command], by: &str) -> Result<(), String> {
        let steps = seen.split('-').next().and_then(|n| n.parse::<usize>().ok()).ok_or("a version looks like 12-3fa94b01; inspect shows the current one")?;
        if steps > self.step_count() || self.version_at(steps) != seen {
            return Err("steps were undone since you last looked. Inspect and view the map again, then adjust your changes.".into());
        }
        let mine = Touched::by(commands);
        for i in steps..self.step_count() {
            let (info, theirs) = self.step(i);
            if (by.is_empty() || info.by != by) && let Some(what) = mine.clash(&Touched::by(theirs), true) {
                let who = if info.by.is_empty() { "The person using the editor" } else { &info.by };
                return Err(format!("{who} changed {what} since you last looked. Inspect and view the map again, then adjust your changes."));
            }
        }
        Ok(())
    }

    /// Takes one step out, keeping the ones after it. Redo puts it back, at the end.
    pub fn undo_step(&mut self, index: usize) -> Result<(), String> {
        let count = self.step_count();
        if index >= count {
            return Err(format!("there are only {count} steps"));
        }
        let mut next = self.clone();
        let later = count - index - 1;
        for _ in 0..=later {
            next.undo();
        }
        let gone = next.undone.pop().expect("it was just undone");
        for _ in 0..later {
            let step = next.undone.last().expect("they were just undone");
            let mut scene = next.scene.clone();
            step.commands.iter().try_for_each(|c| scene.apply(c)).map_err(|_| format!("\"{}\" builds on it, so undo that first", step.title()))?;
            next.redo();
        }
        next.undone = vec![gone];
        *self = next;
        Ok(())
    }
}

// ---- pausing ----

const PAUSED: &str = "paused";

/// While paused, only the editor may change the map. Drafts can still be changed.
pub fn is_paused(folder: &Path) -> bool {
    folder.join(PAUSED).exists()
}

pub fn set_paused(folder: &Path, on: bool) -> io::Result<()> {
    let marker = folder.join(PAUSED);
    match on {
        true => fs::write(marker, "Changes from outside the editor are paused. Resume in the editor's Agents tab.\n"),
        false if marker.exists() => fs::remove_file(marker),
        false => Ok(()),
    }
}

// ---- drafts ----

pub const DRAFTS: &str = "drafts";
/// Accepted and discarded drafts go here, so nothing is lost.
const PUT_AWAY: &str = ".put-away";
const NOTE: &str = "draft.json";

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Draft {
    #[serde(skip)]
    pub name: String,
    #[serde(skip)]
    pub folder: PathBuf,
    /// The steps it shares with the map.
    pub base: usize,
    pub by: String,
    pub time: u64,
}

/// The map a draft belongs to, if this folder is a draft.
pub fn draft_of(folder: &Path) -> Option<&Path> {
    let drafts = folder.parent()?;
    drafts.parent().filter(|_| drafts.file_name().is_some_and(|n| n == DRAFTS) && folder.join(NOTE).is_file())
}

pub fn drafts(map: &Path) -> Vec<Draft> {
    MapFile::list(&map.join(DRAFTS)).into_iter().filter_map(|folder| read_draft(folder).ok()).collect()
}

fn read_draft(folder: PathBuf) -> io::Result<Draft> {
    let draft: Draft = serde_json::from_str(&fs::read_to_string(folder.join(NOTE))?)?;
    Ok(Draft { name: folder.file_name().unwrap_or_default().to_string_lossy().into_owned(), folder, ..draft })
}

pub fn find_draft(map: &Path, name: &str) -> Result<Draft, String> {
    let all = drafts(map);
    let names: Vec<_> = all.iter().map(|d| d.name.clone()).collect();
    all.into_iter().find(|d| d.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("no draft is called \"{name}\"; there are: {}", if names.is_empty() { "none".into() } else { names.join(", ") }))
}

/// Copies the map as it is now into a new draft.
pub fn new_draft(folder: &Path, name: &str, by: &str) -> Result<Draft, String> {
    if draft_of(folder).is_some() {
        return Err("a draft can't have drafts of its own".into());
    }
    let safe = file::folder_name(name).ok_or("that name can't be used")?;
    let (map, _) = MapFile::open(folder).map_err(|e| e.to_string())?;
    let to = folder.join(DRAFTS).join(&safe);
    MapFile::create(&to, &map).map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { format!("there is already a draft called \"{safe}\"") } else { e.to_string() })?;
    let draft = Draft { name: safe, folder: to.clone(), base: map.step_count(), by: by.into(), time: StepInfo::now("", "").time };
    serde_json::to_string(&draft).map_err(io::Error::from).and_then(|t| file::replace(&to.join(NOTE), &t)).map_err(|e| e.to_string())?;
    Ok(draft)
}

/// The map with a draft's changes added to it. Nothing is saved.
pub fn with_draft(map: &Map, draft: &Draft) -> Result<Map, String> {
    let (changed, _) = MapFile::open(&draft.folder).map_err(|e| e.to_string())?;
    if changed.step_count() <= draft.base {
        return Err("this draft has no changes yet".into());
    }
    merge(&changed, map, draft.base).map(|m| m.map).map_err(|e| format!("this draft can't be added, because since it was started {e}. Make a new draft from the map as it is now."))
}

/// Moves a draft out of the way without deleting it.
pub fn put_away(draft: &Draft) -> io::Result<()> {
    let away = draft.folder.parent().unwrap_or(Path::new("")).join(PUT_AWAY);
    fs::create_dir_all(&away)?;
    let to = (1..).map(|n| away.join(format!("{}-{n}", draft.name))).find(|p| !p.exists()).expect("numbers don't run out");
    fs::rename(&draft.folder, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::{Kind, Stamp};

    fn add(map: &mut Map, x: f32, by: &str) -> Id {
        let o = Object::new(Kind::Stamp(Stamp::new("pine", [x, 100.0], 50.0)));
        map.apply_step(vec![Command::Add { objects: vec![Arc::new(o)] }], StepInfo::now("Add", by)).unwrap();
        *map.scene().objects.keys().last().unwrap()
    }

    fn at(map: &Map) -> Vec<f32> {
        map.scene().objects.values().map(|o| o.points()[0][0]).collect()
    }

    #[test]
    fn both_sides_can_add_things() {
        let mut base = Map::new("Test");
        add(&mut base, 1.0, "");
        let (mut ours, mut theirs) = (base.clone(), base.clone());
        let mine = add(&mut ours, 2.0, "");
        // Later steps on our side must follow the new number.
        let moved = crate::intent::moved(ours.scene(), &[ours.scene().objects[&mine].clone()], [0.0; 2], [10.0, 0.0], 1.0, 0.0);
        ours.apply(Command::Replace { objects: moved }).unwrap();
        add(&mut theirs, 3.0, "agent");
        add(&mut theirs, 4.0, "agent");
        let m = merge(&ours, &theirs, 1).unwrap();
        assert!(m.ids_moved);
        assert_eq!(at(&m.map), [1.0, 3.0, 4.0, 12.0]);
        assert_eq!(m.map.step_count(), 5);
    }

    #[test]
    fn clashes_are_refused() {
        let mut base = Map::new("Test");
        let id = add(&mut base, 1.0, "");
        let (mut ours, mut theirs) = (base.clone(), base.clone());
        ours.apply(Command::Remove { ids: vec![id] }).unwrap();
        let moved = crate::intent::moved(base.scene(), &[base.scene().objects[&id].clone()], [0.0; 2], [10.0, 0.0], 1.0, 0.0);
        theirs.apply(Command::Replace { objects: moved }).unwrap();
        assert_eq!(merge(&ours, &theirs, 1).unwrap_err(), format!("both changed object {id}"));
        ours = base.clone();
        ours.undo();
        assert!(merge(&ours, &theirs, 1).is_err(), "a shared step was undone");
    }

    #[test]
    fn an_agent_must_have_seen_what_it_changes() {
        let mut map = Map::new("Test");
        let id = add(&mut map, 1.0, "");
        let seen = map.version();
        let change = [Command::Remove { ids: vec![id] }];
        map.check_seen(&seen, &change, "agent").unwrap();
        add(&mut map, 2.0, "");
        map.check_seen(&seen, &change, "agent").unwrap();
        let moved = crate::intent::moved(map.scene(), &[map.scene().objects[&id].clone()], [0.0; 2], [10.0, 0.0], 1.0, 0.0);
        map.apply(Command::Replace { objects: moved }).unwrap();
        assert!(map.check_seen(&seen, &change, "agent").is_err());
        map.check_seen(&map.version(), &change, "agent").unwrap();
        map.undo_many(3);
        assert!(map.check_seen(&seen, &change, "agent").is_err());
    }

    #[test]
    fn one_step_can_be_taken_out() {
        let mut map = Map::new("Test");
        add(&mut map, 1.0, "");
        let id = add(&mut map, 2.0, "agent");
        add(&mut map, 3.0, "");
        map.undo_step(1).unwrap();
        assert_eq!(at(&map), [1.0, 3.0]);
        map.redo();
        assert_eq!(at(&map), [1.0, 2.0, 3.0]);
        map.apply(Command::Remove { ids: vec![id] }).unwrap();
        let before = map.clone();
        assert!(map.undo_step(2).is_err(), "the last step needs it");
        assert_eq!(map, before);
    }

    #[test]
    fn drafts_come_back_into_the_map() {
        let dir = std::env::temp_dir().join(format!("mapmaker-drafts-{}", std::process::id()));
        let mut map = Map::new("Test");
        add(&mut map, 1.0, "");
        let mut file = MapFile::create(&dir, &map).unwrap();
        let draft = new_draft(&dir, "Big Idea", "agent").unwrap();
        assert_eq!((draft.name.as_str(), draft_of(&draft.folder)), ("big-idea", Some(dir.as_path())));
        assert!(with_draft(&map, &draft).is_err(), "nothing changed yet");
        let (mut d, mut f) = MapFile::open(&draft.folder).unwrap();
        add(&mut d, 5.0, "agent");
        f.save(&d).unwrap();
        add(&mut map, 2.0, "");
        file.save(&map).unwrap();
        assert_eq!(at(&with_draft(&map, &find_draft(&dir, "big-idea").unwrap()).unwrap()), [1.0, 2.0, 5.0]);
        put_away(&draft).unwrap();
        assert!(drafts(&dir).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }
}
