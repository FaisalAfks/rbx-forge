# forge.toml and forge's settings

## A game's forge.toml

Each game's repo has a `forge.toml` at its root. It's the only place game-specific settings live; forge itself never
knows about one game. Commands find it the way git finds a repo: in the current folder or the nearest one above it.

```toml
# One place: its id, as Studio shows it.
place = 123456789012345

# One [[sync]] per part of the place to keep on disk.
[[sync]]
studio = "StarterGui.Hud"     # the instance's path in Studio, starting with a service
disk = "game/ui/hud"          # the folder it goes to, inside the repo

[[sync]]
studio = ["ReplicatedStorage", "Shared.v2"]   # a list of names, when a name has a dot in it
disk = "game/shared"

[[sync]]
studio = "ReplicatedStorage.Shared"
disk = "src/shared"
ignore = ["*.md"]             # files the tree leaves alone, like READMEs beside the code

[[sync]]
studio = "ReplicatedStorage.Packages"
disk = "Packages"
kind = "packages"             # what `wally install` made: disk owns it, forge only pushes (sync/packages.md)

[[sync]]
studio = "Lighting"           # a service alone: syncs only its own properties in services/lighting/_.toml
disk = "services/lighting"
kind = "service"
```

### Several places in one repo

A game made of several places (a hub and mission places, say) names them in `[places]` instead of `place`:

```toml
[places]
hub = 136057330719264
mission = 0                   # 0 when not published yet: offline commands (config, sourcemap) still work

[[sync]]
studio = "ReplicatedStorage.Shared"
disk = "src/shared"           # no `places`: syncs to every place in [places]

[[sync]]
studio = "ServerScriptService.Boot"
disk = "src/places/hub/server"
places = ["hub"]              # syncs only to `hub`

[[sync]]
studio = "ServerScriptService.Boot"
disk = "src/places/mission/server"
places = ["mission"]
```

Rules, checked whenever forge reads the file:
- `place` is a number above 0. `[places]` maps each place name to a place id (`0` or above, with no duplicate non-zero
  ids). A file has `place` or `[places]`, never both, and `[places]` can't be empty.
- Place names use letters, digits, `-` or `_`, starting with a letter or digit.
- A Studio path names something inside a service, unless `kind = "service"` is set, in which case it names the service
  alone and syncs only that service's own saved properties, attributes and tags in `<disk>/_.toml` (no children).
- A disk path is a folder inside the repo: no `..`, no drive or leading `/`.
- `places` on a `[[sync]]` entry lists which places in `[places]` get that tree; leaving it out syncs the tree to every
  place. An empty `places = []` or an unknown place name is an error.
- Within each place, no two entries overlap, in Studio or on disk, so no file is written from two places. A `kind =
  "service"` entry never overlaps child trees under that same service (for instance `"Lighting"` with `"Lighting.Atmosphere"`). Two different places can each sync the same Studio path (like `ServerScriptService.Boot`) from different disk folders.
- `kind`, when given, is `"packages"` or `"service"`.
- `ignore`, when given, is a list of patterns, as in `.gitignore`: one without a `/` matches a file's name in any
  folder (`*.md`), one with a `/` its whole path in the tree's folder (`docs/**`). `*` and `?` stay within a name, `**`
  crosses folders. A pattern can't reach outside the folder or hide forge's own files (`.luau`, `.toml`, `.rbxm`), and
  a packages tree has none. Matching files are never read, written or removed.
- Unknown keys are errors, so a typo never silently does nothing.

`forge config` prints the file forge found, with its places and trees.

## forge's own settings

Settings that belong to the PC, not to a game (the server's port, quiet times, the script poll), have defaults in
[`core/defaults.toml`](../core/defaults.toml) for forge's own and in each tool's `defaults.toml`
([sync's](../tools/sync/defaults.toml)), with a comment on each. To change one, put only that setting in the
settings file. On Windows, it's `%APPDATA%\forge\settings.toml`:

```toml
[server]
port = 35000
```

`forge config` names the file and prints every setting as forge will use it. A misspelled setting or a wrong type is an
error, not a silent default.
