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

> [!NOTE]
> The macOS and Linux versions were introduced in 3.6.3 and have not been tried much with real pen tablets yet; please tell us if something looks wrong.
> `.ugu` files saved in 2.1.0 or later open in Ugurugu 3. Save older ones again in [2.2.13](https://github.com/nyabi-gh/Ugurugu/releases/tag/v2.2.13) first.

## Download

Get the file for your computer from the [latest release](https://github.com/nyabi-gh/Ugurugu/releases/latest).

| Platform | Requirements |
| --- | --- |
| Windows | Windows 10 or later, 64-bit |
| macOS | macOS 14 or later, Apple Silicon |
| Linux | 64-bit (x86_64), glibc 2.35 or later (Ubuntu 22.04 or later, for example), X11 or Wayland, a Vulkan driver |

- **Windows**: if "Windows protected your PC" appears during setup, choose **More info → Run anyway**.
- **macOS**: open the dmg and drag `Ugurugu 3.app` to Applications. Where a shortcut says `Ctrl`, use `⌘` on macOS.
- **Linux**: make the file executable (`chmod +x Ugurugu-*.AppImage`) and run it.

All three tell you by themselves when a new version is out.

## Getting started

1. Pick a brush and draw.
2. Choose a motion in the **Wobble** panel and click Play.
3. Save the editable `.ugurugu` project.
4. Export a GIF or WebP from the **File** menu.

Search Help (F1 by default) for topics, commands and your current shortcuts.

**New in 3.9.2** · Ctrl-click (⌘-click on Mac) to select a painted layer without switching drawing tools. Choose shadow and highlight colors in **Layer color** to recolor it while preserving the original pixels and transparency. Files saved with this effect enabled cannot be opened in 3.9.1 or earlier. See the [release notes](release-notes/3.9.2.en.md).

**For smoother lines**, select the brush, open Tool settings with F5 and raise **Stabilization**. Turn on **Adjust by speed** if the brush lags behind on fast strokes.

## What you can do

- **Wobble** — choose how strongly and how your drawing moves, and let each layer move or stay still.
- **Animation** — key a layer to move, turn and scale it between frames, or draw each frame anew in an animation folder (Animation → Animation tools).
- **Drawing** — pen, marker, airbrush, spray and color-blending brushes with a global pressure curve and start/end taper, lines and shapes, gradients, polyline and selection pen/eraser, line-aware Enclose & Fill, fill area scaling, free transform, and text.
- **Layers and filters** — 18 blend modes, non-destructive layer masks, layer color and outline, plus Hue/Saturation, Brightness/Contrast, Level Correction, Tone Curve, Color Balance, Gaussian Blur, Gradient Map and Screentone filter layers.
- **Pixel art** — draw crisp pixel art in pixel mode and export it enlarged.
- **Workflow and PSD** — Color Sets, Undo History and Sub View panels, multi-tab documents, and multi-layer `.psd` import/export.
- **Make it yours** — arrange panels, pick a light or dark theme and customize shortcuts and modifier keys. If recovery data is available, you can restore work on the next launch.

Settings are under **Edit → Settings** (`Ctrl+K`); on macOS they are in the app menu (`⌘K`).

## Handy shortcuts (default preset, Like Clip Studio Paint)

| Key | Action |
| --- | --- |
| `B` · `P` / `E` | Brush / Eraser |
| `M` / `Ctrl+T` | Select / Transform the selection or, with no selection, all artwork on the active paint layer |
| `Space` + drag, scroll | Move the canvas, zoom |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo |
| `I` or `Alt` + click | Pick a color |

P selects the brush by default. Use the play button or assign a playback key in **Settings → Shortcuts**. To play with P as before, choose the **Ugurugu** preset. Your custom shortcuts take precedence.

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
