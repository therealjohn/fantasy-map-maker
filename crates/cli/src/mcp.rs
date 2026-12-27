//! A small server for the Model Context Protocol: one JSON message per line on standard input
//! and output. Six broad tools, each built from the same commands as the command line.

use crate::{Do, Drafts, Textures, Versions, apply, look, open, run, schema};
use map_core::{Map, StepInfo, file::{self, MapFile}, intent::Request, together};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{io::{BufRead, Write}, path::{Path, PathBuf}};

/// Newest first. A client that asks for another gets the newest.
const PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

const ABOUT: &str = "Tools for designing fantasy maps that a person may have open in the editor at the same time; your changes appear there live. \
Work in a loop: inspect_map, plan, apply_changes, view_map, inspect_map with check, adjust. \
Always look at the map after changing it. Read the command list once with inspect_map {\"schema\": true}. \
Give apply_changes the version you last saw, so that you don't overwrite the person's changes. For big ideas, start a draft with the history tool and work there; the person decides whether to accept it.";

fn tools() -> Value {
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
    point: Option<String>,
    near: Option<String>,
    within: Option<f32>,
    object: Option<String>,
    commands: Vec<Value>,
    label: String,
    by: String,
    base: Option<String>,
    dry_run: bool,
    create: bool,
    map_size: Option<String>,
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

fn call(maps: &Path, tool: &str, args: Value) -> Result<Answer, String> {
    let args = if args.is_null() { json!({}) } else { args };
    let a: Args = serde_json::from_value(args).map_err(|e| e.to_string())?;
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
        "inspect_map" if a.map.is_none() => text(Ok(json!({ "maps": MapFile::list(maps).iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy()).collect::<Vec<_>>() }))),
        "inspect_map" => {
            let map = folder(maps, &Args { create: false, map: a.map.clone(), draft: a.draft.clone(), ..Args::default() })?;
            if a.check {
                return text(run(Do::Check { map }));
            }
            text(look::inspect(&open(&map)?.0, &map, &look::Ask { point: a.point, near: a.near, within: a.within, object: a.object }))
        }
        "apply_changes" => {
            if a.by.trim().is_empty() || a.label.trim().is_empty() {
                return Err("give your name as by, and what this does as label".into());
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
fn reply(maps: &Path, message: &Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    let params = &message["params"];
    let result = match message["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = PROTOCOLS.into_iter().find(|p| *p == asked).unwrap_or(PROTOCOLS[0]);
            json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": { "name": "mapmaker", "version": env!("CARGO_PKG_VERSION") }, "instructions": ABOUT })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let show = |v: &Value| json!({ "type": "text", "text": serde_json::to_string(v).expect("plain JSON") });
            match call(maps, params["name"].as_str().unwrap_or_default(), params["arguments"].clone()) {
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
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(m) => reply(maps, &m),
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
        let ask = |tool: &str, args: Value| {
            let r = reply(&maps, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } })).unwrap();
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
        assert!(reply(&maps, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
        std::fs::remove_dir_all(&maps).unwrap();
    }
}
