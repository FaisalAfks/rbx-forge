---
name: lint
description: Generate a sourcemap and run luau-lsp and selene across a forge repo via forge lint (MCP lint and lint_clear), optionally pushing diagnostics into Studio's Script Analysis window.
---

# Checking scripts with forge lint

Use `forge lint` (MCP: `lint`) after editing or syncing scripts to generate an up-to-date sourcemap and run
`luau-lsp` and `selene` across synced folders (`docs/lint/README.md`).

```bash
forge lint
forge lint --studio
forge lint clear
```

- Pass `--studio` when a linked Studio is open to mirror diagnostics into Studio's Script Analysis window, and
  `forge lint clear` (`lint_clear`) to remove them.
- Pass `--allow-warnings` to ignore warnings when only checking for hard errors, or `--json` for machine-readable
  output.
