#!/usr/bin/env python3
"""A tilolang package's source catalogue, as its build writes it.

A package's words are its sources': the compiler writes `locales/en-US.ftl` from
them into the package's module, and no copy of it is committed. A tool that
reads a package's words asks the compiler here — `tilolang catalogue <package>`
— a compiler `--tilolang PATH` or `$TILOLANG` names, else the tree's own, built
by the tree's Cargo (`target/debug/tilolang`): a binary another tree left there
reads these sources with another interface, so it is never taken on trust.

Paths are relative to the tree's root, as `tilolang` and the checks read them.
"""

from __future__ import annotations

import os
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SOURCE_LOCALE = "en-US"
PACKAGE_SOURCE = "app.tl"


class Unread(Exception):
    """The compiler a package's words are read with is not at hand."""


class CannotRead(Unread):
    """A package the compiler refused: it has no words to read until it compiles, which the
    checks that compile a package report."""


def is_package(unit: Path) -> bool:
    """Whether `unit` is a tilolang package: a directory of `.tl` files."""
    return (unit / PACKAGE_SOURCE).is_file()


def packages(root: Path) -> list[Path]:
    """Every tilolang package under `root`, sorted."""
    return sorted(
        path.parent
        for path in root.rglob(PACKAGE_SOURCE)
        if "target" not in path.relative_to(root).parts
        and not any(part.startswith(".") for part in path.relative_to(root).parts)
    )


def writes_catalogues(binary: str) -> bool:
    """Whether `binary` is a `tilolang` new enough to write a package's source catalogue: one built
    before the command existed answers its own usage instead."""
    result = subprocess.run([binary, "catalogue", "--help"], capture_output=True, text=True,
                            check=False)
    return result.returncode == 0


REBUILD = "cargo build -p tilolang-cli --no-default-features --bin tilolang"

# The compiler each tree was built with, once per process: a check asks for a package's words
# package after package, and the build answers its fingerprint the second time.
_BUILT: dict[Path, str] = {}
# Named `--tilolang` / `$TILOLANG` binaries already verified to support `catalogue`: avoids
# spawning `tilolang catalogue --help` once per package.
_VERIFIED: set[str] = set()


def binary(asked: str | None, root: Path = ROOT) -> str:
    """The compiler that writes a package's source catalogue, refusing when there is none.

    A compiler named with `--tilolang` or `$TILOLANG` is the one used, when it answers the
    command: the caller named it, so it is what its packages are read with.

    Otherwise the tree's own compiler is built by the tree's Cargo and used. A
    `target/debug/tilolang` is never taken on trust: one another tree or an older build left
    there answers `catalogue --help` and then reads this tree's sources with another
    interface, reporting errors no build has (an app's field as one it does not hold, a
    command as one it has no words for). Cargo rebuilds that binary when the sources moved, so
    what this returns is this tree's compiler; `$CARGO` is what a t job's tree builds with."""
    named = asked or os.environ.get("TILOLANG")
    if named:
        if named in _VERIFIED:
            return named
        if Path(named).is_file() and os.access(named, os.X_OK) and writes_catalogues(named):
            _VERIFIED.add(named)
            return named
        raise Unread(
            f"{named} is not a tilolang that writes a package's source catalogue: build this "
            f"tree's compiler (`{REBUILD}`) and name it with --tilolang")
    built = _BUILT.get(root)
    if built is not None:
        return built
    target = Path(os.environ.get("CARGO_TARGET_DIR") or root / "target")
    cargo = os.environ.get("CARGO") or shutil.which("cargo")
    if cargo is None or not (root / "Cargo.toml").is_file():
        raise Unread(
            "no Cargo to build this tree's tilolang with: build it "
            f"(`{REBUILD}`) and name it with --tilolang")
    result = subprocess.run(
        [cargo, "build", "--locked", "--quiet", "-p", "tilolang-cli", "--no-default-features",
         "--bin", "tilolang"],
        cwd=root, capture_output=True, text=True, check=False)
    compiled = target / "debug" / "tilolang"
    if result.returncode == 0 and compiled.is_file() and writes_catalogues(str(compiled)):
        _BUILT[root] = str(compiled)
        return str(compiled)
    said = (result.stderr or result.stdout).strip().splitlines()
    raise Unread(
        f"this tree's tilolang did not build (`{REBUILD}`, which the tree's Cargo refused: "
        f"{said[-1] if said else 'no output'})")


def catalogue(unit: Path, asked: str | None = None, sources: Path | None = None,
              root: Path = ROOT) -> str:
    """The source catalogue `unit`'s sources write.

    `sources` is where the package's sources stand when they are not the checkout's (a revision
    read from Git); the packages it uses are still found beside `unit`."""
    command = [binary(asked, root), "catalogue",
               str(sources if sources is not None else unit)]
    if sources is not None:
        command.extend(["--path", str(unit.parent)])
    result = subprocess.run(command, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        said = (result.stderr or result.stdout).strip()
        where = unit.relative_to(root) if unit.is_relative_to(root) else unit
        raise CannotRead(f"{where}: {said or 'the compiler wrote no source catalogue'}")
    return result.stdout


def take_flag(arguments: list[str]) -> tuple[str | None, list[str]]:
    """`--tilolang PATH` taken off a command line, with the rest of it."""
    asked = None
    rest: list[str] = []
    iterator = iter(arguments)
    for argument in iterator:
        if argument == "--tilolang":
            asked = next(iterator, None)
            if asked is None:
                raise Unread("--tilolang takes the compiler's path")
            continue
        rest.append(argument)
    return asked, rest
