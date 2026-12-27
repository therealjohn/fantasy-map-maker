//! Reading images, and the starter art to use until you add your own.

use std::path::Path;

#[derive(Clone)]
pub struct Tile {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

macro_rules! art {
    ($($name:literal)*) => { &[$(($name, include_bytes!(concat!("../assets/", $name, ".webp")))),*] };
}

/// Pictures built into the program, so a new map has something to draw with. Made with an
/// image generator for this project; see `assets/README.md`.
const GROUNDS: &[(&str, &[u8])] = art!["grass" "forest" "rock" "sand" "snow" "water"];
const STAMPS: &[(&str, &[u8])] = art![
    "pine" "pine-2" "pine-3" "pine-4" "pine-5" "pine-6" "oak" "oak-2" "oak-3" "oak-4" "oak-5" "oak-6"
    "mountain" "mountain-2" "mountain-3" "mountain-4" "mountain-5" "mountain-6" "snow-mountain" "snow-mountain-2" "snow-mountain-3" "volcano"
    "hill" "hill-2" "hill-3" "hill-4" "house" "house-2" "house-3" "village" "village-2" "village-3" "town" "town-2" "castle" "castle-2"
    "ruins" "rocks" "ship" "compass" "tent-camp" "tent-camp-2" "gate" "bare-tree" "bare-tree-2" "bare-tree-3" "nameplate" "nameplate-parchment"
];

pub fn starter_grounds() -> impl Iterator<Item = &'static str> {
    GROUNDS.iter().map(|(name, _)| *name)
}

pub fn starter_stamps() -> impl Iterator<Item = &'static str> {
    STAMPS.iter().map(|(name, _)| *name)
}

/// A built-in picture, by name.
pub fn starter(name: &str) -> Option<Tile> {
    let (_, data) = GROUNDS.iter().chain(STAMPS).find(|(n, _)| *n == name)?;
    let picture = image::load_from_memory_with_format(data, image::ImageFormat::WebP).expect("built-in pictures can be read").into_rgba8();
    Some(Tile { name: name.into(), width: picture.width(), height: picture.height(), rgba: picture.into_raw() })
}

/// Every built-in ground texture.
pub fn starters() -> Vec<Tile> {
    std::thread::scope(|s| {
        let running: Vec<_> = starter_grounds().map(|name| s.spawn(move || starter(name))).collect();
        running.into_iter().filter_map(|t| t.join().expect("built-in pictures can be read")).collect()
    })
}

/// The largest texture side accepted.
const LARGEST: u32 = 8192;

/// Checks that a file is an image we can use, without reading all of it.
pub fn check_image(path: &Path) -> Result<(), String> {
    let reader = image::ImageReader::open(path).map_err(|e| e.to_string())?.with_guessed_format().map_err(|e| e.to_string())?;
    let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
    if w.max(h) > LARGEST {
        return Err(format!("{w} by {h} is larger than {LARGEST} pixels"));
    }
    Ok(())
}

/// Reads a texture: PNG, JPEG, WebP, TGA or BMP.
pub fn load_image(path: &Path) -> Result<Tile, String> {
    check_image(path)?;
    read_any_size(path)
}

/// Reads an image of any size, such as an export.
pub fn read_any_size(path: &Path) -> Result<Tile, String> {
    let mut reader = image::ImageReader::open(path).map_err(|e| e.to_string())?.with_guessed_format().map_err(|e| e.to_string())?;
    reader.no_limits();
    let picture = reader.decode().map_err(|e| e.to_string())?.into_rgba8();
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    Ok(Tile { name, width: picture.width(), height: picture.height(), rgba: picture.into_raw() })
}
