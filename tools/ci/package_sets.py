#!/usr/bin/env python3
"""The workspace's package sets that CI lints and builds.

  package_sets.py browser   crates that build for the browser (wasm-bindgen)

prints the `-p NAME` arguments of the set, over every workspace package.
"""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

# Patched vendored crates with test suites of their own, mapped to the paths
# those tests read. The workspace builds them only as path dependencies, so its
# tests never run theirs; tools/ci/test-vendored-crates.sh tests its keys when
# given no argument.
VENDORED_TEST_CRATES: dict[str, tuple[str, ...]] = {
    "vendor/automerge": ("vendor/automerge/", "vendor/automerge-test/"),
    "vendor/vello_encoding": ("vendor/vello_encoding/",),
}


def browser_crates(packages: dict[str, dict]) -> set[str]:
    """Crates that build for the browser: they depend on `wasm-bindgen`."""
    return {
        name for name, package in packages.items()
        if any(dependency.get("name") == "wasm-bindgen" and dependency.get("kind") is None
               for dependency in package.get("dependencies", ()))
    }


def metadata_packages() -> dict[str, dict]:
    metadata = json.loads(subprocess.run(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
        check=True, capture_output=True, text=True).stdout)
    return {package["name"]: package for package in metadata["packages"]}


SETS = {"browser": lambda: browser_crates(metadata_packages())}


def main(argv: list[str]) -> int:
    if len(argv) != 1 or argv[0] not in SETS:
        print(f"usage: package_sets.py {'|'.join(SETS)}", file=sys.stderr)
        return 2
    names = sorted(SETS[argv[0]]())
    if not names:
        print(f"no {argv[0]} packages in the workspace", file=sys.stderr)
        return 1
    print(" ".join(f"-p {name}" for name in names))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
