#!/usr/bin/env python3
"""Audit docs/blog posts for release drift and unpublished version references.

Reports each post's declared `version:` against Cargo.toml and fails if any
blog post still points readers to unpublished builds (0.8.3 / 0.8.4) as a
downloadable version.

    python3 scripts/check-blog-versions.py
"""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
CARGO_VER = re.search(
    r'^version\s*=\s*"([^"]+)"',
    (ROOT / "Cargo.toml").read_text(encoding="utf-8"),
    re.M,
).group(1)

UNPUBLISHED = re.compile(r"\b(?:Jalantol[- ]|v)0\.8\.[34]\b")


def main():
    blog_dir = ROOT / "docs" / "blog"
    problems = []
    for post in sorted(blog_dir.glob("*.md")):
        if post.name == "CHECKLIST.md":
            continue
        text = post.read_text(encoding="utf-8")
        ver_match = re.search(r"^version:\s*(.+)$", text, re.M)
        ver = ver_match.group(1).strip() if ver_match else "(missing)"
        print(f"{post.name}: {ver}")
        if not ver_match:
            problems.append(f"{post.name}: missing frontmatter `version:`")
        for lineno, line in enumerate(text.splitlines(), 1):
            if UNPUBLISHED.search(line) and "tidak pernah dirilis" not in line and "never" not in line.lower():
                problems.append(f"{post.name}:{lineno}: references unpublished version: {line.strip()}")
    print(f"\nCurrent crate version: {CARGO_VER}")
    if problems:
        print("\nBlog version issues:")
        print("\n".join(problems))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
