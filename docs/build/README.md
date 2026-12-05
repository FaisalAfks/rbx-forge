# forge build: place and model files without Studio

`forge build` turns a repo's synced trees (`forge.toml`) into a Roblox place (`.rbxl`, `.rbxlx`) or model (`.rbxm`,
`.rbxmx`) directly from disk using rbx-dom, with no Studio open and no login required (decision 0017).

```bash
forge build                                   # game.rbxl (or <place>.rbxl in multi-place repos)
forge build --place hub --out dist/hub.rbxl   # build one place from a multi-place repo
forge build --tree Workspace.Arena --out arena.rbxm
forge build api                               # export .forge-api.json from a linked Studio
```

## What it reads

- `forge.toml` (`[[sync]]` trees and `[places]` for `--place`), the same configuration `forge sync` uses.
- Every synced folder (`kind = "synced"`, `kind = "packages"`, and `kind = "service"`): scripts (`.luau`), `_.toml`
  properties/attributes/tags, and `<name>.rbxm` files beside `MeshPart`s.
- An optional reflection API snapshot (`--api <file>`, or `.forge-api.json` in the repo root if present) layered on top
  of the bundled `rbx_reflection_database`.

## What it writes

- The output `.rbxl`, `.rbxlx`, `.rbxm`, or `.rbxmx` file passed via `--out` (or `game.rbxl` / `<place>.rbxl`).
- For `forge build api`: `.forge-api.json` (or `--out`) containing `ReflectionService` classes, properties, and enums
  from the linked Studio.

## What it never touches

- Any file in the synced game folders or `.forge/`.
- Any running Studio instance (except `forge build api`, which only reads `ReflectionService` and `Enum`).

## Errors and reflection freshness

Unknown classes, unknown properties, invalid enum items, and unresolved `@path` references fail the build with an error
naming the instance, property, and bad value. If Studio added a new class, property, or enum item that isn't in the
bundled database yet, run `forge build api` once with Studio linked to refresh `.forge-api.json`.
