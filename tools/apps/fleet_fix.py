#!/usr/bin/env python3
"""Which apps' committed catalogue entries a change can leave stale.

Each app commits a `fleet.json` beside its manifest or its `app.tl`, written by `tilolang
describe --fleet --write`. The pre-commit hook runs that write for the apps a commit changes,
so the commit carries the entry and main never sees a stale one. Writing every app's entry
compiles every tilolang package (about a minute), so the hook asks this which apps a change can
reach and writes only those:

* the app whose own directory the change is in;
* every app that uses a tilolang package the change is in, directly or through another package
  (the surface of an app that uses one reads that package's types, so its entry changes with
  it);
* every app when the change is to what every package runs on (`tilo-runtime.toml`).

A native app's entry reads its manifest, its committed surface, its search words and two
declarations in its sources, so a change to any of those reaches it.

  fleet_fix.py --staged              the app directories a staged commit changes
  fleet_fix.py PATH...               the app directories these paths change

Each directory is printed relative to the checkout root, one per line; nothing when the change
reaches no app's entry.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FLEET = "fleet.json"
# The header line a tilolang package declares its app id on, and the line each source uses
# another package on.
APP = re.compile(r"^app\s+(\S+)", re.MULTILINE)
USE = re.compile(r"^use\s+(\S+)", re.MULTILINE)
# What every app runs on: a change here can change every package's platforms.
RUNTIME = "crates/lang/tilolang-process/tilo-runtime.toml"


def package_id(directory: Path) -> str | None:
    """The app id a tilolang package declares, or None when it declares none."""
    header = directory / "app.tl"
    if not header.is_file():
        return None
    found = APP.search(header.read_text(encoding="utf-8", errors="replace"))
    return found.group(1) if found else None


def used_ids(directory: Path) -> set[str]:
    """The packages a tilolang package's sources use."""
    found: set[str] = set()
    for source in directory.glob("*.tl"):
        found.update(USE.findall(source.read_text(encoding="utf-8", errors="replace")))
    return found


def app_directories(root: Path) -> list[Path]:
    """Every app directory, relative to `root`: a native app's beside `apps`, a package's under
    `apps/tl`."""
    apps = root / "apps"
    found: list[Path] = []
    if apps.is_dir():
        # A native app's directory beside `apps`, or the one an entry it committed is still in.
        found.extend(
            path for path in apps.iterdir()
            if path.is_dir() and path.name != "tl"
            and ((path / "tilo-app.toml").is_file() or (path / FLEET).is_file())
        )
    tl = apps / "tl"
    if tl.is_dir():
        # A tilolang package that declares an app, or still holds the entry it committed.
        found.extend(
            path for path in tl.iterdir()
            if path.is_dir() and ((path / "app.tl").is_file() or (path / FLEET).is_file())
        )
    return sorted(found)


def reached(root: Path, paths: list[str]) -> list[str]:
    """The app directories among `app_directories` that the change to `paths` can reach."""
    directories = app_directories(root)
    # Which apps use each package, so a change to a shared package reaches its users.
    users: dict[str, set[Path]] = defaultdict(set)
    for directory in directories:
        for used in used_ids(directory):
            users[used].add(directory)

    def reach(directory: Path) -> set[Path]:
        seen = {directory}
        todo = [directory]
        while todo:
            current = todo.pop()
            name = package_id(current)
            if name is None:
                continue
            for user in users.get(name, ()):  # an app that uses this package reads its types
                if user not in seen:
                    seen.add(user)
                    todo.append(user)
        return seen

    affected: set[Path] = set()
    for path in paths:
        if path == RUNTIME:
            affected.update(directories)
            continue
        parts = Path(path).parts
        if len(parts) < 3 or parts[0] != "apps":
            continue
        if parts[1] == "tl":
            directory = root / parts[0] / parts[1] / parts[2]
            if directory in directories:
                affected |= reach(directory)
            continue
        directory = root / parts[0] / parts[1]
        if directory not in directories:
            continue
        # A native app's entry reads these, and its sources' window declarations.
        reached_file = len(parts) == 3 and parts[2] in {FLEET, "tilo-app.toml", "surface.json"}
        search = len(parts) >= 4 and parts[2] == "search" and parts[3].endswith(".ftl")
        sources = len(parts) >= 4 and parts[2] == "src" and parts[3].endswith(".rs")
        if reached_file or search or sources:
            affected.add(directory)
    return sorted(str(directory.relative_to(root)) for directory in affected)


def staged(root: Path) -> list[str]:
    """The paths this commit stages."""
    run = subprocess.run(
        ["git", "diff", "--cached", "--name-only"], cwd=root, capture_output=True, text=True,
        check=False,
    )
    return [line for line in run.stdout.splitlines() if line]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--staged", action="store_true", help="read the commit's paths from git")
    parser.add_argument("--root", type=Path, help="the checkout to read (default: this one)")
    parser.add_argument("paths", nargs="*")
    arguments = parser.parse_args(argv)
    if arguments.staged and arguments.paths:
        parser.error("name paths or --staged, not both")
    if arguments.root is not None:
        root = arguments.root.resolve()
    else:
        root = Path(subprocess.run(
            ["git", "rev-parse", "--show-toplevel"], cwd=ROOT, capture_output=True, text=True, check=False
        ).stdout.strip() or ROOT)
    paths = staged(root) if arguments.staged else arguments.paths
    for directory in reached(root, paths):
        print(directory)
    return 0


if __name__ == "__main__":
    sys.exit(main())
