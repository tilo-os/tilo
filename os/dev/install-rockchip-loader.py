#!/usr/bin/env python3
"""Install a Rockchip idbloader and U-Boot into a GPT disk's leading gap.

The mask ROM reads idbloader.img at LBA 64 and U-Boot at LBA 16384. Only the
reserved rockchip-loader partition may precede the ESP at LBA 32768.
"""

from __future__ import annotations

import argparse
import struct
from pathlib import Path
from uuid import UUID


SECTOR = 512
IDBLOADER_LBA = 64
UBOOT_LBA = 16384
MINIMUM_PARTITION_LBA = 32768
GPT_SIGNATURE = b"EFI PART"
LINUX_GENERIC = UUID("0fc63daf-8483-4772-8e79-3d69d8477de4").bytes_le
LOADER_LABEL = "rockchip-loader".encode("utf-16-le").ljust(72, b"\0")


def check_layout(image: Path) -> None:
    """Only the labelled 15 MiB reservation from disk-image.sh can contain U-Boot."""
    with image.open("rb") as handle:
        header = handle.read(2 * SECTOR)[SECTOR:2 * SECTOR]
    if len(header) != SECTOR or not header.startswith(GPT_SIGNATURE):
        raise ValueError("disk has no GPT header in LBA 1")
    entry_lba, num_entries, entry_size = struct.unpack_from("<QII", header, 72)
    if entry_lba < 2 or not 128 <= entry_size <= 4096 or not 1 <= num_entries <= 128:
        raise ValueError("GPT partition entry array is not a supported layout")
    if entry_lba * SECTOR + num_entries * entry_size > IDBLOADER_LBA * SECTOR:
        raise ValueError("GPT partition entries overlap idbloader.img")
    with image.open("rb") as handle:
        handle.seek(entry_lba * SECTOR)
        table = handle.read(num_entries * entry_size)
    if len(table) != num_entries * entry_size:
        raise ValueError("GPT partition entry array is truncated")
    unused = bytes(16)
    reserved = False
    has_partition = False
    for index in range(num_entries):
        entry = table[index * entry_size:(index + 1) * entry_size]
        if entry[:16] == unused:
            continue
        start, end = struct.unpack_from("<QQ", entry, 32)
        if end < start:
            raise ValueError("GPT partition end is before its start")
        if start >= MINIMUM_PARTITION_LBA:
            has_partition = True
        elif end >= MINIMUM_PARTITION_LBA:
            raise ValueError(f"the ESP and root must start at or after LBA {MINIMUM_PARTITION_LBA}")
        elif (not reserved and (start, end) == (2048, MINIMUM_PARTITION_LBA - 1)
              and entry[:16] == LINUX_GENERIC and entry[56:128] == LOADER_LABEL):
            reserved = True
        else:
            raise ValueError("unexpected partition in the Rockchip loader gap")
    if not has_partition:
        raise ValueError("Rockchip loader requires a GPT disk with a partition after the gap")


def install(image: Path, idbloader: Path, uboot: Path, *, verify_only: bool = False) -> None:
    for path in (image, idbloader, uboot):
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"Rockchip loader input must be a regular file: {path}")
    check_layout(image)
    loader = idbloader.read_bytes()
    fit = uboot.read_bytes()
    if not loader or not fit:
        raise ValueError("Rockchip loader images are empty")
    if len(loader) > (UBOOT_LBA - IDBLOADER_LBA) * SECTOR:
        raise ValueError("idbloader.img overlaps the U-Boot image")
    if len(fit) > (MINIMUM_PARTITION_LBA - UBOOT_LBA) * SECTOR:
        raise ValueError("u-boot.itb extends into the ESP")
    with image.open("rb" if verify_only else "r+b") as handle:
        for lba, data, source in ((IDBLOADER_LBA, loader, idbloader), (UBOOT_LBA, fit, uboot)):
            if not verify_only:
                handle.seek(lba * SECTOR)
                handle.write(data)
            handle.seek(lba * SECTOR)
            if handle.read(len(data)) != data:
                raise ValueError(f"{source.name} mismatch at LBA {lba}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("idbloader", type=Path)
    parser.add_argument("uboot", type=Path)
    parser.add_argument("--verify-only", action="store_true", help="compare the converted disk without writing")
    args = parser.parse_args()
    try:
        install(args.image, args.idbloader, args.uboot, verify_only=args.verify_only)
    except (OSError, ValueError) as error:
        parser.exit(1, f"rockchip loader rejected: {error}\n")


if __name__ == "__main__":
    main()
