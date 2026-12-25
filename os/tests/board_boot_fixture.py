"""Put a synthetic bootc deployment and matching kernel layer on a test disk."""
import hashlib
import io
import json
from pathlib import Path
import struct
import subprocess
import sys
import tarfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "dev"))
from test_development_boot import SEAL, synthetic_uki
import hardware_profile


def pi_500_trees(root):
    """Only the D0 tree ships in the kernel. The UKI gets the derived tree."""
    base = root / "d0.dtb"
    out = root / "500.dtb"
    subprocess.run(["dtc", "-@", "-O", "dtb", "-o", base, Path(__file__).with_name("pi-5-d0.dts")], check=True)
    subprocess.run(["bash", Path(__file__).resolve().parents[1] / "dev/pi-500-tree.sh", base, out], check=True)
    assert subprocess.check_output(["fdtget", "-t", "s", out, "/", "model"]).strip() == b"Raspberry Pi 500"
    assert subprocess.check_output(["fdtget", "-t", "s", out, "/", "compatible"]).split() == [
        b"raspberrypi,500", b"brcm,bcm2712-d0",
    ]
    return {"raspberry-pi-5-d0": base.read_bytes(), "raspberry-pi-500": out.read_bytes()}


def write_layer(root, boards):
    trees = pi_500_trees(root) if "raspberry-pi-500" in boards else {}
    blobs = root / "blobs/sha256"
    blobs.mkdir(parents=True)
    with tarfile.open(root / "kernel.tar", "w") as archive:
        for board in boards:
            name = hardware_profile.load_definition(board)["devicetree"]
            tree = trees.get(board) or struct.pack(">II", 0xd00dfeed, 40) + hashlib.sha256(name.encode()).digest()
            if board != "raspberry-pi-500":
                entry = tarfile.TarInfo(f"usr/lib/modules/7.2/dtb/{name}")
                entry.size = len(tree)
                archive.addfile(entry, io.BytesIO(tree))
            uki = synthetic_uki("aarch64", extra_sections=[(b".dtb", tree), (b".uname", b"7.2\0")])
            (root / f"{board}.efi").write_bytes(uki)
    digest = hashlib.sha256((root / "kernel.tar").read_bytes()).hexdigest()
    (root / "kernel.tar").rename(blobs / digest)
    (root / "fragment.json").write_text(json.dumps({"layers": [{"digest": "sha256:" + digest}]}))


def install(root, esp, board):
    path = f"/EFI/Linux/bootc/bootc_composefs-{SEAL}.efi"
    subprocess.run(["mmd", "-i", esp, "::/EFI/Linux", "::/EFI/Linux/bootc", "::/loader", "::/loader/entries"],
                   check=True)
    (root / "boot.conf").write_text(f"uki {path}\n")
    subprocess.run(["mcopy", "-i", esp, root / "boot.conf", "::/loader/entries/"], check=True)
    subprocess.run(["mcopy", "-i", esp, root / f"{board}.efi", "::" + path], check=True)


if __name__ == "__main__":
    root, esp, board, *others = sys.argv[1:]
    root = Path(root)
    write_layer(root, [board, *others])
    install(root, esp, board)
