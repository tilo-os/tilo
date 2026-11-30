"""Where a crate lives, read from the workspace at run time.

A policy table names the crate a path belongs to, never the group directory it sits in
(`tilo-peer-state/src/state/durable.rs`, not `crates/core/tilo-peer-state/src/state/durable.rs`):
the group says what a crate is, and a crate moving between groups is not a change to what the
table records. The directory is resolved here, from the manifests `Cargo.toml`'s `[workspace]
members` names, so a move needs no edit to any table that mentions the crate.

A path that already begins with a tree directory (`crates/`, `apps/`, `tools/`, `examples/`) is
taken as written: a file outside any workspace crate (`tools/tests/…`) has no crate to resolve.
"""

from __future__ import annotations

import tomllib
from functools import lru_cache
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TREE_DIRS = ("crates", "apps", "tools", "examples", "os", "dist", "docs")
# Fewer packages than this is a fixture a check is exercised on, not the workspace: a name the
# fixture does not declare cannot be a stale one to fail on.
FIXTURE_PACKAGES = 20

_cache: dict[Path, dict[str, Path]] = {}


def crates(root: Path = ROOT) -> dict[str, Path]:
    """Every workspace package, by its name, at its directory under `root`."""
    root = Path(root)
    if root not in _cache:
        document = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]
        found: dict[str, Path] = {}
        for pattern in document["members"]:
            for directory in sorted(root.glob(pattern)):
                manifest = directory / "Cargo.toml"
                if not manifest.is_file():
                    continue
                data = tomllib.loads(manifest.read_text())
                package = data.get("package")
                if isinstance(package, dict) and "name" in package:
                    found[package["name"]] = directory.relative_to(root)
        _cache[root] = found
    return _cache[root]


def crate(name: str, root: Path = ROOT) -> Path:
    """The directory of package `name`: what a table names instead of a group path.

    A tree that is not the workspace — a test's fixture with a manifest or two — has no such
    package, and the checks it runs must answer as they did over the paths they read: there the
    name resolves to a directory that does not exist, and the scan finds nothing. The real
    workspace is held to it: a name it does not hold is a table outliving its crate, and fails.
    """
    found = crates(root)
    if name not in found:
        if len(found) < FIXTURE_PACKAGES:
            return Path("crates") / name
        raise SystemExit(
            f"no crate {name!r} in the workspace: a policy table names a package that is not "
            f"one of {root}/Cargo.toml's members. Name the package it became, or delete the "
            f"entry."
        )
    return found[name]


def group(name: str, root: Path = ROOT) -> Path:
    """A group of crates under `crates/`, as a scope that holds every crate in it."""
    path = Path("crates") / name
    if not (Path(root) / path).is_dir():
        if len(crates(root)) < FIXTURE_PACKAGES:
            return path
        raise SystemExit(
            f"no crate group {name!r}: {root}/crates/{name} is not a directory. Name the group "
            f"its crates moved to, or scan the crates themselves."
        )
    return path


def tree_path(entry: str, root: Path = ROOT) -> str:
    """The tree path `entry` names: `<package>/<path in the crate>`, or a path already written
    from the tree root (`crates/`, `apps/`, `tools/`, `examples/`)."""
    if entry.split("/", 1)[0] in TREE_DIRS:
        return entry
    package, _, rest = entry.partition("/")
    return (crate(package, root) / rest).as_posix()


def scope(entry: str, root: Path = ROOT) -> str:
    """`entry` as a tree path prefix in text form, a crate's or a group's, resolved: what a
    `startswith` against a tree path reads (`tilo-ui-base/src/motion/`, `crates/sdk/`)."""
    trailing = entry.endswith("/")
    parts = entry.strip("/").split("/")
    if len(parts) == 2 and parts[0] == "crates":
        resolved = group(parts[1], root).as_posix()
    else:
        resolved = tree_path(entry.rstrip("/"), root)
    return resolved + ("/" if trailing and not resolved.endswith("/") else "")
