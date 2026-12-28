# Guide

[Back to the main page](../README.md)

## Your first world

- **In the editor:** a new map starts with a card. **Make me a world** draws land, mountains, forests, rivers, towns and names. **Try another** gives a different one, and **Undo** takes it back.
- **From the command line:** `mapmaker generate my-world`, then `mapmaker open my-world`. Run `generate` again for another try, or add `--seed 42` to get the same world every time.

## Editor tips

- **Right-click** the map or an object for what you can do there.
- **Double-click** a label or note to change its words, or a line to add a point.
- **Alt+scroll** changes the brush size. Scroll or pinch zooms.
- The menu at the top left shows a picture of each of your maps. The editor opens the last one, with your tool settings as you left them.
- With the **Text** tool, drag instead of clicking to draw a curve for the words to follow. Select the label to move its points, and double-click the curve beside the words to add one.
- A label style can have **small capitals** and a **nameplate**, which grows to fit the words. Any stamp can be the plate.
- Drag the middle of a stamp's side to stretch it. **Fade at the bottom** melts your own pictures into the ground, as if drawn on the map.
- For a soft shore, choose the **Natural** coast style. Under **Beach**, turn off "Cover paint" to let painted snow or grass reach the water.
- A label's **Suggest a name** button makes up one that fits its style.
- **Tab** hides the panels. The menu at the top left has **Keyboard shortcuts**, where every key can be changed.
- **Generate** makes land, mountains, forests, rivers, towns and names. Turn off "New land" to fill in land you already drew.
- **+** above the layer list adds a paint layer, which can be hidden, faded or deleted without touching the paint beneath.
- **Hide repeats**, under Texture size, mixes a texture so it doesn't look tiled. It is on for water and the starter grounds. Turn it on for natural textures of your own, and leave it off for patterns such as bricks. The command line has `ground MAP land my-moss --hide-repeats true`, and commands take `hide_repeats`.
- **Snap to grid** (M) uses the size and shape of the Grid layer. Select several objects to align them or space them out.
- The funnel beside **Show** saves sets of filters. The command line uses them too: `view --show "Labels only"`.
- A picture that can't be found shows as a checkerboard. Click "missing picture" at the bottom to find its file, or use `textures add FILE --as NAME`.

## Command line

Run `mapmaker` alone to see where to start, and `mapmaker --help` for everything. A map can be given by name instead of its folder: names are looked up in `maps` and in `Fantasy Maps` in your Documents.

```powershell
mapmaker maps                      # your maps
mapmaker generate storm-isles      # make a world
mapmaker view storm-isles          # draw it and open the picture
mapmaker export storm-isles --size 8k --open
mapmaker names town --count 5      # make up names
```

Results are written for people in a terminal, and as JSON when piped or run by an agent. `--json` and `--text` choose one.

## Your own textures

In the editor, drag images or folders onto the window, or use the + button above the texture list. A folder can be **linked**, so files stay where they are and maps follow your edits, or **copied** into `maps/library`. PNG, JPEG, WebP, TGA and BMP work.

From the command line:

```powershell
mapmaker textures link D:/my-game/textures
mapmaker textures list --check
```

Art in `<map folder>/assets` is only for that map. A file with the same name as a starter picture, such as `grass.png`, replaces it.

## Exports

**Export** in the editor, or:

```powershell
mapmaker export my-map --size 8k --out my-map.png
mapmaker gamedata my-map --out D:/my-game/Assets/MyMap
```

`gamedata` writes a folder for a game: `map.json` (stamps, lines, shapes, labels, places, grids and, with `--notes`, notes), `land.png`, one mask per ground texture, `ground.png` and the pictures used. Positions are in map units from the top left; `map.json` has the size of the map. Land masks add up to `land.png`. Hidden layers and objects are left out. Export to the same folder again to update it.

**Unity:** copy `importers/unity` into your project's `Assets`, export into `Assets` too, then right-click the exported folder and choose **Import fantasy map**. You get a prefab with a `FantasyMap` component that answers `IsLand`, `GroundAt` and `ToWorld`. Named places become trigger areas. Dashed lines, label fonts and outlines, curved text, shadows, blending and color changes on stamps aren't carried over. Tested with Unity 6000.6.
