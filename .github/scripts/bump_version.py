#!/usr/bin/env python3
"""Sets the next release version everywhere it is written, and prints it.

The next version is the newest v* tag with its patch number raised by one
(v0.3.2 -> 0.3.3). If Cargo.toml already says something newer (someone
raised it by hand, say to 0.4.0 for a bigger release), that is used as is.

Writes: Cargo.toml ([workspace.package] version), src-tauri/tauri.conf.json,
the workspace crates in Cargo.lock, and installer file names in README.md
and docs/TECHNICAL.md. Prints `version=X.Y.Z` and `tag=vX.Y.Z` lines, for
$GITHUB_OUTPUT. Run from the repository root.
"""
import json
import re
import subprocess
import sys
from pathlib import Path

SEMVER = re.compile(r"^(\d+)\.(\d+)\.(\d+)$")


def parse(v):
    m = SEMVER.match(v)
    return tuple(int(x) for x in m.groups()) if m else None


def fmt(t):
    return ".".join(map(str, t))


def cargo_version(text):
    m = re.search(r'(?ms)^\[workspace\.package\].*?^version = "([^"]+)"', text)
    if not m:
        sys.exit("no version under [workspace.package] in Cargo.toml")
    return m.group(1)


def main():
    root = Path(".")
    cargo = (root / "Cargo.toml").read_text()
    current = cargo_version(cargo)
    tags = subprocess.run(["git", "tag", "-l", "v*"], capture_output=True, text=True, check=True).stdout.split()
    released = sorted(p for p in (parse(t[1:]) for t in tags) if p)
    latest = released[-1] if released else None
    cur = parse(current)
    if cur is None:
        sys.exit(f"Cargo.toml version {current!r} is not X.Y.Z")

    if latest is None or cur > latest:
        new = cur
    else:
        new = (latest[0], latest[1], latest[2] + 1)
    while new in released:  # never reuse a tag
        new = (new[0], new[1], new[2] + 1)
    version = fmt(new)

    if version != current:
        cargo = re.sub(
            r'(?ms)(^\[workspace\.package\].*?^version = ")[^"]+(")',
            lambda m: m.group(1) + version + m.group(2),
            cargo,
            count=1,
        )
        (root / "Cargo.toml").write_text(cargo)

    conf_path = root / "src-tauri/tauri.conf.json"
    conf = conf_path.read_text()
    old_conf = json.loads(conf)["version"]
    conf = re.sub(r'("version":\s*")[^"]+(")', lambda m: m.group(1) + version + m.group(2), conf, count=1)
    conf_path.write_text(conf)

    lock_path = root / "Cargo.lock"
    if lock_path.exists():
        lock = lock_path.read_text()
        for crate in ("pithpad", "pithpad-ai", "pithpad-core"):
            lock = re.sub(
                rf'(\[\[package\]\]\nname = "{re.escape(crate)}"\nversion = ")[^"]+(")',
                lambda m: m.group(1) + version + m.group(2),
                lock,
            )
        lock_path.write_text(lock)

    for doc in ("README.md", "docs/TECHNICAL.md"):
        p = root / doc
        if p.exists():
            text = p.read_text()
            for old in {current, old_conf}:
                text = text.replace(f"Pithpad_{old}_amd64", f"Pithpad_{version}_amd64")
            p.write_text(text)

    print(f"version={version}")
    print(f"tag=v{version}")


if __name__ == "__main__":
    main()
