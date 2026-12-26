#!/usr/bin/env python3
"""Stage Raspberry Pi firmware and verify ARM64 SD disks without mounting them."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile

DEV = Path(__file__).resolve().parent
sys.path.insert(0, str(DEV))
ASSETS = DEV.parent / "external-assets"
RPM = "uboot-images-armv8-2026.04-2.fc44.noarch.rpm"
PREFIX = "rpi-12eeaa1-"
# The two 3B revisions share a loader that detects the revision at boot.
ROCKCHIP_BOARDS = {
    "orangepi-3b-v1-1": "orangepi-3b-rk3566",
    "orangepi-3b-v2-1": "orangepi-3b-rk3566",
    "orangepi-5": "orangepi-5-rk3588s",
    "orangepi-5b": "orangepi-5b-rk3588s",
    "orangepi-5-plus": "orangepi-5-plus-rk3588",
    "orangepi-5-max": "orangepi-5-max-rk3588",
    "orangepi-5-ultra": "orangepi-5-ultra-rk3588",
    "nanopi-r6c": "nanopi-r6c-rk3588s",
    "nanopi-r6s": "nanopi-r6s-rk3588s",
    "nanopc-t6": "nanopc-t6-rk3588",
    "nanopc-t6-lts": "nanopc-t6-rk3588",
    "odroid-m1s": "odroid-m1s-rk3566",
    "odroid-m2": "odroid-m2-rk3588s",
    "armsom-sige7": "sige7-rk3588",
    "quartz64-a": "quartz64-a-rk3566",
    "quartz64-b": "quartz64-b-rk3566",
    "soquartz-cm4": "soquartz-cm4-rk3566",
    "radxa-cm3-io": "radxa-cm3-io-rk3566",
    "rock-3c": "rock-3c-rk3566",
    "radxa-zero-3e": "radxa-zero-3-rk3566",
    "radxa-zero-3w": "radxa-zero-3-rk3566",
    "rock-5a": "rock5a-rk3588s",
    "rock-5b": "rock5b-rk3588",
    "rock-5b-plus": "rock5b-rk3588",
    "rock-5t": "rock5b-rk3588",
    "rock-5c": "rock-5c-rk3588s",
    "rock-5-itx": "rock-5-itx-rk3588",
    "cm3588-nas": "cm3588-nas-rk3588",
    "coolpi-4b": "coolpi-4b-rk3588s",
    "indiedroid-nova": "nova-rk3588s",
}
BOARD_FILES = {
    "raspberry-pi-4b": ("start4.elf", "fixup4.dat", "bcm2711-rpi-4-b.dtb"),
    "raspberry-pi-400": ("start4.elf", "fixup4.dat", "bcm2711-rpi-400.dtb"),
    "raspberry-pi-cm4-io": ("start4.elf", "fixup4.dat", "bcm2711-rpi-cm4.dtb"),
    "raspberry-pi-5": ("bcm2712-rpi-5-b.dtb",),
    "raspberry-pi-500": ("bcm2712-rpi-500.dtb",),
    "raspberry-pi-5-d0": ("bcm2712-d-rpi-5-b.dtb",),
}
# Pin the actual extracted bytes again at the privilege boundary.
UBOOT = {
    "u-boot.bin": ("./usr/share/uboot/rpi_arm64/u-boot.bin",
                   "affe197d826a33a070bd3b462e06693b4d7bd1c105eb4f11404ce90c3e34d3e1"),
    "COPYING.u-boot": ("./usr/share/licenses/uboot-images-armv8/gpl-2.0.txt",
                       "8177f97513213526df2cf6184d8ff986c675afb514d4e68a404010521b880643"),
}


def firmware(board):
    return ("LICENCE.broadcom", *BOARD_FILES[board])


def prepare(board, stage):
    cache = Path(os.environ.get("TILO_GITHUB_ASSET_CACHE") or ASSETS / "cache") / "boards"
    subprocess.run([DEV / "cache-github-assets.sh", "--boards", RPM,
                    *(PREFIX + name for name in firmware(board))], check=True)
    for name in firmware(board):
        shutil.copyfile(cache / (PREFIX + name), stage / name)
    # Stream the RPM without installing it or running package scripts.
    with (cache / RPM).open("rb") as package:
        with subprocess.Popen(["rpm2archive", "-n", "-"], stdin=package,
                              stdout=subprocess.PIPE) as archive:
            subprocess.run(["tar", "-xf", "-", *(path for path, _ in UBOOT.values())],
                           cwd=stage, stdin=archive.stdout, check=True)
            if archive.wait():
                raise ValueError("could not unpack the U-Boot RPM")
    for name, (path, _) in UBOOT.items():
        (stage / path).rename(stage / name)
    verified_files(board, stage)


def verified_files(board, stage):
    pins = {}
    for line in (ASSETS / "board-assets.tsv").read_text().splitlines():
        if line and not line.startswith("#"):
            digest, asset, _ = line.split("\t")
            pins[asset] = digest
    expected = {name: pins[PREFIX + name] for name in firmware(board)}
    expected.update({name: digest for name, (_, digest) in UBOOT.items()})
    files = {}
    for name, digest in expected.items():
        path = stage / name
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"expected regular boot file {name}")
        with path.open("rb") as source:
            data = source.read(4 * 1024 * 1024 + 1)
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(f"checksum mismatch for {name}")
        files[name] = data
    # Write the firmware's entry point last. It supplies the board DT to U-Boot.
    files["config.txt"] = b"[all]\narm_64bit=1\nkernel=u-boot.bin\n"
    return files


def verify_disk(board, stage, disk):
    """Check the actual SD image without a loop device or a mounted filesystem."""
    from arm64_esp import read_esp
    image, sector_size, start = read_esp(disk, stage)
    if board in ROCKCHIP_BOARDS:
        if sector_size != 512 or start != 32768:
            raise ValueError("Rockchip requires the EFI system partition at 16 MiB")
        return image
    # Extract every root-level tree to catch a leftover for a different Pi.
    subprocess.run(["mcopy", "-i", image, "::/*.dtb", stage], check=True)
    trees = {path.name.casefold() for path in stage.iterdir() if path.suffix.casefold() == ".dtb"}
    if trees != {name for name in BOARD_FILES[board] if name.endswith(".dtb")}:
        raise ValueError(f"unexpected device trees for {board}: {sorted(trees)}")
    for name in (*firmware(board), *UBOOT, "config.txt"):
        if not name.endswith(".dtb"):
            subprocess.run(["mcopy", "-i", image, f"::/{name}", stage / Path(name).name], check=True)
    files = verified_files(board, stage)
    if (stage / "config.txt").read_bytes() != files["config.txt"]:
        raise ValueError("unexpected SD boot configuration")
    return image


def install(board, stage, esp):
    from arm64_esp import verify_loader
    files = verified_files(board, stage)
    verify_loader(esp / "EFI/BOOT/BOOTAA64.EFI")
    existing = {entry.name.casefold() for entry in esp.iterdir()}
    # A second Pi tree could start U-Boot on a different board from the
    # one the kernel image was sealed for. Check before writing any files.
    for names in BOARD_FILES.values():
        for name in names:
            if name.endswith(".dtb") and name not in files and name.casefold() in existing:
                raise ValueError(f"ESP contains a different board's device tree: {name}")
    for name in files:
        if name.casefold() in existing:
            raise ValueError(f"refusing to replace existing ESP file {name}")
    for name, data in files.items():
        path = esp / name
        with path.open("xb") as out:
            out.write(data)
            out.flush()
            os.fsync(out.fileno())
        if path.read_bytes() != data:
            raise ValueError(f"ESP verification failed for {name}")


def main():
    # The image builder asks about every hardware profile, including PCs.
    if len(sys.argv) == 3 and sys.argv[1] == "--rockchip-config":
        print(ROCKCHIP_BOARDS.get(sys.argv[2], ""))
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("board", choices=[*BOARD_FILES, *ROCKCHIP_BOARDS])
    parser.add_argument("stage", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--verify-disk", type=Path, nargs=2, metavar=("RAW", "KERNEL_LAYER"))
    mode.add_argument("--install", type=Path, metavar="ESP")
    mode.add_argument("--check-profile", action="store_true", help="check the image profile on stdin before staging")
    args = parser.parse_args()
    if args.board not in BOARD_FILES and args.verify_disk is None and not args.check_profile:
        parser.error("only Raspberry Pi firmware is staged on the ESP")
    if args.check_profile:
        profile = json.load(sys.stdin)
        if (not isinstance(profile, dict) or profile.get("schema_version") != 1
                or profile.get("architecture") != "aarch64" or profile.get("id") != args.board):
            raise ValueError(f"the image is not built for {args.board}")
        if args.board in ROCKCHIP_BOARDS:
            return
    if args.verify_disk is not None:
        from board_boot import verify_uki
        raw, kernel = args.verify_disk
        image = verify_disk(args.board, args.stage, raw)
        verify_uki(args.board, args.stage, image, kernel, medium="sd")
    elif args.install is None:
        prepare(args.board, args.stage)
    else:
        install(args.board, args.stage, args.install)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, tarfile.TarError, subprocess.SubprocessError) as error:
        sys.exit(f"SD boot files: {error}")
