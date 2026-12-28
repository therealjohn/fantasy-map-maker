# Working with AI agents

[Back to the main page](../README.md)

## Together in the editor

While the editor is open, it runs an MCP server that agents can connect to. A connected agent works on the map you have open and knows what you're looking at, so you can say things like "make this forest denser" or "add a road from here to the castle".

**Connect Claude Code.** Run this once in a terminal, then start Claude Code while the editor is open:

```powershell
claude mcp add --transport http --scope user mapmaker http://127.0.0.1:4747/mcp
```

**Connect another app** that supports MCP over HTTP by adding this to its settings:

```json
{ "mcpServers": { "mapmaker": { "type": "http", "url": "http://127.0.0.1:4747/mcp" } } }
```

The **Agents** tab shows the address, has buttons that copy both of these, and lists who is connected. If a second editor is open, it uses the next free number, such as 4748.

| The agent can | Tool |
|---|---|
| See your open map, view, tool, selection, and where you last clicked or rested the mouse | `look_at_editor` |
| Outline a place on your screen with a note, and take you there | `point_out` |
| Change the map, as one step you can undo | `apply_changes` |
| See the map or your view as a picture | `view_map` |
| Ask about the map, check it, and find stamps and textures | `inspect_map`, `search_assets` |
| Undo, redo, keep versions and start drafts | `history` |
| Export pictures and game data | `export_map` |

**You stay in charge.** Changes show up live, with an outline around what changed. In the **Agents** tab you can undo any single one, pause agents, or compare a draft with your map. Only you can add a draft to the map.

**Who can connect.** Only programs on this computer, and not web pages. There is no password, so any program you run can use it. Agents can change maps in the same folder as the open one, and nothing else. To turn it off, clear **Let agents connect** in the **Agents** tab.

## From a terminal

An agent with a terminal can use `mapmaker` directly, with or without the editor. Start with `mapmaker schema`, which lists every command with examples, then loop: `inspect`, `apply`, `view`, `check`.

```powershell
mapmaker apply my-map changes.json --label "Add northern range" --by "Claude"
mapmaker view my-map --region "50%,0%,50%,50%" --guides --ids --out look.png
mapmaker check my-map
```

## Apps that start their own MCP server

Some apps can only start a server themselves. `mapmaker mcp` works for those, and without the editor, but can't see your screen or point things out. Use your own full paths:

```json
{ "mcpServers": { "mapmaker": {
  "command": "C:/Users/YOU/AppData/Local/Programs/Fantasy Map Maker/mapmaker.exe",
  "args": ["mcp", "--maps", "C:/Users/YOU/Documents/Fantasy Maps"]
} } }
```
