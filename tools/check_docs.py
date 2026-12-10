# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Nyabi (nyabi-gh)
"""Fails when the docs point at something that is not there.

- A relative link or image in a tracked Markdown file must name a tracked
  file or folder. Markdown fragments must name a heading anchor.
- Every backlog ID (B3-nn) mentioned anywhere in the tree must be a row of
  docs/rust/backlog.md, and every row must be there once.
- Numbered evidence references must point to sections in the file they name.

Release notes are left alone: they describe the tree as it was.
"""

import posixpath
import re
import subprocess
import sys
import unicodedata
from collections import Counter
from collections.abc import Iterator
from html import unescape
from pathlib import Path, PurePosixPath
from urllib.parse import unquote

BACKLOG = "docs/rust/backlog.md"
LINK = re.compile(r"\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)|(?:href|src)=\"([^\"]+)\"")
ID = re.compile(r"(?<![A-Za-z0-9_-])B3-\d+(?!\d)")
ROW = re.compile(r"^\|\s*(B3-\d+)\s*\|", re.MULTILINE)
FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})(.*)$")
HEADING = re.compile(r"^ {0,3}#{1,6}[ \t]+(.*?)(?:[ \t]+#+)?[ \t]*$")
SETEXT = re.compile(r"^ {0,3}(?:=+|-+)[ \t]*$")
EVIDENCE_HEADING = re.compile(r"^## ([0-9]+)\.")
# A section item is one number or one range. Dotted versions and ISO dates
# can follow a file name in prose without being section references.
SECTION_NUMBER = r"(?!(?:[0-9]{4}-[0-9]{2}(?![0-9])))[0-9]+(?![0-9]|\.[0-9])"
SECTION_ITEM = rf"{SECTION_NUMBER}(?:[ \t]*[–-][ \t]*{SECTION_NUMBER})?"
EVIDENCE_REF = re.compile(
    r"(?<![A-Za-z0-9_.-])(?P<file>evidence(?:-log)?\.md)`?[ \t]+"
    r"(?:sections?[ \t]+)?"
    rf"(?P<sections>{SECTION_ITEM}(?:[ \t]*[·,][ \t]*{SECTION_ITEM})*)"
    r"(?:[ \t]*절|(?![0-9A-Za-z_/]|[ \t]*[·–-][ \t]*[0-9]))"
)


def tracked(root: Path) -> list[str]:
    out = subprocess.run(
        ["git", "ls-files", "-z"], cwd=root, check=True, capture_output=True
    ).stdout
    return [p for p in out.decode("utf-8").split("\0") if p]


def unfenced(text: str) -> Iterator[tuple[int, str]]:
    fence = ""
    for number, line in enumerate(text.splitlines(), 1):
        match = FENCE.match(line)
        if fence:
            if match:
                marker, rest = match.groups()
                if marker[0] == fence[0] and len(marker) >= len(fence) and not rest.strip():
                    fence = ""
        elif match and (match[1][0] == "~" or "`" not in match[2]):
            fence = match[1]
        else:
            yield number, line


def heading_anchors(lines: list[tuple[int, str]]) -> set[str]:
    anchors = set()
    suffixes = Counter()
    previous = ""
    previous_number = 0
    for number, line in lines:
        heading = HEADING.match(line)
        if heading:
            title = heading[1]
        elif SETEXT.fullmatch(line) and previous and number == previous_number + 1:
            title = previous
        else:
            previous = "" if line.startswith(("    ", "\t")) else line.strip()
            previous_number = number
            continue
        previous = ""

        title = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", title)
        title = re.sub(r"</?[A-Za-z][^>]*>", "", title)
        title = re.sub(r"(?<!\w)_{1,3}(\S(?:.*?\S)?)_{1,3}(?!\w)", r"\1", title)
        base = "".join(
            "-" if char == " " else char
            for char in unescape(title).lower()
            if char in " -_" or unicodedata.category(char)[0] in "LMN"
        )
        anchor = base
        while anchor in anchors:
            suffixes[base] += 1
            anchor = f"{base}-{suffixes[base]}"
        anchors.add(anchor)
    return anchors


def main() -> int:
    root = Path(__file__).resolve().parent.parent
    files = tracked(root)
    known = set(files)
    for path in files:
        parent = PurePosixPath(path).parent
        while parent != PurePosixPath("."):
            known.add(str(parent))
            parent = parent.parent

    problems = []
    texts = {}
    for path in files:
        if path.startswith("release-notes/"):
            continue
        try:
            texts[path] = (root / path).read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue

    markdown = {
        path: list(unfenced(text)) for path, text in texts.items() if path.endswith(".md")
    }
    anchors = {path: heading_anchors(lines) for path, lines in markdown.items()}
    for path, lines in markdown.items():
        for number, line in lines:
            for match in LINK.finditer(line):
                target = match.group(1) or match.group(2)
                if re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", target) or target.startswith("//"):
                    continue
                file, _, fragment = target.partition("#")
                resolved = path
                if file:
                    resolved = posixpath.normpath(
                        posixpath.join(posixpath.dirname(path), unquote(file))
                    )
                if resolved not in known:
                    problems.append(f"{path}:{number}: no such file: {file}")
                elif fragment and resolved in anchors and unquote(fragment) not in anchors[resolved]:
                    problems.append(f"{path}:{number}: no such anchor: {target}")

    rows = ROW.findall(texts.get(BACKLOG, ""))
    for row, count in sorted(Counter(rows).items()):
        if count > 1:
            problems.append(f"{BACKLOG}: {row} has more than one row")
    rows = set(rows)
    for path, text in texts.items():
        for number, line in enumerate(text.splitlines(), 1):
            for found in ID.findall(line):
                if found not in rows:
                    problems.append(f"{path}:{number}: {found} is not a row of {BACKLOG}")

    sections = {}
    for name in ("evidence.md", "evidence-log.md"):
        source = root / "docs/rust" / name
        if source.is_file():
            sections[name] = {
                int(heading[1])
                for _, line in unfenced(source.read_text(encoding="utf-8"))
                if (heading := EVIDENCE_HEADING.match(line))
            }
    for path, text in texts.items():
        for number, line in unfenced(text):
            for match in EVIDENCE_REF.finditer(line):
                name = match["file"]
                if name not in sections:
                    continue
                for item in re.split(r"[·,]", match["sections"]):
                    bounds = [int(part) for part in re.split(r"[–-]", item)]
                    start, end = bounds[0], bounds[-1]
                    if start > end:
                        problems.append(
                            f"{path}:{number}: reversed section range in {name}: {item.strip()}"
                        )
                        continue
                    missing = next(
                        (n for n in range(start, end + 1) if n not in sections[name]), None
                    )
                    if missing is not None:
                        problems.append(f"{path}:{number}: no such section in {name}: {missing}")

    for problem in problems:
        print(problem)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
