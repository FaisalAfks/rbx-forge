---
name: assets
description: List and audit every Roblox asset id used in a linked Studio place or in synced repo files using forge assets list (MCP assets_list), read-only.
---

# Auditing place assets with forge assets

Use `forge assets list` (MCP: `assets_list`) to gather every `rbxassetid://` (or `--builtin` `rbxasset://`) asset
reference across Studio properties/attributes or synced disk trees (`docs/assets/README.md`).

```bash
forge assets list --json
forge assets list --from-disk --scripts --json
```

- Read-only; safe in CI (`--from-disk`) or while Studio is linked.
- Returns unique asset ids (`rbxassetid://<id>`), inferred kinds (`Audio`, `Mesh`, `Image`, `Animation`, `Font`,
  `Video`, `Asset`), and every referencing Studio path + property.
