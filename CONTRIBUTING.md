# Contributing to Ugurugu

## Licensing of contributions

Ugurugu is released under the GNU General Public License, version 3 or (at
your option) any later version — SPDX identifier `GPL-3.0-or-later`.

Contributions are accepted on the same terms. By opening a pull request you
confirm that:

- you wrote the contribution yourself, or you have the right to submit it
  under this license;
- you license it under `GPL-3.0-or-later`, so the project can keep
  distributing it under that license and under later versions of the GNU GPL
  as they are published;
- you keep the copyright to your own work. Ugurugu asks for no copyright
  assignment.

Inbound contributions therefore carry the same license as outbound releases.
This is what keeps the project able to move to a future version of the GNU
GPL without collecting permission from every past contributor.

## License headers

Every tracked `.rs` and `.js` file outside `third_party/` starts with:

```
// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) <year> <your name>
```

Python, PowerShell and shell scripts start with the same two lines as `#`
comments, after a `#!` line if there is one. New files need them too. CI
fails the `Sources and release metadata` job when a tracked source file is
missing the SPDX identifier.

## Dependencies

A dependency whose license is incompatible with `GPL-3.0-or-later` cannot be
linked in. For Ugurugu 3, `cargo deny` checks crate licenses and advisories
against `deny.toml`, `tools/native_deps.py` rejects crates that build or link
native code not on its approved list, and the package's
`THIRD_PARTY_NOTICES.txt` is generated from `about.toml` by
`tools/third_party_notices.py`. Code or assets that no crate license covers
are added in that script.

## Before you open a pull request

Ugurugu 3 (`apps/`, `crates/`) is the maintained app. The C++ 2.x sources
are at the `v2.2.13` tag.

- Work on a branch. Reproduce a bug and add a failing regression test before
  fixing it. For a rendering change, compare the same input, frame and size
  with eight worker threads. See the [project rules](AGENTS.md).
- Follow the [build and test instructions](BUILDING.md#checks). Include the
  tests you ran and any device or platform you could not check. For a manual
  or README change, run the [documentation checks](BUILDING.md#documentation-and-translations).
  A change to in-app help also needs the application checks.
- Write interface text in `apps/ugurugu/i18n/strings.txt` with Korean,
  Japanese and Simplified Chinese translations, then generate the `.ftl`
  files with `python -X utf8 tools/strings_to_ftl.py`. Do not edit the
  `.ftl` files by hand. For F1 help, connect each paragraph and its commands
  to the appropriate topic in [help.rs](apps/ugurugu/src/ui/help.rs). Check
  search with both shortcut presets. Keep default keys distinct from the
  user's live assignments.
- Update the [user manual](docs/manual/ko/README.md) and [shortcut comparison](docs/manual/ko/shortcuts.md)
  when workflows change. Keep the Korean, English and Japanese READMEs in
  sync. Identify features that require a development build and link people
  using a release to the manual at its tag.
- When changing the toolbar or layer controls, compare the [icon guide](docs/manual/tool-icons.png)
  with the [glyphs](apps/ugurugu/src/icons.rs) and check the [keyboard and drag tests](BUILDING.md#tool-order-panel-dragging-and-layer-controls).
  Check the [two rows of layer buttons](docs/manual/ko/README.md#레이어-상단-버튼)
  in both themes and verify the lock position with multiple layers selected.
  Keep the icon order in the guide aligned with the [default layout](apps/ugurugu/src/layout.rs).
- Use the [documentation index](docs/README.md) to find the design record,
  file format, test evidence and open issues. Document format changes need
  the field name and compatibility rule. When closing a backlog item, remove
  its row and every reference to its ID.
- Record user-visible changes in English in the next
  `release-notes/<version>.en.md` file. End each entry with the relevant
  issue and pull request numbers in parentheses, issues first, as in
  `(#64, #66)`. GitHub links them in the release and adds the list of pull
  requests merged since the previous release.

## Merging a pull request

Wait for the **Quality gate** on the reviewed commit. Maintainers merge
by fast-forwarding `main` with `git push origin <branch>:main`. For stacked
pull requests, retarget the next one to `main` before deleting the branch
it was based on. Verify the resulting commit on `main` before starting
[release verification](BUILDING.md#release-verification).
