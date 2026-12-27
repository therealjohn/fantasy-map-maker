//! A description of the map commands, for agents and scripts.

use map_core::Coast;
use serde_json::{Value, json};

pub fn schema() -> Value {
    json!({
        "map": "8192 wide by 6144 high unless it was made another size; inspect gives the size. x runs right, y runs down. Every size is in these units.",
        "points": "Points and rects also take percentages of the map, such as [\"50%\", \"25%\"].",
        "how_to_use": "Work in a loop: inspect, plan, apply, view, check, adjust. Write a JSON list of commands to a file, then: mapmaker apply <map> <file> --by <your name> --label <what it does> --base <version from inspect>. All are applied, or none.",
        "looking": "mapmaker view <map> --out look.png --guides --ids --places, with --region <area or name> for a close-up. mapmaker inspect <map> with --point, --near or --object answers questions. mapmaker check <map> finds likely mistakes.",
        "big_ideas": "mapmaker draft <map> new <name> makes a copy to try things on. The person can compare it with the map and accept it.",
        "textures": "Names come from: mapmaker textures list",
        "steps": "Everything in one file becomes a single undo step. Name it with --label, and say who you are with --by.",
        "fills": "Paint and ground can also have: rotation in degrees, offset [x, y], adjust {hue -180 to 180, saturation, brightness and contrast -1 to 1}, or color [r, g, b] from 0 to 1 instead of a texture. hide_repeats true or false mixes a texture so it doesn't look tiled; left out, it is on for water and the starter grounds (grass, forest, rock, sand, snow) and off for other textures. Leave it off for patterns such as bricks.",
        "commands": [
            {
                "does": "Adds land inside an outline, or removes it with \"subtract\". The easiest way to draw a continent. 3 to 512 points; leave out the closing point.",
                "options": "rough 0 to 1 makes the edge ragged; rough_size is the size of the bays; seed picks a different ragged edge",
                "example": { "type": "land_shape", "op": "add", "shape": { "points": [[2000, 1500], [6000, 1200], [6800, 4000], [3000, 4800]], "rough": 0.8, "rough_size": 300, "seed": 1 } }
            },
            {
                "does": "Adds or removes land along a brush stroke. Good for peninsulas, and for cutting bays and channels.",
                "smooth": "Any stroke can have \"smooth\": true, which turns a few points into a flowing curve, or pressure: a number from 0.05 to 1 for each point that narrows the stroke there.",
                "example": { "type": "land", "op": "subtract", "stroke": { "points": [[3000, 1000], [3400, 2600]], "radius": 120, "rough": 0.8, "rough_size": 80, "seed": 2 } },
                "options": "rough_size is the size of the bays along the edge; left out, they are as large as the brush"
            },
            {
                "does": "Paints a texture along a brush stroke, on land, or on the sea with \"layer\": \"water\". An empty texture erases paint. Paint stops at the coast.",
                "example": { "type": "paint", "layer": "land", "style": { "texture": "forest", "texture_size": 1024, "opacity": 0.95, "softness": 0.6 }, "stroke": { "points": [[4000, 3000], [5000, 3200]], "radius": 300, "rough": 0.6, "seed": 3 } }
            },
            {
                "does": "Paints inside an outline. The easiest way to fill a region. softness is a share of rough_size.",
                "example": { "type": "paint_shape", "layer": "land", "style": { "texture": "rock", "adjust": { "brightness": -0.1 }, "opacity": 0.9, "softness": 0.8 }, "shape": { "points": [[3000, 2000], [4200, 1900], [4000, 2900]], "rough": 0.7, "rough_size": 250, "seed": 4 } }
            },
            {
                "does": "Sets the texture a whole layer is made of. layer is land or water.",
                "example": { "type": "ground", "layer": "land", "ground": { "texture": "grass", "texture_size": 1024 } }
            },
            {
                "does": "Sets the extra layers of paint, bottom to top: up to 6, each over the land's or the water's own paint. Give the whole list each time; inspect shows it as paint_layers. Paint on one by giving its id as layer. Use the layer command to hide or fade one.",
                "example": { "type": "paint_layers", "layers": [{ "id": 801, "name": "Snow", "on": "land", "visible": true, "opacity": 0.8 }] }
            },
            {
                "does": "Sets the coastline. Settings you leave out go back to these values, so use `mapmaker coast --set` to change only one.",
                "options": "Distances are in map units; strength, softness and uneven are 0 to 1. outline_softness melts the border into the ground, and outline_strength fades it. shore is how far a beach of shore_color reaches inland (0 for none); shore_over_paint false lets painted snow or grass reach the water. shallows is light water near the shore, up to 400; glow is a second, wider one, up to 1500. The uneven settings make the beach or glow come and go along the coast. ripple_spread widens each gap further out. `mapmaker coast MAP --style Natural` is a soft, painted look with all of these.",
                "example": { "type": "coast", "coast": Coast::default() }
            },
            {
                "does": "Shows, hides or fades a layer: land, water, or the id of a paint layer.",
                "example": { "type": "layer", "layer": "water", "state": { "visible": true, "opacity": 1.0 } }
            },
            {
                "does": "Sets the color underneath everything, as red, green and blue from 0 to 255.",
                "example": { "type": "base_color", "color": [222, 205, 170] }
            },
            {
                "does": "Adds objects: stamps, lines, shapes, labels and notes. Each gets an id, shown by `inspect`. Stamps lower on the map stand in front; order moves an object further to the front. A note's icon can be left out, or be one of note_icons.",
                "note_icons": map_core::objects::NOTE_ICONS,
                "stamps": "size is the height. stretch makes it wider or narrower (1 is its own shape). Options: rotation in degrees, flip_x, flip_y, shadow, blur, fade (how much of its height melts into the ground at the bottom) and opacity 0 to 1, blend (normal, multiply, screen, add), clip_to_land, adjust, name.",
                "labels": "style is one of the map's label styles; own replaces it with settings given here (see label_style). rotation in degrees; curve bends the words along an arc by that many degrees. Or give path, a list of 2 or more points that the words follow as a smooth curve, instead of at, rotation and curve.",
                "example": { "type": "add", "objects": [{ "id": 900, "kind": "stamp", "image": "town", "name": "Oakridge", "at": [4300, 2800], "size": 200 },
                    { "id": 901, "kind": "shape", "rings": [[[3000, 3000], [3600, 3000], [3600, 3600]]], "fill": { "color": [0.6, 0.2, 0.2] } }, { "id": 902, "kind": "shape", "rings": [[[3400, 3000], [4000, 3000], [4000, 3600], [3400, 3600]]] },
                    { "id": 903, "kind": "text", "text": "Oakridge", "style": "Nameplate", "at": [4300, 2950] }, { "id": 906, "kind": "text", "text": "The Long Pass", "style": "Region", "path": [[3000, 2300], [3700, 2150], [4400, 2400], [5000, 2250]] }, { "id": 904, "kind": "note", "title": "A secret", "icon": "skull", "body": "Only on the map while editing.", "at": [4400, 2700] },
                    { "id": 905, "kind": "line", "points": [[3000, 3000], [3500, 3300], [4200, 3100]], "width": 14 }] }
            },
            {
                "does": "Swaps objects for new versions of themselves, found by id. Everything must be given; use change to alter only some settings.",
                "example": { "type": "replace", "objects": [{ "id": 900, "kind": "stamp", "image": "castle", "name": "Oakridge", "at": [4300, 2800], "size": 220 }] }
            },
            {
                "does": "Removes objects by id. Removing a group removes what is in it.",
                "example": { "type": "remove", "ids": [900] }
            },
            {
                "does": "Sets the layers above the land, bottom to top. Give the whole list each time; `info` shows it as upper_layers. holds is objects, grid, filter or folder.",
                "example": { "type": "layers", "layers": [
                    { "id": 1, "name": "Grid", "visible": false, "opacity": 0.5, "holds": "grid", "shape": "hex", "size": 256 },
                    { "id": 2, "name": "Objects", "holds": "objects" },
                    { "id": 3, "name": "Old paper", "opacity": 0.4, "holds": "filter", "adjust": { "saturation": -0.4 } }] }
            },
            {
                "does": "Names a region, so it can be used as an area, a point or a view. An empty outline forgets it.",
                "example": { "type": "place", "name": "north-coast", "outline": [[2500, 1400], [6200, 1200], [6300, 2200], [2600, 2300]] }
            },
            {
                "does": "Changes how every label with this style looks. Ready-made styles: Kingdom, Region, City, Town, Nameplate, Sea, River.",
                "options": "font, bold, italic, size, color, outline_width, outline_color, shadow, spacing, line_height, align (left, center, right), capitals, small_capitals (small letters become smaller capitals), and plate: a picture behind the words that stretches to fit them. A plate has image (nameplate, nameplate-parchment or any stamp), height and room compared with the size of the letters, ends (share of the picture at each end that keeps its shape), shadow and adjust.",
                "example": { "type": "label_style", "name": "City", "style": { "font": "Georgia", "size": 120, "small_capitals": true, "plate": { "image": "nameplate-parchment", "height": 1.75 } } }
            }
        ],
        "requests": [
            {
                "does": "Makes up landmasses from a seed. Paint and objects are kept. replace false adds to the land there is.",
                "options": "settings: seed, ocean (share of sea, 0 to 1), size (of landmasses, in map units), rough, islands, open_edges. nature: also covers the new land; takes the settings of generate_nature, or {} for the usual ones.",
                "example": { "type": "generate_land", "replace": true, "settings": { "seed": 5, "ocean": 0.45, "size": 4000 } }
            },
            {
                "does": "Covers land with mountains, forests and rivers in one go. Each range and forest becomes a named group, such as Mountains 1, and each river a line. Keeps off roads, towns and other objects already there.",
                "options": "area (as for scatter; left out, all land). settings: seed, mountains and forests (share of the land, 0 to 1), rivers (how many at most), scale (of stamps and regions), mountain_images, hill_images, tree_images, mountain_texture and forest_texture (painted beneath; empty for none), towns (how many at most; the first is the capital), town_images (capital, towns, villages), names (true makes up a name for everything and labels the largest), layer",
                "example": { "type": "generate_nature", "settings": { "seed": 5, "mountains": 0.3, "forests": 0.5, "rivers": 4, "towns": 6, "names": true } }
            },
            {
                "does": "Spreads stamps over an area as one group. area is the name of a place, a list of points, {\"rect\": [x, y, width, height]} or {\"center\": [x, y], \"radius\": r}. Keeps off lines and large stamps.",
                "options": "spacing (least distance), size [smallest, largest], turn (most degrees), flip, on (land, water, anywhere), clear (room around lines and large stamps), shadow, layer, seed",
                "example": { "type": "scatter", "images": ["pine", "pine-2", "pine-3"], "area": "north-coast", "name": "Northwood", "size": [90, 120], "seed": 5 }
            },
            {
                "does": "Draws a winding river, road, trail or border between points, places or named objects. Rivers get wider towards the end.",
                "options": "via (a list of points or names to pass), width, bends 0 to 1, seed, name, layer",
                "example": { "type": "route", "kind": "river", "from": [4200, 2000], "to": [4500, 4400], "name": "Silverrun" }
            },
            {
                "does": "Changes some settings of objects, found by ids or names. Leaves the rest alone.",
                "example": { "type": "change", "names": ["Silverrun"], "set": { "width": 44 } }
            },
            {
                "does": "Moves, resizes or turns objects around their middle.",
                "example": { "type": "move", "names": ["Northwood"], "by": [0, 60], "scale": 1.1, "turn": 0 }
            },
            {
                "does": "Deletes objects by ids or names.",
                "example": { "type": "delete", "names": ["Northwood"] }
            },
            {
                "does": "Lines objects up or spaces them out evenly. Objects from one group move together.",
                "options": "how is left, center, right, top, middle, bottom, space_across, space_down, or grid (each to the nearest corner or middle of a cell)",
                "example": { "type": "align", "ids": [901, 902], "how": "left" }
            },
            {
                "does": "Combines shapes: how is join, subtract (the others from the first) or overlap (keep only where they meet).",
                "example": { "type": "combine", "ids": [901, 902], "how": "join" }
            }
        ]
    })
}

#[cfg(test)]
mod tests {
    use map_core::{Command, Map, StepInfo, intent::{Request, expand}};

    #[test]
    fn every_example_works_and_every_command_is_described() {
        let schema = super::schema();
        let examples: Vec<Command> = schema["commands"].as_array().unwrap().iter().map(|c| serde_json::from_value(c["example"].clone()).unwrap()).collect();
        let mut kinds: Vec<_> = examples.iter().map(std::mem::discriminant).collect();
        kinds.dedup();
        // Adding a command to the core makes this match fail to compile until it is described here.
        let count = match examples[0] {
            Command::Land { .. } | Command::LandShape { .. } | Command::Paint { .. } | Command::PaintShape { .. } | Command::Layer { .. } | Command::BaseColor { .. } | Command::Ground { .. } | Command::Coast { .. } | Command::PaintLayers { .. }
            | Command::Add { .. } | Command::Replace { .. } | Command::Remove { .. } | Command::Layers { .. } | Command::Place { .. } | Command::LabelStyle { .. } => 15,
        };
        assert_eq!(kinds.len(), count);
        let mut map = Map::new("Test");
        map.apply_all(examples).unwrap();
        let requests = schema["requests"].as_array().unwrap().iter().map(|c| Request::read(c["example"].clone(), map.size()).unwrap()).collect();
        let commands = expand(&map, requests).unwrap();
        map.apply_step(commands, StepInfo::default()).unwrap();
    }
}
