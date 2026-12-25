#!/usr/bin/env python3
"""Check the installed kernel on an ARM64 development disk."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile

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


def expected_tree(kernel, version, board, tree):
    prefix = f"usr/lib/modules/{version}/dtb/"
    if board != "raspberry-pi-500":
        return kernel_tree(kernel, prefix + tree)
    # The shared layer predates board assembly. Rebuild independently from
    # its D0 tree, never from a tree supplied by the disk under inspection.
    source = hardware_profile.load_definition("raspberry-pi-5-d0")["devicetree"]
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp) / "d0.dtb"
        out = Path(tmp) / "500.dtb"
        base.write_bytes(kernel_tree(kernel, prefix + source))
        subprocess.run(["bash", Path(__file__).with_name("pi-500-tree.sh"), base, out], check=True)
        return out.read_bytes()


def verify_uki(board, stage, image, kernel, *, medium):
    profile = hardware_profile.load_definition(board)
    tree = profile["devicetree"]
    apple = board.startswith("apple-j") and profile.get("arm64_page_size_kib") == 16
    if medium == "usb":
        if not apple and not (tree and tree.startswith("qcom/x1e")):
            raise ValueError(f"{board} has no USB disk verification policy")
    elif medium != "sd" or not tree or not tree.startswith(("broadcom/", "rockchip/")):
        raise ValueError(f"{board} has no SD disk verification policy")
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
    if apple:
        models = [token for token in tokens if token.partition("=")[0] == "tilo.hardware"]
        if models != [f"tilo.hardware={board}"]:
            raise ValueError(f"installed UKI does not identify the requested Mac profile {board}")
        # m1n1 supplies a per-machine tree. A static tree would discard the
        # firmware fixups even if it happened to name the same model.
        if ".dtb" in sections or ".dtbauto" in sections:
            raise ValueError("Apple USB boot requires the firmware device tree")
        if not version.endswith(".apple16k") or sections[".linux"] != (kernel / "secureboot/vmlinuz").read_bytes():
            raise ValueError("installed kernel differs from the Apple 16 KiB build")
        print(f"{board}: ARM64 loader, kernel {version}, firmware device tree")
        return
    expected = expected_tree(kernel, version, board, tree)
    if sections.get(".dtb") != expected:
        raise ValueError(f"installed UKI does not contain the kernel's {tree} for {board}")
    print(f"{board}: ARM64 loader, kernel {version}, {tree} sha256:{hashlib.sha256(expected).hexdigest()}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("board")
    parser.add_argument("stage", type=Path)
    parser.add_argument("disk", type=Path)
    parser.add_argument("kernel", type=Path, help="Snapdragon kernel layer or Apple kernel build directory")
    args = parser.parse_args()
    try:
        image, _, _ = arm64_esp.read_esp(args.disk, args.stage)
        verify_uki(args.board, args.stage, image, args.kernel, medium="usb")
    except (OSError, ValueError, tarfile.TarError, subprocess.SubprocessError) as error:
        sys.exit(f"USB boot files: {error}")
