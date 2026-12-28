//! Command line for people, scripts and AI agents. Uses the same core and renderer as the editor.

#![recursion_limit = "256"] // the guide in schema.rs is one big json!

mod bench;
mod find;
mod guides;
mod look;
pub mod mcp;
mod region;
mod say;
mod schema;

use clap::{Parser, Subcommand};
use map_core::{Coast, Command, LandOp, Layer, Map, StepInfo, demo, file::{self, MapFile, SaveError}, intent::{self, Request}, names::{Named, Names}, nature::{self, Nature}, objects::{Id, Kind}, together};
use map_render::{Gpu, Show, check, export, gamedata, library::Library, textures};
use serde_json::{Value, json};
use std::{io::{IsTerminal, Read}, path::{Path, PathBuf}, sync::atomic::Ordering::Relaxed, time::{Instant, UNIX_EPOCH}};

#[derive(Parser)]
#[command(name = "mapmaker", bin_name = "mapmaker", version, about = "Build, view and export fantasy maps")]
#[command(help_template = "{about}\n\nUsage: mapmaker <COMMAND> [MAP]\n\n{before-help}Options\n{options}\n\nMAP is a map's name or its folder. mapmaker <COMMAND> --help tells more about one of them.\n", before_help = say::COMMANDS)]
struct Cli {
    /// Print results as JSON, which is also what happens when they are piped
    #[arg(long, global = true)]
    json: bool,
    /// Print results for people, even when they are piped
    #[arg(long, global = true, conflicts_with = "json")]
    text: bool,
    #[command(subcommand)]
    command: Option<Do>,
}

/// Width and height in map units.
type MapSize = [f32; 2];

#[derive(Subcommand)]
enum Do {
    /// Make a whole world: land, mountains, forests, rivers, towns and names. Creates the map if there is none.
    Generate {
        map: PathBuf,
        /// The same seed always makes the same world. Left out, a surprise.
        #[arg(long)]
        seed: Option<u32>,
        /// The most towns
        #[arg(long, default_value_t = 9)]
        towns: u32,
        /// Leave out names and labels
        #[arg(long)]
        no_names: bool,
        /// Shape of a new map: landscape, square, portrait, wide, tall, world, 16:9, or map units such as 8192x4096
        #[arg(long, default_value = "landscape", value_parser = map_core::read_size)]
        size: MapSize,
        /// Work on a map that has other things on it. All its land is replaced; the rest is kept.
        #[arg(long)]
        over: bool,
    },
    /// List your maps
    Maps {
        /// Look in this folder instead of the usual ones
        folder: Option<PathBuf>,
    },
    /// Open a map in the editor
    Open { map: PathBuf },
    /// Make up names
    Names {
        /// kingdom, town, mountains, forest, river or sea
        #[arg(default_value = "town", value_parser = named)]
        kind: Named,
        #[arg(long, default_value_t = 10)]
        count: usize,
        /// The same seed always gives the same names
        #[arg(long)]
        seed: Option<u64>,
    },
    /// Create an empty map folder
    New {
        map: PathBuf,
        /// landscape, square, portrait, wide, tall, world, a shape such as 16:9, or map units such as 8192x4096. Can't be changed later.
        #[arg(long, default_value = "landscape", value_parser = map_core::read_size)]
        size: MapSize,
    },
    /// Create a sample map folder with a continent and biomes
    Demo {
        map: PathBuf,
        #[arg(long, default_value_t = 7)]
        seed: u64,
        /// Add random brush strokes until the map has this many commands
        #[arg(long)]
        strokes: Option<usize>,
        /// Also scatter this many stamps
        #[arg(long, default_value_t = 0)]
        stamps: usize,
    },
    /// Add commands from a JSON file, or from standard input with "-". All are applied, or none.
    Apply {
        map: PathBuf,
        file: PathBuf,
        /// Check the commands without saving
        #[arg(long)]
        dry_run: bool,
        /// A name for this step in the history
        #[arg(long, default_value = "")]
        label: String,
        /// Who is making the change. Agents should give their name.
        #[arg(long, default_value = "")]
        by: String,
        /// The version you last saw, from inspect or the last apply. Refuses to touch what others changed since.
        #[arg(long)]
        base: Option<String>,
    },
    /// Try ideas on a separate copy of a map, then add them to it or put them aside
    Draft {
        map: PathBuf,
        #[command(subcommand)]
        action: Option<Drafts>,
    },
    /// Look for likely mistakes, such as towns in the sea, overlapping labels and missing pictures
    Check { map: PathBuf },
    /// Let chat apps and agents use these tools, through the Model Context Protocol on standard input and output
    Mcp {
        /// The folder your maps are in. Nothing outside it can be changed.
        #[arg(long, default_value = "maps")]
        maps: PathBuf,
    },
    /// List the steps so far, newest first, or go back or forward to one of them
    History {
        map: PathBuf,
        #[arg(long, default_value_t = 30)]
        limit: usize,
        /// Undo or redo until this many steps are done
        #[arg(long, value_name = "STEP")]
        goto: Option<usize>,
    },
    /// Keep named copies of a map to return to
    Versions {
        map: PathBuf,
        #[command(subcommand)]
        action: Option<Versions>,
    },
    /// Undo the most recent steps, or only one from the middle
    Undo {
        map: PathBuf,
        #[arg(default_value_t = 1)]
        count: usize,
        /// Take out just this step, as numbered by history, and keep the later ones
        #[arg(long, conflicts_with = "count")]
        step: Option<usize>,
    },
    /// Redo steps that were undone
    Redo {
        map: PathBuf,
        #[arg(default_value_t = 1)]
        count: usize,
    },
    /// Show, hide or fade a layer
    Layer {
        map: PathBuf,
        /// land, water, or the id or name of a paint layer
        layer: String,
        #[arg(long)]
        visible: Option<bool>,
        /// 0 to 1
        #[arg(long)]
        opacity: Option<f32>,
    },
    /// Set the color underneath all layers, such as "#d8c8a0"
    BaseColor {
        map: PathBuf,
        #[arg(value_parser = color)]
        color: Color,
    },
    /// Set the texture a whole layer is made of
    Ground {
        map: PathBuf,
        /// land or water
        layer: Layer,
        texture: String,
        /// Map units covered by one repeat of the texture
        #[arg(long)]
        texture_size: Option<f32>,
        /// Mix the texture so it doesn't look tiled. On for water and the starter grounds unless you say false
        #[arg(long, value_name = "true or false")]
        hide_repeats: Option<bool>,
    },
    /// Cover the whole map with land, or remove all of it
    LandAll {
        map: PathBuf,
        #[arg(value_parser = land_op)]
        op: LandOp,
    },
    /// Change the coastline. With no options, lists the settings and the ready-made styles.
    Coast {
        map: PathBuf,
        /// Start from a ready-made or saved style
        #[arg(long)]
        style: Option<String>,
        /// Change one setting, such as --set shallows=250 or --set outline_color=[0.1,0.1,0.1]
        #[arg(long = "set", value_name = "NAME=VALUE")]
        set: Vec<String>,
        /// Save the result as a style that every map can use
        #[arg(long)]
        save_as: Option<String>,
    },
    /// List, search, add or link textures. The library is shared by every map in the same folder.
    Textures {
        /// The folder your maps are in
        #[arg(long, default_value = "maps")]
        maps: PathBuf,
        #[command(subcommand)]
        action: Textures,
    },
    /// List every command that `apply` accepts, with examples
    Schema {
        /// Only this command, such as scatter
        name: Option<String>,
    },
    /// Describe a map, or answer a question about part of it
    #[command(alias = "info")]
    Inspect {
        map: PathBuf,
        #[command(flatten)]
        ask: look::Ask,
    },
    /// Draw the map, or part of it, to a PNG
    View {
        map: PathBuf,
        /// Where to save it. Left out, it goes with the map's exports and opens.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Width in pixels
        #[arg(long, default_value_t = 1600)]
        size: u32,
        /// Part of the map: x,y,width,height in map units or percentages, or the name of a place or object
        #[arg(long)]
        region: Option<String>,
        /// Draw lines with map coordinates on top, to help place things
        #[arg(long)]
        guides: bool,
        /// Write the ids of objects and groups on top
        #[arg(long)]
        ids: bool,
        /// Outline the named places
        #[arg(long)]
        places: bool,
        /// Show the map as it was after this many steps
        #[arg(long)]
        step: Option<usize>,
        /// Show only what a filter shows, such as "labels only", or one saved in the editor
        #[arg(long, value_name = "FILTER")]
        show: Option<String>,
        /// Leave something out: land, water, stamps, lines, shapes, text, notes or grid. Can be repeated.
        #[arg(long)]
        hide: Vec<String>,
    },
    /// Export the map as a PNG, JPEG or WebP image, chosen by the file name
    Export {
        map: PathBuf,
        /// Where to save it. Left out, it goes with the map's exports, as a PNG.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Open the picture afterwards
        #[arg(long)]
        open: bool,
        /// 1k, 2k, 4k, 6k, 8k, 16k, or a width in pixels
        #[arg(long, default_value = "4k", value_parser = size)]
        size: u32,
        /// Only part of the map: x,y,width,height in map units or percentages, or the name of a place or object
        #[arg(long)]
        region: Option<String>,
        /// For JPEG and WebP, 1 to 100
        #[arg(long, default_value_t = 90)]
        quality: u8,
        /// Leave out the base color, so hidden layers are see-through
        #[arg(long)]
        transparent: bool,
        /// Show only what a filter shows, such as "labels only", or one saved in the editor
        #[arg(long, value_name = "FILTER")]
        show: Option<String>,
        /// Leave something out: land, water, stamps, lines, shapes, text or grid. Can be repeated.
        #[arg(long)]
        hide: Vec<String>,
        /// Include notes, which are normally left out
        #[arg(long)]
        notes: bool,
        /// Write one see-through image per layer, such as map-land.png and map-objects.png
        #[arg(long)]
        layers: bool,
        #[arg(long, default_value_t = 2048)]
        tile: u32,
    },
    /// Save what a game needs to rebuild the map: masks of the land and each texture, and map.json
    Gamedata {
        map: PathBuf,
        /// A new folder, or one with earlier game data to replace
        #[arg(long)]
        out: PathBuf,
        /// Width of the masks: 1k, 2k, 4k, 8k or pixels
        #[arg(long, default_value = "2k", value_parser = size)]
        size: u32,
        #[arg(long)]
        notes: bool,
        /// Don't copy the pictures of stamps and textures
        #[arg(long)]
        no_images: bool,
    },
    /// Compare two PNGs of the same size
    Compare { a: PathBuf, b: PathBuf },
    /// Measure drawing speed on this computer. Fails if a target is missed.
    Bench,
}

#[derive(Subcommand)]
enum Versions {
    /// Keep a copy of the map as it is now
    Save { name: String },
    /// Return to a version. The map as it is now is kept as a version too.
    Restore { name: String },
}

fn versions_command(dir: &Path, action: Option<Versions>) -> Result<Value, String> {
    let (map, mut saved) = open(dir)?;
    let done = match action {
        None => json!(null),
        Some(Versions::Save { name }) => {
            file::save_version(dir, &name, &map).map_err(|e| e.to_string())?;
            json!({ "saved": name })
        }
        Some(Versions::Restore { name }) => {
            let kept = file::restore_version(dir, &name, &map, &mut saved)?;
            json!({ "restored": name, "previous_kept_as": kept })
        }
    };
    let names: Vec<_> = file::versions(dir).into_iter().map(|v| v.0).collect();
    Ok(json!({ "done": done, "versions": names }))
}

#[derive(Subcommand)]
enum Drafts {
    /// Start a draft from the map as it is now
    New {
        name: String,
        #[arg(long, default_value = "")]
        by: String,
    },
    /// Draw the map and the draft side by side
    Compare {
        name: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        region: Option<String>,
        /// Width of each picture in pixels
        #[arg(long, default_value_t = 1200)]
        size: u32,
    },
    /// Add a draft's changes to the map, each still its own step
    Accept { name: String },
    /// Put a draft aside. Its files are kept in drafts/.put-away.
    Discard { name: String },
}

fn draft_command(dir: &Path, action: Option<Drafts>) -> Result<Value, String> {
    let done = match action {
        None => Value::Null,
        Some(Drafts::New { name, by }) => {
            let d = together::new_draft(dir, &name, &by)?;
            json!({ "started": d.name, "edit_this_map": d.folder })
        }
        Some(Drafts::Compare { name, out, region: area, size }) => {
            let draft = together::find_draft(dir, &name)?;
            let ((now, _), (changed, _)) = (open(dir)?, open(&draft.folder)?);
            let area = area.map(|a| region::read(&changed, &a)).transpose()?.unwrap_or(changed.area());
            let s = export::Settings { region: area, width: size, ..Default::default() };
            if !(64..=4096).contains(&size) || s.height() > 4096 {
                return Err("each picture can be 64 to 4096 pixels wide".into());
            }
            let gpu = Gpu::headless(&[])?;
            let lib = Library::for_map(dir);
            let mut both = vec![];
            for map in [&now, &changed] {
                gpu.load_map(&lib, map);
                both.push(export::picture(&gpu, map, &s)?);
            }
            // A white line between them.
            const GAP: usize = 12;
            let row = size as usize * 3;
            let picture: Vec<u8> = both[0].chunks(row).zip(both[1].chunks(row)).flat_map(|(a, b)| [a, &[255; GAP * 3], b].concat()).collect();
            export::save_png(&out, size * 2 + GAP as u32, s.height(), &picture)?;
            json!({ "saved": out, "left": "the map", "right": "the draft" })
        }
        Some(Drafts::Accept { name }) => {
            let draft = together::find_draft(dir, &name)?;
            let (map, mut file) = open(dir)?;
            let joined = together::with_draft(&map, &draft)?;
            save(&joined, &mut file)?;
            together::put_away(&draft).map_err(|e| e.to_string())?;
            json!({ "accepted": draft.name, "steps_added": joined.step_count() - map.step_count(), "version": joined.version() })
        }
        Some(Drafts::Discard { name }) => {
            let draft = together::find_draft(dir, &name)?;
            together::put_away(&draft).map_err(|e| e.to_string())?;
            json!({ "put_aside": draft.name })
        }
    };
    let list: Vec<_> = together::drafts(dir).into_iter().map(|d| {
        let steps = open(&d.folder).map_or(0, |m| m.0.step_count().saturating_sub(d.base));
        json!({ "name": d.name, "by": d.by, "steps": steps, "folder": d.folder })
    }).collect();
    Ok(json!({ "done": done, "drafts": list }))
}

/// Applies requests as one step. If someone else saves at the same moment, tries again on top of that.
fn apply(dir: &Path, requests: &[Request], info: StepInfo, base: Option<&str>, dry_run: bool) -> Result<Value, String> {
    for _ in 0..5 {
        let (mut map, mut file) = open(dir)?;
        let commands = intent::expand(&map, requests.to_vec())?;
        check_textures(dir, &commands)?;
        if let Some(seen) = base {
            map.check_seen(seen, &commands, &info.by)?;
        }
        let made: Vec<(Id, String)> = commands.iter().filter_map(|c| if let Command::Add { objects } = c { Some(objects) } else { None }).flatten()
            .filter(|o| o.group == 0).map(|o| (o.id, o.title())).collect();
        let n = commands.len();
        map.apply_step(commands, info.clone())?;
        if !dry_run {
            check_running(dir)?;
            match file.save(&map) {
                Err(SaveError::ChangedElsewhere) => continue,
                other => other.map_err(|e| format!("not saved: {e}"))?,
            }
        }
        let made: Vec<_> = made.iter().take(50).map(|(id, name)| json!({ "id": id, "name": name })).collect();
        return Ok(json!({ "applied": n, "dry_run": dry_run, "step": map.step_count(), "version": map.version(), "new_objects": made }));
    }
    Err("not saved: the map keeps changing. Wait a moment and try again.".into())
}

fn check_running(dir: &Path) -> Result<(), String> {
    if together::is_paused(dir) {
        return Err("the person using the editor has paused outside changes to this map. Wait for them to resume, or work in a draft.".into());
    }
    Ok(())
}

#[derive(Subcommand)]
enum Textures {
    /// List textures, or only those matching every word
    List {
        search: Vec<String>,
        /// Also check each one for visible seams. Slower the first time.
        #[arg(long)]
        check: bool,
    },
    /// Copy images, or folders of them, into the library
    Add {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Give one image this name, to stand in for a picture that inspect lists in missing_images
        #[arg(long = "as", value_name = "NAME")]
        name: Option<String>,
    },
    /// Use a folder, such as a game's art folder, without copying it
    Link { folder: PathBuf },
    /// Stop using a linked folder. Its files are left alone.
    Unlink { name: String },
}

fn textures_command(maps: &Path, action: Textures) -> Result<Value, String> {
    let lib = Library::open(&maps.join(map_render::library::FOLDER), None);
    match action {
        Textures::List { search, check } => {
            let found: Vec<_> = lib.search(&search.join(" ")).collect();
            let list: Vec<_> = found.iter().map(|e| {
                let mut v = json!({ "name": e.name, "kind": e.kind, "pack": e.pack, "favorite": lib.saved.favorites.contains(&e.name) });
                if check {
                    match lib.thumbnail(e) {
                        Ok(t) => v["shows_seam"] = json!(t.seam),
                        Err(e) => v["problem"] = json!(e),
                    }
                }
                v
            }).collect();
            Ok(json!({ "count": list.len(), "textures": list, "links": lib.saved.links, "problems": lib.problems }))
        }
        Textures::Add { files, name: Some(name) } => {
            let [file] = &files[..] else { return Err("give one image when using --as".into()) };
            lib.copy_as(file, &name)?;
            Ok(json!({ "added": [name] }))
        }
        Textures::Add { files, name: None } => {
            let added = lib.copy_in(&files);
            if added.names.is_empty() {
                return Err(format!("nothing was added: {}", added.problems.join("; ")));
            }
            let lib = lib.refreshed();
            let seams: Vec<_> = added.names.iter().filter(|n| lib.get(n).is_some_and(|e| lib.thumbnail(e).is_ok_and(|t| t.seam))).collect();
            Ok(json!({ "added": added.names, "problems": added.problems, "show_seams_when_repeated": seams }))
        }
        Textures::Link { folder } => {
            let link = lib.link(&folder)?;
            let count = lib.refreshed().entries.iter().filter(|e| e.name.starts_with(&format!("{}/", link.name))).count();
            Ok(json!({ "linked": link, "textures": count }))
        }
        Textures::Unlink { name } => lib.unlink(&name).map(|_| json!({ "unlinked": name })),
    }
}

/// Fails if a command names a texture that doesn't exist, with suggestions.
fn check_textures(dir: &Path, commands: &[Command]) -> Result<(), String> {
    let lib = Library::for_map(dir);
    let mut names: Vec<&str> = commands.iter().filter_map(Command::texture).collect();
    for c in commands {
        if let Command::Add { objects } | Command::Replace { objects } = c {
            names.extend(objects.iter().flat_map(|o| <[_; 2]>::from(o.images())).flatten());
        }
        if let Command::LabelStyle { style, .. } = c {
            names.extend(style.plate.iter().map(|p| p.image.as_str()));
        }
    }
    names.sort_unstable();
    names.dedup();
    for name in names {
        if lib.get(name).is_none() {
            let similar = lib.similar(name);
            let hint = if similar.is_empty() { "see: mapmaker textures list".into() } else { format!("did you mean {}?", similar.join(", ")) };
            return Err(format!("there is no image called \"{name}\"; {hint}"));
        }
    }
    Ok(())
}

fn change_coast(dir: &Path, style: Option<String>, set: &[String], save_as: Option<String>) -> Result<Value, String> {
    let (mut map, mut file) = open(dir)?;
    let lib = Library::for_map(dir);
    let mut styles: Vec<(String, Coast)> = Coast::presets().into_iter().map(|(n, c)| (n.to_owned(), c)).collect();
    styles.extend(lib.saved.coasts.clone());
    let names: Vec<_> = styles.iter().map(|(n, _)| n.clone()).collect();
    let mut coast = map.look().coast;
    if let Some(wanted) = &style {
        coast = styles.iter().find(|(n, _)| n.eq_ignore_ascii_case(wanted)).ok_or_else(|| format!("no coast style is called \"{wanted}\"; there are: {}", names.join(", ")))?.1;
    }
    let mut v = serde_json::to_value(coast).map_err(|e| e.to_string())?;
    for item in set {
        let (name, value) = item.split_once('=').ok_or_else(|| format!("\"{item}\" should look like name=value"))?;
        v[name.trim()] = serde_json::from_str(value).map_err(|_| format!("\"{value}\" isn't a number or a list such as [0.1,0.2,0.3]"))?;
    }
    coast = serde_json::from_value(v).map_err(|e| e.to_string())?;
    if style.is_some() || !set.is_empty() {
        map.apply(Command::Coast { coast })?;
        save(&map, &mut file)?;
    }
    if let Some(name) = &save_as {
        lib.update(|s| s.coasts.insert(name.clone(), coast))?;
    }
    Ok(json!({ "coast": coast, "styles": names, "saved_as": save_as }))
}

#[derive(Clone, Copy)]
struct Color([u8; 3]);

fn color(s: &str) -> Result<Color, String> {
    let hex = s.trim_start_matches('#');
    let n = u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6).ok_or("use a color such as #d8c8a0")?;
    Ok(Color([(n >> 16) as u8, (n >> 8) as u8, n as u8]))
}

/// A layer by its name, or the id of a paint layer.
fn find_layer(map: &Map, s: &str) -> Result<Layer, String> {
    let extra = map.look().extra;
    let named = extra.iter().find(|l| l.name.eq_ignore_ascii_case(s)).map(|l| Layer::Extra(l.id));
    named.or_else(|| s.parse().ok()).ok_or_else(|| {
        let names: Vec<_> = ["land", "water"].into_iter().chain(extra.iter().map(|l| l.name.as_str())).collect();
        format!("there is no layer called \"{s}\"; there are: {}", names.join(", "))
    })
}

fn land_op(s: &str) -> Result<LandOp, String> {
    match s {
        "add" => Ok(LandOp::Add),
        "remove" => Ok(LandOp::Subtract),
        _ => Err("use add or remove".into()),
    }
}

fn size(s: &str) -> Result<u32, String> {
    let s = s.to_lowercase();
    let n = match s.strip_suffix('k') {
        Some(k) => k.parse::<u32>().ok().and_then(|k| k.checked_mul(1024)),
        None => s.parse().ok(),
    };
    n.filter(|n| (64..=65536).contains(n)).ok_or_else(|| "use 1k, 2k, 4k, 6k, 8k, 16k, or 64 to 65536 pixels".into())
}

/// What to draw: everything, or what a filter shows, without what is hidden.
fn shown(dir: &Path, filter: Option<&str>, names: &[String], notes: bool) -> Result<Show, String> {
    let mut show = filter.map_or(Ok(Show::ALL), |f| Library::for_map(dir).filter(f))?;
    show.notes &= notes;
    for n in names {
        *(match n.as_str() {
            "land" => &mut show.land,
            "water" => &mut show.water,
            "stamps" => &mut show.stamps,
            "lines" => &mut show.lines,
            "shapes" => &mut show.shapes,
            "text" => &mut show.text,
            "notes" => &mut show.notes,
            "grid" => &mut show.grid,
            _ => return Err(format!("can't hide \"{n}\"; use land, water, stamps, lines, shapes, text, notes or grid")),
        }) = false;
    }
    Ok(show)
}

fn open(dir: &Path) -> Result<(Map, MapFile), String> {
    MapFile::open(dir).map_err(|e| format!("could not open the map at {}: {e}", dir.display()))
}

fn save(map: &Map, file: &mut MapFile) -> Result<(), String> {
    check_running(file.folder())?;
    file.save(map).map_err(|e| format!("not saved: {e}. Run the command again to use the latest version."))
}

fn create(map: &Map, dir: &Path) -> Result<(), String> {
    MapFile::create(dir, map).map(|_| ()).map_err(|e| format!("could not create a map at {}: {e}", dir.display()))
}

/// Opens the graphics card with everything this map needs, and returns any problems with its images.
fn gpu_for(dir: &Path, map: &Map) -> Result<(Gpu, Vec<String>), String> {
    let gpu = Gpu::headless(&[])?;
    let problems = gpu.load_map(&Library::for_map(dir), map);
    Ok((gpu, problems))
}

fn read_requests(file: &Path, size: [f32; 2]) -> Result<Vec<Request>, String> {
    let mut text = String::new();
    if file == Path::new("-") {
        std::io::stdin().read_to_string(&mut text).map_err(|e| e.to_string())?;
    } else {
        text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Request::read_all(&text, size)
}

fn compare(a: &Path, b: &Path) -> Result<serde_json::Value, String> {
    let (a, b) = (textures::read_any_size(a)?, textures::read_any_size(b)?);
    if (a.width, a.height) != (b.width, b.height) {
        return Err(format!("sizes differ: {}x{} and {}x{}", a.width, a.height, b.width, b.height));
    }
    let (mut worst, mut worst_at, mut sum, mut over) = (0, 0, 0u64, [0u64; 3]);
    for (i, (p, q)) in a.rgba.as_chunks::<4>().0.iter().zip(b.rgba.as_chunks::<4>().0).enumerate() {
        let d = p.iter().zip(q).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        if d > worst {
            (worst, worst_at) = (d, i);
        }
        sum += d as u64;
        for (n, limit) in over.iter_mut().zip([0, 2, 8]) {
            *n += (d > limit) as u64;
        }
    }
    let n = (a.width as u64 * a.height as u64) as f64;
    Ok(json!({
        "pixels": n, "worst_difference": worst,
        "worst_at": [worst_at as u32 % a.width, worst_at as u32 / a.width],
        "mean_difference": sum as f64 / n,
        "pixels_differing": over[0], "by_more_than_2": over[1], "by_more_than_8": over[2],
    }))
}

impl Do {
    /// Its name, and the map it is about.
    fn about(&mut self) -> (&'static str, Option<&mut PathBuf>) {
        match self {
            Do::Generate { map, .. } => ("generate", Some(map)),
            Do::New { map, .. } => ("new", Some(map)),
            Do::Demo { map, .. } => ("demo", Some(map)),
            Do::Apply { map, .. } => ("apply", Some(map)),
            Do::Draft { map, .. } => ("draft", Some(map)),
            Do::Check { map } => ("check", Some(map)),
            Do::History { map, .. } => ("history", Some(map)),
            Do::Versions { map, .. } => ("versions", Some(map)),
            Do::Undo { map, .. } => ("undo", Some(map)),
            Do::Redo { map, .. } => ("redo", Some(map)),
            Do::Layer { map, .. } => ("layer", Some(map)),
            Do::BaseColor { map, .. } => ("base-color", Some(map)),
            Do::Ground { map, .. } => ("ground", Some(map)),
            Do::LandAll { map, .. } => ("land-all", Some(map)),
            Do::Coast { map, .. } => ("coast", Some(map)),
            Do::Inspect { map, .. } => ("inspect", Some(map)),
            Do::View { map, .. } => ("view", Some(map)),
            Do::Export { map, .. } => ("export", Some(map)),
            Do::Gamedata { map, .. } => ("gamedata", Some(map)),
            Do::Open { map } => ("open", Some(map)),
            Do::Maps { .. } => ("maps", None),
            Do::Names { .. } => ("names", None),
            Do::Mcp { .. } => ("mcp", None),
            Do::Textures { .. } => ("textures", None),
            Do::Schema { name } => (if name.is_some() { "command" } else { "schema" }, None),
            Do::Compare { .. } => ("compare", None),
            Do::Bench => ("bench", None),
        }
    }
}

fn named(s: &str) -> Result<Named, String> {
    serde_json::from_value(json!(s.to_lowercase())).map_err(|_| "use kingdom, town, mountains, forest, river or sea".into())
}

/// A number nobody chose.
fn surprise() -> u32 {
    let now = std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    (now.as_nanos() / 1_000_003 % 100_000) as u32
}

/// Makes a world. A world made just before is replaced, so that people can try until they like one.
fn generate(dir: &Path, seed: u32, towns: u32, names: bool, size: MapSize, over: bool) -> Result<Value, String> {
    if !dir.join("map.json").is_file() {
        create(&Map::sized(&own_name(dir).split(['-', '_', ' ']).map(map_core::title).collect::<Vec<_>>().join(" "), size)?, dir)?;
    }
    let (mut map, mut file) = open(dir)?;
    let last = map.history().next_back().and_then(|(info, _)| nature::world_seed(&info.label));
    if last.is_some() {
        map.undo();
    }
    if map.step_count() > 0 && !over {
        return Err("this map already has things on it. Choose a new name, or add --over to replace its land and keep the rest.".into());
    }
    let nature = Nature { towns, names, ..Nature::world(seed) };
    let (commands, label) = nature::world(&map, seed, nature)?;
    check_textures(dir, &commands)?;
    map.apply_step(commands, StepInfo::now(&label, ""))?;
    save(&map, &mut file)?;
    let objects = &map.scene().objects;
    let called = |f: &dyn Fn(&map_core::objects::Object) -> bool| objects.values().filter(|o| f(o)).map(|o| o.name.clone()).collect::<Vec<_>>();
    let of = |image: &str| called(&|o| matches!(&o.kind, Kind::Group) && map.scene().members(o.id).any(|m| m.images().0.is_some_and(|i| i.starts_with(image))));
    let realm = objects.values().find_map(|o| if let Kind::Text(t) = &o.kind { (t.style == "Kingdom").then(|| t.text.clone()) } else { None });
    Ok(json!({
        "map": dir, "seed": seed, "replaced_seed": last, "version": map.version(), "realm": realm,
        "towns": called(&|o| matches!(&o.kind, Kind::Stamp(s) if o.group == 0 && ["castle", "town", "village"].contains(&s.image.as_str()))),
        "mountains": of("mountain"), "forests": of("pine"), "rivers": called(&|o| matches!(o.kind, Kind::Line(_))),
    }))
}

fn list_maps(folders: &[PathBuf]) -> Value {
    let mut maps: Vec<_> = folders.iter().flat_map(|f| MapFile::list(f)).filter_map(|p| {
        let (map, _) = MapFile::open(&p).ok()?;
        let changed = std::fs::metadata(p.join("commands.jsonl")).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs());
        let objects = map.scene().objects.values().filter(|o| o.kind != Kind::Group).count();
        Some((changed, json!({ "name": p.file_name()?.to_string_lossy(), "title": map.settings.name, "folder": p, "size": map.size(), "steps": map.step_count(), "objects": objects, "changed": changed })))
    }).collect();
    maps.sort_by_key(|m| std::cmp::Reverse(m.0));
    json!({ "maps": maps.into_iter().map(|m| m.1).collect::<Vec<_>>() })
}

/// Shows a finished picture in whatever program opens pictures.
fn show_picture(path: &Path) {
    if let Ok(path) = std::path::absolute(path) {
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
    }
}

/// A name in the map's exports folder that replaces nothing.
fn free_export(dir: &Path, name: &str, ending: &str) -> Result<PathBuf, String> {
    let to = dir.join("exports");
    std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    Ok((1..).map(|n| to.join(if n == 1 { format!("{name}.{ending}") } else { format!("{name}-{n}.{ending}") })).find(|p| !p.exists()).expect("numbers don't run out"))
}

fn own_name(dir: &Path) -> String {
    dir.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn run(command: Do) -> Result<serde_json::Value, String> {
    let start = Instant::now();
    match command {
        Do::Generate { map, seed, towns, no_names, size, over } => say::while_working("Making a world", |_| generate(&map, seed.unwrap_or_else(surprise), towns, !no_names, size, over)),
        Do::Maps { folder } => match folder {
            Some(f) if !f.is_dir() => Err(format!("there is no folder at {}", f.display())),
            Some(f) => Ok(list_maps(&[f])),
            None => Ok(list_maps(&find::usual())),
        },
        Do::Names { kind, count, seed } => {
            if count > 1000 {
                return Err("ask for up to 1000 names at once".into());
            }
            let mut names = Names::new(seed.unwrap_or_else(|| surprise() as u64));
            Ok(json!({ "kind": kind, "names": (0..count).map(|_| names.next(kind)).collect::<Vec<_>>() }))
        }
        Do::Open { map } => {
            open(&map)?;
            let editor = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("mapmaker-editor.exe");
            if !editor.is_file() {
                return Err(format!("the editor should be at {}, but isn't there", editor.display()));
            }
            let map = std::path::absolute(&map).map_err(|e| e.to_string())?;
            let quiet = std::process::Stdio::null;
            std::process::Command::new(editor).arg(&map).stdin(quiet()).stdout(quiet()).stderr(quiet()).spawn().map_err(|e| format!("the editor didn't start: {e}"))?;
            Ok(json!({ "opened": map }))
        }
        Do::New { map, size } => {
            let name = map.file_name().unwrap_or_default().to_string_lossy();
            create(&Map::sized(&name, size)?, &map)?;
            Ok(json!({ "created": map, "size": size }))
        }
        Do::Demo { map, seed, strokes, stamps } => {
            let mut m = strokes.map_or_else(|| demo::island("Northreach", seed), |n| demo::heavy(seed, n));
            if stamps > 0 {
                demo::add_stamps(&mut m, seed, stamps);
            }
            create(&m, &map)?;
            Ok(json!({ "created": map, "commands": m.commands().len() }))
        }
        Do::Apply { map, file, dry_run, label, by, base } => apply(&map, &read_requests(&file, open(&map)?.0.size())?, StepInfo::now(&label, &by), base.as_deref(), dry_run),
        Do::Draft { map, action } => draft_command(&map, action),
        Do::Check { map: dir } => {
            let (map, _) = open(&dir)?;
            let (gpu, problems) = gpu_for(&dir, &map)?;
            let found = check::check(&gpu, &map, problems);
            Ok(json!({ "looks_good": found.is_empty(), "problems": found }))
        }
        Do::Mcp { maps } => mcp::serve(&maps).map(|_| Value::Null),
        Do::History { map: dir, limit, goto } => {
            let (mut map, mut file) = open(&dir)?;
            if let Some(step) = goto {
                let most = map.step_count() + map.undone().len();
                if step > most {
                    return Err(format!("there are only {most} steps"));
                }
                while map.step_count() > step {
                    map.undo();
                }
                while map.step_count() < step {
                    map.redo();
                }
                save(&map, &mut file)?;
            }
            let steps: Vec<_> = map.history().enumerate().rev().take(limit)
                .map(|(i, (info, title))| json!({ "step": i + 1, "title": title, "by": info.by, "time": info.time, "commands": map.step(i).1.len() }))
                .collect();
            Ok(json!({ "step": map.step_count(), "can_redo": map.undone().len(), "steps": steps }))
        }
        Do::Versions { map: dir, action } => versions_command(&dir, action),
        Do::Undo { map: dir, count, step } => {
            let (mut map, mut file) = open(&dir)?;
            if let Some(step) = step {
                let index = step.checked_sub(1).ok_or("steps are numbered from 1")?;
                let titles: Vec<_> = map.history().nth(index).map(|(_, title)| title).into_iter().collect();
                map.undo_step(index)?;
                save(&map, &mut file)?;
                return Ok(json!({ "undone_step": step, "titles": titles, "steps": map.step_count(), "version": map.version() }));
            }
            let titles: Vec<_> = map.history().rev().take(count).map(|(_, title)| title).collect();
            let done = (0..count).take_while(|_| map.undo().is_some()).count();
            save(&map, &mut file)?;
            Ok(json!({ "undone": done, "titles": titles, "version": map.version(), "commands": map.commands().len(), "can_redo": map.undone().len() }))
        }
        Do::Redo { map: dir, count } => {
            let (mut map, mut file) = open(&dir)?;
            let done = (0..count).take_while(|_| map.redo().is_some()).count();
            let titles: Vec<_> = map.history().rev().take(done).map(|(_, title)| title).collect::<Vec<_>>().into_iter().rev().collect();
            save(&map, &mut file)?;
            Ok(json!({ "redone": done, "titles": titles, "version": map.version(), "commands": map.commands().len(), "can_redo": map.undone().len() }))
        }
        Do::Layer { map: dir, layer, visible, opacity } => {
            let (mut map, mut file) = open(&dir)?;
            let layer = find_layer(&map, &layer)?;
            let mut state = map.look().layer(layer);
            state.visible = visible.unwrap_or(state.visible);
            state.opacity = opacity.unwrap_or(state.opacity);
            map.apply(Command::Layer { layer, state })?;
            save(&map, &mut file)?;
            Ok(json!({ "layer": layer, "state": state }))
        }
        Do::BaseColor { map: dir, color } => {
            let (mut map, mut file) = open(&dir)?;
            map.apply(Command::BaseColor { color: color.0 })?;
            save(&map, &mut file)?;
            Ok(json!({ "base_color": color.0 }))
        }
        Do::Ground { map: dir, layer, texture, texture_size, hide_repeats } => {
            let (mut map, mut file) = open(&dir)?;
            let mut ground = map.look().ground(layer).clone();
            (ground.texture, ground.color) = (texture, None);
            ground.texture_size = texture_size.unwrap_or(ground.texture_size);
            ground.hide_repeats = hide_repeats.or(ground.hide_repeats);
            let c = Command::Ground { layer, ground: ground.clone() };
            check_textures(&dir, std::slice::from_ref(&c))?;
            map.apply(c)?;
            save(&map, &mut file)?;
            Ok(json!({ "layer": layer, "ground": ground }))
        }
        Do::LandAll { map: dir, op } => {
            let (mut map, mut file) = open(&dir)?;
            map.apply(Command::land_everywhere(op, map.size()))?;
            save(&map, &mut file)?;
            Ok(json!({ "land_everywhere": op, "commands": map.commands().len() }))
        }
        Do::Coast { map, style, set, save_as } => change_coast(&map, style, &set, save_as),
        Do::Textures { maps, action } => textures_command(&maps, action),
        Do::Schema { name: None } => Ok(schema::schema()),
        Do::Schema { name: Some(name) } => {
            let mut all = schema::schema();
            let every: Vec<Value> = ["requests", "commands"].iter().flat_map(|k| all[*k].as_array_mut().map(std::mem::take).unwrap_or_default()).collect();
            let names: Vec<String> = every.iter().map(|c| c["example"]["type"].as_str().unwrap_or_default().to_owned()).collect();
            let wanted = name.to_lowercase().replace('-', "_");
            names.iter().position(|n| *n == wanted).map(|i| every[i].clone()).ok_or_else(|| format!("there is no command called \"{name}\"; there are: {}", names.join(", ")))
        }
        Do::Inspect { map: dir, ask } => look::inspect(&open(&dir)?.0, &dir, &ask),
        Do::View { map: dir, out, size, region: area, guides, ids, places, step, show: filter, hide } => {
            let (mut map, _) = open(&dir)?;
            let show_it = out.is_none() && say::PEOPLE.load(Relaxed);
            let out = out.map_or_else(|| free_export(&dir, &format!("{}-view", own_name(&dir)), "png"), Ok)?;
            if let Some(step) = step {
                if step > map.step_count() {
                    return Err(format!("there are only {} steps", map.step_count()));
                }
                map.undo_many(map.step_count() - step);
            }
            let r = area.map(|a| region::read(&map, &a)).transpose()?.unwrap_or(map.area());
            let show = shown(&dir, filter.as_deref(), &hide, true)?;
            let s = export::Settings { region: r, width: size, show, ..Default::default() };
            let (ppu, height) = (s.ppu(), s.height());
            if !(16..=8192).contains(&size) || !(16..=8192).contains(&height) || ppu > 16.0 {
                return Err("that view is too large or too close; use export for big images".into());
            }
            let (rgb, problems) = say::while_working("Drawing", |_| -> Result<_, String> {
            let (gpu, problems) = gpu_for(&dir, &map)?;
            if ids || places {
                map = look::annotate(&map, r, 1.0 / ppu, ids, places)?;
            }
            let mut rgb = export::picture(&gpu, &map, &s)?;
            if guides {
                guides::draw(&mut rgb, size as usize, r, ppu);
            }
            Ok((rgb, problems))
            })?;
            export::save_png(&out, size, height, &rgb)?;
            if show_it {
                show_picture(&out);
            }
            Ok(json!({ "saved": out, "pixels": [size, height], "problems": problems, "seconds": start.elapsed().as_secs_f32() }))
        }
        Do::Export { map: dir, out, open: show_it, size, region: area, quality, transparent, show: filter, hide, notes, layers, tile } => {
            let (map, _) = open(&dir)?;
            let out = out.map_or_else(|| free_export(&dir, &own_name(&dir), "png"), Ok)?;
            export::Format::of(&out)?;
            let (gpu, problems) = gpu_for(&dir, &map)?;
            let s = export::Settings {
                region: area.map(|a| region::read(&map, &a)).transpose()?.unwrap_or(map.area()), width: size, format: export::Format::of(&out)?, quality, tile,
                transparent: transparent || layers, show: shown(&dir, filter.as_deref(), &hide, notes)?, only: None,
            };
            let files: Vec<_> = if layers { export::per_layer(&map, &s, &out) } else { vec![(s.clone(), out)] };
            for (s, path) in &files {
                let what = format!("Exporting {}", path.file_name().unwrap_or_default().to_string_lossy());
                say::while_working(&what, |p| export::export(&gpu, &map, s, path, p))?;
            }
            if show_it && let Some((_, first)) = files.first() {
                show_picture(first);
            }
            let bytes: u64 = files.iter().filter_map(|(_, p)| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
            let saved: Vec<_> = files.iter().map(|f| &f.1).collect();
            Ok(json!({ "saved": saved, "pixels": [size, s.height()], "problems": problems, "megabytes": bytes as f64 / 1_048_576.0, "seconds": start.elapsed().as_secs_f32() }))
        }
        Do::Gamedata { map: dir, out, size, notes, no_images } => {
            let (map, _) = open(&dir)?;
            let (gpu, _) = gpu_for(&dir, &map)?;
            let o = gamedata::Options { width: size, notes, images: !no_images };
            let missing = say::while_working("Saving game data", |p| gamedata::save(&gpu, &map, &Library::for_map(&dir), &o, &out, p))?;
            Ok(json!({ "saved": out, "read_first": "map.json", "missing_pictures": missing, "seconds": start.elapsed().as_secs_f32() }))
        }
        Do::Compare { a, b } => compare(&a, &b),
        Do::Bench => bench::run(&Gpu::headless(&textures::starters())?),
    }
}

pub fn main() {
    let cli = Cli::parse();
    let people = cli.text || (!cli.json && std::io::stdout().is_terminal());
    say::PEOPLE.store(people, Relaxed);
    let Some(mut command) = cli.command else {
        let maps = find::usual().iter().map(|f| MapFile::list(f).len()).sum();
        anstream::println!("{}", say::welcome(maps));
        return;
    };
    let makes = match &command {
        Do::New { .. } | Do::Demo { .. } => true,
        Do::Generate { map, .. } => find::existing(map, &find::usual()).is_err(),
        _ => false,
    };
    let (name, map) = command.about();
    let mut called = String::new();
    let found = match map {
        Some(map) => {
            called = map.to_string_lossy().into_owned();
            if makes { Ok(find::new(map, &find::usual())) } else { find::existing(map, &find::usual()) }.map(|p| *map = p)
        }
        None => Ok(()),
    };
    match found.and_then(|()| run(command)) {
        Ok(Value::Null) => {}
        Ok(v) if people => anstream::print!("{}", say::result(name, &called, &v)),
        Ok(v) => println!("{}", serde_json::to_string_pretty(&v).expect("results are plain JSON")),
        Err(e) => {
            say::error(&e);
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn the_overview_names_every_command() {
        let mut listed: Vec<&str> = say::COMMANDS.lines().filter_map(|l| l.strip_prefix("  ")?.split_whitespace().next()).collect();
        let cli = Cli::command();
        let mut real: Vec<&str> = cli.get_subcommands().map(|c| c.get_name()).collect();
        listed.sort_unstable();
        real.sort_unstable();
        assert_eq!(listed, real);
    }
}
