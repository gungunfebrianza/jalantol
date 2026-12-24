#!/usr/bin/env python3
"""Fail when a Markdown file links to a file of the repository that is missing.

Checks relative links and images, such as ![..](images/x.png) and
[..](../README.md#part), in every tracked Markdown file. Web links and links
within a page (#part) are not checked.

    python3 scripts/check-links.py
"""
import pathlib
import re
import subprocess
import sys
from urllib.parse import unquote

ROOT = pathlib.Path(__file__).resolve().parent.parent
LINK = re.compile(r"\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
FENCE = re.compile(r"^(```|~~~)")


def links(text):
    inside = False
    for number, line in enumerate(text.splitlines(), 1):
        if FENCE.match(line.lstrip()):
            inside = not inside
            continue
        if inside:
            continue
        for match in LINK.finditer(line):
            yield number, match.group(1)


def main():
    names = subprocess.run(
        ["git", "ls-files", "-z", "*.md"], cwd=ROOT, capture_output=True, check=True
    ).stdout.decode().split("\0")
    problems = []
    for name in filter(None, names):
        page = ROOT / name
        for number, target in links(page.read_text(encoding="utf-8")):
            if re.match(r"^[a-z][a-z0-9+.-]*:", target) or target.startswith("#"):
                continue
            path = unquote(target.split("#", 1)[0])
            if not (page.parent / path).exists():
                problems.append(f"{name}:{number}: {target}")
    if problems:
        print("Links to missing files:")
        print("\n".join(problems))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
