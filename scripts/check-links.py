#!/usr/bin/env python3
"""Fail when a Markdown file links to a missing repository file or heading anchor.

Checks relative links and images (`![..](images/x.png)`, `[..](other.md#part)`),
and within-page heading anchors (`[..](#part)`), in every tracked Markdown file.
Web links (`http://`, `https://`, `mailto:`, etc.) are not checked.

    python3 scripts/check-links.py
"""
import pathlib
import re
import subprocess
import sys
from urllib.parse import unquote

ROOT = pathlib.Path(__file__).resolve().parent.parent
LINK = re.compile(r"\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
HEADING = re.compile(r"^#{1,6}\s+(.+?)\s*#*\s*$")
FENCE = re.compile(r"^(```|~~~)")


def github_slug(heading):
    """Approximate GitHub Flavored Markdown heading slug."""
    text = heading.strip().lower()
    # Remove inline markdown links/code wrappers while keeping their visible text.
    text = re.sub(r"`([^`]*)`", r"\1", text)
    text = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", text)
    text = re.sub(r"[^\w\s-]", "", text)
    return text.replace(" ", "-")


def headings(text):
    inside = False
    counts = {}
    slugs = set()
    for line in text.splitlines():
        if FENCE.match(line.lstrip()):
            inside = not inside
            continue
        if inside:
            continue
        match = HEADING.match(line)
        if not match:
            continue
        base = github_slug(match.group(1))
        n = counts.get(base, 0)
        counts[base] = n + 1
        slugs.add(base if n == 0 else f"{base}-{n}")
    return slugs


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
    heading_cache = {}

    def page_headings(path):
        resolved = path.resolve()
        if resolved not in heading_cache:
            heading_cache[resolved] = headings(resolved.read_text(encoding="utf-8"))
        return heading_cache[resolved]

    problems = []
    for name in filter(None, names):
        page = ROOT / name
        text = page.read_text(encoding="utf-8")
        for number, target in links(text):
            if re.match(r"^[a-z][a-z0-9+.-]*:", target):
                continue
            if target.startswith("#"):
                anchor = unquote(target[1:])
                if anchor not in page_headings(page):
                    problems.append(f"{name}:{number}: missing anchor #{anchor}")
                continue
            file_part, *frag = target.split("#", 1)
            path = page.parent / unquote(file_part)
            if not path.exists():
                problems.append(f"{name}:{number}: {target}")
            elif frag and path.is_file() and path.suffix.lower() == ".md":
                anchor = unquote(frag[0])
                if anchor and anchor not in page_headings(path):
                    problems.append(f"{name}:{number}: missing anchor #{anchor} in {file_part}")
    if problems:
        print("Broken Markdown links or anchors:")
        print("\n".join(problems))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
