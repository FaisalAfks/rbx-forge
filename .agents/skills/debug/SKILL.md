---
name: debug
description: Set breakpoints, wait for debugger stops, inspect call stacks and variables, evaluate expressions, and step or resume Studio execution using forge debug and its debug_* MCP tools.
---

# Debugging in Studio with forge debug

Use `forge debug` (`debug_break`, `debug_wait`, `debug_stack`, `debug_vars`, `debug_eval`, `debug_resume`,
`debug_clear`) to control `ScriptDebuggerService` in a linked Studio (`docs/debug/README.md`).

```bash
forge debug break server/Main.server.luau 24
forge debug wait
forge debug eval "state.phase" --frame 1
forge debug resume --step over
forge debug clear
```

- Breakpoint targets accept either a synced `.luau` file path or a Studio path like `ServerScriptService.Server.Main`.
- Always call `forge debug resume` (`debug_resume`) or `forge debug clear` (`debug_clear`) when finished so paused threads
  do not remain suspended in Studio.
