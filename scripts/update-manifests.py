#!/usr/bin/env python3
"""Update Scoop and Homebrew manifests for a published Jalantol release.

    python3 scripts/update-manifests.py 0.8.7 <win-sha256> <mac-sha256>
"""
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent


def main():
    if len(sys.argv) != 4:
        print("Usage: python3 scripts/update-manifests.py VERSION WIN_SHA256 MAC_SHA256", file=sys.stderr)
        return 2
    version, win_sha, mac_sha = sys.argv[1], sys.argv[2].lower(), sys.argv[3].lower()
    for label, sha in [("WIN_SHA256", win_sha), ("MAC_SHA256", mac_sha)]:
        if not re.fullmatch(r"[0-9a-f]{64}", sha):
            print(f"{label} must be 64 hex characters", file=sys.stderr)
            return 2

    scoop = ROOT / "packaging" / "scoop" / "jalantol.json"
    data = json.loads(scoop.read_text(encoding="utf-8"))
    data["version"] = version
    data["architecture"]["64bit"]["url"] = (
        f"https://github.com/gungunfebrianza/jalantol/releases/download/v{version}/Jalantol-{version}-windows-x64.zip"
    )
    data["architecture"]["64bit"]["hash"] = win_sha
    data["architecture"]["64bit"]["extract_dir"] = f"Jalantol-{version}-windows-x64"
    scoop.write_text(json.dumps(data, indent=4) + "\n", encoding="utf-8")

    brew = ROOT / "packaging" / "homebrew" / "jalantol.rb"
    rb = brew.read_text(encoding="utf-8")
    rb = re.sub(r'version "[^"]+"', f'version "{version}"', rb, count=1)
    rb = re.sub(r'sha256 "[^"]+"', f'sha256 "{mac_sha}"', rb, count=1)
    brew.write_text(rb, encoding="utf-8")
    print(f"Updated Scoop and Homebrew manifests to {version}.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
