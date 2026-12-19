#!/usr/bin/env bash
# Read the installed UKI from a real FAT partition for both USB boot paths.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/disk" "$work/blobs/sha256"
python3 -I - "$work" <<'PY'
import hashlib, io, json, struct, sys, tarfile
from pathlib import Path

sys.path.insert(0, "os/tests")
from test_development_boot import SEAL, synthetic_uki

root = Path(sys.argv[1])
(root / "seal").write_text(SEAL)
with tarfile.open(root / "kernel.tar", "w") as archive:
    for panel in ("-oled", ""):
        dtb = struct.pack(">II", 0xd00dfeed, 40) + panel.encode().ljust(32, b"\0")
        entry = tarfile.TarInfo(f"usr/lib/modules/7.2/dtb/qcom/x1e78100-lenovo-thinkpad-t14s{panel}.dtb")
        entry.size = len(dtb)
        archive.addfile(entry, io.BytesIO(dtb))
        if not panel:
            lcd = synthetic_uki("aarch64", extra_sections=[(b".dtb", dtb), (b".uname", b"7.2\0")])
            (root / "lcd.efi").write_bytes(lcd)
kernel = b"Apple test kernel"
(root / "secureboot").mkdir()
(root / "secureboot/vmlinuz").write_bytes(kernel)
apple = [(b".uname", b"7.2.apple16k\0")]
(root / "apple.efi").write_bytes(synthetic_uki("aarch64", kernel=kernel, extra_sections=apple))
(root / "static.efi").write_bytes(synthetic_uki("aarch64", kernel=kernel, extra_sections=apple + [(b".dtb", dtb)]))
digest = hashlib.sha256((root / "kernel.tar").read_bytes()).hexdigest()
(root / "kernel.tar").rename(root / "blobs/sha256" / digest)
(root / "fragment.json").write_text(json.dumps({"layers": [{"digest": "sha256:" + digest}]}))
PY
raw=$work/disk.img
truncate -s 100M "$raw"
printf 'label: gpt\nstart=2048, size=196608, type=U\n' | sfdisk "$raw" >/dev/null
esp="$raw@@1048576"
mformat -F -i "$esp" -T 196608 ::
mmd -i "$esp" ::/EFI ::/EFI/BOOT ::/EFI/Linux ::/EFI/Linux/bootc ::/loader ::/loader/entries
mcopy -i "$esp" "${1:?supply an ARM64 EFI application}" ::/EFI/BOOT/BOOTAA64.EFI
digest=$(<"$work/seal")
uki="/EFI/Linux/bootc/bootc_composefs-$digest.efi"
echo "uki $uki" > "$work/boot.conf"
mcopy -i "$esp" "$work/boot.conf" ::/loader/entries/
mcopy -i "$esp" "$work/lcd.efi" "::$uki"
qemu-img convert -f raw -O qcow2 "$raw" "$work/disk/disk.qcow2"
echo revision > "$work/revision"
echo digest > "$work/digest"
echo lenovo-21n1-lcd > "$work/board"
bash tools/ci/publish/board-media.sh usb lenovo-21n1-lcd "$work" "$work/lcd" "$work"
zstd -dc "$work/lcd/tilo-dev-lenovo-21n1-lcd.img.zst" | cmp "$raw" -
echo lenovo-21n1-oled > "$work/board"
if bash tools/ci/publish/board-media.sh usb lenovo-21n1-oled "$work" "$work/oled" "$work" 2>"$work/error"; then
  echo 'exported the LCD disk as OLED' >&2
  exit 1
fi
grep -Fq 'x1e78100-lenovo-thinkpad-t14s-oled.dtb' "$work/error"
test ! -e "$work/oled"

# Apple needs the exact kernel and a device tree supplied at boot.
echo apple-j274 > "$work/board"
mcopy -o -i "$esp" "$work/apple.efi" "::$uki"
qemu-img convert -f raw -O qcow2 "$raw" "$work/disk/disk.qcow2"
bash tools/ci/publish/board-media.sh usb apple-j274 "$work" "$work/apple" "$work"
zstd -dc "$work/apple/tilo-dev-apple-j274.img.zst" | cmp "$raw" -
for failure in static mismatch; do
  mkdir "$work/$failure"
  if [[ $failure == static ]]; then
    mcopy -o -i "$esp" "$work/static.efi" "::$uki"
  else
    mcopy -o -i "$esp" "$work/apple.efi" "::$uki"
    echo other > "$work/secureboot/vmlinuz"
  fi
  if python3 -I os/dev/verify-board-usb.py apple-j274 "$work/$failure" "$raw" "$work" 2>"$work/$failure/error"; then
    echo "accepted an invalid Apple boot image ($failure)" >&2
    exit 1
  fi
done
grep -Fq 'firmware device tree' "$work/static/error"
grep -Fq 'differs from the Apple' "$work/mismatch/error"
mcopy -o -i "$esp" "$work/lcd.efi" "::$uki"

# An otherwise correct LCD image must also boot the deployment in the entry.
wrong=${uki/$digest/${digest//a/b}}
echo "uki $wrong" > "$work/boot.conf"
mcopy -o -i "$esp" "$work/boot.conf" ::/loader/entries/
mren -i "$esp" "::$uki" "::$wrong"
mkdir "$work/readback"
if python3 -I os/dev/verify-board-usb.py lenovo-21n1-lcd "$work/readback" "$raw" "$work" 2>"$work/error"; then
  echo 'accepted a boot entry for the wrong composefs deployment' >&2
  exit 1
fi
grep -Fq 'disagree about the composefs deployment' "$work/error"
