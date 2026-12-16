# Ugurugu 3

Ugurugu is a Rust drawing and animation app for Windows x64, macOS and Linux.
Use [the documentation map](docs/README.md) for the relevant design, format,
benchmark or release record. Use `v2.2.13` only as a behavioral reference and
record intentional departures in [decisions](docs/rust/decisions.md).

## Deliver and verify

Work on a branch, including release prep. Identify what the user should be able
to do and what observation would prove it. Follow that path through the app.
For bugs, reproduce the failure with a regression test, fix the cause and run
the same test again. Check adjacent behavior likely to regress.

| Change | Evidence to collect |
| --- | --- |
| Editing or file format | Check the resulting document and relevant undo/redo, save/reopen or compatibility paths. |
| Rendering | Canvas, playback and export share one `RenderPlan`. Compare full-size canvas and export pixels for the same input and frame. Only playback may reduce resolution or samples. Preserve cross-architecture bytes, including the NEON FMA change in `third_party/fearless_simd`. |
| Performance | Prioritize speed over memory. Compare identical workloads before and after with `UGU_WORKER_THREADS=8`. Distinguish measured effects from hypotheses. |
| Interface | Exercise affected input paths and states. Follow the [UI, translation and release notes checklist](CONTRIBUTING.md#before-you-open-a-pull-request). |

Use `ugu-platform` for OS services. Direct OS dependencies belong only in
`ugu-platform`, `ugu-win`, GPU presentation in `ugu-render` and measurement tools.

Isolate dev runs with `UGURUGU_SETTINGS_PATH`, `UGURUGU_RECOVERY_PATH` and
`UGURUGU_LOG_PATH`. On the developer desktop inspect only process state, logs
and files. Use [Windows Sandbox](BUILDING.md#local-checks-without-opening-a-native-window)
for screenshots, focus or simulated pointer input. Stop each VM with
`wsb stop --id <id>` before starting another.

Before committing, run the [checks for the changed paths](BUILDING.md#checks)
and verify exit codes. Follow [contribution requirements](CONTRIBUTING.md)
for licensing, dependencies, documentation and merging. Pin workspace dependencies
to exact versions (`=x.y.z`). Keep commits and PRs
free of trailers and AI attribution. Never move a published `v3.*` tag.

Report the observable result, supporting checks and remaining gaps. Identify
untested platforms and devices. Log deferred defects in the [backlog](docs/rust/backlog.md).
