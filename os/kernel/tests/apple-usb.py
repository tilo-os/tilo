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

    # Ultra machines have a bus per die. Count only enabled controllers
    # and PHYs on the same bus, including the common fallback bindings.
    for bus in children("/"):
        if bus.split("@")[0] != "soc" or properties(f"/{bus}")[1] != "okay":
            continue
        bindings = set()
        for node in children(f"/{bus}"):
            if node.split("@")[0] not in ("usb", "phy"):
                continue
            compatible, status = properties(f"/{bus}/{node}")
            if status == "okay":
                bindings.update(compatible.split())
        if {"apple,t8103-dwc3", "apple,t8103-atcphy"} <= bindings:
            return
    raise SystemExit(f"{tree}: missing an enabled Apple USB controller or PHY")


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
