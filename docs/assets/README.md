# forge assets: inventory every asset a place uses

`forge assets list` finds every external Roblox asset id referenced in a linked Studio place or across the repo's
synced files (`--from-disk`), grouped by unique asset id with an inferred type hint and every referencing property or
attribute (decision 0009). Read-only; uploading stays with your say-so.

```bash
forge assets list                     # scan the linked Studio place
forge assets list --from-disk         # scan synced trees without Studio
forge assets list --from-disk --scripts --json
forge assets list --builtin           # include rbxasset:// engine assets
```

## What it reads

- In Studio mode: saved `Content`, `ContentId`, `Font`, and `string` properties plus attributes across the place's
  services via `ReflectionService`.
- With `--from-disk`: synced `_.toml` files, `<name>.rbxm` models, and optionally `.luau` scripts (`--scripts`).

## What it writes

- Nothing (stdout only). Pair JSON ids with Open Cloud asset lookup (`open_cloud_invoke`) when full moderation or
  creator metadata is needed.

## What it never touches

- Any instance in Studio or any file on disk; never uploads assets.
