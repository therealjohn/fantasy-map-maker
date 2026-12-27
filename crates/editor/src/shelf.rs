//! Little pictures of maps for the Maps menu. They are drawn on another thread, and kept for next time.

use eframe::egui::*;
use map_core::file::MapFile;
use map_render::{Gpu, export, library::Library, textures};
use std::{collections::{HashMap, hash_map::DefaultHasher}, hash::{Hash, Hasher}, path::{Path, PathBuf}, sync::mpsc, time::SystemTime};

const WIDTH: u32 = 168;

type Drawn = (PathBuf, SystemTime, Option<ColorImage>);

pub struct Item {
    pub folder: PathBuf,
    pub changed: SystemTime,
    pub picture: Option<TextureHandle>,
}

#[derive(Default)]
pub struct Shelf {
    pub items: Vec<Item>,
    pictures: HashMap<PathBuf, (SystemTime, Option<TextureHandle>)>,
    coming: Option<mpsc::Receiver<Drawn>>,
}

fn kept_at(folder: &Path, changed: SystemTime) -> PathBuf {
    let mut h = DefaultHasher::new();
    (std::path::absolute(folder).unwrap_or(folder.into()), changed, WIDTH).hash(&mut h);
    std::env::temp_dir().join("fantasy-map-maker").join(format!("{:016x}.png", h.finish()))
}

fn to_image(size: [usize; 2], rgb: &[u8]) -> ColorImage {
    ColorImage::from_rgb(size, rgb)
}

fn draw(gpu: &mut Option<Gpu>, folder: &Path, changed: SystemTime) -> Option<ColorImage> {
    let file = kept_at(folder, changed);
    if let Ok(t) = textures::read_any_size(&file) {
        return Some(ColorImage::from_rgba_unmultiplied([t.width as usize, t.height as usize], &t.rgba));
    }
    let (map, _) = MapFile::open(folder).ok()?;
    if gpu.is_none() {
        *gpu = Some(Gpu::headless(&[]).ok()?);
    }
    let gpu = gpu.as_ref()?;
    gpu.load_map(&Library::for_map(folder), &map);
    let s = export::Settings { region: map.area(), width: WIDTH, ..Default::default() };
    let rgb = export::picture(gpu, &map, &s).ok()?;
    if std::fs::create_dir_all(file.parent()?).is_ok() {
        let _ = export::save_png(&file, WIDTH, s.height(), &rgb);
    }
    Some(to_image([WIDTH as usize, s.height() as usize], &rgb))
}

impl Shelf {
    /// Looks at the folder again. Call when the menu opens.
    pub fn refresh(&mut self, ctx: &Context, parent: &Path) {
        let changed = |p: &Path| std::fs::metadata(p.join("commands.jsonl")).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        self.items = MapFile::list(parent).into_iter().map(|folder| Item { changed: changed(&folder), folder, picture: None }).collect();
        self.items.sort_by_key(|i| std::cmp::Reverse(i.changed));
        let wanted: Vec<_> = self.items.iter().filter(|i| self.pictures.get(&i.folder).is_none_or(|p| p.0 != i.changed)).map(|i| (i.folder.clone(), i.changed)).collect();
        if wanted.is_empty() || self.coming.is_some() {
            return;
        }
        let (send, receive) = mpsc::channel();
        let ctx = ctx.clone();
        self.coming = Some(receive);
        std::thread::spawn(move || {
            let mut gpu = None;
            for (folder, changed) in wanted {
                let picture = draw(&mut gpu, &folder, changed);
                if send.send((folder, changed, picture)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
    }

    /// Puts finished pictures with their maps.
    pub fn update(&mut self, ctx: &Context) {
        if let Some(r) = &self.coming {
            loop {
                match r.try_recv() {
                    Ok((folder, changed, image)) => {
                        let picture = image.map(|i| ctx.load_texture(folder.to_string_lossy(), i, TextureOptions::LINEAR));
                        self.pictures.insert(folder, (changed, picture));
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.coming = None;
                        break;
                    }
                }
            }
        }
        for i in &mut self.items {
            i.picture = self.pictures.get(&i.folder).and_then(|p| p.1.clone());
        }
    }
}

pub fn ago(t: SystemTime) -> String {
    let count = |n: u64, what: &str| format!("Changed {n} {what}{} ago", if n == 1 { "" } else { "s" });
    match t.elapsed().map_or(0, |d| d.as_secs()) {
        0..60 => "Changed just now".into(),
        s @ 60..3600 => count(s / 60, "minute"),
        s @ 3600..86400 => count(s / 3600, "hour"),
        s => count(s / 86400, "day"),
    }
}
