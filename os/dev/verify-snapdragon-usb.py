#!/usr/bin/env python3
"""Check the boot files actually written to a Snapdragon development disk."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tarfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import arm64_esp
import bootc_esp
import development_boot
import hardware_profile


def kernel_tree(layer, name):
    """Read one tree from the native kernel build, independent of the board image."""
    fragment = json.loads((layer / "fragment.json").read_bytes())
    tree = None
    for entry in fragment["layers"]:
        digest = entry["digest"]
        if not re.fullmatch(r"sha256:[a-f0-9]{64}", digest):
            raise ValueError("invalid kernel layer digest")
        blob = layer / "blobs/sha256" / digest.removeprefix("sha256:")
        with tarfile.open(blob, "r|*") as archive:
            for member in archive:
                if member.name.removeprefix("./") != name:
                    continue
                if tree is not None or not member.isfile() or not 40 <= member.size <= 4 * 1024 * 1024:
                    raise ValueError(f"ambiguous or invalid kernel device tree: {name}")
                tree = archive.extractfile(member).read()
    if tree is None:
        raise ValueError(f"kernel layer lacks {name}")
    return tree


def verify(board, stage, disk, layer):
    profile = hardware_profile.load_definition(board)
    tree = profile["devicetree"]
    if not tree or not tree.startswith("qcom/x1e"):
        raise ValueError(f"{board} is not a Snapdragon X laptop")
    image, _, _ = arm64_esp.read_esp(disk, stage)
    uki, digest = bootc_esp.extract_boot(image, stage)
    if not uki.is_file() or uki.is_symlink() or uki.stat().st_size > development_boot.UKI_LIMIT:
        raise ValueError("invalid installed development UKI")
    sections = development_boot.uki_sections(uki.read_bytes(), "aarch64")
    tokens = sections[".cmdline"].rstrip(b"\0").decode("ascii").split()
    seals = [token for token in tokens if token.partition("=")[0] == "composefs"]
    if seals != [f"composefs={digest}"]:
        raise ValueError("boot entry and UKI disagree about the composefs deployment")
    version = sections.get(".uname", b"").rstrip(b"\0").decode("ascii")
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._+-]*", version):
        raise ValueError("missing or invalid kernel version in UKI")
    expected = kernel_tree(layer, f"usr/lib/modules/{version}/dtb/{tree}")
    if sections.get(".dtb") != expected:
        raise ValueError(f"installed UKI does not contain the kernel's {tree} for {board}")
    print(f"{board}: ARM64 loader, kernel {version}, {tree} sha256:{hashlib.sha256(expected).hexdigest()}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("board")
    parser.add_argument("stage", type=Path)
    parser.add_argument("disk", type=Path)
    parser.add_argument("layer", type=Path)
    args = parser.parse_args()
    try:
        verify(args.board, args.stage, args.disk, args.layer)
    except (OSError, ValueError, tarfile.TarError, subprocess.SubprocessError) as error:
        sys.exit(f"Snapdragon boot files: {error}")
