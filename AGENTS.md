# Ugurugu

Ugurugu 3 is a Rust drawing and animation app for Windows x64, macOS, and Linux.
The C++ 2.x app is no longer in the tree; read it via `git show v2.2.13:<path>` as behavioral reference only, and record 3.x departures in `docs/rust/decisions.md`.

## Workspace map

- `apps/ugurugu`: Desktop UI (`egui`, `winit`, `wgpu`) and localization (`i18n/strings.txt`).
- `crates/ugu-core`: Document model, layer tree, validated ops, history, motion, selection, and text outlines.
- `crates/ugu-session`: Open document editing state, active stroke, tools, and undo commit boundary.
- `crates/ugu-render`: `RenderPlan`, CPU/GPU (`wgpu`, `vello_cpu`) compositing, and presentation.
- `crates/ugu-text`: Placed text layout (`parley`) and flattened glyph outlines (`skrifa`, `kurbo`).
- `crates/ugu-io`: `.ugurugu` persistence, 2.x `.ugu` import, and PNG/JPEG/GIF/WebP export.
- `crates/ugu-platform-types`: OS-agnostic platform types shared across crates.
- `crates/ugu-platform`: OS service facade dispatching to `ugu-win` on Windows and internal `macos`/`linux` modules.
- `crates/ugu-win`: Windows-only input and OS services (`#![cfg(windows)]`); GPU presentation stays in `ugu-render`.
- `tools/`: Measurement binaries (`ugu-doc`, `render-bench`, `latency-probe`) and check, probe, sandbox, and packaging scripts.

## Mandatory constraints

### Invariants

- `apps/ugurugu` and crates above `ugu-platform` use the facade for OS services. Only `ugu-platform`, `ugu-win`, `ugu-render` (OS GPU presentation, including DXGI), and measurement binaries in `tools/` may name OS crates directly.
- Canvas, playback, and export evaluate one `RenderPlan`. At full size, canvas and export must be pixel-identical; playback may render smaller or with fewer samples (`docs/rust/decisions.md` section 2). Any violation is a correctness bug.
- Performance takes priority over memory; judge speed at 8 worker threads (`UGU_WORKER_THREADS=8`, `ugu-doc render <file> 8`).
- Numbers in docs, commits, and reports must come from identical before/after measurements; mark unmeasured causes as hypotheses.
- `third_party/fearless_simd` disables NEON FMA so ARM renders the same bytes as x86; preserve cross-architecture determinism when touching rendering or dependencies.

### Changes and CI

- Toolchain and lints: Rust `1.99.0` (`rust-toolchain.toml`), edition `2024`, `unsafe_op_in_unsafe_fn = "deny"`, exact-pinned workspace deps (`=x.y.z`), and `clippy::all -D warnings`.
- License and deps: `GPL-3.0-or-later`; every tracked source/script file outside `third_party/` needs the SPDX header in its first 3 lines ([CONTRIBUTING.md](CONTRIBUTING.md#license-headers)). Respect `deny.toml` and `tools/native_deps.py`.
- Root causes and tests: Fix root causes, not symptoms (no hiding guards, clamps, retries, sleeps, special cases, or swallowed errors); if out of scope, state so and log it in `docs/rust/backlog.md`. Add a regression test that fails before the fix. Keep comments limited to what code cannot express.
- Branches, commits, and PRs: Work on a branch, including release prep. No commit/PR trailers or AI attribution (`Co-Authored-By`, session links, "Generated with"). Merge PRs by fast-forwarding `main` (`git push origin <branch>:main`) after CI passes; for stacked PRs, retarget the next PR (`gh pr edit <n> --base main`) before deleting the merged base branch so GitHub does not close it. Rulesets require passing "Quality gate" on `main`; `v3.*` tags are immutable (`docs/rust/decisions.md` section 10).
- Checks and CI: Run [BUILDING.md](BUILDING.md#checks) checks before committing (including `cargo test --workspace --release --locked`, `python -X utf8 tools/check_docs.py`, and the i18n check) and read output without hiding exit status behind pipes. CI runs Windows/macOS/Linux with `UGU_REQUIRE_ADAPTER=1`. Changes limited to docs (including `third_party/README.md`), `tools/sandbox/*`, `tools/check_docs.py`, `tools/strings_to_ftl.py`, and the `.github/` issue and PR templates skip full Rust builds and packaging when a comparison base is available (see `Detect changes` in `.github/workflows/ci.yml`). Group related code changes into few PRs.
- i18n and release notes: Follow [CONTRIBUTING.md](CONTRIBUTING.md#before-you-open-a-pull-request) — edit `apps/ugurugu/i18n/strings.txt` (ko/ja/zh-Hans), regenerate `.ftl` via `python -X utf8 tools/strings_to_ftl.py` (never edit `.ftl` by hand), and log user-visible changes in `release-notes/<next version>.en.md`.
- Docs: Keep each fact in one place and verify claims in code before relying on them. Closing a backlog item requires deleting its row and every `B3-nn` reference across the tree. `tools/check_docs.py` checks backlog IDs, relative Markdown links and anchors, and evidence section references.

### Running and GUI verification

- Isolate dev runs with `UGURUGU_SETTINGS_PATH`, `UGURUGU_RECOVERY_PATH`, and `UGURUGU_LOG_PATH`.
- Run GUI checks needing screenshots, window focus, or synthetic pointer input in Windows Sandbox via `tools/sandbox/prepare.ps1 -Work <new folder> -Scenario gui -Only '<step>'`. On the developer desktop, inspect process state, logs, and files only.
- Stop finished Sandboxes with `wsb stop --id <id from wsb list>` before starting the next (`Stop-Process` leaves the VM behind).

### Shell on Windows

- Pass forward slashes (`C:/Users/...`) to cross-platform tools and run Python with `python -X utf8`.
- In Git Bash, backslash escapes inside heredocs fed to inline Python become literal control characters; write edit scripts to a file instead.

## Task routing and references

Start at [docs/README.md](docs/README.md) for the full documentation map.

- Document format and operations: [docs/rust/adr-operations-and-format.md](docs/rust/adr-operations-and-format.md).
- Design rationale and departures from 2.x: [docs/rust/decisions.md](docs/rust/decisions.md).
- Active benchmarks and methodology: [docs/rust/evidence.md](docs/rust/evidence.md).
- Historical release and Sandbox logs: [docs/rust/evidence-log.md](docs/rust/evidence-log.md).
- Open work and release gates: [docs/rust/backlog.md](docs/rust/backlog.md).
- Build and checks: [BUILDING.md](BUILDING.md). PR checklist, SPDX, and i18n: [CONTRIBUTING.md](CONTRIBUTING.md).
