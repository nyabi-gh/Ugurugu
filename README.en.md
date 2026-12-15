<p align="center">
  <img src="resources/icons/Ugurugu.png" width="112" alt="Ugurugu app icon">
</p>

<h1 align="center">Ugurugu</h1>

<p align="center">
  Draw a line and watch it wiggle. Share your animation as a GIF or WebP.
</p>

<p align="center">
  <a href="https://github.com/nyabi-gh/Ugurugu/releases/latest"><img src="https://img.shields.io/github/v/release/nyabi-gh/Ugurugu?style=flat-square&color=ffc94a" alt="Latest release"></a>
  <a href="https://github.com/nyabi-gh/Ugurugu/releases"><img src="https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2Fnyabi-gh%2FUgurugu%2Fdownload-badge%2Fdownloads.json&style=flat-square" alt="Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-ffc94a?style=flat-square" alt="License"></a>
</p>

<p align="center"><a href="README.md">KR</a> · <b>EN</b> · <a href="README.ja.md">JP</a></p>

<p align="center">
  <strong><a href="docs/manual/ko/README.md">User manual (Korean)</a></strong> ·
  <a href="docs/manual/ko/shortcuts.md">Shortcuts (Korean)</a> ·
  <a href="#download">Download</a>
</p>

<p align="center">
  <img src="docs/images/nyabi.gif" width="640" alt="A hand-drawn animation using the Wobble effect">
</p>

## Download

**[3.10.2 user manual (Korean)](https://github.com/nyabi-gh/Ugurugu/blob/v3.10.2/docs/manual/ko/README.md)**

| Platform | Requirements | Download for 3.10.2 |
| --- | --- | --- |
| Windows | Windows 10 or later, x64 | [Windows installer](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.10.2/Ugurugu-3.10.2-Windows-x64-Setup.exe) |
| macOS | macOS 14 or later, Apple Silicon | [macOS disk image](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.10.2/Ugurugu-3.10.2-macOS-arm64.dmg) |
| Linux | x86_64, glibc 2.35 or later, X11 or Wayland, a Vulkan driver | [Linux AppImage](https://github.com/nyabi-gh/Ugurugu/releases/download/v3.10.2/Ugurugu-3.10.2-Linux-x64.AppImage) |

On macOS, open the DMG and drag `Ugurugu 3.app` to Applications. On Linux, run `chmod +x Ugurugu-3.10.2-Linux-x64.AppImage` in the download folder, then open the file.

## Getting started

1. Pick a brush and draw.
2. Choose a motion in the **Wobble** panel and click Play.
3. Save the editable `.ugurugu` project.
4. Export a GIF or WebP from the **File** menu.

Press **F1** to search for features and keyboard shortcuts.

[Documentation index (Korean)](docs/README.md)

If Ugurugu finds unsaved work at startup, choose **Recover**, review the project and save it.

## Upgrading to 3.10.2

Choose **Help → Check for updates…** and check the installed version in **Settings → About**. Projects saved in 3.10.0 open directly in 3.10.2.

- **Keep a separate copy if you still edit in 3.9.2.** Files that use layer masks or Free Transform won’t open in 3.9.2.
- With the default shortcuts, press **P** for Pen, **B** for Brush and **J** for Blend. While drawing, **Ctrl+drag** moves artwork and **Ctrl+Shift+click** picks a layer. Use ⌘ on Mac.
- Exchange layers with other apps via PSD. A PSD captures the current frame, so save your animation as a `.ugurugu` project.

## What’s new in 3.10.2

- Choose a brush at the top of Tool settings. Click the preset name to expand a collapsed list.
- Open a TTF or OTF file in the Text tool to use it in the current window without installing it.
- The brush ring stays visible while you drag with Blend, Selection pen or Selection eraser. Free Transform updates only the affected area.
- Click the tone curve to add a point. Search F1 Help by menu name to see every shortcut in that menu.

[Full release notes](https://github.com/nyabi-gh/Ugurugu/releases/tag/v3.10.2)

## Layers in the development build

Below the layer list, the first row holds commands such as Add, Merge and Delete. The second row holds properties such as clipping, reference and lock. Reference layers keep the lighthouse icon.

[View the button layout](docs/manual/layer-bar.png) · [Development notes](release-notes/3.10.3.en.md)

[Report a problem](https://github.com/nyabi-gh/Ugurugu/issues) · [Report a security issue privately](SECURITY.md)

## Credits and license

- App icon artwork by seuppi

Copyright (C) 2026 Nyabi (nyabi-gh). Released under [GPL-3.0-or-later](LICENSE).
See [BUILDING.md](BUILDING.md) to build from source and
[CONTRIBUTING.md](CONTRIBUTING.md) to contribute. The notices for the fonts
and libraries used are in `THIRD_PARTY_NOTICES.txt`, installed with the app.
