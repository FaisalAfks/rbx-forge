---
name: ui
description: Capture a Studio ScreenGui or GuiObject as a cropped PNG at phone, tablet, desktop, or WxH size using forge ui shot (MCP ui_shot) so UI changes can be visually inspected.
---

# Capturing UI with forge ui shot

Use `forge ui shot` (MCP: `ui_shot`) whenever visual inspection of a `ScreenGui` or `GuiObject` in edit mode helps
verify layout, sizing, spacing, or contrast (`docs/ui/README.md`).

```bash
forge ui shot StarterGui.Hud --size phone
forge ui shot StarterGui.Hud --size tablet
forge ui shot StarterGui.Hud --size desktop
```

- Presets live under `[ui.sizes]` (`phone = [844, 390]`, `tablet = [1024, 768]`, `desktop = [1920, 1080]`), or pass
  `WxH` directly via `--size`.
- Default output is written under `.forge/shots/<path>-<size>.png` and its path is printed so an image viewer or agent
  can read it directly.
- Edit-mode only; Studio must be linked (`forge status`), not in a playtest, and its place and undo history stay
  unchanged afterwards.
