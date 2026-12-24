#!/usr/bin/env python3
"""Rewrites the crate table at the end of THIRD_PARTY_NOTICES.md.

Run it whenever Cargo.lock changes; `--check` only tells whether that is due.
"""

import json
import subprocess
import sys
from pathlib import Path

TARGETS = (
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
)
HEAD = "| Crate | Version | License |\n| --- | --- | --- |\n"


def linked():
    """Crates in the binary on any platform: no build tools, tests, or macros."""
    rows = set()
    for target in TARGETS:
        command = ["cargo", "metadata", "--locked", "--format-version=1"]
        data = json.loads(
            subprocess.check_output([*command, f"--filter-platform={target}"])
        )
        packages = {package["id"]: package for package in data["packages"]}
        nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
        root = data["resolve"]["root"]
        seen, waiting = set(), [root]
        while waiting:
            package = waiting.pop()
            kinds = {kind for t in packages[package]["targets"] for kind in t["kind"]}
            if package in seen or "proc-macro" in kinds:
                continue
            seen.add(package)
            waiting += [
                dependency["pkg"]
                for dependency in nodes[package]["deps"]
                if any(kind["kind"] is None for kind in dependency["dep_kinds"])
            ]
        for package in (packages[package] for package in seen - {root}):
            license = (package["license"] or "see source").replace("/", " OR ")
            rows.add((package["name"], package["version"], license))
    return sorted(rows)


def main():
    path = Path(__file__).parent.parent / "THIRD_PARTY_NOTICES.md"
    old = path.read_text(encoding="utf-8")
    start = old.index(HEAD) + len(HEAD)
    table = "".join(f"| `{name}` | {version} | {license} |\n" for name, version, license in linked())
    new = old[:start] + table
    if "--check" in sys.argv:
        if new != old:
            sys.exit("THIRD_PARTY_NOTICES.md is out of date: run packaging/notices.py")
    else:
        path.write_text(new, encoding="utf-8", newline="\n")


main()
