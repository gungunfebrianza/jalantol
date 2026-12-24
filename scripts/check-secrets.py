#!/usr/bin/env python3
"""Fail when a real-looking secret or address is in the repository.

These must be placeholders listed in scripts/secret-allowlist.txt:
- every 48-character hex string (the share key format);
- every value of 32 or more characters assigned to a JALANTOL_* key variable;
- Google OAuth client secrets (GOCSPX-...), access tokens (ya29....) and
  refresh tokens (1//...), and Tailscale auth and API keys (tskey-...);
- every Tailscale address (100.64.0.0/10) except the documented examples.

    python3 scripts/check-secrets.py           # tracked files
    python3 scripts/check-secrets.py --staged  # what the next commit adds
"""
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
HEX48 = re.compile(r"(?<![0-9A-Za-z])[0-9a-fA-F]{48}(?![0-9A-Za-z])")
ASSIGNED = re.compile(
    r"JALANTOL_(?:TOKEN|BACKUP_KEY|RECOVERY_KEY|VAULT_KEY)\s*[=:]\s*[\"']?([A-Za-z0-9+/_-]{32,})"
)
TOKENS = re.compile(
    r"GOCSPX-[A-Za-z0-9_-]{20,}"
    r"|ya29\.[A-Za-z0-9_-]{20,}"
    r"|(?<![0-9A-Za-z/])1//0[A-Za-z0-9_-]{20,}"
    r"|tskey-[A-Za-z0-9]+-[A-Za-z0-9-]{10,}"
)
IPV4 = re.compile(r"(?<![0-9.])(100)\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})(?![0-9]|\.[0-9])")


def tailscale(match):
    """True for an address in Tailscale's range, 100.64.0.0/10."""
    octets = [int(g) for g in match.groups()]
    return all(o <= 255 for o in octets) and 64 <= octets[1] <= 127


def allowed():
    text = (ROOT / "scripts" / "secret-allowlist.txt").read_text(encoding="utf-8")
    return {l.strip() for l in text.splitlines() if l.strip() and not l.startswith("#")}


def sources(staged):
    if staged:
        names = subprocess.run(
            ["git", "diff", "--cached", "--name-only", "--diff-filter=ACMR", "-z"],
            cwd=ROOT, capture_output=True, check=True,
        ).stdout.decode().split("\0")
        for name in filter(None, names):
            blob = subprocess.run(["git", "show", f":{name}"], cwd=ROOT, capture_output=True)
            yield name, blob.stdout
    else:
        names = subprocess.run(
            ["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, check=True
        ).stdout.decode().split("\0")
        for name in filter(None, names):
            path = ROOT / name
            if path.is_file():
                yield name, path.read_bytes()


def scan(text):
    return (
        [m.group(0) for m in HEX48.finditer(text)]
        + [m.group(1) for m in ASSIGNED.finditer(text)]
        + [m.group(0) for m in TOKENS.finditer(text)]
        + [m.group(0) for m in IPV4.finditer(text) if tailscale(m)]
    )


def shown(hit):
    """Enough of a hit to find it, without repeating a secret in CI logs."""
    if IPV4.fullmatch(hit):
        return hit.rsplit(".", 2)[0] + ".x.x"
    return hit[:8] + "..."


def main():
    ok = allowed()
    problems = []
    for name, data in sources("--staged" in sys.argv):
        if name.endswith(".lock"):
            continue
        try:
            text = data.decode("utf-8")
        except UnicodeDecodeError:
            continue  # Binary files.
        problems += [f"{name}: {shown(hit)}" for hit in scan(text) if hit not in ok]
    if problems:
        print(
            "Possible real keys or addresses. Replace each with a placeholder "
            "from scripts/secret-allowlist.txt:"
        )
        print("\n".join(problems))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
