//! The texture catalog, shared by every map in the same parent folder:
//!
//! ```text
//! maps/library/textures/     images copied in; folders become packs
//! maps/library/fonts/        font files for labels
//! maps/library/library.json  linked folders, favourites and saved coast styles
//! maps/library/.thumbs/      small previews; can be deleted at any time
//! maps/my-map/assets/        images only this map uses; these win over the library
//! ```
//!
//! A texture's name is its path without the extension, such as `grass` or
//! `terrain/snow_01`. Opening the library only lists files. Images are read when needed.

use crate::textures::{self, Tile};
use map_core::{Coast, file};
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, BTreeSet, HashMap}, fs, io, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

const TYPES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "tga", "bmp"];
/// Name endings of game material files that aren't pictures of the ground.
const NOT_COLOR: [&str; 23] = [
    "n", "nrm", "norm", "normal", "normals", "normalgl", "normaldx", "rough", "roughness", "metal", "metallic", "metalness", "ao", "occlusion", "orm", "arm",
    "height", "disp", "displacement", "spec", "specular", "mask", "gloss",
];
const DEEPEST: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp(SystemTime, u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// Built into the program.
    Starter,
    File { path: PathBuf, stamp: Stamp },
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    /// The folder it came from, used for filtering.
    pub pack: String,
    pub source: Source,
    pub kind: Kind,
}

/// What an image is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Repeats to cover the ground.
    Ground,
    /// Placed on the map as it is.
    Stamp,
}

impl Kind {
    /// Pictures that can be see-through are taken to be stamps. Reads only the start of the file.
    fn guess(path: &Path) -> Kind {
        use io::Read;
        let mut head = [0; 32];
        let Ok(read) = fs::File::open(path).and_then(|mut f| f.read(&mut head)) else { return Kind::Ground };
        let see_through = match &head[..read] {
            [0x89, b'P', b'N', b'G', ..] => matches!(head[25], 3 | 4 | 6),
            [b'R', b'I', b'F', b'F', ..] => (head[12..16] == *b"VP8X" && head[20] & 0x10 != 0) || (head[12..16] == *b"VP8L" && head[24] & 0x10 != 0),
            [0xff, 0xd8, ..] | [b'B', b'M', ..] => false,
            _ => path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tga")) && head[16] == 32,
        };
        if see_through { Kind::Stamp } else { Kind::Ground }
    }
}

/// The name without a number at the end: "pine-2" and "pine_03" are both kinds of "pine".
pub fn family(name: &str) -> &str {
    let short = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let short = if short.len() < name.len() { short.trim_end_matches(['-', '_', ' ']) } else { name };
    if short.is_empty() || short.ends_with('/') { name } else { short }
}

impl Entry {
    /// The last part of the name.
    pub fn short_name(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }

    pub fn load(&self) -> Result<Tile, String> {
        let mut tile = match &self.source {
            Source::Starter => textures::starter(&self.name).ok_or("not one of the starter pictures")?,
            Source::File { path, .. } => textures::load_image(path).map_err(|e| format!("{}: {e}", path.display()))?,
        };
        tile.name.clone_from(&self.name);
        Ok(tile)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    pub path: PathBuf,
}

/// The contents of `library.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub links: Vec<Link>,
    pub favorites: BTreeSet<String>,
    pub coasts: BTreeMap<String, Coast>,
    /// Images whose kind was chosen by hand.
    pub kinds: BTreeMap<String, Kind>,
    pub tags: BTreeMap<String, BTreeSet<String>>,
    /// Named choices of what to show on a map.
    pub filters: BTreeMap<String, crate::Show>,
    /// The editor's keyboard shortcuts that were changed, by action.
    pub shortcuts: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct Library {
    root: PathBuf,
    map: Option<PathBuf>,
    pub saved: Saved,
    pub entries: Vec<Entry>,
    index: HashMap<String, usize>,
    /// What each file seemed to be, by its path, time and size.
    guessed: HashMap<String, Kind>,
    /// Things to tell the person, such as a linked folder that has moved.
    pub problems: Vec<String>,
}

/// The name given to the library's folder. A map can't use it.
pub const FOLDER: &str = "library";

impl Library {
    /// The library that a map uses, plus the map's own textures.
    pub fn for_map(map: &Path) -> Library {
        // A draft uses the pictures of the map it belongs to.
        let map = map_core::together::draft_of(map).unwrap_or(map);
        // "maps/x" has the parent "maps"; a bare "x" has an empty one, which means the current folder.
        Library::open(&map.parent().unwrap_or(Path::new("")).join(FOLDER), Some(map))
    }

    pub fn open(root: &Path, map: Option<&Path>) -> Library {
        let mut l = Library { root: root.into(), map: map.map(Into::into), saved: Saved::default(), entries: vec![], index: HashMap::new(), guessed: HashMap::new(), problems: vec![] };
        match read_saved(root) {
            Ok(s) => l.saved = s,
            Err(e) => l.problems.push(e),
        }
        for name in textures::starter_grounds() {
            l.add_entry(Entry { name: name.into(), pack: "Starter art".into(), source: Source::Starter, kind: Kind::Ground });
        }
        for name in textures::starter_stamps() {
            l.add_entry(Entry { name: name.into(), pack: "Starter art".into(), source: Source::Starter, kind: Kind::Stamp });
        }
        let kinds = l.root.join(".thumbs").join("kinds.json");
        l.guessed = fs::read_to_string(&kinds).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let known = l.guessed.len();
        l.scan(&root.join("textures"), "", "My textures");
        for link in l.saved.links.clone() {
            if link.path.is_dir() {
                l.scan(&link.path, &format!("{}/", link.name), &link.name);
            } else {
                l.problems.push(format!("The linked folder {} can't be found", link.path.display()));
            }
        }
        crate::text::add_fonts(&root.join("fonts"));
        if let Some(map) = &l.map.clone() {
            l.scan(&map.join("assets"), "", "This map");
        }
        if l.guessed.len() > known {
            // Only saves time later, so failing to write it doesn't matter.
            let _ = fs::create_dir_all(l.root.join(".thumbs")).and_then(|_| fs::write(&kinds, serde_json::to_string(&l.guessed).unwrap_or_default()));
        }
        for e in &mut l.entries {
            e.kind = l.saved.kinds.get(&e.name).copied().unwrap_or(e.kind);
        }
        l.entries.sort_by_cached_key(|e| (matches!(e.source, Source::Starter), e.name.to_lowercase()));
        l.index = l.entries.iter().enumerate().map(|(i, e)| (e.name.clone(), i)).collect();
        l
    }

    /// Looks at the folders again.
    pub fn refreshed(&self) -> Library {
        Library::open(&self.root, self.map.as_deref())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn add_entry(&mut self, e: Entry) {
        if let Some(&i) = self.index.get(&e.name) {
            self.entries[i] = e; // later sources win
        } else {
            self.index.insert(e.name.clone(), self.entries.len());
            self.entries.push(e);
        }
    }

    fn scan(&mut self, folder: &Path, prefix: &str, pack: &str) {
        for (path, info) in images_in(folder) {
            let Ok(inside) = path.strip_prefix(folder) else { continue };
            let parts: Vec<_> = inside.with_extension("").iter().map(|p| p.to_string_lossy().into_owned()).collect();
            let subfolder = parts[..parts.len() - 1].join("/");
            let pack = match (subfolder.is_empty(), prefix.is_empty()) {
                (true, _) => pack.into(),
                (false, true) => subfolder,
                (false, false) => format!("{prefix}{subfolder}"),
            };
            let stamp = Stamp(info.modified().unwrap_or(UNIX_EPOCH), info.len());
            let key = file_key(&path, stamp);
            let kind = *self.guessed.entry(key).or_insert_with(|| Kind::guess(&path));
            self.add_entry(Entry { name: format!("{prefix}{}", parts.join("/")), pack, source: Source::File { path, stamp }, kind });
        }
    }

    pub fn get(&self, name: &str) -> Option<&Entry> {
        self.index.get(name).map(|&i| &self.entries[i])
    }

    pub fn packs(&self) -> BTreeSet<&str> {
        self.entries.iter().map(|e| e.pack.as_str()).collect()
    }

    /// Textures whose name or pack contains every word.
    pub fn search(&self, words: &str) -> impl Iterator<Item = &Entry> {
        let words: Vec<_> = words.to_lowercase().split_whitespace().map(str::to_owned).collect();
        self.entries.iter().filter(move |e| {
            let tags = self.saved.tags.get(&e.name).into_iter().flatten().map(String::as_str).collect::<Vec<_>>().join(" ");
            let text = format!("{} {} {tags}", e.name, e.pack).to_lowercase();
            words.iter().all(|w| text.contains(w))
        })
    }

    /// The other pictures in the same set, such as "pine", "pine-2" and "pine-3". Includes the one asked for.
    pub fn variants(&self, name: &str) -> Vec<&str> {
        let wanted = family(name);
        let mut found: Vec<_> = self.entries.iter().filter(|e| e.kind == Kind::Stamp && family(&e.name) == wanted).map(|e| e.name.as_str()).collect();
        if found.is_empty() {
            found.push(self.get(name).map_or("", |e| e.name.as_str()));
            found.retain(|n| !n.is_empty());
        }
        found
    }

    /// Names close to one that doesn't exist, best first.
    pub fn similar(&self, name: &str) -> Vec<&str> {
        let short = |s: &str| s.rsplit('/').next().unwrap_or(s).to_lowercase();
        let wanted = short(name);
        let mut found: Vec<_> = self.entries.iter().map(|e| (distance(&wanted, &short(&e.name)), e.name.as_str())).collect();
        found.retain(|(d, n)| *d <= 2.max(wanted.len() / 3) || (wanted.len() > 2 && n.to_lowercase().contains(&wanted)));
        found.sort();
        found.into_iter().take(5).map(|(_, n)| n).collect()
    }

    // ---- changing the library ----

    /// Copies images, or whole folders of them, into the library. Existing files are never replaced.
    pub fn copy_in(&self, sources: &[PathBuf]) -> Added {
        let mut out = Added::default();
        let textures = self.root.join("textures");
        for source in sources {
            let base = source.parent().unwrap_or(Path::new(""));
            let files = if source.is_dir() { images_in(source).into_iter().map(|f| f.0).collect() } else { vec![source.clone()] };
            if files.is_empty() {
                out.problems.push(format!("{}: no images found", source.display()));
            }
            for file in files {
                let inside = file.strip_prefix(base).unwrap_or(&file);
                match copy_one(&file, &textures.join(inside)) {
                    Ok(to) => {
                        let name = to.strip_prefix(&textures).unwrap_or(&to).with_extension("");
                        out.names.push(name.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("/"));
                    }
                    Err(e) => out.problems.push(format!("{}: {e}", file.display())),
                }
            }
        }
        out
    }

    /// Copies an image into the library under the name of a picture that a map can't find.
    pub fn copy_as(&self, file: &Path, name: &str) -> Result<(), String> {
        if self.get(name).is_some() {
            return Err(format!("there already is a picture called \"{name}\""));
        }
        let plain = !name.is_empty() && name.split('/').all(|p| file::folder_name(p).as_deref() == Some(p));
        if !plain {
            return Err(format!("\"{name}\" can't be used as a file name"));
        }
        let kind = file.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        if !TYPES.contains(&kind.as_str()) {
            return Err(format!("use a {} file", TYPES.join(", ")));
        }
        let to = self.root.join("textures").join(format!("{name}.{kind}"));
        let made = copy_one(file, &to)?;
        if made == to { Ok(()) } else { Err(format!("the library already has another file called {name}")) }
    }

    /// A choice of what to show, by its name. Ready-made ones come first.
    pub fn filter(&self, name: &str) -> Result<crate::Show, String> {
        let ready = crate::Show::presets();
        let found = ready.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|f| f.1);
        found.or_else(|| self.saved.filters.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|f| *f.1)).ok_or_else(|| {
            let names: Vec<_> = ready.iter().map(|f| f.0).chain(self.saved.filters.keys().map(String::as_str)).collect();
            format!("there is no filter called \"{name}\"; there are: {}", names.join(", "))
        })
    }

    /// The pictures a map uses that aren't in the library.
    pub fn missing(&self, map: &map_core::Map) -> BTreeSet<String> {
        let (mut names, grounds) = map.scene().images();
        names.extend(grounds);
        names.extend(map.textures());
        names.retain(|n| self.get(n).is_none());
        names
    }

    /// Uses a folder of images without copying them.
    pub fn link(&self, folder: &Path) -> Result<Link, String> {
        let path = folder.canonicalize().map_err(|e| format!("{}: {e}", folder.display()))?;
        // Windows adds a prefix here that most programs don't understand.
        let path = path.to_str().and_then(|p| p.strip_prefix(r"\\?\")).filter(|p| !p.starts_with("UNC")).map(PathBuf::from).unwrap_or(path);
        if !path.is_dir() {
            return Err(format!("{} isn't a folder", path.display()));
        }
        let base = path.file_name().map_or("linked".into(), |n| n.to_string_lossy().into_owned());
        self.update(|s| {
            if let Some(old) = s.links.iter().find(|l| l.path == path) {
                return old.clone();
            }
            let taken = |n: &str| s.links.iter().any(|l| l.name == n) || self.root.join("textures").join(n).exists();
            let name = (1..).map(|i| if i == 1 { base.clone() } else { format!("{base}-{i}") }).find(|n| !taken(n)).expect("numbers don't run out");
            let link = Link { name, path: path.clone() };
            s.links.push(link.clone());
            link
        })
    }

    /// Stops using a linked folder. The folder itself isn't touched.
    pub fn unlink(&self, name: &str) -> Result<(), String> {
        let found = self.update(|s| {
            let before = s.links.len();
            s.links.retain(|l| l.name != name);
            s.links.len() < before
        })?;
        if found { Ok(()) } else { Err(format!("no linked folder is called \"{name}\"")) }
    }

    /// Changes `library.json`, starting from its latest contents so that no other program's change is lost.
    pub fn update<T>(&self, change: impl FnOnce(&mut Saved) -> T) -> Result<T, String> {
        let fail = |e: io::Error| format!("could not save the library: {e}");
        fs::create_dir_all(&self.root).map_err(fail)?;
        let _lock = file::lock(&self.root).map_err(fail)?;
        let mut saved = read_saved(&self.root)?;
        let result = change(&mut saved);
        let text = serde_json::to_string_pretty(&saved).map_err(|e| e.to_string())?;
        file::replace(&self.root.join("library.json"), &text).map_err(fail)?;
        Ok(result)
    }

    // ---- previews ----

    /// A small preview, from the cache if possible.
    pub fn thumbnail(&self, e: &Entry) -> Result<Thumbnail, String> {
        let stamp = match &e.source {
            Source::Starter => format!("starter {}", e.name),
            Source::File { path, stamp } => file_key(path, *stamp),
        };
        let key = stamp.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        let folder = self.root.join(".thumbs");
        let files = [(false, folder.join(format!("{key:016x}.png"))), (true, folder.join(format!("{key:016x}-seam.png")))];
        for (seam, file) in &files {
            if let Ok(t) = textures::load_image(file) {
                return Ok(Thumbnail { width: t.width, height: t.height, rgba: t.rgba, seam: *seam });
            }
        }
        let mut made = Thumbnail::of(e.load()?);
        made.seam &= e.kind == Kind::Ground;
        // The cache only saves time, so failing to write it doesn't matter.
        let file = &files[made.seam as usize].1;
        let partial = file.with_extension(format!("{:?}.tmp", std::thread::current().id()));
        let _ = fs::create_dir_all(&folder)
            .map_err(|e| e.to_string())
            .and_then(|_| image::save_buffer_with_format(&partial, &made.rgba, made.width, made.height, image::ColorType::Rgba8, image::ImageFormat::Png).map_err(|e| e.to_string()))
            .and_then(|_| fs::rename(&partial, file).map_err(|e| e.to_string()));
        Ok(made)
    }
}

fn file_key(path: &Path, Stamp(time, len): Stamp) -> String {
    format!("{} {len} {:?}", path.display(), time.duration_since(UNIX_EPOCH).unwrap_or_default())
}

#[derive(Debug, Default)]
pub struct Added {
    pub names: Vec<String>,
    pub problems: Vec<String>,
}

pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// The texture's edges don't line up, so repeats will show.
    pub seam: bool,
}

impl Thumbnail {
    const SIDE: u32 = 224;

    fn of(t: Tile) -> Thumbnail {
        let seam = shows_seam(&t);
        // Stamps are shown without the empty space around them.
        let see_through = t.rgba.iter().skip(3).step_by(4).any(|a| *a < 250);
        let t = match crate::stage::visible_part(&t).filter(|_| see_through) {
            Some([l, top, r, b]) => {
                let rows = (top..b).flat_map(|y| t.rgba[(y * t.width as usize + l) * 4..(y * t.width as usize + r) * 4].iter().copied()).collect();
                Tile { width: (r - l) as u32, height: (b - top) as u32, rgba: rows, name: t.name }
            }
            None => t,
        };
        let scale = (Self::SIDE as f32 / t.width.max(t.height) as f32).min(1.0);
        let side = |v: u32| ((v as f32 * scale).round() as u32).max(1);
        let (width, height) = (side(t.width), side(t.height));
        let full = image::RgbaImage::from_raw(t.width, t.height, t.rgba).expect("a loaded image has all its pixels");
        Thumbnail { width, height, rgba: image::imageops::thumbnail(&full, width, height).into_raw(), seam }
    }
}

/// Compares the jump across opposite edges with the usual difference between neighbours there.
pub fn shows_seam(t: &Tile) -> bool {
    let (w, h) = (t.width as usize, t.height as usize);
    if w < 8 || h < 8 {
        return false;
    }
    let differ = |a: usize, b: usize| (0..3).map(|c| t.rgba[a * 4 + c].abs_diff(t.rgba[b * 4 + c]) as f32).sum::<f32>() / 3.0;
    let check = |count: usize, length: usize, at: &dyn Fn(usize, usize) -> usize| {
        let mean = |a: usize, b: usize| (0..count).map(|i| differ(at(i, a), at(i, b))).sum::<f32>() / count as f32;
        let usual = (mean(0, 1) + mean(1, 2) + mean(length - 1, length - 2) + mean(length - 2, length - 3)) / 4.0;
        mean(0, length - 1) > usual * 2.0 + 4.0
    };
    check(h, w, &|row, x| row * w + x) || check(w, h, &|column, y| y * w + column)
}

fn read_saved(root: &Path) -> Result<Saved, String> {
    let path = root.join("library.json");
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Saved::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn is_ground_image(path: &Path) -> bool {
    let kind = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let last = stem.rsplit(['_', '-', ' ', '.']).next().filter(|l| l.len() < stem.len());
    TYPES.contains(&kind.as_str()) && !stem.starts_with('.') && !last.is_some_and(|l| NOT_COLOR.contains(&l))
}

/// Every usable image in a folder and the folders inside it, in a fixed order.
fn images_in(folder: &Path) -> Vec<(PathBuf, fs::Metadata)> {
    fn walk(folder: &Path, depth: usize, out: &mut Vec<(PathBuf, fs::Metadata)>) {
        for e in fs::read_dir(folder).into_iter().flatten().flatten() {
            // Shortcuts to other folders are not followed, so a loop can't trap us.
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            if kind.is_dir() && depth < DEEPEST && !e.file_name().to_string_lossy().starts_with('.') {
                walk(&path, depth + 1, out);
            } else if kind.is_file() && is_ground_image(&path) {
                // On Windows this comes with the folder listing, so it costs nothing extra.
                out.extend(e.metadata().map(|m| (path, m)));
            }
        }
    }
    let mut out = vec![];
    walk(folder, 0, &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Copies an image, choosing a new name if a different one is already there.
fn copy_one(from: &Path, to: &Path) -> Result<PathBuf, String> {
    let say = |e: io::Error| e.to_string();
    textures::check_image(from)?;
    let data = fs::read(from).map_err(say)?;
    let folder = to.parent().ok_or("no folder to copy to")?;
    fs::create_dir_all(folder).map_err(say)?;
    let stem = to.file_stem().unwrap_or_default().to_string_lossy();
    let kind = to.extension().unwrap_or_default().to_string_lossy();
    // Two files that differ only in type would get the same texture name, so the name must be free for every type.
    for i in 1.. {
        let stem = if i == 1 { stem.to_string() } else { format!("{stem}-{i}") };
        let file = folder.join(format!("{stem}.{kind}"));
        if fs::read(&file).is_ok_and(|old| old == data) {
            return Ok(file); // already here
        }
        if !TYPES.iter().any(|t| folder.join(format!("{stem}.{t}")).exists()) {
            use io::Write;
            let mut out = fs::File::create_new(&file).map_err(say)?;
            out.write_all(&data).map_err(say)?;
            return Ok(file);
        }
    }
    unreachable!("numbers don't run out")
}

/// How many letters must change to turn one word into another.
pub fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut before = i;
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let change = before + (x != *y) as usize;
            before = row[j + 1];
            row[j + 1] = change.min(before + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Scratch {
            let dir = std::env::temp_dir().join(format!("mapmaker-{name}-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
        fn image(&self, path: &str, color: u8) -> PathBuf {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            image::RgbImage::from_pixel(16, 8, image::Rgb([color; 3])).save(&path).unwrap();
            path
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn copies_links_and_finds_textures() {
        let s = Scratch::new("library");
        s.image("game/terrain/snow_01.png", 200);
        s.image("game/terrain/snow_01_normal.png", 10);
        s.image("game/mud.jpg", 90);
        let (a, b) = (s.image("one/moss.png", 1), s.image("two/moss.bmp", 2));
        let map = s.0.join("maps/world");
        let lib = Library::for_map(&map);

        let added = lib.copy_in(&[a.clone(), b, a.clone(), s.0.join("nothing.png")]);
        assert_eq!(added.names, ["moss", "moss-2", "moss"], "same picture is reused, a different one gets a new name");
        assert_eq!(added.problems.len(), 1);
        assert_eq!(lib.link(&s.0.join("game")).unwrap().name, "game");
        assert_eq!(lib.link(&s.0.join("game")).unwrap().name, "game", "linking twice changes nothing");
        s.image("maps/world/assets/grass.png", 5);

        let lib = lib.refreshed();
        assert_eq!(lib.problems, [""; 0]);
        assert_eq!(lib.get("game/terrain/snow_01").unwrap().pack, "game/terrain");
        assert!(lib.get("game/terrain/snow_01_normal").is_none(), "normal maps are skipped");
        assert_eq!(lib.get("grass").unwrap().pack, "This map", "the map's own texture wins");
        assert_eq!(lib.search("SNOW game").map(|e| e.short_name()).collect::<Vec<_>>(), ["snow_01"]);
        assert_eq!(lib.similar("snow_1")[0], "game/terrain/snow_01");
        let t = lib.get("game/mud").unwrap().load().unwrap();
        assert_eq!((t.name.as_str(), t.width, t.height), ("game/mud", 16, 8));

        lib.unlink("game").unwrap();
        assert!(lib.unlink("game").is_err());
        assert!(lib.refreshed().get("game/mud").is_none());
        assert!(s.0.join("game/mud.jpg").exists(), "unlinking leaves the files alone");
    }

    #[test]
    fn stamps_are_recognised_and_grouped() {
        let s = Scratch::new("kinds");
        s.image("maps/library/textures/dirt.png", 9);
        for name in ["tower", "tower_02", "tower-3", "42"] {
            image::RgbaImage::from_pixel(8, 8, image::Rgba([9, 9, 9, 90])).save(s.0.join(format!("maps/library/textures/{name}.png"))).unwrap();
        }
        let lib = Library::for_map(&s.0.join("maps/world"));
        assert_eq!((lib.get("dirt").unwrap().kind, lib.get("tower").unwrap().kind), (Kind::Ground, Kind::Stamp));
        assert_eq!(lib.variants("tower_02").len(), 3);
        assert_eq!(lib.variants("42"), ["42"]);
        assert_eq!(lib.variants("pine"), ["pine", "pine-2", "pine-3", "pine-4", "pine-5", "pine-6"]);
        lib.update(|s| s.kinds.insert("dirt".into(), Kind::Stamp)).unwrap();
        assert_eq!(lib.refreshed().get("dirt").unwrap().kind, Kind::Stamp);
        for name in textures::starter_stamps() {
            assert!(lib.get(name).unwrap().load().unwrap().rgba.iter().skip(3).step_by(4).any(|a| *a == 0), "{name} has an empty background");
        }
    }

    #[test]
    fn seams_are_noticed() {
        for name in textures::starter_grounds() {
            assert!(!shows_seam(&textures::starter(name).unwrap()), "{name} repeats cleanly");
        }
        let ramp = |i: u32| [(i % 64 * 3) as u8, 80, 80, 255];
        let t = Tile { name: String::new(), width: 64, height: 64, rgba: (0..64 * 64).flat_map(ramp).collect() };
        assert!(shows_seam(&t));
    }

    #[test]
    fn previews_are_cached_and_follow_changes() {
        let s = Scratch::new("thumbs");
        s.image("maps/library/textures/a.png", 100);
        let lib = Library::for_map(&s.0.join("maps/world"));
        let look = |lib: &Library| lib.thumbnail(lib.get("a").unwrap()).unwrap().rgba[0];
        assert_eq!((look(&lib), look(&lib)), (100, 100));
        std::thread::sleep(std::time::Duration::from_millis(20));
        s.image("maps/library/textures/a.png", 7);
        assert_eq!(look(&lib.refreshed()), 7);
    }
}
