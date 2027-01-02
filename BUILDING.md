# Building Ugurugu

Build Ugurugu 3 from the repository root with the Rust version in
[`rust-toolchain.toml`](rust-toolchain.toml). See the [Windows](#ugurugu-3-windows),
[macOS](#ugurugu-3-macos) and [Linux](#ugurugu-3-linux) requirements, the
[checks shared by all platforms](#checks) and the [documentation checks](#documentation-and-translations).

A checkout may contain features ahead of the version in [Cargo.toml](Cargo.toml).
Use a release tag to reproduce a shipped version. The [documentation index](docs/README.md)
links to the current manual and release notes.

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
- [Node.js](https://nodejs.org/) for the download badge and update signing tests

### Build and run

Use a fresh directory for each development session. The settings path is a
file. The recovery and log paths are directories.

```powershell
$run = Join-Path $env:TEMP "ugurugu-$([guid]::NewGuid())"
New-Item -ItemType Directory -Path $run | Out-Null
$env:UGURUGU_SETTINGS_PATH = Join-Path $run "settings.json"
$env:UGURUGU_RECOVERY_PATH = Join-Path $run "recovery"
$env:UGURUGU_LOG_PATH = Join-Path $run "logs"
cargo build --package ugurugu --release --locked
if ($LASTEXITCODE) { throw "Build failed" }
.\target\release\ugurugu.exe
```

The C runtime is linked statically ([Cargo configuration](.cargo/config.toml)),
so the executable runs on a clean Windows installation without the Visual
C++ redistributable.

### Checks

[CI](.github/workflows/ci.yml) runs on pull requests and pushes to `main`.
The **Quality gate** requires the relevant jobs to pass. **Detect changes**
compares a pull request with its base and a push to `main` with the latest
successful run on that branch. Without a comparison base, all checks run.

| What changed | What runs |
| --- | --- |
| Only paths on the static list, including the READMEs, `docs/` and `release-notes/` | License headers, document links, translations, download badge and signing tests, and release metadata |
| In-app help, `strings.txt`, generated Fluent files or any path outside the list | All of the above plus formatting, dependencies, Rust tests and package trials |

#### Documentation and translations

Run these from the repository root. Use `python3` for `python` on macOS and
Linux. Stage new documents and images before checking links so the checker
can see them in the tracked file list.

```powershell
python -X utf8 tools/check_docs.py
python -X utf8 -m unittest tools.test_strings_to_ftl
python -X utf8 tools/strings_to_ftl.py
git status --short -- apps/ugurugu/i18n
node --test .github/scripts/update-download-badge.test.js .github/scripts/sign-updates.test.js
git diff --check
git diff --cached --check
```

[`check_docs.py`](tools/check_docs.py) checks relative links and anchors,
backlog IDs and references to evidence sections. The translation generator
rewrites all four Fluent files from [strings.txt](apps/ugurugu/i18n/strings.txt).
Review and stage the intended changes, then regenerate once more.
`git diff --exit-code -- apps/ugurugu/i18n` should find no unstaged changes.
In CI, regeneration must also leave the checkout clean. The workflow checks
[license headers](CONTRIBUTING.md#license-headers) and nonempty English
release notes for the workspace version.

#### Build and test the application

```powershell
cargo fmt --all --check
cargo deny --locked check bans licenses sources
python -X utf8 tools/native_deps.py
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test --workspace --release --locked
cargo build --package ugurugu --release --locked
```

CI runs Clippy and debug tests on all three platforms, release tests on
Windows and packaging on each platform. GPU tests use WARP on Windows,
Metal on macOS and Mesa's lavapipe on Linux. CI sets `UGU_REQUIRE_ADAPTER=1`
so a missing adapter fails the test. Use `UGU_WORKER_THREADS=8` for
comparable rendering measurements.

[`native_deps.py`](tools/native_deps.py) checks the native dependency
allowlist for each platform. Locally, also run `cargo deny --locked check`
to include advisories. The repository checks advisories weekly and before
a release. See [release verification](#release-verification) for checking
a tag candidate against a fresh registry index.

Check F1 search, shortcut grouping, translations and the Settings layout
with the following tests. They check that the focus outline fits between
tabs and that dropdowns have room above and below each divider.

```sh
cargo test -p ugurugu --locked --bin ugurugu -- ui::help:: ui::keyboard::help_opens ui::settings:: every_shortcut_is_listed setting_controls_leave_padding shortcuts:: i18n::
```

#### Tool order, panel dragging and layer controls

Run this focused suite from the repository root. It uses in-memory egui
frames and the accessibility tree, so it does not open a native window.

```sh
cargo test -p ugurugu --locked --bin ugurugu -- ui::rail:: tool_header_switches tools_fill_two_columns ui::dock:: layout::tests:: tool_order_menu default_drawing_keys airbrush layer_properties_share layer_buttons_stay compact_layer_toggles layer_lock_
```

The tests check that the toolbar header switches between one and two columns,
that 13 tools fit in seven rows at 1152 × 576, and that dropping a tool in the
empty final cell moves it to the end. They cover saved column count and tool
order, pointer and keyboard reordering, tool
cycling, panel and tab drags, resizing, and undoing layer property changes.
They also check that both rows fit between opacity and the list at different panel widths
and display scales, and that selecting multiple layers keeps the lock in place.
See the [earlier workspace verification record](docs/rust/evidence-log.md#3100-이후-작업-공간-검증)
for the tested revision and remaining visual checks.

#### Layer editing and file exchange

Run these [regression tests](docs/rust/evidence.md#165-레이어-편집과-파일-교환-2026-12-14)
to check partial merges, mask targeting, PSD round trips, Sub View, repeated
keystrokes and the accessibility tree for History.

```sh
cargo test -p ugurugu --locked --bin ugurugu -- canvas::merge merge_down_confirms ungroup_availability repeated_shortcuts history_accessibility ui::subview export::psd_tests
cargo test -p ugu-session --locked --lib -- mask_editing_does_not_follow restoring_a_mask
cargo test -p ugu-io --locked --lib -- psd_composite reference_
```

The PSD tests read back both the layers and the composite image. Testing
with another editor and listening to a screen reader are separate manual
checks.

#### Gradient layers

Run the [gradient regression tests](docs/rust/evidence.md#167-그라데이션-레이어-2026-12-16)
to compare drag previews with full renders and check editing after reopening,
undo, playback and onion skin updates.

```sh
cargo test --locked -p ugurugu -p ugu-session -p ugu-render --lib --bins -- gradient drawing_or_filling_pauses
```

#### Local checks without opening a native window

On macOS, the full workspace suite includes
[`dialog_owner`](crates/ugu-platform/tests/dialog_owner.rs). It creates a
window and presents an open panel on the main thread. Leave this test to
a dedicated desktop runner when working on a developer's Mac. The following
commands run libraries, binaries, the render regression test and doctests
in both profiles. Metal, clipboard and local IPC tests still need OS access.

```sh
run_dir=$(mktemp -d)
export UGURUGU_SETTINGS_PATH="$run_dir/settings.json"
export UGURUGU_RECOVERY_PATH="$run_dir/recovery"
export UGURUGU_LOG_PATH="$run_dir/logs"
export UGU_WORKER_THREADS=8 UGU_REQUIRE_ADAPTER=1
cargo test --workspace --locked --lib --bins --test regression --no-fail-fast
cargo test --workspace --locked --doc
cargo test --workspace --locked --release --lib --bins --test regression --no-fail-fast
cargo test --workspace --locked --release --doc
```

Use Windows Sandbox for screenshots, focus checks or synthetic pointer
input. The [GUI steps](tools/sandbox/gui.ps1) below check F1 and the layer
panel. The layer check adds a layer, opens **More layer commands** to
choose **Duplicate layer**, merges down and deletes the layer. It checks
the names in the panel after each action.

```powershell
cargo build --release --locked -p ugurugu -p ugu-doc
if ($LASTEXITCODE) { throw "Build failed" }
$work = Join-Path $env:TEMP "ugu-gui-$([guid]::NewGuid())"
.\tools\sandbox\prepare.ps1 -Work $work -Scenario gui -Only 'Help window','Layer buttons'
Start-Process (Join-Path $work "sandbox.wsb")
```

Read `out/results.md` under the new work directory. Before starting another
Sandbox, run `wsb list` and stop the completed instance with
`wsb stop --id <id>`.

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

### Release verification

Pushing a `v3.*` tag starts the [release workflow](.github/workflows/release-3.yml).
CI on `main` must have passed for that exact commit. The release workflow
checks advisories and tries all three packages. It relies on the test runs
from CI. Before pushing the tag, run `cargo deny --locked check advisories` on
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

The publish job uses the GitHub environment `update-signing`, restricted to
`v3.*` tags. Its `UGURUGU_UPDATE_SIGNING_KEY` secret is a base64-encoded
Ed25519 private key in PKCS #8 DER format. Keep a separate backup. The
[signing script](.github/scripts/sign-updates.js) checks the key against
the [public key in the app](apps/ugurugu/src/update-key.txt), checks the
three package lists against the built packages and signs the channel,
version, file name and SHA-256 of each. The job uploads packages and
`.nupkg.sig` files before changing the lists. The app checks the signature
before offering an update and Velopack checks the downloaded bytes.
Changing the key requires a transition release signed with the old key.

After publication, check that the [latest release](https://github.com/nyabi-gh/Ugurugu/releases/latest)
is the intended tag and that the three installer links in each README match its assets.
On the [updates release](https://github.com/nyabi-gh/Ugurugu/releases/tag/updates),
check that each platform’s `releases.*.json` lists the new version and points
to an uploaded package with its matching `.nupkg.sig`. Compare its `FileName`, `Size` and `SHA256` with the
GitHub asset name, byte count and SHA-256 digest. Record the commit, CI runs
and publication checks in
[the release log](docs/rust/evidence-log.md).

Keep the tag in place if release verification fails. A `v3.*` tag cannot
be moved. Fix the dependency on a branch and release the next version
after CI passes on all platforms. Verify publication and all three download
artifacts on the release page. See the [3.9.1 failure and follow-up](docs/rust/evidence-log.md#391-출시-확인)
and the [3.11.0 release record](docs/rust/evidence-log.md#3110-출시-확인).

## Ugurugu 3 (macOS)

Releases include a macOS version from 3.6.3. It builds on Apple Silicon
with macOS 14 or later, [rustup](https://rustup.rs/), Xcode or its command
line tools, and Python 3. The checks are the ones above, with `python3` for `python`.

```sh
cargo build --package ugurugu --release --locked
python3 -X utf8 tools/macos_app.py target/release/ugurugu target/release
```

`tools/macos_app.py` makes an ad-hoc signed `Ugurugu 3.app` with the icon and
the `.ugurugu` document type, and macOS then takes it as the app for those
files. Finder and the Dock start it without your shell's variables, so give
a development run its own settings, recovery and log folders through `open`:

```sh
run_dir=$(mktemp -d)
open --env "UGURUGU_SETTINGS_PATH=$run_dir/settings.json" \
  --env "UGURUGU_RECOVERY_PATH=$run_dir/recovery" \
  --env "UGURUGU_LOG_PATH=$run_dir/logs" \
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
run_dir=$(mktemp -d)
UGURUGU_SETTINGS_PATH="$run_dir/settings.json" \
UGURUGU_RECOVERY_PATH="$run_dir/recovery" \
UGURUGU_LOG_PATH="$run_dir/logs" \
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

The paths in the example keep the session apart from the installed app’s
`~/.config/ugurugu/3` and `~/.local/state/ugurugu/3`.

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
