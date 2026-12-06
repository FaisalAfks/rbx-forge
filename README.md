# rbx-forge

Roblox tooling. **Build tools, not just games.**

Every tool has a CLI and an MCP, so agents, scripts and people all use the same thing, and a Studio plugin side where
it needs one. A tool never knows about one game: a game says what it wants in its own `forge.toml`.

## Tools

- **sync**: a whole game in git as readable files, code, UI, maps and models as one nested tree, and back into
  Studio ([guide](docs/sync/README.md)).
- **build**: place (`.rbxl`/`.rbxlx`) and model (`.rbxm`/`.rbxmx`) files built from disk without Studio
  ([guide](docs/build/README.md)).
- **ui**: cropped PNG captures of any Studio UI screen at phone, tablet, desktop, or custom sizes
  ([guide](docs/ui/README.md)).
- **lint**: sourcemap generation plus `luau-lsp` and `selene` checks, mirrored into Studio's Script Analysis window
  ([guide](docs/lint/README.md)).
- **debug**: breakpoints, stop waiting, stack frames, variables, eval, and stepping through Studio's
  `ScriptDebuggerService` ([guide](docs/debug/README.md)).
- **assets**: read-only inventory of every asset id a place or synced repo references
  ([guide](docs/assets/README.md)).

How the repo holds tools, and adding one: [docs/tools.md](docs/tools.md).

What's built next is in [docs/plan.md](docs/plan.md); why, in [docs/decisions/](docs/decisions/README.md). How to work
in the repo is in [.agents/AGENTS.md](.agents/AGENTS.md).
