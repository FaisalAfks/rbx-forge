# forge debug: breakpoints, stacks, and variables from the CLI and MCP

`forge debug` drives Studio's `ScriptDebuggerService` through the plugin link so scripts can be debugged from the
terminal or an MCP client (decision 0009). Script targets can be passed either as synced `.luau` paths on disk
(resolved via `forge sync`'s sourcemap) or as Studio paths.

```bash
forge debug break server/Main.server.luau 42 --condition "count > 0"
forge debug wait
forge debug stack 7
forge debug vars 11
forge debug eval "player.Name" --frame 11
forge debug resume --step over
forge debug clear
```

## What it reads

- `forge.toml` and synced `.luau` files on disk to map script paths to their Studio instances.
- Active threads, stack frames, variables, and expression evaluation results from Studio's `ScriptDebuggerService`.

## What it writes

- Breakpoints, exception break mode, pause, resume, and step requests on `ScriptDebuggerService` in the linked Studio.

## What it never touches

- Any `.luau` source file on disk or any instance inside the place data model.
