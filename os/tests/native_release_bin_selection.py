#!/usr/bin/env python3
"""Validate the real release command against Cargo targets and shipped outputs.

Runs cargo metadata --no-deps and shell argument expansion only; never compiles.
"""
from itertools import product
import json
import os
from pathlib import Path
import re
import subprocess

repo = Path(__file__).resolve().parents[2]
# The compile runs outside any image build (os/image/compile.sh).
recipe = (repo / "os/image/compile.sh").read_text()
start = recipe.index('    && if [ "${TILO_WITH_BROWSER}" = "0" ]; then')
end = recipe.index('    && build_phase rust-windows-vm', start)
# Execute the recipe's actual conditionals and argv with a recording cargo stub.
command = "\n".join(line for line in recipe[start:end].splitlines()
                    if not line.lstrip().startswith("#"))
command = command.replace("\\\n", " ").rstrip().removesuffix("\\").lstrip()
assert command.startswith("&& ")
command = command[3:]
metadata = json.loads(subprocess.check_output([
    "cargo", "metadata", "--no-deps", "--format-version", "1", "--offline",
    "--manifest-path", str(repo / "Cargo.toml"),
], text=True))
packages = {p["name"]: p for p in metadata["packages"]}
staging = recipe[recipe.index("    && build_phase rust-stage-outputs", end):
                 recipe.index("    && build_phase rust-thin-apps", end)]
# Libraries are staged as lib<name>.so and built by their own `--lib` step, not selected
# by `--bin`.
outputs = re.findall(r"target/release/([a-zA-Z0-9_-]+)(\.so)?", staging)
shipped = {name for name, library in outputs if not library}
libraries = {name for name, library in outputs if library}
for library in libraries:
    owners = [p["name"] for p in packages.values() for t in p["targets"]
              if "cdylib" in t["kind"] and f"lib{t['name']}" == library]
    assert len(owners) == 1, (library, owners)
    assert f"-p {owners[0]} --lib" in recipe, f"{library}.so is staged but never built"
vm_bins = {"tilo-windows-vm-control", "tilo-windows-rail"}
desktop_bins = {"tilo-session", "tilo-launcher", "tilo-runtime", "tilo-unlock-helper"}
excluded = set()
for browser in ("0", "1"):
    for desktop, tilolang in product(("0", "1"), repeat=2):
        script = """build_phase() { :; }
cargo() { printf '%s\\n' "$@"; }
""" + command
        argv = subprocess.check_output(["bash", "-ec", script], text=True,
            env=dict(os.environ, TILO_WITH_BROWSER=browser,
                     TILO_PREBUILT_DESKTOP=desktop, TILO_PREBUILT_APPS="0",
                     TILO_RUST_LTO="thin", build_tilolang=tilolang)).splitlines()
        assert argv[:2] == ["build", "--release"], argv
        assert "--bins" not in argv, argv
        selected = [argv[i + 1] for i, value in enumerate(argv) if value == "--bin"]
        selected_packages = {argv[i + 1] for i, value in enumerate(argv) if value == "-p"}
        available = {t["name"] for name in selected_packages
                     for t in packages[name]["targets"] if "bin" in t["kind"]}
        expected = shipped - vm_bins
        if desktop == "1":
            expected -= desktop_bins
        if tilolang == "0":
            expected -= {"tilolang", "tilolang-std"}
        assert len(selected) == len(set(selected)), "duplicate binary selection"
        assert set(selected) == expected, (browser, desktop, tilolang, set(selected) ^ expected)
        assert set(selected) <= available, set(selected) - available
        # The Browser is a tapp and its engine a runtime: no release binary.
        assert not any("browser" in value for value in argv), argv
        excluded |= available - set(selected)
        print(f"PASS browser={browser} prebuilt_desktop={desktop} tilolang={tilolang}: {len(selected)} shipped binaries")
assert "tilo-model-catalog" in excluded, excluded
print("Unshipped binaries excluded:", ", ".join(sorted(excluded)))
