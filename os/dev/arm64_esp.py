"""Check the ARM64 fallback loader on a raw GPT disk without mounting it."""
import json
import subprocess

from development_boot import loader as verifier


def verify_loader(loader):
    if not loader.is_file() or loader.is_symlink() or not 0 < loader.stat().st_size <= 9 * 1024 * 1024:
        raise ValueError("the ESP lacks the ARM64 fallback loader EFI/BOOT/BOOTAA64.EFI")
    data, _ = verifier.envelope.normalized_image(loader, require_certificate=False)
    verifier.require_native_application(data, "aarch64")


def read_esp(disk, stage):
    table = json.loads(subprocess.check_output(["sfdisk", "--json", disk]))["partitiontable"]
    esps = [part for part in table["partitions"]
            if part["type"].lower() == "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"]
    if table["label"] != "gpt" or table["unit"] != "sectors" or len(esps) != 1:
        raise ValueError("expected one EFI system partition on a GPT disk")
    image = f"{disk}@@{esps[0]['start'] * table['sectorsize']}"
    loader = stage / "BOOTAA64.EFI"
    subprocess.run(["mcopy", "-i", image, "::/EFI/BOOT/BOOTAA64.EFI", loader], check=True)
    verify_loader(loader)
    return image, table["sectorsize"], esps[0]["start"]
