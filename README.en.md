<p align="center">
  <img src="resources/icons/Ugurugu.png" width="112" alt="Ugurugu app icon">
</p>

<h1 align="center">Ugurugu</h1>

<p align="center">
  A drawing app where your pictures wiggle and move.
</p>

<p align="center">
  <a href="https://github.com/nyabi-gh/Ugurugu/releases/latest"><img src="https://img.shields.io/github/v/release/nyabi-gh/Ugurugu?style=flat-square&color=ffc94a" alt="Latest release"></a>
  <a href="https://github.com/nyabi-gh/Ugurugu/releases"><img src="https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2Fnyabi-gh%2FUgurugu%2Fdownload-badge%2Fdownloads.json&style=flat-square" alt="Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-ffc94a?style=flat-square" alt="License"></a>
</p>

<p align="center"><a href="README.md">KR</a> · <b>EN</b> · <a href="README.ja.md">JP</a></p>

Draw a line and it comes alive, wriggling like hand-drawn animation.
Save your moving drawings as GIF or WebP and share them anywhere.

## Download

[Stable version 3.9.2](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.9.2) · [3.9.2 release notes](release-notes/3.9.2.en.md) · [Latest release](https://github.com/nyabi-gh/Ugurugu/releases/latest)

| Platform | Requirements | Download for 3.9.2 |
| --- | --- | --- |
| Windows | Windows 10 or later, x64 | `Ugurugu-3.9.2-Windows-x64-Setup.exe` |
| macOS | macOS 14 or later, Apple Silicon | `Ugurugu-3.9.2-macOS-arm64.dmg` |
| Linux | x86_64, glibc 2.35 or later, X11 or Wayland, a Vulkan driver | `Ugurugu-3.9.2-Linux-x64.AppImage` |

On Windows, run the installer. On macOS, open the DMG and drag `Ugurugu 3.app` to Applications. On Linux, run `chmod +x Ugurugu-3.9.2-Linux-x64.AppImage` in the download folder, then open the AppImage.

Pen tablet testing on macOS and Linux is still limited. All three versions can check for updates in the app.

## Getting started

1. Pick a brush and draw.
2. Choose a motion in the **Wobble** panel and click Play.
3. Save the editable `.ugurugu` project.
4. Export a GIF or WebP from the **File** menu.

Search Help (F1 by default) for topics, commands and your current shortcuts. Ugurugu 3 opens `.ugu` files saved in 2.1.0 or later. Save older ones again in [2.2.13](https://github.com/nyabi-gh/Ugurugu/releases/tag/v2.2.13) first.

**In 3.9.2**, Ctrl-click (⌘-click on Mac) a painted pixel to select its layer while drawing. Choose shadow and highlight colors in **Layer color** to recolor a layer while preserving its original pixels and transparency. Files saved with this effect enabled require 3.9.2 or later.

**For smoother lines**, select the brush, open Tool settings with F5 and raise **Stabilization**. Turn on **Adjust by speed** if the brush lags behind on fast strokes.

## What you can do

- **Wobble** controls how your lines move. Turn it on or off for each layer.
- **Animation → Animation tools** lets you move, turn and scale a layer with keyframes or draw individual frames in an animation folder.
- **Color and texture** come from gradients, gradient maps, screentones and patterns. Pixel mode lets you export crisp artwork at integer scales.
- **Edit → Settings** (`Ctrl+K`, or the app menu and `⌘K` on Mac) lets you customize the workspace and shortcuts. If the app finds recovery data on startup, check the recovered project and save it.

## In the development build

The following features are in the [upcoming release notes](release-notes/3.10.0.en.md). They are not included in the 3.9.2 installers.

<img src="docs/manual/layer-bar.png" width="420" alt="Layer bar in dark and light themes. More on the left, then Add Layer, Group, Merge Down, Mask and Delete on the right.">

- The five buttons on the right of the **Layers panel** add a layer, group the selection, merge down, add a mask and delete a layer. Open **⋯** on the left to duplicate, ungroup, move up or down, or add a filter. A new mask reveals the selection or, if nothing is selected, the entire layer.
- Artwork clipped to a **Pass Through group** follows the combined painted area of its children. If the group contains only reference layers, the clipped artwork disappears from exports.
- If merging layers would change colors on the current frame, Ugurugu asks before replacing the originals. Choose **Merge visible to new layer** to make a still copy and keep the animation.
- **Drawing tools** include color blending, stroke taper, free transform and a selection pen.
- **History** lets you jump between edits. If the mask you were editing disappears, you return to painting on the layer. **Sub View** keeps your previous reference image and view settings if a new image fails to load.
- Use **PSD** to exchange layers from the current frame. If a color adjustment or blur filter is active, the rendered frame sits above hidden editable layers. Save an `.ugurugu` project for animation and filter settings. Keep a separate copy for 3.9.2 before using new file features.

## Handy shortcuts (default preset, Like Clip Studio Paint)

| Action | Stable 3.9.2 | Development build |
| --- | --- | --- |
| Draw | `P` and `B` both select Brush | `P` Pen · `B` Brush · `J` Blend |
| Pick a layer while drawing | `Ctrl`+click | `Ctrl+Shift`+click |
| Select and transform | `M` Select · `Ctrl+T` Transform | Same keys, plus `Ctrl+Shift+T` for Free Transform |
| Move a layer | Enable Animation tools, then use `K` to edit keyframes | `K` moves artwork directly, or edits keyframes with Animation tools on |
| Merge layers | `Ctrl+E` merges with the layer below | `Ctrl+E` merges down · `Ctrl+Shift+E` merges visible layers |
| Drag while drawing | `Space`+drag pans the view | `Ctrl`+drag moves artwork · `Space`+drag pans the view |

In both versions, use `E` to erase, `I` to pick a color, `Ctrl+Z` to undo and `Ctrl+Y` to redo. On macOS, use ⌘ for Ctrl in these commands.

Use the play button for playback. To play with P, choose the **Ugurugu** preset in **Settings → Shortcuts**. Your custom shortcuts take precedence.

## If something goes wrong

Tell us what you were doing and what happened in a
[GitHub issue](https://github.com/nyabi-gh/Ugurugu/issues). Attaching the
diagnostic info and logs from **Settings → About** helps us fix it quickly.

Please report security issues privately as described in [SECURITY.md](SECURITY.md).

## Credits and license

- App icon artwork by seuppi

Copyright (C) 2026 Nyabi (nyabi-gh). Released under [GPL-3.0-or-later](LICENSE).
See [BUILDING.md](BUILDING.md) to build from source and
[CONTRIBUTING.md](CONTRIBUTING.md) to contribute. The notices for the fonts
and libraries used are in `THIRD_PARTY_NOTICES.txt`, installed with the app.
