#!/usr/bin/env bash
# Read the installed UKI from a real FAT partition for both USB boot paths.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/disk"
python3 -I - "$work" <<'PY'
import sys
from pathlib import Path

sys.path.insert(0, "os/tests")
from test_development_boot import SEAL, synthetic_uki

root = Path(sys.argv[1])
(root / "seal").write_text(SEAL)
kernel = b"Apple test kernel"
(root / "secureboot").mkdir()
(root / "secureboot/vmlinuz").write_bytes(kernel)
apple = [(b".uname", b"7.2.apple16k\0")]
cmdline = f"tilo.generation=7 tilo.hardware=apple-j274 composefs={SEAL}".encode() + b"\0"
(root / "apple.efi").write_bytes(synthetic_uki("aarch64", cmdline, kernel=kernel, extra_sections=apple))
(root / "static.efi").write_bytes(synthetic_uki("aarch64", cmdline, kernel=kernel, extra_sections=apple + [(b".dtb", b"static")]))
PY
raw=$work/disk.img
truncate -s 100M "$raw"
printf 'label: gpt\nstart=2048, size=196608, type=U\n' | sfdisk "$raw" >/dev/null
esp="$raw@@1048576"
mformat -F -i "$esp" -T 196608 ::
mmd -i "$esp" ::/EFI ::/EFI/BOOT
mcopy -i "$esp" "${1:?supply an ARM64 EFI application}" ::/EFI/BOOT/BOOTAA64.EFI
digest=$(<"$work/seal")
uki="/EFI/Linux/bootc/bootc_composefs-$digest.efi"
python3 -I os/tests/board_boot_fixture.py "$work" "$esp" lenovo-21n1-lcd lenovo-21n1-oled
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
# The MacBook Air and Mac mini share the M1 kernel. Relabelling the export
# directory must not be enough to turn one into the other.
echo apple-j313 > "$work/board"
if bash tools/ci/publish/board-media.sh usb apple-j313 "$work" "$work/air" "$work" 2>"$work/error"; then
  echo 'exported a Mac mini disk as a MacBook Air' >&2
  exit 1
fi
grep -Fq 'requested Mac profile apple-j313' "$work/error"
test ! -e "$work/air"
for failure in static mismatch; do
  mkdir "$work/$failure"
  if [[ $failure == static ]]; then
    mcopy -o -i "$esp" "$work/static.efi" "::$uki"
  else
    mcopy -o -i "$esp" "$work/apple.efi" "::$uki"
    echo other > "$work/secureboot/vmlinuz"
  fi
  if python3 -I os/dev/board_boot.py apple-j274 "$work/$failure" "$raw" "$work" 2>"$work/$failure/error"; then
    echo "accepted an invalid Apple boot image ($failure)" >&2
    exit 1
  fi
done
grep -Fq 'firmware device tree' "$work/static/error"
grep -Fq 'differs from the Apple' "$work/mismatch/error"
mcopy -o -i "$esp" "$work/lenovo-21n1-lcd.efi" "::$uki"

# An otherwise correct LCD image must also boot the deployment in the entry.
wrong=${uki/$digest/${digest//a/b}}
echo "uki $wrong" > "$work/boot.conf"
mcopy -o -i "$esp" "$work/boot.conf" ::/loader/entries/
mren -i "$esp" "::$uki" "::$wrong"
mkdir "$work/readback"
if python3 -I os/dev/board_boot.py lenovo-21n1-lcd "$work/readback" "$raw" "$work" 2>"$work/error"; then
  echo 'accepted a boot entry for the wrong composefs deployment' >&2
  exit 1
fi
grep -Fq 'disagree about the composefs deployment' "$work/error"
