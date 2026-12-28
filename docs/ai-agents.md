# Working with AI agents

[Back to the main page](../README.md)

An agent with a terminal uses `mapmaker` directly. Start with `mapmaker schema`, which lists every command with examples, then loop: `inspect`, `apply`, `view`, `check`.

```powershell
mapmaker apply my-map changes.json --label "Add northern range" --by "Claude"
mapmaker view my-map --region "50%,0%,50%,50%" --guides --ids --out look.png
mapmaker check my-map
```

Apps without a terminal use the MCP server. Add this to the app's MCP settings, with your own full paths:

```json
{ "mcpServers": { "mapmaker": {
  "command": "C:/Users/YOU/AppData/Local/Programs/Fantasy Map Maker/mapmaker.exe",
  "args": ["mcp", "--maps", "C:/Users/YOU/Documents/Fantasy Maps"]
} } }
```

You can keep the map open in the editor meanwhile. Changes show up within half a second, and the **Agents** tab lists them, undoes any single one, pauses agents, and compares drafts. Only you can add a draft to the map.
