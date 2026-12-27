//! Shows results to people. Programs and agents get the same results as JSON instead.

use map_render::export::Progress;
use serde_json::Value;
use std::{fmt::Write, io::{IsTerminal, Write as _}, sync::atomic::{AtomicBool, Ordering::Relaxed}, time::{Duration, SystemTime, UNIX_EPOCH}};

/// Results are for a person, not a program.
pub static PEOPLE: AtomicBool = AtomicBool::new(false);

const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RED: &str = "\x1b[31m";
const OFF: &str = "\x1b[0m";

pub const COMMANDS: &str = "\
Start
  generate    Make a whole world: land, mountains, forests, rivers, towns and names
  new         Create an empty map
  maps        List your maps
  open        Open a map in the editor
  names       Make up names for towns, seas, mountains and more

Look
  view        Draw the map, or part of it, to a picture and show it
  inspect     Describe a map, or answer a question about part of it
  check       Look for likely mistakes, such as towns in the sea

Change
  apply       Add commands from a JSON file, or from standard input with \"-\"
  schema      List the commands that apply accepts, with examples
  ground      Set the texture a whole layer is made of
  coast       Change the coastline, or list its settings and styles
  layer       Show, hide or fade a layer
  base-color  Set the color underneath all layers
  land-all    Cover the whole map with land, or remove all of it
  textures    List, search, add or link textures and stamps

Go back
  undo        Undo the most recent steps, or only one from the middle
  redo        Redo steps that were undone
  history     List the steps so far, or go to one of them
  versions    Keep named copies of a map to return to
  draft       Try ideas on a separate copy, then accept them or put them aside

Share
  export      Save the map as a PNG, JPEG or WebP image
  gamedata    Save what a game needs to rebuild the map

For agents and testing
  mcp         Let chat apps and agents use these tools
  demo        Create the sample map used for testing
  compare     Compare two pictures of the same size
  bench       Measure drawing speed on this computer";

pub fn welcome(maps: usize) -> String {
    let have = match maps {
        0 => "You have no maps yet. Make a whole world in a few seconds:".into(),
        1 => "You have 1 map. To see it, or to make another world:".into(),
        n => format!("You have {n} maps. To see them, or to make another world:"),
    };
    let list = if maps > 0 { "  mapmaker maps\n" } else { "" };
    format!("{BOLD}Fantasy Map Maker{OFF}\n\n{have}\n\n{list}  mapmaker generate my-world\n  mapmaker open my-world\n\n{DIM}mapmaker --help lists everything. Results are JSON when piped, or with --json.{OFF}")
}

pub fn error(e: &str) {
    anstream::eprintln!("{RED}error:{OFF} {e}");
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => (if *b { "yes" } else { "no" }).into(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() != 0.0 => format!("{f:.2}").trim_end_matches('0').trim_end_matches('.').into(),
            _ => whole(n.as_f64().unwrap_or(0.0)),
        },
        Value::Null => "none".into(),
        Value::Array(a) => a.iter().map(text).collect::<Vec<_>>().join(", "),
        Value::Object(o) => o.iter().filter(|(_, v)| !empty(v)).map(|(k, v)| format!("{} {}", words(k), text(v))).collect::<Vec<_>>().join(", "),
    }
}

/// 12,345
fn whole(n: f64) -> String {
    let digits = format!("{:.0}", n.abs());
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0.0 { format!("-{out}") } else { out }
}

fn empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        Value::String(s) => s.is_empty(),
        _ => false,
    }
}

fn words(key: &str) -> String {
    key.replace('_', " ")
}

/// Any result: names on the left, values on the right.
fn anything(v: &Value, indent: usize, out: &mut String) {
    let pad = " ".repeat(indent);
    let Value::Object(o) = v else {
        let _ = writeln!(out, "{pad}{}", text(v));
        return;
    };
    let wide = o.keys().map(|k| k.len()).max().unwrap_or(0);
    for (k, v) in o.iter().filter(|(_, v)| !empty(v)) {
        let name = words(k);
        match v {
            Value::Array(a) if a.iter().any(Value::is_object) => {
                let _ = writeln!(out, "{pad}{DIM}{name}{OFF}");
                a.iter().for_each(|v| {
                    let _ = writeln!(out, "{pad}  {}", text(v));
                });
            }
            Value::Object(_) => {
                let _ = writeln!(out, "{pad}{DIM}{name}{OFF}");
                anything(v, indent + 2, out);
            }
            _ => {
                let _ = writeln!(out, "{pad}{DIM}{name:wide$}{OFF}  {}", text(v));
            }
        }
    }
}

/// Columns as wide as their widest entry.
fn table(rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let wide: Vec<usize> = (0..columns).map(|c| rows.iter().filter_map(|r| r.get(c)).map(|s| s.chars().count()).max().unwrap_or(0)).collect();
    rows.iter().map(|r| {
        let cells: Vec<String> = r.iter().enumerate().map(|(i, s)| {
            let s = format!("{s}{}", " ".repeat(wide[i] - s.chars().count()));
            if i == 0 { s } else { format!("{DIM}{s}{OFF}") }
        }).collect();
        format!("  {}\n", cells.join("  "))
    }).collect()
}

fn plural(n: usize, what: &str) -> String {
    format!("{} {what}{}", whole(n as f64), if n == 1 { "" } else { "s" })
}

fn ago(seconds: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    if seconds == 0 {
        return String::new();
    }
    match now.saturating_sub(seconds) {
        0..60 => "just now".into(),
        s @ 60..3600 => format!("{} min ago", s / 60),
        s @ 3600..86400 => format!("{} h ago", s / 3600),
        s => format!("{} ago", plural((s / 86400) as usize, "day")),
    }
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}

fn strings(v: &Value, key: &str) -> Vec<String> {
    list(v, key).iter().map(text).collect()
}

fn size(v: &Value) -> String {
    let side = |i: usize| whole(v[i].as_f64().unwrap_or(0.0));
    format!("{} × {}", side(0), side(1))
}

/// A path that can be typed.
fn quoted(path: &str) -> String {
    if path.contains(' ') { format!("\"{path}\"") } else { path.into() }
}

/// What a person sees after a command. `map` is what they called the map.
pub fn result(command: &str, map: &str, v: &Value) -> String {
    let done = format!("{GREEN}✓{OFF}");
    let map = quoted(map);
    let next = |lines: &[String]| format!("\n{DIM}Next:{OFF}\n{}", lines.iter().map(|l| format!("  mapmaker {l}\n")).collect::<String>());
    let count = |key: &str| v[key].as_u64().unwrap_or(0) as usize;
    let mut out = String::new();
    match command {
        "new" => {
            let _ = writeln!(out, "{done} Created {BOLD}{}{OFF}, {} map units", text(&v["created"]), size(&v["size"]));
            out += &next(&[format!("open {map}"), format!("generate {map}")]);
        }
        "generate" => {
            let _ = writeln!(out, "{done} Made {BOLD}{}{OFF} (seed {})", v["realm"].as_str().unwrap_or("a new world"), v["seed"]);
            for (key, what) in [("towns", "Towns"), ("mountains", "Mountains"), ("forests", "Forests"), ("rivers", "Rivers")] {
                let names = strings(v, key);
                if !names.is_empty() {
                    let _ = writeln!(out, "  {DIM}{what:9}{OFF}  {}", names.join(", "));
                }
            }
            if let Some(old) = v["replaced_seed"].as_u64() {
                let _ = writeln!(out, "  {DIM}It replaced the world from seed {old}. Bring that back with: mapmaker generate {map} --seed {old}{OFF}");
            }
            out += &next(&[format!("view {map}"), format!("open {map}"), format!("generate {map}     {DIM}another one{OFF}")]);
        }
        "maps" => {
            let maps = list(v, "maps");
            if maps.is_empty() {
                return format!("No maps yet.\n{}", next(&["generate my-world".into()]));
            }
            let rows: Vec<_> = maps.iter().map(|m| vec![
                text(&m["name"]), size(&m["size"]), plural(m["objects"].as_u64().unwrap_or(0) as usize, "object"), ago(m["changed"].as_u64().unwrap_or(0)), text(&m["folder"]),
            ]).collect();
            out += &table(&rows);
        }
        "open" => {
            let _ = writeln!(out, "{done} Opening {BOLD}{}{OFF} in the editor", text(&v["opened"]));
        }
        "names" => strings(v, "names").iter().for_each(|n| {
            let _ = writeln!(out, "{n}");
        }),
        "view" | "export" => {
            let problems = strings(v, "problems");
            let megabytes = v["megabytes"].as_f64().map_or(String::new(), |m| format!(", {m:.1} MB"));
            let saved = if v["saved"].is_array() { strings(v, "saved") } else { vec![text(&v["saved"])] };
            for s in &saved {
                let _ = writeln!(out, "{done} Saved {BOLD}{s}{OFF}");
            }
            let _ = writeln!(out, "  {DIM}{} pixels{megabytes}, {:.1} s{OFF}", size(&v["pixels"]), v["seconds"].as_f64().unwrap_or(0.0));
            for p in problems {
                let _ = writeln!(out, "{YELLOW}!{OFF} {p}");
            }
        }
        "check" => {
            let problems = list(v, "problems");
            if problems.is_empty() {
                let _ = writeln!(out, "{done} Looks good");
            }
            for p in problems {
                let at: Vec<String> = list(p, "at").iter().map(|n| whole(n.as_f64().unwrap_or(0.0)).replace(',', "")).collect();
                let _ = writeln!(out, "{YELLOW}!{OFF} {}  {DIM}at {}{OFF}", text(&p["problem"]), at.join(","));
            }
            if let Some(at) = problems.first().map(|p| list(p, "at")).filter(|a| a.len() == 2) {
                let corner: Vec<f64> = at.iter().map(|n| (n.as_f64().unwrap_or(0.0) - 600.0).max(0.0).round()).collect();
                out += &next(&[format!("view {map} --region {},{},1200,900 --ids", corner[0], corner[1])]);
            }
        }
        "history" => {
            let steps = list(v, "steps");
            if steps.is_empty() {
                let _ = writeln!(out, "Nothing has been done on this map yet.");
            }
            let rows: Vec<_> = steps.iter().map(|s| vec![format!("{:>4}  {}", text(&s["step"]), text(&s["title"])), ago(s["time"].as_u64().unwrap_or(0)), text(&s["by"])]).collect();
            out += &table(&rows);
            let more = count("step").saturating_sub(steps.len());
            if more > 0 {
                let _ = writeln!(out, "  {DIM}and {more} earlier; see more with --limit{OFF}");
            }
            if count("can_redo") > 0 {
                let _ = writeln!(out, "  {DIM}{} undone and can be redone{OFF}", plural(count("can_redo"), "step"));
            }
        }
        "undo" | "redo" => {
            let titles = strings(v, "titles");
            let what = if command == "undo" { "Undid" } else { "Redid" };
            match titles.len() {
                0 => {
                    let _ = writeln!(out, "There is nothing to {command}.");
                }
                _ => titles.iter().for_each(|t| {
                    let _ = writeln!(out, "{done} {what}: {t}");
                }),
            }
            if command == "undo" && count("can_redo") > 0 && !titles.is_empty() {
                let _ = writeln!(out, "  {DIM}Bring it back with: mapmaker redo {map}{OFF}");
            }
        }
        "apply" => {
            let dry = v["dry_run"] == true;
            let what = plural(count("applied"), "command");
            let _ = if dry { writeln!(out, "{done} {what} would work. Nothing was changed.") } else { writeln!(out, "{done} Applied {what} as step {}", v["step"]) };
            let rows: Vec<_> = list(v, "new_objects").iter().map(|o| vec![format!("{:>5}", text(&o["id"]).replace(',', "")), text(&o["name"])]).collect();
            out += &table(&rows);
        }
        "textures" if v["textures"].is_array() => {
            let all = list(v, "textures");
            for (kind, title) in [("ground", "Textures"), ("stamp", "Stamps")] {
                let names: Vec<String> = all.iter().filter(|t| t["kind"] == kind).map(|t| {
                    let mark = if t["favorite"] == true { " ★" } else if t["shows_seam"] == true { " (seam shows)" } else { "" };
                    format!("{}{mark}", text(&t["name"]))
                }).collect();
                if !names.is_empty() {
                    let _ = writeln!(out, "{BOLD}{title}{OFF} {DIM}{}{OFF}\n  {}", names.len(), wrapped(&names));
                }
            }
            if all.is_empty() {
                let _ = writeln!(out, "Nothing found.");
            }
            strings(v, "problems").iter().for_each(|p| {
                let _ = writeln!(out, "{YELLOW}!{OFF} {p}");
            });
        }
        "schema" => {
            for (key, title) in [("requests", "Big things"), ("commands", "Exact things")] {
                let all = list(v, key);
                if all.is_empty() {
                    continue;
                }
                let _ = writeln!(out, "{BOLD}{title}{OFF}");
                for c in all {
                    let _ = writeln!(out, "  {:16} {DIM}{}{OFF}", text(&c["example"]["type"]), text(&c["does"]).split(". ").next().unwrap_or_default().trim_end_matches('.'));
                }
            }
            out += &next(&[format!("schema scatter     {DIM}one of them, with an example{OFF}"), format!("schema --json      {DIM}everything{OFF}")]);
        }
        "command" => {
            let _ = writeln!(out, "{}", text(&v["does"]));
            if !empty(&v["options"]) {
                let _ = writeln!(out, "\n{DIM}Options{OFF}\n  {}", text(&v["options"]));
            }
            let _ = writeln!(out, "\n{DIM}Example{OFF}\n  {}", v["example"]);
        }
        "inspect" if v["object_count"].is_number() => {
            let _ = writeln!(out, "{BOLD}{}{OFF}\n  {DIM}{} map units, {}% land, {}{OFF}", text(&v["name"]), size(&v["size"]), v["land_percent"], plural(count("steps"), "step"));
            let mut line = |name: &str, value: String| {
                if !value.is_empty() {
                    let _ = writeln!(out, "  {DIM}{name:9}{OFF}  {value}");
                }
            };
            line("Textures", strings(v, "textures").join(", "));
            line("Stamps", strings(v, "stamps").join(", "));
            line("Places", list(v, "places").iter().map(|p| text(&p["name"])).collect::<Vec<_>>().join(", "));
            line("Drafts", list(v, "drafts").iter().map(|p| text(&p["name"])).collect::<Vec<_>>().join(", "));
            line("Missing", strings(v, "missing_images").join(", "));
            let objects = list(v, "objects");
            if !objects.is_empty() {
                let _ = writeln!(out, "\n{BOLD}Objects{OFF} {DIM}{}{OFF}", whole(count("object_count") as f64));
                let rows: Vec<_> = objects.iter().take(25).filter(|o| o.is_object()).map(|o| {
                    let holds = o["objects"].as_u64().map_or(String::new(), |n| format!("holds {n}"));
                    vec![format!("{:>5}  {}", text(&o["id"]).replace(',', ""), text(&o["name"]).replace('\n', " ")), text(&o["kind"]), holds]
                }).collect();
                out += &table(&rows);
                if objects.len() > 25 {
                    let _ = writeln!(out, "  {DIM}and more; ask with --near or --object, or see all with --json{OFF}");
                }
            }
        }
        "versions" | "draft" => {
            if let Value::Object(d) = &v["done"] {
                let _ = writeln!(out, "{done} {}", d.iter().map(|(k, v)| format!("{} {BOLD}{}{OFF}", words(k), text(v))).collect::<Vec<_>>().join(", "));
            }
            if command == "versions" {
                let names = strings(v, "versions");
                let _ = if names.is_empty() { writeln!(out, "No versions are kept. Keep one with: mapmaker versions {map} save \"before the war\"") } else { writeln!(out, "{BOLD}Versions{OFF}\n  {}", names.join("\n  ")) };
            } else if list(v, "drafts").is_empty() {
                let _ = writeln!(out, "No drafts. Start one with: mapmaker draft {map} new \"an idea\"");
            } else {
                let rows: Vec<_> = list(v, "drafts").iter().map(|d| vec![text(&d["name"]), plural(d["steps"].as_u64().unwrap_or(0) as usize, "step"), text(&d["by"]), text(&d["folder"])]).collect();
                let _ = write!(out, "{BOLD}Drafts{OFF}\n{}", table(&rows));
            }
        }
        "layer" | "ground" | "base-color" | "land-all" => {
            let _ = writeln!(out, "{done} Done");
            anything(v, 2, &mut out);
        }
        _ => anything(v, 0, &mut out),
    }
    out
}

/// Names after each other, on lines of a good length to read.
fn wrapped(names: &[String]) -> String {
    let (mut out, mut long) = (String::new(), 0);
    for (i, n) in names.iter().enumerate() {
        let n = if i + 1 < names.len() { format!("{n}, ") } else { n.clone() };
        if long + n.chars().count() > 90 {
            out = format!("{}\n  ", out.trim_end());
            long = 0;
        }
        long += n.chars().count();
        out += &n;
    }
    out
}

/// Does something slow. If a person is watching, shows how far it is once it has taken a moment.
pub fn while_working<T>(what: &str, job: impl FnOnce(&Progress) -> T) -> T {
    let progress = Progress::default();
    if !PEOPLE.load(Relaxed) || !std::io::stderr().is_terminal() {
        return job(&progress);
    }
    let over = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            let mut shown = false;
            for i in 0.. {
                std::thread::sleep(Duration::from_millis(80));
                if over.load(Relaxed) {
                    break;
                }
                if i < 3 {
                    continue;
                }
                shown = true;
                let done = progress.done.load(Relaxed) as usize;
                let wheel = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'][i % 10];
                if done > 0 {
                    let full = done * 24 / 1000;
                    anstream::eprint!("\r{wheel} {what}  {}{DIM}{}{OFF} {:>3}% ", "█".repeat(full), "░".repeat(24 - full), done / 10);
                } else {
                    anstream::eprint!("\r{wheel} {what} ");
                }
                let _ = std::io::stderr().flush();
            }
            if shown {
                anstream::eprint!("\r\x1b[2K");
            }
        });
        let result = job(&progress);
        over.store(true, Relaxed);
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_and_nested_results_read_well() {
        assert_eq!([0.0, 999.0, 1000.0, 1234567.0, -4096.0].map(whole), ["0", "999", "1,000", "1,234,567", "-4,096"]);
        let mut out = String::new();
        anything(&json!({ "worst_difference": 3, "none": null, "at": [1.5, 2], "inner": { "ok": true } }), 0, &mut out);
        let plain = anstream::adapter::strip_str(&out).to_string();
        assert!(plain.contains("worst difference  3") && plain.contains("1.5, 2") && plain.contains("  ok  yes") && !plain.contains("none"), "{plain}");
    }

    #[test]
    fn unusual_results_never_break_what_people_see() {
        for command in ["new", "generate", "maps", "open", "names", "view", "export", "check", "history", "undo", "apply", "textures", "schema", "command", "inspect", "versions", "draft", "layer", "other"] {
            result(command, "x", &json!({}));
            result(command, "x", &json!({ "problems": [{ "at": [] }], "steps": [1], "textures": [], "object_count": 1, "objects": ["and 5 more"] }));
        }
    }
}
