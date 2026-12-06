# forge lint: sourcemap, luau-lsp, selene, and Script Analysis

`forge lint` writes a fresh `sourcemap.json` from the repo's synced trees, runs `luau-lsp analyze` and `selene`,
prints diagnostics by file and Studio path, and can push or clear those diagnostics inside Studio's Script Analysis
window via `ScriptEditorService:RegisterScriptAnalysisCallback` (decision 0009).

```bash
forge lint                            # generate sourcemap, run luau-lsp and selene
forge lint --studio                   # also push diagnostics into Studio's Script Analysis window
forge lint clear                      # remove forge lint diagnostics from Studio
forge lint --luau-only --definitions globalTypes.PluginSecurity.d.luau
```

## What it reads

- `forge.toml` and synced folders (writing an up-to-date sourcemap before analyzing).
- `[lint]` in forge's settings file (`luau_lsp`, `selene`, `definitions`, `push_to_studio`).

## What it writes

- `.forge/lint-sourcemap.json` (or `--sourcemap`).
- Temporarily registers `"forge-lint"` in Studio's Script Analysis callback list when `--studio` or
  `push_to_studio = true` is active (`forge lint clear` removes it).

## What it never touches

- Any `.luau` source file on disk or any script source in Studio.
