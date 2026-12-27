//! Finds maps by name, so that nobody has to type a whole path.

use map_core::file::MapFile;
use std::path::{Path, PathBuf};

/// The folders maps are usually in: `maps` here, and the one the installed editor uses.
pub fn usual() -> Vec<PathBuf> {
    let documents = dirs::document_dir().map(|d| d.join("Fantasy Maps"));
    [Some(PathBuf::from("maps")), documents].into_iter().flatten().filter(|p| p.is_dir()).collect()
}

fn is_map(p: &Path) -> bool {
    p.join("map.json").is_file()
}

fn just_a_name(p: &Path) -> bool {
    p.components().count() == 1 && !p.is_absolute() && p.file_name().is_some()
}

/// The folder of the map someone means: a path, or the name of a map in one of the usual folders.
pub fn existing(given: &Path, folders: &[PathBuf]) -> Result<PathBuf, String> {
    if is_map(given) {
        return Ok(given.into());
    }
    let name = given.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    if just_a_name(given) {
        let tidy = map_core::file::folder_name(&name).unwrap_or_default();
        if let Some(found) = folders.iter().flat_map(|f| [f.join(given), f.join(&tidy)]).find(|p| is_map(p)) {
            return Ok(found);
        }
    }
    // A path to a wrong name: look beside it as well.
    let beside = given.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_owned);
    let mut names: Vec<String> = beside.iter().chain(folders).flat_map(|f| MapFile::list(f)).filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned())).collect();
    names.sort();
    names.dedup();
    let mut near: Vec<(usize, &String)> = names.iter().map(|n| (map_render::library::distance(&name, &n.to_lowercase()), n)).filter(|(d, n)| *d <= 2.max(name.len() / 3) || (name.len() > 2 && n.to_lowercase().contains(&name))).collect();
    near.sort();
    let near: Vec<&str> = near.iter().take(3).map(|n| n.1.as_str()).collect();
    let hint = if !near.is_empty() {
        format!("did you mean {}?", near.join(" or "))
    } else if names.is_empty() {
        "make one with: mapmaker generate my-world".into()
    } else {
        "see them with: mapmaker maps".into()
    };
    Err(format!("there is no map at {}; {hint}", given.display()))
}

/// Where a new map goes. A plain name goes in the maps folder, if there is one.
pub fn new(given: &Path, folders: &[PathBuf]) -> PathBuf {
    match folders.first() {
        Some(f) if just_a_name(given) && !given.exists() => f.join(given),
        _ => given.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use map_core::Map;

    #[test]
    fn maps_are_found_by_name_and_mistakes_get_a_hint() {
        let maps = std::env::temp_dir().join(format!("mapmaker-find-{}", std::process::id()));
        MapFile::create(&maps.join("old-kingdom"), &Map::new("Old Kingdom")).unwrap();
        let folders = [maps.clone()];
        for given in ["old-kingdom", "Old Kingdom"] {
            assert_eq!(existing(Path::new(given), &folders).unwrap(), maps.join("old-kingdom"));
        }
        assert_eq!(existing(&maps.join("old-kingdom"), &[]).unwrap(), maps.join("old-kingdom"));
        assert!(existing(Path::new("old-kingdm"), &folders).unwrap_err().contains("did you mean old-kingdom?"));
        assert!(existing(&maps.join("old-kindom"), &[]).unwrap_err().contains("did you mean old-kingdom?"));
        assert_eq!(new(Path::new("isles"), &folders), maps.join("isles"));
        assert_eq!(new(Path::new("./some/isles"), &folders), Path::new("./some/isles"));
        std::fs::remove_dir_all(&maps).unwrap();
    }
}
