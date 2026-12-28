<div align="center">

<img src="crates/editor/assets/icon.png" alt="Fantasy Map Maker icon" width="104">

# Fantasy Map Maker

**Draw maps of your game worlds, by hand or with AI agents. A fast, native Windows app written in Rust.**

[![Tests](https://github.com/therealjohn/fantasy-map-maker/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/therealjohn/fantasy-map-maker/actions/workflows/ci.yml)
[![Release](https://github.com/therealjohn/fantasy-map-maker/actions/workflows/release.yml/badge.svg)](https://github.com/therealjohn/fantasy-map-maker/releases/latest)
![Rust 2024](https://img.shields.io/badge/Rust-2024-dea584?logo=rust&logoColor=white)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-3b3b3b)

[**Download**](https://github.com/therealjohn/fantasy-map-maker/releases/latest) · [Tour](#tour) · [Features](#features) · [Command line](#command-line-and-agents) · [Guide](docs/guide.md) · [Build](#build-from-source)

<img src="docs/images/making-a-map.gif" alt="A map being made in the editor: drawing the coast, painting snow, rock, sand and forest, placing mountains, trees and towns, drawing rivers and roads, typing names, then zooming in and moving around" width="100%">

<sub>Making a map like <b>Aldermark</b>, the sample in <a href="maps/aldermark">maps/aldermark</a>, at double speed.</sub>

</div>

## Install

1. Open the [latest release](https://github.com/therealjohn/fantasy-map-maker/releases/latest).
2. Download the file ending in `windows-x64-setup.exe` and run it.

It installs for you only, needs no administrator rights, and adds a Start menu shortcut. Remove it any time from Windows' list of apps; your maps stay. There is also a `portable.zip` that runs without installing.

> [!NOTE]
> The installer isn't signed, so Windows may warn you the first time. Choose **More info**, then **Run anyway**.

## Tour

| | |
|---|---|
| <img src="docs/images/closeup.webp" alt="Close-up of snowy mountains, a castle on a crag and a soft shoreline" width="100%"> | <img src="docs/images/generate.webp" alt="The Generate tool previewing a new continent" width="100%"> |
| **Hand-drawn look.** Stamps fade into the ground, and shores blend from sand to deep sea. | **A world in one click.** Preview land, mountains, forests and rivers before you make them. |
| <img src="docs/images/labels.webp" alt="A town's nameplate selected, with its label settings beside the map" width="100%"> | <img src="docs/images/stamps.webp" alt="Trees, villages, castles, mountains, ruins and a volcano from the starter stamps" width="100%"> |
| **Labels with character.** Nameplates, small capitals, and words that follow a curve. | **46 starter stamps.** Add your own textures and stamps by dropping them on the window. |

## Features

- **Land and sea:** rough, natural coastlines with beaches, glow, shallows and ripples, in ready-made or saved styles.
- **Paint:** soft texture brushes, extra paint layers, and textures laid so they don't look tiled.
- **Stamps:** place one, scatter with a brush, or fill an area. Resize, stretch, recolor, or fade into the ground.
- **Lines, shapes, labels and notes:** roads, rivers, borders, regions, and secrets only you can see.
- **Generate:** whole worlds with towns and names, from a seed you can use again.
- **Work with AI agents:** they connect to the open editor, see your view and selection, and make changes you can undo.
- **Never lose work:** saves by itself, with full undo history, named versions and drafts.
- **Export:** PNG, JPEG or WebP at any size up to 16K, or game data with an importer for Unity.
- **Fast:** drawing runs on the graphics card, and brushes are measured to respond within 16 ms.

## Command line and agents

Everything the editor can do to a map, `mapmaker` can do too. Both can work on the same map at once, and changes show up live in the editor.

```powershell
mapmaker generate storm-isles               # make a world
mapmaker view storm-isles                   # draw it and open the picture
mapmaker check storm-isles                  # look for mistakes, such as towns in the sea
mapmaker export storm-isles --size 8k --open
```

The editor has an MCP server built in. Connect Claude Code or another agent, and it can see what you're looking at, point things out, and change the map beside you:

```powershell
claude mcp add --transport http --scope user mapmaker http://127.0.0.1:4747/mcp
```

Each change is one step with the agent's name on it, so you can undo it or try it as a draft first. See [Working with AI agents](docs/ai-agents.md).

The installer puts `mapmaker.exe` in `%LOCALAPPDATA%\Programs\Fantasy Map Maker`. Add that folder to your `PATH` to use it from any terminal.

## Build from source

You need Windows, a graphics card and [Rust](https://rustup.rs) (stable).

```powershell
git clone https://github.com/therealjohn/fantasy-map-maker.git
cd fantasy-map-maker
cargo run --release -p mapmaker-editor -- maps/aldermark   # editor
cargo run --release -p mapmaker -- --help                  # command line
cargo test --release --workspace                           # tests
```

| Folder | Holds |
|---|---|
| `crates/core` | The map as a list of commands, undo, saving |
| `crates/render` | Drawing and export, shared by everything |
| `crates/cli` | `mapmaker` command line and MCP server |
| `crates/editor` | Desktop editor, with the MCP server agents connect to |
| `crates/setup` | The installer |
| `importers/unity` | Loads game data into Unity |
| `art-source` | Scripts and pictures behind the starter art |
| `maps` | Sample maps |

Testing and releasing are described in [CONTRIBUTING.md](CONTRIBUTING.md). Changes are listed in [CHANGELOG.md](CHANGELOG.md).

## Credits and license

Inspired by [Inkarnate](https://inkarnate.com), a wonderful fantasy map maker that runs in your browser. If you want a polished tool with a large library of art, I recommend it. This project is separate and not affiliated with Inkarnate.

Built with [egui](https://github.com/emilk/egui) and [wgpu](https://github.com/gfx-rs/wgpu). Note icons are from [Phosphor Icons](https://phosphoricons.com) (MIT). Where the starter art comes from is described in [its folder](crates/render/assets/README.md).

All rights reserved.
