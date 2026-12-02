# Ugurugu

Ugurugu 3 is a Rust drawing and animation app for Windows x64, macOS, and Linux.
The C++ 2.x app is no longer in the tree; read it at the `v2.2.13` tag via `git show v2.2.13:<path>`.
Treat 2.x as behavioral reference only: choose 3.x designs from measurements and record departures in `docs/rust/decisions.md`.

## Workspace map

- `apps/ugurugu`: Desktop app UI (`egui`, `winit`, `wgpu`) and localization (`i18n/strings.txt`).
- `crates/ugu-core`: Document model, layer tree, validated ops, history, motion, selection, and text outlines.
- `crates/ugu-session`: Open document editing state, active stroke, tools, and undo commit boundary.
- `crates/ugu-render`: `RenderPlan`, CPU/GPU (`wgpu`, `vello_cpu`) compositing, and presentation.
- `crates/ugu-text`: Placed text layout (`parley`) and flattened glyph outlines (`skrifa`, `kurbo`).
- `crates/ugu-io`: `.ugurugu` persistence, 2.x `.ugu` import, and PNG/JPEG/GIF/WebP export.
- `crates/ugu-platform-types`: OS-agnostic platform types shared across crates.
- `crates/ugu-platform`: OS service facade dispatching to `ugu-win` on Windows and internal `macos`/`linux` modules. Nothing above `ugu-platform` may name an OS crate directly, except the measurement binaries in `tools/`.
- `crates/ugu-win`: Windows-only input and OS services (`#![cfg(windows)]`); GPU presentation stays in `ugu-render`.
- `tools/`: Rust measurement binaries (`ugu-doc`, `render-bench`, `latency-probe`) and Python/PowerShell check, probe, sandbox, and packaging scripts.

## Invariants

- Canvas, playback, and export evaluate one `RenderPlan`. At full size, canvas and export must be pixel-identical; playback may render smaller or with fewer samples (`docs/rust/decisions.md` section 2). Treat anything that can break this as a correctness bug, not a quality trade-off.
- Performance takes priority over memory; loose memory budgets are acceptable for large documents. Judge speed at 8 worker threads (`UGU_WORKER_THREADS=8`, `ugu-doc render <file> 8`) so gains hold on smaller PCs.
- Numbers in docs, commits, and reports must come from measurements with identical before/after methods. Write unmeasured causes or mechanisms as hypotheses.
- `third_party/fearless_simd` patches out NEON FMA so ARM renders the same bytes as x86. Preserve cross-architecture determinism when touching rendering or dependencies.

## Docs

- `docs/README.md` is the map. Put decisions and departures in `docs/rust/decisions.md`, measurements in `docs/rust/evidence.md`, and open work in `docs/rust/backlog.md`, keeping each fact in one place.
- Closing a backlog item requires deleting its row and every mention of its `B3-nn` ID across the tree; `tools/check_docs.py` fails CI on dangling IDs or untracked relative Markdown links.
- Docs can drift from code; verify claims in code before relying on or repeating them.

## Changes and CI

- Toolchain and lints: Rust `1.99.0` (`rust-toolchain.toml`), edition `2024`, `unsafe_op_in_unsafe_fn = "deny"`, exact-pinned workspace dependencies (`=x.y.z`), and `clippy::all` with `-D warnings` in CI.
- Dependencies and licenses: License is `GPL-3.0-or-later`. Every tracked `.rs`, `.js`, `.py`, `.ps1`, and `.sh` file outside `third_party/` must carry `SPDX-License-Identifier: GPL-3.0-or-later` in its first 3 lines. Respect `deny.toml` and `tools/native_deps.py`.
- Fix root causes, not symptoms. Do not ship guards, clamps, retries, sleeps, special cases, or swallowed errors that hide a bug. If the root cause cannot be fixed in this change, state so and log it in `docs/rust/backlog.md`.
- Write a regression test that fails before the fix.
- Commit messages and PR bodies must contain no trailers or AI attribution: no `Co-Authored-By`, session links, or "Generated with" lines, even if a tool adds them by default.
- Work on a branch, including release prep. PRs merge by fast-forwarding `main` (`git push origin <branch>:main`) after CI passes; stack and merge dependent PRs in order. Rulesets require a passing "Quality gate" on `main`, and `v3.*` tags cannot be moved or deleted (`docs/rust/decisions.md` section 10).
- Before committing, run the checks in [BUILDING.md](BUILDING.md#checks), including `cargo test --workspace --release --locked`, `python -X utf8 tools/check_docs.py`, and the i18n check. Read command output before committing; commit in a separate step or chain with `&&` without pipes that hide exit status.
- Keep cross-platform compatibility in mind: CI runs clippy, tests, and packaging on Windows, macOS, and Linux, and runs the tests with `UGU_REQUIRE_ADAPTER=1` so GPU tests fail instead of skipping.
- Interface text, release notes, and license headers follow [CONTRIBUTING.md](CONTRIBUTING.md#before-you-open-a-pull-request): edit `apps/ugurugu/i18n/strings.txt` with Korean, Japanese, and Simplified Chinese, regenerate `.ftl` via `python -X utf8 tools/strings_to_ftl.py` without editing `.ftl` by hand, and log user-visible changes in `release-notes/<next version>.en.md`.
- Keep comments limited to what the code cannot express.
- Non-doc changes trigger full Windows, macOS, and Linux CI and packaging jobs. Docs-only skip paths are defined in the Detect changes job of `.github/workflows/ci.yml`, so group related code changes into few PRs.

## Running and GUI verification

- Isolate development runs from an installed Ugurugu using `UGURUGU_SETTINGS_PATH`, `UGURUGU_RECOVERY_PATH`, and `UGURUGU_LOG_PATH`.
- Run GUI checks needing screenshots, window focus, or synthetic pen/pointer input inside Windows Sandbox via `tools/sandbox/prepare.ps1 -Work <new folder> -Scenario gui -Only '<step>'`. On the developer desktop, inspect process state, logs, and files only.
- Always stop a finished Sandbox with `wsb stop --id <id from wsb list>` before starting the next; using `Stop-Process` leaves the VM behind and blocks subsequent scripts.

## Shell on Windows

- Write Windows paths with forward slashes (`C:/Users/...`) when passing paths to cross-platform tools, and run Python scripts with `python -X utf8`.
- In Git Bash, backslash escapes inside heredocs fed to inline Python become literal control characters in output files; write edit scripts to a file instead.
