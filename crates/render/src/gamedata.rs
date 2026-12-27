//! Game data: what a game needs to rebuild the map. Masks say where the land and each ground
//! texture are, `map.json` lists everything placed on it, and the pictures it uses come along.
//!
//! The JSON sticks to plain objects, lists, numbers and text, because the readers built into some
//! engines can't handle more. Points are {"x", "y"} in map units, from the top left corner.

use crate::{Gpu, export::{self, Progress, Settings}, library::Library, textures::Tile};
use map_core::{Coast, Command, Fill, Layer, LayerState, Look, Map, PaintStyle, StepInfo, objects::{Holds, Id, Kind, Object}, geometry::Point};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet, HashMap}, fs, path::Path, sync::atomic::Ordering::Relaxed};

/// Raise this when a change would break an importer.
pub const VERSION: u32 = 1;
pub const FORMAT: &str = "fantasy-map-maker";
pub const LARGEST: u32 = 8192;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// Width of the masks and the ground picture, in pixels.
    pub width: u32,
    pub notes: bool,
    /// Copies the pictures of stamps and textures too.
    pub images: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { width: 2048, notes: false, images: true }
    }
}

/// Where one ground texture or plain color shows, 0 to 255.
pub struct Mask {
    pub layer: Layer,
    pub fill: Fill,
    pub pixels: Vec<u8>,
}

pub struct Masks {
    pub width: u32,
    pub height: u32,
    pub land: Vec<u8>,
    pub grounds: Vec<Mask>,
}

fn hex(c: [f32; 3]) -> String {
    let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Fills that differ only in size, angle or color settings share a mask.
fn key(f: &Fill) -> String {
    f.color.map_or_else(|| f.texture.clone(), hex)
}

/// The ground alone, with every fill swapped for a plain color. `color` is told which side of the coast it is on.
fn recolored(map: &Map, color: impl Fn(Layer, &Fill) -> [f32; 3]) -> Result<Map, String> {
    let plain = |layer, f: &Fill| Fill { color: Some(color(layer, f)), ..Fill::default() };
    let look = map.look();
    let bare = Coast { outline_width: 0.0, inner_shadow_strength: 0.0, shallows_strength: 0.0, ripple_count: 0, ..look.coast };
    let shown = LayerState { visible: true, opacity: 1.0 };
    let swap = |layer, s: &PaintStyle| PaintStyle { fill: if s.fill.is_empty() { s.fill.clone() } else { plain(layer, &s.fill) }, ..s.clone() };
    let mut commands = vec![
        Command::PaintLayers { layers: look.extra.clone() },
        Command::Coast { coast: bare },
        Command::Layer { layer: Layer::Land, state: shown },
        Command::Layer { layer: Layer::Water, state: shown },
        Command::Ground { layer: Layer::Land, ground: plain(Layer::Land, look.ground(Layer::Land)) },
        Command::Ground { layer: Layer::Water, ground: plain(Layer::Water, look.ground(Layer::Water)) },
    ];
    for c in map.commands() {
        match c {
            Command::Land { .. } | Command::LandShape { .. } => commands.push(c.clone()),
            _ if c.paint().is_some_and(|(l, _)| !look.has(l)) => {}
            Command::Paint { layer, style, stroke } => commands.push(Command::Paint { layer: *layer, style: swap(look.side(*layer), style), stroke: stroke.clone() }),
            Command::PaintShape { layer, style, shape } => commands.push(Command::PaintShape { layer: *layer, style: swap(look.side(*layer), style), shape: shape.clone() }),
            _ => {}
        }
    }
    let mut out = Map::new(&map.settings.name);
    out.settings = map.settings.clone();
    out.apply_step(commands, StepInfo::now("Masks", ""))?;
    Ok(out)
}

fn fills(map: &Map, look: &Look) -> Vec<(Layer, Fill)> {
    let mut seen = BTreeSet::new();
    let grounds = [Layer::Land, Layer::Water].map(|l| (l, look.ground(l)));
    grounds.into_iter().chain(map.commands().iter().filter_map(|c| c.paint()).filter(|(l, _)| look.has(*l) && look.layer(*l).visible | !matches!(l, Layer::Extra(_))).map(|(l, s)| (look.side(l), &s.fill)))
        .filter(|(l, f)| !f.is_empty() && seen.insert((*l == Layer::Water, key(f))))
        .map(|(l, f)| (l, f.clone())).collect()
}

/// Works out the masks. Those of the land add up to the land mask, and those of the water to the rest.
pub fn masks(gpu: &Gpu, map: &Map, width: u32, progress: &Progress) -> Result<Masks, String> {
    if !(64..=LARGEST).contains(&width) {
        return Err(format!("masks must be 64 to {LARGEST} pixels wide"));
    }
    let s = Settings { width, ..Settings::whole(map) };
    let light: Vec<u8> = (0..=255u8).map(|v| {
        let v = v as f32 / 255.0;
        let light = if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        (light * 255.0).round() as u8
    }).collect();
    // Three masks are drawn at once, as red, green and blue.
    let draw = |color: &dyn Fn(Layer, &Fill) -> [f32; 3]| -> Result<[Vec<u8>; 3], String> {
        let rgb = export::raster(gpu, &recolored(map, color)?, &s, progress)?;
        Ok([0, 1, 2].map(|i| rgb.iter().skip(i).step_by(3).map(|v| light[*v as usize]).collect()))
    };
    let [land, ..] = draw(&|layer, _| if layer == Layer::Land { [1.0; 3] } else { [0.0; 3] })?;
    let fills = fills(map, &map.look());
    let mut grounds = vec![];
    for (done, three) in fills.chunks(3).enumerate() {
        progress.done.store((900 * (done + 1) / (fills.len().div_ceil(3) + 1)) as u32, Relaxed);
        let drawn = draw(&|layer, f| [0, 1, 2].map(|i| three.get(i).is_some_and(|(l, g)| *l == layer && key(g) == key(f)) as u8 as f32))?;
        for ((layer, fill), pixels) in three.iter().zip(drawn) {
            // Painted over completely, or on a side of the coast that isn't there.
            if pixels.iter().any(|v| *v > 1) {
                grounds.push(Mask { layer: *layer, fill: fill.clone(), pixels });
            }
        }
    }
    Ok(Masks { width, height: s.height(), land, grounds })
}

fn save_gray(path: &Path, w: u32, h: u32, pixels: &[u8]) -> Result<(), String> {
    let file = fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    e.set_color(png::ColorType::Grayscale);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().and_then(|mut w| w.write_image_data(pixels)).map_err(|e| e.to_string())
}

fn save_picture(path: &Path, t: &Tile) -> Result<(), String> {
    fs::create_dir_all(path.parent().unwrap_or(path)).map_err(|e| e.to_string())?;
    image::save_buffer(path, &t.rgba, t.width, t.height, image::ExtendedColorType::Rgba8).map_err(|e| format!("{}: {e}", path.display()))
}

fn point(p: Point) -> Value {
    json!({ "x": p[0], "y": p[1] })
}

fn points(p: &[Point]) -> Value {
    p.iter().map(|p| point(*p)).collect()
}

/// A name that is safe as part of a file name.
fn plain_name(name: &str) -> String {
    name.trim_start_matches('#').to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect()
}

fn fill_values(f: &Fill) -> Value {
    json!({
        "texture": if f.color.is_some() { "" } else { f.texture.as_str() }, "color": f.color.map(hex).unwrap_or_default(),
        "texture_size": f.texture_size, "rotation": f.rotation, "offset": point(f.offset), "hide_repeats": f.hide_repeats,
        "hue": f.adjust.hue, "saturation": f.adjust.saturation, "brightness": f.adjust.brightness, "contrast": f.adjust.contrast,
    })
}

/// Everything placed on the map. `sizes` gives the width and height of the pictures, in pixels.
fn describe(map: &Map, notes: bool, sizes: &HashMap<String, [u32; 2]>) -> Value {
    let scene = map.scene();
    let rank: HashMap<Id, usize> = scene.layers.iter().enumerate().map(|(i, l)| (l.id, i)).collect();
    let mut shown: Vec<&Object> = scene.objects.values().map(|o| &**o).filter(|o| scene.state(o).0 && o.kind != Kind::Group).collect();
    let place = |o: &Object| (rank.get(&scene.layer_of(o)).copied().unwrap_or(0), o.depth(), o.id);
    shown.sort_by(|a, b| place(a).partial_cmp(&place(b)).unwrap_or(std::cmp::Ordering::Equal));
    let mut lists: BTreeMap<&str, Vec<Value>> = ["stamps", "lines", "shapes", "labels", "notes"].map(|k| (k, vec![])).into();
    for (order, o) in shown.into_iter().enumerate() {
        let (list, own) = match &o.kind {
            Kind::Stamp(s) => {
                let [w, h] = sizes.get(&s.image).copied().unwrap_or([1, 1]);
                ("stamps", json!({
                    "image": s.image, "at": point(s.at), "width": s.size * s.stretch * w as f32 / h.max(1) as f32, "height": s.size, "rotation": s.rotation,
                    "flip_x": s.flip_x, "flip_y": s.flip_y, "shadow": s.shadow, "blur": s.blur, "fade": s.fade, "blend": s.blend, "clip_to_land": s.clip_to_land,
                    "hue": s.adjust.hue, "saturation": s.adjust.saturation, "brightness": s.adjust.brightness, "contrast": s.adjust.contrast,
                }))
            }
            Kind::Line(l) => ("lines", json!({
                "points": points(&l.points), "path": points(&l.path()), "closed": l.closed, "style": l.style, "width": l.width,
                "start_width": l.width * l.taper[0], "end_width": l.width * l.taper[1], "fill": fill_values(&l.fill), "image": l.image,
                "outline_width": l.outline_width, "outline_color": hex(l.outline_color), "dash": l.dash, "gap": l.gap, "clip_to_land": l.clip_to_land,
            })),
            Kind::Shape(a) => ("shapes", json!({
                "outlines": a.paths().iter().map(|p| json!({ "points": points(p) })).collect::<Vec<_>>(), "fill": fill_values(&a.fill), "fill_opacity": a.fill_opacity,
                "outline_width": a.outline_width, "outline_color": hex(a.outline_color), "outline_style": a.outline_style, "clip_to_land": a.clip_to_land,
            })),
            Kind::Text(t) => {
                let s = scene.text_style(t);
                ("labels", json!({
                    "text": t.text, "at": point(t.middle()), "path": points(&t.path), "style": t.style, "rotation": t.rotation, "curve": t.curve,
                    "font": s.font, "bold": s.bold, "italic": s.italic, "size": s.size, "color": hex(s.color), "outline_width": s.outline_width, "outline_color": hex(s.outline_color),
                    "shadow": s.shadow, "spacing": s.spacing, "line_height": s.line_height, "align": s.align, "capitals": s.capitals, "small_capitals": s.small_capitals, "plate": s.plate.as_ref().map_or("", |p| p.image.as_str()),
                }))
            }
            Kind::Note(n) if notes => ("notes", json!({ "title": n.title, "body": n.body, "at": point(n.at), "color": hex(n.color), "icon": n.icon })),
            Kind::Note(_) | Kind::Group => continue,
        };
        let mut all = json!({
            "id": o.id, "name": o.name, "layer": scene.layer(scene.layer_of(o)).map_or("", |l| l.name.as_str()),
            "group": scene.objects.get(&o.group).map_or("", |g| g.name.as_str()), "group_id": o.group, "draw_order": order, "opacity": scene.state(o).1,
        });
        all.as_object_mut().expect("an object").extend(own.as_object().expect("an object").clone());
        lists.get_mut(list).expect("listed above").push(all);
    }
    let places: Vec<_> = scene.places.iter().map(|(name, p)| json!({ "name": name, "outline": points(p) })).collect();
    let grids: Vec<_> = scene.layers.iter().filter(|l| scene.layer_state(l).0).filter_map(|l| match &l.holds {
        Holds::Grid(g) => Some(json!({ "name": l.name, "shape": g.shape, "size": g.size, "offset": point(g.offset), "line_width": g.width, "color": hex(g.color) })),
        _ => None,
    }).collect();
    let mut out = json!({ "places": places, "grids": grids });
    out.as_object_mut().expect("an object").extend(lists.into_iter().map(|(k, v)| (k.to_owned(), Value::Array(v))));
    out
}

/// Whether game data can go in a folder without mixing it up with something else.
pub fn check_folder(folder: &Path) -> Result<(), String> {
    if !folder.exists() || fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?.next().is_none() {
        return Ok(());
    }
    let ours = fs::read_to_string(folder.join("map.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).is_some_and(|v| v["format"] == FORMAT);
    if ours { Ok(()) } else { Err(format!("{} already holds something else; choose a new or empty folder", folder.display())) }
}

/// Writes everything into a folder. `map.json` comes last, so it never names a file that isn't there.
/// Returns pictures that couldn't be found.
pub fn save(gpu: &Gpu, map: &Map, library: &Library, o: &Options, folder: &Path, progress: &Progress) -> Result<Vec<String>, String> {
    check_folder(folder)?;
    let m = masks(gpu, map, o.width, progress)?;
    // The ground as it looks, for games that only want a backdrop.
    let ground = Settings { width: o.width, show: crate::Show { land: true, water: true, ..crate::Show::NOTHING }, ..Settings::whole(map) };
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    export::export(gpu, map, &ground, &folder.join("ground.png"), progress)?;
    save_gray(&folder.join("land.png"), m.width, m.height, &m.land)?;
    let mut used = BTreeSet::new();
    let mut listed: Vec<Value> = vec![];
    for g in &m.grounds {
        let layer = if g.layer == Layer::Land { "land" } else { "water" };
        let base = format!("{layer}-{}", plain_name(&key(&g.fill)));
        let file = (1..).map(|n| if n == 1 { format!("{base}.png") } else { format!("{base}-{n}.png") }).find(|f| !used.contains(f)).expect("numbers don't run out");
        save_gray(&folder.join(&file), m.width, m.height, &g.pixels)?;
        used.insert(file.clone());
        let mut v = fill_values(&g.fill);
        v["layer"] = layer.into();
        v["mask"] = file.into();
        listed.push(v);
    }

    let scene = map.scene();
    let (stamps, mut textures) = scene.images();
    textures.extend(m.grounds.iter().filter(|g| g.fill.color.is_none()).map(|g| g.fill.texture.clone()));
    let (mut sizes, mut images, mut missing) = (HashMap::new(), vec![], vec![]);
    for (name, kind) in stamps.iter().map(|n| (n, "stamp")).chain(textures.difference(&stamps).map(|n| (n, "ground"))) {
        if progress.cancel.load(Relaxed) {
            return Err("cancelled".into());
        }
        let Some(tile) = library.get(name).and_then(|e| e.load().ok()) else {
            missing.push(name.clone());
            continue;
        };
        let file = if o.images { format!("images/{name}.png") } else { String::new() };
        if o.images {
            save_picture(&folder.join(&file), &tile)?;
        }
        sizes.insert(name.clone(), [tile.width, tile.height]);
        images.push(json!({ "name": name, "kind": kind, "file": file, "width": tile.width, "height": tile.height }));
    }

    let mut all = json!({
        "format": FORMAT, "version": VERSION, "name": map.settings.name, "map_version": map.version(), "width": map.size()[0], "height": map.size()[1],
        "mask_width": m.width, "mask_height": m.height, "ground": "ground.png", "land": "land.png", "grounds": listed, "images": images,
    });
    all.as_object_mut().expect("an object").extend(describe(map, o.notes, &sizes).as_object().expect("an object").clone());
    let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    let partial = folder.join("map.json.partial");
    fs::write(&partial, text).and_then(|_| fs::rename(&partial, folder.join("map.json"))).map_err(|e| format!("{}: {e}", folder.display()))?;
    progress.done.store(1000, Relaxed);
    Ok(missing)
}
