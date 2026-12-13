# Building Ugurugu

Ugurugu 3 is written in Rust.

## Ugurugu 3 (Windows)

### Requirements

- Windows 10 or later, x64
- [rustup](https://rustup.rs/); `rust-toolchain.toml` pins the toolchain
  (Rust 1.99.0) and rustup installs it on first use
- Visual Studio 2026 or its Build Tools with the Desktop development with
  C++ workload: the MSVC linker, the resource compiler, and the C compiler
  for libwebp and ring
- Python 3 on `PATH` as `python`, for the scripts in `tools/` (standard
  library only): the native dependency and document checks, the translation
  files, and the third-party notices the package includes
- [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) 0.18.9 for the
  dependency check: `cargo install cargo-deny --version 0.18.9 --locked`
- To make the installer: the [.NET 10 SDK](https://dotnet.microsoft.com/download),
  which installs `vpk`, and cargo-about (see Package)
- To change `.github/scripts/`: [Node.js](https://nodejs.org/), which runs
  the download badge test

### Build and run

```powershell
cargo build --package ugurugu --release --locked
.\target\release\ugurugu.exe
```

The C runtime is linked statically (`.cargo/config.toml`), so the
executable runs on a clean Windows without the Visual C++ redistributable.
To keep a development run apart from an installed Ugurugu 3, point
`UGURUGU_SETTINGS_PATH` at a settings file and `UGURUGU_RECOVERY_PATH` and
`UGURUGU_LOG_PATH` at folders of their own.

### Checks

CI (`.github/workflows/ci.yml`) runs these jobs before anything is merged.
"Sources and release metadata" checks that every tracked `.rs`, `.js`,
`.py`, `.ps1` and `.sh` file outside `third_party/` has the
`SPDX-License-Identifier` line, runs `tools/check_docs.py` and the download
badge test (`node --test
.github/scripts/update-download-badge.test.js`), checks that the `.ftl` files
are what `tools/strings_to_ftl.py` makes, and checks that the workspace
version has release notes in `release-notes/<version>.en.md`. The others run
only when "Detect changes" finds changes outside its static-only path list
or has no comparison base. They run side by side: "Format and dependencies" on Ubuntu,
"Rust Windows tests", "Rust Windows release tests" and "Windows package"
on Windows, "Rust macOS tests" and "Rust Linux tests", which run the
same clippy and debug tests there, and "macOS package" and "Linux
package", which build and try those packages (see their sections below). The GPU tests run on WARP on Windows,
the runner's Metal on macOS and Mesa's lavapipe on Linux; CI sets
`UGU_REQUIRE_ADAPTER`, so a test without an adapter fails instead of
skipping. Together they run:

```powershell
cargo fmt --all --check
cargo deny --locked check bans licenses sources
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test --workspace --release --locked
python tools/native_deps.py
cargo build --package ugurugu --release --locked
```

The release build is the command `release-3.yml` builds the installer's
executable with; "Windows package" then packs it with
`tools/package_windows.ps1` and installs, runs and uninstalls the result with
`tools/package_smoke.ps1` (see Package). CI leaves the advisories of
`cargo deny` out of pull requests, so an advisory published today fails no
unrelated change; it checks them weekly (`advisories.yml`) and the release
workflow checks them before it builds. Locally, run the commands above with
the whole `cargo deny --locked check`, and also:

```powershell
python -X utf8 tools/check_docs.py
python -X utf8 tools/strings_to_ftl.py
git status --porcelain -- apps/ugurugu/i18n
```

`tools/native_deps.py` fails when a crate the app links on Windows, macOS
or Linux builds or links native code that is not on that OS's approved
list. `tools/check_docs.py` checks relative Markdown links and anchors,
backlog IDs, and evidence section references. The `git status` command must
print nothing after regeneration; it also shows any untracked `.ftl` files.

On macOS, `cargo test` also runs `crates/ugu-platform/tests/dialog_owner.rs`
on the main thread, without the test harness: it makes a window and briefly
shows an open panel on it, so it needs a desktop session.

### Package

The installer is made with [Velopack](https://velopack.io/) `vpk` 1.2.161,
the version of the `velopack` crate, and the third-party notices with
[cargo-about](https://github.com/EmbarkStudios/cargo-about) 0.9.2:

```powershell
dotnet tool install --global vpk --version 1.2.161
cargo install cargo-about --version 0.9.2 --locked --features cli
.\tools\package_windows.ps1 -Executable target\release\ugurugu.exe -OutputDirectory artifacts
```

`tools/package_smoke.ps1` installs the result, runs it and uninstalls it.
It changes the current user's file association and shortcuts while it
runs, so CI runs it on a fresh runner; on your own PC, use Windows Sandbox.
`tools/sandbox/prepare.ps1 -Work <new folder>` packs the build as the
workspace version and as the next patch version in a local update feed and
writes a `.wsb` that runs `tools/sandbox/accept.ps1` in a Sandbox without
network or GPU. Its 11 steps are: install, run, a run on WARP, opening a
document from a Korean path through the file association, the taskbar's
recent documents, an update that fails to download, an update offered at
every start, updating with unsaved changes, checking for updates offline,
uninstalling, and installing and running as a standard user. The results are
in `<folder>\out\results.md`. With `-ShutDown` the Sandbox shuts itself down
when the script ends, so the next run needs no `wsb stop`. The app looks for
updates in the folder `UGURUGU_UPDATE_FEED` names instead of GitHub.
Pushing a `v3.*` tag builds and publishes a release with
`.github/workflows/release-3.yml`, once main's CI has succeeded on that
commit and no advisory is open; the release workflow runs no `cargo test`
of its own, only the package trials on each OS. Before pushing the tag, run `cargo deny --locked check advisories` on
the exact commit with a fresh Cargo registry index. A cached index can
miss a withdrawn crate. In PowerShell, use a temporary Cargo home for
this check and restore the previous setting even if the check fails.

```powershell
$previousCargoHome = $env:CARGO_HOME
try {
    $env:CARGO_HOME = Join-Path $PWD "target/release-check-$([guid]::NewGuid())"
    cargo deny --locked check advisories
    if ($LASTEXITCODE) { throw "Release dependency check failed" }
} finally {
    $env:CARGO_HOME = $previousCargoHome
}
```

Keep the tag in place if release verification fails. A `v3.*` tag cannot
be moved. Fix the dependency on a branch and release the next version
after CI passes on all platforms. See the [3.9.1 release record](docs/rust/evidence-log.md#391-출시-확인).

## Ugurugu 3 (macOS)

Releases include a macOS version from 3.6.3. It builds on Apple Silicon
with macOS 14 or later, [rustup](https://rustup.rs/), Xcode or its command
line tools, and Python 3. The checks are the ones above, with `python3` for `python`.

```sh
cargo build --package ugurugu --release --locked
python3 tools/macos_app.py target/release/ugurugu target/release
open "target/release/Ugurugu 3.app"
```

`tools/macos_app.py` makes an ad-hoc signed `Ugurugu 3.app` with the icon and
the `.ugurugu` document type, and macOS then takes it as the app for those
files. Finder and the Dock start it without your shell's variables, so give
a development run its own settings, recovery and log folders through `open`:

```sh
open --env UGURUGU_SETTINGS_PATH=/tmp/ugu/settings.json \
  --env UGURUGU_RECOVERY_PATH=/tmp/ugu/recovery \
  --env UGURUGU_LOG_PATH=/tmp/ugu/logs \
  "target/release/Ugurugu 3.app"
```

The package is a disk image holding the bundle Velopack packed. Here the
bundle is signed ad hoc and the disk image is not signed. Both are made and
tried with the tools of the Windows package section (`vpk` needs .NET 10):

```sh
python3 tools/package_unix.py macos target/release/ugurugu artifacts
python3 tools/package_smoke_unix.py macos artifacts/*-macOS-arm64.dmg /tmp/ugu-smoke
```

CI builds and tries it. The release workflow signs it with the Developer ID
from the repository secrets, has Apple notarize the bundle and the disk
image, checks them with `--notarized` and publishes the disk image.
`--version` and `--release-notes` make a later version of the same build
for a local update feed (`UGURUGU_UPDATE_FEED`). Velopack keeps downloaded
packages in `~/Library/Caches/velopack/Ugurugu3` and applies one there when
any copy of the app starts; delete it after trying an update.

## Ugurugu 3 (Linux)

Releases include a Linux version from 3.6.3. It builds on x86_64 Linux
(releases target glibc 2.35 or later) with [rustup](https://rustup.rs/), a C compiler,
`pkg-config`, the `fontconfig` development files (`libfontconfig-dev` on
Debian and Ubuntu, `fontconfig-devel` on Fedora), and Python 3. The checks
are the ones above, with `python3` for `python`. Running `cargo test` also
needs a Vulkan driver (on Debian and Ubuntu, `mesa-vulkan-drivers` provides
lavapipe if no hardware Vulkan GPU is available) and fallback fonts
(`fonts-noto-core`, `fonts-noto-cjk`, and `fonts-dejavu-core` in CI).

```sh
cargo build --package ugurugu --release --locked
./target/release/ugurugu
```

Wayland, X11, xkbcommon and Vulkan are opened at run time, file dialogs go
through `xdg-desktop-portal`, and `UGURUGU_ADAPTER=fallback` picks a software
Vulkan driver such as Mesa's lavapipe. `tools/linux_desktop.py` registers the
launcher entry, icons and `.ugurugu` MIME type under `$XDG_DATA_HOME`
(`uninstall` removes them):

```sh
python3 tools/linux_desktop.py install target/release/ugurugu
```

To keep a development run apart from `~/.config/ugurugu/3` and
`~/.local/state/ugurugu/3`, set `UGURUGU_SETTINGS_PATH`,
`UGURUGU_RECOVERY_PATH` and `UGURUGU_LOG_PATH`.

The package is a Velopack AppImage, built on Ubuntu 22.04 for its glibc. It
carries the X11 and keyboard libraries that not every system has, copied
from the build system (`LINUX_LIBRARIES` in `tools/package_unix.py`), so
that system needs them installed (`libxcursor1`, `libxi6`,
`libxkbcommon-x11-0`). `vpk` needs .NET 10 and `mksquashfs`
(`squashfs-tools`). The smoke run needs `libxrandr2`, a Vulkan driver
(`mesa-vulkan-drivers` in CI), and an X server (`xvfb-run`). It checks that
the app loaded the bundled libraries from the package:

```sh
python3 tools/package_unix.py linux target/release/ugurugu artifacts
xvfb-run -a python3 tools/package_smoke_unix.py linux artifacts/*-Linux-x64.AppImage /tmp/ugu-smoke
```

CI builds and tries it, and the release workflow publishes it.
On an arm64 machine, `--runtime linux-arm64` makes a package to try; only
x64 is released.

## Ugurugu 2.x

The C++ and Qt app (2.2.13 and earlier) and its browser build are no longer
in this tree. Their sources and build instructions are at the `v2.2.13` tag.
