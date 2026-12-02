#!/usr/bin/env python3
"""Print the `.tapp` files given in the order a store without a registry installs them.

    tools/apps/tapp_install_order.py [--ids] TAPP...

A package that uses other apps pins their compiled modules in its manifest's `[uses]` and leaves
them out of its `.tapp`: an install fetches them from a registry, or finds them in the store
already. An image or a development store has no registry, so each package installs after the
packages it uses that are among the files given. The others keep name order. A `.tapp` is a tar
archive whose `manifest.toml` entry is the signed manifest; nothing here is trusted beyond
ordering, since the installer verifies every package it is handed.

With `--ids`, each line is `<package id>\t<runtime>\t<entrypoint runtime>\t<tapp>` in that order,
for a caller that keeps the store by package id and runs only packages built for its own
runtimes. The two runtimes are the manifest's `[package] runtime` and `[entrypoint] runtime` as
written (empty when it names none). A file whose manifest cannot be read prints empty fields; the
installer refuses it there with its own message.
"""

from __future__ import annotations

import sys
import tarfile
import tomllib

MANIFEST = "manifest.toml"
MAX_MANIFEST_BYTES = 1024 * 1024


def manifest_of(tapp: str) -> dict:
    """`tapp`'s manifest, or none for a file that is no readable package: it keeps its place in
    name order, and the installer's verification refuses it there with its own message."""
    try:
        return read_manifest(tapp)
    except (OSError, tarfile.TarError, KeyError, ValueError, UnicodeDecodeError):
        return {}


def read_manifest(tapp: str) -> dict:
    with tarfile.open(tapp, mode="r:") as archive:
        member = archive.getmember(MANIFEST)
        if not member.isfile() or member.size > MAX_MANIFEST_BYTES:
            raise ValueError(f"{tapp}: its {MANIFEST} is not a small file")
        reader = archive.extractfile(member)
        assert reader is not None
        return tomllib.loads(reader.read().decode("utf-8"))


def install_order(tapps: list[str], manifests: dict[str, dict]) -> list[str]:
    by_id = {
        manifests[tapp]["package"]["id"]: tapp
        for tapp in tapps
        if "id" in manifests[tapp].get("package", {})
    }
    placed: list[str] = []

    def place(tapp: str, visiting: tuple[str, ...]) -> None:
        if tapp in placed or tapp in visiting:
            return
        for used in sorted(manifests[tapp].get("uses", {})):
            if used in by_id:
                place(by_id[used], visiting + (tapp,))
        placed.append(tapp)

    for tapp in tapps:
        place(tapp, ())
    return placed


def main(argv: list[str]) -> int:
    ids = argv[:1] == ["--ids"]
    if ids:
        argv = argv[1:]
    if not argv:
        print(__doc__, file=sys.stderr)
        return 2
    tapps = sorted(argv)
    manifests = {tapp: manifest_of(tapp) for tapp in tapps}
    ordered = install_order(tapps, manifests)
    if ids:
        for tapp in ordered:
            manifest = manifests[tapp]
            package = manifest.get("package", {})
            entrypoint = manifest.get("entrypoint", {})
            print(
                "\t".join(
                    [
                        package.get("id", ""),
                        package.get("runtime", ""),
                        entrypoint.get("runtime", ""),
                        tapp,
                    ]
                )
            )
    else:
        print("\n".join(ordered))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
