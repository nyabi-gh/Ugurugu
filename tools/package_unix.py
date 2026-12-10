# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Nyabi (nyabi-gh)

"""Stages a macOS or Linux 3.x build with its licenses and packs it with
Velopack, as tools/package_windows.ps1 does for Windows.

    python3 tools/package_unix.py macos target/release/ugurugu artifacts
    python3 tools/package_unix.py linux target/release/ugurugu artifacts

The package ID is Ugurugu3 on every OS; the channel is the runtime, so each
OS and architecture has its own list in the one update feed. Velopack adds
its updater to the macOS bundle and signs it all again, so the signature
covers what ships; the bundle then goes into a disk image. Without
`--sign-identity` the bundle is signed ad hoc and the disk image is unsigned.
With a Developer ID and `--notary-profile` (a `xcrun notarytool
store-credentials` profile), Velopack notarizes the bundle and this script
notarizes the disk image
(docs/rust/decisions.md section 10).
`--version` and `--release-notes` make a later version of the same build,
for trying an update from a local feed (`UGURUGU_UPDATE_FEED`).
"""

import argparse
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

import macos_app
import third_party_notices

ROOT = pathlib.Path(__file__).resolve().parent.parent
TITLE = "Ugurugu 3"
PACK_ID = "Ugurugu3"
AUTHORS = "nyabi-gh"
TARGETS = {
    "macos": {"osx-arm64": "aarch64-apple-darwin"},
    "linux": {
        "linux-x64": "x86_64-unknown-linux-gnu",
        # For trying the package in an arm64 container; not released.
        "linux-arm64": "aarch64-unknown-linux-gnu",
    },
}
# What the app opens at run time on X11 and Wayland that AppImage's
# excludelist does not count on every system, and what those need in turn:
# the AppImage carries them in `lib`, where the executable's RPATH looks
# first (apps/ugurugu/build.rs). Without them the app ended at start on
# systems that lack them (docs/rust/decisions.md section 10).
LINUX_LIBRARIES = [
    "libXcursor.so.1",
    "libXext.so.6",
    "libXfixes.so.3",
    "libXi.so.6",
    "libXrender.so.1",
    "libxcb-xkb.so.1",
    "libxkbcommon-x11.so.0",
    "libxkbcommon.so.0",
]
# What those may need from the system: on AppImage's excludelist.
LINUX_SYSTEM = {"libc.so.6", "libX11.so.6", "libxcb.so.1", "ld-linux-x86-64.so.2", "ld-linux-aarch64.so.1"}
MULTIARCH = {
    "x86_64-unknown-linux-gnu": "x86_64-linux-gnu",
    "aarch64-unknown-linux-gnu": "aarch64-linux-gnu",
}
# The names on the release page; Velopack names them by package ID alone.
SHOWN = {
    "osx-arm64": "macOS-arm64",
    "linux-x64": "Linux-x64",
    "linux-arm64": "Linux-arm64",
}


def run(*command: str | pathlib.Path) -> None:
    subprocess.run([str(part) for part in command], check=True)


def notices(target: str, output: pathlib.Path) -> None:
    run(sys.executable, "-X", "utf8", ROOT / "tools" / "third_party_notices.py", target, output)


def expect(found: list[str], expected: list[str], what: str) -> None:
    if sorted(found) != sorted(expected):
        raise SystemExit(f"{what} differ from the expected list: {', '.join(sorted(found))}")


def files_under(folder: pathlib.Path) -> list[str]:
    return [path.relative_to(folder).as_posix() for path in folder.rglob("*") if path.is_file()]


def stage_macos(executable: pathlib.Path, staging: pathlib.Path, version: str, target: str) -> pathlib.Path:
    notices(target, staging / "THIRD_PARTY_NOTICES.txt")
    app = macos_app.make(
        executable,
        staging,
        version,
        {
            "LICENSE.txt": ROOT / "LICENSE",
            "THIRD_PARTY_NOTICES.txt": staging / "THIRD_PARTY_NOTICES.txt",
        },
    )
    expect(
        files_under(app),
        [
            "Contents/Info.plist",
            "Contents/MacOS/ugurugu",
            "Contents/Resources/LICENSE.txt",
            "Contents/Resources/THIRD_PARTY_NOTICES.txt",
            f"Contents/Resources/{macos_app.ICON}",
            "Contents/_CodeSignature/CodeResources",
        ],
        "Bundle files",
    )
    return app


def make_disk_image(portable: pathlib.Path, image: pathlib.Path, args: argparse.Namespace) -> None:
    with tempfile.TemporaryDirectory(prefix="ugurugu-dmg-") as folder:
        contents = pathlib.Path(folder) / "contents"
        # The bundle Velopack signed and stapled, as its portable zip holds it.
        run("ditto", "-x", "-k", portable, contents)
        (contents / "Applications").symlink_to("/Applications")
        image.unlink(missing_ok=True)
        run(
            "hdiutil", "create",
            "-volname", TITLE,
            "-srcfolder", contents,
            "-fs", "HFS+",
            "-format", "ULFO",
            image,
        )
    if args.sign_identity == "-":
        return
    keychain = ["--keychain", args.keychain] if args.keychain else []
    run("codesign", "-s", args.sign_identity, "--timestamp", *keychain, image)
    if args.notary_profile:
        run(
            "xcrun", "notarytool", "submit", image,
            "--keychain-profile", args.notary_profile,
            *keychain,
            "--wait",
        )
        run("xcrun", "stapler", "staple", image)


def needed(library: pathlib.Path) -> list[str]:
    dynamic = subprocess.run(["readelf", "-d", str(library)], check=True, capture_output=True, encoding="utf-8").stdout
    return [line.split("[", 1)[1].split("]", 1)[0] for line in dynamic.splitlines() if "(NEEDED)" in line]


def library_notice(library: pathlib.Path) -> str:
    """The copyright file of the Debian package that installed `library`."""
    owner = subprocess.run(["dpkg", "-S", str(library)], check=True, capture_output=True, encoding="utf-8").stdout
    package = owner.split(":", 1)[0]
    copyright = pathlib.Path("/usr/share/doc") / package / "copyright"
    return third_party_notices.section(
        f"{library.name} ({package})",
        "From the build system's package, carried in the AppImage's lib folder.\n\n"
        + third_party_notices.read(copyright),
    )


def stage_linux(executable: pathlib.Path, staging: pathlib.Path, target: str) -> pathlib.Path:
    folder = staging / "app"
    folder.mkdir()
    shutil.copy2(executable, folder / "ugurugu")
    shutil.copy2(ROOT / "LICENSE", folder / "LICENSE.txt")
    notices(target, folder / "THIRD_PARTY_NOTICES.txt")
    (folder / "lib").mkdir()
    system = pathlib.Path("/usr/lib") / MULTIARCH[target]
    parts = []
    for name in LINUX_LIBRARIES:
        library = (system / name).resolve(strict=True)
        missing = set(needed(library)) - set(LINUX_LIBRARIES) - LINUX_SYSTEM
        if missing:
            raise SystemExit(f"{name} needs what the AppImage neither carries nor counts on: {', '.join(sorted(missing))}")
        shutil.copy2(library, folder / "lib" / name)
        parts.append(library_notice(library))
    with open(folder / "THIRD_PARTY_NOTICES.txt", "a", encoding="utf-8", newline="\n") as notices_file:
        notices_file.write("\n\n" + "\n\n".join(parts))
    expected = ["LICENSE.txt", "THIRD_PARTY_NOTICES.txt", "ugurugu", *(f"lib/{name}" for name in LINUX_LIBRARIES)]
    expect(files_under(folder), expected, "Staged files")
    return folder


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("system", choices=TARGETS)
    parser.add_argument("executable", type=pathlib.Path)
    parser.add_argument("output", type=pathlib.Path)
    parser.add_argument("--runtime", help="Velopack runtime; the first of the system's by default")
    parser.add_argument("--vpk", default="vpk")
    parser.add_argument("--version")
    parser.add_argument("--release-notes", type=pathlib.Path)
    parser.add_argument("--sign-identity", default="-", help="macOS signing identity; ad hoc by default")
    parser.add_argument("--notary-profile", help="notarytool keychain profile; needs --sign-identity")
    parser.add_argument("--keychain", help="keychain holding the identity and the profile")
    args = parser.parse_args()
    if args.notary_profile and args.sign_identity == "-":
        raise SystemExit("--notary-profile needs a Developer ID in --sign-identity")
    if args.system == "linux" and sys.platform != "linux":
        raise SystemExit("The Linux package carries the build system's libraries: make it on Linux")

    runtimes = TARGETS[args.system]
    runtime = args.runtime or next(iter(runtimes))
    if runtime not in runtimes:
        raise SystemExit(f"{args.system} runtimes: {', '.join(runtimes)}")
    version = args.version or macos_app.version()
    release_notes = args.release_notes or ROOT / "release-notes" / f"{version}.en.md"
    if not release_notes.is_file():
        raise SystemExit(f"Missing release notes: {release_notes}")

    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="ugurugu-package-") as folder:
        staging = pathlib.Path(folder)
        pack = [
            args.vpk,
            "pack",
            "--packId", PACK_ID,
            "--packVersion", version,
            "--packTitle", TITLE,
            "--packAuthors", AUTHORS,
            "--mainExe", "ugurugu",
            "--releaseNotes", release_notes,
            "--runtime", runtime,
            "--channel", runtime,
            "--delta", "None",
            "--outputDir", args.output,
        ]
        if args.system == "macos":
            app = stage_macos(args.executable, staging, version, runtimes[runtime])
            pack += [
                "--packDir", app,
                # Only the bundle is released, in a disk image: a `.pkg`
                # asks for an administrator and installs the app as root,
                # where the updater cannot replace it (hypothesis).
                "--noInst",
                "--signAppIdentity", args.sign_identity,
                "--signEntitlements", ROOT / "resources" / "macos" / "Ugurugu.entitlements",
            ]
            if args.notary_profile:
                pack += ["--notaryProfile", args.notary_profile]
            if args.keychain:
                pack += ["--keychain", args.keychain]
        else:
            app = stage_linux(args.executable, staging, runtimes[runtime])
            pack += [
                "--packDir", app,
                "--icon", ROOT / "resources" / "icons" / "Ugurugu.png",
                "--categories", "Graphics;2DGraphics;",
            ]
        run(*pack)

    shown = SHOWN[runtime]
    if args.system == "macos":
        # Only the disk image is released; updates come from the nupkg.
        portable = args.output / f"{PACK_ID}-{runtime}-Portable.zip"
        released = args.output / f"Ugurugu-{version}-{shown}.dmg"
        make_disk_image(portable, released, args)
        portable.unlink()
    else:
        released = args.output / f"Ugurugu-{version}-{shown}.AppImage"
        os.replace(args.output / f"{PACK_ID}-{runtime}.AppImage", released)
    print(released)


if __name__ == "__main__":
    main()
