#!/usr/bin/env python3
"""A small drive for the Disks walk: a GPT disk with one FAT32 partition, written in a check.

The walk runs in a micro-VM whose guest attaches the file as a second disk (`vm = { disks = [...] }`
in t.toml), so the Disks app lists a real drive with a partition and a name on it rather than an
empty machine. Its guest has no tool to make a filesystem, and committing a binary would put a
generated blob in the tree, so the image is written here from the layout alone: a protective MBR,
a primary and backup GPT, and a FAT32 filesystem with a volume label and one file.

    python3 -I tools/ci/walk-disk.py OUT

The image is deterministic: the same command writes the same bytes, so the check keys on the
script and its own inputs alone. The script reads back what it wrote and fails on any field that
does not answer, so a malformed image is the check's failure here rather than the walk's later.
"""

import os
import struct
import sys
import zlib

SECTOR = 512
# The partition starts at 1 MiB, as a GPT usually lays it out, and holds 40 MiB: 512-byte
# clusters are more than 65525 of them, which is the count a FAT32 volume is sized for.
PART_FIRST = 2048
PART_SECTORS = 81920
# The backup GPT takes the 33 sectors after the partition: 32 of entries and the header.
TOTAL_SECTORS = PART_FIRST + PART_SECTORS + 33
LABEL = "WALKDISK"
FILE_NAME = "hello.txt"
FILE_BODY = b"the walk's disk\n"

# The GPT's own identifiers: fixed, so the image is the same on every run.
DISK_GUID = bytes.fromhex("57414c4b000000000000000000000001")
PART_GUID = bytes.fromhex("57414c4b000000000000000000000002")
# "Microsoft basic data", in the mixed-endian order GPT stores a GUID.
BASIC_DATA = bytes.fromhex("a2a0d0ebe5b9334487c068b6b07a9a6b")

RESERVED = 32
NUM_FATS = 2
SECTORS_PER_CLUSTER = 1


def fat_geometry(part_sectors):
    """The reserved, per-FAT and data sector counts and the cluster count of the volume."""
    reserved = RESERVED
    fats = NUM_FATS
    clusters_guess = (part_sectors) // SECTORS_PER_CLUSTER
    for _ in range(8):
        fat = -(-((clusters_guess + 2) * 4) // SECTOR)  # ceil
        data = part_sectors - reserved - fats * fat
        clusters = data // SECTORS_PER_CLUSTER
        if clusters == clusters_guess:
            return reserved, fat, data, clusters
        clusters_guess = clusters
    raise SystemExit("walk-disk: the FAT size does not settle")


def crc(data):
    return zlib.crc32(data) & 0xFFFFFFFF


def protective_mbr():
    mbr = bytearray(SECTOR)
    entry = 446
    mbr[entry] = 0x00
    mbr[entry + 1:entry + 4] = b"\x00\x02\x00"
    mbr[entry + 4] = 0xEE
    mbr[entry + 5:entry + 8] = b"\xff\xff\xff"
    struct.pack_into("<I", mbr, entry + 8, 1)
    struct.pack_into("<I", mbr, entry + 12, min(TOTAL_SECTORS - 1, 0xFFFFFFFF))
    mbr[510:512] = b"\x55\xaa"
    return bytes(mbr)


def gpt_header(current, backup, entries_lba, entries_crc):
    header = bytearray(92)
    header[0:8] = b"EFI PART"
    struct.pack_into("<I", header, 8, 0x00010000)
    struct.pack_into("<I", header, 12, 92)
    struct.pack_into("<I", header, 16, 0)  # the CRC, filled once the rest is written
    struct.pack_into("<Q", header, 24, current)
    struct.pack_into("<Q", header, 32, backup)
    struct.pack_into("<Q", header, 40, 34)
    struct.pack_into("<Q", header, 48, TOTAL_SECTORS - 34)
    header[56:72] = DISK_GUID
    struct.pack_into("<Q", header, 72, entries_lba)
    struct.pack_into("<I", header, 80, 128)
    struct.pack_into("<I", header, 84, 128)
    struct.pack_into("<I", header, 88, entries_crc)
    struct.pack_into("<I", header, 16, crc(header))
    return bytes(header)


def gpt_entries():
    entries = bytearray(128 * 128)
    struct.pack_into("<16s", entries, 0, BASIC_DATA)
    struct.pack_into("<16s", entries, 16, PART_GUID)
    struct.pack_into("<Q", entries, 32, PART_FIRST)
    struct.pack_into("<Q", entries, 40, PART_FIRST + PART_SECTORS - 1)
    struct.pack_into("<Q", entries, 48, 0)
    name = LABEL.encode("utf-16-le")
    entries[56:56 + len(name)] = name
    return bytes(entries)


def gpt_sectors():
    """The sectors before the partition (protective MBR and primary GPT) and after it (the
    backup GPT), as a GPT disk carries both."""
    entries = gpt_entries()
    entries_crc = crc(entries)
    primary = gpt_header(1, TOTAL_SECTORS - 1, 2, entries_crc)
    backup = gpt_header(TOTAL_SECTORS - 1, 1, TOTAL_SECTORS - 33, entries_crc)
    head = bytearray(SECTOR * PART_FIRST)
    head[0:SECTOR] = protective_mbr()
    head[SECTOR:2 * SECTOR] = primary.ljust(SECTOR, b"\x00")
    head[2 * SECTOR:34 * SECTOR] = entries
    tail = bytes(entries) + backup.ljust(SECTOR, b"\x00")
    return bytes(head), tail


def short_name(name):
    """An 8.3 name: the base and extension, padded, and its entry's case byte."""
    base, _, ext = name.rpartition(".")
    if not base:
        base, ext = ext, ""
    return (base.upper().ljust(8)[:8] + ext.upper().ljust(3)[:3]).encode("ascii")


def name_checksum(short):
    checksum = 0
    for value in short:
        checksum = (((checksum & 1) << 7) + (checksum >> 1) + value) & 0xFF
    return checksum


def long_name_entries(name, short):
    """The long-file-name entries that show `name` over a `short` 8.3 name."""
    checksum = name_checksum(short)
    units = list(struct.unpack("<" + "H" * (len(name) * 2 // 2), name.encode("utf-16-le")))
    units.append(0)
    chunks = [units[i:i + 13] for i in range(0, len(units), 13)]
    entries = []
    for index in range(len(chunks), 0, -1):
        values = chunks[index - 1] + [0xFFFF] * (13 - len(chunks[index - 1]))
        row = bytearray(32)
        row[0] = index | (0x40 if index == len(chunks) else 0)
        row[11] = 0x0F
        row[13] = checksum
        row[1:11] = struct.pack("<5H", *values[:5])
        row[14:26] = struct.pack("<6H", *values[5:11])
        row[28:32] = struct.pack("<2H", *values[11:])
        entries.append(bytes(row))
    return entries


def fat(part_sectors):
    """The FAT32 partition's sectors: boot and backup sectors, the FATs, and the two clusters
    the volume uses for its root directory and its one file."""
    reserved, fat_sectors, _data, clusters = fat_geometry(part_sectors)
    data_start = reserved + NUM_FATS * fat_sectors
    image = bytearray(part_sectors * SECTOR)

    boot = memoryview(image)[:SECTOR]
    boot[0:3] = b"\xeb\x58\x90"
    boot[3:11] = b"MSWIN4.1"
    struct.pack_into("<H", boot, 11, SECTOR)
    boot[13] = SECTORS_PER_CLUSTER
    struct.pack_into("<H", boot, 14, reserved)
    boot[16] = NUM_FATS
    struct.pack_into("<H", boot, 17, 0)
    struct.pack_into("<H", boot, 19, 0)
    boot[21] = 0xF8
    struct.pack_into("<H", boot, 22, 0)
    struct.pack_into("<H", boot, 24, 63)
    struct.pack_into("<H", boot, 26, 255)
    struct.pack_into("<I", boot, 28, PART_FIRST)
    struct.pack_into("<I", boot, 32, part_sectors)
    struct.pack_into("<I", boot, 36, fat_sectors)
    struct.pack_into("<H", boot, 40, 0)
    struct.pack_into("<H", boot, 42, 0)
    struct.pack_into("<I", boot, 44, 2)
    struct.pack_into("<H", boot, 48, 1)
    struct.pack_into("<H", boot, 50, 6)
    boot[64] = 0x80
    boot[66] = 0x29
    struct.pack_into("<I", boot, 67, 0x57414C4B)
    boot[71:82] = LABEL.ljust(11).encode("ascii")
    boot[82:90] = b"FAT32   "
    boot[510:512] = b"\x55\xaa"

    fsinfo = bytearray(SECTOR)
    struct.pack_into("<I", fsinfo, 0, 0x41615252)
    struct.pack_into("<I", fsinfo, 484, 0x61417272)
    struct.pack_into("<I", fsinfo, 488, clusters - 1)
    struct.pack_into("<I", fsinfo, 492, 4)
    struct.pack_into("<I", fsinfo, 508, 0xAA550000)
    # The boot sector and its FSInfo are kept again at sectors 6 and 7, as a FAT32 volume does.
    image[1 * SECTOR:2 * SECTOR] = fsinfo
    image[6 * SECTOR:7 * SECTOR] = bytes(boot)
    image[7 * SECTOR:8 * SECTOR] = fsinfo

    entries = bytearray(fat_sectors * SECTOR)
    struct.pack_into("<I", entries, 0, 0x0FFFFFF8)
    struct.pack_into("<I", entries, 4, 0x0FFFFFFF)
    struct.pack_into("<I", entries, 8, 0x0FFFFFFF)  # root directory, one cluster
    struct.pack_into("<I", entries, 12, 0x0FFFFFFF)  # the file, one cluster
    for index in range(NUM_FATS):
        start = (reserved + index * fat_sectors) * SECTOR
        image[start:start + fat_sectors * SECTOR] = entries

    short = short_name(FILE_NAME)
    file_entry = bytearray(32)
    file_entry[0:11] = short
    file_entry[11] = 0x20
    struct.pack_into("<H", file_entry, 26, 3)
    struct.pack_into("<I", file_entry, 28, len(FILE_BODY))
    label_entry = bytearray(32)
    label_entry[0:11] = LABEL.ljust(11).encode("ascii")
    label_entry[11] = 0x08
    root = b"".join([bytes(label_entry), *long_name_entries(FILE_NAME, short),
                     bytes(file_entry), b"\x00" * 32])
    root_at = data_start * SECTOR
    image[root_at:root_at + len(root)] = root
    data_at = (data_start + SECTORS_PER_CLUSTER) * SECTOR
    image[data_at:data_at + len(FILE_BODY)] = FILE_BODY
    return bytes(image)


def verify(image):
    """Read back every field the walk relies on, and fail loudly if one does not answer."""
    if image[510:512] != b"\x55\xaa" or image[446 + 4] != 0xEE:
        raise SystemExit("walk-disk: the protective MBR does not answer")
    header = image[SECTOR:2 * SECTOR]
    if header[0:8] != b"EFI PART":
        raise SystemExit("walk-disk: the primary GPT header does not answer")
    stored = struct.unpack_from("<I", header, 16)[0]
    checked = bytearray(header[:92])
    struct.pack_into("<I", checked, 16, 0)
    if crc(checked) != stored:
        raise SystemExit("walk-disk: the GPT header's CRC does not answer")
    entries = image[2 * SECTOR:34 * SECTOR]
    if struct.unpack_from("<I", header, 88)[0] != crc(entries):
        raise SystemExit("walk-disk: the GPT entries' CRC does not answer")
    backup = image[(TOTAL_SECTORS - 1) * SECTOR:TOTAL_SECTORS * SECTOR]
    if backup[0:8] != b"EFI PART":
        raise SystemExit("walk-disk: the backup GPT header does not answer")
    backup_crc = struct.unpack_from("<I", backup, 16)[0]
    checked = bytearray(backup[:92])
    struct.pack_into("<I", checked, 16, 0)
    if crc(checked) != backup_crc:
        raise SystemExit("walk-disk: the backup GPT header's CRC does not answer")
    if image[(TOTAL_SECTORS - 33) * SECTOR:(TOTAL_SECTORS - 1) * SECTOR] != entries:
        raise SystemExit("walk-disk: the backup GPT entries do not answer")
    first, last = struct.unpack_from("<QQ", entries, 32)
    if (first, last) != (PART_FIRST, PART_FIRST + PART_SECTORS - 1):
        raise SystemExit(f"walk-disk: the partition spans {first}..{last}")

    part = image[PART_FIRST * SECTOR:(PART_FIRST + PART_SECTORS) * SECTOR]
    if struct.unpack_from("<H", part, 11)[0] != SECTOR or part[13] != SECTORS_PER_CLUSTER:
        raise SystemExit("walk-disk: the FAT boot sector's geometry does not answer")
    if part[71:82].decode("ascii") != LABEL.ljust(11):
        raise SystemExit("walk-disk: the volume label does not answer")
    reserved, fat_sectors, _data, _clusters = fat_geometry(PART_SECTORS)
    fat_at = reserved * SECTOR
    if struct.unpack_from("<I", part, fat_at + 8)[0] != 0x0FFFFFFF:
        raise SystemExit("walk-disk: the root directory is not the FAT's second cluster")
    if struct.unpack_from("<I", part, fat_at + 12)[0] != 0x0FFFFFFF:
        raise SystemExit("walk-disk: the file's cluster chain does not answer")
    root_at = (reserved + NUM_FATS * fat_sectors) * SECTOR
    short = short_name(FILE_NAME)
    if part[root_at:root_at + 11] != b"WALKDISK   ":
        raise SystemExit("walk-disk: the volume label entry does not answer")
    file_entry = part[root_at + 64:root_at + 64 + 32]
    if file_entry[0:11] != short:
        raise SystemExit("walk-disk: the file's entry does not answer")
    if long_name_entries(FILE_NAME, short)[0] != part[root_at + 32:root_at + 64]:
        raise SystemExit("walk-disk: the file's long name does not answer")
    cluster = struct.unpack_from("<H", file_entry, 26)[0]
    size = struct.unpack_from("<I", file_entry, 28)[0]
    data_at = (reserved + NUM_FATS * fat_sectors + (cluster - 2) * SECTORS_PER_CLUSTER) * SECTOR
    if part[data_at:data_at + size] != FILE_BODY:
        raise SystemExit("walk-disk: the file's contents do not answer")
    return (PART_SECTORS, fat_sectors)


def main(argv):
    if len(argv) != 2:
        raise SystemExit("usage: walk-disk.py OUT")
    out = argv[1]
    head, tail = gpt_sectors()
    image = head + fat(PART_SECTORS) + tail
    if len(image) != TOTAL_SECTORS * SECTOR:
        raise SystemExit(f"walk-disk: the image is {len(image)} bytes, not a whole disk")
    part_sectors, fat_sectors = verify(image)
    os.makedirs(os.path.dirname(out) or ".", exist_ok=True)
    with open(out, "wb") as disk:
        disk.write(image)
    print(f"walk-disk: {out}: {TOTAL_SECTORS * SECTOR} bytes, a GPT with one {LABEL} "
          f"FAT32 partition of {part_sectors} sectors ({fat_sectors} sectors a FAT) "
          f"holding {FILE_NAME}")


if __name__ == "__main__":
    main(sys.argv)
