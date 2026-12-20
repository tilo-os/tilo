#!/usr/bin/env python3
"""Stage a single laptop's exported firmware for a local development build."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import stat
import tempfile

from hardware_profile import PROFILES_DIR, load_definition


def raise_walk_error(error):
    # An unreadable subtree could hide a second driver revision.
    raise error


def stage(profile: str, source: Path, root: Path) -> Path:
    definition = load_definition(profile)
    names = definition["firmware"]
    if not names or not (definition["devicetree"] or "").startswith("qcom/x1e80100-"):
        raise ValueError(f"{profile} does not take local Snapdragon firmware")
    destination = root / profile
    if destination.exists() or destination.is_symlink():
        raise ValueError(f"already staged at {destination}, move it aside before replacing it")
    if source.is_symlink() or not source.is_dir():
        raise ValueError(f"expected an exported driver directory at {source}")

    # One Windows export can contain the same firmware in several driver
    # packages. Compare their contents before accepting a shared filename.
    wanted = {name.casefold(): name for name in names}
    found = {}
    for directory, _, files in os.walk(source, onerror=raise_walk_error):
        for filename in files:
            name = wanted.get(filename.casefold())
            if name is None:
                continue
            path = Path(directory) / filename
            info = path.lstat()
            if not stat.S_ISREG(info.st_mode) or not info.st_size:
                raise ValueError(f"expected a nonempty regular file at {path}")
            found.setdefault(name, []).append(path)
    missing = names.keys() - found.keys()
    if missing:
        raise ValueError("missing firmware: " + ", ".join(sorted(missing)))

    with tempfile.TemporaryDirectory(dir=root) as scratch:
        staged = Path(scratch) / profile
        staged.mkdir(mode=0o700)
        hashes = {}
        for name in names:
            first, *copies = found[name]
            data = first.read_bytes()
            for other in copies:
                if other.read_bytes() != data:
                    raise ValueError(f"choose one driver revision for {name}: {first} and {other}")
            (staged / name).write_bytes(data)
            hashes[name] = hashlib.sha256(data).hexdigest()
        manifest = {"schema_version": 1, "profile": profile, "files": hashes}
        (staged / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        staged.rename(destination)
    return destination


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile")
    parser.add_argument("source", type=Path, help="driver export from this exact laptop")
    parser.add_argument("--output-dir", type=Path, default=PROFILES_DIR.parent / "firmware",
                        help="existing private directory for the profile folder (default: os/hardware/firmware)")
    args = parser.parse_args()
    try:
        print(stage(args.profile, args.source, args.output_dir))
    except (ValueError, OSError) as error:
        parser.exit(1, f"cannot stage firmware: {error}\n")
