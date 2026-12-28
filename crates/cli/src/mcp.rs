//! A small server for the Model Context Protocol. Six broad tools, each built from the same
//! commands as the command line. On its own it takes one JSON message per line on standard input.
//! The editor runs it too, with two more tools: seeing what the person sees, and pointing at things.

use crate::{Do, Drafts, Textures, Versions, apply, look, open, region, run, schema};
use map_core::{Map, Rect, StepInfo, file::{self, MapFile}, intent::{Request, Which}, objects::{Id, Kind, Object}, together};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{io::{BufRead, Write}, path::{Path, PathBuf}, sync::Arc};

/// Newest first. A client that asks for another gets the newest.
const PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

const ABOUT: &str = "Tools for designing fantasy maps that a person may have open in the editor at the same time; your changes appear there live. \
Work in a loop: inspect_map, plan, apply_changes, view_map, inspect_map with check, adjust. \
Always look at the map after changing it. Read the command list once with inspect_map {\"schema\": true}. \
Give apply_changes the version you last saw, so that you don't overwrite the person's changes. For big ideas, start a draft with the history tool and work there; the person decides whether to accept it.";

/// Added when the server runs inside the editor.
const ABOUT_EDITOR: &str = " You are connected to the editor itself, working beside the person. Leave out map to use the map they have open. \
When they say here, this or these, call look_at_editor: it tells what they see, have selected and last pointed at. \
Anywhere an area is asked for, the word view means the part of the map on their screen. Use point_out to show them a place or ask about it.";

/// What the person using the editor sees at this moment.
#[derive(Clone, Debug)]
pub struct Now {
    /// The map that is open, as a full path.
    pub folder: PathBuf,
    /// The part of the map on screen.
    pub view: Rect,
    pub tool: String,
    pub layer: String,
    pub selected: Vec<Id>,
    /// Where on the map the mouse last clicked or rested.
    pub pointer: Option<[f32; 2]>,
}

/// A place an agent shows to the person.
#[derive(Clone, Debug)]
pub struct Mark {
    pub by: String,
    pub note: String,
    pub area: Rect,
    /// Bring the place into view.
    pub go: bool,
}

/// The editor, as far as the tools need it. Called from the server's threads.
pub trait Window: Send + Sync {
    fn point_out(&self, mark: Mark);
    /// Takes away what this agent pointed out, and says how many there were.
    fn clear_marks(&self, by: &str) -> usize;
}

/// What the tools work on.
pub struct Home<'a> {
    /// The folder the maps are in. Nothing outside it can be changed.
    pub maps: PathBuf,
    /// The editor and what it shows, if the server runs inside one. It shows nothing while it starts.
    pub window: Option<(&'a dyn Window, Option<Now>)>,
    /// The agent's name, used when it doesn't give one.
    pub who: String,
}

fn tools(in_editor: bool) -> Value {
    let mut all = usual_tools();
    if !in_editor {
        return all;
    }
    let list = all.as_array_mut().expect("a list of tools");
    for t in list.iter_mut() {
        let schema = &mut t["inputSchema"];
        if let Some(needed) = schema.get_mut("required").and_then(Value::as_array_mut) {
            needed.retain(|n| n != "map" && n != "by");
        }
        if !schema["properties"]["map"].is_null() {
            schema["properties"]["map"]["description"] = json!("The map's folder name, such as my-world. The map open in the editor if left out.");
        }
        if !schema["properties"]["region"].is_null() {
            let usual = schema["properties"]["region"]["description"].as_str().unwrap_or_default().to_owned();
            schema["properties"]["region"]["description"] = json!(format!("{usual}. Or view: what the person sees now."));
        }
    }
    list.insert(0, json!({
        "name": "look_at_editor",
        "description": "Tells what the person has in front of them: the open map and its version, the part on screen, the tool and layer in use, the selected objects, and where the mouse last clicked or rested on the map. Use view_map with region view to see it as a picture.",
        "inputSchema": { "type": "object", "properties": {} },
        "annotations": { "readOnlyHint": true }
    }));
    list.insert(1, json!({
        "name": "point_out",
        "description": "Outlines a place on the person's screen with a short note, to show or ask them something. It changes nothing on the map and stays until they close it.",
        "inputSchema": { "type": "object", "properties": {
            "at": { "type": "string", "description": "x,y or x,y,width,height in map units or percentages, or the id or name of an object or place" },
            "note": { "type": "string", "description": "A few words shown beside it, such as Room for a harbor here?" },
            "go": { "type": "boolean", "description": "Move their view there. Otherwise a button lets them go themselves." },
            "clear": { "type": "boolean", "description": "Take away everything you pointed out before" },
            "by": { "type": "string", "description": "Your name, shown to the person" } } },
        "annotations": { "readOnlyHint": true }
    }));
    all
}

fn usual_tools() -> Value {
    let map = json!({ "type": "string", "description": "The map's folder name, such as my-world" });
    let draft = json!({ "type": "string", "description": "Work in this draft of the map instead of the map itself" });
    let area = json!({ "type": "string", "description": "x,y,width,height in map units (usually 8192 by 6144; inspect_map gives the size) or percentages, or the name of a place or object" });
    json!([
        {
            "name": "search_assets",
            "description": "Finds textures for land, water and paint, and stamps such as trees, mountains and towns. Leave search empty to list everything.",
            "inputSchema": { "type": "object", "properties": {
                "search": { "type": "string", "description": "Words that must all appear" },
                "kind": { "type": "string", "enum": ["ground", "stamp"] } } },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "inspect_map",
            "description": "Describes a map, or answers a question about it. Without a map, lists the maps. With schema, lists every command apply_changes accepts, with examples. With check, looks for likely mistakes.",
            "inputSchema": { "type": "object", "properties": {
                "map": map, "draft": draft,
                "schema": { "type": "boolean" }, "check": { "type": "boolean" },
                "point": { "type": "string", "description": "x,y: is this land, and what is it covered with?" },
                "near": { "type": "string", "description": "A point or a name: lists objects around it" },
                "within": { "type": "number", "description": "How far around near to look, in map units" },
                "object": { "type": "string", "description": "An id or name: every setting of it. A group lists what is in it." } } },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "apply_changes",
            "description": "Changes a map with a list of commands. All are applied, or none, as one step that the person can undo. inspect_map with schema lists the commands.",
            "inputSchema": { "type": "object", "required": ["map", "commands", "label", "by"], "properties": {
                "map": map, "draft": draft,
                "commands": { "type": "array", "items": { "type": "object" } },
                "label": { "type": "string", "description": "What this does, in a few words, such as Add northern range" },
                "by": { "type": "string", "description": "Your name, shown to the person" },
                "base": { "type": "string", "description": "The version you last saw" },
                "dry_run": { "type": "boolean", "description": "Only check the commands" },
                "create": { "type": "boolean", "description": "Make the map if there is none with this name" },
                "map_size": { "type": "string", "description": "With create: landscape, square, portrait, wide, tall, world, a shape such as 16:9, or map units such as 8192x4096. Can't be changed later." } } }
        },
        {
            "name": "view_map",
            "description": "Returns a picture of a map or part of it. guides adds coordinates, ids adds object numbers, places outlines named regions.",
            "inputSchema": { "type": "object", "required": ["map"], "properties": {
                "map": map, "draft": draft, "region": area,
                "size": { "type": "integer", "description": "Width in pixels, 200 to 2000. 1200 if left out." },
                "guides": { "type": "boolean" }, "ids": { "type": "boolean" }, "places": { "type": "boolean" },
                "step": { "type": "integer", "description": "Show the map as it was after this many steps" },
                "show": { "type": "string", "description": "Only what a filter shows: Terrain only, Labels only, No labels or notes, or one the person saved" },
                "hide": { "type": "array", "items": { "type": "string", "enum": ["land", "water", "stamps", "lines", "shapes", "text", "notes", "grid"] } } } },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "history",
            "description": "Lists, undoes and redoes steps, keeps named versions, and handles drafts. undo takes back the newest steps, or only one from the middle if you give step. compare_draft returns the map and the draft side by side. Accepting a draft is up to the person.",
            "inputSchema": { "type": "object", "required": ["map", "action"], "properties": {
                "map": map, "draft": draft,
                "action": { "type": "string", "enum": ["list", "undo", "redo", "keep_version", "new_draft", "list_drafts", "compare_draft", "discard_draft"] },
                "count": { "type": "integer", "description": "For undo and redo. 1 if left out." },
                "step": { "type": "integer", "description": "For undo: only this step, numbered as in list" },
                "name": { "type": "string", "description": "Of the version or draft" },
                "by": { "type": "string", "description": "Your name, for new_draft" } } }
        },
        {
            "name": "export_map",
            "description": "Saves a finished picture in the map's exports folder. The format game saves a folder for a game instead: map.json, masks of the land and each texture, and the pictures used.",
            "inputSchema": { "type": "object", "required": ["map"], "properties": {
                "map": map, "draft": draft, "region": area,
                "size": { "type": "string", "description": "1k, 2k, 4k, 6k, 8k, 16k or a width in pixels. 4k if left out." },
                "format": { "type": "string", "enum": ["png", "jpg", "webp", "game"] },
                "name": { "type": "string", "description": "File name without an ending. The map's name if left out." },
                "transparent": { "type": "boolean" }, "layers": { "type": "boolean", "description": "One picture per layer" }, "notes": { "type": "boolean" },
                "show": { "type": "string", "description": "A filter, as for view_map" },
                "hide": { "type": "array", "items": { "type": "string" } } } }
        }
    ])
}

/// Text, or what agents often send in its place: a number for an id, or a list of numbers for a point or an area.
fn words<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        Value::String(s) => Some(s),
        other => Some(other.to_string()),
    })
}

/// Everything any of the tools takes. Unknown names are refused, so that mistakes are noticed.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Args {
    map: Option<String>,
    draft: Option<String>,
    search: String,
    kind: Option<String>,
    schema: bool,
    check: bool,
    #[serde(deserialize_with = "words")]
    point: Option<String>,
    #[serde(deserialize_with = "words")]
    near: Option<String>,
    within: Option<f32>,
    #[serde(deserialize_with = "words")]
    object: Option<String>,
    commands: Vec<Value>,
    label: String,
    by: String,
    base: Option<String>,
    dry_run: bool,
    create: bool,
    map_size: Option<String>,
    #[serde(deserialize_with = "words")]
    region: Option<String>,
    size: Option<Value>,
    guides: bool,
    ids: bool,
    places: bool,
    step: Option<usize>,
    hide: Vec<String>,
    show: Option<String>,
    action: String,
    count: Option<usize>,
    name: Option<String>,
    format: Option<String>,
    transparent: bool,
    layers: bool,
    notes: bool,
    #[serde(deserialize_with = "words")]
    at: Option<String>,
    note: String,
    go: bool,
    clear: bool,
}

enum Answer {
    Text(Value),
    Picture(Value, Vec<u8>),
}

/// The name as a folder inside the maps folder. Never a path that leads elsewhere.
fn folder(maps: &Path, a: &Args) -> Result<PathBuf, String> {
    let name = a.map.as_deref().ok_or("which map? Give its name as map")?;
    let known: Vec<PathBuf> = MapFile::list(maps);
    let called = |p: &PathBuf| p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name));
    let folder = match known.iter().find(|p| called(p)) {
        Some(p) => p.clone(),
        None if a.create => {
            let safe = file::folder_name(name).filter(|n| n != map_render::library::FOLDER).ok_or("that name can't be used for a map")?;
            let to = maps.join(safe);
            if !to.join("map.json").exists() {
                let size = a.map_size.as_deref().map_or(Ok(map_core::USUAL_SIZE), map_core::read_size)?;
                MapFile::create(&to, &Map::sized(name, size)?).map_err(|e| e.to_string())?;
            }
            to
        }
        None => {
            let names: Vec<_> = known.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy()).collect();
            return Err(format!("there is no map called \"{name}\"; there are: {}", if names.is_empty() { "none yet".into() } else { names.join(", ") }));
        }
    };
    match &a.draft {
        Some(d) => Ok(together::find_draft(&folder, d)?.folder),
        None => Ok(folder),
    }
}

/// Draws to a file that is removed again, and returns what was in it.
fn picture(make: impl FnOnce(PathBuf) -> Do) -> Result<Answer, String> {
    let file = std::env::temp_dir().join(format!("mapmaker-view-{}.png", std::process::id()));
    let done = run(make(file.clone()));
    let bytes = std::fs::read(&file);
    let _ = std::fs::remove_file(&file);
    let mut v = done?;
    v.as_object_mut().map(|o| o.remove("saved"));
    Ok(Answer::Picture(v, bytes.map_err(|e| e.to_string())?))
}

/// The longest note that fits beside a place.
const LONGEST_NOTE: usize = 160;

/// A place to point out: exactly the thing itself, unlike an area to view.
fn place(map: &Map, s: &str) -> Result<Rect, String> {
    let outside = |p: &[f32; 2]| (0..2).any(|i| !(0.0..=map.size()[i]).contains(&p[i]));
    if let Ok(v) = region::numbers(s, 2, map.size()) {
        let p = [v[0], v[1]];
        return if outside(&p) { Err("that is outside the map".into()) } else { Ok(Rect { min: p, max: p }) };
    }
    if region::numbers(s, 4, map.size()).is_ok() {
        return region::read(map, s);
    }
    let scene = map.scene();
    let points = match scene.places.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)) {
        Some((_, outline)) => outline.clone(),
        None => {
            let which = s.parse().map_or_else(|_| Which { ids: vec![], names: vec![s.into()] }, |id| Which { ids: vec![id], names: vec![] });
            // A group is where the things in it are.
            // A stamp reaches out from its middle, and a group is where the things in it are.
            let covers = |o: &Arc<Object>| match &o.kind {
                Kind::Stamp(s) => [-0.5, 0.5].map(|by| s.at.map(|v| v + by * s.size)).to_vec(),
                _ => o.points(),
            };
            map.find_objects(&which)?.iter().flat_map(|o| if o.kind == Kind::Group { scene.members(o.id).flat_map(covers).collect() } else { covers(o) }).collect()
        }
    };
    Rect::around(&points, 40.0).ok_or_else(|| format!("\"{s}\" has no place on the map"))
}

fn call(home: &Home, tool: &str, args: Value) -> Result<Answer, String> {
    let maps = home.maps.as_path();
    let args = if args.is_null() { json!({}) } else { args };
    let mut a: Args = serde_json::from_value(args).map_err(|e| e.to_string())?;
    if let Some((window, now)) = &home.window {
        let now = now.as_ref().ok_or("the editor is still starting; try again in a moment")?;
        if a.by.trim().is_empty() {
            a.by.clone_from(&home.who);
        }
        let opened = now.folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match tool {
            "look_at_editor" => {
                let (map, _) = open(&now.folder)?;
                return Ok(Answer::Text(look::at_editor(&map, &opened, now)));
            }
            "point_out" => {
                let cleared = if a.clear { window.clear_marks(&a.by) } else { 0 };
                let Some(at) = a.at.as_ref().or(a.object.as_ref()).or(a.name.as_ref()) else {
                    return if a.clear { Ok(Answer::Text(json!({ "cleared": cleared }))) } else { Err("say where, as at".into()) };
                };
                let area = place(&open(&now.folder)?.0, at)?;
                window.point_out(Mark { by: a.by, note: a.note.trim().chars().take(LONGEST_NOTE).collect(), area, go: a.go });
                return Ok(Answer::Text(json!({ "pointed_out": [area.min, area.max], "cleared": cleared })));
            }
            _ => {}
        }
        // With nothing asked, inspect_map lists the maps.
        let lists = tool == "inspect_map" && !a.check && a.point.is_none() && a.near.is_none() && a.object.is_none();
        if a.map.is_none() && !lists {
            a.map = Some(opened.clone());
        }
        if a.region.as_deref().is_some_and(|r| r.trim().eq_ignore_ascii_case("view")) {
            if !a.map.as_ref().is_some_and(|m| m.eq_ignore_ascii_case(&opened)) {
                return Err(format!("view is a part of the open map, {opened}"));
            }
            a.region = Some(look::area(now.view));
        }
    }
    let number = |v: &Option<Value>, usual: u32| match v {
        None => Ok(usual),
        Some(v) => crate::size(&v.as_str().map_or_else(|| v.to_string(), str::to_owned)),
    };
    let text = |v: Result<Value, String>| v.map(Answer::Text);
    match tool {
        "search_assets" => {
            let mut v = run(Do::Textures { maps: maps.into(), action: Textures::List { search: a.search.split_whitespace().map(Into::into).collect(), check: false } })?;
            if let (Some(kind), Some(list)) = (&a.kind, v["textures"].as_array_mut()) {
                list.retain(|t| t["kind"] == json!(kind));
            }
            let list = v["textures"].take();
            let names: Vec<_> = list.as_array().into_iter().flatten().take(300).map(|t| json!({ "name": t["name"], "kind": t["kind"] })).collect();
            text(Ok(json!({ "count": list.as_array().map_or(0, Vec::len), "assets": names })))
        }
        "inspect_map" if a.schema => text(Ok(schema::schema())),
        "inspect_map" if a.map.is_none() => {
            let mut v = json!({ "maps": MapFile::list(maps).iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy()).collect::<Vec<_>>() });
            if let Some((_, Some(now))) = &home.window {
                v["open_in_the_editor"] = json!(now.folder.file_name().map(|n| n.to_string_lossy()));
            }
            text(Ok(v))
        }
        "inspect_map" => {
            let map = folder(maps, &Args { create: false, map: a.map.clone(), draft: a.draft.clone(), ..Args::default() })?;
            if a.check {
                return text(run(Do::Check { map }));
            }
            text(look::inspect(&open(&map)?.0, &map, &look::Ask { point: a.point, near: a.near, within: a.within, object: a.object }))
        }
        "apply_changes" => {
            if a.by.trim().is_empty() {
                return Err("give your name as by".into());
            }
            if a.label.trim().is_empty() {
                return Err("say in a few words what this does, as label".into());
            }
            let folder = folder(maps, &a)?;
            let size = open(&folder)?.0.size();
            let requests: Vec<Request> = a.commands.iter().enumerate().map(|(i, v)| Request::read(v.clone(), size).map_err(|e| format!("command {}: {e}", i + 1))).collect::<Result<_, _>>()?;
            text(apply(&folder, &requests, StepInfo::now(&a.label, &a.by), a.base.as_deref(), a.dry_run))
        }
        "view_map" => {
            let (map, size) = (folder(maps, &a)?, number(&a.size, 1200)?.clamp(200, 2000));
            picture(|out| Do::View { map, out: Some(out), size, region: a.region, guides: a.guides, ids: a.ids, places: a.places, step: a.step, show: a.show, hide: a.hide })
        }
        "history" => {
            let map = folder(maps, &a)?;
            let name = || a.name.clone().ok_or("give a name");
            let count = a.count.unwrap_or(1);
            match a.action.as_str() {
                "list" => text(run(Do::History { map, limit: 30, goto: None })),
                "undo" => text(run(Do::Undo { map, count, step: a.step })),
                "redo" => text(run(Do::Redo { map, count })),
                "keep_version" => text(run(Do::Versions { map, action: Some(Versions::Save { name: name()? }) })),
                "new_draft" => text(run(Do::Draft { map, action: Some(Drafts::New { name: name()?, by: a.by.clone() }) })),
                "list_drafts" => text(run(Do::Draft { map, action: None })),
                "discard_draft" => text(run(Do::Draft { map, action: Some(Drafts::Discard { name: name()? }) })),
                "compare_draft" => {
                    let name = name()?;
                    picture(|out| Do::Draft { map, action: Some(Drafts::Compare { name, out, region: None, size: 900 }) })
                }
                other => Err(format!("there is no action called \"{other}\"")),
            }
        }
        "export_map" => {
            let map = folder(maps, &a)?;
            let usual = map.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let name = file::folder_name(a.name.as_deref().unwrap_or(&usual)).ok_or("that file name can't be used")?;
            let format = a.format.as_deref().unwrap_or("png");
            if !["png", "jpg", "webp", "game"].contains(&format) {
                return Err("use png, jpg, webp or game".into());
            }
            if format == "game" {
                if a.region.is_some() || a.transparent || a.layers || a.show.is_some() || !a.hide.is_empty() {
                    return Err("game data is always the whole map; leave out region, transparent, layers, show and hide".into());
                }
                let out = map.join("exports").join(format!("{name}-game"));
                return text(run(Do::Gamedata { map, out, size: number(&a.size, 2048)?, notes: a.notes, no_images: false }));
            }
            let out = Some(crate::free_export(&map, &name, format)?);
            text(run(Do::Export { map, out, open: false, size: number(&a.size, 4096)?, region: a.region, quality: 90, transparent: a.transparent, show: a.show, hide: a.hide, notes: a.notes, layers: a.layers, tile: 2048 }))
        }
        other => Err(format!("there is no tool called \"{other}\"")),
    }
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// The reply to one message, or None if it doesn't need one.
pub fn reply(home: &Home, message: &Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    let params = &message["params"];
    let result = match message["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = PROTOCOLS.into_iter().find(|p| *p == asked).unwrap_or(PROTOCOLS[0]);
            json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": { "name": "mapmaker", "version": env!("CARGO_PKG_VERSION") }, "instructions": if home.window.is_some() { [ABOUT, ABOUT_EDITOR].concat() } else { ABOUT.into() } })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools(home.window.is_some()) }),
        "tools/call" => {
            let show = |v: &Value| json!({ "type": "text", "text": serde_json::to_string(v).expect("plain JSON") });
            match call(home, params["name"].as_str().unwrap_or_default(), params["arguments"].clone()) {
                Ok(Answer::Text(v)) => json!({ "content": [show(&v)] }),
                Ok(Answer::Picture(v, png)) => json!({ "content": [{ "type": "image", "data": base64(&png), "mimeType": "image/png" }, show(&v)] }),
                Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
            }
        }
        other => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("unknown method {other}") } })),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

pub fn serve(maps: &Path) -> Result<(), String> {
    let home = Home { maps: maps.into(), window: None, who: String::new() };
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(m) => reply(&home, &m),
            Err(e) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } })),
        };
        if let Some(a) = answer {
            writeln!(out, "{a}").and_then(|_| out.flush()).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!([&b""[..], b"f", b"fo", b"foo", b"foob"].map(base64), ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }

    #[test]
    fn an_agent_can_make_and_ask_about_a_map() {
        let maps = std::env::temp_dir().join(format!("mapmaker-mcp-{}", std::process::id()));
        let home = Home { maps: maps.clone(), window: None, who: String::new() };
        let ask = |tool: &str, args: Value| {
            let r = reply(&home, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } })).unwrap();
            let text = r["result"]["content"][0]["text"].as_str().unwrap().to_owned();
            if r["result"]["isError"] == json!(true) { Err(text) } else { Ok(serde_json::from_str::<Value>(&text).unwrap()) }
        };
        let land = json!([{ "type": "land_shape", "op": "add", "shape": { "points": [["10%", "10%"], ["90%", "10%"], ["90%", "90%"]] } }]);
        let make = |create| json!({ "map": "New World", "commands": land, "label": "Land", "by": "Tester", "create": create });
        assert!(ask("apply_changes", make(false)).is_err());
        let done = ask("apply_changes", make(true)).unwrap();
        assert_eq!(ask("inspect_map", json!({})).unwrap(), json!({ "maps": ["new-world"] }));
        assert_eq!(ask("inspect_map", json!({ "map": "new-world" })).unwrap()["version"], done["version"]);
        assert_eq!(ask("inspect_map", json!({ "map": "new-world", "point": "80%,50%" })).unwrap()["land"], json!(true));
        assert!(ask("inspect_map", json!({ "map": "../new-world" })).is_err(), "paths are refused");
        assert!(ask("inspect_map", json!({ "map": "new-world", "nera": "x" })).unwrap_err().contains("nera"));
        together::set_paused(&maps.join("new-world"), true).unwrap();
        assert!(ask("apply_changes", make(true)).unwrap_err().contains("paused"));
        assert!(reply(&home, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
        std::fs::remove_dir_all(&maps).unwrap();
    }

    #[derive(Default)]
    struct Pretend(std::sync::Mutex<Vec<Mark>>);

    impl Window for Pretend {
        fn point_out(&self, mark: Mark) {
            self.0.lock().unwrap().push(mark);
        }

        fn clear_marks(&self, _: &str) -> usize {
            self.0.lock().unwrap().drain(..).count()
        }
    }

    #[test]
    fn inside_the_editor_the_open_map_is_the_usual_one() {
        let maps = std::env::temp_dir().join(format!("mapmaker-mcp-editor-{}", std::process::id()));
        let folder = maps.join("isle");
        MapFile::create(&folder, &Map::new("Isle")).unwrap();
        let window = Pretend::default();
        let now = Now { folder, view: Rect { min: [100.0, 200.0], max: [1100.0, 900.0] }, tool: "Select".into(), layer: "Land".into(), selected: vec![], pointer: Some([500.0, 600.0]) };
        let ask = |selected: Vec<Id>, tool: &str, args: Value| {
            let home = Home { maps: maps.clone(), window: Some((&window, Some(Now { selected, ..now.clone() }))), who: "Tester".into() };
            call(&home, tool, args).map(|a| match a { Answer::Text(v) | Answer::Picture(v, _) => v })
        };
        let stamp = json!([{ "type": "add", "objects": [{ "id": 0, "kind": "stamp", "image": "castle", "at": [2000, 3000], "size": 200, "name": "Keep" }] }]);
        let done = ask(vec![], "apply_changes", json!({ "commands": stamp, "label": "Castle" })).unwrap();
        let id = done["new_objects"][0]["id"].as_u64().unwrap();
        let seen = ask(vec![id as Id], "look_at_editor", json!({})).unwrap();
        assert_eq!((&seen["map"], &seen["view"], &seen["version"]), (&json!("isle"), &json!("100,200,1000,700"), &done["version"]));
        assert_eq!((&seen["selected"][0]["name"], &seen["mouse"]), (&json!("Keep"), &json!([500, 600])));
        assert_eq!(ask(vec![], "history", json!({ "action": "list" })).unwrap()["steps"][0]["by"], json!("Tester"));
        assert_eq!(ask(vec![], "inspect_map", json!({})).unwrap()["open_in_the_editor"], json!("isle"));
        ask(vec![], "point_out", json!({ "at": "keep", "note": "Here?" })).unwrap();
        ask(vec![], "point_out", json!({ "at": "10%,10%" })).unwrap();
        for same in [json!({ "at": [2000, 3000] }), json!({ "at": "[2000, 3000]" }), json!({ "at": id }), json!({ "object": "Keep" })] {
            ask(vec![], "point_out", same.clone()).unwrap_or_else(|e| panic!("{same}: {e}"));
        }
        assert!(ask(vec![], "point_out", json!({ "at": "9000,10" })).is_err() && ask(vec![], "point_out", json!({ "at": "nowhere" })).is_err());
        let marks = window.0.lock().unwrap().clone();
        assert_eq!((marks.len(), marks[0].by.as_str(), marks[0].note.as_str()), (6, "Tester", "Here?"));
        assert!(marks[0].area.min[0] < 2000.0 && marks[0].area.max[0] > 2000.0);
        assert_eq!(ask(vec![], "point_out", json!({ "clear": true })).unwrap()["cleared"], json!(6));
        assert!(ask(vec![], "view_map", json!({ "map": "other", "region": "view" })).unwrap_err().contains("isle"));
        let shared = tools(true);
        assert!(shared.as_array().unwrap().iter().all(|t| !t["inputSchema"]["required"].to_string().contains("map")));
        // Agents turn away the whole list if one part of it is malformed.
        assert!(!shared.to_string().contains("null") && !tools(false).to_string().contains("null"));
        std::fs::remove_dir_all(&maps).unwrap();
    }
}
