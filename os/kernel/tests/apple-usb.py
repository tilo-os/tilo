"""List external USB development profiles after checking the kernel RPM's reference trees."""

from pathlib import Path
import subprocess
import sys
import tomllib

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "dev"))
from hardware_profile import APPLE_USB_MODELS, load_definition  # noqa: E402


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

    def studio_port(bus, nodes):
        # Both Studio trees put the rear USB-A xHCI controller on PCIe
        # port 3, bus 4. The endpoint itself enumerates only on hardware.
        darts = set()
        for node in nodes:
            if node.startswith("iommu@"):
                path = f"/{bus}/{node}"
                binding, state = properties(path)
                if state == "okay" and "apple,t8110-dart" in binding.split():
                    darts.update(cells(path, "phandle"))
        for node in nodes:
            if not node.startswith("pcie@"):
                continue
            bridge = f"/{bus}/{node}"
            binding, state = properties(bridge)
            if state != "okay" or "apple,t6020-pcie" not in binding.split():
                continue
            port = f"{bridge}/pci@3,0"
            if properties(port)[1] != "okay" or cells(port, "bus-range") != ["4", "4"]:
                continue
            if cells(bridge, "iommu-map-mask") != [str(0xff00)]:
                continue
            mapping = cells(bridge, "iommu-map")
            for offset in range(0, len(mapping), 4):
                rid, target, stream, count = mapping[offset:offset + 4]
                if rid == str(0x400) and target in darts and stream == count == "1":
                    return True
        return False

    def power_endpoints(bus, nodes):
        drivers = load_definition(f"apple-{board}")["boot_modules"]
        transport, binding = ("spmi", "apple,sn201202x") if "sn201202x" in drivers else ("i2c", "apple,cd321x")
        for node in nodes:
            controller = f"/{bus}/{node}"
            if not node.startswith(transport + "@") or properties(controller)[1] != "okay":
                continue
            for child in children(controller):
                if not child.startswith("usb-pd@"):
                    continue
                pd = f"{controller}/{child}"
                compatible, status = properties(pd)
                if status == "okay" and binding in compatible.split() and "connector" in children(pd):
                    yield from cells(f"{pd}/connector/ports/port@0/endpoint", "phandle")

    # An enabled PHY on a different port cannot bring up the boot drive.
    # Apple DWC3 uses one argument per PHY handle (USB2 or USB3).
    uses_t8122_phy = soc in {"t8122", "t8132", "t6030", "t6031", "t6034"}
    phy = "apple,t8122-atcphy" if uses_t8122_phy else "apple,t8103-atcphy"
    for bus in children("/"):
        if bus.split("@")[0] != "soc" or properties(f"/{bus}")[1] != "okay":
            continue
        enabled = set()
        connected = set()
        nodes = children(f"/{bus}")
        if board in {"j575d", "j575c"}:
            if studio_port(bus, nodes):
                return
            continue
        powered = set(power_endpoints(bus, nodes)) if uses_t8122_phy else set()
        for node in nodes:
            if node.split("@")[0] not in ("usb", "phy"):
                continue
            path = f"/{bus}/{node}"
            compatible, status = properties(path)
            if status != "okay":
                continue
            if phy in compatible.split():
                enabled.update(cells(path, "phandle"))
            elif "apple,t8103-dwc3" in compatible.split():
                # The high-speed endpoint links each port to its own PD controller.
                if uses_t8122_phy and not powered.intersection(cells(f"{path}/ports/port@0/endpoint", "remote-endpoint")):
                    continue
                connected.update(cells(path, "phys")[::2])
        if enabled & connected:
            return
    if board in {"j575d", "j575c"}:
        raise SystemExit(f"{tree}: missing Studio USB-A PCIe port or its DART mapping")
    raise SystemExit(f"{tree}: no usable USB port with matching controller, PHY and power delivery")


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
