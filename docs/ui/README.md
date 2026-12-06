# forge ui: screenshot any UI screen as a PNG

`forge ui shot` stages a `ScreenGui` or `GuiObject` in a linked Studio at a chosen screen size behind a backdrop,
captures the viewport with `CaptureService`, crops it to the screen, writes a PNG on disk, and cancels its
`ChangeHistoryService` recording so the place and undo history stay untouched (decision 0016).

```bash
forge ui shot StarterGui.Hud                       # desktop (1920x1080 by default)
forge ui shot StarterGui.Hud --size phone          # 844x390 preset
forge ui shot StarterGui.Hud --size 1280x720       # explicit size
forge ui shot ServerStorage.LegacyHud --out ui.png --backdrop #101216
```

## What it reads

- The target `ScreenGui` or `GuiObject` at the given Studio path in edit mode.
- `[ui]` and `[ui.sizes]` in forge's settings file (`phone`, `tablet`, `desktop`, or custom presets).

## What it writes

- One PNG file on disk at `--out` (or `.forge/shots/<path>-<size>.png`), printing its path.

## What it never touches

- Any instance or undo history in Studio: the temporary stage `ScreenGui` lives inside a cancelled
  `ChangeHistoryService` recording and is removed when the screenshot finishes.
- Running playtests: playtest capture is tracked separately (#48).

## Limits

From decision 0016:

- **Viewport resolution cap:** Studio captures at the Studio viewport's actual pixel size, so a target size larger
  than the viewport is scaled down with `UIScale` to fit before capture.
- **Screen size, not device chrome:** Top bar, safe-area insets, and mobile touch controls aren't drawn; Luau scripts
  reading `ViewportSize` or `AbsoluteSize` in play mode see Studio's live size rather than the stage size.
- **Edit mode only:** Runtime-generated UI during a playtest isn't captured here.
