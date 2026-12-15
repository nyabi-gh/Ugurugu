# Security policy

Ugurugu reads projects, brush presets and images supplied by other people.
Please report security problems through the [private reporting channels](#reporting-a-vulnerability)
below.

## Supported versions

Only the latest 3.x release, for Windows, macOS and Linux, is supported.
Ugurugu updates itself, and fixes ship in the next release rather than as
patches to older versions.
2.x, including 2.2.13 for macOS, gets no more releases.

| Version | Supported |
| --- | --- |
| [Latest 3.x release](https://github.com/nyabi-gh/Ugurugu/releases/latest) | Yes |
| 2.x and older 3.x | No — please update first |

Check **Help → Check for updates…** to confirm you are on the latest version
before reporting.

## Reporting a vulnerability

**Keep security reports and reproducing files private.** Files uploaded to
a public issue are accessible to anyone.

- [Open a private security advisory](https://github.com/nyabi-gh/Ugurugu/security/advisories/new)
  on GitHub. This is the preferred channel for discussing the report and
  coordinating the fix.
- You can also email <nyabi@tb.pro> with `Ugurugu security` in the subject.

Please include the operating system, version or development commit, and the
smallest file or set of steps that reproduces the problem. Mention how you
opened the file, for example through Open, Insert image or Sub View.
Explain the impact, such as memory corruption, access to files outside the
document or code execution. Attach any reproducing file to the private
advisory.

## What to expect

Ugurugu is maintained by one person, so please read these as honest intentions
rather than a contractual SLA:

- an acknowledgement within 7 days;
- an assessment, and whether a fix is planned, within 30 days;
- a fix in the next release once one is ready.

You will be credited in the advisory and the release notes unless you ask not
to be. There is no bug bounty — the project has no funding for one.

Please give the fix a chance to ship before disclosing publicly. If a report
goes unanswered past the windows above, disclosing is a reasonable response and
not something you need permission for.

## In scope

- Memory corruption, code execution or access to files outside the document
  when opening a `.ugurugu` project, importing a 2.x `.ugu` project or
  loading a `.ugurugu-tools` preset or image. This includes
  [PSD import](crates/ugu-io/src/psd.rs) and images opened in
  [Sub View](apps/ugurugu/src/ui/subview.rs).
- Anything that lets a crafted file or a network position influence what the
  built-in updater installs.
- Recovery, autosave, or export writing outside the folder the user chose,
  including through a path taken from a file.
- Exposure of file contents or paths to another program or another user on the
  same machine.

## Out of scope

- Attacks that already require the ability to run code as your user account, or
  to write to Ugurugu's installation directory. At that point the machine is
  compromised regardless of Ugurugu.
- A plain crash or hang with no memory-safety consequence. Those are welcome as
  ordinary [issues](https://github.com/nyabi-gh/Ugurugu/issues).
- Unfixed vulnerabilities in a dependency such as wgpu, egui, Vello, the image
  crates, libwebp, rustls or Velopack. Report those upstream — but do tell us
  if Ugurugu ships an affected version, and we will bump it. Shipped versions
  are listed in `THIRD_PARTY_NOTICES.txt` in the installed app and pinned in
  `Cargo.lock`.
- The unrecognized-app warning Windows shows for the installer, and anything
  else that follows from the project not buying a code-signing certificate.
  This is a known cost tradeoff, not an oversight.
- Reports from an automated scanner with no explanation of the impact on
  Ugurugu.
