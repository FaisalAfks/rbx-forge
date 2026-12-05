---
name: build
description: Build a Roblox place (.rbxl, .rbxlx) or model (.rbxm, .rbxmx) file from synced files on disk without Studio using forge build. Use in CI or local verification of forge.toml game builds.
---

# Building place and model files with forge build

Use `forge build` (MCP: `build`) to compile the repo's synced trees on disk into a `.rbxl`, `.rbxlx`, `.rbxm`, or
`.rbxmx` file without Studio open (`docs/build/README.md`).

```bash
forge build --out game.rbxl
forge build --place hub --out hub.rbxl
forge build --tree StarterGui.Hud --out hud.rbxm
```

- Multi-place repos need `--place <name>`.
- Model outputs (`.rbxm`, `.rbxmx`) need `--tree <studio-path>` when more than one tree applies.
- Builds fail cleanly on unknown classes, unknown properties, unknown enum items, or dangling references. If Studio
  added a class or enum not yet in the bundled database, run `forge build api` with Studio linked to write
  `.forge-api.json` (or pass `--api <file>`).
