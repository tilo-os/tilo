"""List external USB development profiles after checking the kernel RPM's reference trees."""

from pathlib import Path
import subprocess
import sys
import tomllib

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "dev"))
from hardware_profile import APPLE_USB_MODELS  # noqa: E402


def check_tree(tree: Path, board: str, soc: str) -> None:
    def children(node):
        return subprocess.check_output(["fdtget", "-l", tree, node], text=True).split()

    def properties(node):
        return subprocess.check_output(
            ["fdtget", "-t", "s", "-d", "okay", tree, node, "compatible", node, "status"],
            text=True,
        ).splitlines()

    compatible, status = properties("/")
    if status != "okay" or compatible.split()[:2] != [f"apple,{board}", f"apple,{soc}"]:
        raise SystemExit(f"{tree}: wrong model or SoC")

    def cells(path, key):
        return subprocess.check_output(
            ["fdtget", "-t", "u", "-d", "", tree, path, key], text=True
        ).split()

    # An enabled PHY on a different port cannot bring up the boot drive.
    # Apple DWC3 uses one argument per PHY handle (USB2 or USB3).
    phy = "apple,t8122-atcphy" if soc == "t8122" else "apple,t8103-atcphy"
    for bus in children("/"):
        if bus.split("@")[0] != "soc" or properties(f"/{bus}")[1] != "okay":
            continue
        enabled = set()
        connected = set()
        for node in children(f"/{bus}"):
            if node.split("@")[0] not in ("usb", "phy"):
                continue
            path = f"/{bus}/{node}"
            compatible, status = properties(path)
            if status != "okay":
                continue
            if phy in compatible.split():
                enabled.update(cells(path, "phandle"))
            elif "apple,t8103-dwc3" in compatible.split():
                connected.update(cells(path, "phys")[::2])
        if enabled & connected:
            return
    raise SystemExit(f"{tree}: no enabled Apple USB controller connected to an enabled PHY")


if __name__ == "__main__":
    # Every disk offered by the development publisher must be covered by
    # the reference-tree and early-driver checks for this exact kernel.
    inventory = Path(__file__).resolve().parents[2] / "hardware/apple-usb.toml"
    models = tomllib.loads(inventory.read_text())["apple_usb_models"]
    unchecked = {model["name"] for model in models}
    for soc, boards in APPLE_USB_MODELS.items():
        for board in boards:
            check_tree(Path(sys.argv[1]) / f"{soc}-{board}.dtb", board, soc)
            unchecked.discard(board)
            print(f"apple-{board}")
    if unchecked:
        raise SystemExit(f"Macs without a checked kernel profile: {sorted(unchecked)}")
